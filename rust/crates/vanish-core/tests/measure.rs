//! Numbers, not checks. Run by hand in release:
//! `cargo test --release -p vanish-core --test measure -- --ignored --nocapture`
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::time::Instant;

use serde_json::{Value, json};
use vanish_contracts::{OrchestrationV2AppThread, OrchestrationV2TurnItem};
use vanish_core::model::{DomainEvent, Records, Write};
use vanish_core::store::{Store, reads};
use vanish_core::testing::{Fixture, decode};
use vanish_db::Database;

/// A recorded thread and assistant message item to copy.
fn templates() -> (Value, Value) {
    let fixture = Fixture::load("writes").unwrap();
    let events = fixture.cases[0]["events"].as_array().unwrap();
    let payload =
        |kind: &str| events.iter().find(|event| event["type"] == kind).unwrap()["payload"].clone();
    (payload("thread.created"), payload("turn-item.updated"))
}

fn thread(template: &Value, id: &str) -> OrchestrationV2AppThread {
    let mut thread = template.clone();
    thread["id"] = json!(id);
    thread["lineage"]["rootThreadId"] = json!(id);
    decode(&thread, "thread").unwrap()
}

fn item(template: &Value, thread_id: &str, index: u64) -> OrchestrationV2TurnItem {
    let mut item = template.clone();
    item["id"] = json!(format!("item:{thread_id}:{index}"));
    item["messageId"] = json!(format!("message:{thread_id}:{index}"));
    item["threadId"] = json!(thread_id);
    item["ordinal"] = json!(index + 1);
    // About the size of a short answer.
    item["text"] = json!("A line of an answer that the agent gave. ".repeat(12));
    decode(&item, "item").unwrap()
}

async fn seed(store: &Store, id: &str, items: u64) {
    let (thread_template, item_template) = templates();
    let records = Records {
        threads: vec![thread(&thread_template, id)],
        turn_items: (0..items)
            .map(|index| item(&item_template, id, index))
            .collect(),
        ..Records::default()
    };
    store.transact(move |tx| tx.load(&records)).await.unwrap();
}

/// One batch of a streaming turn: the last item, grown 64 times.
fn batch(id: &str, items: u64, round: u64) -> Vec<DomainEvent> {
    let (_, template) = templates();
    let mut item = json!(item(&template, id, items - 1));
    item["status"] = json!("running");
    (0..64)
        .map(|step| {
            item["text"] = json!("word ".repeat(100 + usize::try_from(step).unwrap()));
            decode(
                &json!({
                    "id": format!("event:{id}:{round}:{step}"),
                    "type": "turn-item.updated",
                    "threadId": id,
                    "occurredAt": "2026-03-01T00:00:00.000Z",
                    "payload": item,
                }),
                "event",
            )
            .unwrap()
        })
        .collect()
}

/// Medians, taken in turns over a short and a long chat in one database, so that what else
/// the machine does falls on both alike.
#[tokio::test]
#[ignore = "a measurement"]
async fn streaming_commits() {
    const ROUNDS: u64 = 400;
    const CHATS: [(&str, u64); 2] = [("short", 50), ("long", 5_000)];
    let dir = tempfile::tempdir().unwrap();
    let db = Database::open(dir.path().join("store.sqlite")).unwrap();
    let store = Store::open(db).await.unwrap();
    for (id, items) in CHATS {
        seed(&store, id, items).await;
    }
    for (label, updates) in [("64 updates", 64), ("1 update", 1)] {
        let mut times = [Vec::new(), Vec::new()];
        for round in 0..ROUNDS {
            for (chat, (id, items)) in CHATS.into_iter().enumerate() {
                let mut events = batch(id, items, round * 2 + u64::from(updates == 1));
                events.truncate(updates);
                let write = Write {
                    events,
                    ..Write::default()
                };
                let start = Instant::now();
                store.transact(move |tx| tx.write(write)).await.unwrap();
                times[chat].push(start.elapsed().as_secs_f64() * 1000.0);
            }
        }
        for (mut times, (_, items)) in times.into_iter().zip(CHATS) {
            times.sort_by(f64::total_cmp);
            let (median, p90) = (times[times.len() / 2], times[times.len() * 9 / 10]);
            println!(
                "chat of {items} items, {label} a commit: median {median:.2} ms \
                 ({:.0} commits/s), p90 {p90:.2} ms",
                1000.0 / median
            );
        }
    }
}

#[tokio::test]
#[ignore = "a measurement"]
async fn open_a_large_database() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("store.sqlite");
    let db = Database::open(&path).unwrap();
    let store = Store::open(db).await.unwrap();
    let start = Instant::now();
    let mut lap = Instant::now();
    for index in 0..2_000 {
        seed(&store, &format!("thread-{index}"), 100).await;
        if index % 500 == 499 {
            println!(
                "threads {}..{}: {:?}",
                index - 499,
                index + 1,
                lap.elapsed()
            );
            lap = Instant::now();
        }
    }
    println!(
        "seeded 2,000 threads with 200,000 items in {:?}",
        start.elapsed()
    );
    store.close().await.unwrap();
    drop(store);
    println!(
        "database file: {} MB",
        std::fs::metadata(&path).unwrap().len() / 1_000_000
    );
    for attempt in 0..3 {
        let start = Instant::now();
        let store = Store::open(Database::open(&path).unwrap()).await.unwrap();
        let opened = start.elapsed();
        let unfinished = store.read(reads::recovery_thread_ids).await.unwrap();
        let recovered = start.elapsed();
        let id = vanish_contracts::ThreadId::new("thread-999").unwrap();
        let items = store
            .read(move |conn| reads::turn_items(conn, &id))
            .await
            .unwrap();
        println!(
            "open {attempt}: {opened:?}, recovery list ({}) at {recovered:?}, one chat of {} items at {:?}",
            unfinished.len(),
            items.len(),
            start.elapsed()
        );
        store.close().await.unwrap();
    }
}
