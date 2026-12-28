//! The applying half of the recorded projections: after the same event batches, every read of a
//! thread gives what was recorded.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::BTreeMap;

use serde_json::{Value, json};
use vanish_contracts::{ApplicationProjectEvent, DateTimeUtc, ProjectId, ThreadId};
use vanish_core::model::{DomainEvent, Error, ProjectCommit, Write};
use vanish_core::store::{STEPS_AT_ONCE, Store, reads, threads_with_old_steps};
use vanish_core::testing::{Fixture, decode, diff, folder, on_all_cores};
use vanish_db::Database;
use vanish_db::rusqlite::Connection;

async fn apply(store: &Store, batch: &Value) -> Vec<(u64, u64)> {
    if let Some(events) = batch["project"].as_array() {
        for event in events {
            let time = DateTimeUtc::parse(event["occurredAt"].as_str().unwrap()).unwrap();
            let commit = ProjectCommit {
                command_id: decode(
                    event
                        .get("commandId")
                        .filter(|id| !id.is_null())
                        .unwrap_or(&event["eventId"]),
                    "commandId",
                )
                .unwrap(),
                project_id: decode::<ProjectId>(&event["aggregateId"], "projectId").unwrap(),
                command_type: event["type"].as_str().unwrap().to_owned(),
                accepted_at: time,
                event: decode::<ApplicationProjectEvent>(event, "project event").unwrap(),
            };
            store
                .transact(move |tx| tx.commit_project(commit))
                .await
                .unwrap();
        }
        return Vec::new();
    }
    let recorded = batch["events"].as_array().unwrap();
    let events: Vec<DomainEvent> = recorded
        .iter()
        .map(|stored| decode(&stored["event"], "event").unwrap())
        .collect();
    let write = Write {
        events,
        ..Write::default()
    };
    let stored = store
        .transact(move |tx| tx.write(write))
        .await
        .unwrap()
        .unwrap();
    stored
        .iter()
        .zip(recorded)
        .map(|(ours, theirs)| (ours.sequence, theirs["sequence"].as_u64().unwrap()))
        .collect()
}

fn projection(conn: &Connection, id: &ThreadId) -> Result<Value, Error> {
    Ok(json!({
        "thread": reads::thread(conn, id)?,
        "runs": reads::runs(conn, id)?,
        "attempts": reads::run_attempts(conn, id)?,
        "nodes": reads::nodes(conn, id)?,
        "subagents": reads::subagents(conn, id)?,
        "providerSessions": reads::provider_sessions(conn, id)?,
        "providerThreads": reads::provider_threads(conn, id)?,
        "providerTurns": reads::provider_turns(conn, id)?,
        "runtimeRequests": reads::runtime_requests(conn, id)?,
        "messages": reads::messages(conn, id)?,
        "plans": reads::plans(conn, id)?,
        "turnItems": reads::turn_items(conn, id)?,
        "checkpointScopes": reads::checkpoint_scopes(conn, id)?,
        "checkpoints": reads::checkpoints(conn, id)?,
        "contextHandoffs": reads::context_handoffs(conn, id)?,
        "contextTransfers": reads::context_transfers(conn, id)?,
    }))
}

/// `visibleTurnItems` and `updatedAt` belong to the history reads of `read`.
const COMPARED: [&str; 16] = [
    "thread",
    "runs",
    "attempts",
    "nodes",
    "subagents",
    "providerSessions",
    "providerThreads",
    "providerTurns",
    "runtimeRequests",
    "messages",
    "plans",
    "turnItems",
    "checkpointScopes",
    "checkpoints",
    "contextHandoffs",
    "contextTransfers",
];

fn remove(value: &mut Value, fields: &[&str]) {
    if let Some(object) = value.as_object_mut() {
        for field in fields {
            object.remove(*field);
        }
    }
}

/// The recorded snapshots are what went to a client. Undoes what sending changes, which
/// belongs to `read`: bodies it leaves out or cuts, and messages put in turn item order.
fn as_stored(key: &str, value: &mut Value) {
    let Some(entries) = value.as_array_mut() else {
        return;
    };
    for entry in entries.iter_mut() {
        match key {
            "checkpoints" => remove(entry, &["conversationOnly", "files"]),
            "contextHandoffs" => {
                remove(entry, &["summaryText", "history", "bodyOmitted"]);
                remove(
                    &mut entry["delivery"],
                    &["itemIds", "runId", "omittedItemIds"],
                );
                if entry["delivery"].is_null() {
                    remove(entry, &["delivery"]);
                }
            }
            "turnItems" => {
                let fields: &[&str] = match entry["type"].as_str() {
                    Some("file_change") => &["diffStr", "oldStr", "newStr"],
                    Some("command_execution") => &["input", "output", "title"],
                    Some("dynamic_tool") => &["input", "output"],
                    Some("web_search") => &["results"],
                    Some("reasoning") => &["text", "textOmitted"],
                    Some("subagent") => &["prompt", "progress", "result"],
                    _ => &[],
                };
                remove(entry, fields);
                // The flags that say what was left out.
                if let Some(object) = entry.as_object_mut() {
                    object.retain(|key, _| {
                        !key.ends_with("Omitted") && key != "outputIndicatesFailure"
                    });
                }
            }
            _ => {}
        }
    }
    if key == "messages" {
        entries.sort_by_key(|message| message["id"].as_str().unwrap_or_default().to_owned());
    }
}

/// Through the contract types both ways, so that only values differ.
fn normalize(key: &str, value: &Value) -> Value {
    macro_rules! through {
        ($($name:literal => $type:ty),+) => {
            match key {
                $($name => json!(decode::<$type>(value, key).unwrap()),)+
                _ => panic!("unknown key {key}"),
            }
        };
    }
    use vanish_contracts::*;
    through!(
        "thread" => OrchestrationV2AppThread,
        "runs" => Vec<OrchestrationV2Run>,
        "attempts" => Vec<OrchestrationV2RunAttempt>,
        "nodes" => Vec<OrchestrationV2ExecutionNode>,
        "subagents" => Vec<OrchestrationV2Subagent>,
        "providerSessions" => Vec<OrchestrationV2ProviderSession>,
        "providerThreads" => Vec<OrchestrationV2ProviderThread>,
        "providerTurns" => Vec<OrchestrationV2ProviderTurn>,
        "runtimeRequests" => Vec<OrchestrationV2RuntimeRequest>,
        "messages" => Vec<OrchestrationV2ConversationMessage>,
        "plans" => Vec<OrchestrationV2PlanArtifact>,
        "turnItems" => Vec<OrchestrationV2TurnItem>,
        "checkpointScopes" => Vec<OrchestrationV2CheckpointScope>,
        "checkpoints" => Vec<OrchestrationV2Checkpoint>,
        "contextHandoffs" => Vec<OrchestrationV2ContextHandoff>,
        "contextTransfers" => Vec<OrchestrationV2ContextTransfer>
    )
}

#[test]
fn recorded_batches_give_the_recorded_threads() {
    let fixture = Fixture::load("projections").unwrap();
    let dir = folder().unwrap();
    let cases: Vec<_> = fixture.cases.iter().enumerate().collect();
    // How many threads a case has, and what differs, by key.
    let replayed = on_all_cores(&cases, async |&(index, case)| {
        let mut threads = 0;
        let mut found: Vec<(&str, String)> = Vec::new();
        let db = Database::open(dir.join(format!("{index}.sqlite"))).unwrap();
        let store = Store::open(db).await.unwrap();
        let mut sequences = BTreeMap::new();
        for batch in case["batches"].as_array().unwrap() {
            sequences.extend(apply(&store, batch).await);
        }
        for (id, reads) in case["reads"]["threads"].as_object().unwrap() {
            let expected = &reads["snapshot"]["projection"];
            if expected.is_null() {
                continue;
            }
            threads += 1;
            let thread_id = ThreadId::new(id.clone()).unwrap();
            let (actual, sequence) = store
                .read(move |conn| {
                    Ok((
                        projection(conn, &thread_id)?,
                        reads::latest_sequence(conn, Some(&thread_id))?,
                    ))
                })
                .await
                .unwrap();
            let recorded = reads["snapshot"]["snapshotSequence"].as_u64();
            if sequences.get(&sequence).copied() != recorded {
                let sequence = sequences.get(&sequence);
                found.push((
                    "snapshotSequence",
                    format!(
                        "case {index} {}: {sequence:?}, recorded {recorded:?}",
                        case["test"]
                    ),
                ));
            }
            for key in COMPARED {
                let mut expected = normalize(key, &expected[key]);
                let mut actual = actual[key].clone();
                as_stored(key, &mut expected);
                as_stored(key, &mut actual);
                if let Some(difference) = diff(&expected, &actual, &[]) {
                    found.push((
                        key,
                        format!("case {index} {} {id}: {difference}", case["test"]),
                    ));
                }
            }
        }
        (threads, found)
    });
    // So that one kind of difference is shown once.
    let mut failures: BTreeMap<&str, (usize, String)> = BTreeMap::new();
    let mut threads = 0;
    for (count, found) in replayed.unwrap() {
        threads += count;
        for (key, difference) in found {
            failures.entry(key).or_insert((0, difference)).0 += 1;
        }
    }
    println!(
        "{threads} threads compared over {} cases",
        fixture.cases.len()
    );
    assert!(
        failures.is_empty(),
        "differences:\n{}",
        failures
            .iter()
            .map(|(key, (count, first))| format!(
                "{key} x{count}: {}",
                first.chars().take(900).collect::<String>()
            ))
            .collect::<Vec<_>>()
            .join("\n")
    );
}

/// Rows of the thread: its messages, its items that are no steps, and the steps that may go.
fn kept_and_foldable(conn: &Connection, id: &ThreadId) -> Result<(i64, i64, i64), Error> {
    let steps = "type IN ('command_execution', 'reasoning', 'file_change', 'file_search',
      'web_search', 'dynamic_tool') AND status IN ('completed', 'interrupted', 'cancelled')
      AND inline_output = 0";
    let count = |sql: &str| conn.query_row(sql, [id.as_str()], |row| row.get(0));
    Ok((
        count("SELECT count(*) FROM messages WHERE thread_id = ?1")?,
        count(&format!(
            "SELECT count(*) FROM items WHERE thread_id = ?1 AND NOT ({steps})"
        ))?,
        count(&format!(
            "SELECT count(*) FROM items WHERE thread_id = ?1 AND {steps}"
        ))?,
    ))
}

#[test]
fn the_steps_of_idle_threads_go_and_what_was_said_stays() {
    let fixture = Fixture::load("projections").unwrap();
    let dir = folder().unwrap();
    let (long_ago, later) = (
        DateTimeUtc::parse("1970-01-01T00:00:00.000Z").unwrap(),
        DateTimeUtc::parse("2100-01-01T00:00:00.000Z").unwrap(),
    );
    let cases: Vec<_> = fixture.cases.iter().enumerate().collect();
    let gone = on_all_cores(&cases, async |&(index, case)| {
        let mut gone = 0;
        let db = Database::open(dir.join(format!("{index}.sqlite"))).unwrap();
        let store = Store::open(db).await.unwrap();
        for batch in case["batches"].as_array().unwrap() {
            apply(&store, batch).await;
        }
        let idle = |now| store.read(move |conn| threads_with_old_steps(conn, now));
        assert_eq!(idle(long_ago).await.unwrap(), [], "case {index}");
        for id in idle(later).await.unwrap() {
            let thread = id.clone();
            let before = store
                .read(move |conn| kept_and_foldable(conn, &thread))
                .await
                .unwrap();
            let thread = id.clone();
            let early = store
                .transact(move |tx| tx.prune_steps(&thread, long_ago))
                .await;
            assert_eq!(early.unwrap(), 0, "case {index} {id}: used since");
            let mut removed = 0;
            loop {
                let thread = id.clone();
                let batch = store
                    .transact(move |tx| tx.prune_steps(&thread, later))
                    .await;
                let batch = batch.unwrap();
                removed += i64::try_from(batch).unwrap();
                if batch < STEPS_AT_ONCE {
                    break;
                }
            }
            let thread = id.clone();
            let (after, shown) = store
                .read(move |conn| {
                    let shown = conn.query_row(
                        "SELECT items FROM shell WHERE thread_id = ?1",
                        [thread.as_str()],
                        |row| row.get::<_, i64>(0),
                    )?;
                    projection(conn, &thread)?;
                    Ok((kept_and_foldable(conn, &thread)?, shown))
                })
                .await
                .unwrap();
            assert_eq!(
                after,
                (before.0, before.1, before.2 - removed),
                "case {index} {id}"
            );
            // The row leaves out what was rewound.
            assert!(
                shown <= after.1 + after.2,
                "case {index} {id}: {shown} of {after:?}"
            );
            assert!(after.2 == 0 || removed > 0, "case {index} {id}: {after:?}");
            gone += removed;
        }
        gone
    });
    let gone: i64 = gone.unwrap().into_iter().sum();
    assert!(gone > 100, "{gone}");
}
