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
use vanish_workflows::host::HostError;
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
        self.open_on(db).await
    }

    async fn open_on(&self, db: Database) -> ScheduledTasks {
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

#[tokio::test(start_paused = true)]
async fn the_clock_guard_uses_the_known_deadline_until_an_earlier_task_arrives() {
    use vanish_workflows::time::{self, Clock};
    use vanish_workflows::workflow::{Config, Workflows};

    struct Day {
        start: tokio::time::Instant,
        at: jiff::Timestamp,
        tomorrow: Notify,
    }

    impl Clock for Day {
        fn now(&self) -> jiff::ZonedDateTime {
            let mut elapsed = self.start.elapsed();
            if elapsed >= Duration::from_secs(86_400) {
                self.tomorrow.notify_one();
                // The wall clock was put back while the timer was waiting.
                elapsed -= Duration::from_secs(3_600);
            }
            time::after(self.at, elapsed)
                .in_tz("Europe/Berlin")
                .unwrap()
        }
    }

    let home = Home::new();
    let db = Database::open(home.dir.path().join("state.sqlite")).unwrap();
    let clock = Arc::new(Day {
        start: tokio::time::Instant::now(),
        at: home.clock.now().timestamp(),
        tomorrow: Notify::new(),
    });
    let wake = home.wake.clone();
    let workflows = Workflows::open(
        db.clone(),
        home.host.clone(),
        clock.clone(),
        wake.clone(),
        Config {
            directory: home.dir.path().join("workflows"),
        },
    )
    .await
    .unwrap();
    let tasks = ScheduledTasks::open(db, home.host.clone(), clock.clone(), wake.clone())
        .await
        .unwrap();
    let once = |at: &str| upsert(json!({ "type": "once", "runAt": at }), json!({}));
    tasks.upsert(once("2026-07-14T12:30:00Z")).await.unwrap();
    wake.notified().await;
    let reads = home.host.seen.lock().unwrap().settings_reads;
    let timer = tokio::spawn(vanish_workflows::run_timer(
        tasks.clone(),
        workflows,
        clock.clone(),
        wake,
    ));
    clock.tomorrow.notified().await;
    assert_eq!(home.host.seen.lock().unwrap().settings_reads, reads + 1);
    assert_eq!(home.launches(), 0);
    let earlier = time::iso(time::after(
        clock.now().timestamp(),
        Duration::from_secs(120),
    ));
    tasks.upsert(once(&earlier)).await.unwrap();
    home.host.launched.notified().await;
    timer.abort();
    assert_eq!(home.launches(), 1);
    assert!(clock.start.elapsed() < Duration::from_secs(2 * 86_400));
}

#[tokio::test]
async fn pausing_editing_and_removing_a_task_change_the_next_deadline() {
    let home = Home::new();
    let tasks = home.open().await;
    let once = |at: &str| json!({ "type": "once", "runAt": at });
    let due = |at: &str| Some(at.parse().unwrap());
    let first = "2026-07-01T10:30:00Z";
    let second = "2026-07-01T11:00:00Z";
    let last = "2026-07-07T10:00:00Z";
    let earlier = tasks
        .upsert(upsert(once(first), json!({})))
        .await
        .unwrap()
        .task;
    let later = tasks
        .upsert(upsert(once(second), json!({})))
        .await
        .unwrap()
        .task;
    assert_eq!(tasks.run_due().await, due(first));
    tasks
        .set_enabled(support::input(
            json!({ "id": earlier.id, "enabled": false }),
        ))
        .await
        .unwrap();
    assert_eq!(tasks.run_due().await, due(second));
    tasks
        .upsert(upsert(once(last), json!({ "id": earlier.id })))
        .await
        .unwrap();
    assert_eq!(tasks.run_due().await, due(second));
    tasks
        .delete(support::input(json!({ "id": later.id })))
        .await
        .unwrap();
    assert_eq!(tasks.run_due().await, due(last));
    tasks
        .delete(support::input(json!({ "id": earlier.id })))
        .await
        .unwrap();
    assert_eq!(tasks.run_due().await, None);
    assert_eq!(home.launches(), 0);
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
        home.host.launched.notified().await;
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
            home.host.launched.notified().await;
            assert_eq!(home.launches(), 2, "{schedule}");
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
            assert_eq!(home.launches(), 1, "{schedule}");
        });
    }
}

#[tokio::test]
async fn only_an_accepted_receipt_can_retire_a_scheduled_send() {
    for reason in [
        Some("This thread is moving to B."),
        Some("This thread moved to B. Continue it there."),
        None,
    ] {
        let home = Home::new();
        let tasks = home.open().await;
        {
            let mut seen = home.host.seen.lock().unwrap();
            seen.lost_reply = true;
            seen.receipt_error = reason.map(|s| HostError::Rejected(s.to_owned()));
        }
        let once = json!({ "type": "once", "runAt": "2026-07-01T10:30:00Z" });
        tasks
            .upsert(upsert(once, json!({ "threadId": "old-chat" })))
            .await
            .unwrap();
        home.clock.set("2026-07-01T10:30:00Z");
        tasks.run_due().await;
        if let Some(reason) = reason {
            until(&tasks, "the refusal", |t| {
                t[0].last_run_status == Ran::Failed
            })
            .await;
            let task = only(&tasks).await;
            assert_eq!(task.last_run_error.as_deref(), Some(reason));
            assert_eq!(task.run_count, 1);
            assert!(task.last_run_in_progress.is_none());
            assert!(task.next_run_at.is_none());
        } else {
            until(&tasks, "the accepted send", |t| t.is_empty()).await;
        }
        assert_eq!(tasks.run_due().await, None);
        assert_eq!(home.launches(), 0);
        assert_eq!(home.host.seen.lock().unwrap().messages.len(), 1);
    }
}

#[test]
fn an_unreadable_receipt_stays_pending_under_its_command_across_restarts() {
    let home = Home::new();
    {
        let mut seen = home.host.seen.lock().unwrap();
        seen.lost_reply = true;
        seen.receipt_error = Some(HostError::Failed("Cannot read the receipt.".to_owned()));
    }
    runtime().block_on(async {
        let tasks = home.open().await;
        let once = json!({ "type": "once", "runAt": "2026-07-01T10:30:00Z" });
        tasks.upsert(upsert(once, json!({}))).await.unwrap();
        home.clock.set("2026-07-01T10:30:00Z");
        tasks.run_due().await;
        home.host.looked_up.notified().await;
    });
    home.clock.advance(Duration::from_secs(90));
    runtime().block_on(async {
        let tasks = home.open().await;
        assert!(tasks.run_due().await.is_some());
        let pending = only(&tasks).await;
        assert_eq!(pending.last_run_status, Ran::Running);
        assert_eq!(pending.run_count, 0);
        home.host.seen.lock().unwrap().receipt_error = None;
        home.clock.advance(Duration::from_secs(60));
        tasks.run_due().await;
        until(&tasks, "the accepted delivery", |t| t.is_empty()).await;
        let seen = home.host.seen.lock().unwrap();
        assert_eq!(seen.launches.len(), 1);
        assert!(
            seen.lookups
                .iter()
                .all(|id| id == &seen.launches[0].command_id)
        );
    });
}

#[test]
fn a_refusal_found_after_restart_stays_on_the_schedule() {
    let once = json!({ "type": "once", "runAt": "2026-07-01T10:30:00Z" });
    let home = interrupted(Hang::BeforeAccepting, once);
    let reason = "This thread moved to B. Continue it there.";
    home.host.seen.lock().unwrap().receipt_error = Some(HostError::Rejected(reason.to_owned()));
    runtime().block_on(async {
        let tasks = home.open().await;
        assert_eq!(tasks.run_due().await, None);
        let task = only(&tasks).await;
        assert_eq!(task.last_run_status, Ran::Failed);
        assert_eq!(task.last_run_error.as_deref(), Some(reason));
        assert_eq!(task.run_count, 1);
        assert_eq!(home.launches(), 1);
    });
}

#[test]
fn an_absent_receipt_after_a_read_error_retries_the_original_command() {
    let once = json!({ "type": "once", "runAt": "2026-07-01T10:30:00Z" });
    let home = interrupted(Hang::BeforeAccepting, once);
    home.host.seen.lock().unwrap().receipt_error =
        Some(HostError::Failed("Unavailable.".to_owned()));
    runtime().block_on(async {
        let tasks = home.open().await;
        assert!(tasks.run_due().await.is_some());
        assert_eq!(home.launches(), 1);
        home.host.seen.lock().unwrap().receipt_error = None;
        home.clock.advance(Duration::from_secs(60));
        tasks.run_due().await;
        tasks.run_due().await;
        until(&tasks, "the only send", |t| t.is_empty()).await;
        let seen = home.host.seen.lock().unwrap();
        assert_eq!(seen.launches.len(), 2);
        assert_eq!(seen.launches[0].command_id, seen.launches[1].command_id);
    });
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
    tasks.run_due().await;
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
fn an_immediate_and_an_expired_delivery_wait_for_the_first_ready_timer_pass() {
    let home = Home::new();
    home.host.seen.lock().unwrap().starting = true;
    let mut keys = runtime().block_on(async {
        let tasks = home.open().await;
        let mut keys = Vec::new();
        for dedupe in [
            json!(null),
            json!({
                "coalesceKey": "{{body.k}}", "coalesceWindowSeconds": 60
            }),
        ] {
            let webhook = json!({ "type": "webhook", "signature": null, "dedupe": dedupe });
            let task = tasks.upsert(upsert(webhook, json!({}))).await.unwrap().task;
            let received = tasks
                .trigger_webhook(call(&hooked(&task), r#"{"k":"one"}"#, &[]))
                .await
                .unwrap();
            let Delivered::Accepted { delivery_id, .. } = received else {
                panic!("no delivery")
            };
            keys.push(format!("scheduled-task:{}:webhook:{delivery_id}", task.id));
        }
        keys
    });
    home.clock.advance(Duration::from_secs(61));
    runtime().block_on(async {
        let db = Database::open(home.dir.path().join("state.sqlite")).unwrap();
        let tasks = home.open_on(db.clone()).await;
        assert!(
            tasks
                .list()
                .await
                .unwrap()
                .tasks
                .iter()
                .all(|t| t.run_count == 0)
        );
        assert_eq!(home.launches(), 0);
        home.host.seen.lock().unwrap().starting = false;
        let workflows = vanish_workflows::workflow::Workflows::open(
            db,
            home.host.clone(),
            Arc::new(home.clock.clone()),
            home.wake.clone(),
            vanish_workflows::workflow::Config {
                directory: home.dir.path().join("workflows"),
            },
        )
        .await
        .unwrap();
        let timer = tokio::spawn(vanish_workflows::run_timer(
            tasks.clone(),
            workflows,
            Arc::new(home.clock.clone()),
            home.wake.clone(),
        ));
        until(&tasks, "both deliveries", |tasks| {
            tasks.len() == 2
                && tasks.iter().all(|task| {
                    task.last_run_status == Ran::Succeeded && task.last_run_in_progress.is_none()
                })
        })
        .await;
        timer.abort();
    });
    runtime().block_on(async {
        let tasks = home.open().await;
        assert_eq!(tasks.run_due().await, None);
        assert!(
            tasks
                .list()
                .await
                .unwrap()
                .tasks
                .iter()
                .all(|t| t.run_count == 1)
        );
        let mut launched: Vec<_> = home
            .host
            .seen
            .lock()
            .unwrap()
            .launches
            .iter()
            .map(|launch| launch.command_id.clone())
            .collect();
        launched.sort();
        keys.sort();
        assert_eq!(launched, keys);
    });
}

#[test]
fn a_transient_launch_error_keeps_the_webhook_key() {
    let home = Home::new();
    home.host.seen.lock().unwrap().starting = true;
    runtime().block_on(async {
        let tasks = home.open().await;
        let webhook = json!({ "type": "webhook", "signature": null });
        let task = tasks.upsert(upsert(webhook, json!({}))).await.unwrap().task;
        tasks
            .trigger_webhook(call(&hooked(&task), "{}", &[]))
            .await
            .unwrap();
        tasks.run_due().await;
        home.host.launched.notified().await;
        assert_eq!(only(&tasks).await.run_count, 0);
    });
    home.host.seen.lock().unwrap().starting = false;
    runtime().block_on(async {
        let tasks = home.open().await;
        tasks.run_due().await;
        until(&tasks, "the retry", |t| {
            t[0].last_run_status == Ran::Succeeded
        })
        .await;
        let seen = home.host.seen.lock().unwrap();
        assert_eq!(seen.launches.len(), 2);
        assert_eq!(seen.launches[0].command_id, seen.launches[1].command_id);
    });
}

#[test]
fn a_webhook_with_an_unreadable_receipt_keeps_its_place_in_the_queue() {
    let home = Home::new();
    {
        let mut seen = home.host.seen.lock().unwrap();
        seen.lost_reply = true;
        seen.receipt_error = Some(HostError::Failed("Cannot read the receipt.".to_owned()));
    }
    runtime().block_on(async {
        let tasks = home.open().await;
        let webhook = json!({ "type": "webhook", "signature": null });
        let task = tasks
            .upsert(upsert(webhook, json!({ "prompt": "{{body.id}}" })))
            .await
            .unwrap()
            .task;
        for id in ["first", "next"] {
            let body = json!({ "id": id }).to_string();
            tasks
                .trigger_webhook(call(&hooked(&task), &body, &[]))
                .await
                .unwrap();
        }
        tasks.run_due().await;
        home.host.looked_up.notified().await;
    });
    home.clock.advance(Duration::from_secs(90));
    runtime().block_on(async {
        let tasks = home.open().await;
        assert!(tasks.run_due().await.is_some());
        let task = only(&tasks).await;
        assert_eq!(task.last_run_status, Ran::Running);
        assert_eq!(task.run_count, 0);
        {
            let mut seen = home.host.seen.lock().unwrap();
            assert_eq!(seen.launches.len(), 1);
            assert!(seen.launches[0].prompt.contains(">first<"));
            seen.lost_reply = false;
            seen.receipt_error = None;
        }
        home.clock.advance(Duration::from_secs(60));
        tasks.run_due().await;
        tasks.run_due().await;
        until(&tasks, "the second delivery", |t| t[0].run_count == 2).await;
        let seen = home.host.seen.lock().unwrap();
        assert_eq!(seen.launches.len(), 2);
        assert!(seen.launches[1].prompt.contains(">next<"));
    });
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

#[tokio::test]
async fn choosing_new_threads_while_launching_keeps_the_next_run_out_of_the_old_chat() {
    let home = Home::new();
    let db = Database::open(home.dir.path().join("state.sqlite")).unwrap();
    let tasks = home.open_on(db.clone()).await;
    let hourly = json!({"type":"interval","everyMs":3600000});
    let id = tasks
        .upsert(upsert(hourly.clone(), json!({"threadMode":"continue"})))
        .await
        .unwrap()
        .task
        .id;
    let (release, wait) = tokio::sync::oneshot::channel();
    home.host.seen.lock().unwrap().launch_reply = Some(wait);
    let first = tasks.run_now(support::input(json!({"id":id})));
    let change = async {
        home.host.launched.notified().await;
        home.clock.advance(Duration::from_secs(2));
        let changed = tasks
            .upsert(upsert(hourly, json!({"id":id,"threadMode":"new_thread"})))
            .await
            .unwrap()
            .task;
        assert_eq!(changed.thread_id, None);
        release.send(()).unwrap();
    };
    let (result, ()) = tokio::join!(first, change);
    result.unwrap();
    let state = only(&tasks).await;
    assert_eq!(state.thread_id, None);
    assert_eq!(
        state.thread_mode,
        Some(wire::ScheduledTaskThreadMode::NewThread)
    );
    // Check the row before the reader can correct it, then reproduce a row written
    // by an older server. Neither one may cause the next prompt to be sent there.
    let changed = db
        .write(|tx| {
            tx.execute(
                "UPDATE scheduled_tasks SET record = json_set(record, '$.task.threadId', 'old-chat')
                 WHERE json_type(record, '$.task.threadId') = 'null'",
                [],
            )
            .map_err(vanish_db::Error::from)
        })
        .await
        .unwrap();
    assert_eq!(changed, 1);
    assert_eq!(only(&tasks).await.thread_id, None);
    home.clock.advance(Duration::from_secs(60));
    tasks
        .run_now(support::input(json!({"id":id})))
        .await
        .unwrap();
    let seen = home.host.seen.lock().unwrap();
    assert_eq!((seen.launches.len(), seen.messages.len()), (2, 0));
}

#[tokio::test]
async fn a_held_occurrence_that_ends_in_failure_keeps_the_failure() {
    let home = Home::new();
    let tasks = home.open().await;
    let hourly = json!({"type":"interval","everyMs":3600000});
    let id = tasks
        .upsert(upsert(hourly, json!({"threadId":"existing"})))
        .await
        .unwrap()
        .task
        .id;
    let (release, wait) = tokio::sync::oneshot::channel();
    {
        let mut seen = home.host.seen.lock().unwrap();
        seen.failed_turn = Some(wait);
        seen.held = true;
    }
    tasks
        .run_now(support::input(json!({"id":id})))
        .await
        .unwrap();
    home.clock.advance(Duration::from_secs(3601));
    tasks.run_due().await;
    until(&tasks, "held warning", |t| {
        t[0].last_run_status == Ran::Failed
    })
    .await;
    assert!(only(&tasks).await.last_run_error.unwrap().contains("held"));
    release.send(()).unwrap();
    until(&tasks, "turn has ended", |t| {
        t[0].last_run_in_progress.is_none()
    })
    .await;
    let state = only(&tasks).await;
    assert_eq!(state.last_run_status, Ran::Failed);
    assert_eq!(state.last_run_error.as_deref(), Some("Agent stopped"));
}
