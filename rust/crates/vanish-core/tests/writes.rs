//! Every recorded write no command asked for, replayed against the store: the same events come
//! back, with the same rewrites.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use serde_json::Value;
use vanish_contracts::{
    DateTimeUtc, OrchestrationV2RunStatus, ProviderDriverKind, RunAttemptId, RunId, ThreadId,
};
use vanish_core::model::{
    DomainEvent, EffectCancellation, EventExt as _, Guard, ImportOrigin, PendingEffect, Records,
    Write,
};
use vanish_core::store::{Store, reads};
use vanish_core::testing::{Fixture, decode, diff};
use vanish_db::Database;

async fn open(records: Records) -> (tempfile::TempDir, Store) {
    let dir = tempfile::tempdir().unwrap();
    let db = Database::open(dir.path().join("store.sqlite")).unwrap();
    let store = Store::open(db).await.unwrap();
    store.transact(move |tx| tx.load(&records)).await.unwrap();
    (dir, store)
}

/// The recording keeps the run guard only. Two options that other writers pass are put back
/// by hand, for the cases whose result shows they were on.
const DELEGATED_COMPLETION_ONLY: [usize; 1] = [131];

/// `unlessNativeThreadOwned`, which the session importer passes with every import.
fn ownership_guard(case: &Value, events: &[DomainEvent]) -> Option<Guard> {
    if case["from"]["file"] != "project/AgentSessionImporter.ts" {
        return None;
    }
    events.iter().find_map(|event| {
        let DomainEvent::ProviderThreadUpdated(event) = event else {
            return None;
        };
        Some(Guard::NativeThreadUnowned {
            driver: event.payload.driver.clone(),
            provider_instance_id: event.payload.provider_instance_id.clone(),
            app_thread_id: event.payload.app_thread_id.clone(),
            native_thread_ref: event.payload.native_thread_ref.clone(),
        })
    })
}

fn guard(case: &Value, records: &Records) -> Option<Guard> {
    let guard = &case["guard"];
    let run_id = guard.get("runId")?;
    let run_id: RunId = decode(run_id, "runId").unwrap();
    let thread_id = records
        .runs
        .iter()
        .find(|run| run.id == run_id)
        .map_or_else(
            || decode::<ThreadId>(&case["events"][0]["threadId"], "threadId").unwrap(),
            |run| run.thread_id.clone(),
        );
    Some(Guard::RunCurrent {
        thread_id,
        run_id,
        active_attempt_id: decode::<RunAttemptId>(&guard["activeAttemptId"], "attempt").unwrap(),
        expected_status: decode::<OrchestrationV2RunStatus>(&guard["expectedStatus"], "status")
            .unwrap(),
        unless_interrupt_requested: None,
    })
}

/// Reads everything a decision could read of these threads, so that no query is left unrun.
fn read_all(
    conn: &vanish_db::rusqlite::Connection,
    thread_ids: &[ThreadId],
) -> Result<(), vanish_core::model::Error> {
    let origin = ImportOrigin {
        driver: ProviderDriverKind::new("codex").unwrap(),
        native_session_id: "x".to_owned(),
    };
    reads::imported_chat(conn, &origin)?;
    reads::session_was_deleted(conn, &origin)?;
    for id in thread_ids {
        reads::thread(conn, id)?;
        reads::runs(conn, id)?;
        reads::run_attempts(conn, id)?;
        reads::nodes(conn, id)?;
        reads::subagents(conn, id)?;
        reads::subagent_of_child(conn, id)?;
        reads::provider_sessions(conn, id)?;
        reads::provider_threads(conn, id)?;
        reads::provider_turns(conn, id)?;
        reads::runtime_requests(conn, id)?;
        reads::pending_runtime_requests(conn, id)?;
        reads::messages(conn, id)?;
        reads::plans(conn, id)?;
        reads::turn_items(conn, id)?;
        reads::open_turn_items(conn, id)?;
        reads::checkpoint_scopes(conn, id)?;
        reads::checkpoints(conn, id)?;
        reads::context_handoffs(conn, id)?;
        reads::context_transfers(conn, id)?;
        reads::child_threads(conn, id)?;
        reads::events_after(conn, Some(id), 0, None, 10)?;
        reads::latest_sequence(conn, Some(id))?;
        reads::unsettled_steer_ids(conn, id, None)?;
        reads::has_unsettled_checkpoint_capture(conn, id)?;
        reads::import_fork_pending(conn, id, &origin)?;
    }
    reads::recovery_thread_ids(conn)?;
    reads::projects(conn)?;
    reads::latest_sequence(conn, None)?;
    Ok(())
}

#[tokio::test]
async fn recorded_writes_store_the_recorded_events() {
    let fixture = Fixture::load("writes").unwrap();
    let mut failures = Vec::new();
    for (index, case) in fixture.cases.iter().enumerate() {
        let records = fixture.state(&case["state"]).unwrap();
        let events: Vec<DomainEvent> = decode(&case["events"], "events").unwrap();
        let effects: Vec<PendingEffect> = decode(&case["effects"], "effects").unwrap();
        let cancel_effects: Option<EffectCancellation> = case
            .get("cancelEffects")
            .filter(|value| !value.is_null())
            .map(|value| decode(value, "cancelEffects").unwrap());
        let guards = guard(case, &records)
            .into_iter()
            .chain(ownership_guard(case, &events))
            .collect();
        let thread_ids: Vec<ThreadId> = events
            .iter()
            .map(|event| event.event_thread_id().clone())
            .collect();
        let now = DateTimeUtc::from_epoch_millis(case["now"].as_i64().unwrap()).unwrap();
        let (_dir, store) = open(records).await;
        let write = Write {
            events,
            effects,
            cancel_effects,
            guards,
            delegated_completion_only: DELEGATED_COMPLETION_ONLY.contains(&index),
            now: Some(now),
            ..Write::default()
        };
        let stored = store.transact(move |tx| tx.write(write)).await;
        let stored = match stored {
            Ok(stored) => stored.unwrap_or_default(),
            Err(error) => {
                failures.push(format!("case {index} {}: {error:?}", case["method"]));
                continue;
            }
        };
        store
            .read(move |conn| read_all(conn, &thread_ids))
            .await
            .unwrap();
        let count = case["committedCount"].as_u64().unwrap_or(0);
        if stored.len() as u64 != count {
            failures.push(format!(
                "case {index} {} {}: stored {} events, recorded {count}",
                case["test"],
                case["from"]["file"],
                stored.len()
            ));
            continue;
        }
        for (position, stored) in stored.iter().enumerate() {
            let expected = case["rewritten"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|entry| entry["index"].as_u64() == Some(position as u64))
                .map_or(&case["events"][position], |entry| &entry["event"]);
            // Both go through the contract types, so only the values differ.
            let expected: DomainEvent = decode(expected, "expected").unwrap();
            let expected = serde_json::to_value(expected).unwrap();
            let actual = serde_json::to_value(&stored.event).unwrap();
            if let Some(difference) = diff(&expected, &actual, &[]) {
                failures.push(format!(
                    "case {index} {} {} event {position} {}: {difference}",
                    case["test"],
                    case["from"]["file"],
                    stored.event.event_type()
                ));
            }
        }
    }
    assert!(
        failures.is_empty(),
        "{} of {} cases differ:\n{}",
        failures.len(),
        fixture.cases.len(),
        failures
            .iter()
            .take(30)
            .cloned()
            .collect::<Vec<_>>()
            .join("\n")
    );
}
