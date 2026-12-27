//! Every state a lost process can leave, recovered as the original recovered it: the same events,
//! effects and counts, step by step (`fixtures/README.md`).
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::{Arc, Mutex};

use serde_json::{Value, json};
use vanish_contracts::{RunId, ThreadId};
use vanish_core::Env;
use vanish_core::dispatch::CommandSink;
use vanish_core::model::{
    BoxFuture, ClaimOptions, Clock as _, Command, DispatchResult, DomainEvent, Effect, EffectLane,
    EffectRequest, EffectStatus, Error, Write,
};
use vanish_core::recovery::{self, Recovered};
use vanish_core::store::{Store, reads};
use vanish_core::testing::{Fixture, StepClock, decode, diff, folder, lost_process};

/// Keeps the commands it is given.
#[derive(Default)]
struct Sent(Mutex<Vec<Command>>);

impl CommandSink for Sent {
    fn dispatch(&self, command: Command) -> BoxFuture<'_, Result<DispatchResult, Error>> {
        self.0.lock().unwrap().push(command);
        Box::pin(async {
            Ok(DispatchResult {
                sequence: 0,
                stored_events: Vec::new(),
                replayed: false,
            })
        })
    }
}

struct Server {
    env: Env,
    clock: Arc<StepClock>,
    sent: Sent,
}

async fn events_after(store: &Store, sequence: u64) -> (u64, Vec<DomainEvent>) {
    let stored = store
        .read(move |conn| reads::events_after(conn, None, sequence, None, 100_000))
        .await
        .unwrap();
    let last = stored.last().map_or(sequence, |event| event.sequence);
    (last, stored.into_iter().map(|event| event.event).collect())
}

async fn effects(store: &Store) -> Vec<Effect> {
    store
        .read(|conn| {
            let mut ids = conn.prepare("SELECT id FROM outbox ORDER BY id")?;
            let ids = ids.query_map([], |row| row.get::<_, String>(0))?;
            let mut effects = Vec::new();
            for id in ids {
                effects.extend(reads::effect(conn, &id?)?);
            }
            Ok(effects)
        })
        .await
        .unwrap()
}

fn counts(recovered: &Recovered) -> Value {
    json!({
        "terminalizedRuns": recovered.ended_runs,
        "stoppedSessions": recovered.stopped_sessions,
        "closedRequests": recovered.closed_requests,
        "retiredEffects": recovered.cancelled_effects,
        "requeuedEffects": recovered.requeued_effects,
    })
}

impl Server {
    async fn open(dir: &std::path::Path, case: &Value) -> Self {
        let (env, clock) = lost_process(dir, case).await.unwrap();
        Self {
            env,
            clock,
            sent: Sent::default(),
        }
    }

    /// Does one step and says what came of it, as the recording does.
    async fn step(&self, name: &str, wait: i64) -> Value {
        self.clock.advance(wait);
        match name {
            "startup" => counts(&recovery::at_start(&self.env).await.unwrap()),
            "shutdown" => counts(&recovery::after_shutdown(&self.env).await.unwrap()),
            "prepare" => {
                recovery::prepare_for_shutdown(&self.env).await.unwrap();
                Value::Null
            }
            "claim" => {
                let now = self.clock.now();
                let options = ClaimOptions {
                    lane: Some(EffectLane::Turns),
                    delegate_filter: None,
                    exclude_restart_continuations: false,
                };
                let claimed = self
                    .env
                    .store
                    .transact(move |tx| tx.claim_next(&options, now))
                    .await;
                json!(claimed.unwrap().map(|effect| effect.id))
            }
            "continue" => {
                for effect in effects(&self.env.store).await {
                    if effect.status == EffectStatus::Pending
                        && let EffectRequest::ProviderRuntimeContinue {
                            source_run_id,
                            process_loss_count,
                            ..
                        } = effect.request
                    {
                        self.go_on(&effect.thread_id, &source_run_id, process_loss_count)
                            .await;
                    }
                }
                let sent = std::mem::take(&mut *self.sent.0.lock().unwrap());
                serde_json::to_value(sent).unwrap()
            }
            other => panic!("unknown step {other}"),
        }
    }

    async fn go_on(&self, thread_id: &ThreadId, run_id: &RunId, losses: Option<u64>) {
        recovery::continue_restarted_run(&self.env, &self.sent, thread_id, run_id, losses, None)
            .await
            .unwrap();
    }
}

fn effect_as_recorded(effect: &Effect) -> Value {
    json!({
        "id": effect.id,
        "commandId": effect.command_id,
        "threadId": effect.thread_id,
        "request": effect.request,
        "status": effect.status,
        "attemptCount": effect.attempt_count,
        "lastError": effect.last_error,
    })
}

/// Where one case differs, at its first step that does.
async fn replay(case: &Value) -> Option<String> {
    let dir = folder().unwrap();
    let server = Server::open(&dir, case).await;
    let (mut sequence, _) = events_after(&server.env.store, 0).await;
    for (index, step) in case["steps"].as_array().unwrap().iter().enumerate() {
        let name = step["do"].as_str().unwrap();
        let result = server.step(name, step["wait"].as_i64().unwrap()).await;
        let mut found = Vec::new();
        // The original left a `/compact` that a restart cut undone, and what waited for it held for
        // ever. Here it is sent again.
        let compacts = case["name"]
            .as_str()
            .unwrap()
            .starts_with("running: a maintenance command");
        let recorded = if name == "continue" && compacts {
            assert_eq!(result[0]["text"], "/compact");
            json!([result[0]])
        } else if name == "continue" {
            let commands: Vec<Command> = decode(&step["result"], "commands").unwrap();
            serde_json::to_value(commands).unwrap()
        } else {
            step["result"].clone()
        };
        found.extend(diff(&recorded, &result, &[]).map(|diff| format!("result:\n{diff}")));
        let (last, events) = events_after(&server.env.store, sequence).await;
        sequence = last;
        let recorded: Vec<DomainEvent> = decode(&step["events"], "events").unwrap();
        let (expected, actual) = (kinds(&recorded), kinds(&events));
        if expected == actual {
            // Event ids are random; the ids of the payloads are compared above.
            let events = diff(
                &serde_json::to_value(&recorded).unwrap(),
                &serde_json::to_value(&events).unwrap(),
                &["id"],
            );
            found.extend(events.map(|diff| format!("events:\n{diff}")));
        } else {
            found.push(format!(
                "events:\n  expected {expected:?}\n  got      {actual:?}"
            ));
        }
        let effects: Vec<Value> = effects(&server.env.store)
            .await
            .iter()
            .map(effect_as_recorded)
            .collect();
        found.extend(
            diff(&step["effects"], &json!(effects), &[]).map(|diff| format!("effects:\n{diff}")),
        );
        if !found.is_empty() {
            return Some(format!(
                "{} step {index} {name}:\n{}",
                case["name"].as_str().unwrap(),
                found.join("\n")
            ));
        }
    }
    None
}

/// Type and record of each event.
fn kinds(events: &[DomainEvent]) -> Vec<String> {
    let events = serde_json::to_value(events).unwrap();
    let kind = |event: &Value| {
        format!(
            "{} {}",
            event["type"].as_str().unwrap(),
            event["payload"]["id"].as_str().unwrap_or_default()
        )
    };
    events.as_array().unwrap().iter().map(kind).collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
async fn every_state_recovers_as_it_did() {
    let cases = Fixture::load("recovery").unwrap().cases;
    let total = cases.len();
    let mut failures = Vec::new();
    let mut running = tokio::task::JoinSet::new();
    for case in cases {
        if running.len() == 16 {
            failures.extend(running.join_next().await.unwrap().unwrap());
        }
        running.spawn(async move { replay(&case).await });
    }
    failures.extend(running.join_all().await.into_iter().flatten());
    assert!(
        failures.is_empty(),
        "{} of {total} cases differ:\n{}",
        failures.len(),
        failures
            .iter()
            .take(25)
            .cloned()
            .collect::<Vec<_>>()
            .join("\n\n")
    );
}

/// `case` with its thread `t` renamed.
fn renamed(case: &Value, name: &str) -> Vec<Value> {
    let events = case["events"]
        .to_string()
        .replace("\"t\"", &format!("\"{name}\""))
        .replace(":t:", &format!(":{name}:"))
        .replace(":t\"", &format!(":{name}\""))
        .replace("setup:", &format!("setup:{name}:"));
    serde_json::from_str(&events).unwrap()
}

/// `cargo test --release -p vanish-core --test recovery -- --ignored --nocapture`
#[tokio::test(flavor = "multi_thread")]
#[ignore = "a measurement"]
async fn two_thousand_threads_of_which_twenty_are_unfinished() {
    const THREADS: usize = 2_000;
    const TURNS: usize = 20;
    let fixture = Fixture::load("recovery").unwrap();
    let find = |name: &str| {
        let named = |case: &&Value| case["name"].as_str() == Some(name);
        fixture.cases.iter().find(named).unwrap()
    };
    let (finished, cut) = (
        find("nothing: a finished thread / crash"),
        find("running: a turn at work / crash"),
    );
    let mut empty = finished.clone();
    empty["events"] = json!([]);
    let dir = folder().unwrap();
    let server = Server::open(&dir, &empty).await;
    let now = server.clock.now();
    // A planned stop with 20 turns at work, then a crash with 20 others.
    let rounds: [(std::ops::Range<usize>, &[&str]); 2] = [
        (0..THREADS, &["prepare", "shutdown", "startup"]),
        (THREADS..THREADS + 20, &["startup", "startup"]),
    ];
    for (threads, steps) in rounds {
        for index in threads {
            let is_cut = index % 100 == 0 || index >= THREADS;
            let source = if is_cut { cut } else { finished };
            let mut events = renamed(source, &format!("t{index}"));
            // Older turns: copies of the ended run and its rows under other ids.
            let old: Vec<Value> = renamed(finished, &format!("t{index}"))
                .into_iter()
                .filter(|event| {
                    let kind = event["type"].as_str().unwrap();
                    !kind.starts_with("thread.")
                        && !kind.starts_with("provider-session")
                        && !kind.starts_with("provider-thread")
                })
                .collect();
            for turn in 2..TURNS + 2 {
                let text = Value::Array(old.clone())
                    .to_string()
                    .replace(&format!("run:t{index}:1"), &format!("run:t{index}:{turn}"))
                    .replace(
                        &format!("item:t{index}:"),
                        &format!("item:t{index}:{turn}."),
                    )
                    .replace(
                        &format!("setup:t{index}:"),
                        &format!("setup:t{index}:{turn}."),
                    )
                    .replace("\"ordinal\":1", &format!("\"ordinal\":{turn}"));
                let mut copies: Vec<Value> = serde_json::from_str(&text).unwrap();
                // The cut turn is the latest.
                copies.append(&mut events);
                events = copies;
            }
            // The thread itself comes first.
            events.sort_by_key(|event| event["type"] != "thread.created");
            let events: Vec<DomainEvent> = decode(&Value::Array(events), "events").unwrap();
            let write = Write {
                events,
                now: Some(now),
                ..Write::default()
            };
            server
                .env
                .store
                .transact(move |tx| tx.write(write))
                .await
                .unwrap();
        }
        for name in steps {
            let started = std::time::Instant::now();
            let result = server.step(name, 1000).await;
            println!("{name}: {:?} {result}", started.elapsed());
        }
    }
    let size = std::fs::metadata(dir.join("store.sqlite")).unwrap().len();
    println!("database {} MB", size / 1_000_000);
}
