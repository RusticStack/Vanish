//! Scheduled and webhook tasks over a real database, with a stand-in core.
#![allow(clippy::unwrap_used, clippy::indexing_slicing, clippy::panic)]

mod support;

use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use support::{FakeClock, Hang, StandIn};
use tokio::sync::Notify;
use vanish_contracts as wire;
use vanish_db::Database;
use vanish_workflows::tasks::{Delivered, HookCall, ScheduledTasks};
use wire::ScheduledTaskRunStatus as Ran;

struct Home {
    dir: tempfile::TempDir,
    clock: FakeClock,
    host: Arc<StandIn>,
    wake: Arc<Notify>,
}

impl Home {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let host = StandIn::new(dir.path().to_owned());
        Self {
            dir,
            clock: FakeClock::at("2026-07-01T10:00:00Z"),
            host,
            wake: Arc::new(Notify::new()),
        }
    }

    async fn open(&self) -> ScheduledTasks {
        let db = Database::open(self.dir.path().join("state.sqlite")).unwrap();
        ScheduledTasks::open(
            db,
            self.host.clone(),
            Arc::new(self.clock.clone()),
            self.wake.clone(),
        )
        .await
        .unwrap()
    }

    fn launches(&self) -> usize {
        self.host.seen.lock().unwrap().launches.len()
    }
}

fn upsert(schedule: Value, more: Value) -> wire::ScheduledTaskUpsertInput {
    let mut input = json!({
        "title": "Nightly",
        "prompt": "Look around.",
        "enabled": true,
        "schedule": schedule,
        "projectId": "project-1",
        "workspaceStrategy": { "type": "root" },
        "modelSelection": support::model(),
        "runtimeMode": "full-access",
        "interactionMode": "default",
    });
    for (key, value) in more.as_object().unwrap() {
        input[key] = value.clone();
    }
    support::input(input)
}

async fn only(tasks: &ScheduledTasks) -> wire::ScheduledTask {
    tasks.list().await.unwrap().tasks.remove(0)
}

async fn until(tasks: &ScheduledTasks, what: &str, ready: impl Fn(&[wire::ScheduledTask]) -> bool) {
    let mut changes = tasks.subscribe();
    let started = Instant::now();
    loop {
        let list = tasks.list().await.unwrap().tasks;
        if ready(&list) {
            return;
        }
        let left = Duration::from_secs(20).saturating_sub(started.elapsed());
        let changed = tokio::time::timeout(left, changes.changed()).await;
        assert!(changed.is_ok(), "waited for {what}: {list:#?}");
    }
}

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap()
}

#[test]
fn an_interval_runs_once_per_slot_across_restarts() {
    let home = Home::new();
    let hourly = json!({ "type": "interval", "everyMs": 3_600_000 });
    let first = runtime();
    first.block_on(async {
        let tasks = home.open().await;
        tasks.upsert(upsert(hourly, json!({}))).await.unwrap();
        let due = "2026-07-01T11:00:00Z".parse().unwrap();
        assert_eq!(tasks.run_due().await, Some(due));
        assert_eq!(home.launches(), 0);
        home.clock.set("2026-07-01T11:00:02Z");
        tasks.run_due().await;
        until(&tasks, "the run", |t| {
            t[0].last_run_status == Ran::Succeeded
        })
        .await;
    });
    drop(first);
    runtime().block_on(async {
        let tasks = home.open().await;
        // Counted from the slot that was due, not from when it got there.
        let due = "2026-07-01T12:00:00Z".parse().unwrap();
        assert_eq!(tasks.run_due().await, Some(due));
        assert_eq!(home.launches(), 1);
        assert_eq!(only(&tasks).await.run_count, 1);
    });
}

fn interrupted(hang: Hang, schedule: Value) -> Home {
    let home = Home::new();
    home.host.seen.lock().unwrap().hang = Some(hang);
    let first = runtime();
    first.block_on(async {
        let tasks = home.open().await;
        tasks.upsert(upsert(schedule, json!({}))).await.unwrap();
        home.clock.set("2026-07-01T11:00:00Z");
        tasks.run_due().await;
        let started = Instant::now();
        while home.launches() == 0 {
            assert!(started.elapsed() < Duration::from_secs(10));
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    });
    drop(first);
    home.host.seen.lock().unwrap().hang = None;
    home.clock.set("2026-07-01T11:00:30Z");
    home
}

#[test]
fn a_run_cut_off_before_it_was_sent_is_sent_after_the_restart() {
    let once = json!({ "type": "once", "runAt": "2026-07-01T10:30:00Z" });
    let hourly = json!({ "type": "interval", "everyMs": 3_600_000 });
    for schedule in [once, hourly] {
        let home = interrupted(Hang::BeforeAccepting, schedule.clone());
        runtime().block_on(async {
            let tasks = home.open().await;
            tasks.run_due().await;
            let started = Instant::now();
            while home.launches() < 2 {
                assert!(started.elapsed() < Duration::from_secs(10), "{schedule}");
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        });
    }
}

#[test]
fn a_run_cut_off_after_it_was_sent_is_not_sent_again() {
    let once = json!({ "type": "once", "runAt": "2026-07-01T10:30:00Z" });
    let hourly = json!({ "type": "interval", "everyMs": 3_600_000 });
    for schedule in [once, hourly] {
        let home = interrupted(Hang::AfterAccepting, schedule.clone());
        runtime().block_on(async {
            let tasks = home.open().await;
            tasks.run_due().await;
            tokio::time::sleep(Duration::from_millis(300)).await;
            assert_eq!(home.launches(), 1, "{schedule}");
        });
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_time_of_day_missed_by_too_much_does_not_run_and_says_so() {
    let home = Home::new();
    let tasks = home.open().await;
    // Berlin is UTC+2: 12:30 there is 10:30 UTC.
    let daily = json!({ "type": "fixed_time", "timeOfDay": "12:30" });
    tasks.upsert(upsert(daily, json!({}))).await.unwrap();
    home.clock.set("2026-07-02T03:00:00Z");
    let due = "2026-07-02T10:30:00Z".parse().unwrap();
    // Skipping it wakes the timer, which then finds tomorrow's time.
    tasks.run_due().await;
    assert_eq!(tasks.run_due().await, Some(due));
    assert_eq!(home.launches(), 0);
    let task = only(&tasks).await;
    assert_eq!(task.last_run_status, Ran::Failed, "{task:#?}");
    assert!(task.last_run_error.is_some());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_one_time_task_runs_once_and_is_gone() {
    let home = Home::new();
    let tasks = home.open().await;
    let past = json!({ "type": "once", "runAt": "2026-07-01T09:00:00Z" });
    assert!(tasks.upsert(upsert(past, json!({}))).await.is_err());
    let soon = json!({ "type": "once", "runAt": "2026-07-01T10:05:00Z" });
    tasks.upsert(upsert(soon, json!({}))).await.unwrap();
    home.clock.set("2026-07-01T10:05:00Z");
    tasks.run_due().await;
    until(&tasks, "it to go", |t| t.is_empty()).await;
    assert_eq!(home.launches(), 1);
    assert_eq!(tasks.run_due().await, None, "nothing left to wake for");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_gate_script_decides_whether_a_timed_run_starts() {
    let home = Home::new();
    let tasks = home.open().await;
    let hourly = json!({ "type": "interval", "everyMs": 3_600_000 });
    let gated = tasks
        .upsert(upsert(hourly.clone(), json!({ "gateScript": "exit 1" })))
        .await
        .unwrap();
    home.clock.set("2026-07-01T11:00:00Z");
    tasks.run_due().await;
    let noon = Some("2026-07-01T12:00:00.000Z");
    until(&tasks, "the skip", |t| t[0].next_run_at.as_deref() == noon).await;
    assert_eq!(home.launches(), 0);
    let id = gated.task.id;
    tasks
        .upsert(upsert(hourly, json!({ "id": id, "gateScript": "exit 0" })))
        .await
        .unwrap();
    home.clock.set("2026-07-01T12:00:00Z");
    // The skip is durable before the starter releases the task. Listen for
    // its wake as the real timer does, even when noon arrives immediately.
    tokio::select! {
        () = async {
            loop {
                tasks.run_due().await;
                home.wake.notified().await;
            }
        } => unreachable!(),
        () = until(&tasks, "the run", |t| t[0].last_run_status == Ran::Succeeded) => {}
    }
    assert_eq!(home.launches(), 1);
}

struct Hooked {
    id: String,
    token: String,
}

fn hooked(task: &wire::ScheduledTask) -> Hooked {
    let path = &task.webhook.as_ref().unwrap().path;
    let mut parts = path.trim_start_matches("/api/hooks/").split('/');
    Hooked {
        id: parts.next().unwrap().to_owned(),
        token: parts.next().unwrap().to_owned(),
    }
}

fn call(hook: &Hooked, body: &str, headers: &[(&str, &str)]) -> HookCall {
    HookCall {
        task_id: hook.id.replace("%3A", ":"),
        token: hook.token.clone(),
        method: "POST".to_owned(),
        path: format!("/api/hooks/{}", hook.id),
        query: String::new(),
        headers: headers
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect(),
        body: body.as_bytes().to_vec(),
    }
}

fn outcome(delivered: &Delivered) -> &'static str {
    match delivered {
        Delivered::Accepted { outcome, .. } => outcome,
        other => panic!("not accepted: {other:?}"),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_webhook_task_sends_the_rendered_prompt_once_per_delivery() {
    let home = Home::new();
    let tasks = home.open().await;
    let webhook = json!({
        "type": "webhook",
        "signature": { "header": "x-sig", "encoding": "hex", "prefix": "sha256=", "secret": "shared-secret" },
        "filters": [{ "path": "body.action", "op": "equals", "value": "opened" }],
        "dedupe": { "replayKey": "{{headers.x-github-delivery}}" },
    });
    let input = upsert(webhook, json!({ "prompt": "Triage {{body.title}}." }));
    let task = tasks.upsert(input).await.unwrap().task;
    let hook = hooked(&task);
    let shown = serde_json::to_string(&task).unwrap();
    assert!(!shown.contains("shared-secret"), "{shown}");

    let body = r#"{"action":"opened","title":"Crash"}"#;
    let signature = |body: &str| {
        use hmac::{Hmac, KeyInit as _, Mac as _};
        let mut mac = Hmac::<sha2::Sha256>::new_from_slice(b"shared-secret").unwrap();
        mac.update(body.as_bytes());
        format!(
            "sha256={}",
            vanish_workflows::hook::hex(&mac.finalize().into_bytes())
        )
    };
    let send = |body: &str, signed: &str, delivery: &str| {
        let headers = [("x-sig", signed), ("x-github-delivery", delivery)];
        tasks.trigger_webhook(call(&hook, body, &headers))
    };
    let refused = send(body, "sha256=00", "d0").await.unwrap();
    assert_eq!(refused, Delivered::RejectedSignature);
    let wrong = Hooked {
        id: hook.id.clone(),
        token: "nope".to_owned(),
    };
    let unknown = tasks
        .trigger_webhook(call(&wrong, body, &[]))
        .await
        .unwrap();
    assert_eq!(unknown, Delivered::NotFound);

    let first = send(body, &signature(body), "d1").await.unwrap();
    let again = send(body, &signature(body), "d1").await.unwrap();
    let closed = r#"{"action":"closed"}"#;
    let filtered = send(closed, &signature(closed), "d2").await.unwrap();
    assert_eq!(outcome(&again), "duplicate", "{first:?}");
    assert_eq!(outcome(&filtered), "filtered");
    until(&tasks, "the run", |t| {
        t[0].last_run_status == Ran::Succeeded
    })
    .await;
    assert_eq!(home.launches(), 1);
    let prompt = home.host.seen.lock().unwrap().launches[0].prompt.clone();
    assert!(prompt.starts_with("Triage <webhook-data-"), "{prompt}");
    assert!(prompt.contains(">Crash</webhook-data-"), "{prompt}");
}

#[test]
fn a_delivery_waiting_for_its_window_survives_a_restart() {
    let home = Home::new();
    let first = runtime();
    first.block_on(async {
        let tasks = home.open().await;
        let dedupe = json!({ "coalesceKey": "{{body.k}}", "coalesceWindowSeconds": 60 });
        let webhook = json!({ "type": "webhook", "signature": null, "dedupe": dedupe });
        let input = upsert(webhook, json!({ "prompt": "{{body.n}}" }));
        let hook = hooked(&tasks.upsert(input).await.unwrap().task);
        for n in ["1", "2", "3"] {
            let body = format!("{{\"k\":\"same\",\"n\":{n}}}");
            tasks
                .trigger_webhook(call(&hook, &body, &[]))
                .await
                .unwrap();
        }
        tasks.run_due().await;
        assert_eq!(home.launches(), 0);
    });
    drop(first);
    home.clock.advance(Duration::from_secs(61));
    runtime().block_on(async {
        let tasks = home.open().await;
        tasks.run_due().await;
        until(&tasks, "the run", |t| {
            t[0].last_run_status == Ran::Succeeded
        })
        .await;
        assert_eq!(home.launches(), 1);
        let prompt = home.host.seen.lock().unwrap().launches[0].prompt.clone();
        assert!(prompt.contains(">3</webhook-data-"), "{prompt}");
    });
}
