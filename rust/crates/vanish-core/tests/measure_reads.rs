//! What the package promises about speed, measured. Ignored by default:
//! `cargo test --release -p vanish-core --test measure_reads -- --ignored --nocapture`.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use vanish_contracts::ThreadId;
use vanish_core::model::Write;
use vanish_core::read;
use vanish_core::store::Store;
use vanish_core::streams::{CoreStreams, Live, testing};
use vanish_core::testing::{Fixture, decode};

mod common;
use common::{apply_batch, empty_store, env};

const NOW: &str = "2026-01-01T00:00:00.000Z";
const THREADS: usize = 2000;
const RUNS: usize = 500;
const ITEMS_PER_RUN: usize = 10;

struct Templates(Vec<Value>);

impl Templates {
    fn load() -> Self {
        let mut found = std::collections::BTreeMap::new();
        for case in &Fixture::load("projections").unwrap().cases {
            for batch in case["batches"].as_array().unwrap() {
                for stored in batch["events"].as_array().into_iter().flatten() {
                    let event = &stored["event"];
                    if event["payload"]["lineage"]["relationshipToParent"].is_null() {
                        let key = format!(
                            "{}:{}",
                            event["type"].as_str().unwrap(),
                            event["payload"]["type"].as_str().unwrap_or_default()
                        );
                        found.entry(key).or_insert_with(|| event.clone());
                    }
                }
            }
        }
        Self(found.into_values().collect())
    }

    fn event(&self, kind: &str, item: &str, thread: &str, fields: Value) -> Value {
        let mut event = self
            .0
            .iter()
            .find(|event| {
                event["type"] == kind && (item.is_empty() || event["payload"]["type"] == item)
            })
            .unwrap_or_else(|| panic!("no recorded {kind} {item}"))
            .clone();
        event["threadId"] = thread.into();
        event["occurredAt"] = NOW.into();
        let payload = event["payload"].as_object_mut().unwrap();
        if payload.contains_key("threadId") {
            payload.insert("threadId".into(), thread.into());
        }
        let Value::Object(fields) = fields else {
            panic!("fields");
        };
        payload.extend(fields);
        event
    }

    fn thread(&self, id: &str) -> Value {
        let lineage = json!({
            "parentThreadId": null, "relationshipToParent": null, "rootThreadId": id,
        });
        self.event(
            "thread.created",
            "",
            id,
            json!({ "id": id, "title": format!("Chat {id}"), "lineage": lineage }),
        )
    }

    fn run(&self, thread: &str, run: usize, status: &str) -> Value {
        self.event(
            "run.updated",
            "",
            thread,
            json!({
                "id": format!("run:{thread}:{run}"), "ordinal": run + 1, "status": status,
                "userMessageId": format!("message:{thread}:{run}:user"),
                "completedAt": NOW, "rootNodeId": format!("node:{thread}:{run}"),
            }),
        )
    }

    fn message(&self, thread: &str, run: usize, role: &str, text: &str, streaming: bool) -> Value {
        self.event(
            "message.updated",
            "",
            thread,
            json!({
                "id": format!("message:{thread}:{run}:{role}"), "runId": format!("run:{thread}:{run}"),
                "role": role, "createdBy": if role == "user" { "user" } else { "agent" },
                "text": text, "streaming": streaming,
            }),
        )
    }

    fn item(&self, kind: &str, thread: &str, run: usize, n: usize, fields: Value) -> Value {
        let mut event = self.event(
            "turn-item.updated",
            kind,
            thread,
            json!({
                "id": format!("item:{thread}:{run}:{n}"), "runId": format!("run:{thread}:{run}"),
                "nodeId": format!("node:{thread}:{run}"), "ordinal": run * 100 + n + 1,
                "status": "completed",
            }),
        );
        let payload = event["payload"].as_object_mut().unwrap();
        let Value::Object(fields) = fields else {
            panic!("fields");
        };
        payload.extend(fields);
        event
    }

    /// One turn: the question, then commands and prose in turn.
    fn turn(&self, thread: &str, run: usize, items: usize) -> Vec<Value> {
        let question = format!("Please look at module {run} and fix the failing tests");
        let answer = "The parser dropped the last token; the fix is in place. ".repeat(12);
        let mut events = vec![
            self.run(thread, run, "completed"),
            self.message(thread, run, "user", &question, false),
            self.item(
                "user_message",
                thread,
                run,
                0,
                json!({ "messageId": format!("message:{thread}:{run}:user"), "text": question }),
            ),
        ];
        for n in 1..items {
            events.push(if n % 2 == 1 {
                self.item(
                    "command_execution",
                    thread,
                    run,
                    n,
                    json!({ "input": "cargo test", "output": "test result: ok\n".repeat(60) }),
                )
            } else {
                self.item(
                    "assistant_message",
                    thread,
                    run,
                    n,
                    json!({ "text": answer }),
                )
            });
        }
        events.push(self.message(thread, run, "assistant", &answer, false));
        events
    }
}

async fn commit(store: &Store, events: Vec<Value>) {
    let events = events
        .iter()
        .map(|event| decode(event, "event").unwrap())
        .collect();
    let write = Write {
        events,
        now: Some(decode(&json!(NOW), "time").unwrap()),
        ..Write::default()
    };
    store.transact(move |tx| tx.write(write)).await.unwrap();
}

fn median(mut times: Vec<Duration>) -> String {
    times.sort();
    format!(
        "{:.2} ms (worst {:.2})",
        times[times.len() / 2].as_secs_f64() * 1000.0,
        times.last().unwrap().as_secs_f64() * 1000.0
    )
}

/// Time and size of a subscription until it says it is up to date.
async fn open(streams: &Arc<CoreStreams>, tag: &str, input: &Value) -> (Duration, usize) {
    let started = Instant::now();
    let (task, mut values) = testing::call(Arc::clone(streams), tag, input);
    let mut bytes = 0;
    loop {
        let value = values.recv().await.expect("an item");
        bytes += value.get().len();
        if value.get().contains(r#""kind":"synchronized""#) {
            break;
        }
    }
    let elapsed = started.elapsed();
    task.abort();
    (elapsed, bytes)
}

async fn measure(name: &str, streams: &Arc<CoreStreams>, tag: &str, input: Value) {
    let mut times = Vec::new();
    let mut bytes = 0;
    for _ in 0..21 {
        let (time, size) = open(streams, tag, &input).await;
        times.push(time);
        bytes = size;
    }
    println!("{name}: {}, {} KB", median(times), bytes / 1024);
}

fn thread_input(thread: &str) -> Value {
    json!({
        "threadId": thread, "requestCompletionMarker": true, "acceptBoundedSnapshot": true,
        "acceptCompactIds": true, "acceptPrunedOffWindowMessages": true, "acceptTextDeltas": true,
    })
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "a measurement, not a check"]
async fn open_times() {
    let templates = Templates::load();
    let t = &templates;
    let (_dir, store) = empty_store().await;
    let streams = Arc::new(CoreStreams::new(
        env(store.clone()),
        Arc::new(Live::default()),
    ));
    // Search leaves out the chats of a project that is not there.
    let mut project = Fixture::load("projections")
        .unwrap()
        .cases
        .iter()
        .flat_map(|case| case["batches"].as_array().unwrap())
        .flat_map(|batch| batch["project"].as_array().into_iter().flatten())
        .find(|event| event["type"] == "project.created")
        .expect("a recorded project")
        .clone();
    project["payload"]["projectId"] = t.thread("thread:0")["payload"]["projectId"].clone();
    apply_batch(&store, &json!({ "project": [project] }), &mut 0)
        .await
        .unwrap();
    let started = Instant::now();
    for block in 0..THREADS / 100 {
        let mut events = Vec::new();
        for n in 0..100 {
            let id = format!("thread:{}", block * 100 + n);
            events.push(t.thread(&id));
            events.extend(t.turn(&id, 0, 4));
        }
        commit(&store, events).await;
    }
    commit(&store, vec![t.thread("thread:big")]).await;
    for block in 0..RUNS / 10 {
        let events = (0..10)
            .flat_map(|n| t.turn("thread:big", block * 10 + n, ITEMS_PER_RUN))
            .collect();
        commit(&store, events).await;
    }
    println!("filled in {:.0} s", started.elapsed().as_secs_f64());
    // For looking at the database afterwards.
    if let Ok(keep) = std::env::var("KEEP") {
        for file in std::fs::read_dir(_dir.path()).unwrap().flatten() {
            std::fs::copy(
                file.path(),
                std::path::Path::new(&keep).join(file.file_name()),
            )
            .unwrap();
        }
    }

    measure(
        "shell list, 2001 threads",
        &streams,
        "orchestration.subscribeShell",
        json!({
            "requestCompletionMarker": true, "compactShell": true, "compactIds": true,
            "acceptShellDeltas": true,
        }),
    )
    .await;
    measure(
        "open a chat of 5000 items (newest window)",
        &streams,
        "orchestration.subscribeThread",
        thread_input("thread:big"),
    )
    .await;
    measure(
        "open a chat of 3 items",
        &streams,
        "orchestration.subscribeThread",
        thread_input("thread:1"),
    )
    .await;
    let head = store
        .read(|conn| vanish_core::store::reads::latest_sequence(conn, None))
        .await
        .unwrap();
    let mut input = thread_input("thread:big");
    input["afterSequence"] = head.into();
    measure(
        "resume the chat, nothing missed",
        &streams,
        "orchestration.subscribeThread",
        input,
    )
    .await;

    for (name, query) in [("rare", "module 137"), ("common", "failing tests")] {
        let mut times = Vec::new();
        for _ in 0..9 {
            let started = Instant::now();
            let found = store
                .read(move |conn| read::search_threads(conn, query, 20, None))
                .await
                .unwrap();
            times.push(started.elapsed());
            assert!(!found.matches.is_empty());
        }
        println!("search all chats, {name} words: {}", median(times));
    }

    // A streaming answer: what one more piece costs a subscriber, and a commit on a long chat
    // beside a short one.
    let long = "word ".repeat(4000);
    let (task, mut values) = testing::call(
        Arc::clone(&streams),
        "orchestration.subscribeThread",
        &thread_input("thread:big"),
    );
    while !values
        .recv()
        .await
        .expect("an item")
        .get()
        .contains("synchronized")
    {}
    let mut sizes = Vec::new();
    let mut waits = Vec::new();
    for step in 0..12 {
        let text = format!("{long}{}", "more words here ".repeat(step));
        let event = t.message("thread:big", RUNS - 1, "assistant", &text, true);
        let started = Instant::now();
        commit(&store, vec![event]).await;
        let value = values.recv().await.expect("an item");
        waits.push(started.elapsed());
        sizes.push(value.get().len());
    }
    task.abort();
    println!(
        "streaming answer of {} KB: {} bytes per piece sent, commit to receipt {} (50 ms of it is the gathering window)",
        long.len() / 1024,
        sizes.last().unwrap(),
        median(waits)
    );

    for (name, thread, run) in [("5000", "thread:big", RUNS - 1), ("3", "thread:1", 0)] {
        let mut times = Vec::new();
        for step in 0..21 {
            let event = t.item(
                "command_execution",
                thread,
                run,
                1,
                json!({ "input": "cargo test", "output": format!("line {step}"), "status": "running" }),
            );
            let started = Instant::now();
            commit(&store, vec![event]).await;
            times.push(started.elapsed());
        }
        println!(
            "commit one item update on a chat of {name} items: {}",
            median(times)
        );
    }

    let big = ThreadId::new("thread:big").unwrap();
    let started = Instant::now();
    let full = store
        .read(move |conn| read::wire_thread_projection(conn, &big))
        .await
        .unwrap()
        .unwrap();
    println!(
        "whole projection of the long chat ({} items): {:.1} ms",
        full.turn_items.len(),
        started.elapsed().as_secs_f64() * 1000.0
    );
}
