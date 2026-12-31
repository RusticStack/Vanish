//! What happens because time went by: accounts are checked, the programs of the agents are updated
//! and projects are pulled. One timer serves all three, and there is none while nothing is due:
//! with the settings off, or for work that only matters to somebody who is there.

use std::sync::Arc;
use std::time::Duration;

use tokio::sync::broadcast;
use tokio::sync::broadcast::error::RecvError;
use tokio::task::{Id, JoinSet};
use tokio::time::Instant;
use vanish_contracts::ServerSettings;
use vanish_machine::PowerState;

use crate::background::{Activity, Background, pauses, saves_power};

/// The start has its own checks of the accounts, which come first.
const FIRST_UPDATES: Duration = Duration::from_secs(5 * 60);
const UPDATES_EVERY: Duration = Duration::from_secs(30 * 60);
/// While nobody uses Vanish.
const UPDATES_ALONE_EVERY: Duration = Duration::from_secs(2 * 60 * 60);
/// How long a computer that is locked or saves power is left alone.
const PAUSE: Duration = Duration::from_secs(5 * 60);
/// Optional jobs finishing a little apart can share the next wake and the power check.
const TOGETHER: Duration = Duration::from_secs(1);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Job {
    Accounts,
    Updates,
    Pulls,
}

const JOBS: [Job; 3] = [Job::Accounts, Job::Updates, Job::Pulls];

/// Who does the work.
pub(crate) trait Jobs: Send + Sync + 'static {
    fn settings(&self) -> Arc<ServerSettings>;

    fn power(&self) -> impl Future<Output = PowerState> + Send;

    fn background_busy(&self) -> impl Future<Output = bool> + Send {
        std::future::ready(false)
    }

    /// Whether this server may replace programs.
    fn can_update(&self) -> bool;

    /// When a project should be pulled next, if any should.
    fn next_pull(&self, settings: &ServerSettings, somebody_is_here: bool) -> Option<Instant>;

    fn run(&self, job: Job, somebody_is_here: bool) -> impl Future<Output = ()> + Send;
}

/// When each job was done, in the order of [`JOBS`].
struct Times {
    started: Instant,
    ended: [Option<Instant>; 3],
    paused_until: [Option<Instant>; 3],
    busy_until: Option<Instant>,
}

impl Times {
    fn new() -> Self {
        Self {
            started: Instant::now(),
            ended: [None; 3],
            paused_until: [None; 3],
            busy_until: None,
        }
    }

    /// When a job is due; nothing when only another event can make it due.
    fn due(
        &self,
        job: Job,
        jobs: &impl Jobs,
        settings: &ServerSettings,
        somebody_is_here: bool,
    ) -> Option<Instant> {
        let ended = self.ended[job as usize];
        let at = match job {
            Job::Accounts => {
                let interval = Activity::of(settings).provider_check_interval;
                if !somebody_is_here || interval.is_zero() {
                    return None;
                }
                ended.unwrap_or(self.started).checked_add(interval)?
            }
            Job::Updates => {
                let wanted = settings.auto_update_providers
                    && settings.enable_provider_update_checks
                    && jobs.can_update();
                if !wanted {
                    return None;
                }
                match ended {
                    None => self.started + FIRST_UPDATES,
                    Some(ended) if somebody_is_here => ended + UPDATES_EVERY,
                    Some(ended) => ended + UPDATES_ALONE_EVERY,
                }
            }
            Job::Pulls => jobs.next_pull(settings, somebody_is_here)?,
        };
        let after_power = self.paused_until[job as usize].map_or(at, |until| at.max(until));
        if settings.protect_this_pc && job != Job::Accounts {
            return Some(
                self.busy_until
                    .map_or(after_power, |until| after_power.max(until)),
            );
        }
        Some(after_power)
    }
}

/// How long a job waits because of the state of the computer.
fn pause(job: Job, activity: &Activity, computer: PowerState) -> Option<Duration> {
    match job {
        // The best time for updates is when nobody is there.
        Job::Updates => saves_power(activity, computer).then_some(UPDATES_EVERY),
        Job::Accounts | Job::Pulls => pauses(activity, computer).then_some(PAUSE),
    }
}

/// Wait for the last of the nearby deadlines. No job starts early.
fn next_wake(when: [Option<Instant>; JOBS.len()]) -> Option<Instant> {
    let first = when.into_iter().flatten().min()?;
    when.into_iter()
        .flatten()
        .filter(|at| *at - first <= TOGETHER)
        .max()
}

/// Runs until the settings close.
pub(crate) async fn run<J: Jobs>(
    jobs: Arc<J>,
    background: Arc<Background>,
    mut changes: broadcast::Receiver<Arc<ServerSettings>>,
) {
    let mut times = Times::new();
    let mut work = JoinSet::new();
    let mut running: Vec<(Id, Job)> = Vec::new();
    loop {
        let settings = jobs.settings();
        if !settings.protect_this_pc {
            times.busy_until = None;
        }
        let is_here = background.somebody_is_here(&settings);
        let when = JOBS.map(|job| {
            let is_running = running.iter().any(|(_, known)| *known == job);
            if is_running {
                return None;
            }
            times.due(job, &*jobs, &settings, is_here)
        });
        // Read after the times: what is due at once would else always lie a moment ahead.
        let now = Instant::now();
        let mut due = Vec::new();
        for (job, at) in JOBS.into_iter().zip(when) {
            if at.is_some_and(|at| at <= now) {
                due.push(job);
            }
        }
        if !due.is_empty() {
            let activity = Activity::of(&settings);
            let computer = jobs.power().await;
            for job in due {
                times.paused_until[job as usize] =
                    pause(job, &activity, computer).map(|time| now + time);
                if times.paused_until[job as usize].is_some() {
                    continue;
                }
                if settings.protect_this_pc
                    && job != Job::Accounts
                    && (times.busy_until.is_some_and(|until| until > now)
                        || jobs.background_busy().await)
                {
                    times.busy_until = Some(now + PAUSE);
                    continue;
                }
                let jobs = Arc::clone(&jobs);
                let task = work.spawn(async move { jobs.run(job, is_here).await });
                running.push((task.id(), job));
            }
            continue;
        }
        let timer = async {
            match next_wake(when) {
                Some(at) => tokio::time::sleep_until(at).await,
                None => std::future::pending().await,
            }
        };
        tokio::select! {
            () = timer => {}
            () = background.somebody_arrives() => {}
            change = changes.recv() => if matches!(change, Err(RecvError::Closed)) { return },
            Some(done) = work.join_next_with_id() => {
                let id = match done {
                    Ok((id, ())) => id,
                    Err(error) => {
                        tracing::error!(%error, "work by the clock failed");
                        error.id()
                    }
                };
                if let Some(at) = running.iter().position(|(known, _)| *known == id) {
                    let (_, job) = running.swap_remove(at);
                    times.ended[job as usize] = Some(Instant::now());
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use serde_json::{Value, json};

    use super::*;

    const MINUTE: u64 = 60;
    const HOUR: u64 = 60 * MINUTE;

    #[test]
    fn nearby_deadlines_share_a_wake_without_waiting_for_unrelated_work() {
        let first = Instant::now();
        let near = first + Duration::from_millis(300);
        let later = first + PAUSE;
        assert_eq!(next_wake([None; 3]), None);
        assert_eq!(next_wake([None, Some(first), Some(later)]), Some(first));
        assert_eq!(
            next_wake([Some(later), Some(first), Some(near)]),
            Some(near)
        );
    }

    struct Fake {
        started: Instant,
        settings: Mutex<Arc<ServerSettings>>,
        power: Mutex<PowerState>,
        asked_for_power: Mutex<usize>,
        busy_until: Mutex<Option<Instant>>,
        pulled: tokio::sync::Notify,
        /// How long the checks of the accounts take.
        slow: Duration,
        done: Mutex<Vec<(Job, u64)>>,
    }

    impl Jobs for Fake {
        fn settings(&self) -> Arc<ServerSettings> {
            Arc::clone(&self.settings.lock().unwrap())
        }

        async fn power(&self) -> PowerState {
            *self.asked_for_power.lock().unwrap() += 1;
            *self.power.lock().unwrap()
        }

        async fn background_busy(&self) -> bool {
            self.busy_until
                .lock()
                .unwrap()
                .is_some_and(|at| Instant::now() < at)
        }

        fn can_update(&self) -> bool {
            true
        }

        fn next_pull(&self, settings: &ServerSettings, _: bool) -> Option<Instant> {
            let last = self
                .done
                .lock()
                .unwrap()
                .iter()
                .rfind(|(job, _)| *job == Job::Pulls)
                .copied();
            let next = last.map_or(0, |(_, at)| at + HOUR);
            settings
                .default_auto_pull
                .then(|| self.started + Duration::from_secs(next))
        }

        async fn run(&self, job: Job, _: bool) {
            self.done
                .lock()
                .unwrap()
                .push((job, self.started.elapsed().as_secs()));
            if job == Job::Pulls {
                self.pulled.notify_one();
            }
            if job == Job::Accounts {
                tokio::time::sleep(self.slow).await;
            }
        }
    }

    struct Bench {
        fake: Arc<Fake>,
        background: Arc<Background>,
        changes: broadcast::Sender<Arc<ServerSettings>>,
        _clock: tokio_util::task::AbortOnDropHandle<()>,
    }

    impl Bench {
        fn start(settings: Value, slow: Duration) -> Self {
            let fake = Arc::new(Fake {
                started: Instant::now(),
                settings: Mutex::new(Arc::new(serde_json::from_value(settings).unwrap())),
                power: Mutex::default(),
                asked_for_power: Mutex::default(),
                busy_until: Mutex::default(),
                pulled: tokio::sync::Notify::new(),
                slow,
                done: Mutex::default(),
            });
            let background = Arc::new(Background::default());
            let changes = broadcast::Sender::new(4);
            let clock = run(
                Arc::clone(&fake),
                Arc::clone(&background),
                changes.subscribe(),
            );
            let _clock = tokio_util::task::AbortOnDropHandle::new(tokio::spawn(clock));
            Self {
                fake,
                background,
                changes,
                _clock,
            }
        }

        fn set(&self, settings: Value) {
            let settings: Arc<ServerSettings> = Arc::new(serde_json::from_value(settings).unwrap());
            *self.fake.settings.lock().unwrap() = Arc::clone(&settings);
            self.changes.send(settings).unwrap();
        }

        /// What was done in the next `seconds`, with a window in front or without one.
        async fn after(&self, seconds: u64, is_here: bool) -> Vec<(Job, u64)> {
            self.fake.done.lock().unwrap().clear();
            for _ in 0..seconds / 30 {
                if is_here {
                    let report = json!({
                        "clientId": "window",
                        "clientKind": "desktop-renderer",
                        "visible": true,
                        "focused": true,
                        "recentlyInteracted": false,
                        "scopes": [],
                        "observedAt": "2026-12-24T00:00:00.000Z",
                    });
                    self.background
                        .report("one", serde_json::from_value(report).unwrap());
                }
                tokio::time::sleep(Duration::from_secs(30)).await;
            }
            std::mem::take(&mut *self.fake.done.lock().unwrap())
        }
    }

    #[tokio::test(start_paused = true)]
    async fn unattended_pulls_wait_through_sustained_pressure_then_run_once() {
        let bench = Bench::start(
            json!({"defaultAutoPull": true, "protectThisPc": true}),
            Duration::ZERO,
        );
        *bench.fake.busy_until.lock().unwrap() = Some(bench.fake.started + 2 * PAUSE);
        tokio::time::timeout(3 * PAUSE, bench.fake.pulled.notified())
            .await
            .unwrap();
        assert_eq!(
            *bench.fake.done.lock().unwrap(),
            [(Job::Pulls, 2 * PAUSE.as_secs())]
        );
    }

    #[tokio::test(start_paused = true)]
    async fn pressure_defers_optional_work_only_while_enabled() {
        let bench = Bench::start(
            json!({"defaultAutoPull": true, "protectThisPc": true}),
            Duration::ZERO,
        );
        let mut settings = (*bench.fake.settings()).clone();
        let mut times = Times::new();
        let accounts = times.due(Job::Accounts, &*bench.fake, &settings, true);
        let original = times.due(Job::Pulls, &*bench.fake, &settings, true);
        assert_eq!(original, Some(times.started));
        times.busy_until = Some(times.started + PAUSE);
        assert_eq!(
            times.due(Job::Accounts, &*bench.fake, &settings, true),
            accounts
        );
        assert_eq!(
            times.due(Job::Pulls, &*bench.fake, &settings, true),
            times.busy_until
        );
        settings.protect_this_pc = false;
        assert_eq!(
            times.due(Job::Pulls, &*bench.fake, &settings, true),
            original
        );
    }

    #[tokio::test(start_paused = true)]
    async fn nothing_runs_and_nothing_is_asked_while_nobody_is_there() {
        let bench = Bench::start(json!({}), Duration::ZERO);
        assert_eq!(bench.after(24 * HOUR, false).await, []);
        assert_eq!(*bench.fake.asked_for_power.lock().unwrap(), 0);
        let settings = bench.fake.settings();
        for job in JOBS {
            let due = Times::new().due(job, &*bench.fake, &settings, false);
            assert_eq!(due, None, "{job:?} has a timer");
        }
    }

    #[tokio::test(start_paused = true)]
    async fn accounts_are_checked_while_somebody_is_there() {
        let bench = Bench::start(json!({}), Duration::from_secs(20));
        let minutes = |done: Vec<(Job, u64)>| -> Vec<u64> {
            assert!(
                done.iter().all(|(job, _)| *job == Job::Accounts),
                "{done:?}"
            );
            done.into_iter().map(|(_, at)| at / MINUTE).collect()
        };
        assert_eq!(minutes(bench.after(16 * MINUTE, true).await), [5, 10, 15]);
        // The last report holds for less than a minute.
        assert_eq!(bench.after(3 * HOUR, false).await, []);
        let back = minutes(bench.after(6 * MINUTE, true).await);
        assert_eq!(back, [3 * 60 + 16, 3 * 60 + 21], "at once, then as before");

        *bench.fake.power.lock().unwrap() = PowerState {
            locked: true,
            ..PowerState::default()
        };
        assert_eq!(bench.after(HOUR, true).await, []);
        *bench.fake.power.lock().unwrap() = PowerState::default();
        assert!(!bench.after(6 * MINUTE, true).await.is_empty());

        let never = json!({ "backgroundActivity": {
            "schemaVersion": 1,
            "profile": "custom",
            "overrides": { "providerHealthRefreshInterval": 0 },
        } });
        bench.set(never);
        assert_eq!(bench.after(3 * HOUR, true).await, []);
    }

    #[tokio::test(start_paused = true)]
    async fn updates_are_rare_and_rarer_when_nobody_is_there() {
        let on = json!({ "autoUpdateProviders": true });
        let bench = Bench::start(on.clone(), Duration::ZERO);
        let minutes = |done: Vec<(Job, u64)>| -> Vec<u64> {
            let updates = done.into_iter().filter(|(job, _)| *job == Job::Updates);
            updates.map(|(_, at)| at / MINUTE).collect()
        };
        assert_eq!(minutes(bench.after(70 * MINUTE, true).await), [5, 35, 65]);
        assert_eq!(minutes(bench.after(5 * HOUR, false).await), [185, 305]);

        let battery = PowerState {
            saves_power: true,
            ..PowerState::default()
        };
        *bench.fake.power.lock().unwrap() = battery;
        assert!(minutes(bench.after(5 * HOUR, false).await).is_empty());
        *bench.fake.power.lock().unwrap() = PowerState {
            locked: true,
            ..PowerState::default()
        };
        assert_eq!(
            minutes(bench.after(HOUR, false).await).len(),
            1,
            "a locked PC is a good time"
        );

        bench.set(json!({ "autoUpdateProviders": true, "enableProviderUpdateChecks": false }));
        assert!(minutes(bench.after(5 * HOUR, false).await).is_empty());
        bench.set(on);
        assert_eq!(minutes(bench.after(MINUTE, false).await).len(), 1);
    }

    #[tokio::test(start_paused = true)]
    async fn slow_work_holds_up_nothing_else_and_never_runs_twice_at_once() {
        let settings = json!({ "defaultAutoPull": true });
        let bench = Bench::start(settings, Duration::from_secs(3 * HOUR));
        let done = bench.after(150 * MINUTE, true).await;
        let of = |job| done.iter().filter(|(known, _)| *known == job).count();
        assert_eq!((of(Job::Accounts), of(Job::Pulls)), (1, 3));
    }
}
