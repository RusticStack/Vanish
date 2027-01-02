#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::{BTreeMap, HashMap};

use serde_json::Value;
use vanish_contracts::ThreadId;

use super::*;
use crate::model::Clock as _;
use crate::testing::{Fixture, folder, lost_process};

fn case<'a>(fixture: &'a Fixture, name: &str) -> &'a Value {
    let named = |case: &&Value| case["name"].as_str() == Some(name);
    fixture.cases.iter().find(named).unwrap()
}

/// Effects by type and status, and runs by status.
async fn summary(env: &Env) -> BTreeMap<String, i64> {
    env.store
        .read(|conn| {
            let mut statement = conn.prepare(
                "SELECT json_extract(body, '$.type') || ' ' || status, count(*) FROM outbox GROUP BY 1
                 UNION ALL SELECT 'run ' || status, count(*) FROM runs GROUP BY 1",
            )?;
            let rows = statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
            Ok(rows.collect::<Result<_, _>>()?)
        })
        .await
        .unwrap()
}

/// A crash after `count` threads also rolls back any siblings in the same transaction.
async fn cut_recovery(env: &Env, mut count: usize) {
    let groups = env.store.read(|conn| reads::groups(conn, 1)).await.unwrap();
    for group in groups {
        if count == 0 {
            break;
        }
        let size = group.len();
        let env_in = env.clone();
        let result = env
            .store
            .transact(move |tx| {
                let settings = env_in.settings.settings();
                let now = env_in.clock.now();
                let mut stopped = HashMap::new();
                for thread_id in group.iter().take(count) {
                    reconcile::thread(
                        tx,
                        &*env_in.ids,
                        &settings,
                        thread_id,
                        Trigger::Startup,
                        &mut stopped,
                        now,
                    )?;
                }
                if count < size {
                    return Err(Error::StoredRecord {
                        table: "cut",
                        cause: String::new(),
                    });
                }
                Ok(())
            })
            .await;
        if count < size {
            assert!(matches!(
                result,
                Err(Error::StoredRecord { table: "cut", .. })
            ));
            break;
        }
        result.unwrap();
        count -= size;
    }
}

#[tokio::test]
async fn a_crash_while_recovering_a_shared_session_preserves_each_continuation() {
    let fixture = Fixture::load("recovery").unwrap();
    let shared = case(&fixture, "sessions: one shared by three threads / crash");
    for (done, stopped, damaged) in [
        (1, false, false),
        (2, false, false),
        (3, false, false),
        (0, true, false),
        (0, false, true),
    ] {
        let dir = folder().unwrap();
        let (env, clock) = lost_process(&dir, shared).await.unwrap();
        if stopped || damaged {
            env.store
                .transact(move |tx| {
                    if stopped {
                        tx.conn().execute(
                            "UPDATE provider_sessions SET status = 'stopped',
                               body = json_set(body, '$.status', 'stopped') WHERE id = 'shared'",
                            [],
                        )?;
                    } else {
                        tx.conn()
                            .execute("UPDATE runs SET body = '{}' WHERE id = 'run:b:1'", [])?;
                    }
                    Ok(())
                })
                .await
                .unwrap();
        }
        cut_recovery(&env, done).await;
        for pass in 1..=2 {
            clock.advance(1000);
            let recovered = at_start(&env).await.unwrap();
            if pass == 1 {
                assert_eq!(recovered.unreadable, usize::from(damaged), "{recovered:?}");
            }
            let continued = env.store.read(|conn| {
                let mut statement = conn.prepare(
                    "SELECT thread_id FROM outbox WHERE status = 'pending'
                       AND json_extract(body, '$.type') = 'provider-runtime.continue' ORDER BY thread_id",
                )?;
                let rows = statement.query_map([], |row| row.get::<_, String>(0))?;
                Ok(rows.collect::<Result<Vec<_>, _>>()?)
            }).await.unwrap();
            let expected: &[&str] = if stopped {
                &[]
            } else if damaged {
                &["c"]
            } else {
                &["b", "c"]
            };
            assert_eq!(
                continued, expected,
                "after {done}, stopped={stopped}, damaged={damaged}, pass={pass}: {recovered:?}"
            );
        }
    }
}

#[tokio::test]
async fn a_crash_during_recovery_neither_loses_nor_doubles_a_turn() {
    let fixture = Fixture::load("recovery").unwrap();
    let ten = case(&fixture, "ten agents at work / crash");
    for done in [0, 1, 6, 10] {
        let dir = folder().unwrap();
        let (env, clock) = lost_process(&dir, ten).await.unwrap();
        cut_recovery(&env, done).await;
        clock.advance(1000);
        at_start(&env).await.unwrap();
        let expected = [
            ("provider-runtime.continue pending".to_owned(), 10),
            ("run cancelled".to_owned(), 10),
        ];
        assert_eq!(
            summary(&env).await,
            BTreeMap::from(expected),
            "after {done} threads"
        );
    }
}

/// The start is queued only once every thread is done. A crash before that leaves the run
/// without a start, which must not look like one that is under way.
#[tokio::test]
async fn a_crash_before_the_resends_are_queued_keeps_the_prompts() {
    let fixture = Fixture::load("recovery").unwrap();
    let states = [
        ("starting: a delegated prompt / crash", "run starting", 1),
        (
            "starting: the user's first prompt / planned restart",
            "run queued",
            0,
        ),
    ];
    for (name, run, starts) in states {
        let dir = folder().unwrap();
        let (env, clock) = lost_process(&dir, case(&fixture, name)).await.unwrap();
        prepare_for_shutdown(&env).await.unwrap();
        after_shutdown(&env).await.unwrap();
        clock.advance(1000);
        cut_recovery(&env, 1).await;
        clock.advance(1000);
        at_start(&env).await.unwrap();
        let summary = summary(&env).await;
        assert_eq!(summary.get(run), Some(&1), "{name}: {summary:?}");
        let pending = summary.get("provider-turn.start pending").copied();
        assert_eq!(pending.unwrap_or(0), starts, "{name}: {summary:?}");
    }
}

/// Its run waits for the turn, and one that is cancelled waits for a person.
#[tokio::test]
async fn the_prompt_of_a_workflow_step_is_sent_again_unless_it_was_taken() {
    let fixture = Fixture::load("recovery").unwrap();
    let states = [
        ("starting: a delegated prompt / crash", "run starting", 1),
        (
            "running: a delegated prompt the provider never accepted / crash",
            "run starting",
            1,
        ),
        (
            "starting: a provider turn exists / crash",
            "run cancelled",
            0,
        ),
        ("running: a turn at work / crash", "run cancelled", 0),
    ];
    for (name, run, starts) in states {
        let mut case = case(&fixture, name).clone();
        for event in case["events"].as_array_mut().unwrap() {
            if event["type"] == "message.updated" {
                event["payload"]["createdBy"] = "system".into();
                event["payload"]["creationSource"] = "server".into();
            }
        }
        let dir = folder().unwrap();
        let (env, clock) = lost_process(&dir, &case).await.unwrap();
        for _ in 0..2 {
            clock.advance(1000);
            at_start(&env).await.unwrap();
        }
        let summary = summary(&env).await;
        assert_eq!(summary.get(run), Some(&1), "{name}: {summary:?}");
        let pending = summary.get("provider-turn.start pending").copied();
        assert_eq!(pending.unwrap_or(0), starts, "{name}: {summary:?}");
    }
}

/// The run is cancelled in every one of them.
#[tokio::test]
async fn a_cut_run_still_tells_how_its_turn_had_ended() {
    let fixture = Fixture::load("recovery").unwrap();
    let states = [
        (
            "running: the provider turn has ended / crash",
            "completed",
            Some(RunStatus::Completed),
        ),
        (
            "running: the provider turn has ended / crash",
            "failed",
            Some(RunStatus::Failed),
        ),
        ("running: a turn at work / crash", "running", None),
        ("running: stop was asked for / crash", "completed", None),
    ];
    for (name, turn, ended) in states {
        let mut case = case(&fixture, name).clone();
        for event in case["events"].as_array_mut().unwrap() {
            if event["type"] == "provider-turn.updated" {
                event["payload"]["status"] = turn.into();
            }
        }
        let dir = folder().unwrap();
        let (env, clock) = lost_process(&dir, &case).await.unwrap();
        clock.advance(1000);
        at_start(&env).await.unwrap();
        let found = env
            .store
            .read(|conn| {
                let runs = records::runs(conn, &ThreadId::new("t").unwrap())?;
                assert_eq!(runs.len(), 1);
                assert_eq!(runs[0].status, RunStatus::Cancelled);
                end_before_cut(conn, &runs[0])
            })
            .await
            .unwrap();
        assert_eq!(found, ended, "{name}: {turn}");
    }
}

#[tokio::test]
async fn one_damaged_thread_does_not_keep_the_others_from_recovering() {
    let fixture = Fixture::load("recovery").unwrap();
    let ten = case(&fixture, "ten agents at work / crash");
    for at_stop in [false, true] {
        let dir = folder().unwrap();
        let (env, _) = lost_process(&dir, ten).await.unwrap();
        env.store
            .transact(|tx| {
                tx.conn()
                    .execute("UPDATE runs SET body = '{}' WHERE id = 'run:t4:1'", [])?;
                Ok(())
            })
            .await
            .unwrap();
        let recovered = if at_stop {
            after_shutdown(&env).await.unwrap()
        } else {
            at_start(&env).await.unwrap()
        };
        assert_eq!(
            (
                recovered.threads,
                recovered.unreadable,
                recovered.ended_runs
            ),
            (10, 1, 9)
        );
    }
}

/// A start costs what is unfinished, not what is stored.
#[tokio::test]
async fn finding_unfinished_work_reads_no_whole_table() {
    let dir = folder().unwrap();
    let store = crate::testing::empty_store(&dir, "plan").await.unwrap();
    store
        .read(|conn| {
            let names = |sql: &str| -> Vec<String> {
                let mut statement = conn.prepare(sql).unwrap();
                let rows = statement.query_map([], |row| row.get(0)).unwrap();
                rows.collect::<Result<_, _>>().unwrap()
            };
            let tables = names("SELECT name FROM sqlite_master WHERE type = 'table'");
            // Indexes that hold only what is still open; others grow with the history.
            let open = [
                "items_open",
                "outbox_open",
                "provider_sessions_live",
                "records_asking",
                "records_open",
                "records_pending",
                "runs_live",
                "subagents_open",
            ];
            let lists = [
                ("unfinished", reads::UNFINISHED),
                ("continuable", reads::CONTINUABLE),
            ];
            for (name, sql) in lists.into_iter().chain(reads::OF_THREAD) {
                let mut statement = conn.prepare(&format!("EXPLAIN QUERY PLAN {sql}"))?;
                let count = statement.parameter_count();
                let params = vec!["t"; count];
                let steps = statement
                    .query_map(vanish_db::rusqlite::params_from_iter(params), |row| {
                        row.get::<_, String>(3)
                    })?
                    .collect::<Result<Vec<_>, _>>()?;
                for step in &steps {
                    let Some(rest) = step.strip_prefix("SCAN ") else {
                        continue;
                    };
                    let words: Vec<&str> = rest.split(' ').collect();
                    let whole_table = tables.iter().any(|table| table == words[0]);
                    let narrow = open.iter().any(|index| words.contains(index));
                    assert!(
                        !whole_table || narrow,
                        "{name}: {step}\n{}",
                        steps.join("\n")
                    );
                }
            }
            Ok(())
        })
        .await
        .unwrap();
}

#[tokio::test]
async fn a_limit_that_still_holds_is_reported_before_the_effects_start() {
    let fixture = Fixture::load("recovery").unwrap();
    // A finished thread whose only run failed at a limit.
    let mut state = case(&fixture, "nothing: a finished thread / crash").clone();
    for event in state["events"].as_array_mut().unwrap() {
        if event["type"].as_str().unwrap().starts_with("run.") {
            event["payload"]["status"] = "failed".into();
        }
    }
    let dir = folder().unwrap();
    let (env, clock) = lost_process(&dir, &state).await.unwrap();
    let now = clock.now();
    let events = state["events"].as_array().unwrap();
    let root = events
        .iter()
        .find_map(|event| event["payload"]["rootNodeId"].as_str())
        .unwrap()
        .to_owned();
    env.store
        .transact(move |tx| {
            let thread_id = ThreadId::new("t").unwrap();
            let failure = serde_json::from_value(serde_json::json!({
                "id": "limit", "type": "error", "threadId": "t", "runId": "run:t:1",
                "nodeId": root, "providerThreadId": null, "providerTurnId": null,
                "nativeItemRef": null, "parentItemId": null, "ordinal": 9, "status": "failed",
                "title": null, "startedAt": now, "completedAt": now, "updatedAt": now,
                "failure": {
                    "class": "usage_limit", "message": "Limit", "code": null, "retryable": null,
                    "resetAt": "2026-01-05T12:00:00.000Z",
                },
            }))
            .unwrap();
            let id = vanish_contracts::EventId::new("limit").unwrap();
            let meta = crate::model::EventMeta::new(id, thread_id, now);
            tx.write(crate::model::Write {
                events: vec![
                    meta.event(crate::model::EventBody::TurnItemUpdated(Box::new(failure))),
                ],
                now: Some(now),
                ..Default::default()
            })
        })
        .await
        .unwrap();
    at_start(&env).await.unwrap();
    let limits = env
        .store
        .read(move |conn| active_usage_limits(conn, now))
        .await
        .unwrap();
    let limits: Vec<_> = limits
        .iter()
        .map(|limit| {
            (
                limit.provider_instance_id.as_str(),
                limit.reset_at.as_deref(),
            )
        })
        .collect();
    assert_eq!(limits, [("codex", Some("2026-01-05T12:00:00.000Z"))]);
    let after = DateTimeUtc::parse("2026-01-05T12:00:01.000Z").unwrap();
    let limits = env
        .store
        .read(move |conn| active_usage_limits(conn, after))
        .await;
    assert_eq!(limits.unwrap(), []);
}
