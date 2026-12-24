//! `orchestration.subscribeAttention` has no recording: these are the rules of DESIGN.md, one
//! commit at a time.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};
use tokio::sync::mpsc::UnboundedReceiver;
use vanish_core::model::Write;
use vanish_core::store::Store;
use vanish_core::streams::{CoreStreams, Live, testing};
use vanish_core::testing::{Fixture, decode};
use vanish_rpc::Json;

mod common;
use common::{empty_store, env};

const NOW: &str = "2026-01-01T00:00:00.000Z";

/// One recorded event of each shape, to be made into the events of a test.
struct Templates(Vec<Value>);

impl Templates {
    fn load() -> Self {
        let cases = Fixture::load("projections").unwrap().cases;
        let mut found = std::collections::BTreeMap::new();
        for case in &cases {
            for batch in case["batches"].as_array().unwrap() {
                for stored in batch["events"].as_array().into_iter().flatten() {
                    let event = &stored["event"];
                    let key = shape(
                        event["type"].as_str().unwrap(),
                        event["payload"]["type"].as_str().unwrap_or_default(),
                    );
                    let lineage = &event["payload"]["lineage"]["relationshipToParent"];
                    if lineage.is_null() {
                        found.entry(key).or_insert_with(|| event.clone());
                    }
                }
            }
        }
        Self(found.into_values().collect())
    }

    /// An event of `kind` in `thread`, its payload changed by `fields`.
    fn event(&self, kind: &str, item: &str, thread: &str, fields: &Value) -> Value {
        let wanted = shape(kind, item);
        let mut event = self
            .0
            .iter()
            .find(|event| {
                shape(
                    event["type"].as_str().unwrap(),
                    event["payload"]["type"].as_str().unwrap_or_default(),
                ) == wanted
            })
            .unwrap_or_else(|| panic!("no recorded {wanted}"))
            .clone();
        event["threadId"] = thread.into();
        event["occurredAt"] = NOW.into();
        let payload = event["payload"].as_object_mut().unwrap();
        if payload.contains_key("threadId") {
            payload.insert("threadId".into(), thread.into());
        }
        for (name, value) in fields.as_object().unwrap() {
            payload.insert(name.clone(), value.clone());
        }
        event
    }

    fn thread(&self, id: &str, title: &str, relationship: Option<&str>) -> Value {
        let parent = relationship.map(|_| "thread:main");
        let lineage = json!({
            "parentThreadId": parent,
            "relationshipToParent": relationship,
            "rootThreadId": parent.unwrap_or(id),
        });
        self.event(
            "thread.created",
            "",
            id,
            &json!({ "id": id, "title": title, "lineage": lineage }),
        )
    }

    fn run(&self, thread: &str, run: &str, status: &str) -> Value {
        self.event(
            "run.updated",
            "",
            thread,
            &json!({
                "id": run, "status": status, "completedAt": NOW, "rootNodeId": "node:root",
                "delegatedTaskId": null,
            }),
        )
    }

    fn answer(&self, thread: &str, run: &str, text: &str, streaming: bool) -> Value {
        self.event(
            "message.updated",
            "",
            thread,
            &json!({
                "id": format!("message:{run}"), "runId": run, "role": "assistant",
                "text": text, "streaming": streaming,
            }),
        )
    }

    fn request(&self, thread: &str, id: &str, kind: &str, status: &str) -> Value {
        self.event(
            "runtime-request.updated",
            "",
            thread,
            &json!({
                "id": id, "kind": kind, "status": status, "nodeId": format!("node:{id}"),
            }),
        )
    }

    fn secret(&self, thread: &str, id: &str, status: &str) -> Value {
        self.event(
            "turn-item.updated",
            "secret_request",
            thread,
            &json!({
                "id": id, "status": status, "label": "API key", "reason": "to deploy",
                "ordinal": 1,
            }),
        )
    }
}

fn shape(kind: &str, item: &str) -> String {
    if kind == "turn-item.updated" {
        format!("{kind}:{item}")
    } else {
        kind.to_owned()
    }
}

struct Server {
    _dir: tempfile::TempDir,
    store: Store,
    streams: Arc<CoreStreams>,
}

impl Server {
    async fn start() -> Self {
        let (dir, store) = empty_store().await;
        let streams = Arc::new(CoreStreams::new(
            env(store.clone()),
            Arc::new(Live::default()),
        ));
        Self {
            _dir: dir,
            store,
            streams,
        }
    }

    async fn commit(&self, events: Vec<Value>) {
        let events = events
            .iter()
            .map(|event| decode(event, "event").unwrap())
            .collect();
        let write = Write {
            events,
            now: Some(decode(&json!(NOW), "time").unwrap()),
            ..Write::default()
        };
        self.store
            .transact(move |tx| tx.write(write))
            .await
            .unwrap();
    }

    fn subscribe(&self, after: Option<u64>) -> Subscriber {
        let input = after.map_or_else(|| json!({}), |after| json!({ "afterSequence": after }));
        let (_task, values) = testing::call(
            Arc::clone(&self.streams),
            "orchestration.subscribeAttention",
            &input,
        );
        Subscriber(values)
    }
}

struct Subscriber(UnboundedReceiver<Json>);

impl Subscriber {
    async fn next(&mut self) -> Value {
        let value = tokio::time::timeout(Duration::from_secs(60), self.0.recv())
            .await
            .expect("an item")
            .expect("an open stream");
        serde_json::from_str(value.get()).unwrap()
    }

    /// The items up to and including `synchronized`.
    async fn replay(&mut self) -> Vec<Value> {
        let mut items = vec![self.next().await];
        while items.last().unwrap()["kind"] != "synchronized" {
            items.push(self.next().await);
        }
        items
    }

    async fn silent(&mut self) {
        tokio::time::sleep(Duration::from_millis(200)).await;
        if let Ok(value) = self.0.try_recv() {
            panic!("unexpected item: {}", value.get());
        }
    }
}

/// `(attention, thread, text)` of an item.
fn said(item: &Value) -> (&str, &str, &str) {
    (
        item["attention"].as_str().unwrap_or("?"),
        item["threadId"].as_str().unwrap_or("?"),
        item["text"].as_str().unwrap_or("?"),
    )
}

fn sequence(item: &Value) -> u64 {
    item["sequence"].as_u64().unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn runs_and_requests_are_said_once_and_withdrawn() {
    let templates = Templates::load();
    let t = &templates;
    let server = Server::start().await;
    server
        .commit(vec![t.thread("thread:main", "Fix the build", None)])
        .await;
    let mut phone = server.subscribe(None);
    assert_eq!(phone.replay().await.len(), 1);

    // A streaming answer asks for nothing.
    server
        .commit(vec![t.answer("thread:main", "run:1", "Work", true)])
        .await;
    server
        .commit(vec![t.run("thread:main", "run:1", "running")])
        .await;
    phone.silent().await;

    let text = "## Done\n\n**All** 3 `tests` pass.";
    server
        .commit(vec![
            t.answer("thread:main", "run:1", text, false),
            t.run("thread:main", "run:1", "completed"),
        ])
        .await;
    let finished = phone.next().await;
    assert_eq!(
        said(&finished),
        ("finished", "thread:main", "Done All 3 tests pass.")
    );
    assert_eq!(finished["title"], "Fix the build");
    // The same run written again is not said again, and a stop is neither outcome.
    server
        .commit(vec![t.run("thread:main", "run:1", "completed")])
        .await;
    server
        .commit(vec![t.run("thread:main", "run:2", "interrupted")])
        .await;
    phone.silent().await;

    server
        .commit(vec![t.request(
            "thread:main",
            "request:1",
            "command",
            "pending",
        )])
        .await;
    let approval = phone.next().await;
    assert_eq!(
        said(&approval),
        ("approval", "thread:main", "An approval is waiting.")
    );
    server
        .commit(vec![t.request(
            "thread:main",
            "request:1",
            "command",
            "resolved",
        )])
        .await;
    let cleared = phone.next().await;
    assert_eq!(cleared["attention"], "cleared");
    assert_eq!(cleared["clears"], sequence(&approval));
    assert!(sequence(&cleared) > sequence(&approval));

    server
        .commit(vec![t.secret("thread:main", "item:secret", "waiting")])
        .await;
    let question = phone.next().await;
    assert_eq!(
        said(&question),
        ("question", "thread:main", "API key: to deploy")
    );
    // Somebody else opens the thread: everything about it is withdrawn.
    server
        .commit(vec![t.event(
            "thread.visit-recorded",
            "",
            "thread:main",
            &json!({ "lastVisitedAt": NOW }),
        )])
        .await;
    let withdrawn = [phone.next().await, phone.next().await];
    assert_eq!(withdrawn[0]["clears"], sequence(&finished));
    assert_eq!(withdrawn[1]["clears"], sequence(&question));
    server
        .commit(vec![t.secret("thread:main", "item:secret", "completed")])
        .await;
    phone.silent().await;

    // A client that was not told gets neither the item nor its withdrawal.
    let replayed = server.subscribe(Some(0)).replay().await;
    assert_eq!(replayed.len(), 1, "{replayed:?}");
    // One that was told about the approval hears what was withdrawn since.
    let replayed = server.subscribe(Some(sequence(&approval))).replay().await;
    let clears: Vec<_> = replayed
        .iter()
        .filter_map(|i| i["clears"].as_u64())
        .collect();
    assert_eq!(clears, [sequence(&approval), sequence(&finished)]);
    assert_eq!(replayed.len(), 3, "{replayed:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_subscriber_gets_the_open_requests_only() {
    let templates = Templates::load();
    let t = &templates;
    let server = Server::start().await;
    server
        .commit(vec![
            t.thread("thread:main", "Main", None),
            t.thread("thread:child", "Child", Some("subagent")),
        ])
        .await;
    server
        .commit(vec![
            t.run("thread:main", "run:1", "completed"),
            t.request("thread:main", "request:old", "command", "pending"),
        ])
        .await;
    server
        .commit(vec![
            t.request("thread:main", "request:old", "command", "resolved"),
            // A subagent's outcome goes to its parent; its questions need somebody.
            t.run("thread:child", "run:child", "completed"),
            t.request("thread:child", "request:child", "user_input", "pending"),
            t.request("thread:child", "request:login", "auth_refresh", "pending"),
        ])
        .await;
    let replayed = server.subscribe(None).replay().await;
    assert_eq!(replayed.len(), 2, "{replayed:?}");
    assert_eq!(
        said(&replayed[0]),
        ("question", "thread:child", "A question is waiting.")
    );

    // With a cursor, what happened since it, in order.
    let replayed = server.subscribe(Some(0)).replay().await;
    let kinds: Vec<_> = replayed.iter().map(|item| said(item).0).collect();
    assert_eq!(kinds, ["finished", "question", "?"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failure_names_its_error() {
    let templates = Templates::load();
    let t = &templates;
    let server = Server::start().await;
    server
        .commit(vec![t.thread("thread:main", "Main", None)])
        .await;
    let mut phone = server.subscribe(None);
    phone.replay().await;
    let mut error = t.event(
        "turn-item.updated",
        "error",
        "thread:main",
        &json!({ "id": "item:error", "runId": "run:1", "ordinal": 1, "status": "failed" }),
    );
    error["payload"]["failure"]["message"] = "The model is overloaded.".into();
    server
        .commit(vec![error, t.run("thread:main", "run:1", "failed")])
        .await;
    assert_eq!(
        said(&phone.next().await),
        ("failed", "thread:main", "The model is overloaded.")
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_usage_limit_is_said_and_an_end_nobody_waits_for_is_not() {
    let templates = Templates::load();
    let t = &templates;
    let server = Server::start().await;
    let mut snoozed = t.thread("thread:snoozed", "Later", None);
    snoozed["payload"]["snoozedAt"] = "2025-12-31T00:00:00.000Z".into();
    snoozed["payload"]["snoozedUntil"] = "2026-01-02T00:00:00.000Z".into();
    let mut archived = t.thread("thread:archived", "Away", None);
    archived["payload"]["archivedAt"] = NOW.into();
    server
        .commit(vec![
            snoozed,
            archived,
            t.thread("thread:nightly", "Nightly", None),
            t.thread("thread:main", "Main", None),
        ])
        .await;
    let mut phone = server.subscribe(None);
    phone.replay().await;

    let mut asked = t.answer("thread:nightly", "run:nightly", "Look around.", false);
    asked["payload"]["id"] = "message:asked".into();
    asked["payload"]["role"] = "user".into();
    asked["payload"]["scheduledTaskId"] = "scheduled-task:one".into();
    let mut nightly = t.run("thread:nightly", "run:nightly", "completed");
    nightly["payload"]["userMessageId"] = "message:asked".into();
    nightly["payload"].as_object_mut().unwrap().remove("output");
    server
        .commit(vec![
            t.run("thread:snoozed", "run:snoozed", "completed"),
            t.run("thread:archived", "run:archived", "completed"),
            asked,
            nightly,
        ])
        .await;
    phone.silent().await;

    let mut error = t.event(
        "turn-item.updated",
        "error",
        "thread:snoozed",
        &json!({ "id": "item:limit", "runId": "run:limit", "ordinal": 1, "status": "failed" }),
    );
    error["payload"]["failure"]["message"] = "Resets at 5 pm.".into();
    error["payload"]["failure"]["class"] = "usage_limit".into();
    server
        .commit(vec![error, t.run("thread:snoozed", "run:limit", "failed")])
        .await;
    assert_eq!(
        said(&phone.next().await),
        ("limited", "thread:snoozed", "Resets at 5 pm.")
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_cursor_behind_the_dropped_rows_is_told_of_the_gap() {
    let templates = Templates::load();
    let t = &templates;
    let server = Server::start().await;
    server
        .commit(vec![t.thread("thread:main", "Main", None)])
        .await;
    let runs = (0..1005)
        .map(|n| t.run("thread:main", &format!("run:{n}"), "completed"))
        .collect();
    server.commit(runs).await;
    let replayed = server.subscribe(Some(1)).replay().await;
    assert_eq!(replayed[0]["kind"], "gap");
    assert_eq!(replayed.len(), 1002);
    assert_eq!(sequence(&replayed[1]), sequence(&replayed[0]) + 1);
    // A cursor at the newest row has no gap.
    let head = sequence(replayed.last().unwrap());
    assert_eq!(server.subscribe(Some(head)).replay().await.len(), 1);
}

fn passed(sequence: u64, attention: &str, clears: Option<u64>) -> Value {
    json!({
        "sequence": sequence, "threadId": "thread:there", "title": "There",
        "attention": attention, "text": "Which **one**?", "clears": clears,
    })
}

#[tokio::test(flavor = "multi_thread")]
async fn another_server_is_heard_once_and_under_its_name() {
    let server = Server::start().await;
    let pass = async |is_whole: bool, items: Vec<Value>| {
        let input = json!({
            "environmentId": "build", "label": "Build box", "isWhole": is_whole, "items": items,
        });
        let now = decode(&json!(NOW), "time").unwrap();
        server
            .store
            .pass_attention(decode(&input, "input").unwrap(), now)
            .await
            .unwrap();
    };
    let mut live = server.subscribe(None);
    live.replay().await;
    pass(true, vec![passed(7, "question", None)]).await;
    let first = live.next().await;
    assert_eq!(said(&first), ("question", "thread:there", "Which one?"));
    assert_eq!(
        (&first["origin"], &first["originId"]),
        (&json!("Build box"), &json!("build"))
    );

    // Its app connected again, with the same request open.
    pass(true, vec![passed(7, "question", None)]).await;
    live.silent().await;
    pass(
        false,
        vec![passed(9, "finished", None), passed(10, "cleared", Some(7))],
    )
    .await;
    let (finished, cleared) = (live.next().await, live.next().await);
    assert_eq!(said(&finished).0, "finished");
    assert_eq!(said(&cleared).0, "cleared");
    assert_eq!(cleared["clears"], first["sequence"]);

    // Answered while no app was there to say so.
    pass(false, vec![passed(12, "approval", None)]).await;
    let approval = live.next().await;
    pass(true, Vec::new()).await;
    assert_eq!(live.next().await["clears"], approval["sequence"]);
    live.silent().await;
    assert_eq!(server.subscribe(None).replay().await.len(), 1);
}
