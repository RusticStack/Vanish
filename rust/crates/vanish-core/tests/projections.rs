//! The applying half of the recorded projections: after the same event batches, every read of a
//! thread gives what today's projection gives.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::BTreeMap;

use serde_json::{Value, json};
use vanish_contracts::{ApplicationProjectEvent, DateTimeUtc, ProjectId, ThreadId};
use vanish_core::model::{DomainEvent, Error, ProjectCommit, Write};
use vanish_core::store::{Store, reads};
use vanish_core::testing::{Fixture, decode, diff};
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

#[tokio::test]
async fn recorded_batches_give_the_recorded_threads() {
    let fixture = Fixture::load("projections").unwrap();
    let dir = tempfile::tempdir().unwrap();
    // By key, so that one kind of difference is shown once.
    let mut failures: BTreeMap<String, (usize, String)> = BTreeMap::new();
    let mut threads = 0;
    for (index, case) in fixture.cases.iter().enumerate() {
        let db = Database::open(dir.path().join(format!("{index}.sqlite"))).unwrap();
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
                failures
                    .entry("snapshotSequence".to_owned())
                    .or_insert((
                        0,
                        format!(
                            "case {index} {}: {:?}, recorded {recorded:?}",
                            case["test"],
                            sequences.get(&sequence)
                        ),
                    ))
                    .0 += 1;
            }
            for key in COMPARED {
                let mut expected = normalize(key, &expected[key]);
                let mut actual = actual[key].clone();
                as_stored(key, &mut expected);
                as_stored(key, &mut actual);
                if let Some(difference) = diff(&expected, &actual, &[]) {
                    failures
                        .entry(key.to_owned())
                        .or_insert((
                            0,
                            format!("case {index} {} {id}: {difference}", case["test"]),
                        ))
                        .0 += 1;
                }
            }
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
