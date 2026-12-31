//! What a text that grows costs on disk, counted in the pages each commit adds to the write-ahead
//! log. Reconnecting readers recover the latest text from those same rows.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::PathBuf;

use serde_json::{Value, json};
use vanish_contracts::{DateTimeUtc, ThreadId};
use vanish_core::model::{DomainEvent, EventExt as _, Records, Write};
use vanish_core::store::{Store, reads};
use vanish_core::testing::{Fixture, decode, folder};
use vanish_db::Database;
use vanish_db::rusqlite::Connection;

mod common;

const PAGE: usize = 4096;
const LOG_HEADER: usize = 32;
const FRAME_HEADER: usize = 24;
const START: i64 = 1_772_323_200_000;

struct Chat {
    path: PathBuf,
    store: Store,
    /// Empties the log between commits.
    other: Connection,
    message: Value,
    item: Value,
    commits: i64,
}

impl Chat {
    /// A chat with a run at work and two hundred earlier items.
    async fn open() -> Self {
        let fixture = Fixture::load("writes").unwrap();
        let events = fixture.cases[0]["events"].as_array().unwrap().clone();
        let payload = |kind: &str| {
            events.iter().find(|event| event["type"] == kind).unwrap()["payload"].clone()
        };
        let mut thread = payload("thread.created");
        thread["id"] = json!("chat");
        thread["lineage"]["rootThreadId"] = json!("chat");
        let start = DateTimeUtc::from_epoch_millis(START).unwrap();
        let run = json!({
            "id": "run", "threadId": "chat", "ordinal": 1, "status": "running",
            "providerInstanceId": "codex", "modelSelection": thread["modelSelection"],
            "providerThreadId": null, "userMessageId": "message:user", "rootNodeId": null,
            "activeAttemptId": null, "requestedAt": start, "startedAt": start,
            "completedAt": null, "checkpointId": null, "contextHandoffId": null,
        });
        let mut message = payload("message.updated");
        message["threadId"] = json!("chat");
        message["runId"] = json!("run");
        message["role"] = json!("assistant");
        message["createdBy"] = json!("agent");
        let mut item = payload("turn-item.updated");
        item["threadId"] = json!("chat");
        item["runId"] = json!("run");
        item["type"] = json!("assistant_message");
        item["streaming"] = json!(false);
        item["createdBy"] = json!("agent");
        let mut records = Records {
            threads: vec![decode(&thread, "thread").unwrap()],
            runs: vec![decode(&run, "run").unwrap()],
            ..Records::default()
        };
        for index in 0..200 {
            let mut item = item.clone();
            item["id"] = json!(format!("item:old:{index}"));
            item["messageId"] = json!(format!("message:old:{index}"));
            item["ordinal"] = json!(1_000_001 + index);
            item["text"] = json!("A line of an answer. ".repeat(20));
            records.turn_items.push(decode(&item, "item").unwrap());
            let mut message = message.clone();
            message["id"] = json!(format!("message:old:{index}"));
            message["text"] = json!("A line of an answer. ".repeat(20));
            records.messages.push(decode(&message, "message").unwrap());
        }
        let path = folder().unwrap().join("store.sqlite");
        let store = Store::open(Database::open(&path).unwrap()).await.unwrap();
        store.transact(move |tx| tx.load(&records)).await.unwrap();
        let other = Connection::open(&path).unwrap();
        Self {
            path,
            store,
            other,
            message,
            item,
            commits: 0,
        }
    }

    fn event(
        &self,
        kind: &str,
        number: usize,
        mut payload: Value,
        text: &str,
        streaming: bool,
    ) -> DomainEvent {
        let at = DateTimeUtc::from_epoch_millis(START + self.commits * 800).unwrap();
        payload["text"] = json!(text);
        payload["streaming"] = json!(streaming);
        payload["updatedAt"] = json!(at);
        decode(
            &json!({
                "id": format!("event:{}:{number}", self.commits),
                "type": kind,
                "threadId": "chat",
                "runId": "run",
                "occurredAt": at,
                "payload": payload,
            }),
            "event",
        )
        .unwrap()
    }

    /// What an adapter sends of an answer or a thought when some of it has arrived.
    fn snapshot(&mut self, kind: Kind, text: &str, streaming: bool) -> Vec<DomainEvent> {
        self.commits += 1;
        let mut item = self.item.clone();
        item["id"] = json!("item:new");
        item["status"] = json!(if streaming { "running" } else { "completed" });
        match kind {
            Kind::Answer => {
                let mut message = self.message.clone();
                message["id"] = json!("message:new");
                item["messageId"] = json!("message:new");
                vec![
                    self.event("message.updated", 0, message, text, streaming),
                    self.event("turn-item.updated", 1, item, text, streaming),
                ]
            }
            Kind::Thought => {
                item.as_object_mut().unwrap().remove("messageId");
                item["type"] = json!("reasoning");
                vec![self.event("turn-item.updated", 0, item, text, streaming)]
            }
        }
    }

    /// Commits the events and gives how many pages that wrote.
    async fn write(&self, events: Vec<DomainEvent>) -> usize {
        let done = |_: &vanish_db::rusqlite::Row<'_>| Ok(());
        self.other
            .query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], done)
            .unwrap();
        let write = Write {
            events,
            ..Write::default()
        };
        self.store
            .transact(move |tx| tx.write(write))
            .await
            .unwrap();
        let mut log = self.path.clone().into_os_string();
        log.push("-wal");
        let length = usize::try_from(std::fs::metadata(log).unwrap().len()).unwrap();
        (length - LOG_HEADER) / (FRAME_HEADER + PAGE)
    }

    /// The text in the row of what grows, as another program would find it after a kill.
    fn stored(&self, kind: Kind) -> String {
        let sql = match kind {
            Kind::Answer => "SELECT body FROM messages WHERE id = 'message:new'",
            Kind::Thought => "SELECT body FROM items WHERE id = 'item:new'",
        };
        let body: String = self.other.query_row(sql, [], |row| row.get(0)).unwrap();
        let row: Value = serde_json::from_str(&body).unwrap();
        row["text"].as_str().unwrap().to_owned()
    }
}

#[derive(Debug, Clone, Copy)]
enum Kind {
    Answer,
    Thought,
}

#[tokio::test]
async fn each_piece_of_a_growing_text_costs_a_few_pages() {
    const PIECES: usize = 150;
    let mut costs = Vec::new();
    for kind in [Kind::Answer, Kind::Thought] {
        let mut chat = Chat::open().await;
        let mut text = String::new();
        let mut pages = 0;
        for _ in 0..PIECES {
            text.push_str(&"twelve bytes".repeat(25));
            text.push_str("\n\n");
            let events = chat.snapshot(kind, &text, true);
            pages += chat.write(events).await;
            assert_eq!(chat.stored(kind), text);
        }
        let events = chat.snapshot(kind, &text, false);
        pages += chat.write(events).await;
        assert_eq!(chat.stored(kind), text);
        costs.push((kind, pages / PIECES));
    }
    assert!(costs.iter().all(|(_, pages)| *pages <= 10), "{costs:?}");
}

#[tokio::test]
async fn events_of_a_growing_text_are_read_with_the_text() {
    for kind in [Kind::Answer, Kind::Thought] {
        let mut chat = Chat::open().await;
        for text in ["One.", "One. Two.", "One. Two. Three."] {
            let events = chat.snapshot(kind, text, true);
            chat.write(events).await;
        }
        let read = chat
            .store
            .read(|conn| reads::events_after(conn, None, 0, None, 100))
            .await
            .unwrap();
        assert!(!read.is_empty());
        for stored in read {
            let event = serde_json::to_value(&stored.event).unwrap();
            assert_eq!(event["payload"]["text"], "One. Two. Three.");
        }
    }
}

#[tokio::test]
async fn the_time_of_a_chat_is_right_once_the_text_is_whole() {
    let mut chat = Chat::open().await;
    let mut seen = Vec::new();
    for streaming in [true, true, false] {
        let events = chat.snapshot(Kind::Answer, "One.", streaming);
        let at = events[0].occurred_at();
        chat.write(events).await;
        let thread = chat
            .store
            .read(|conn| reads::thread(conn, &ThreadId::new("chat").unwrap()))
            .await
            .unwrap()
            .unwrap();
        seen.push(thread.updated_at == at);
    }
    assert_eq!(seen, [true, false, true]);
}

fn resume(
    chat: &Chat,
    after: u64,
) -> (
    tokio::task::JoinHandle<vanish_rpc::Exit>,
    tokio::sync::mpsc::UnboundedReceiver<vanish_rpc::Json>,
) {
    use std::sync::Arc;
    use vanish_core::streams::{CoreStreams, Live, testing};

    let streams = CoreStreams::new(common::env(chat.store.clone()), Arc::new(Live::default()));
    testing::call(
        Arc::new(streams),
        "orchestration.subscribeThread",
        &json!({
            "threadId": "chat", "afterSequence": after,
            "acceptTextDeltas": true, "requestCompletionMarker": true,
        }),
    )
}

async fn next(values: &mut tokio::sync::mpsc::UnboundedReceiver<vanish_rpc::Json>) -> Value {
    serde_json::from_str(values.recv().await.unwrap().get()).unwrap()
}

#[tokio::test(start_paused = true)]
async fn replay_keeps_the_last_answer_and_continues_with_a_delta() {
    let mut chat = Chat::open().await;
    let answer = "é".repeat(22_650);
    let events = (0..64)
        .flat_map(|i| chat.snapshot(Kind::Answer, if i == 63 { &answer } else { "é" }, true))
        .collect();
    chat.write(events).await;
    let (task, mut values) = resume(&chat, 0);
    for (sequence, kind) in [(127, "message.updated"), (128, "turn-item.updated")] {
        let item = next(&mut values).await;
        assert_eq!(item["sequence"], sequence);
        assert_eq!(item["event"]["type"], kind);
        assert_eq!(item["event"]["payload"]["text"], answer);
    }
    assert_eq!(next(&mut values).await["kind"], "synchronized");

    let events = chat.snapshot(Kind::Answer, &format!("{answer}!"), true);
    chat.write(events).await;
    let delta = next(&mut values).await;
    assert_eq!(delta["kind"], "text-delta");
    assert_eq!(delta["offset"], 22_650);
    assert_eq!(delta["chunk"], "!");
    task.abort();

    let (task, mut values) = resume(&chat, 1);
    // 129 missed events require a snapshot even when only two records changed.
    assert_eq!(next(&mut values).await["kind"], "snapshot");
    assert_eq!(next(&mut values).await["kind"], "synchronized");
    task.abort();
}

#[tokio::test]
async fn replay_keeps_distinct_records_in_order_and_bounds_their_encoded_text() {
    for large in [false, true] {
        let chat = Chat::open().await;
        // The text alone fits in 1 MiB, but its escaped JSON does not.
        let text = "\\".repeat(if large { 5000 } else { 1 });
        let events = (0..128)
            .map(|i| {
                let mut message = chat.message.clone();
                message["id"] = json!(format!("message:{i}"));
                chat.event("message.updated", i, message, &text, true)
            })
            .collect();
        chat.write(events).await;
        let (task, mut values) = resume(&chat, 0);
        if large {
            assert_eq!(next(&mut values).await["kind"], "snapshot");
        } else {
            for i in 0..128 {
                let item = next(&mut values).await;
                assert_eq!(item["sequence"], i + 1);
                assert_eq!(item["event"]["payload"]["id"], format!("message:{i}"));
                assert_eq!(item["event"]["payload"]["text"], text);
            }
        }
        assert_eq!(next(&mut values).await["kind"], "synchronized");
        task.abort();
    }
}

#[tokio::test]
async fn replay_starts_at_deletion_and_snapshots_a_recreated_thread() {
    let mut chat = Chat::open().await;
    let thread = reads::thread(&chat.other, &ThreadId::new("chat").unwrap())
        .unwrap()
        .unwrap();
    let boundary = |kind: &str, deleted: bool| {
        let at = DateTimeUtc::from_epoch_millis(START).unwrap();
        let mut payload = thread.clone();
        payload.deleted_at = deleted.then_some(at);
        decode(
            &json!({
                "id": kind, "type": kind, "threadId": "chat", "occurredAt": at,
                "payload": payload,
            }),
            "event",
        )
        .unwrap()
    };
    let mut events = chat.snapshot(Kind::Answer, "old", true);
    events.push(boundary("thread.deleted", true));
    chat.write(events).await;
    let (task, mut values) = resume(&chat, 0);
    assert_eq!(next(&mut values).await["event"]["type"], "thread.deleted");
    assert_eq!(next(&mut values).await["kind"], "synchronized");
    task.abort();

    let mut events = vec![boundary("thread.created", false)];
    events.extend(chat.snapshot(Kind::Answer, "new", true));
    chat.write(events).await;
    let (task, mut values) = resume(&chat, 0);
    assert_eq!(next(&mut values).await["kind"], "snapshot");
    assert_eq!(next(&mut values).await["kind"], "synchronized");
    task.abort();
}
