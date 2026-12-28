//! Speed and memory on a chat of 2,000 messages made from recorded ones:
//! `cargo run --release -p vanish-timeline --example bench`.

#![allow(clippy::unwrap_used, clippy::panic)]
#![allow(unsafe_code)]

#[path = "../tests/common/mod.rs"]
mod common;

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use serde_json::Value;
use vanish_contracts::{
    OrchestrationV2ProjectedTurnItem as Item, OrchestrationV2ThreadProjection as Projection,
};
use vanish_timeline::{ChatContext, Settings, Timeline};

/// Counts live heap bytes and allocations, including temporary ones.
struct Counting;

static LIVE: AtomicUsize = AtomicUsize::new(0);
static ALLOCATIONS: AtomicUsize = AtomicUsize::new(0);

// SAFETY: every call goes to the system allocator unchanged.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        LIVE.fetch_add(layout.size(), Ordering::Relaxed);
        ALLOCATIONS.fetch_add(1, Ordering::Relaxed);
        // SAFETY: the caller's contract is passed on.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        LIVE.fetch_sub(layout.size(), Ordering::Relaxed);
        // SAFETY: the caller's contract is passed on.
        unsafe { System.dealloc(pointer, layout) }
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

fn messages(chat: &Value) -> usize {
    chat["visibleTurnItems"].as_array().map_or(0, |rows| {
        rows.iter()
            .filter(|row| {
                matches!(
                    row["item"]["type"].as_str(),
                    Some("user_message" | "assistant_message")
                )
            })
            .count()
    })
}

/// A chat of at least `wanted` messages whose newest answer is streaming.
fn chat(wanted: usize) -> (Value, Value) {
    let (cases, _) = common::cases();
    let recordings: Vec<Value> = cases
        .into_iter()
        .filter(|case| case.name.ends_with(" full"))
        .map(|case| case.projection)
        .filter(|chat| messages(chat) > 0)
        .collect();
    let mut chosen = Vec::new();
    let mut total = 0;
    for chat in recordings.iter().cycle() {
        total += messages(chat);
        chosen.push(chat.clone());
        if total + 1 >= wanted {
            break;
        }
    }
    let mut joined = common::join(&chosen);
    let rows = joined["visibleTurnItems"].as_array().unwrap();
    let mut answer = rows
        .iter()
        .rev()
        .find(|row| row["item"]["type"] == "assistant_message")
        .unwrap()
        .clone();
    let newest = rows.last().unwrap()["item"]["ordinal"].as_u64().unwrap();
    let run = joined["runs"].as_array().unwrap().last().unwrap()["id"].clone();
    for (key, value) in [
        ("id", Value::from("bench-answer")),
        ("messageId", "bench-answer".into()),
        ("runId", run.clone()),
        ("ordinal", (newest + 1).into()),
        ("status", "running".into()),
        ("streaming", true.into()),
        ("completedAt", Value::Null),
        ("text", "".into()),
    ] {
        answer["item"][key] = value;
    }
    answer["sourceItemId"] = "bench-answer".into();
    let last = joined["runs"].as_array_mut().unwrap().last_mut().unwrap();
    last["status"] = "running".into();
    last["completedAt"] = Value::Null;
    joined["visibleTurnItems"]
        .as_array_mut()
        .unwrap()
        .push(answer.clone());
    (joined, answer)
}

fn report(what: &str, mut samples: Vec<Duration>) {
    samples.sort_unstable();
    let at = |share: usize| samples[(samples.len() - 1) * share / 100];
    println!(
        "{what}: median {:?}, 95th {:?}, 99th {:?}, worst {:?} ({} samples)",
        at(50),
        at(95),
        at(99),
        at(100),
        samples.len()
    );
}

fn timed<T>(samples: &mut Vec<Duration>, run: impl FnOnce() -> T) -> T {
    let start = Instant::now();
    let out = run();
    samples.push(start.elapsed());
    out
}

fn main() {
    let (joined, answer) = chat(2_000);
    let projection: Projection = serde_json::from_value(joined.clone()).unwrap();
    let context = ChatContext::from_projection(&projection);
    let items = projection.visible_turn_items.len();
    let settings = Settings {
        time_zone: "Europe/London".into(),
        workspace_root: Some("/repo".into()),
        ..Settings::default()
    };

    let mut first = Vec::with_capacity(50);
    let mut copies = Vec::with_capacity(50);
    let mut allocations = 0;
    let mut kept = 0;
    for _ in 0..50 {
        let before = LIVE.load(Ordering::Relaxed);
        let started = ALLOCATIONS.load(Ordering::Relaxed);
        let timeline = timed(&mut first, || {
            let (input, chat_context) = timed(&mut copies, || {
                (projection.visible_turn_items.clone(), context.clone())
            });
            let mut timeline = Timeline::new(settings.clone()).unwrap();
            timeline.load(input, chat_context);
            std::hint::black_box(timeline.rows().first().unwrap());
            timeline
        });
        allocations += ALLOCATIONS.load(Ordering::Relaxed) - started;
        kept = LIVE.load(Ordering::Relaxed) - before;
        drop(std::hint::black_box(timeline));
    }

    let mut timeline = Timeline::new(settings.clone()).unwrap();
    timeline.load(projection.visible_turn_items.clone(), context.clone());
    println!(
        "{} messages, {items} items, {} rows, {:.1} MB held (items included)",
        messages(&joined),
        timeline.rows().len(),
        kept as f64 / 1e6
    );
    println!("{} allocations per open", allocations / first.len());
    report("copy projected items and context", copies);
    report("open through first row, including copies", first);

    let mut appends = Vec::new();
    for _ in 0..10 {
        let empty: Item = serde_json::from_value(answer.clone()).unwrap();
        timeline.upsert_item(empty);
        // 1,000 chunks of 20 bytes: a 20 kB answer.
        for _ in 0..1_000 {
            let update = timed(&mut appends, || {
                timeline.append_text("bench-answer", "twenty bytes of text")
            });
            assert!(update.appended.is_some(), "{update:?}");
        }
    }
    report("append to the streaming answer", appends);

    // A tool call of the newest turn changes.
    let mut call = answer.clone();
    call["sourceItemId"] = "bench-call".into();
    call["item"] = serde_json::json!({
        "id": "bench-call",
        "threadId": answer["item"]["threadId"],
        "runId": answer["item"]["runId"],
        "nodeId": null,
        "providerThreadId": null,
        "providerTurnId": null,
        "nativeItemRef": null,
        "parentItemId": null,
        "ordinal": answer["item"]["ordinal"].as_u64().unwrap() + 1,
        "status": "running",
        "title": null,
        "startedAt": answer["item"]["startedAt"],
        "completedAt": null,
        "updatedAt": answer["item"]["updatedAt"],
        "type": "command_execution",
        "input": "cargo test",
        "output": "",
    });
    let mut changes = Vec::new();
    for round in 0..1_000 {
        call["item"]["output"] = format!("line {round}").into();
        let item: Item = serde_json::from_value(call.clone()).unwrap();
        timed(&mut changes, || timeline.upsert_item(item));
    }
    report("one tool call changes", changes);
    // A thought of the newest turn streams.
    let mut thought = call.clone();
    thought["sourceItemId"] = "bench-thought".into();
    thought["item"]["id"] = "bench-thought".into();
    thought["item"]["ordinal"] = (answer["item"]["ordinal"].as_u64().unwrap() + 2).into();
    thought["item"]["type"] = "reasoning".into();
    thought["item"]["text"] = "Looking at it. ".into();
    thought["item"]["streaming"] = true.into();
    let thought: Item = serde_json::from_value(thought).unwrap();
    let mut thoughts = Vec::new();
    for _ in 0..10 {
        timeline.upsert_item(thought.clone());
        // 200 chunks of 20 bytes: a 4 kB thought.
        for _ in 0..200 {
            timed(&mut thoughts, || {
                timeline.append_text("bench-thought", "twenty bytes of text")
            });
        }
    }
    report("append to a streaming thought", thoughts);

    let mut reloads = Vec::new();
    for _ in 0..20 {
        timed(&mut reloads, || {
            timeline.load(projection.visible_turn_items.clone(), context.clone())
        });
    }
    report("the same chat loaded again, including copies", reloads);

    // What the client sends when a call starts: the item, the runs around it, the state of the send.
    let mut starts = Vec::new();
    for round in 0..200_u64 {
        let mut started = call.clone();
        started["sourceItemId"] = format!("bench-start-{round}").into();
        started["item"]["id"] = format!("bench-start-{round}").into();
        started["item"]["ordinal"] =
            (answer["item"]["ordinal"].as_u64().unwrap() + 10 + round).into();
        let item: Item = serde_json::from_value(started).unwrap();
        timed(&mut starts, || {
            let batch = timeline.begin();
            timeline.upsert_item(item);
            timeline.change_context(|context| context.has_more_history = round % 2 == 0);
            timeline.finish(batch)
        });
    }
    report("a new tool call and a new context", starts);
}
