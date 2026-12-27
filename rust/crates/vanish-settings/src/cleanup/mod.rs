//! Storage cleanup: worktrees, browser artifacts, rotated logs and checkpoint refs that the user's
//! rules let go. Only the server's own folders and the worktrees its threads use are touched.

mod data;
pub mod host;
mod inspect;
mod measure;
mod orphans;
mod policy;
mod worktrees;

pub use host::{
    CheckpointScope, Host, HostError, HostResult, PendingDeletion, Project, PullRequest,
    PullRequestQuery, Snapshot, Terminal, Thread,
};

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, SystemTime};

use tokio::sync::{Notify, broadcast, watch};
use tokio_util::sync::CancellationToken;
use vanish_contracts::{
    ServerSettings, StorageCleanupReport, StorageCleanupReportCounts, StorageCleanupReportEntry,
    StorageCleanupReportEntryKind, StorageCleanupReportEntryOutcome, StorageCleanupReportTrigger,
    ThreadId,
};
use vanish_git::{DriverPaths, Git, GitDriver};

use policy::Policy;

use crate::ownership::{epoch_millis, iso};
use crate::paths::{DataPaths, ForeignFolders};
use crate::settings::Settings;

const INTERVAL: Duration = Duration::from_secs(60 * 60);
const REPORT_LIMIT: usize = 200;

pub type Report = Option<Arc<StorageCleanupReport>>;

/// What outlasts a sweep.
#[derive(Debug, Default)]
struct Memory {
    /// Sizes of orphaned folders, measured once.
    orphan_sizes: HashMap<PathBuf, Option<u64>>,
}

pub struct StorageCleanup<H: Host> {
    host: Arc<H>,
    git: Git,
    driver: GitDriver,
    paths: DataPaths,
    settings: Arc<Settings>,
    home: PathBuf,
    foreign: ForeignFolders,
    cancel: CancellationToken,
    /// Held for a whole sweep, so sweeps never overlap.
    memory: tokio::sync::Mutex<Memory>,
    latest: watch::Sender<Report>,
    wake: Notify,
    /// A session stop can free a deleted thread's worktree.
    waiting: AtomicBool,
    kept: Mutex<Vec<PathBuf>>,
}

/// One pass over everything.
struct Sweep<'a, H: Host> {
    host: &'a H,
    git: &'a Git,
    driver: &'a GitDriver,
    cancel: &'a CancellationToken,
    paths: &'a DataPaths,
    settings: &'a Settings,
    foreign: &'a ForeignFolders,
    home: &'a Path,
    memory: &'a mut Memory,
    current: Arc<ServerSettings>,
    policy: Policy,
    now: i64,
    manual: bool,
    entries: Vec<StorageCleanupReportEntry>,
    default_branches: HashMap<(PathBuf, String), Option<String>>,
    fetched: HashMap<(PathBuf, String), Result<(), String>>,
}

impl<'a, H: Host> Sweep<'a, H> {
    fn checks(&self) -> inspect::Checks<'a> {
        inspect::Checks {
            git: self.git,
            cancel: self.cancel,
        }
    }

    fn read_policy(&self) -> Result<Policy, String> {
        let settings = self.settings.get().map_err(|error| error.to_string())?;
        Policy::of(&settings).map_err(|error| error.to_string())
    }
}

/// What goes for good when the checkout at `path` is removed by force, in words that follow its name.
/// The checkouts `apart`, given as paths below it with slashes, are asked about on their own.
pub async fn losses(
    git: &Git,
    path: &Path,
    apart: &[String],
    cancel: &CancellationToken,
) -> Vec<String> {
    inspect::Checks { git, cancel }.losses(path, apart).await
}

#[allow(clippy::cast_precision_loss, reason = "the wire carries numbers")]
fn number(value: u64) -> f64 {
    value as f64
}

fn entry(
    kind: StorageCleanupReportEntryKind,
    outcome: StorageCleanupReportEntryOutcome,
    reason: String,
    path: Option<&Path>,
    project: Option<&Path>,
    thread: Option<&Thread>,
    bytes: Option<u64>,
) -> StorageCleanupReportEntry {
    let text = |path: &Path| path.display().to_string();
    StorageCleanupReportEntry {
        kind,
        outcome,
        reason,
        path: path.map(text),
        project_path: project.map(text),
        thread_id: thread.and_then(|thread| ThreadId::new(thread.id.as_str()).ok()),
        thread_title: thread.map(|thread| thread.title.clone()),
        bytes: bytes.map(number),
        files: None,
    }
}

/// Failures first, then what was removed, then folders nothing uses.
fn report(
    trigger: StorageCleanupReportTrigger,
    started: i64,
    mut entries: Vec<StorageCleanupReportEntry>,
) -> StorageCleanupReport {
    use StorageCleanupReportEntryOutcome as Outcome;
    let (mut removed, mut kept, mut failed, mut freed) = (0u64, 0u64, 0u64, 0.0);
    for entry in &entries {
        match entry.outcome {
            Outcome::Removed => removed += 1,
            Outcome::Kept => kept += 1,
            Outcome::Failed => failed += 1,
        }
        if entry.outcome != Outcome::Kept {
            freed += entry.bytes.unwrap_or(0.0);
        }
    }
    entries.sort_by_key(|entry| match entry.outcome {
        Outcome::Failed => 0,
        Outcome::Removed => 1,
        Outcome::Kept
            if entry.kind == StorageCleanupReportEntryKind::Worktree
                && entry.thread_title.is_none() =>
        {
            2
        }
        Outcome::Kept => 3,
    });
    let omitted = entries.len().saturating_sub(REPORT_LIMIT);
    entries.truncate(REPORT_LIMIT);
    StorageCleanupReport {
        trigger,
        started_at: iso(started),
        finished_at: iso(epoch_millis(SystemTime::now())),
        entries,
        counts: StorageCleanupReportCounts {
            removed: number(removed),
            kept: number(kept),
            failed: number(failed),
        },
        omitted_count: number(omitted as u64),
        bytes_freed: freed,
    }
}

impl<H: Host> StorageCleanup<H> {
    /// `home` is the user's home folder, for `~` in settings and to know other installs.
    #[must_use]
    pub fn new(
        host: Arc<H>,
        git: Git,
        paths: DataPaths,
        settings: Arc<Settings>,
        home: PathBuf,
        foreign: ForeignFolders,
    ) -> Self {
        let driver = GitDriver::new(
            git.clone(),
            DriverPaths {
                worktrees_dir: paths.worktrees_dir.clone(),
                home_dir: home.clone(),
            },
        );
        Self {
            host,
            git,
            driver,
            paths,
            settings,
            home,
            foreign,
            cancel: CancellationToken::new(),
            memory: tokio::sync::Mutex::default(),
            latest: watch::Sender::new(None),
            wake: Notify::new(),
            waiting: AtomicBool::new(true),
            kept: Mutex::default(),
        }
    }

    /// The report of the last sweep, then every new one.
    #[must_use]
    pub fn reports(&self) -> watch::Receiver<Report> {
        self.latest.subscribe()
    }

    async fn sweep(
        &self,
        trigger: StorageCleanupReportTrigger,
    ) -> Result<Arc<StorageCleanupReport>, String> {
        let mut memory = self.memory.lock().await;
        let started = epoch_millis(SystemTime::now());
        let current = self.settings.get().map_err(|error| error.to_string())?;
        let policy = Policy::of(&current).map_err(|error| error.to_string())?;
        let mut sweep = Sweep {
            host: self.host.as_ref(),
            git: &self.git,
            driver: &self.driver,
            cancel: &self.cancel,
            paths: &self.paths,
            settings: &self.settings,
            foreign: &self.foreign,
            home: &self.home,
            memory: &mut memory,
            current,
            policy,
            now: started,
            manual: trigger == StorageCleanupReportTrigger::Manual,
            entries: Vec::new(),
            default_branches: HashMap::new(),
            fetched: HashMap::new(),
        };
        if let Err(error) = sweep.checkpoint_refs().await {
            tracing::warn!(%error, "checkpoint ref cleanup failed");
        }
        sweep.retry_leftovers().await;
        match sweep.worktrees().await {
            Ok(waiting) => {
                self.waiting.store(waiting.waiting, Ordering::Relaxed);
                *self.kept.lock().unwrap_or_else(PoisonError::into_inner) = waiting.kept;
            }
            Err(error) => {
                tracing::warn!(%error, "worktree cleanup failed");
                self.waiting.store(true, Ordering::Relaxed);
                sweep.entries.push(entry(
                    StorageCleanupReportEntryKind::Worktree,
                    StorageCleanupReportEntryOutcome::Failed,
                    error,
                    None,
                    None,
                    None,
                    None,
                ));
            }
        }
        sweep.data_files().await;
        let report = Arc::new(report(trigger, started, sweep.entries));
        self.latest.send_replace(Some(Arc::clone(&report)));
        Ok(report)
    }

    /// Sweeps now, after any sweep already running.
    ///
    /// # Errors
    /// If the settings cannot be read.
    pub async fn run_now(&self) -> Result<Arc<StorageCleanupReport>, String> {
        self.sweep(StorageCleanupReportTrigger::Manual).await
    }

    /// Call after a thread is deleted.
    pub fn thread_deleted(&self) {
        self.waiting.store(true, Ordering::Relaxed);
        self.wake.notify_one();
    }

    /// Call after a provider session in `cwd` stops.
    pub fn session_stopped(&self, cwd: &Path) {
        let wanted = self.waiting.load(Ordering::Relaxed)
            || self
                .kept
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .iter()
                .any(|kept| crate::paths::key(cwd).starts_with(crate::paths::key(kept)));
        let deletes = self.settings.get().is_ok_and(|settings| {
            Policy::of(&settings).is_ok_and(|policy| policy.any(|rules| rules.on_delete))
        });
        if wanted && deletes {
            self.wake.notify_one();
        }
    }

    /// Ends a running sweep and [`run`](Self::run).
    pub fn stop(&self) {
        self.cancel.cancel();
    }

    /// Sweeps now, every hour, when a cleanup rule changes, and when woken, until stopped.
    pub async fn run(&self) {
        let mut changes = self.settings.subscribe();
        let mut rules = self.rules();
        let mut hourly = tokio::time::interval(INTERVAL);
        hourly.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tokio::select! {
                () = self.cancel.cancelled() => return,
                _ = hourly.tick() => {}
                () = self.wake.notified() => {}
                change = changes.recv() => {
                    if matches!(change, Err(broadcast::error::RecvError::Closed)) {
                        return;
                    }
                    let next = self.rules();
                    if next == rules {
                        continue;
                    }
                    rules = next;
                }
            }
            if let Err(error) = self.sweep(StorageCleanupReportTrigger::Automatic).await {
                tracing::warn!(%error, "storage cleanup failed");
            }
        }
    }

    fn rules(&self) -> Option<Policy> {
        Policy::of(self.settings.get().ok()?.as_ref()).ok()
    }
}
