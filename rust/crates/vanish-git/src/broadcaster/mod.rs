//! The status each watched directory last had, streamed to its subscribers, and the work that
//! keeps it current: a remote poll while someone watches the remote, and a watch on `HEAD`.
//! With no subscriber nothing runs.

mod head_watch;
mod refresh;
mod subscribe;

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use tokio::sync::{broadcast, watch};
use tokio_util::sync::CancellationToken;

use crate::paths;
use crate::status::{
    LocalStatus, RefreshedStatus, RemoteDetails, RemoteStatus, StatusError, StatusHost,
    StatusWorkflow, lock,
};

use head_watch::HeadWatch;
use subscribe::{BranchMailbox, Mailbox, Poller};

pub use subscribe::{BranchSubscription, StatusSubscription};

const CACHE_CAPACITY: usize = 256;
const BRANCH_CHANGES_CAPACITY: usize = 256;

#[derive(Debug, Clone)]
struct CachedLocal {
    value: Arc<LocalStatus>,
    includes_branch_changes: bool,
}

#[derive(Debug, Clone)]
struct CachedRemote {
    value: Option<RemoteStatus>,
    branch: Option<String>,
}

#[derive(Debug, Clone, Default)]
struct Cached {
    local: Option<CachedLocal>,
    remote: Option<CachedRemote>,
    used: u64,
}

#[derive(Debug, Clone)]
struct Branch {
    ref_name: Option<String>,
    is_repo: bool,
    /// Which read saw it, so a slow one cannot replace a newer one.
    observation: u64,
}

struct LocalResult {
    started_at: u64,
    local: CachedLocal,
}

type SharedRefresh = watch::Sender<Option<Result<RefreshedStatus, StatusError>>>;

/// Everything shared, under one lock: a cache update and the events it publishes are one step,
/// so a snapshot and the changes after it can neither miss nor repeat one.
#[derive(Default)]
struct State {
    cache: HashMap<PathBuf, Cached>,
    clock: u64,
    subscribers: HashMap<PathBuf, Vec<Arc<Mailbox>>>,
    branches: HashMap<PathBuf, Branch>,
    branch_subscribers: HashMap<PathBuf, Vec<Arc<BranchMailbox>>>,
    observation: u64,
    /// Subscribers and reads that show Changes totals.
    totals_demand: HashMap<PathBuf, usize>,
    remote_reads: HashMap<PathBuf, usize>,
    local_requests: HashMap<PathBuf, u64>,
    local_results: HashMap<PathBuf, LocalResult>,
    /// Upstream details a local refresh just read, handed once to the pull request lookup after
    /// it. Any remote write in between drops them.
    upstream_reads: HashMap<PathBuf, RemoteDetails>,
    /// Belongs to the repository, so it outlives the cached remote a checkout clears.
    refs_revisions: HashMap<PathBuf, u64>,
    pollers: HashMap<PathBuf, Poller>,
    watches: HashMap<PathBuf, HeadWatch>,
    /// The watch under which the cached branch was last read.
    confirmed: HashMap<PathBuf, u64>,
    /// Bumped on every `HEAD` event, so a read a checkout overtook cannot confirm its branch.
    head_generations: HashMap<PathBuf, u64>,
    queued_refreshes: HashMap<PathBuf, Option<Arc<SharedRefresh>>>,
}

impl State {
    fn pinned(&self, cwd: &Path) -> bool {
        self.subscribers.contains_key(cwd) || self.remote_reads.contains_key(cwd)
    }

    /// Keeps watched snapshots and running remote reads; evicts the rest by last use.
    fn evict(&mut self, retain: Option<&Path>) {
        while self.cache.len() > CACHE_CAPACITY {
            let oldest = self
                .cache
                .iter()
                .filter(|(cwd, _)| Some(cwd.as_path()) != retain && !self.pinned(cwd))
                .min_by_key(|(_, cached)| cached.used)
                .map(|(cwd, _)| cwd.clone());
            let Some(oldest) = oldest else { break };
            self.cache.remove(&oldest);
            // The request counter stays, so no queued caller takes an older result for its own.
            self.local_results.remove(&oldest);
            self.upstream_reads.remove(&oldest);
            self.refs_revisions.remove(&oldest);
        }
    }

    fn cached(&mut self, cwd: &Path) -> Option<Cached> {
        self.clock += 1;
        let clock = self.clock;
        self.cache.get_mut(cwd).map(|cached| {
            cached.used = clock;
            cached.clone()
        })
    }

    fn store(&mut self, cwd: &Path, mut cached: Cached) {
        self.clock += 1;
        cached.used = self.clock;
        self.cache.insert(cwd.to_path_buf(), cached);
        self.evict(Some(cwd));
    }

    fn note_activity(&self, cwd: &Path) {
        if let Some(poller) = self.pollers.get(cwd) {
            poller.changes.fetch_add(1, Ordering::Relaxed);
        }
    }
}

/// Locks held per directory, forgotten once nobody holds or waits for them.
#[derive(Default)]
struct KeyedLocks(Mutex<HashMap<PathBuf, Arc<tokio::sync::Mutex<()>>>>);

impl KeyedLocks {
    async fn lock(&self, key: &Path) -> tokio::sync::OwnedMutexGuard<()> {
        let entry = {
            let mut locks = lock(&self.0);
            locks.retain(|_, entry| Arc::strong_count(entry) > 1);
            Arc::clone(locks.entry(key.to_path_buf()).or_default())
        };
        entry.lock_owned().await
    }
}

struct Inner<H> {
    workflow: StatusWorkflow<H>,
    state: Mutex<State>,
    local_locks: KeyedLocks,
    /// One remote read per directory writes the cache at a time, so a slow poll cannot replace a
    /// fresher pull request with its older answer.
    remote_locks: KeyedLocks,
    branch_changes: broadcast::Sender<(PathBuf, Option<String>)>,
    watch_ids: AtomicU64,
    /// Ends the work the broadcaster owns.
    shutdown: CancellationToken,
}

/// Clones share the cache and the subscriptions.
pub struct Broadcaster<H> {
    inner: Arc<Inner<H>>,
}

impl<H> Clone for Broadcaster<H> {
    fn clone(&self) -> Self {
        Self {
            inner: Arc::clone(&self.inner),
        }
    }
}

impl<H> std::fmt::Debug for Broadcaster<H> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Broadcaster").finish_non_exhaustive()
    }
}

impl<H: StatusHost> Broadcaster<H> {
    #[must_use]
    pub fn new(workflow: StatusWorkflow<H>) -> Self {
        Self {
            inner: Arc::new(Inner {
                workflow,
                state: Mutex::default(),
                local_locks: KeyedLocks::default(),
                remote_locks: KeyedLocks::default(),
                branch_changes: broadcast::channel(BRANCH_CHANGES_CAPACITY).0,
                watch_ids: AtomicU64::new(0),
                shutdown: CancellationToken::new(),
            }),
        }
    }

    #[must_use]
    pub fn workflow(&self) -> &StatusWorkflow<H> {
        &self.inner.workflow
    }

    /// Every branch change of every watched directory.
    #[must_use]
    pub fn branch_changes(&self) -> broadcast::Receiver<(PathBuf, Option<String>)> {
        self.inner.branch_changes.subscribe()
    }

    /// Ends every poll, watch and subscription.
    pub fn shutdown(&self) {
        self.inner.shutdown.cancel();
        let mut state = self.state();
        for (_, poller) in state.pollers.drain() {
            poller.task.abort();
        }
        state.watches.clear();
        state
            .subscribers
            .values()
            .flatten()
            .for_each(|mailbox| mailbox.close());
        state
            .branch_subscribers
            .values()
            .flatten()
            .for_each(|mailbox| mailbox.close());
    }

    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        lock(&self.inner.state)
    }

    fn cancel(&self) -> &CancellationToken {
        &self.inner.shutdown
    }

    async fn normalize(cwd: &str) -> PathBuf {
        paths::real_path(cwd).await
    }

    fn next_observation(&self) -> u64 {
        let mut state = self.state();
        state.observation += 1;
        state.observation
    }

    fn publish_branch(
        &self,
        state: &mut State,
        cwd: &Path,
        ref_name: Option<&str>,
        is_repo: bool,
        observation: u64,
    ) {
        if let Some(previous) = state.branches.get_mut(cwd) {
            if previous.observation > observation {
                return;
            }
            if previous.ref_name.as_deref() == ref_name && previous.is_repo == is_repo {
                previous.observation = observation;
                return;
            }
        }
        let branch = Branch {
            ref_name: ref_name.map(str::to_owned),
            is_repo,
            observation,
        };
        for mailbox in state.branch_subscribers.get(cwd).into_iter().flatten() {
            mailbox.push(branch.ref_name.clone(), branch.is_repo);
        }
        let _ = self
            .inner
            .branch_changes
            .send((cwd.to_path_buf(), branch.ref_name.clone()));
        state.branches.insert(cwd.to_path_buf(), branch);
        state.note_activity(cwd);
    }
}

/// The last 16 changes a subscriber has not taken.
fn push_bounded<T>(pending: &mut VecDeque<T>, value: T, lagged: &mut bool) {
    const MAX_PENDING_CHANGES: usize = 16;
    pending.push_back(value);
    if pending.len() > MAX_PENDING_CHANGES {
        pending.pop_front();
        *lagged = true;
    }
}
