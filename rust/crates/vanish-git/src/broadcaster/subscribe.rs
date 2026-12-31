//! Subscriptions and the remote poller they keep alive.

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::sync::{Notify, watch};
use tokio::task::AbortHandle;
use tokio::time::Instant;

use super::head_watch::WatchHandle;
use super::refresh::TotalsDemand;
use super::{Broadcaster, push_bounded};
use crate::status::{
    FileChange, LocalStatus, RemoteStatus, StatusError, StatusEvent, StatusHost, SubscriptionInput,
    lock,
};

const FAILURE_BASE_DELAY: Duration = Duration::from_secs(30);
const FAILURE_MAX_DELAY: Duration = Duration::from_secs(15 * 60);
const IDLE_POLL_MAX_DELAY: Duration = Duration::from_secs(5 * 60);

#[derive(Default)]
struct Queue {
    pending: VecDeque<StatusEvent>,
    /// Sent before anything pending: the snapshot, or what replaces changes that were dropped.
    first: VecDeque<StatusEvent>,
    lagged: bool,
    closed: bool,
    latest: Option<(Arc<LocalStatus>, Option<RemoteStatus>)>,
}

/// One status subscriber's backlog. A reader that keeps up gets every change; one more than 16
/// behind gets the latest state instead.
#[derive(Default)]
pub(super) struct Mailbox {
    queue: Mutex<Queue>,
    arrived: Notify,
}

impl Mailbox {
    pub(super) fn push(&self, event: StatusEvent) {
        let mut queue = lock(&self.queue);
        let queue = &mut *queue;
        if let Some((local, remote)) = &mut queue.latest {
            match &event {
                StatusEvent::LocalUpdated { local: next } => *local = Arc::clone(next),
                StatusEvent::RemoteUpdated { remote: next } => remote.clone_from(next),
                StatusEvent::Snapshot { .. } => {}
            }
        }
        push_bounded(&mut queue.pending, event, &mut queue.lagged);
        self.arrived.notify_one();
    }

    /// Starts the stream at `local` and `remote`: everything published before is in them.
    fn start(&self, local: Arc<LocalStatus>, remote: Option<RemoteStatus>) {
        let mut queue = lock(&self.queue);
        queue.pending.clear();
        queue.lagged = false;
        queue.latest = Some((Arc::clone(&local), remote.clone()));
        queue.first = VecDeque::from([StatusEvent::Snapshot { local, remote }]);
    }

    pub(super) fn close(&self) {
        lock(&self.queue).closed = true;
        self.arrived.notify_one();
    }

    async fn next(&self) -> Option<StatusEvent> {
        loop {
            {
                let mut queue = lock(&self.queue);
                if queue.closed {
                    return None;
                }
                if let Some(event) = queue.first.pop_front() {
                    return Some(event);
                }
                if queue.lagged
                    && let Some((local, remote)) = queue.latest.clone()
                {
                    queue.lagged = false;
                    queue.pending.clear();
                    // Cleared first, as a checkout publishes, so no state pairs one branch's
                    // local status with another branch's remote.
                    queue
                        .first
                        .push_back(StatusEvent::RemoteUpdated { remote: None });
                    queue.first.push_back(StatusEvent::LocalUpdated { local });
                    if remote.is_some() {
                        queue.first.push_back(StatusEvent::RemoteUpdated { remote });
                    }
                    continue;
                }
                if let Some(event) = queue.pending.pop_front() {
                    return Some(event);
                }
            }
            self.arrived.notified().await;
        }
    }
}

pub(super) struct Poller {
    pub task: AbortHandle,
    subscribers: usize,
    /// How many subscribers asked under each directory as they spelled it, for the background
    /// and pull policies.
    demand: Arc<Mutex<HashMap<PathBuf, usize>>>,
    /// Published changes, so an idle poll can tell nothing moved.
    pub changes: watch::Sender<u64>,
}

struct PollerHandle<H> {
    broadcaster: Broadcaster<H>,
    cwd: PathBuf,
    demand_cwd: PathBuf,
}

impl<H> Drop for PollerHandle<H> {
    fn drop(&mut self) {
        let mut state = lock(&self.broadcaster.inner.state);
        let Some(poller) = state.pollers.get_mut(&self.cwd) else {
            return;
        };
        if poller.subscribers > 1 {
            poller.subscribers -= 1;
            let mut demand = lock(&poller.demand);
            if let Some(count) = demand.get_mut(&self.demand_cwd) {
                *count -= 1;
                if *count == 0 {
                    demand.remove(&self.demand_cwd);
                }
            }
        } else if let Some(poller) = state.pollers.remove(&self.cwd) {
            poller.task.abort();
        }
    }
}

/// Removes the mailbox, then lets the cache forget a directory nobody watches.
struct Registration<H> {
    broadcaster: Broadcaster<H>,
    cwd: PathBuf,
    mailbox: Arc<Mailbox>,
}

impl<H> Drop for Registration<H> {
    fn drop(&mut self) {
        let mut state = lock(&self.broadcaster.inner.state);
        if let Some(mailboxes) = state.subscribers.get_mut(&self.cwd) {
            mailboxes.retain(|mailbox| !Arc::ptr_eq(mailbox, &self.mailbox));
            if mailboxes.is_empty() {
                state.subscribers.remove(&self.cwd);
            }
        }
        state.evict(None);
    }
}

/// The status events of one directory. Dropping it releases everything it kept running.
pub struct StatusSubscription<H> {
    omit_files: bool,
    mailbox: Arc<Mailbox>,
    // Released in this order.
    _poller: Option<PollerHandle<H>>,
    _watch: WatchHandle<H>,
    _totals: Option<TotalsDemand<H>>,
    _registration: Registration<H>,
}

impl<H> std::fmt::Debug for StatusSubscription<H> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StatusSubscription").finish_non_exhaustive()
    }
}

fn files_digest(files: &[FileChange]) -> Option<String> {
    use sha2::{Digest, Sha256};
    let rows: Vec<(&str, u64, u64)> = files
        .iter()
        .map(|file| (file.path.as_str(), file.insertions, file.deletions))
        .collect();
    let encoded = serde_json::to_vec(&rows).ok()?;
    let digest = Sha256::digest(&encoded);
    Some(digest.iter().take(16).map(|b| format!("{b:02x}")).collect())
}

/// The status without its file list, for a subscriber that only shows totals.
fn compact(local: &LocalStatus) -> Arc<LocalStatus> {
    let files = &local.working_tree.files;
    let mut compact = local.clone();
    compact.working_tree.files = Vec::new();
    compact.working_tree.files_omitted = Some(true);
    compact.working_tree.file_count = Some(files.len());
    compact.working_tree.files_digest = (!files.is_empty()).then(|| files_digest(files)).flatten();
    Arc::new(compact)
}

impl<H> StatusSubscription<H> {
    /// The next event: a snapshot first, then each change. `None` once the broadcaster shut
    /// down.
    pub async fn next(&mut self) -> Option<StatusEvent> {
        let event = self.mailbox.next().await?;
        if !self.omit_files {
            return Some(event);
        }
        Some(match event {
            StatusEvent::Snapshot { local, remote } => StatusEvent::Snapshot {
                local: compact(&local),
                remote,
            },
            StatusEvent::LocalUpdated { local } => StatusEvent::LocalUpdated {
                local: compact(&local),
            },
            remote @ StatusEvent::RemoteUpdated { .. } => remote,
        })
    }
}

fn failure_delay(failures: u32, interval: Duration) -> Duration {
    FAILURE_BASE_DELAY
        .saturating_mul(2_u32.saturating_pow(failures.saturating_sub(1)))
        .min(FAILURE_MAX_DELAY)
        .max(interval)
}

/// What one poller remembers between reads.
#[derive(Default)]
struct PollMemory {
    failures: u32,
    needs_initial: bool,
    /// The last deadline passed while the client or computer was inactive.
    skipped: bool,
    inputs_at_local_read: Option<String>,
    /// Intervals in a row that found nothing new.
    streak: u32,
    changes_seen: u64,
}

impl PollMemory {
    /// Time from the end of the last read. A failed initial read still needs a retry
    /// even when the user has turned off fetching.
    fn delay(&self, interval: Duration) -> Option<Duration> {
        if self.needs_initial && self.failures == 0 {
            return Some(Duration::ZERO);
        }
        if !self.needs_initial && interval.is_zero() {
            return None;
        }
        if self.skipped {
            return Some(interval);
        }
        if self.failures > 0 {
            return Some(failure_delay(self.failures, interval));
        }
        let max_idle = u32::try_from(IDLE_POLL_MAX_DELAY.as_millis() / interval.as_millis().max(1))
            .unwrap_or(u32::MAX)
            .max(1);
        Some(interval.saturating_mul(2_u32.saturating_pow(self.streak).min(max_idle)))
    }

    async fn wait(
        &mut self,
        interval: impl Fn() -> Duration,
        settings: &mut watch::Receiver<()>,
        changes: &mut watch::Receiver<u64>,
    ) -> Duration {
        let ended = Instant::now();
        loop {
            settings.borrow_and_update();
            let interval = interval();
            let Some(at) = self
                .delay(interval)
                .and_then(|delay| ended.checked_add(delay))
            else {
                let _ = settings.changed().await;
                continue;
            };
            if at <= Instant::now() {
                return interval;
            }
            tokio::select! {
                biased;
                _ = settings.changed() => {}
                _ = changes.changed(), if self.streak > 0 => self.streak = 0,
                () = tokio::time::sleep_until(at) => return interval,
            }
        }
    }
}

impl<H: StatusHost> Broadcaster<H> {
    /// Subscribes to the status of `input.cwd`. While any subscriber is open, `HEAD` is watched;
    /// while one takes the remote, the remote is polled.
    ///
    /// # Errors
    /// If the status cannot be read.
    pub async fn stream_status(
        &self,
        input: &SubscriptionInput,
    ) -> Result<StatusSubscription<H>, StatusError> {
        let cwd = Self::normalize(&input.cwd).await;
        let include_remote = input.include_remote != Some(false);
        let mailbox = Arc::<Mailbox>::default();
        let first = {
            let mut state = self.state();
            let mailboxes = state.subscribers.entry(cwd.clone()).or_default();
            mailboxes.push(Arc::clone(&mailbox));
            mailboxes.len() == 1
        };
        let registration = Registration {
            broadcaster: self.clone(),
            cwd: cwd.clone(),
            mailbox: Arc::clone(&mailbox),
        };
        let totals = include_remote.then(|| self.demand_totals(&cwd));
        // Watch before reading, so a checkout in between still publishes.
        let watch = self.retain_head_watch(&cwd).await;
        // Nothing followed edits while no subscriber was open, so cached totals may predate them.
        let loaded = self.get_or_load_local(&cwd, first).await?;
        let needs_remote = {
            let mut state = self.state();
            let cached = state.cached(&cwd);
            let local = cached
                .as_ref()
                .and_then(|cached| cached.local.as_ref())
                .map_or(loaded, |local| Arc::clone(&local.value));
            let remote = cached.and_then(|cached| cached.remote);
            mailbox.start(local, remote.as_ref().and_then(|r| r.value.clone()));
            remote.is_none()
        };
        let poller =
            include_remote.then(|| self.retain_poller(&cwd, Path::new(&input.cwd), needs_remote));
        Ok(StatusSubscription {
            omit_files: input.omit_working_tree_files == Some(true),
            mailbox,
            _poller: poller,
            _watch: watch,
            _totals: totals,
            _registration: registration,
        })
    }

    fn retain_poller(&self, cwd: &Path, demand_cwd: &Path, refresh_now: bool) -> PollerHandle<H> {
        let mut state = self.state();
        match state.pollers.get_mut(cwd) {
            Some(poller) => {
                poller.subscribers += 1;
                *lock(&poller.demand)
                    .entry(demand_cwd.to_path_buf())
                    .or_default() += 1;
            }
            None => {
                let demand = Arc::new(Mutex::new(HashMap::from([(demand_cwd.to_path_buf(), 1)])));
                let (changes, activity) = watch::channel(0);
                let task = tokio::spawn(self.clone().poll_loop(
                    cwd.to_path_buf(),
                    Arc::clone(&demand),
                    activity,
                    refresh_now,
                ));
                state.pollers.insert(
                    cwd.to_path_buf(),
                    Poller {
                        task: task.abort_handle(),
                        subscribers: 1,
                        demand,
                        changes,
                    },
                );
            }
        }
        PollerHandle {
            broadcaster: self.clone(),
            cwd: cwd.to_path_buf(),
            demand_cwd: demand_cwd.to_path_buf(),
        }
    }

    async fn poll_loop(
        self,
        cwd: PathBuf,
        demand: Arc<Mutex<HashMap<PathBuf, usize>>>,
        mut changes: watch::Receiver<u64>,
        refresh_now: bool,
    ) {
        let mut settings = self.inner.poll_settings.subscribe();
        let mut memory = PollMemory {
            needs_initial: refresh_now,
            ..PollMemory::default()
        };
        let interval = || self.inner.workflow.status().fetch_interval();
        loop {
            let interval = memory.wait(interval, &mut settings, &mut changes).await;
            self.poll_if_wanted(&cwd, &demand, &mut changes, interval, &mut memory)
                .await;
        }
    }

    async fn poll_if_wanted(
        &self,
        cwd: &Path,
        demand: &Mutex<HashMap<PathBuf, usize>>,
        changes: &mut watch::Receiver<u64>,
        interval: Duration,
        memory: &mut PollMemory,
    ) {
        let demand_cwds: Vec<PathBuf> = lock(demand).keys().cloned().collect();
        let mut should_run = memory.needs_initial;
        for demand_cwd in &demand_cwds {
            should_run = should_run || self.inner.workflow.host().should_poll(demand_cwd).await;
        }
        memory.skipped = !should_run;
        if !should_run {
            return;
        }
        let fetch = !interval.is_zero();
        let outcome = self
            .poll_remote(cwd, fetch, &demand_cwds, &mut memory.inputs_at_local_read)
            .await;
        let seen = *changes.borrow_and_update();
        match outcome {
            Ok(()) => {
                memory.needs_initial = false;
                memory.failures = 0;
                memory.streak = if seen == memory.changes_seen {
                    (memory.streak + 1).min(30)
                } else {
                    0
                };
                memory.changes_seen = seen;
            }
            Err(error) => {
                memory.streak = 0;
                memory.changes_seen = seen;
                memory.failures += 1;
                let delay = failure_delay(memory.failures, interval);
                tracing::warn!(
                    %error,
                    failures = memory.failures,
                    ?delay,
                    "remote status refresh failed"
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_reader_more_than_sixteen_behind_gets_the_latest_state() {
        let mailbox = Mailbox::default();
        let local = |name: u32| {
            Arc::new(LocalStatus {
                ref_name: Some(name.to_string()),
                ..LocalStatus::default()
            })
        };
        mailbox.start(local(0), None);
        for name in 1..=20 {
            mailbox.push(StatusEvent::LocalUpdated { local: local(name) });
        }
        // The snapshot was not read yet either; it is still the first thing sent.
        assert!(matches!(
            mailbox.next().await,
            Some(StatusEvent::Snapshot { .. })
        ));
        assert_eq!(
            mailbox.next().await,
            Some(StatusEvent::RemoteUpdated { remote: None })
        );
        assert_eq!(
            mailbox.next().await,
            Some(StatusEvent::LocalUpdated { local: local(20) })
        );
        assert!(lock(&mailbox.queue).pending.is_empty());
    }

    #[test]
    fn only_a_missing_initial_read_retries_when_fetch_is_off() {
        let mut memory = PollMemory {
            needs_initial: true,
            ..PollMemory::default()
        };
        assert_eq!(memory.delay(Duration::ZERO), Some(Duration::ZERO));
        memory.failures = 2;
        assert_eq!(memory.delay(Duration::ZERO), Some(2 * FAILURE_BASE_DELAY));
        memory.needs_initial = false;
        assert_eq!(memory.delay(Duration::ZERO), None);
        assert_eq!(memory.delay(IDLE_POLL_MAX_DELAY), Some(IDLE_POLL_MAX_DELAY));
        memory.skipped = true;
        assert_eq!(memory.delay(Duration::ZERO), None);
        assert_eq!(memory.delay(FAILURE_BASE_DELAY), Some(FAILURE_BASE_DELAY));
    }

    #[tokio::test(start_paused = true)]
    async fn quiet_checkouts_wait_once_and_activity_restores_the_original_deadline() {
        let mut memory = PollMemory {
            streak: 6,
            ..PollMemory::default()
        };
        let (_settings, mut settings) = watch::channel(());
        let (activity, mut changes) = watch::channel(0);
        let reads = std::cell::Cell::new(0);
        let interval = || {
            reads.set(reads.get() + 1);
            Duration::from_secs(30)
        };
        let started = Instant::now();
        memory.wait(interval, &mut settings, &mut changes).await;
        assert_eq!(started.elapsed(), IDLE_POLL_MAX_DELAY);
        assert_eq!(reads.get(), 1);

        let started = Instant::now();
        let mut due = std::pin::pin!(memory.wait(interval, &mut settings, &mut changes));
        assert!(
            tokio::time::timeout(Duration::from_secs(10), &mut due)
                .await
                .is_err()
        );
        activity.send_replace(1);
        due.await;
        assert_eq!(started.elapsed(), Duration::from_secs(30));
    }

    #[tokio::test(start_paused = true)]
    async fn settings_reschedule_a_pending_fetch_from_the_last_read() {
        let mut memory = PollMemory::default();
        let (changed, mut settings) = watch::channel(());
        let (_activity, mut changes) = watch::channel(0);
        let interval = std::cell::Cell::new(Duration::from_secs(3600));
        let started = Instant::now();
        let mut due = std::pin::pin!(memory.wait(|| interval.get(), &mut settings, &mut changes));
        let ten = Duration::from_secs(10);
        assert!(tokio::time::timeout(ten, &mut due).await.is_err());
        interval.set(Duration::ZERO);
        changed.send_replace(());
        assert!(tokio::time::timeout(ten, &mut due).await.is_err());
        interval.set(3 * ten);
        changed.send_replace(());
        assert_eq!(due.await, 3 * ten);
        assert_eq!(started.elapsed(), 3 * ten);
    }

    #[test]
    fn failed_polls_back_off_but_never_below_the_interval() {
        let interval = Duration::from_secs(30);
        assert_eq!(failure_delay(1, interval), Duration::from_secs(30));
        assert_eq!(failure_delay(3, interval), Duration::from_secs(120));
        assert_eq!(failure_delay(20, interval), Duration::from_secs(900));
        assert_eq!(
            failure_delay(1, Duration::from_secs(1200)),
            Duration::from_secs(1200)
        );
    }
}
