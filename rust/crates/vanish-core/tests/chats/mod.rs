//! A server for the tests of what happens to chats by itself: a real store and dispatcher, a fake
//! `gh` and a clock the tests move.
#![allow(dead_code, clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::Path;
use std::process::Command as Process;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Value, json};
use tokio::task::JoinHandle;
use vanish_contracts::{
    OrchestrationV2AppThread, OrchestrationV2Command, ServerSettings, ThreadId,
};
use vanish_core::Env;
use vanish_core::dispatch::{CommandSink as _, Dispatcher};
use vanish_core::ids::RandomIds;
use vanish_core::model::{Clock as _, DomainEvent, ProjectCommit, SettingsSource, Write};
use vanish_core::pulls::PullRequests;
use vanish_core::sessions::Sessions;
use vanish_core::sessions::replay::{self, ReplayConfig};
use vanish_core::store::{Store, reads};
use vanish_core::streams::Live;
use vanish_core::testing::{StepClock, decode, folder};
use vanish_db::Database;
use vanish_git::{DriverPaths, Git, GitDriver, GitOptions};
use vanish_github::source::SourceControl;

#[path = "../../../vanish-github/tests/common/mod.rs"]
pub mod fake;
use fake::Fake;

pub const START: &str = "2026-01-01T00:00:00.000Z";
pub const MINUTE: i64 = 60_000;

/// Settings a test changes.
#[derive(Default)]
pub struct Settings(Mutex<Arc<ServerSettings>>);

impl Settings {
    pub fn set(&self, fields: &Value) {
        *self.0.lock().unwrap() = Arc::new(decode(fields, "settings").unwrap());
    }
}

impl SettingsSource for Settings {
    fn settings(&self) -> Arc<ServerSettings> {
        Arc::clone(&self.0.lock().unwrap())
    }
}

pub struct Server {
    pub env: Env,
    pub settings: Arc<Settings>,
    pub fake: Fake,
    pub store: Store,
    pub clock: Arc<StepClock>,
    pub dispatcher: Arc<Dispatcher>,
    pub pulls: PullRequests,
    pub gt: vanish_github::Gitea,
    pub running: JoinHandle<()>,
    pub commands: u32,
}

impl Drop for Server {
    fn drop(&mut self) {
        self.running.abort();
    }
}

pub async fn start(store: Store, clock: Arc<StepClock>, fake: Fake) -> Server {
    let settings = Arc::new(Settings::default());
    let env = Env {
        store: store.clone(),
        ids: Arc::new(RandomIds::new(Arc::clone(&clock) as _)),
        clock: Arc::clone(&clock) as _,
        settings: Arc::clone(&settings) as _,
    };
    // Lets a message start a run; no effect worker is here to open its session.
    let codex = replay::adapter(
        env.clone(),
        ReplayConfig {
            instance_id: decode(&json!("codex"), "id").unwrap(),
            attachments_dir: fake.dir.path().join("attachments"),
            longest_pause: Some(Duration::ZERO),
        },
    );
    let live = Arc::new(Live::default());
    let sessions = Sessions::new(env.clone(), live.clone(), vec![Arc::new(codex)]);
    let dispatcher = Arc::new(Dispatcher::new(env.clone(), sessions));
    let git = Git::new(GitOptions::default());
    let paths = DriverPaths {
        worktrees_dir: fake.dir.path().join("worktrees"),
        home_dir: fake.dir.path().to_path_buf(),
    };
    let driver = GitDriver::new(git.clone(), paths);
    let gt = fake.gitea();
    let providers = vanish_github::Providers::new(fake.github.clone(), gt.clone());
    let source = SourceControl::new(providers.clone(), git, driver);
    let commands = Arc::clone(&dispatcher) as _;
    let pulls = PullRequests::new(env.clone(), commands, providers, source).with_live(live);
    let running = tokio::spawn({
        let pulls = pulls.clone();
        async move { pulls.run().await.unwrap() }
    });
    Server {
        env,
        settings,
        fake,
        store,
        clock,
        dispatcher,
        pulls,
        gt,
        running,
        commands: 0,
    }
}

/// A server whose threads are there before it starts. It asks `gh` from the next `await` on, so
/// what `gh` answers comes before that.
pub async fn server(threads: Vec<Value>) -> Server {
    let fake = Fake::new().unwrap();
    let store = Store::open(Database::open(folder().unwrap().join("store.sqlite")).unwrap())
        .await
        .unwrap();
    let clock = Arc::new(StepClock::new(decode(&json!(START), "time").unwrap()));
    let root = fake.dir.path().join("work");
    std::fs::create_dir_all(&root).unwrap();
    let project = json!({
        "sequence": 1, "eventId": "event:project", "aggregateKind": "project",
        "aggregateId": "project:1", "occurredAt": START, "commandId": null,
        "causationEventId": null, "correlationId": null, "metadata": {}, "type": "project.created",
        "payload": {
            "projectId": "project:1", "title": "Work", "workspaceRoot": root,
            "defaultModelSelection": null, "scripts": [], "createdAt": START, "updatedAt": START,
        },
    });
    let commit = ProjectCommit {
        command_id: decode(&json!("command:project"), "id").unwrap(),
        project_id: decode(&json!("project:1"), "id").unwrap(),
        command_type: "project.create".to_owned(),
        accepted_at: clock.now(),
        event: decode(&project, "project").unwrap(),
    };
    store
        .transact(move |tx| tx.commit_project(commit))
        .await
        .unwrap();
    write(&store, threads).await;
    start(store, clock, fake).await
}

pub async fn write(store: &Store, events: Vec<Value>) {
    let events: Vec<DomainEvent> = events
        .iter()
        .map(|event| decode(event, "event").unwrap())
        .collect();
    let write = Write {
        events,
        ..Write::default()
    };
    store.transact(move |tx| tx.write(write)).await.unwrap();
}

pub fn thread(id: &str, fields: Value) -> Value {
    let mut payload = json!({
        "createdBy": "user", "creationSource": "web", "id": id, "projectId": "project:1",
        "title": id, "providerInstanceId": "codex",
        "modelSelection": { "instanceId": "codex", "model": "gpt-5" },
        "runtimeMode": "full-access", "interactionMode": "default",
        "branch": null, "worktreePath": null, "activeProviderThreadId": null,
        "lineage": { "parentThreadId": null, "relationshipToParent": null, "rootThreadId": id },
        "forkedFrom": null, "createdAt": START, "updatedAt": START, "archivedAt": null,
        "deletedAt": null,
    });
    for (name, value) in fields.as_object().unwrap() {
        payload[name] = value.clone();
    }
    json!({
        "type": "thread.created", "id": format!("event:{id}"), "threadId": id,
        "occurredAt": START, "payload": payload,
    })
}

pub fn link(repository: &str, number: u64) -> Value {
    json!({
        "host": "github.com", "repository": repository, "number": number,
        "url": format!("https://github.com/{repository}/pull/{number}"),
        "source": "manual", "linkedAt": START, "snapshot": null, "stack": null,
    })
}

pub fn pull(repository: &str, number: u64) -> Value {
    let mut pull = fake::pull(number, "feature", "aaaaaaa");
    pull["url"] = json!(format!("https://github.com/{repository}/pull/{number}"));
    pull
}

pub fn merged(mut pull: Value, at: &str) -> Value {
    pull["state"] = json!("MERGED");
    pull["mergedAt"] = json!(at);
    pull["closedAt"] = json!(at);
    pull["updatedAt"] = json!(at);
    pull["mergedBy"] = json!({ "login": "someone" });
    pull["mergeCommit"] = json!({ "oid": "bbbbbbb1234" });
    pull
}

/// The counters by which the batched read tells that checks moved.
pub fn counted(mut pull: Value, state: &str, sha: &str) -> Value {
    pull["headRefOid"] = json!(sha);
    let rollup = &mut pull["commits"]["nodes"][0]["commit"]["statusCheckRollup"];
    rollup["contexts"]["checkRunCountsByState"] = json!([{ "state": state, "count": 1 }]);
    pull
}

pub fn command(thread: &str, item: &str, run: &str, input: &str, output: &str) -> Value {
    json!({
        "type": "turn-item.updated", "id": format!("event:{item}"), "threadId": thread,
        "occurredAt": START,
        "payload": {
            "id": item, "threadId": thread, "runId": run, "nodeId": null,
            "providerThreadId": null, "providerTurnId": null, "nativeItemRef": null,
            "parentItemId": null, "ordinal": 1, "status": "completed", "title": null,
            "startedAt": START, "completedAt": START, "updatedAt": START,
            "type": "command_execution", "input": input, "output": output, "exitCode": 0,
        },
    })
}

pub fn git(cwd: &Path, args: &[&str]) {
    let mut git = Process::new("git");
    git.current_dir(cwd)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", cwd.join("no-config"))
        .args(["-c", "user.name=T", "-c", "user.email=t@example.com"])
        .args(args);
    let output = git.output().unwrap();
    assert!(output.status.success(), "git {args:?}: {output:?}");
}

/// A checkout of `o/r` whose branch `feature` was pushed.
pub fn checkout(root: &Path) {
    git(root, &["init", "--quiet", "--initial-branch=main"]);
    git(root, &["commit", "--quiet", "--allow-empty", "-m", "start"]);
    git(
        root,
        &["remote", "add", "origin", "https://github.com/o/r.git"],
    );
    git(root, &["update-ref", "refs/remotes/origin/main", "HEAD"]);
    git(
        root,
        &[
            "symbolic-ref",
            "refs/remotes/origin/HEAD",
            "refs/remotes/origin/main",
        ],
    );
    git(root, &["switch", "--quiet", "-c", "feature"]);
    git(root, &["update-ref", "refs/remotes/origin/feature", "HEAD"]);
    git(root, &["config", "branch.feature.remote", "origin"]);
    git(
        root,
        &["config", "branch.feature.merge", "refs/heads/feature"],
    );
}

impl Server {
    /// Waits until what is due is done; the milliseconds until something is due again.
    pub async fn quiet(&self) -> Option<i64> {
        let next = tokio::time::timeout(Duration::from_secs(60), self.pulls.quiet())
            .await
            .expect("the loops did not come to rest");
        next.map(|at| at - self.clock.now().epoch_millis())
    }

    /// Moves the clock and waits; returns how often gh was started for it.
    pub async fn after(&self, millis: i64) -> usize {
        let before = self.fake.calls().len();
        self.clock.advance(millis);
        self.quiet().await;
        self.fake.calls().len() - before
    }

    pub async fn send(&mut self, kind: &str, thread: &str, fields: Value) {
        self.commands += 1;
        let mut command = json!({
            "type": kind, "commandId": format!("command:{}", self.commands), "threadId": thread,
        });
        for (name, value) in fields.as_object().unwrap() {
            command[name] = value.clone();
        }
        let command: OrchestrationV2Command = decode(&command, "command").unwrap();
        self.dispatcher.dispatch(command.into()).await.unwrap();
    }

    /// Sends what the user wrote.
    pub async fn message(&mut self, thread: &str, text: &str) {
        let message = format!("message:{}", self.commands + 1);
        let fields = json!({
            "messageId": message, "text": text, "attachments": [], "createdBy": "user",
            "creationSource": "web", "dispatchMode": { "type": "start_immediately" },
        });
        self.send("message.dispatch", thread, fields).await;
    }

    pub async fn thread(&self, id: &str) -> OrchestrationV2AppThread {
        let id = ThreadId::new(id).unwrap();
        self.store
            .read(move |conn| reads::thread(conn, &id))
            .await
            .unwrap()
            .unwrap()
    }

    /// The first link of the thread as JSON.
    pub async fn link(&self, id: &str) -> Value {
        json!(
            self.thread(id)
                .await
                .pull_requests
                .unwrap_or_default()
                .first()
        )
    }

    /// What the thread's agent was told.
    pub async fn told(&self, id: &str) -> Vec<String> {
        let id = ThreadId::new(id).unwrap();
        let messages = self
            .store
            .read(move |conn| reads::messages(conn, &id))
            .await
            .unwrap();
        messages.into_iter().map(|message| message.text).collect()
    }

    pub fn world(&self, pulls: &[(&str, Value)]) {
        let mut repositories = json!({});
        for (repository, pull) in pulls {
            repositories[*repository][pull["number"].to_string()] = pull.clone();
        }
        self.fake.world(repositories).unwrap();
    }

    pub async fn watch(&mut self, thread: &str, until: Option<&str>) {
        let mut fields = json!({
            "host": "github.com", "repository": "o/r", "number": 1, "watching": true,
            "link": { "url": "https://github.com/o/r/pull/1", "source": "manual" },
        });
        if let Some(until) = until {
            fields["until"] = json!(until);
        }
        self.send("thread.pull-request.watch", thread, fields).await;
    }
}
