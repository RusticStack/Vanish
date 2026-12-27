//! `orchestration.subscribeAttention` has no recording: these are its rules, one commit at a time.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};
use tokio::sync::mpsc::UnboundedReceiver;
use tokio::sync::watch;
use tokio::time::Instant;
use vanish_contracts::DateTimeUtc;
use vanish_core::model::{AtComputer, Write};
use vanish_core::read::thread_shell;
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

    fn visit(&self, thread: &str) -> Value {
        let fields = json!({ "lastVisitedAt": NOW });
        self.event("thread.visit-recorded", "", thread, &fields)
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
    store: Store,
    streams: Arc<CoreStreams>,
    at_computer: watch::Sender<AtComputer>,
}

impl Server {
    async fn start() -> Self {
        let store = empty_store().await;
        let at_computer = watch::Sender::default();
        let streams = CoreStreams::new(env(store.clone()), Arc::new(Live::default()));
        Self {
            store,
            streams: Arc::new(streams.with_user_at_computer(at_computer.subscribe())),
            at_computer,
        }
    }

    /// The user is at a computer until then, and used it last at the time all events have.
    fn user_is_there(&self, until: Instant) {
        let used = decode::<DateTimeUtc>(&json!(NOW), "time").unwrap();
        self.at_computer.send_replace(AtComputer {
            until: Some(until),
            used: used.epoch_millis(),
        });
    }

    fn user_leaves(&self) {
        self.at_computer.send_modify(|here| here.until = None);
    }

    async fn commit(&self, events: Vec<Value>) {
        self.commit_at(NOW, events).await;
    }

    async fn commit_at(&self, now: &str, events: Vec<Value>) {
        let events = events
            .iter()
            .map(|event| decode(event, "event").unwrap())
            .collect();
        let write = Write {
            events,
            now: Some(decode(&json!(now), "time").unwrap()),
            ..Write::default()
        };
        self.store
            .transact(move |tx| tx.write(write))
            .await
            .unwrap();
    }

    fn subscribe(&self, after: Option<u64>) -> Subscriber {
        self.ask(&after.map_or_else(|| json!({}), |after| json!({ "afterSequence": after })))
    }

    /// A phone in the pocket.
    fn phone(&self, after: u64) -> Subscriber {
        self.ask(&json!({ "afterSequence": after, "whileAway": true }))
    }

    fn ask(&self, input: &Value) -> Subscriber {
        let (_task, values) = testing::call(
            Arc::clone(&self.streams),
            "orchestration.subscribeAttention",
            input,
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
    // Somebody else opens the thread and has seen how the run ended. The question still waits.
    server.commit(vec![t.visit("thread:main")]).await;
    assert_eq!(phone.next().await["clears"], sequence(&finished));
    server
        .commit(vec![t.secret("thread:main", "item:secret", "completed")])
        .await;
    assert_eq!(phone.next().await["clears"], sequence(&question));
    server
        .commit(vec![t.run("thread:main", "run:3", "completed")])
        .await;
    let last = phone.next().await;
    let archived = json!({ "id": "thread:main" });
    server
        .commit(vec![t.event(
            "thread.archived",
            "",
            "thread:main",
            &archived,
        )])
        .await;
    assert_eq!(phone.next().await["clears"], sequence(&last));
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
async fn the_list_has_the_first_words_of_what_waits() {
    let t = &Templates::load();
    let server = Server::start().await;
    let listed = async || {
        let shell = server.store.read(|conn| {
            vanish_core::read::thread_shell(conn, &decode(&json!("thread:main"), "id").unwrap())
        });
        let shell = shell.await.unwrap();
        json!(shell)["pendingRuntimeRequest"]["text"].clone()
    };
    let item = |kind: &str, id: &str, fields: Value| {
        let mut event = t.event("turn-item.updated", kind, "thread:main", &fields);
        event["payload"]["id"] = json!(format!("item:{id}"));
        event["payload"]["requestId"] = json!(id);
        event["payload"]["status"] = "waiting".into();
        event
    };
    let long = format!("cargo test\n    -p app {}", "x".repeat(500));
    server
        .commit(vec![
            t.thread("thread:main", "Fix the build", None),
            t.request("thread:main", "request:1", "command", "pending"),
            item(
                "approval_request",
                "request:1",
                json!({ "prompt": long, "ordinal": 1 }),
            ),
        ])
        .await;
    let words = listed().await;
    let words = words.as_str().unwrap();
    assert!(words.starts_with("cargo test -p app xx"), "{words}");
    assert_eq!(words.len(), 120);

    let question = json!({
        "questions": [{ "id": "q", "header": "Port", "question": "Which port?", "options": [] }],
        "ordinal": 2,
    });
    server
        .commit(vec![
            t.request("thread:main", "request:1", "command", "resolved"),
            t.request("thread:main", "request:2", "user_input", "pending"),
            item("user_input_request", "request:2", question),
        ])
        .await;
    assert_eq!(listed().await, "Which port?");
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
async fn an_end_at_a_refused_call_asks_for_the_user() {
    let templates = Templates::load();
    let t = &templates;
    let server = Server::start().await;
    server
        .commit(vec![
            t.thread("thread:main", "Main", None),
            t.thread("thread:child", "Child", Some("subagent")),
        ])
        .await;
    let mut phone = server.subscribe(None);
    phone.replay().await;
    let mut child = t.run("thread:child", "run:child", "completed");
    child["payload"]["permissionDenied"] = true.into();
    let mut run = t.run("thread:main", "run:1", "completed");
    run["payload"]["permissionDenied"] = true.into();
    let answer = t.answer("thread:main", "run:1", "I could not push.", false);
    server.commit(vec![child, answer, run]).await;
    let blocked = phone.next().await;
    assert_eq!(
        said(&blocked),
        ("question", "thread:main", "I could not push.")
    );
    let main = decode(&json!("thread:main"), "thread id").unwrap();
    let shell = server.store.read(move |conn| thread_shell(conn, &main));
    let shell = json!(shell.await.unwrap());
    assert_eq!(shell["latestRunPermissionDenied"], true);
    // Nobody can answer it, so whoever opened the thread has seen all there is.
    server.commit(vec![t.visit("thread:main")]).await;
    assert_eq!(phone.next().await["clears"], sequence(&blocked));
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

/// Everything a phone may be told, on the way of the user from the computer to the door.
#[tokio::test(flavor = "multi_thread")]
async fn a_phone_hears_what_still_needs_the_user_when_they_leave_the_computer() {
    let templates = Templates::load();
    let t = &templates;
    let server = Server::start().await;
    server
        .commit(vec![
            t.thread("thread:main", "Main", None),
            t.thread("thread:other", "Other", None),
        ])
        .await;
    let mut desktop = server.subscribe(None);
    let start = sequence(&desktop.replay().await[0]);
    let mut phone = server.phone(start);
    phone.replay().await;
    let later = "2026-01-01T00:00:01.000Z";

    // Answered, opened or seen at the computer: the phone never hears of it.
    server.user_is_there(Instant::now() + Duration::from_secs(3600));
    let request = |status: &str| t.request("thread:main", "request:1", "command", status);
    server.commit(vec![request("pending")]).await;
    server.commit(vec![request("resolved")]).await;
    server
        .commit(vec![t.run("thread:main", "run:failed", "failed")])
        .await;
    server.commit(vec![t.visit("thread:main")]).await;
    server
        .commit(vec![t.run("thread:main", "run:seen", "completed")])
        .await;
    // Nobody dealt with these, and the last run ended after the window was used.
    let question = t.request("thread:other", "request:2", "user_input", "pending");
    server.commit(vec![question]).await;
    server
        .commit(vec![t.run("thread:main", "run:limit", "failed")])
        .await;
    server
        .commit_at(later, vec![t.run("thread:other", "run:late", "completed")])
        .await;
    let mut told = Vec::new();
    while told.len() < 8 {
        told.push(desktop.next().await);
    }
    let all: Vec<_> = told.iter().map(|item| said(item).0).collect();
    let (first, rest) = all.split_at(5);
    assert_eq!(
        first,
        ["approval", "cleared", "failed", "cleared", "finished"]
    );
    assert_eq!(rest, ["question", "failed", "finished"]);

    // A connection that starts anew keeps its place in front of what waits.
    let replayed = server.phone(start).replay().await;
    assert_eq!(replayed.len(), 1, "{replayed:?}");
    let place = sequence(&replayed[0]);
    assert!(place < sequence(&told[5]));

    let mut again = server.phone(place);
    again.replay().await;
    server.user_leaves();
    for phone in [&mut phone, &mut again] {
        for item in &told[5..] {
            assert_eq!(phone.next().await, *item);
        }
    }

    // Away: at once, and only once.
    server
        .commit_at(later, vec![t.run("thread:main", "run:away", "completed")])
        .await;
    assert_eq!(
        sequence(&phone.next().await),
        sequence(&desktop.next().await)
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_computer_that_says_nothing_more_counts_as_left() {
    let templates = Templates::load();
    let t = &templates;
    let server = Server::start().await;
    server
        .commit(vec![t.thread("thread:main", "Main", None)])
        .await;
    let mut phone = server.phone(0);
    phone.replay().await;
    let until = Instant::now() + Duration::from_millis(400);
    server.user_is_there(until);
    server
        .commit(vec![t.request(
            "thread:main",
            "request:1",
            "command",
            "pending",
        )])
        .await;
    assert_eq!(said(&phone.next().await).0, "approval");
    assert!(Instant::now() >= until, "said while the user was there");
}
