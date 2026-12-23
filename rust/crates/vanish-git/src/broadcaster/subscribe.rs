//! Subscriptions and the remote poller they keep alive.

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::sync::Notify;
use tokio::task::AbortHandle;

use super::head_watch::WatchHandle;
use super::refresh::TotalsDemand;
use super::{Broadcaster, push_bounded};
use crate::status::{
    BranchStatus, FileChange, LocalStatus, RemoteStatus, StatusError, StatusEvent, StatusHost,
    SubscriptionInput, lock,
};

const DEFAULT_FETCH_INTERVAL: Duration = Duration::from_secs(30);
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

#[derive(Default)]
struct BranchQueue {
    pending: VecDeque<BranchStatus>,
    lagged: bool,
    closed: bool,
    sent: Option<BranchStatus>,
    started: bool,
}

#[derive(Default)]
pub(super) struct BranchMailbox {
    queue: Mutex<BranchQueue>,
    arrived: Notify,
}

impl BranchMailbox {
    pub(super) fn push(&self, ref_name: Option<String>, is_repo: bool) {
        let mut queue = lock(&self.queue);
        let queue = &mut *queue;
        push_bounded(
            &mut queue.pending,
            BranchStatus { ref_name, is_repo },
            &mut queue.lagged,
        );
        self.arrived.notify_one();
    }

    pub(super) fn close(&self) {
        lock(&self.queue).closed = true;
        self.arrived.notify_one();
    }

    fn start(&self, branch: BranchStatus) {
        let mut queue = lock(&self.queue);
        queue.pending.clear();
        queue.lagged = false;
        queue.pending.push_back(branch);
        queue.started = true;
        self.arrived.notify_one();
    }

    async fn next(&self) -> Option<BranchStatus> {
        loop {
            {
                let mut queue = lock(&self.queue);
                if queue.closed {
                    return None;
                }
                if queue.started {
                    if queue.lagged {
                        queue.lagged = false;
                        let latest = queue.pending.pop_back();
                        queue.pending.clear();
                        queue.pending.extend(latest);
                    }
                    while let Some(branch) = queue.pending.pop_front() {
                        if queue.sent.as_ref() != Some(&branch) {
                            queue.sent = Some(branch.clone());
                            return Some(branch);
                        }
                    }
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
    pub changes: Arc<AtomicU64>,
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

struct BranchRegistration<H> {
    broadcaster: Broadcaster<H>,
    cwd: PathBuf,
    mailbox: Arc<BranchMailbox>,
}

impl<H> Drop for BranchRegistration<H> {
    fn drop(&mut self) {
        let mut state = lock(&self.broadcaster.inner.state);
        if let Some(mailboxes) = state.branch_subscribers.get_mut(&self.cwd) {
            mailboxes.retain(|mailbox| !Arc::ptr_eq(mailbox, &self.mailbox));
            if mailboxes.is_empty() {
                state.branch_subscribers.remove(&self.cwd);
            }
        }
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

/// The branch of one directory, as it changes.
pub struct BranchSubscription<H> {
    mailbox: Arc<BranchMailbox>,
    _watch: WatchHandle<H>,
    _registration: BranchRegistration<H>,
}

impl<H> std::fmt::Debug for BranchSubscription<H> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BranchSubscription").finish_non_exhaustive()
    }
}

impl<H> BranchSubscription<H> {
    pub async fn next(&mut self) -> Option<BranchStatus> {
        self.mailbox.next().await
    }
}

fn failure_delay(failures: u32, interval: Duration) -> Duration {
    FAILURE_BASE_DELAY
        .saturating_mul(2_u32.saturating_pow(failures.saturating_sub(1)))
        .min(FAILURE_MAX_DELAY)
        .max(interval)
}

/// What one poller remembers between ticks.
#[derive(Default)]
struct PollMemory {
    failures: u32,
    needs_initial: bool,
    inputs_at_local_read: Option<String>,
    /// Intervals in a row that found nothing new.
    streak: u32,
    /// Intervals since the last poll.
    ticks: u32,
    changes_seen: u64,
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

    /// Subscribes to the branch of `cwd` alone.
    ///
    /// # Errors
    /// If the branch cannot be read.
    pub async fn stream_branch_status(
        &self,
        cwd: &str,
    ) -> Result<BranchSubscription<H>, StatusError> {
        let cwd = Self::normalize(cwd).await;
        let mailbox = Arc::<BranchMailbox>::default();
        self.state()
            .branch_subscribers
            .entry(cwd.clone())
            .or_default()
            .push(Arc::clone(&mailbox));
        let registration = BranchRegistration {
            broadcaster: self.clone(),
            cwd: cwd.clone(),
            mailbox: Arc::clone(&mailbox),
        };
        let watch = self.retain_head_watch(&cwd).await;
        let branch = self.refresh_branch_core(&cwd).await?;
        mailbox.start(branch);
        Ok(BranchSubscription {
            mailbox,
            _watch: watch,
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
                let changes = Arc::new(AtomicU64::new(0));
                let task = tokio::spawn(self.clone().poll_loop(
                    cwd.to_path_buf(),
                    Arc::clone(&demand),
                    Arc::clone(&changes),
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

    fn interval(&self) -> (Duration, bool) {
        let configured = self.inner.workflow.status().fetch_interval();
        if configured.is_zero() {
            (DEFAULT_FETCH_INTERVAL, false)
        } else {
            (configured, true)
        }
    }

    async fn poll_loop(
        self,
        cwd: PathBuf,
        demand: Arc<Mutex<HashMap<PathBuf, usize>>>,
        changes: Arc<AtomicU64>,
        refresh_now: bool,
    ) {
        let mut memory = PollMemory {
            needs_initial: refresh_now,
            ..PollMemory::default()
        };
        if !refresh_now {
            tokio::time::sleep(self.interval().0).await;
        }
        loop {
            let delay = self.tick(&cwd, &demand, &changes, &mut memory).await;
            tokio::time::sleep(delay).await;
        }
    }

    /// One interval of a poller, answering how long to wait for the next.
    async fn tick(
        &self,
        cwd: &Path,
        demand: &Mutex<HashMap<PathBuf, usize>>,
        changes: &AtomicU64,
        memory: &mut PollMemory,
    ) -> Duration {
        let (interval, fetch) = self.interval();
        let initial = memory.needs_initial;
        if !fetch && !initial {
            return interval;
        }
        memory.ticks = memory.ticks.saturating_add(1);
        let max_idle = u32::try_from(IDLE_POLL_MAX_DELAY.as_millis() / interval.as_millis().max(1))
            .unwrap_or(u32::MAX)
            .max(1);
        // A repository where nothing happens is polled ever less often.
        if !initial
            && changes.load(Ordering::Relaxed) == memory.changes_seen
            && memory.ticks < 2_u32.saturating_pow(memory.streak).min(max_idle)
        {
            return interval;
        }
        let demand_cwds: Vec<PathBuf> = lock(demand).keys().cloned().collect();
        let mut should_run = initial;
        for demand_cwd in &demand_cwds {
            should_run = should_run || self.inner.workflow.host().should_poll(demand_cwd).await;
        }
        if !should_run {
            return interval;
        }
        let outcome = self
            .poll_remote(cwd, fetch, &demand_cwds, &mut memory.inputs_at_local_read)
            .await;
        let seen = changes.load(Ordering::Relaxed);
        match outcome {
            Ok(()) => {
                memory.needs_initial = false;
                memory.failures = 0;
                memory.streak = if seen == memory.changes_seen {
                    (memory.streak + 1).min(30)
                } else {
                    0
                };
                memory.ticks = 0;
                memory.changes_seen = seen;
                interval
            }
            Err(error) => {
                memory.streak = 0;
                memory.ticks = 0;
                memory.changes_seen = seen;
                memory.failures += 1;
                let delay = failure_delay(memory.failures, interval);
                tracing::warn!(
                    %error,
                    failures = memory.failures,
                    ?delay,
                    "remote status refresh failed"
                );
                delay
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
