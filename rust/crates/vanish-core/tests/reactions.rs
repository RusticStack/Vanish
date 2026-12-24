//! The reactions over a real store and dispatcher: a delegated task that ended reaches its
//! parent, on the committed event and again from the rows after a restart, and only once.
//! No provider runs: the child's end is written as ingestion would.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::Arc;
use std::time::Duration;

use serde_json::json;
use vanish_contracts::{
    OrchestrationV2ProviderCapabilities, ProviderDriverKind, ProviderInstanceId, ThreadId,
};
use vanish_core::Env;
use vanish_core::dispatch::{CommandSink as _, Dispatcher};
use vanish_core::model::{
    BoxFuture, DomainEvent, OpenSession, Opened, ProviderAdapter, ProviderResult, Write,
};
use vanish_core::react::Reactors;
use vanish_core::sessions::Sessions;
use vanish_core::store::Store;
use vanish_core::streams::Live;
use vanish_core::testing::{Fixture, FixedSettings, StepClock};
use vanish_db::Database;

struct Idle {
    instance: ProviderInstanceId,
    driver: ProviderDriverKind,
    capabilities: OrchestrationV2ProviderCapabilities,
}

impl ProviderAdapter for Idle {
    fn instance_id(&self) -> &ProviderInstanceId {
        &self.instance
    }

    fn driver(&self) -> &ProviderDriverKind {
        &self.driver
    }

    fn capabilities(&self) -> OrchestrationV2ProviderCapabilities {
        self.capabilities.clone()
    }

    fn open(&self, _request: OpenSession) -> BoxFuture<'_, ProviderResult<Opened>> {
        panic!("no effect worker runs, so no session opens")
    }
}

/// A store holding a parent thread that delegated one task, as a recorded request leaves it.
struct Delegated {
    env: Env,
    sessions: Arc<Sessions>,
    dispatcher: Arc<Dispatcher>,
    parent: ThreadId,
    child: ThreadId,
    _dir: tempfile::TempDir,
}

async fn delegated() -> Delegated {
    let fixture = Fixture::load("decisions").unwrap();
    for case in &fixture.cases {
        if case["command"]["type"] != "delegated_task.request" {
            continue;
        }
        let Ok(decision) = fixture.decision(case) else {
            continue;
        };
        let adapters: Vec<Arc<dyn ProviderAdapter>> = decision
            .facts
            .providers
            .iter()
            .filter_map(|(instance, facts)| {
                Some(Arc::new(Idle {
                    instance: instance.clone(),
                    driver: facts.driver.clone()?,
                    capabilities: *facts.capabilities.clone()?,
                }) as Arc<dyn ProviderAdapter>)
            })
            .collect();
        if adapters.is_empty() {
            continue;
        }
        let dir = tempfile::tempdir().unwrap();
        let db = Database::open(dir.path().join("store.sqlite")).unwrap();
        let store = Store::open(db).await.unwrap();
        let state = decision.state;
        store.transact(move |tx| tx.load(&state)).await.unwrap();
        let clock = Arc::new(StepClock::new(decision.now));
        let env = Env {
            store: store.clone(),
            ids: Arc::new(vanish_core::ids::RandomIds::new(Arc::clone(&clock) as _)),
            clock,
            settings: Arc::new(FixedSettings(fixture.settings(case).unwrap())),
        };
        let sessions = Sessions::new(env.clone(), Arc::new(Live::default()), adapters);
        let dispatcher = Arc::new(Dispatcher::new(env.clone(), Arc::clone(&sessions)));
        let Ok(done) = dispatcher.dispatch(decision.command).await else {
            continue;
        };
        let task = done.stored_events.iter().find_map(|stored| match &stored.event {
            DomainEvent::SubagentUpdated(event) => Some(event.payload.clone()),
            _ => None,
        });
        let Some(task) = task else { continue };
        let Some(child) = task.child_thread_id else {
            continue;
        };
        return Delegated {
            env,
            sessions,
            dispatcher,
            parent: task.thread_id,
            child,
            _dir: dir,
        };
    }
    panic!("no recorded request made a child thread here");
}

impl Delegated {
    fn reactors(&self) -> Reactors {
        Reactors::new(
            self.env.clone(),
            Arc::clone(&self.sessions),
            Arc::clone(&self.dispatcher),
        )
    }

    /// The child's run ends, as ingestion writes it.
    async fn end_child(&self) {
        let child = self.child.clone();
        let mut run: serde_json::Value = self
            .env
            .store
            .read(move |conn| {
                let body: String = conn.query_row(
                    "SELECT body FROM runs WHERE thread_id = ?1 ORDER BY ordinal DESC LIMIT 1",
                    [child.as_str()],
                    |row| row.get(0),
                )?;
                Ok(serde_json::from_str(&body).unwrap())
            })
            .await
            .unwrap();
        let now = self.env.clock.now();
        run["status"] = json!("completed");
        run["startedAt"] = json!(now);
        run["completedAt"] = json!(now);
        let event: DomainEvent = serde_json::from_value(json!({
            "type": "run.updated",
            "id": "event:child-ended",
            "threadId": self.child,
            "runId": run["id"],
            "occurredAt": now,
            "payload": run,
        }))
        .unwrap();
        let write = Write {
            events: vec![event],
            now: Some(now),
            ..Write::default()
        };
        self.env
            .store
            .transact(move |tx| tx.write(write))
            .await
            .unwrap();
    }

    /// The wakes the parent has for its delegated tasks.
    async fn wakes(&self) -> i64 {
        let parent = self.parent.clone();
        self.env
            .store
            .read(move |conn| {
                Ok(conn.query_row(
                    "SELECT COUNT(*) FROM messages WHERE thread_id = ?1
                       AND json_extract(body, '$.delegatedCompletion') IS NOT NULL",
                    [parent.as_str()],
                    |row| row.get(0),
                )?)
            })
            .await
            .unwrap()
    }

    /// Runs the reactions until the parent has its wake and they are quiet again.
    async fn react(&self, reactors: Reactors, end_child: bool) {
        let mut published = self.env.store.subscribe();
        let running = tokio::spawn(async move { reactors.run().await });
        if end_child {
            tokio::task::yield_now().await;
            self.end_child().await;
        }
        while self.wakes().await == 0 {
            tokio::time::timeout(Duration::from_secs(120), published.recv())
                .await
                .expect("the parent was not told")
                .unwrap();
        }
        while tokio::time::timeout(Duration::from_millis(500), published.recv())
            .await
            .is_ok()
        {}
        assert!(!running.is_finished());
        running.abort();
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_task_that_ended_before_a_restart_reaches_its_parent_once() {
    let delegated = delegated().await;
    delegated.end_child().await;
    delegated.react(delegated.reactors(), false).await;
    assert_eq!(delegated.wakes().await, 1);
    delegated.react(delegated.reactors(), false).await;
    assert_eq!(delegated.wakes().await, 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_task_that_ends_while_running_reaches_its_parent_once() {
    let delegated = delegated().await;
    delegated.react(delegated.reactors(), true).await;
    assert_eq!(delegated.wakes().await, 1);
}
