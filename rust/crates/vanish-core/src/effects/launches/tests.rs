#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicI64, Ordering};
use std::time::Duration;

use serde_json::json;
use tokio::task::JoinHandle;
use tokio::time::Instant;

use super::*;
use crate::testing::{Fixture, StepClock, decode};

/// A provider list that a test edits.
struct List {
    facts: Mutex<Vec<AccountFacts>>,
    changes: watch::Sender<()>,
}

impl List {
    fn new(facts: Vec<AccountFacts>) -> Arc<Self> {
        Arc::new(Self {
            facts: Mutex::new(facts),
            changes: watch::Sender::new(()),
        })
    }

    fn set(&self, facts: AccountFacts) {
        let mut list = self.facts.lock().unwrap();
        let id = &facts.provider.instance_id;
        let place = list
            .iter()
            .position(|known| known.provider.instance_id == *id);
        list[place.unwrap()] = facts;
        drop(list);
        self.changes.send_replace(());
    }
}

impl Accounts for List {
    fn list(&self) -> Vec<AccountFacts> {
        self.facts.lock().unwrap().clone()
    }

    fn changes(&self) -> watch::Receiver<()> {
        self.changes.subscribe()
    }
}

fn facts(recorded: &Value) -> AccountFacts {
    let models: Vec<Value> = recorded["models"]
        .as_array()
        .unwrap()
        .iter()
        .map(|model| {
            let mut model = model.clone();
            model["name"] = model["slug"].clone();
            model["isCustom"] = false.into();
            model["capabilities"] = Value::Null;
            model
        })
        .collect();
    let usage = recorded["usage"]
        .as_array()
        .unwrap()
        .iter()
        .map(|usage| UsageReport {
            limits: decode(&usage["limits"], "limits").unwrap(),
            partial: usage["partial"].as_bool().unwrap(),
        });
    AccountFacts {
        provider: decode(
            &json!({
                "instanceId": recorded["id"], "driver": recorded["driver"],
                "auth": recorded["auth"], "models": models,
                "enabled": true, "installed": true, "version": null, "status": "ready",
                "checkedAt": recorded["loginCheckedAt"], "slashCommands": [], "skills": [],
            }),
            "provider",
        )
        .unwrap(),
        sign_in: recorded["signIn"].as_str().map(str::to_owned),
        checked: recorded["checked"].as_bool().unwrap(),
        login_checked_at: decode(&recorded["loginCheckedAt"], "loginCheckedAt").unwrap(),
        usage: usage.collect(),
    }
}

fn instance(id: &str, checked: bool) -> AccountFacts {
    facts(&json!({
        "id": id, "driver": "codex", "signIn": id, "checked": checked, "models": [],
        "auth": {"status": if checked { "authenticated" } else { "unknown" }},
        "loginCheckedAt": "2026-01-05T10:00:00.000Z", "usage": [],
    }))
}

fn attempt(id: &str) -> RunAttemptId {
    RunAttemptId::new(id).unwrap()
}

async fn settle() {
    for _ in 0..40 {
        tokio::task::yield_now().await;
    }
}

/// One start of a recorded case.
struct Start {
    job: Value,
    /// Set while it waits; gives the admission back.
    waiting: Option<JoinHandle<Admission>>,
    admission: Option<Admission>,
}

struct Case {
    clock: Arc<StepClock>,
    list: Arc<List>,
    launches: Arc<Launches>,
    slot: LaunchSlot,
    timed: TimedRetries,
    starts: IndexMap<String, Start>,
}

impl Case {
    fn new(case: &Value) -> Self {
        let start = DateTimeUtc::from_epoch_millis(case["start"].as_i64().unwrap()).unwrap();
        let clock = Arc::new(StepClock::new(start));
        let list = List::new(
            case["providers"]
                .as_array()
                .unwrap()
                .iter()
                .map(facts)
                .collect(),
        );
        let capacity = usize::try_from(case["capacity"].as_u64().unwrap()).unwrap();
        Self {
            launches: Launches::new(list.clone(), clock.clone()),
            clock,
            list,
            slot: LaunchSlot::detached(capacity),
            timed: TimedRetries::new(),
            starts: IndexMap::new(),
        }
    }

    fn start(&mut self, step: &Value) -> &mut Start {
        self.starts.get_mut(step["id"].as_str().unwrap()).unwrap()
    }

    async fn step(&mut self, step: &Value) {
        let text = |name: &str| step[name].as_str().unwrap();
        match text("do") {
            "advance" => {
                self.clock.advance(step["ms"].as_i64().unwrap());
                // What the timers of the waiting starts do.
                self.launches.change(|_, _| ());
            }
            "acquire" => {
                let (launches, slot, job) =
                    (self.launches.clone(), self.slot.clone(), step.clone());
                let start = Start {
                    job: job.clone(),
                    waiting: Some(tokio::spawn(async move {
                        let text = |name: &str| job[name].as_str();
                        launches
                            .acquire(
                                &ProviderInstanceId::new(text("instance").unwrap()).unwrap(),
                                &ThreadId::new(text("parent").unwrap()).unwrap(),
                                &attempt(text("id").unwrap()),
                                &slot,
                                text("model").unwrap(),
                                text("checkout"),
                            )
                            .await
                            .unwrap()
                    })),
                    admission: None,
                };
                self.starts.insert(text("id").to_owned(), start);
            }
            "observe" => {
                let current = step["loginCurrent"].as_bool();
                let is_current = |_: Option<&ServerProviderAuth>| current;
                let item: OrchestrationV2TurnItemError = decode(&step["item"], "item").unwrap();
                self.launches.observe(
                    &ProviderInstanceId::new(text("instance")).unwrap(),
                    Observation {
                        item: &item,
                        model: text("model"),
                        rate_limited: step["rateLimited"].as_bool().unwrap(),
                        model_cooldown: Some(step["modelCooldown"].clone())
                            .filter(|cooldown| !cooldown.is_null()),
                        login_is_current: current.is_some().then_some(&is_current),
                    },
                    &mut self.timed,
                );
            }
            "persisted" => {
                self.list.set(facts(&step["facts"]));
                self.launches.observe_persisted(&ActiveLimit {
                    provider_instance_id: ProviderInstanceId::new(text("instance")).unwrap(),
                    reset_at: step["limit"]["resetAt"].as_str().map(str::to_owned),
                    updated_at: decode(&step["limit"]["updatedAt"], "updatedAt").unwrap(),
                    model: step["limit"]["model"].as_str().unwrap().to_owned(),
                });
            }
            "provider" => self.list.set(facts(&step["facts"])),
            "checked" => {
                for changed in step["facts"].as_array().unwrap() {
                    self.list.set(facts(changed));
                }
            }
            "valid" => {
                let admission = self.start(step).admission.as_ref().unwrap();
                assert_eq!(admission.valid(), step["valid"].as_bool().unwrap());
            }
            "retry" => {
                let start = self.start(step);
                let mut admission = start.admission.take().unwrap();
                start.waiting = Some(tokio::spawn(async move {
                    admission.retry().await.unwrap();
                    admission
                }));
            }
            "accepted" => self.launches.accepted(&attempt(text("id"))),
            "finish" => {
                let succeeded = step["succeeded"].as_bool().unwrap();
                self.launches.finish(&attempt(text("id")), succeeded);
                self.starts.shift_remove(text("id"));
            }
            "release" => {
                let start = self.starts.shift_remove(text("id")).unwrap();
                if let Some(waiting) = start.waiting {
                    waiting.abort();
                }
            }
            other => panic!("unknown step {other}"),
        }
        settle().await;
        for start in self.starts.values_mut() {
            if let Some(waiting) = start.waiting.take_if(|waiting| waiting.is_finished()) {
                start.admission = Some(waiting.await.unwrap());
            }
        }
    }

    /// The starts that may go, and what the worker leaves in the outbox.
    fn outcome(&self) -> (Vec<&str>, Value) {
        let granted = self
            .starts
            .values()
            .filter(|start| start.admission.is_some());
        let granted = granted
            .map(|start| start.job["id"].as_str().unwrap())
            .collect();
        (granted, json!(self.launches.quota_blocks()))
    }
}

/// `tests/recovery_record/launches.test.ts` recorded what the original did in each case.
#[tokio::test(start_paused = true)]
async fn starts_go_when_they_did() {
    let cases = Fixture::load("launches").unwrap().cases;
    assert!(!cases.is_empty());
    let mut failures = Vec::new();
    for case in &cases {
        let mut replay = Case::new(case);
        settle().await;
        for (index, step) in case["steps"].as_array().unwrap().iter().enumerate() {
            replay.step(step).await;
            let (granted, blocks) = replay.outcome();
            let expected = (
                step["granted"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|id| id.as_str().unwrap())
                    .collect(),
                step["blocks"].clone(),
            );
            if (granted, blocks) != expected {
                failures.push(format!(
                    "{} step {index} {}: expected {expected:?}, got {:?}",
                    case["name"],
                    step["do"],
                    replay.outcome()
                ));
                break;
            }
        }
    }
    let shown = failures
        .iter()
        .take(12)
        .cloned()
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        failures.is_empty(),
        "{} of {} cases differ:\n{shown}",
        failures.len(),
        cases.len()
    );
}

/// Follows tokio's clock, which a paused test moves.
/// Tokio's time, and what the clock went on while no timer ran.
struct TokioClock(Instant, AtomicI64);

impl Clock for TokioClock {
    fn now(&self) -> DateTimeUtc {
        let passed = i64::try_from(self.0.elapsed().as_millis()).unwrap();
        let slept = self.1.load(Ordering::Relaxed);
        DateTimeUtc::from_epoch_millis(1_767_607_200_000 + passed + slept).unwrap()
    }
}

struct World {
    list: Arc<List>,
    clock: Arc<TokioClock>,
    launches: Arc<Launches>,
    begin: Instant,
    /// When each start went out, in ms.
    started: Arc<Mutex<BTreeMap<String, u128>>>,
}

impl World {
    fn new(facts: Vec<AccountFacts>) -> Self {
        let list = List::new(facts);
        let clock = Arc::new(TokioClock(Instant::now(), AtomicI64::new(0)));
        Self {
            launches: Launches::new(list.clone(), clock.clone()),
            list,
            clock,
            begin: Instant::now(),
            started: Arc::default(),
        }
    }

    /// A start that runs for `runs` once it may go.
    fn start(&self, id: &str, instance: &str, parent: &str, runs: Duration) -> JoinHandle<()> {
        let (launches, started, begin) = (self.launches.clone(), self.started.clone(), self.begin);
        let (id, instance, parent) = (id.to_owned(), instance.to_owned(), parent.to_owned());
        tokio::spawn(async move {
            let instance = ProviderInstanceId::new(instance).unwrap();
            let parent = ThreadId::new(parent).unwrap();
            let slot = LaunchSlot::detached(1);
            let attempt = attempt(&id);
            let mut admission = launches
                .acquire(&instance, &parent, &attempt, &slot, "m", None)
                .await
                .unwrap();
            while !admission.valid() {
                admission.retry().await.unwrap();
            }
            started
                .lock()
                .unwrap()
                .insert(id, begin.elapsed().as_millis());
            tokio::time::sleep(runs).await;
            launches.finish(&attempt, true);
        })
    }

    fn started(&self) -> Vec<(String, u128)> {
        let mut started: Vec<_> = self.started.lock().unwrap().clone().into_iter().collect();
        started.sort_by_key(|(_, at)| *at);
        started
    }

    fn limited(&self, instance: &str, failure: Value, retry: Value) {
        let now = self.clock.now();
        let mut item = json!({
            "type": "error", "id": "e", "threadId": "t", "runId": null, "nodeId": null,
            "providerThreadId": "pt", "providerTurnId": null, "nativeItemRef": null,
            "parentItemId": null, "ordinal": 1, "title": null, "startedAt": now,
            "completedAt": null, "updatedAt": now, "failure": failure, "status": "failed",
        });
        if !retry.is_null() {
            item["retry"] = retry;
            item["status"] = "running".into();
        }
        let item: OrchestrationV2TurnItemError = decode(&item, "item").unwrap();
        self.launches.observe(
            &ProviderInstanceId::new(instance).unwrap(),
            Observation {
                item: &item,
                model: "m",
                rate_limited: false,
                model_cooldown: None,
                login_is_current: None,
            },
            &mut TimedRetries::new(),
        );
    }
}

/// `EffectWorker.test.ts`: "a 429 delays only that provider and retries rotate parents".
#[tokio::test(start_paused = true)]
async fn a_refusal_delays_only_its_account_and_parents_take_turns() {
    let world = World::new(vec![instance("codex", true), instance("other", true)]);
    world.limited(
        "codex",
        json!({
            "class": "transport_error", "code": "responseStreamDisconnected", "retryable": true,
            "message": "exceeded retry limit, last status: 429 Too Many Requests",
        }),
        json!({"attempt": 1, "maxAttempts": null, "retryDelayMs": 10_000}),
    );
    let starts = [
        world.start("0", "codex", "p", Duration::from_secs(65)),
        world.start("1", "codex", "p", Duration::ZERO),
        world.start("2", "codex", "q", Duration::ZERO),
        world.start("other", "other", "p", Duration::ZERO),
    ];
    for start in starts {
        start.await.unwrap();
    }
    let started = world.started();
    let order: Vec<&str> = started.iter().map(|(id, _)| id.as_str()).collect();
    assert_eq!(order, ["other", "0", "2", "1"], "{started:?}");
    assert_eq!(started[1].1, 10_000);
    assert!(started[2].1 >= 75_000, "{started:?}");
}

/// Nothing is known about an account before its first check, so nothing starts on it.
#[tokio::test(start_paused = true)]
async fn nothing_starts_before_the_account_was_checked() {
    let world = World::new(vec![instance("codex", false)]);
    let waiting = world.start("0", "codex", "p", Duration::ZERO);
    // An instance that was removed has nothing to check: its start fails by itself.
    world
        .start("gone", "gone", "p", Duration::ZERO)
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_secs(3600)).await;
    assert_eq!(world.started().len(), 1);
    world.list.set(instance("codex", true));
    waiting.await.unwrap();
    assert_eq!(world.started()[1], ("0".to_owned(), 3_600_000));
}

/// The outbox keeps the starts of an account at its limit, and the worker hears when they may go,
/// also when that happens between its two questions.
#[tokio::test(start_paused = true)]
async fn the_worker_hears_when_a_limit_ends() {
    let world = World::new(vec![instance("codex", true)]);
    let limited = |after: i64| {
        let reset = world.clock.now().epoch_millis() + after;
        let reset = DateTimeUtc::from_epoch_millis(reset).unwrap();
        let failure = json!({
            "class": "usage_limit", "message": "Limit", "code": null, "retryable": null,
            "resetAt": reset,
        });
        world.limited("codex", failure, Value::Null);
    };
    limited(60_000);
    assert_eq!(world.launches.quota_blocks(), [("codex".to_owned(), None)]);
    world.launches.quota_changed().await;
    assert_eq!(world.begin.elapsed().as_millis(), 60_000);
    assert_eq!(world.launches.quota_blocks(), []);

    limited(60_000);
    assert_eq!(world.launches.quota_blocks().len(), 1);
    tokio::time::sleep(Duration::from_secs(61)).await;
    world.launches.finish(&attempt("another"), true);
    let asked = Instant::now();
    world.launches.quota_changed().await;
    assert_eq!(asked.elapsed(), Duration::ZERO);
}

#[tokio::test(start_paused = true)]
async fn a_limit_that_ended_while_the_computer_slept_ends_soon_after() {
    const DAY: i64 = 86_400_000;
    let world = World::new(vec![instance("codex", true)]);
    let reset = DateTimeUtc::from_epoch_millis(world.clock.now().epoch_millis() + DAY).unwrap();
    let failure = json!({
        "class": "usage_limit", "message": "Limit", "code": null, "retryable": null,
        "resetAt": reset,
    });
    world.limited("codex", failure, Value::Null);
    assert_eq!(world.launches.quota_blocks().len(), 1);
    let sleeps = async {
        tokio::time::sleep(Duration::from_secs(1)).await;
        world.clock.1.store(DAY, Ordering::Relaxed);
    };
    tokio::join!(world.launches.quota_changed(), sleeps);
    assert!(world.begin.elapsed() <= Duration::from_secs(5 * 60));
}
