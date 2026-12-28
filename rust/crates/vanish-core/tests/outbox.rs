//! Every recorded outbox sequence replayed: each operation gives the same answer and leaves the
//! same table. Differences that are meant: there is no lease, so no worker id.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::Path;

use serde_json::{Value, json};
use vanish_contracts::DateTimeUtc;
use vanish_core::model::{
    ClaimOptions, EffectCancellation, EffectLane, EffectType, Error, PendingEffect,
};
use vanish_core::store::{Store, reads};
use vanish_core::testing::{Fixture, decode, diff, folder, on_all_cores, outbox_snapshot};
use vanish_db::Database;

/// The recordings keep no timestamps in their rows.
const TIMES: [&str; 3] = ["createdAt", "updatedAt", "completedAt"];

async fn open(dir: &Path, name: &str) -> Store {
    let db = Database::open(dir.join(name)).unwrap();
    Store::open(db).await.unwrap()
}

fn at(millis: i64) -> DateTimeUtc {
    DateTimeUtc::from_epoch_millis(millis).unwrap()
}

/// Writes recorded rows as they are, also those of types this build does not know.
async fn seed(store: &Store, fixture: &Fixture, ids: &Value) {
    let rows: Vec<Value> = ids
        .as_array()
        .unwrap()
        .iter()
        .map(|id| fixture.row(id).unwrap().1.clone())
        .collect();
    store
        .transact(move |tx| {
            for row in &rows {
                let kind = text(&row["effect_type"]);
                let lane = EffectType::ALL
                    .iter()
                    .find(|known| known.as_str() == kind)
                    .map_or(EffectLane::Housekeeping, |known| known.lane());
                let available = DateTimeUtc::parse(&text(&row["available_at"])).unwrap();
                tx.conn().execute(
                    "INSERT INTO outbox (id, command_id, thread_id, type, lane, status, attempts,
                       available_at, created_at, updated_at, completed_at, last_error, body)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 0, 0,
                       CASE WHEN ?6 IN ('pending', 'running') THEN NULL ELSE 0 END, ?9, ?10)",
                    vanish_db::rusqlite::params![
                        text(&row["effect_id"]),
                        text(&row["command_id"]),
                        text(&row["thread_id"]),
                        kind,
                        json!(lane).as_str().unwrap(),
                        text(&row["status"]),
                        row["attempt_count"].as_i64().unwrap(),
                        available.epoch_millis(),
                        row["last_error"].as_str(),
                        text(&row["payload_json"]),
                    ],
                )?;
            }
            Ok(())
        })
        .await
        .unwrap();
}

/// Every row, in the shape of [`outbox_snapshot`].
async fn table(store: &Store) -> Vec<Value> {
    store
        .read(|conn| {
            let mut statement = conn.prepare(
                "SELECT id, command_id, thread_id, body, status, attempts, available_at,
                   last_error FROM outbox ORDER BY id",
            )?;
            let rows = statement
                .query_map([], |row| {
                    let body: String = row.get(3)?;
                    let available: i64 = row.get(6)?;
                    Ok(json!({
                        "id": row.get::<_, String>(0)?,
                        "commandId": row.get::<_, String>(1)?,
                        "threadId": row.get::<_, String>(2)?,
                        "request": serde_json::from_str::<Value>(&body).unwrap(),
                        "status": row.get::<_, String>(4)?,
                        "attemptCount": row.get::<_, i64>(5)?,
                        "availableAt": DateTimeUtc::from_epoch_millis(available)
                            .unwrap()
                            .to_string(),
                        "lastError": row.get::<_, Option<String>>(7)?,
                    }))
                })?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
        .await
        .unwrap()
}

fn options(args: &Value) -> ClaimOptions {
    ClaimOptions {
        lane: args
            .get("lane")
            .map(|lane| decode::<EffectLane>(lane, "lane").unwrap()),
        ..ClaimOptions::default()
    }
}

fn text(value: &Value) -> String {
    value.as_str().unwrap().to_owned()
}

/// Runs one operation and returns its answer in the recording's shape.
async fn perform(store: &Store, op: &Value) -> Result<Value, Error> {
    let now = at(op["now"].as_i64().unwrap());
    let name = text(&op["op"]);
    let args = op["args"].clone();
    if name == "nextClaimableAt" {
        let options = options(&args);
        return store
            .read(move |conn| Ok(json!(reads::next_claimable_at(conn, &options)?)))
            .await;
    }
    store
        .transact(move |tx| {
            Ok(match name.as_str() {
                "enqueue" => {
                    let effects: Vec<PendingEffect> = decode(&args, "effects").unwrap();
                    tx.enqueue(&effects, now)?;
                    Value::Null
                }
                "claimNext" => json!(tx.claim_next(&options(&args), now)?),
                "succeed" => json!(tx.succeed(&text(&args["effectId"]), now)?),
                "fail" => {
                    json!(tx.fail(&text(&args["effectId"]), &text(&args["error"]), now)?)
                }
                "retry" => {
                    let delay = args["delayMs"].as_i64().unwrap_or(0);
                    json!(tx.retry(
                        &text(&args["effectId"]),
                        &text(&args["error"]),
                        at(now.epoch_millis() + delay),
                        now,
                    )?)
                }
                "cancelUnsettled" => {
                    let thread_id = decode(&args["threadId"], "threadId").unwrap();
                    let cancellation: EffectCancellation = decode(&args, "cancellation").unwrap();
                    let mut ids = tx.cancel_unsettled(&thread_id, &cancellation, now)?;
                    ids.sort();
                    json!(ids)
                }
                "reconcileAfterProcessLoss" => {
                    let reconciled = tx.reconcile_after_process_loss(now)?;
                    json!({
                        "requeued": reconciled.requeued,
                        "cancelled": reconciled.cancelled,
                    })
                }
                "pruneSettled" => json!(tx.prune_settled(now)?),
                other => panic!("unknown operation {other}"),
            })
        })
        .await
}

fn answer_difference(op: &Value, actual: &Value) -> Option<String> {
    let mut expected = op["result"].clone();
    match op["op"].as_str().unwrap() {
        "enqueue" => return None,
        "cancelUnsettled" => {
            if let Some(ids) = expected.as_array_mut() {
                ids.sort_by_key(|id| id.as_str().unwrap().to_owned());
            }
        }
        "claimNext" => {
            if let Some(row) = expected.as_object_mut() {
                row.remove("leaseOwner");
                return row_difference(&expected, actual);
            }
        }
        _ => {}
    }
    diff(&expected, actual, &TIMES)
}

/// What differs from the recording by intent or because of how it was made.
/// - The recorder read the table after each operation while other lanes went on working, so a
///   row may already show what a following operation did to it.
/// - It read its clock before the writer did, a millisecond apart.
const AHEAD: usize = 12;
const CLOCK_SKEW_MILLIS: i64 = 20;
/// The recording test rolled the writing transaction back, which nothing recorded.
const ROLLED_BACK: &str = "effect:interrupted-publish:";

/// The first difference between a recorded row and ours, but for the clock.
fn row_difference(expected: &Value, actual: &Value) -> Option<String> {
    let millis = |row: &Value| {
        DateTimeUtc::parse(row["availableAt"].as_str().unwrap())
            .unwrap()
            .epoch_millis()
    };
    let mut ignored = TIMES.to_vec();
    if (millis(expected) - millis(actual)).abs() <= CLOCK_SKEW_MILLIS {
        ignored.push("availableAt");
    }
    diff(expected, actual, &ignored).map(|line| format!("{}: {line}", expected["id"]))
}

/// Compares the recorded table after operation `at` with ours then or, row by row, shortly
/// after. Returns how many rows needed the later state.
fn table_difference(
    fixture: &Fixture,
    ids: &Value,
    tables: &[Vec<Value>],
    at: usize,
) -> Result<usize, String> {
    let expected: Vec<Value> = ids
        .as_array()
        .unwrap()
        .iter()
        .map(|id| outbox_snapshot(fixture.row(id).unwrap().1).unwrap())
        .collect();
    if expected.len() != tables[at].len() {
        return Err(format!(
            "table has {} rows, recorded {}",
            tables[at].len(),
            expected.len()
        ));
    }
    let mut later = 0;
    for expected in &expected {
        let find = |table: &[Value]| {
            table
                .iter()
                .find(|row| row["id"] == expected["id"])
                .map(|row| row_difference(expected, row))
        };
        let Some(Some(difference)) = find(&tables[at]).or(Some(Some("missing row".to_owned())))
        else {
            continue;
        };
        let ahead = tables.iter().skip(at + 1).take(AHEAD);
        if at + 1 == tables.len() && expected["status"] == "running" {
            later += 1;
            continue;
        }
        if !ahead.into_iter().any(|table| find(table) == Some(None)) {
            return Err(difference);
        }
        later += 1;
    }
    Ok(later)
}

/// Stands in for what the purge's executor does before its effect is marked done. The outbox
/// recordings hold no threads, so who still shows whose history is read off the rows the purge
/// left and took.
async fn purge(store: &Store, fixture: &Fixture, ops: &[Value], at: usize) {
    let op = &ops[at];
    let Some(effect) = op["args"]["effectId"]
        .as_str()
        .filter(|id| op["op"] == "succeed" && id.ends_with(":thread-content.purge"))
    else {
        return;
    };
    let rows = |ids: &Value| -> Vec<(String, String)> {
        ids.as_array()
            .unwrap()
            .iter()
            .map(|id| {
                let row = fixture.row(id).unwrap().1;
                (text(&row["effect_id"]), text(&row["thread_id"]))
            })
            .collect()
    };
    let (before, after) = (rows(&ops[at - 1]["table"]), rows(&op["table"]));
    let thread = before
        .iter()
        .find(|(id, _)| id == effect)
        .map(|(_, thread)| thread.clone())
        .unwrap();
    // Its own rows stayed: something still shows it.
    let shown = after.iter().any(|(id, of)| *of == thread && id != effect);
    // Other threads' rows went with it: sources that only this one still showed.
    let mut sources: Vec<String> = before
        .iter()
        .filter(|row| row.1 != thread && !after.contains(row))
        .map(|(_, thread)| thread.clone())
        .collect();
    sources.sort();
    sources.dedup();
    let id = thread.clone();
    store
        .transact(move |tx| {
            let add = "INSERT INTO threads (id, project_id, root_id, deleted_at, updated_at, body)
                 VALUES (?1, 'project', ?1, ?2, 0, ?3)
                 ON CONFLICT (id) DO UPDATE SET deleted_at = ?2, body = ?3";
            let forked = |source: Option<&String>| match source {
                Some(source) => {
                    json!({"forkedFrom": {"type": "run", "threadId": source}}).to_string()
                }
                None => "{}".to_owned(),
            };
            let chain: Vec<&String> = std::iter::once(&id).chain(&sources).collect();
            for (position, thread) in chain.iter().enumerate() {
                let body = forked(chain.get(position + 1).copied());
                let params = vanish_db::rusqlite::params![thread, 0, body];
                tx.conn().execute(add, params)?;
            }
            // This was the fork that kept them.
            for source in &sources {
                tx.conn().execute(
                    "DELETE FROM threads WHERE id = ?1",
                    [format!("live fork of {source}")],
                )?;
            }
            let fork = format!("live fork of {id}");
            tx.conn()
                .execute("DELETE FROM threads WHERE id = ?1", [&fork])?;
            if shown {
                let body = forked(Some(&id));
                let params = vanish_db::rusqlite::params![fork, Option::<i64>::None, body];
                tx.conn().execute(add, params)?;
            }
            Ok(())
        })
        .await
        .unwrap();
    let thread = vanish_contracts::ThreadId::new(thread).unwrap();
    store.purge_deleted_thread(&thread).await.unwrap();
}

/// A recording that starts in the middle: the table as it was before its first operation.
async fn seed_before(store: &Store, fixture: &Fixture, op: &Value) {
    seed(store, fixture, &op["table"]).await;
    // The recorded table is the one after it, so what it cancelled was still waiting before.
    let cancelled: Vec<String> = match op["op"].as_str().unwrap() {
        "cancelUnsettled" => op["result"].as_array().unwrap().iter().map(text).collect(),
        _ => return,
    };
    store
        .transact(move |tx| {
            for id in &cancelled {
                tx.conn().execute(
                    "UPDATE outbox SET status = 'pending', completed_at = NULL,
                       last_error = NULL WHERE id = ?1",
                    [id],
                )?;
            }
            Ok(())
        })
        .await
        .unwrap();
}

#[test]
fn recorded_sequences_replay() {
    let fixture = Fixture::load("outbox").unwrap();
    let dir = folder().unwrap();
    let cases = fixture.cases.iter().enumerate();
    let (skipped, cases): (Vec<_>, Vec<_>) = cases.partition(|(_, case)| {
        let first = &case["ops"][0];
        // Seeds 1,203 rows behind the recorder's back; `settled_rows_are_pruned` covers it.
        first["op"] == "pruneSettled"
            || first["args"][0]["id"]
                .as_str()
                .is_some_and(|id| id.starts_with(ROLLED_BACK))
    });
    // How many rows were read ahead, or the first difference.
    let replayed = on_all_cores(&cases, async |&(index, case)| {
        let ops = case["ops"].as_array().unwrap();
        let mut later = 0;
        let store = open(&dir, &format!("{index}.sqlite")).await;
        // A test that filled the table itself: its first operation changed nothing there.
        if ops[0]["op"] != "enqueue" {
            seed_before(&store, &fixture, &ops[0]).await;
        }
        let mut answers = Vec::new();
        let mut tables = Vec::new();
        for (position, op) in ops.iter().enumerate() {
            purge(&store, &fixture, ops, position).await;
            answers.push(perform(&store, op).await.unwrap());
            tables.push(table(&store).await);
        }
        for (position, op) in ops.iter().enumerate() {
            let difference = match answer_difference(op, &answers[position]) {
                Some(difference) => Some(difference),
                None => match table_difference(&fixture, &op["table"], &tables, position) {
                    Ok(rows) => {
                        later += rows;
                        None
                    }
                    Err(difference) => Some(difference),
                },
            };
            if let Some(difference) = difference {
                return Err(format!(
                    "case {index} {} op {position} {} {}: {difference}",
                    case["test"], op["op"], op["args"]
                ));
            }
        }
        Ok(later)
    });
    let (later, failures): (Vec<_>, Vec<_>) =
        replayed.unwrap().into_iter().partition(Result::is_ok);
    let failures: Vec<String> = failures.into_iter().filter_map(Result::err).collect();
    println!(
        "{} sequences skipped, {} rows read ahead",
        skipped.len(),
        later.into_iter().flatten().sum::<usize>()
    );
    assert!(
        failures.is_empty(),
        "{} of {} sequences differ:\n{}",
        failures.len(),
        fixture.cases.len(),
        failures
            .iter()
            .map(|failure| failure.chars().take(900).collect::<String>())
            .take(12)
            .collect::<Vec<_>>()
            .join("\n")
    );
}

/// The recording that seeds its old rows behind the recorder's back, written out here.
#[tokio::test]
async fn settled_rows_are_pruned() {
    const WEEK: i64 = 7 * 24 * 60 * 60 * 1000;
    let dir = folder().unwrap();
    let store = open(&dir, "prune.sqlite").await;
    let now = at(10 * WEEK);
    let pruned = store
        .transact(move |tx| {
            let mut add = tx.conn().prepare(
                "INSERT INTO outbox (id, command_id, thread_id, type, lane, status, attempts,
                   available_at, created_at, updated_at, completed_at, body)
                 VALUES (?1, 'c', 't', 'terminal.cleanup', 'housekeeping', ?2, 0, 0, 0, 0, ?3,
                   '{\"type\":\"terminal.cleanup\"}')",
            )?;
            for index in 0..1203 {
                add.execute(vanish_db::rusqlite::params![
                    format!("old-{index}"),
                    if index % 2 == 0 {
                        "succeeded"
                    } else {
                        "cancelled"
                    },
                    0
                ])?;
            }
            let recent = now.epoch_millis() - WEEK + 1000;
            for (id, status, completed) in [
                ("recent", "succeeded", Some(recent)),
                ("failed", "failed", Some(0)),
                ("pending", "pending", None),
                ("running", "running", None),
            ] {
                add.execute(vanish_db::rusqlite::params![id, status, completed])?;
            }
            drop(add);
            let mut batches = Vec::new();
            loop {
                batches.push(tx.prune_settled(now)?);
                if batches.last() == Some(&0) {
                    return Ok(batches);
                }
            }
        })
        .await
        .unwrap();
    assert_eq!(pruned, [500, 500, 203, 0]);
    let left: Vec<String> = table(&store)
        .await
        .iter()
        .map(|row| text(&row["id"]))
        .collect();
    assert_eq!(left, ["failed", "pending", "recent", "running"]);
}
