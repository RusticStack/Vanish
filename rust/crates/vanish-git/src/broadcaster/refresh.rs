//! Reading a directory's status into the cache and publishing what changed.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use sha2::{Digest, Sha256};
use tokio::sync::watch;

use super::{Broadcaster, Cached, CachedLocal, CachedRemote, LocalResult, SharedRefresh, State};
use crate::status::{
    AutoPull, FullStatus, LocalStatus, RefreshedStatus, RemoteStatus, RemoteStatusOptions,
    StatusError, StatusEvent, StatusHost,
};

/// The local half of an explicit refresh, running beside the remote half.
type LocalReady = watch::Receiver<Option<Result<(), StatusError>>>;

pub(super) struct RemoteRead {
    pub remote: Option<CachedRemote>,
    pub input_stamp: Option<String>,
    pub refreshed_local: bool,
}

pub(super) struct Parts {
    local: Arc<LocalStatus>,
    remote: Option<RemoteStatus>,
}

impl Parts {
    fn merge(&self) -> FullStatus {
        FullStatus::merge(self.local.as_ref().clone(), self.remote.clone())
    }
}

/// Counts a reader that must be given Changes totals.
pub(super) struct TotalsDemand<H> {
    broadcaster: Broadcaster<H>,
    cwd: PathBuf,
}

impl<H> Drop for TotalsDemand<H> {
    fn drop(&mut self) {
        let mut state = crate::status::lock(&self.broadcaster.inner.state);
        if let Some(count) = state.totals_demand.get_mut(&self.cwd) {
            *count -= 1;
            if *count == 0 {
                state.totals_demand.remove(&self.cwd);
            }
        }
    }
}

/// Keeps a directory's cache entry while a remote read may still write it.
struct RemoteReadMark<H> {
    broadcaster: Broadcaster<H>,
    cwd: PathBuf,
}

impl<H> Drop for RemoteReadMark<H> {
    fn drop(&mut self) {
        let mut state = crate::status::lock(&self.broadcaster.inner.state);
        if let Some(count) = state.remote_reads.get_mut(&self.cwd) {
            *count -= 1;
            if *count == 0 {
                state.remote_reads.remove(&self.cwd);
            }
        }
        state.evict(None);
    }
}

struct RemoteLock<H> {
    // Declared first, so the lock is released before the mark.
    _guard: tokio::sync::OwnedMutexGuard<()>,
    _mark: RemoteReadMark<H>,
}

fn refs_digest(refs: &str) -> String {
    let digest = Sha256::digest(refs.as_bytes());
    digest.iter().take(16).map(|b| format!("{b:02x}")).collect()
}

fn publish(state: &mut State, cwd: &Path, event: &StatusEvent) {
    state.note_activity(cwd);
    for mailbox in state.subscribers.get(cwd).into_iter().flatten() {
        mailbox.push(event.clone());
    }
}

impl<H: StatusHost> Broadcaster<H> {
    pub(super) fn demand_totals(&self, cwd: &Path) -> TotalsDemand<H> {
        *self
            .state()
            .totals_demand
            .entry(cwd.to_path_buf())
            .or_default() += 1;
        TotalsDemand {
            broadcaster: self.clone(),
            cwd: cwd.to_path_buf(),
        }
    }

    fn wants_totals(&self, cwd: &Path) -> bool {
        self.state().totals_demand.contains_key(cwd)
    }

    async fn lock_remote(&self, cwd: &Path) -> RemoteLock<H> {
        *self
            .state()
            .remote_reads
            .entry(cwd.to_path_buf())
            .or_default() += 1;
        let mark = RemoteReadMark {
            broadcaster: self.clone(),
            cwd: cwd.to_path_buf(),
        };
        RemoteLock {
            _guard: self.inner.remote_locks.lock(cwd).await,
            _mark: mark,
        }
    }

    async fn read_local(&self, cwd: &Path) -> Result<CachedLocal, StatusError> {
        let workflow = &self.inner.workflow;
        let mut includes = self.wants_totals(cwd);
        let mut local = workflow.local_status(cwd, includes, self.cancel()).await?;
        // A subscriber that shows totals arrived during the read and must not get it without.
        if !includes && self.wants_totals(cwd) {
            includes = true;
            local = workflow.local_status(cwd, includes, self.cancel()).await?;
        }
        Ok(CachedLocal {
            value: Arc::new(local),
            includes_branch_changes: includes,
        })
    }

    fn update_local(
        &self,
        cwd: &Path,
        local: CachedLocal,
        observation: u64,
        announce: bool,
    ) -> Arc<LocalStatus> {
        let value = Arc::clone(&local.value);
        let mut state = self.state();
        let previous = state.cached(cwd).unwrap_or_default();
        let changed = previous
            .local
            .as_ref()
            .is_none_or(|previous| previous.value != value);
        let remote_cleared = previous
            .remote
            .as_ref()
            .is_some_and(|remote| remote.branch != value.ref_name);
        let remote = previous.remote.filter(|_| !remote_cleared);
        state.store(
            cwd,
            Cached {
                local: Some(local),
                remote,
                used: 0,
            },
        );
        self.publish_branch(
            &mut state,
            cwd,
            value.ref_name.as_deref(),
            value.is_repo,
            observation,
        );
        if announce && remote_cleared {
            publish(
                &mut state,
                cwd,
                &StatusEvent::RemoteUpdated { remote: None },
            );
        }
        if announce && changed {
            publish(
                &mut state,
                cwd,
                &StatusEvent::LocalUpdated {
                    local: Arc::clone(&value),
                },
            );
        }
        value
    }

    fn update_remote(
        &self,
        cwd: &Path,
        remote: Option<CachedRemote>,
        announce: bool,
    ) -> Option<RemoteStatus> {
        let mut state = self.state();
        state.upstream_reads.remove(cwd);
        let previous = state.cached(cwd).unwrap_or_default();
        // A remote read for a branch no longer checked out is dropped.
        let next = remote.filter(|remote| {
            previous
                .local
                .as_ref()
                .is_some_and(|local| local.value.ref_name == remote.branch)
        });
        let changed = previous.remote.as_ref().map(|r| &r.value) != next.as_ref().map(|r| &r.value);
        let value = next.as_ref().and_then(|remote| remote.value.clone());
        state.store(
            cwd,
            Cached {
                remote: next,
                ..previous
            },
        );
        if announce && changed {
            publish(
                &mut state,
                cwd,
                &StatusEvent::RemoteUpdated {
                    remote: value.clone(),
                },
            );
        }
        value
    }

    async fn load_local(
        &self,
        cwd: &Path,
        announce: bool,
    ) -> Result<Arc<LocalStatus>, StatusError> {
        let observation = self.next_observation();
        let local = self.read_local(cwd).await?;
        Ok(self.update_local(cwd, local, observation, announce))
    }

    /// The cached local status when its branch is still checked out, else a new read. Callers
    /// hold the local lock.
    pub(super) async fn get_or_load_local_unlocked(
        &self,
        cwd: &Path,
        reload: bool,
    ) -> Result<Arc<LocalStatus>, StatusError> {
        let workflow = &self.inner.workflow;
        let (watch, generation, cached) = {
            let mut state = self.state();
            let watch = state
                .watches
                .get(cwd)
                .filter(|watch| watch.is_watching())
                .map(|watch| watch.id);
            let generation = state.head_generations.get(cwd).copied();
            (watch, generation, state.cached(cwd))
        };
        // A branch read while a watch was ready stays current until the watch reports otherwise.
        let confirm = |value: Arc<LocalStatus>| {
            let mut state = self.state();
            if let Some(watch) = watch
                && state.head_generations.get(cwd).copied() == generation
            {
                state.confirmed.insert(cwd.to_path_buf(), watch);
            }
            value
        };
        if let Some(local) = cached.and_then(|cached| cached.local)
            && !reload
        {
            if local.includes_branch_changes || !self.wants_totals(cwd) {
                if watch.is_some() && self.state().confirmed.get(cwd).copied() == watch {
                    return Ok(local.value);
                }
                let branch = workflow.current_branch(cwd, self.cancel()).await?;
                if branch == local.value.ref_name {
                    return Ok(confirm(local.value));
                }
            }
            workflow.invalidate_local_status(cwd).await;
            return Ok(confirm(self.load_local(cwd, true).await?));
        }
        // The workflow can still hold totals read before this caller asked for fresh ones.
        if reload {
            workflow.invalidate_local_status(cwd).await;
        }
        Ok(confirm(self.load_local(cwd, false).await?))
    }

    pub(super) async fn get_or_load_local(
        &self,
        cwd: &Path,
        reload: bool,
    ) -> Result<Arc<LocalStatus>, StatusError> {
        let _guard = self.inner.local_locks.lock(cwd).await;
        self.get_or_load_local_unlocked(cwd, reload).await
    }

    async fn parts(&self, cwd: &Path) -> Result<Parts, StatusError> {
        let cached = self.state().cached(cwd);
        if let Some(Cached {
            local: Some(local),
            remote,
            ..
        }) = cached
        {
            return Ok(Parts {
                local: local.value,
                remote: remote.and_then(|remote| remote.value),
            });
        }
        Ok(Parts {
            local: self.get_or_load_local(cwd, false).await?,
            remote: None,
        })
    }

    /// The cached status, read first when there is none.
    ///
    /// # Errors
    /// If git fails.
    pub async fn get_status(&self, cwd: &str) -> Result<FullStatus, StatusError> {
        let cwd = Self::normalize(cwd).await;
        let _demand = self.demand_totals(&cwd);
        self.get_or_load_local(&cwd, false).await?;
        let complete = self.state().cached(&cwd).and_then(|cached| {
            let remote = cached.remote?;
            Some(FullStatus::merge(
                cached.local?.value.as_ref().clone(),
                remote.value,
            ))
        });
        if let Some(status) = complete {
            return Ok(status);
        }
        let _lock = self.lock_remote(&cwd).await;
        let latest = self.state().cached(&cwd).and_then(|cached| cached.remote);
        let remote = match latest {
            Some(remote) => Some(remote),
            None => {
                let options = RemoteStatusOptions {
                    without_refresh: !self.fetches(),
                    ..RemoteStatusOptions::default()
                };
                self.read_remote(&cwd, options, false, None).await?.remote
            }
        };
        self.update_remote(&cwd, remote, false);
        Ok(self.parts(&cwd).await?.merge())
    }

    fn fetches(&self) -> bool {
        !self.inner.workflow.status().fetch_interval().is_zero()
    }

    /// Reads the local status again. Callers that queue while a read runs share the next one.
    pub(super) async fn refresh_local_core(
        &self,
        cwd: &Path,
    ) -> Result<Arc<LocalStatus>, StatusError> {
        let requested = {
            let mut state = self.state();
            let requests = state.local_requests.entry(cwd.to_path_buf()).or_default();
            *requests += 1;
            *requests
        };
        let _guard = self.inner.local_locks.lock(cwd).await;
        let started_at = {
            let state = self.state();
            if let Some(shared) = state.local_results.get(cwd)
                && shared.started_at >= requested
                && (shared.local.includes_branch_changes || !state.totals_demand.contains_key(cwd))
            {
                return Ok(Arc::clone(&shared.local.value));
            }
            state.local_requests.get(cwd).copied().unwrap_or(requested)
        };
        self.inner.workflow.invalidate_local_status(cwd).await;
        let observation = self.next_observation();
        let local = self.read_local(cwd).await?;
        self.state().local_results.insert(
            cwd.to_path_buf(),
            LocalResult {
                started_at,
                local: local.clone(),
            },
        );
        Ok(self.update_local(cwd, local, observation, true))
    }

    /// Reads the local status again and, from git's own data, the counts against the upstream.
    ///
    /// # Errors
    /// If git fails.
    pub async fn refresh_local_status(&self, cwd: &str) -> Result<LocalStatus, StatusError> {
        let cwd = Self::normalize(cwd).await;
        let local = self.refresh_local(&cwd).await?;
        Ok(local.as_ref().clone())
    }

    /// After somebody changed files in `cwd`: reads the local status again when it is being
    /// watched, and otherwise only forgets it.
    ///
    /// # Errors
    /// If git fails.
    pub async fn files_changed(&self, cwd: &str) -> Result<(), StatusError> {
        let cwd = Self::normalize(cwd).await;
        let watched = {
            let mut state = self.state();
            let watched = state.pinned(&cwd);
            if !watched && let Some(cached) = state.cache.get_mut(&cwd) {
                cached.local = None;
            }
            watched
        };
        if watched {
            self.refresh_local(&cwd).await?;
        }
        Ok(())
    }

    pub(super) async fn refresh_local(&self, cwd: &Path) -> Result<Arc<LocalStatus>, StatusError> {
        self.state().upstream_reads.remove(cwd);
        let local = self.refresh_local_core(cwd).await?;
        let has_upstream = self
            .state()
            .cached(cwd)
            .and_then(|cached| cached.remote?.value)
            .is_some_and(|remote| remote.has_upstream);
        // A slow pull request lookup must not delay the counts at the end of a turn.
        if has_upstream {
            let divergence = self
                .inner
                .workflow
                .upstream_divergence(cwd, self.cancel())
                .await?;
            let latest = self.state().cached(cwd).and_then(|cached| cached.remote);
            if let Some(divergence) = divergence
                && let Some(latest) = latest
                && let Some(mut value) = latest.value
                && latest.branch.as_deref() == Some(divergence.branch.as_str())
            {
                value.ahead_count = divergence.ahead;
                value.behind_count = divergence.behind;
                let remote = CachedRemote {
                    value: Some(value),
                    branch: Some(divergence.branch),
                };
                self.update_remote(cwd, Some(remote), true);
                self.state()
                    .upstream_reads
                    .insert(cwd.to_path_buf(), divergence.details);
            }
        }
        Ok(local)
    }

    async fn read_remote(
        &self,
        cwd: &Path,
        mut options: RemoteStatusOptions,
        poll_inputs: bool,
        local_ready: Option<LocalReady>,
    ) -> Result<RemoteRead, StatusError> {
        let workflow = &self.inner.workflow;
        let cancel = self.cancel();
        let local_done = async {
            match local_ready {
                Some(mut ready) => match ready.wait_for(Option::is_some).await {
                    Ok(done) => done.clone().unwrap_or(Ok(())),
                    Err(_) => Ok(()),
                },
                None => Ok(()),
            }
        };
        // Taken first, so counts published at any point during this read win over handed-over
        // details.
        let previous = self.remote_value(cwd);
        let branch = match workflow.current_branch(cwd, cancel).await {
            Ok(branch) => branch,
            Err(error) => {
                local_done.await?;
                return Err(error);
            }
        };
        // The workflow's remote cache is keyed by directory, not by branch.
        workflow.invalidate_remote_status(cwd).await;
        let handed_over = options.details.take();
        let poll = if poll_inputs {
            workflow
                .status()
                .read_poll(cwd, branch.as_deref(), !options.without_refresh, cancel)
                .await
        } else {
            None
        };
        if let Some(poll) = &poll {
            self.state()
                .refs_revisions
                .insert(cwd.to_path_buf(), poll.refs_generation);
        }
        let details = poll
            .as_ref()
            .map(|poll| poll.details.clone())
            .or(handed_over);
        options.details = details.filter(|details| details.branch == branch);
        options.without_refresh |= poll_inputs;
        // Publish local changes even if the pull request lookup fails.
        let (ready, remote) =
            tokio::join!(local_done, workflow.remote_status(cwd, options, cancel));
        ready?;
        let mut remote = remote?;

        // An overlapping turn refresh and fetch can both move the counts during the lookup.
        if let Some(value) = &mut remote {
            let latest = self.remote_value(cwd);
            if value.has_upstream
                && latest != previous
                && latest.as_ref().is_some_and(|(_, at)| *at == branch)
                && let Some(divergence) = workflow.upstream_divergence(cwd, cancel).await?
                && Some(&divergence.branch) == branch.as_ref()
            {
                value.ahead_count = divergence.ahead;
                value.behind_count = divergence.behind;
            }
            // Lets open branch pickers reload once a background fetch has moved refs.
            value.refs_revision = self.state().refs_revisions.get(cwd).copied();
        }
        let current = workflow.current_branch(cwd, cancel).await?;
        let cached_branch = self
            .state()
            .cached(cwd)
            .and_then(|cached| cached.local)
            .map(|local| local.value.ref_name.clone());
        let refreshed_local = branch != current || cached_branch != Some(current.clone());
        // Read before the local refresh: a base that moves after it changes the next stamp.
        let input_stamp = match &poll {
            Some(poll) if branch == current => {
                workflow.status().stamp_after_lookup(poll, cancel).await
            }
            _ => None,
        };
        if refreshed_local {
            self.refresh_local_core(cwd).await?;
        }
        Ok(RemoteRead {
            remote: (branch == current).then_some(CachedRemote {
                value: remote,
                branch,
            }),
            input_stamp,
            refreshed_local,
        })
    }

    /// The cached remote and its branch, without its revision.
    fn remote_value(&self, cwd: &Path) -> Option<(Option<RemoteStatus>, Option<String>)> {
        self.state()
            .cached(cwd)
            .and_then(|cached| cached.remote)
            .map(|remote| (remote.value, remote.branch))
    }

    /// Pulls the default branch of a project that asks for it. Answers the status after a pull.
    async fn maybe_auto_pull(
        &self,
        cwd: &Path,
        read: Option<&CachedRemote>,
        policy_cwds: &[PathBuf],
    ) -> Result<Option<Parts>, StatusError> {
        let Some(read) = read else {
            return Ok(None);
        };
        let (Some(branch), Some(remote)) = (&read.branch, &read.value) else {
            return Ok(None);
        };
        if !remote.has_upstream || remote.ahead_count > 0 || remote.behind_count == 0 {
            return Ok(None);
        }
        let workflow = &self.inner.workflow;
        let mut enabled = false;
        for policy_cwd in policy_cwds {
            enabled |= workflow.host().auto_pull_enabled(policy_cwd).await;
        }
        if !enabled {
            return Ok(None);
        }
        let pulled = async {
            let result = workflow
                .host()
                .auto_pull_default_branch(cwd, branch)
                .await?;
            if !matches!(result, AutoPull::Pulled | AutoPull::CheckoutChanged) {
                return Ok(None);
            }
            workflow.invalidate_status(cwd).await;
            self.refresh_local_core(cwd).await?;
            let options = RemoteStatusOptions {
                without_refresh: true,
                ..RemoteStatusOptions::default()
            };
            let refreshed = self.read_remote(cwd, options, false, None).await?;
            self.update_remote(cwd, refreshed.remote, true);
            self.parts(cwd).await.map(Some)
        };
        match pulled.await {
            Ok(parts) => Ok(parts),
            Err::<_, StatusError>(error) => {
                tracing::warn!(%error, "automatic project pull failed");
                // A pull or a read after it can fail after local state has changed. A failed
                // reconciliation reaches the caller instead of publishing old status.
                self.refresh_local_core(cwd).await?;
                self.update_remote(cwd, Some(read.clone()), true);
                self.parts(cwd).await.map(Some)
            }
        }
    }

    /// One remote poll. `inputs_at_local_read` is the stamp seen before this poller's last full
    /// local read.
    pub(super) async fn poll_remote(
        &self,
        cwd: &Path,
        fetch: bool,
        policy_cwds: &[PathBuf],
        inputs_at_local_read: &mut Option<String>,
    ) -> Result<(), StatusError> {
        let _lock = self.lock_remote(cwd).await;
        let options = RemoteStatusOptions {
            without_refresh: !fetch,
            ..RemoteStatusOptions::default()
        };
        let read = self.read_remote(cwd, options, true, None).await?;
        if fetch
            && self
                .maybe_auto_pull(cwd, read.remote.as_ref(), policy_cwds)
                .await?
                .is_some()
        {
            *inputs_at_local_read = None;
            return Ok(());
        }
        // Base refs and merge bases can move without changing the counts.
        if read.input_stamp.is_none() || read.input_stamp != *inputs_at_local_read {
            *inputs_at_local_read = None;
            if !read.refreshed_local {
                self.refresh_local_core(cwd).await?;
            }
            *inputs_at_local_read = read.input_stamp;
        }
        self.update_remote(cwd, read.remote, true);
        Ok(())
    }

    /// The remote half of a refresh, and the local one again if refs moved under it.
    async fn refresh_remote_and_totals(
        &self,
        cwd: &Path,
        policy_cwd: &Path,
        refs_before: Option<&str>,
        local_ready: Option<LocalReady>,
    ) -> Result<(FullStatus, Option<String>), StatusError> {
        let _lock = self.lock_remote(cwd).await;
        let fetch = self.fetches();
        let workflow = &self.inner.workflow;
        // Asks the provider again, after earlier remote writers have finished.
        workflow.invalidate_status(cwd).await;
        let options = RemoteStatusOptions {
            without_refresh: !fetch,
            ..RemoteStatusOptions::default()
        };
        let read = self.read_remote(cwd, options, false, local_ready).await?;
        // Without a fetch, the cached behind count cannot justify an automatic pull.
        if fetch
            && let Some(parts) = self
                .maybe_auto_pull(cwd, read.remote.as_ref(), &[policy_cwd.to_path_buf()])
                .await?
        {
            return Ok((parts.merge(), None));
        }
        self.update_remote(cwd, read.remote, true);
        // A fetch, ours or not, can move the base of the local Changes totals.
        let refs = match refs_before {
            Some(_) => {
                workflow
                    .status()
                    .read_status_refresh_refs(cwd, self.cancel())
                    .await
            }
            None => None,
        };
        if refs.is_none() || refs.as_deref() != refs_before {
            self.refresh_local_core(cwd).await?;
        }
        Ok((self.parts(cwd).await?.merge(), refs))
    }

    async fn refresh_once(
        &self,
        raw_cwd: &str,
        local_only: bool,
    ) -> Result<RefreshedStatus, StatusError> {
        let cwd = Self::normalize(raw_cwd).await;
        let _demand = self.demand_totals(&cwd);
        let status = self.inner.workflow.status();
        let cancel = self.cancel();
        if local_only {
            let (refs, local) = tokio::join!(
                status.read_ref_snapshot(&cwd, None, cancel),
                self.refresh_local_core(&cwd),
            );
            local?;
            // Never cache a remote here: readers take "no value" as "read and found none".
            return Ok(RefreshedStatus {
                status: self.parts(&cwd).await?.merge(),
                refs_digest: refs.as_deref().map(refs_digest),
            });
        }
        let refs_before = status.read_status_refresh_refs(&cwd, cancel).await;
        let (done, ready) = watch::channel(None);
        let local = async {
            let result = self.refresh_local_core(&cwd).await.map(|_| ());
            done.send_replace(Some(result));
        };
        let remote = self.refresh_remote_and_totals(
            &cwd,
            Path::new(raw_cwd),
            refs_before.as_deref(),
            Some(ready),
        );
        let ((), remote) = tokio::join!(local, remote);
        let (full, refs) = remote?;
        let refs = match refs {
            Some(refs) => status.read_ref_snapshot(&cwd, Some(refs), cancel).await,
            None => None,
        };
        Ok(RefreshedStatus {
            status: full,
            refs_digest: refs.as_deref().map(refs_digest),
        })
    }

    /// Reads status again. `local_only` leaves the remote alone. A full refresh asked for while
    /// one runs shares a single follow-up, which starts after the request.
    ///
    /// # Errors
    /// If git fails.
    pub async fn refresh_status(
        &self,
        cwd: &str,
        local_only: bool,
    ) -> Result<RefreshedStatus, StatusError> {
        if local_only {
            return self.refresh_once(cwd, true).await;
        }
        // Keyed by the directory as asked, because the automatic pull policy depends on it.
        let key = PathBuf::from(cwd);
        let mut result = {
            let mut state = self.state();
            match state.queued_refreshes.get_mut(&key) {
                Some(follow_up) => follow_up
                    .get_or_insert_with(|| Arc::new(watch::Sender::new(None)))
                    .subscribe(),
                None => {
                    state.queued_refreshes.insert(key, None);
                    let first: Arc<SharedRefresh> = Arc::new(watch::Sender::new(None));
                    let receiver = first.subscribe();
                    // The broadcaster owns the work, so one caller leaving does not end it for
                    // the rest.
                    tokio::spawn(self.clone().run_queued_refreshes(cwd.to_owned(), first));
                    receiver
                }
            }
        };
        match result.wait_for(Option::is_some).await {
            Ok(done) => done.clone().unwrap_or_else(|| Err(self.stopped(cwd))),
            Err(_) => Err(self.stopped(cwd)),
        }
    }

    fn stopped(&self, cwd: &str) -> StatusError {
        StatusError::manager(
            "VcsStatusBroadcaster.refreshStatus",
            Path::new(cwd),
            "The status refresh stopped.",
        )
    }

    async fn run_queued_refreshes(self, cwd: String, first: Arc<SharedRefresh>) {
        let mut next = Some(first);
        while let Some(current) = next {
            let result = self.refresh_once(&cwd, false).await;
            current.send_replace(Some(result));
            let mut state = self.state();
            next = state
                .queued_refreshes
                .get_mut(Path::new(&cwd))
                .and_then(Option::take);
            if next.is_none() {
                state.queued_refreshes.remove(Path::new(&cwd));
            }
        }
    }

    /// For a checkout someone is waiting on: returns once the new branch is published, and
    /// finishes the slower remote read in the background.
    pub async fn refresh_after_checkout(&self, cwd: &str) {
        let raw = PathBuf::from(cwd);
        let cwd = Self::normalize(cwd).await;
        let (done, mut local_done) = watch::channel(false);
        let broadcaster = self.clone();
        // Owned by the broadcaster, so a client leaving mid-switch still leaves status correct.
        tokio::spawn(async move {
            let local = broadcaster.refresh_local_core(&cwd).await;
            done.send_replace(true);
            let result = match local {
                Ok(_) => broadcaster
                    .refresh_remote_and_totals(&cwd, &raw, None, None)
                    .await
                    .map(drop),
                Err(error) => Err(error),
            };
            if let Err(error) = result {
                tracing::warn!(%error, "could not refresh status after a checkout");
            }
        });
        let _ = local_done.wait_for(|done| *done).await;
    }

    /// Follows a local refresh, reusing its upstream read. Callers hold the remote lock.
    pub(super) async fn publish_remote_without_fetch(
        &self,
        cwd: &Path,
        refresh_missing_change_request: bool,
    ) -> Result<Option<RemoteStatus>, StatusError> {
        let details = self.state().upstream_reads.remove(cwd);
        let options = RemoteStatusOptions {
            without_refresh: true,
            refresh_missing_change_request,
            details,
        };
        let read = self.read_remote(cwd, options, false, None).await?;
        Ok(self.update_remote(cwd, read.remote, true))
    }

    pub(super) async fn publish_remote_locked(&self, cwd: &Path) -> Result<(), StatusError> {
        let _lock = self.lock_remote(cwd).await;
        self.publish_remote_without_fetch(cwd, false).await?;
        Ok(())
    }

    /// Reads the pull request again where a remote status is cached: a finished turn must update
    /// it even while background polling is paused.
    ///
    /// # Errors
    /// If git fails.
    pub async fn refresh_pull_request_status(
        &self,
        cwd: &str,
    ) -> Result<Option<RemoteStatus>, StatusError> {
        let cwd = Self::normalize(cwd).await;
        let _lock = self.lock_remote(&cwd).await;
        let cached = self.state().cached(&cwd);
        let known_none = match &cached {
            None => true,
            Some(cached) => cached.remote.as_ref().is_some_and(|r| r.value.is_none()),
        };
        if known_none {
            return Ok(None);
        }
        self.publish_remote_without_fetch(&cwd, true).await
    }
}
