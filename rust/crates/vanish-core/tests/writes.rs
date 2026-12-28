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
use vanish_core::testing::{Fixture, decode, diff, folder, on_all_cores};
use vanish_db::Database;

async fn open(records: Records) -> Store {
    let dir = folder().unwrap();
    let db = Database::open(dir.join("store.sqlite")).unwrap();
    let store = Store::open(db).await.unwrap();
    store.transact(move |tx| tx.load(&records)).await.unwrap();
    store
}

/// Writes whose result depends on an option that no writer here has. The first three were refused by
/// the importer's own check: here an import looks by itself for a chat that has the session
/// (`tests/import.rs`). The last one changed only the delegated completion of the stored run: here
/// only commands do that.
const OTHER_OPTIONS: [usize; 4] = [0, 1, 2, 131];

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
        reads::events_after(conn, Some(id), 0, None, 10)?;
        reads::latest_sequence(conn, Some(id))?;
        reads::unsettled_steer_ids(conn, id, None)?;
        reads::has_unsettled_checkpoint_capture(conn, id)?;
        reads::import_fork_pending(conn, id, &origin)?;
    }
    reads::projects(conn)?;
    reads::latest_sequence(conn, None)?;
    Ok(())
}

#[test]
fn recorded_writes_store_the_recorded_events() {
    let fixture = Fixture::load("writes").unwrap();
    let cases = fixture.cases.iter().enumerate();
    let cases: Vec<_> = cases
        .filter(|(index, _)| !OTHER_OPTIONS.contains(index))
        .collect();
    let failures = on_all_cores(&cases, async |&(index, case)| {
        let mut failures = Vec::new();
        let records = fixture.state(&case["state"]).unwrap();
        let events: Vec<DomainEvent> = decode(&case["events"], "events").unwrap();
        let effects: Vec<PendingEffect> = decode(&case["effects"], "effects").unwrap();
        let cancel_effects: Option<EffectCancellation> = case
            .get("cancelEffects")
            .filter(|value| !value.is_null())
            .map(|value| decode(value, "cancelEffects").unwrap());
        let guards = guard(case, &records).into_iter().collect();
        let thread_ids: Vec<ThreadId> = events
            .iter()
            .map(|event| event.event_thread_id().clone())
            .collect();
        let now = DateTimeUtc::from_epoch_millis(case["now"].as_i64().unwrap()).unwrap();
        let store = open(records).await;
        let write = Write {
            events,
            effects,
            cancel_effects,
            guards,
            now: Some(now),
            ..Write::default()
        };
        let stored = store.transact(move |tx| tx.write(write)).await;
        let stored = match stored {
            Ok(stored) => stored.unwrap_or_default(),
            Err(error) => {
                failures.push(format!("case {index} {}: {error:?}", case["method"]));
                return failures;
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
            return failures;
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
        failures
    });
    let failures: Vec<String> = failures.unwrap().into_iter().flatten().collect();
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
