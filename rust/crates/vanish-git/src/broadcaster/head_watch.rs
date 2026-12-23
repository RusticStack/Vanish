//! Follows `HEAD`, so a checkout or commit made outside the server shows without a poll.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use notify::event::{EventKind, ModifyKind, RemoveKind};
use notify::{RecursiveMode, Watcher};
use tokio::sync::{mpsc, watch};
use tokio::task::AbortHandle;

use super::{Branch, Broadcaster};
use crate::status::{BranchStatus, StatusError, StatusHost, lock};

/// Git recognizes a new repository only once its HEAD and refs are written, and a gitfile's
/// target can lag the gitfile.
const INIT_PROBE_INTERVAL: Duration = Duration::from_millis(100);
const INIT_PROBE_TIMES: u32 = 50;
/// A held `index.lock` fails a read and nothing triggers another, so it is retried.
const RETRY_FIRST: Duration = Duration::from_secs(1);
const RETRY_MAX: Duration = Duration::from_secs(30);

pub(super) struct HeadWatch {
    pub id: u64,
    subscribers: usize,
    /// True once subscribers may go on: the watch is set, or it could not be.
    ready: watch::Receiver<bool>,
    /// `HEAD` itself is watched, so a branch read can be trusted until the next event.
    watching: Arc<AtomicBool>,
    task: AbortHandle,
}

impl HeadWatch {
    pub(super) fn is_watching(&self) -> bool {
        self.watching.load(Ordering::Acquire) && !self.task.is_finished()
    }
}

impl Drop for HeadWatch {
    fn drop(&mut self) {
        self.task.abort();
    }
}

pub(super) struct WatchHandle<H> {
    broadcaster: Broadcaster<H>,
    cwd: PathBuf,
}

impl<H> Drop for WatchHandle<H> {
    fn drop(&mut self) {
        let mut state = lock(&self.broadcaster.inner.state);
        let Some(watch) = state.watches.get_mut(&self.cwd) else {
            return;
        };
        if watch.subscribers > 1 {
            watch.subscribers -= 1;
            return;
        }
        state.watches.remove(&self.cwd);
        state.confirmed.remove(&self.cwd);
        state.head_generations.remove(&self.cwd);
    }
}

/// An event of a watched directory: what happened, and to what.
struct FileEvent {
    kind: EventKind,
    paths: Vec<PathBuf>,
    /// Events were lost, so anything may have changed.
    rescan: bool,
}

/// Watches `directory` alone and sends what matters to `sender`; dropping the watcher ends it.
/// `relevant` runs on the watcher's thread, so a busy directory cannot fill the channel.
fn watch_directory(
    directory: &Path,
    relevant: impl Fn(&FileEvent) -> bool + Send + 'static,
    sender: mpsc::UnboundedSender<FileEvent>,
) -> notify::Result<notify::RecommendedWatcher> {
    let watched = directory.to_path_buf();
    // On Windows a watch outlives its deleted directory and reports it over and over.
    let gone = AtomicBool::new(false);
    let mut watcher = notify::recommended_watcher(move |result: notify::Result<notify::Event>| {
        if gone.load(Ordering::Relaxed) {
            return;
        }
        let event = match result {
            Ok(event) => FileEvent {
                rescan: event.need_rescan(),
                kind: event.kind,
                paths: event.paths,
            },
            Err(error) => {
                tracing::debug!(%error, "directory watch failed");
                FileEvent {
                    kind: EventKind::Other,
                    paths: Vec::new(),
                    rescan: true,
                }
            }
        };
        let removed = (matches!(event.kind, EventKind::Remove(_)) || event.rescan)
            && !watched.try_exists().unwrap_or(true);
        if removed {
            gone.store(true, Ordering::Relaxed);
        }
        if removed || relevant(&event) {
            let _ = sender.send(FileEvent {
                kind: if removed {
                    EventKind::Remove(RemoveKind::Folder)
                } else {
                    event.kind
                },
                paths: if removed {
                    vec![watched.clone()]
                } else {
                    event.paths
                },
                rescan: event.rescan,
            });
        }
    })?;
    watcher.watch(directory, RecursiveMode::NonRecursive)?;
    Ok(watcher)
}

fn is_removal(event: &FileEvent, directory: &Path) -> bool {
    matches!(event.kind, EventKind::Remove(_))
        && event.paths.iter().any(|path| path == directory)
        && !directory.try_exists().unwrap_or(true)
}

fn names(event: &FileEvent) -> impl Iterator<Item = (&OsStr, &Path)> {
    event
        .paths
        .iter()
        .filter_map(|path| Some((path.file_name()?, path.as_path())))
}

fn changes_head(event: &FileEvent) -> bool {
    // Git replaces HEAD by renaming HEAD.lock over it. A soft reset and other ref moves through
    // HEAD only drop the lock, after updating the branch ref.
    event.rescan
        || names(event).any(|(name, path)| {
            name == "HEAD"
                || name == "index"
                || (name == "HEAD.lock"
                    && matches!(
                        event.kind,
                        EventKind::Remove(_) | EventKind::Modify(ModifyKind::Name(_))
                    )
                    && !path.try_exists().unwrap_or(true))
        })
}

fn changes_tables(event: &FileEvent) -> bool {
    event.rescan
        || (!matches!(event.kind, EventKind::Remove(_))
            && names(event).any(|(name, _)| name == "tables.list"))
}

async fn retry<F>(mut refresh: impl FnMut() -> F)
where
    F: Future<Output = Result<(), StatusError>>,
{
    let mut delay = RETRY_FIRST;
    while let Err(error) = refresh().await {
        tracing::debug!(%error, "could not read a checked-out ref; retrying");
        tokio::time::sleep(delay).await;
        delay = (delay * 2).min(RETRY_MAX);
    }
}

impl<H: StatusHost> Broadcaster<H> {
    /// Shares the watch of `cwd`, starting it when none runs, and waits until it is set.
    pub(super) async fn retain_head_watch(&self, cwd: &Path) -> WatchHandle<H> {
        let mut ready = {
            let mut state = self.state();
            let running = state
                .watches
                .get(cwd)
                .is_some_and(|watch| !watch.task.is_finished());
            if running {
                if let Some(watch) = state.watches.get_mut(cwd) {
                    watch.subscribers += 1;
                }
            } else {
                // A watch that ended, say before the repository existed, restarts for everyone
                // holding it.
                let holders = state.watches.get(cwd).map_or(0, |watch| watch.subscribers);
                let (ready_sender, ready) = watch::channel(false);
                let watching = Arc::new(AtomicBool::new(false));
                let id = self.inner.watch_ids.fetch_add(1, Ordering::Relaxed) + 1;
                let task = tokio::spawn(self.clone().watch_head(
                    cwd.to_path_buf(),
                    ready_sender,
                    Arc::clone(&watching),
                ));
                state.watches.insert(
                    cwd.to_path_buf(),
                    HeadWatch {
                        id,
                        subscribers: holders + 1,
                        ready,
                        watching,
                        task: task.abort_handle(),
                    },
                );
            }
            state.watches.get(cwd).map(|watch| watch.ready.clone())
        };
        let handle = WatchHandle {
            broadcaster: self.clone(),
            cwd: cwd.to_path_buf(),
        };
        if let Some(ready) = &mut ready {
            // The sender goes with a task that ended, which releases the wait too.
            let _ = ready.wait_for(|ready| *ready).await;
        }
        handle
    }

    /// Waits for `git init`, which calls no request, to give `cwd` a `HEAD`.
    async fn await_initialized_head(
        &self,
        cwd: &Path,
        ready: &watch::Sender<bool>,
    ) -> Option<PathBuf> {
        let watched = cwd.to_path_buf();
        let (sender, mut events) = mpsc::unbounded_channel();
        let relevant = |event: &FileEvent| {
            event.rescan
                || (!matches!(event.kind, EventKind::Remove(_))
                    && names(event).any(|(name, _)| name == ".git"))
        };
        let _watcher = watch_directory(cwd, relevant, sender).ok()?;
        ready.send_replace(true);
        // A repository created before the watch was set sent no event, and may be partial.
        let mut probe = cwd.join(".git").try_exists().unwrap_or(false);
        loop {
            if !probe {
                let event = events.recv().await?;
                if is_removal(&event, &watched) {
                    return None;
                }
            }
            probe = false;
            for attempt in 0..=INIT_PROBE_TIMES {
                if let Some(head) = self.inner.workflow.head_path(cwd, self.cancel()).await {
                    return Some(head);
                }
                if attempt < INIT_PROBE_TIMES {
                    tokio::time::sleep(INIT_PROBE_INTERVAL).await;
                }
            }
            while events.try_recv().is_ok() {}
        }
    }

    async fn watch_head(self, cwd: PathBuf, ready: watch::Sender<bool>, watching: Arc<AtomicBool>) {
        let existing = self.inner.workflow.head_path(&cwd, self.cancel()).await;
        let initialized = existing.is_none();
        let head = match existing {
            Some(head) => Some(head),
            None => self.await_initialized_head(&cwd, &ready).await,
        };
        let Some(head_directory) = head
            .as_deref()
            .and_then(Path::parent)
            .map(Path::to_path_buf)
        else {
            ready.send_replace(true);
            return;
        };
        // One channel for every watched directory.
        let (sender, mut events) = mpsc::unbounded_channel();
        let mut watchers = match watch_directory(&head_directory, changes_head, sender.clone()) {
            Ok(watcher) => vec![watcher],
            Err(error) => {
                tracing::warn!(%error, "could not watch HEAD");
                ready.send_replace(true);
                return;
            }
        };
        // Reftable repositories keep a static HEAD and replace `tables.list`, a worktree's also
        // that of the common directory.
        let own = head_directory.join("reftable");
        if own.is_dir() {
            let common = std::fs::read_to_string(head_directory.join("commondir"))
                .ok()
                .map(|text| text.trim().to_owned())
                .filter(|text| !text.is_empty())
                .map(|text| crate::paths::resolve(&head_directory, text).join("reftable"))
                .filter(|common| *common != own && common.is_dir());
            for reftable in [Some(own), common].into_iter().flatten() {
                match watch_directory(&reftable, changes_tables, sender.clone()) {
                    Ok(watcher) => watchers.push(watcher),
                    Err(error) => tracing::warn!(%error, "could not watch reftable"),
                }
            }
        }
        watching.store(true, Ordering::Release);
        ready.send_replace(true);

        // Three stages, so each waits behind its own reads only: the branch, then local status,
        // then the remote, whose pull request lookup can take a second. A rebase moves HEAD many
        // times; whatever arrives while a stage runs makes it run once more. When the directory
        // goes, each stage finishes what it was sent.
        let (arrived, mut branch_due) = watch::channel(());
        let (branch_done, mut status_due) = watch::channel(());
        let (status_done, mut remote_due) = watch::channel(());
        let owed = Mutex::new((0_u64, 0_u64));
        let (broadcaster, cwd, owed) = (&self, cwd.as_path(), &owed);
        let listen = async move {
            let arrive = || {
                let mut state = broadcaster.state();
                state.confirmed.remove(cwd);
                *state.head_generations.entry(cwd.to_path_buf()).or_default() += 1;
                drop(state);
                arrived.send_replace(());
            };
            // A new repository may have moved HEAD before its watch was set.
            if initialized {
                arrive();
            }
            let _watchers = watchers;
            while let Some(event) = events.recv().await {
                if is_removal(&event, &head_directory) {
                    break;
                }
                // A removed reftable directory alone says nothing.
                if !matches!(event.kind, EventKind::Remove(RemoveKind::Folder)) {
                    arrive();
                }
            }
        };
        let branch = async move {
            while branch_due.changed().await.is_ok() {
                retry(|| broadcaster.publish_checked_out_ref(cwd)).await;
                branch_done.send_replace(());
            }
        };
        let status = async move {
            while status_due.changed().await.is_ok() {
                retry(|| broadcaster.publish_checked_out_status(cwd, owed)).await;
                status_done.send_replace(());
            }
        };
        let remote = async move {
            while remote_due.changed().await.is_ok() {
                retry(|| broadcaster.reconcile_checked_out_ref(cwd, owed)).await;
            }
        };
        tokio::join!(listen, branch, status, remote);
    }

    fn has_status_subscriber(&self, cwd: &Path) -> bool {
        self.state().subscribers.contains_key(cwd)
    }

    async fn read_head_branch(
        &self,
        cwd: &Path,
    ) -> Result<(u64, Option<String>, bool), StatusError> {
        let observation = self.next_observation();
        let workflow = &self.inner.workflow;
        let ref_name = workflow.current_branch(cwd, self.cancel()).await?;
        // No branch is a detached HEAD or a checkout that is gone.
        let is_repo = ref_name.is_some()
            || workflow
                .repository_root(cwd, self.cancel())
                .await?
                .is_some();
        Ok((observation, ref_name, is_repo))
    }

    fn known_branch(&self, cwd: &Path, ref_name: Option<String>, is_repo: bool) -> BranchStatus {
        self.state().branches.get(cwd).map_or(
            BranchStatus { ref_name, is_repo },
            |Branch {
                 ref_name, is_repo, ..
             }| BranchStatus {
                ref_name: ref_name.clone(),
                is_repo: *is_repo,
            },
        )
    }

    /// Kept behind the local lock, so it cannot cross a detailed read.
    pub(super) async fn refresh_branch_core(
        &self,
        cwd: &Path,
    ) -> Result<BranchStatus, StatusError> {
        let _guard = self.inner.local_locks.lock(cwd).await;
        if self.has_status_subscriber(cwd) {
            let local = self.get_or_load_local_unlocked(cwd, false).await?;
            return Ok(self.known_branch(cwd, local.ref_name.clone(), local.is_repo));
        }
        let (observation, ref_name, is_repo) = self.read_head_branch(cwd).await?;
        // HEAD cannot vouch for working-tree totals, even when it has not moved.
        self.state().local_results.remove(cwd);
        self.inner.workflow.invalidate_local_status(cwd).await;
        if let Some(cached) = self.state().cache.get_mut(cwd) {
            cached.local = None;
        }
        if self.has_status_subscriber(cwd) {
            let local = self.get_or_load_local_unlocked(cwd, false).await?;
            return Ok(self.known_branch(cwd, local.ref_name.clone(), local.is_repo));
        }
        {
            let mut state = self.state();
            self.publish_branch(&mut state, cwd, ref_name.as_deref(), is_repo, observation);
        }
        Ok(self.known_branch(cwd, ref_name, is_repo))
    }

    /// The branch now, published at once; the full local status follows.
    ///
    /// # Errors
    /// If the branch cannot be read.
    pub async fn refresh_branch_status(&self, cwd: &str) -> Result<BranchStatus, StatusError> {
        let cwd = Self::normalize(cwd).await;
        if !self.has_status_subscriber(&cwd) {
            return self.refresh_branch_core(&cwd).await;
        }
        let (observation, ref_name, is_repo) = self.read_head_branch(&cwd).await?;
        {
            let mut state = self.state();
            self.publish_branch(&mut state, &cwd, ref_name.as_deref(), is_repo, observation);
        }
        let broadcaster = self.clone();
        tokio::spawn(async move {
            if let Err(error) = broadcaster.refresh_branch_core(&cwd).await {
                tracing::warn!(%error, "branch refresh failed");
            }
        });
        Ok(BranchStatus { ref_name, is_repo })
    }

    /// A checkout made elsewhere calls no request, so the new branch is published first.
    async fn publish_checked_out_ref(&self, cwd: &Path) -> Result<(), StatusError> {
        if !self.has_status_subscriber(cwd) {
            self.refresh_branch_core(cwd).await?;
            return Ok(());
        }
        let (observation, ref_name, is_repo) = self.read_head_branch(cwd).await?;
        let mut state = self.state();
        self.publish_branch(&mut state, cwd, ref_name.as_deref(), is_repo, observation);
        Ok(())
    }

    /// `owed` counts the remote reads asked for and done.
    async fn publish_checked_out_status(
        &self,
        cwd: &Path,
        owed: &Mutex<(u64, u64)>,
    ) -> Result<(), StatusError> {
        if !self.has_status_subscriber(cwd) {
            return Ok(());
        }
        // Decided before the local read, which clears the remote of a branch that was left.
        {
            let mut state = self.state();
            let has_remote = state
                .cache
                .get(cwd)
                .is_some_and(|cached| cached.remote.is_some());
            let mut owed = lock(owed);
            if has_remote || owed.0 != owed.1 {
                owed.0 += 1;
                // A remote read starting now settles this, so it must not reuse older details.
                state.upstream_reads.remove(cwd);
            }
        }
        self.refresh_local(cwd).await?;
        Ok(())
    }

    async fn reconcile_checked_out_ref(
        &self,
        cwd: &Path,
        owed: &Mutex<(u64, u64)>,
    ) -> Result<(), StatusError> {
        if !self.has_status_subscriber(cwd) {
            return Ok(());
        }
        let requested = {
            let owed = lock(owed);
            if owed.0 == owed.1 {
                return Ok(());
            }
            owed.0
        };
        self.publish_remote_locked(cwd).await?;
        lock(owed).1 = requested;
        Ok(())
    }
}
