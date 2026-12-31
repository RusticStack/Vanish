//! Chats that settle by themselves, against a real store and dispatcher and a clock the tests move.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::SeqCst};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Value, json};
use tokio::task::JoinHandle;
use vanish_contracts::ThreadId;
use vanish_core::dispatch::CommandSink;
use vanish_core::model::{BoxFuture, Clock as _, Command, DispatchResult, Error};
use vanish_core::settling::{Host, ScriptRun, SettleScript, Settling};

mod chats;
use chats::{MINUTE, START, Server, checkout, link, merged, pull, server, thread};

const DAY: i64 = 24 * 60 * MINUTE;

/// The terminals of a server without any.
#[derive(Default)]
struct Terminals {
    busy: AtomicBool,
    closed: Mutex<Vec<String>>,
    /// The settle scripts that ran, by chat.
    ran: Mutex<Vec<String>>,
    /// Their command does not reach the shell.
    broken: AtomicBool,
}

impl Host for Terminals {
    fn has_running_program<'a>(&'a self, _: &'a ThreadId) -> BoxFuture<'a, bool> {
        Box::pin(async { self.busy.load(SeqCst) })
    }

    fn close_terminals<'a>(&'a self, thread_id: &'a ThreadId) -> BoxFuture<'a, ()> {
        self.closed.lock().unwrap().push(thread_id.to_string());
        Box::pin(async {})
    }

    fn run_settle_script(
        &self,
        script: SettleScript,
    ) -> BoxFuture<'_, Result<ScriptRun, Box<dyn std::error::Error + Send + Sync>>> {
        let is_written = !self.broken.load(SeqCst) && (script.may_write)();
        self.ran.lock().unwrap().push(script.thread.id.to_string());
        Box::pin(async move {
            Ok(ScriptRun::Started {
                written: Box::pin(async move { is_written }),
                completed: Box::pin(async {}),
            })
        })
    }
}

/// Refuses the first commands.
struct Refusing {
    left: AtomicU32,
    inner: Arc<dyn CommandSink>,
}

impl CommandSink for Refusing {
    fn dispatch(&self, command: Command) -> BoxFuture<'_, Result<DispatchResult, Error>> {
        let is_refused = self
            .left
            .try_update(SeqCst, SeqCst, |left| left.checked_sub(1));
        if is_refused.is_ok() {
            return Box::pin(async {
                Err(Error::StoredRecord {
                    table: "threads",
                    cause: "refused by the test".to_owned(),
                })
            });
        }
        self.inner.dispatch(command)
    }
}

struct Chats {
    server: Server,
    terminals: Arc<Terminals>,
    settling: Settling,
    running: JoinHandle<()>,
}

impl Drop for Chats {
    fn drop(&mut self) {
        self.running.abort();
    }
}

async fn settle(server: Server, refusals: u32) -> Chats {
    let terminals = Arc::new(Terminals::default());
    let commands = Arc::new(Refusing {
        left: AtomicU32::new(refusals),
        inner: Arc::clone(&server.dispatcher) as _,
    });
    let host = Arc::clone(&terminals) as _;
    let settling = Settling::open(server.env.clone(), commands, server.pulls.clone(), host)
        .await
        .unwrap();
    let running = tokio::spawn({
        let settling = settling.clone();
        async move { settling.run().await.unwrap() }
    });
    Chats {
        server,
        terminals,
        settling,
        running,
    }
}

async fn chats(threads: Vec<Value>) -> Chats {
    settle(server(threads).await, 0).await
}

impl Chats {
    /// Waits until what is due is done; the milliseconds until something is due again.
    async fn quiet(&self) -> Option<i64> {
        self.server.quiet().await;
        let next = tokio::time::timeout(Duration::from_secs(60), self.settling.quiet())
            .await
            .expect("the loop did not come to rest");
        next.map(|at| at - self.server.clock.now().epoch_millis())
    }

    async fn after(&self, millis: i64) -> Option<i64> {
        self.server.clock.advance(millis);
        self.quiet().await
    }

    /// When the chat was settled, in milliseconds after the start.
    async fn settled(&self, id: &str) -> Option<i64> {
        let start = vanish_contracts::DateTimeUtc::parse(START).unwrap();
        let thread = self.server.thread(id).await;
        let at = thread.settled_at?;
        Some(at.epoch_millis() - start.epoch_millis())
    }

    fn waits(&self, id: &str) -> bool {
        self.settling.script_waits(&ThreadId::new(id).unwrap())
    }

    fn ran(&self) -> Vec<String> {
        std::mem::take(&mut *self.terminals.ran.lock().unwrap())
    }
}

#[tokio::test]
async fn a_chat_settles_when_its_days_are_over_and_nothing_wakes_before() {
    let mut chats = chats(vec![
        thread("thread:old", json!({})),
        thread("thread:pinned", json!({ "pinnedAt": START })),
        thread(
            "thread:new",
            json!({ "createdAt": "2026-01-03T00:00:00.000Z" }),
        ),
    ])
    .await;
    assert_eq!(chats.quiet().await, Some(7 * DAY + 1));
    // A day later still nothing was due, so nothing was looked at.
    assert_eq!(chats.after(DAY).await, Some(6 * DAY + 1));
    assert_eq!(chats.after(6 * DAY + 1).await, Some(2 * DAY));
    assert_eq!(chats.settled("thread:old").await, Some(0));
    assert_eq!(*chats.terminals.closed.lock().unwrap(), ["thread:old"]);
    assert_eq!(
        chats.after(2 * DAY).await,
        None,
        "only the pinned one is left"
    );
    assert_eq!(chats.settled("thread:new").await, Some(2 * DAY));
    assert_eq!(chats.after(100 * DAY).await, None);
    assert_eq!(chats.settled("thread:pinned").await, None);

    // The rest since the last thing that happened is over long ago.
    chats
        .server
        .send("thread.unpin", "thread:pinned", json!({}))
        .await;
    assert_eq!(chats.quiet().await, None);
    assert_eq!(chats.settled("thread:pinned").await, Some(0));
}

#[tokio::test]
async fn changed_settings_count_at_once() {
    let chats = chats(vec![thread("thread:1", json!({}))]).await;
    chats
        .server
        .settings
        .set(&json!({ "sidebarAutoSettleAfterDays": null }));
    chats.settling.settings_changed();
    assert_eq!(chats.quiet().await, None);
    let own = json!({
        "sidebarAutoSettleAfterDays": null,
        "projectSettingsOverrides": { "project:1": { "sidebarAutoSettleAfterDays": 1 } },
    });
    chats.server.settings.set(&own);
    chats.settling.settings_changed();
    assert_eq!(chats.quiet().await, Some(DAY + 1));
    chats.after(DAY + 1).await;
    assert_eq!(chats.settled("thread:1").await, Some(0));
}

#[tokio::test]
async fn a_merge_settles_the_chat_that_waited_for_it() {
    let server = server(vec![
        thread("thread:1", json!({ "pullRequests": [link("o/r", 1)] })),
        thread(
            "thread:2",
            json!({ "pullRequests": [link("o/r", 1), link("o/r", 2)] }),
        ),
    ])
    .await;
    server.world(&[("o/r", pull("o/r", 1))]);
    let chats = settle(server, 0).await;
    chats.quiet().await;
    assert_eq!(chats.settled("thread:1").await, None);
    chats
        .server
        .world(&[("o/r", merged(pull("o/r", 1), "2026-01-01T01:00:00Z"))]);
    chats.after(60 * MINUTE).await;
    assert_eq!(
        chats.settled("thread:1").await,
        Some(0),
        "with the time it was last used"
    );
    assert_eq!(
        chats.settled("thread:2").await,
        None,
        "its other one is not known yet"
    );
    assert_eq!(
        chats.server.link("thread:1").await["snapshot"]["state"],
        "merged"
    );
}

#[tokio::test]
async fn delayed_choices_cannot_hide_work_from_another_device() {
    let id = "thread:offline";
    let mut server = server(vec![thread(id, json!({}))]).await;
    let until = "2026-01-20T00:00:00.000Z";
    server
        .send(
            "thread.snooze",
            id,
            json!({
                "expectedNoRuns": true, "snoozedUntil": until,
            }),
        )
        .await;
    server
        .send("thread.unsnooze", id, json!({"reason":"user"}))
        .await;
    server.message(id, "A new turn").await;
    for kind in ["thread.settle", "thread.snooze"] {
        for empty in [true, false] {
            let mut input = json!({
                "type": kind, "commandId": format!("command:{kind}:{empty}"), "threadId": id,
            });
            if kind == "thread.snooze" {
                input["snoozedUntil"] = json!(until);
            }
            if empty {
                input["expectedNoRuns"] = true.into();
            } else {
                input["expectedLatestRunId"] = "run:old".into();
            }
            let command: vanish_contracts::OrchestrationV2Command =
                serde_json::from_value(input).unwrap();
            let rejected = server
                .dispatcher
                .dispatch(command.into())
                .await
                .unwrap_err();
            assert!(
                rejected.receipt_message().contains("received another run"),
                "{rejected:?}"
            );
        }
    }
    let after = server.thread(id).await;
    assert!(after.settled_at.is_none());
    assert!(after.snoozed_until.flatten().is_none());
}

#[tokio::test]
async fn a_snoozed_chat_wakes_and_then_rests_its_days() {
    let until = "2026-01-20T00:00:00.000Z";
    let snoozed = json!({ "snoozedAt": START, "snoozedUntil": until });
    let chats = chats(vec![thread("thread:1", snoozed)]).await;
    assert_eq!(chats.quiet().await, Some(19 * DAY));
    assert_eq!(
        chats.after(19 * DAY).await,
        Some(7 * DAY + 1),
        "woken, not settled"
    );
    assert_eq!(chats.settled("thread:1").await, None);
    chats.after(7 * DAY + 1).await;
    assert_eq!(chats.settled("thread:1").await, Some(19 * DAY));
}

#[tokio::test]
async fn what_holds_a_chat_without_an_event_is_asked_for_again() {
    let server = server(vec![thread("thread:1", json!({}))]).await;
    let chats = settle(server, 2).await;
    chats.terminals.busy.store(true, SeqCst);
    assert_eq!(
        chats.after(8 * DAY).await,
        Some(10 * MINUTE),
        "a program runs"
    );
    chats.terminals.busy.store(false, SeqCst);
    assert_eq!(chats.after(10 * MINUTE).await, Some(2 * MINUTE), "refused");
    assert_eq!(
        chats.after(2 * MINUTE).await,
        Some(4 * MINUTE),
        "refused again"
    );
    assert_eq!(chats.after(4 * MINUTE).await, None);
    assert_eq!(chats.settled("thread:1").await, Some(0));
}

#[tokio::test]
async fn subagents_follow_their_parent() {
    let child = |parent: &str| {
        json!({ "lineage": {
            "parentThreadId": parent, "relationshipToParent": "subagent", "rootThreadId": parent,
        } })
    };
    let mut chats = chats(vec![
        thread("thread:parent", json!({ "pinnedAt": START })),
        thread("thread:child", child("thread:parent")),
        thread("thread:grandchild", child("thread:child")),
    ])
    .await;
    assert_eq!(
        chats.after(100 * DAY).await,
        None,
        "it still belongs to an open chat"
    );
    chats
        .server
        .send("thread.settle", "thread:parent", json!({}))
        .await;
    chats.quiet().await;
    assert!(chats.settled("thread:child").await.is_some());
    assert!(chats.settled("thread:grandchild").await.is_some());
}

#[tokio::test]
async fn a_settle_script_runs_once_for_the_last_chat_of_a_worktree() {
    let dir = tempfile::tempdir().unwrap();
    let tree = json!({ "worktreePath": dir.path(), "pinnedAt": START });
    let mut chats = chats(vec![
        thread("thread:1", tree.clone()),
        thread("thread:2", tree.clone()),
        thread("thread:3", tree.clone()),
        thread(
            "thread:gone",
            json!({ "worktreePath": dir.path().join("gone") }),
        ),
    ])
    .await;
    for settled in ["thread:1", "thread:2", "thread:gone"] {
        chats.server.send("thread.settle", settled, json!({})).await;
    }
    chats.quiet().await;
    assert!(chats.ran().is_empty(), "another chat works there");
    assert!(chats.waits("thread:1") && chats.waits("thread:2") && !chats.waits("thread:gone"));

    // One is used again, so its settlement counts no more.
    chats
        .server
        .send("thread.unsettle", "thread:2", json!({ "reason": "user" }))
        .await;
    chats
        .server
        .send("thread.settle", "thread:3", json!({}))
        .await;
    chats.quiet().await;
    assert!(chats.ran().is_empty());
    assert!(!chats.waits("thread:2"));
    chats
        .server
        .send("thread.settle", "thread:2", json!({}))
        .await;
    chats.quiet().await;
    assert_eq!(chats.ran().len(), 1, "one script for the three of them");
    assert!(
        ["thread:1", "thread:2", "thread:3"]
            .iter()
            .all(|id| !chats.waits(id))
    );
}

#[tokio::test]
async fn a_settle_script_that_did_not_start_waits_for_the_next_start() {
    let dir = tempfile::tempdir().unwrap();
    let tree = json!({ "worktreePath": dir.path(), "pinnedAt": START });
    let mut first = chats(vec![thread("thread:1", tree)]).await;
    first.terminals.broken.store(true, SeqCst);
    first
        .server
        .send("thread.settle", "thread:1", json!({}))
        .await;
    first.quiet().await;
    assert_eq!(first.ran(), ["thread:1"]);
    assert!(first.waits("thread:1"));
    first.running.abort();

    let host = Arc::new(Terminals::default());
    let server = &first.server;
    let commands = Arc::clone(&server.dispatcher) as _;
    let again = Settling::open(
        server.env.clone(),
        commands,
        server.pulls.clone(),
        host.clone(),
    )
    .await
    .unwrap();
    assert!(
        again.script_waits(&ThreadId::new("thread:1").unwrap()),
        "before it runs"
    );
    let running = tokio::spawn({
        let again = again.clone();
        async move { again.run().await.unwrap() }
    });
    again.quiet().await;
    assert_eq!(*host.ran.lock().unwrap(), ["thread:1"]);
    assert!(!again.script_waits(&ThreadId::new("thread:1").unwrap()));
    running.abort();
}

#[tokio::test]
async fn a_pull_request_opened_elsewhere_keeps_its_chat_where_those_stay() {
    let on = |branch: &str| json!({ "branch": branch });
    let chats = chats(vec![
        thread("thread:1", on("feature")),
        thread("thread:2", on("nothing")),
    ])
    .await;
    checkout(&chats.server.fake.dir.path().join("work"));
    chats.server.world(&[("o/r", pull("o/r", 1))]);
    let keep = json!({ "sidebarAutoSettleKeepPullRequests": true });
    chats.server.settings.set(&keep);
    chats.settling.settings_changed();
    assert_eq!(chats.quiet().await, Some(7 * DAY + 1));
    assert_eq!(
        chats.server.fake.count("headRefName:"),
        0,
        "asked only before it would go"
    );
    assert_eq!(chats.after(8 * DAY).await, None);
    assert_eq!(chats.settled("thread:1").await, None);
    assert_eq!(chats.settled("thread:2").await, Some(0));
}
