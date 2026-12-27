//! Checkpoints of the folders a thread works in: the baseline before a turn, and the capture after
//! it. The git work is `vanish_git`.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use base64::Engine as _;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};
use tokio::sync::{OwnedMutexGuard, Semaphore};
use tokio::task::{AbortHandle, JoinSet};
use tokio_util::sync::CancellationToken;
use vanish_contracts::{
    CheckpointScopeId, CommandId, DateTimeUtc, NodeId, OrchestrationV2AppThread,
    OrchestrationV2Checkpoint, OrchestrationV2CheckpointScope, OrchestrationV2ExecutionNode,
    OrchestrationV2ProviderThread, OrchestrationV2Run, OrchestrationV2TurnItem, RunId, ThreadId,
};
use vanish_git::VcsError;
use vanish_git::checkpoint::{
    AuthoredPathsInput, CHECKPOINT_REFS_PREFIX, CaptureInput, CheckpointRange, DiffFormat,
    DiffInput, PrepareObjects, is_git_import, parse_numstat,
};
use vanish_git::repo::detect_repository;

use crate::ids;
use crate::model::{Commit, DomainEvent, Error, EventBody, EventMeta, IdRequest, Plan};
use crate::store::reads;

use super::{Effects, Failure, RepositoryFolder};

/// The turn waits on the baseline, so a workspace too slow for this starts without one. Tests look
/// at the baseline, and git may take longer than this while the computer builds.
const BASELINE_BUDGET: Duration =
    Duration::from_secs(if cfg!(feature = "testing") { 60 } else { 5 });
/// Keeps one thread from taking every git slot.
const REPOSITORY_CONCURRENCY: usize = 6;
/// Longest a background staging of a folder that timed out may take.
const PREPARE_LIMIT: Duration = Duration::from_secs(360);

/// What this process knows about the folders it captures. Entries exist for folders that were
/// captured, not for idle threads.
pub(super) struct Folders {
    locks: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    /// Captures finished per folder, and whether the last one timed out.
    outcomes: Mutex<HashMap<String, (u64, bool)>>,
    timeouts: Mutex<HashMap<String, u32>>,
    preparing: Mutex<HashMap<String, AbortHandle>>,
    attempted: Mutex<HashSet<String>>,
    writers: Arc<Semaphore>,
    repositories: Mutex<HashMap<CheckpointScopeId, RepositoryState>>,
}

impl Default for Folders {
    fn default() -> Self {
        Self {
            locks: Mutex::default(),
            outcomes: Mutex::default(),
            timeouts: Mutex::default(),
            preparing: Mutex::default(),
            attempted: Mutex::default(),
            writers: Arc::new(Semaphore::new(2)),
            repositories: Mutex::default(),
        }
    }
}

/// A repository scope's folder as of a run ordinal. With `clean_head` it matched that commit,
/// and no snapshot ref need exist until a turn changes it.
#[derive(Clone)]
struct RepositoryState {
    ordinal: u64,
    clean_head: Option<String>,
    seen_at: i64,
}

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Folders {
    pub(super) async fn lock(&self, cwd: &str) -> OwnedMutexGuard<()> {
        let lock = {
            let mut locks = locked(&self.locks);
            locks.retain(|_, lock| Arc::strong_count(lock) > 1);
            Arc::clone(locks.entry(cwd.to_owned()).or_default())
        };
        lock.lock_owned().await
    }

    fn captures(&self, cwd: &str) -> u64 {
        locked(&self.outcomes)
            .get(cwd)
            .map_or(0, |outcome| outcome.0)
    }

    fn note_capture(&self, cwd: &str, timed_out: bool) {
        let mut outcomes = locked(&self.outcomes);
        let outcome = outcomes.entry(cwd.to_owned()).or_default();
        *outcome = (outcome.0 + 1, timed_out);
    }

    fn preparing(&self, cwd: &str) -> bool {
        locked(&self.preparing).contains_key(cwd)
    }

    /// Stops background staging in `folder` and below it.
    pub(super) fn stop_preparing(&self, folder: &str) {
        locked(&self.preparing).retain(|cwd, task| {
            let inside = Path::new(cwd).starts_with(folder);
            if inside {
                task.abort();
                locked(&self.attempted).remove(cwd);
            }
            !inside
        });
    }

    pub(super) fn forget_repository(&self, scope_id: &CheckpointScopeId) {
        locked(&self.repositories).remove(scope_id);
    }

    fn known(&self, scope_id: &CheckpointScopeId) -> Option<RepositoryState> {
        locked(&self.repositories).get(scope_id).cloned()
    }
}

/// The ref a scope's checkpoint is kept under.
pub(super) fn scope_ref(scope_id: &CheckpointScopeId, name: &str) -> String {
    let digest = Sha256::digest(scope_id.as_str().as_bytes());
    let hex: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
    let key = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(&hex[..32]);
    format!("{CHECKPOINT_REFS_PREFIX}/{key}/{name}")
}

pub(super) fn ordinal_ref(scope_id: &CheckpointScopeId, ordinal: u64) -> String {
    scope_ref(scope_id, &format!("ordinal/{ordinal}"))
}

/// A record written from its wire form.
pub(super) fn record<T: DeserializeOwned>(value: Value) -> Result<T, Error> {
    serde_json::from_value(value).map_err(|error| Error::StoredRecord {
        table: "record",
        cause: error.to_string(),
    })
}

/// The `.gitmodules` paths of a repository.
fn submodule_paths(text: &str) -> HashSet<String> {
    text.lines()
        .filter_map(|line| line.trim().strip_prefix("path"))
        .filter_map(|rest| rest.trim_start().strip_prefix('='))
        .map(|path| path.trim().trim_matches('"').to_owned())
        .collect()
}

/// For each scope, the folders below it that other scopes own.
pub async fn nested_paths(
    scopes: &[&OrchestrationV2CheckpointScope],
) -> HashMap<CheckpointScopeId, Vec<String>> {
    let mut resolved = Vec::with_capacity(scopes.len());
    for scope in scopes {
        let cwd = tokio::fs::canonicalize(&scope.cwd)
            .await
            .unwrap_or_else(|_| PathBuf::from(&scope.cwd));
        resolved.push((scope.id.clone(), cwd));
    }
    let mut nested = HashMap::new();
    for (id, outer) in &resolved {
        let inside: Vec<String> = resolved
            .iter()
            .filter_map(|(_, inner)| inner.strip_prefix(outer).ok())
            .filter(|relative| !relative.as_os_str().is_empty())
            .map(|relative| relative.to_string_lossy().replace('\\', "/"))
            .collect();
        if inside.is_empty() {
            continue;
        }
        let modules = tokio::fs::read_to_string(outer.join(".gitmodules"))
            .await
            .map(|text| submodule_paths(&text))
            .unwrap_or_default();
        // Git does not descend into these, and rejects a pathspec inside a submodule.
        let mut excluded: Vec<String> = Vec::new();
        for relative in &inside {
            let below = inside
                .iter()
                .chain(&modules)
                .any(|other| relative.starts_with(&format!("{other}/")));
            if !modules.contains(relative) && !below && !excluded.contains(relative) {
                excluded.push(relative.clone());
            }
        }
        if !excluded.is_empty() {
            nested.insert(id.clone(), excluded);
        }
    }
    nested
}

/// One checkpoint to write.
struct Shot<'a> {
    scope: &'a OrchestrationV2CheckpointScope,
    run_id: &'a RunId,
    node_id: &'a NodeId,
    ordinal: u64,
    app_run_ordinal: Option<u64>,
    captured_at: DateTimeUtc,
    /// No snapshot is wanted: a side chat shares its parent's folder, or checkpoints are off.
    force_missing: bool,
    exclude_paths: Vec<String>,
    /// Captures of the folder finished before this one started waiting.
    captures_before: Option<u64>,
    /// The commit a clean folder matches, which needs no staging.
    clean_head: Option<String>,
}

/// What a repository scope adds to a capture.
struct RepositoryCapture {
    /// Set when the scope is new or its folder moved.
    scope: Option<OrchestrationV2CheckpointScope>,
    baseline: Option<OrchestrationV2Checkpoint>,
    checkpoint: OrchestrationV2Checkpoint,
}

/// What the capture effect reads before git runs.
struct Context {
    thread: OrchestrationV2AppThread,
    run: OrchestrationV2Run,
    root_node: OrchestrationV2ExecutionNode,
    scope: OrchestrationV2CheckpointScope,
    provider_thread: OrchestrationV2ProviderThread,
    recorded: Vec<OrchestrationV2CheckpointScope>,
    /// Ordinals of the root scope that already have a baseline: 0 and the run's.
    preserved: HashSet<u64>,
    /// Repository scopes whose baseline for this run is stored.
    with_baseline: HashSet<CheckpointScopeId>,
}

fn status_of<S: serde::Serialize>(status: &S) -> String {
    serde_json::to_value(status)
        .ok()
        .and_then(|value| value.as_str().map(str::to_owned))
        .unwrap_or_default()
}

/// Settled, or `waiting` as runs stored before captures ran after settling.
fn is_settled(status: &str) -> bool {
    matches!(status, "completed" | "interrupted" | "cancelled" | "failed")
}

impl Effects {
    fn checkpoint_id(&self, scope_id: &CheckpointScopeId, ordinal: u64) -> String {
        self.inner.env.ids.allocate(IdRequest::Checkpoint {
            checkpoint_scope_id: scope_id,
            name: &ordinal.to_string(),
        })
    }

    pub(super) async fn is_repository(&self, cwd: &str) -> Result<bool, VcsError> {
        let cancel = CancellationToken::new();
        let _guard = cancel.clone().drop_guard();
        Ok(detect_repository(&self.inner.git, Path::new(cwd), &cancel)
            .await?
            .is_some())
    }

    /// `repository`, `missing`, or `error` when git cannot say.
    async fn probe(&self, scope: &OrchestrationV2CheckpointScope) -> &'static str {
        match self.is_repository(&scope.cwd).await {
            Ok(true) => "repository",
            Ok(false) => "missing",
            Err(error) => {
                tracing::warn!(scope_id = %scope.id, %error, "Checkpoint repository probe failed");
                "error"
            }
        }
    }

    /// Captures a folder, with a budget for a baseline. After repeated timeouts its files are
    /// hashed in the background, so the next capture finishes.
    async fn capture_folder(
        &self,
        input: CaptureInput,
        baseline: bool,
    ) -> Result<Option<CheckpointRange>, Option<VcsError>> {
        let cwd = input.cwd.to_string_lossy().into_owned();
        let folders = &self.inner.folders;
        let mut prepare = None;
        let mut keep = |job| prepare = Some(job);
        let captured = if baseline {
            tokio::time::timeout(BASELINE_BUDGET, self.inner.checkpoints.capture(input, None)).await
        } else {
            Ok(self.inner.checkpoints.capture(input, Some(&mut keep)).await)
        };
        match captured {
            Ok(Ok(range)) => {
                locked(&folders.timeouts).remove(&cwd);
                locked(&folders.attempted).remove(&cwd);
                folders.note_capture(&cwd, false);
                Ok(range)
            }
            Ok(Err(error)) if !matches!(error, VcsError::Timeout { .. }) => {
                locked(&folders.timeouts).remove(&cwd);
                folders.note_capture(&cwd, false);
                Err(Some(error))
            }
            timed_out => {
                *locked(&folders.timeouts).entry(cwd.clone()).or_default() += 1;
                folders.note_capture(&cwd, !baseline);
                if let Some(job) = prepare {
                    self.prepare_objects(cwd, job);
                }
                Err(timed_out.ok().and_then(Result::err))
            }
        }
    }

    fn prepare_objects(&self, cwd: String, job: PrepareObjects) {
        let folders = &self.inner.folders;
        let mut preparing = locked(&folders.preparing);
        if preparing.contains_key(&cwd) || locked(&folders.attempted).contains(&cwd) {
            return;
        }
        // Both writers busy: a later turn can try again.
        let Ok(permit) = Arc::clone(&folders.writers).try_acquire_owned() else {
            return;
        };
        locked(&folders.attempted).insert(cwd.clone());
        let inner = Arc::clone(&self.inner);
        let folder = cwd.clone();
        let task = tokio::spawn(async move {
            let _permit = permit;
            match tokio::time::timeout(PREPARE_LIMIT, inner.checkpoints.prepare_objects(job)).await
            {
                Ok(Ok(())) => {
                    locked(&inner.folders.timeouts).remove(&folder);
                }
                Ok(Err(error)) => tracing::warn!(%error, "Checkpoint object preparation failed"),
                Err(_) => tracing::warn!("Checkpoint object preparation ran out of time"),
            }
            locked(&inner.folders.preparing).remove(&folder);
        });
        preparing.insert(cwd, task.abort_handle());
    }

    fn skips_baseline(&self, cwd: &str) -> bool {
        self.inner.folders.preparing(cwd)
            || locked(&self.inner.folders.timeouts)
                .get(cwd)
                .is_some_and(|timeouts| *timeouts >= 2)
    }

    /// The scopes of the thread's other repositories, as they are now.
    pub(super) async fn repository_scopes(
        &self,
        root: &OrchestrationV2CheckpointScope,
        thread: &OrchestrationV2AppThread,
    ) -> Result<Option<Vec<OrchestrationV2CheckpointScope>>, Error> {
        let Some(folders) = self.inner.host.repository_folders(thread).await else {
            tracing::warn!(thread_id = %root.thread_id, "Repository checkpoint scopes unavailable");
            return Ok(None);
        };
        folders
            .into_iter()
            .map(|folder| self.repository_scope(root, folder))
            .collect::<Result<Vec<_>, _>>()
            .map(Some)
    }

    fn repository_scope(
        &self,
        root: &OrchestrationV2CheckpointScope,
        folder: RepositoryFolder,
    ) -> Result<OrchestrationV2CheckpointScope, Error> {
        let path = folder
            .repository_path
            .unwrap_or_else(|| folder.path.clone());
        let id = self.inner.env.ids.allocate(IdRequest::CheckpointScope {
            thread_id: &root.thread_id,
            name: &format!("repository:{path}"),
        });
        record(json!({
            "id": id,
            "threadId": root.thread_id,
            "runId": root.run_id,
            "nodeId": root.node_id,
            "parentScopeId": root.id,
            "providerThreadId": root.provider_thread_id,
            "kind": "manual",
            "ordinalWithinParent": 1,
            "advancesAppRunCount": false,
            "cwd": folder.path,
            "label": folder.name,
            "repositoryPath": path,
            "createdAt": root.created_at,
        }))
    }

    /// The snapshot of the folders before a turn changes them. Best effort: a turn starts
    /// without one when git cannot make it in time.
    pub(super) async fn capture_baseline(
        &self,
        scope: &OrchestrationV2CheckpointScope,
        ordinal: u64,
        source_ordinal: Option<u64>,
        thread: &OrchestrationV2AppThread,
    ) {
        if !self.inner.host.takes_checkpoints() {
            return;
        }
        let repositories = match self.repository_scopes(scope, thread).await {
            Ok(repositories) => repositories.unwrap_or_default(),
            Err(error) => {
                tracing::warn!(%error, "Failed to list repository checkpoint scopes");
                Vec::new()
            }
        };
        let mut all = vec![scope];
        all.extend(&repositories);
        let mut nested = if repositories.is_empty() {
            HashMap::new()
        } else {
            nested_paths(&all).await
        };
        let root_paths = nested.remove(&scope.id).unwrap_or_default();
        let root = async {
            if let Err(error) = self
                .scope_baseline(scope, ordinal, source_ordinal, root_paths)
                .await
            {
                tracing::warn!(
                    scope_id = %scope.id,
                    %error,
                    "Checkpoint baseline failed; starting the provider without one"
                );
            }
        };
        let others = async {
            let mut tasks = JoinSet::new();
            let slots = Arc::new(Semaphore::new(REPOSITORY_CONCURRENCY));
            for repository in repositories.iter().cloned() {
                let excluded = nested.remove(&repository.id).unwrap_or_default();
                let effects = self.clone();
                let slots = Arc::clone(&slots);
                tasks.spawn(async move {
                    let _slot = slots.acquire_owned().await.ok();
                    if let Err(error) = effects
                        .repository_baseline(&repository, ordinal, excluded)
                        .await
                    {
                        tracing::warn!(scope_id = %repository.id, %error, "Repository baseline failed");
                    }
                });
            }
            if tokio::time::timeout(BASELINE_BUDGET, async {
                while tasks.join_next().await.is_some() {}
            })
            .await
            .is_err()
            {
                tracing::warn!("Repository baselines ran out of time; the rest start without one");
            }
        };
        tokio::join!(root, others);
    }

    async fn scope_baseline(
        &self,
        scope: &OrchestrationV2CheckpointScope,
        ordinal: u64,
        source_ordinal: Option<u64>,
        exclude_paths: Vec<String>,
    ) -> Result<(), VcsError> {
        // With no ref to copy, the skip needs no lock: waiting on another thread's capture only
        // to learn it would hold this turn start for that capture's whole timeout.
        if source_ordinal.is_none() && self.skips_baseline(&scope.cwd) {
            return Ok(());
        }
        let _lock = self.inner.folders.lock(&scope.cwd).await;
        if !self.is_repository(&scope.cwd).await? {
            return Ok(());
        }
        let cwd = Path::new(&scope.cwd);
        let checkpoint_ref = ordinal_ref(&scope.id, ordinal);
        if self.inner.checkpoints.has_ref(cwd, &checkpoint_ref).await? {
            return Ok(());
        }
        if let Some(source) = source_ordinal {
            let source = ordinal_ref(&scope.id, source);
            let copied = tokio::time::timeout(
                BASELINE_BUDGET,
                self.inner
                    .checkpoints
                    .copy_ref(cwd, &source, &checkpoint_ref),
            )
            .await;
            if matches!(copied, Ok(Ok(true))) {
                return Ok(());
            }
        }
        if self.skips_baseline(&scope.cwd) {
            tracing::warn!(scope_id = %scope.id, ordinal, "Checkpoint baseline skipped after repeated timeouts");
            return Ok(());
        }
        let input = CaptureInput {
            cwd: cwd.to_path_buf(),
            checkpoint_ref,
            previous_checkpoint_ref: None,
            exclude_paths,
        };
        match self.capture_folder(input, true).await {
            Ok(_) => Ok(()),
            Err(Some(VcsError::Unsupported { .. })) => Ok(()),
            Err(Some(error)) => Err(error),
            Err(None) => {
                tracing::warn!(scope_id = %scope.id, ordinal, "Checkpoint baseline ran out of time");
                Ok(())
            }
        }
    }

    /// A clean repository is only noted, which costs one status. One with uncommitted work is
    /// snapshotted now, before the turn can change it.
    async fn repository_baseline(
        &self,
        scope: &OrchestrationV2CheckpointScope,
        ordinal: u64,
        exclude_paths: Vec<String>,
    ) -> Result<(), VcsError> {
        let folders = &self.inner.folders;
        let _lock = folders.lock(&scope.cwd).await;
        // Usually the state the last run ended with, so most turns start without asking git.
        if folders
            .known(&scope.id)
            .is_some_and(|state| state.ordinal == ordinal)
        {
            return Ok(());
        }
        let cwd = Path::new(&scope.cwd);
        let clean_head = self.inner.checkpoints.resolve_clean_head(cwd).await?;
        if clean_head.is_none() {
            let checkpoint_ref = ordinal_ref(&scope.id, ordinal);
            if folders.preparing(&scope.cwd) {
                return Ok(());
            }
            if !self.inner.checkpoints.has_ref(cwd, &checkpoint_ref).await? {
                let input = CaptureInput {
                    cwd: cwd.to_path_buf(),
                    checkpoint_ref,
                    previous_checkpoint_ref: None,
                    exclude_paths,
                };
                self.inner.checkpoints.capture(input, None).await?;
                locked(&folders.attempted).remove(&scope.cwd);
            }
        }
        self.note_repository(&scope.id, ordinal, clean_head);
        Ok(())
    }

    fn note_repository(
        &self,
        scope_id: &CheckpointScopeId,
        ordinal: u64,
        clean_head: Option<String>,
    ) {
        let state = RepositoryState {
            ordinal,
            clean_head,
            seen_at: self.inner.env.clock.now().epoch_millis() / 1000,
        };
        locked(&self.inner.folders.repositories).insert(scope_id.clone(), state);
    }

    #[allow(clippy::too_many_arguments)]
    fn checkpoint(
        &self,
        scope: &OrchestrationV2CheckpointScope,
        node_id: &NodeId,
        run_id: Option<&RunId>,
        ordinal: u64,
        app_run_ordinal: Option<u64>,
        status: &str,
        files: Vec<Value>,
        captured_at: DateTimeUtc,
    ) -> Result<OrchestrationV2Checkpoint, Error> {
        let parent =
            (run_id.is_some() && ordinal > 0).then(|| self.checkpoint_id(&scope.id, ordinal - 1));
        record(json!({
            "id": self.checkpoint_id(&scope.id, ordinal),
            "threadId": scope.thread_id,
            "scopeId": scope.id,
            "runId": run_id,
            "nodeId": node_id,
            "parentCheckpointId": parent,
            "ordinalWithinScope": ordinal,
            "appRunOrdinal": app_run_ordinal,
            "ref": ordinal_ref(&scope.id, ordinal),
            "status": status,
            "files": files,
            "capturedAt": captured_at,
        }))
    }

    /// The record of the state a turn started from.
    async fn baseline_record(
        &self,
        scope: &OrchestrationV2CheckpointScope,
        ordinal: u64,
        node_id: &NodeId,
        captured_at: DateTimeUtc,
        force_missing: bool,
    ) -> Result<OrchestrationV2Checkpoint, Error> {
        let _lock = self.inner.folders.lock(&scope.cwd).await;
        let repository = if force_missing {
            "missing"
        } else {
            self.probe(scope).await
        };
        let status = if repository == "repository" {
            let checkpoint_ref = ordinal_ref(&scope.id, ordinal);
            match self
                .inner
                .checkpoints
                .has_ref(Path::new(&scope.cwd), &checkpoint_ref)
                .await
            {
                Ok(true) => "ready",
                Ok(false) => "missing",
                Err(error) => {
                    tracing::warn!(scope_id = %scope.id, %error, "Baseline ref lookup failed");
                    "error"
                }
            }
        } else {
            repository
        };
        self.checkpoint(
            scope,
            node_id,
            None,
            ordinal,
            None,
            status,
            Vec::new(),
            captured_at,
        )
    }

    /// Captures one scope and lists what the turn changed. The second value says that the files
    /// could not be listed.
    async fn shoot(&self, shot: Shot<'_>) -> Result<(OrchestrationV2Checkpoint, bool), Error> {
        let scope = shot.scope;
        let folders = &self.inner.folders;
        let before = shot
            .captures_before
            .unwrap_or_else(|| folders.captures(&scope.cwd));
        let _lock = folders.lock(&scope.cwd).await;
        let checkpoint = |status: &str, files: Vec<Value>| {
            self.checkpoint(
                scope,
                shot.node_id,
                Some(shot.run_id),
                shot.ordinal,
                shot.app_run_ordinal,
                status,
                files,
                shot.captured_at,
            )
        };
        let repository = if shot.force_missing {
            "missing"
        } else {
            self.probe(scope).await
        };
        if repository != "repository" {
            return Ok((checkpoint(repository, Vec::new())?, false));
        }
        let cwd = PathBuf::from(&scope.cwd);
        let checkpoint_ref = ordinal_ref(&scope.id, shot.ordinal);
        let previous_ref = ordinal_ref(&scope.id, shot.ordinal.saturating_sub(1));
        // Threads sharing a folder queue on its lock. One that waited out another's timeout
        // would only time out again while its own queued messages wait behind it.
        let skipped = shot.clean_head.is_none()
            && (locked(&folders.outcomes)
                .get(&scope.cwd)
                .is_some_and(|(count, timed_out)| *timed_out && *count > before)
                || folders.preparing(&scope.cwd));
        // `None`: the capture did not read the previous checkpoint itself.
        let range: Result<Option<Option<CheckpointRange>>, &str> = if skipped {
            tracing::warn!(scope_id = %scope.id, "Checkpoint skipped after a capture timed out in its folder");
            Err("error")
        } else if let Some(head) = &shot.clean_head {
            match self
                .inner
                .checkpoints
                .capture_head(&cwd, &checkpoint_ref, head, None)
                .await
            {
                Ok(()) => Ok(None),
                Err(VcsError::Unsupported { .. }) => Err("missing"),
                Err(error) => {
                    tracing::warn!(scope_id = %scope.id, %error, "Checkpoint capture failed");
                    Err("error")
                }
            }
        } else {
            let input = CaptureInput {
                cwd: cwd.clone(),
                checkpoint_ref: checkpoint_ref.clone(),
                previous_checkpoint_ref: (shot.ordinal > 0).then(|| previous_ref.clone()),
                exclude_paths: shot.exclude_paths.clone(),
            };
            match self.capture_folder(input, false).await {
                Ok(range) => Ok(Some(range)),
                Err(Some(VcsError::Unsupported { .. })) => Err("missing"),
                Err(error) => {
                    tracing::warn!(scope_id = %scope.id, error = ?error, "Checkpoint capture failed");
                    Err("error")
                }
            }
        };
        let range = match range {
            Ok(range) => range,
            Err(status) => return Ok((checkpoint(status, Vec::new())?, false)),
        };
        let previous_exists = match &range {
            Some(range) => range.is_some(),
            None => self
                .inner
                .checkpoints
                .has_ref(&cwd, &previous_ref)
                .await
                .unwrap_or_else(|error| {
                    tracing::warn!(scope_id = %scope.id, %error, "Previous checkpoint lookup failed");
                    false
                }),
        };
        let range = range.flatten();
        let unchanged = range.as_ref().is_some_and(|range| range.unchanged);
        let files = if !previous_exists || unchanged {
            Some(Vec::new())
        } else {
            self.changed_files(cwd, previous_ref, checkpoint_ref, range, shot.exclude_paths)
                .await
        };
        let failed = files.is_none();
        Ok((checkpoint("ready", files.unwrap_or_default())?, failed))
    }

    /// The files the turn changed, leaving out what a pull or checkout brought in.
    async fn changed_files(
        &self,
        cwd: PathBuf,
        from_checkpoint_ref: String,
        to_checkpoint_ref: String,
        range: Option<CheckpointRange>,
        exclude_paths: Vec<String>,
    ) -> Option<Vec<Value>> {
        let diff = self
            .inner
            .checkpoints
            .diff(&DiffInput {
                cwd: cwd.clone(),
                from_checkpoint_ref: from_checkpoint_ref.clone(),
                to_checkpoint_ref: to_checkpoint_ref.clone(),
                format: DiffFormat::Numstat,
                exclude_paths,
                range: range.clone(),
                ..DiffInput::default()
            })
            .await;
        let diff = match diff {
            Ok(diff) => diff,
            Err(error) => {
                tracing::warn!(%error, "Checkpoint diff summary failed");
                return None;
            }
        };
        let authored = self
            .inner
            .checkpoints
            .authored_paths(&AuthoredPathsInput {
                cwd,
                from_checkpoint_ref,
                to_checkpoint_ref,
                range,
            })
            .await
            .unwrap_or_else(|error| {
                tracing::warn!(%error, "Checkpoint authored paths failed");
                None
            });
        Some(
            parse_numstat(&diff)
                .into_iter()
                .filter(|file| !is_git_import(file, authored.as_ref()))
                .map(|file| {
                    json!({
                        "path": file.path,
                        "kind": "modified",
                        "additions": file.additions,
                        "deletions": file.deletions,
                    })
                })
                .collect(),
        )
    }

    /// `None` when the turn left the repository as it was.
    async fn shoot_repository(
        &self,
        context: Arc<Context>,
        prepared: OrchestrationV2CheckpointScope,
        captured_at: DateTimeUtc,
        exclude_paths: Vec<String>,
        enabled: bool,
    ) -> Result<Option<RepositoryCapture>, Error> {
        let recorded = context
            .recorded
            .iter()
            .find(|scope| scope.id == prepared.id);
        // A recorded scope keeps the run that first used it; only a renamed folder rewrites it.
        let changed = recorded.is_none_or(|recorded| {
            recorded.cwd != prepared.cwd || recorded.label != prepared.label
        });
        let target = match recorded {
            None => prepared,
            Some(recorded) if changed => OrchestrationV2CheckpointScope {
                run_id: recorded.run_id.clone(),
                node_id: recorded.node_id.clone(),
                created_at: recorded.created_at,
                ..prepared
            },
            Some(recorded) => recorded.clone(),
        };
        let folders = &self.inner.folders;
        let run = &context.run;
        let ordinal = run.ordinal;
        if !enabled {
            // Only a row: without it, a snapshot of a later turn would pass for the state before
            // this one.
            let checkpoint = self.checkpoint(
                &target,
                &context.root_node.id,
                Some(&run.id),
                ordinal,
                None,
                "missing",
                Vec::new(),
                captured_at,
            )?;
            folders.forget_repository(&target.id);
            return Ok(Some(RepositoryCapture {
                scope: changed.then_some(target),
                baseline: None,
                checkpoint,
            }));
        }
        let baseline_ordinal = ordinal.saturating_sub(1);
        let captures_before = folders.captures(&target.cwd);
        let cwd = PathBuf::from(&target.cwd);
        let lock = folders.lock(&target.cwd).await;
        let checkpoints = &self.inner.checkpoints;
        let clean_head = checkpoints.resolve_clean_head(&cwd).await.unwrap_or(None);
        let known = folders
            .known(&target.id)
            .filter(|state| state.ordinal == baseline_ordinal);
        let clean_at_start = known.as_ref().and_then(|state| state.clean_head.clone());
        let mut unchanged = clean_head.is_some() && clean_at_start == clean_head;
        let baseline_ref = ordinal_ref(&target.id, baseline_ordinal);
        // Uncommitted work the turn left alone is the baseline's snapshot again, so its ref is
        // copied instead of staging every file.
        if !unchanged && clean_head.is_none() && clean_at_start.is_none() {
            unchanged = checkpoints
                .copy_ref_if_unchanged(
                    &cwd,
                    &baseline_ref,
                    &ordinal_ref(&target.id, ordinal),
                    &exclude_paths,
                )
                .await
                .unwrap_or(false);
        }
        if !unchanged
            && !checkpoints
                .has_ref(&cwd, &baseline_ref)
                .await
                .unwrap_or(false)
        {
            match (&known, &clean_at_start) {
                // The turn started on a clean folder; its snapshot was left until needed.
                (Some(state), Some(head)) => {
                    if let Err(error) = checkpoints
                        .capture_head(&cwd, &baseline_ref, head, Some(state.seen_at))
                        .await
                    {
                        tracing::debug!(%error, "Could not write a clean repository's baseline");
                    }
                }
                // How it started is unknown and nothing is uncommitted: nothing to show.
                _ => unchanged = clean_head.is_some(),
            }
        }
        drop(lock);
        if unchanged {
            self.note_repository(&target.id, ordinal, clean_head);
            return Ok(None);
        }
        let baseline = if context.with_baseline.contains(&target.id) {
            None
        } else {
            Some(
                self.baseline_record(
                    &target,
                    baseline_ordinal,
                    &context.root_node.id,
                    run.requested_at,
                    false,
                )
                .await?,
            )
        };
        let (checkpoint, summary_failed) = self
            .shoot(Shot {
                scope: &target,
                run_id: &run.id,
                node_id: &context.root_node.id,
                ordinal,
                app_run_ordinal: None,
                captured_at,
                force_missing: false,
                exclude_paths,
                captures_before: Some(captures_before),
                clean_head: clean_head.clone(),
            })
            .await?;
        let ready = status_of(&checkpoint.status) == "ready";
        if ready {
            self.note_repository(&target.id, ordinal, clean_head);
        } else {
            folders.forget_repository(&target.id);
        }
        // A pull or a commit of what was already there moves the snapshot and lists no file.
        let nothing = ready
            && !summary_failed
            && checkpoint.files.is_empty()
            && baseline
                .as_ref()
                .is_none_or(|baseline| status_of(&baseline.status) == "ready");
        Ok((!nothing).then(|| RepositoryCapture {
            scope: changed.then_some(target),
            baseline,
            checkpoint,
        }))
    }

    async fn capture_context(
        &self,
        thread_id: &ThreadId,
        run_id: &RunId,
        scope_id: &CheckpointScopeId,
    ) -> Result<Option<Context>, Failure> {
        let id = thread_id.clone();
        let run_id = run_id.clone();
        let scope_id = scope_id.clone();
        let ids = Arc::clone(&self.inner.env.ids);
        let incomplete = || {
            Failure::Execution(
                "The persisted checkpoint capture target is incomplete or was discarded."
                    .to_owned(),
            )
        };
        let context = self
            .inner
            .env
            .store
            .read(move |conn| {
                let Some(thread) = reads::thread(conn, &id)? else {
                    return Err(Error::ThreadNotFound { thread_id: id });
                };
                let run = reads::run(conn, &run_id)?.filter(|run| run.thread_id == id);
                let Some(run) = run else {
                    return Ok(None);
                };
                let status = status_of(&run.status);
                // A checkpoint on a settled run proves this effect already ran; a rewound run
                // keeps the restored folder.
                if (run.checkpoint_id.is_some() && is_settled(&status)) || status == "rolled_back" {
                    return Ok(Some(None));
                }
                if status != "waiting" && !is_settled(&status) {
                    return Ok(None);
                }
                let root_node = match &run.root_node_id {
                    Some(node_id) => reads::node(conn, node_id)?,
                    None => None,
                };
                let scopes = reads::checkpoint_scopes(conn, &id)?;
                let scope = scopes.iter().find(|scope| scope.id == scope_id).cloned();
                let provider_thread = match &run.provider_thread_id {
                    Some(provider_thread) => reads::provider_thread(conn, provider_thread)?,
                    None => None,
                };
                let (Some(root_node), Some(scope), Some(provider_thread)) =
                    (root_node, scope, provider_thread)
                else {
                    return Ok(None);
                };
                if root_node.checkpoint_scope_id.as_ref() != Some(&scope.id) {
                    return Ok(None);
                }
                let preserved_at = |scope_id: &CheckpointScopeId, ordinal: u64| {
                    let checkpoint = ids.allocate(IdRequest::Checkpoint {
                        checkpoint_scope_id: scope_id,
                        name: &ordinal.to_string(),
                    });
                    Ok::<_, Error>(
                        reads::checkpoint(conn, &record(Value::from(checkpoint))?)?.is_some_and(
                            |checkpoint| {
                                status_of(&checkpoint.status) == "ready"
                                    || (checkpoint.run_id.is_some()
                                        && status_of(&checkpoint.status) != "stale")
                            },
                        ),
                    )
                };
                let baseline = run.ordinal.saturating_sub(1);
                let mut preserved = HashSet::new();
                for ordinal in [0, baseline] {
                    if preserved_at(&scope.id, ordinal)? {
                        preserved.insert(ordinal);
                    }
                }
                let recorded: Vec<_> = scopes
                    .into_iter()
                    .filter(|scope| status_of(&scope.kind) == "manual")
                    .collect();
                let mut with_baseline = HashSet::new();
                for repository in &recorded {
                    if preserved_at(&repository.id, baseline)? {
                        with_baseline.insert(repository.id.clone());
                    }
                }
                Ok(Some(Some(Context {
                    thread,
                    run,
                    root_node,
                    scope,
                    provider_thread,
                    recorded,
                    preserved,
                    with_baseline,
                })))
            })
            .await?;
        context.ok_or_else(incomplete)
    }

    /// The effect `checkpoint.capture`.
    pub(super) async fn capture_checkpoint(
        &self,
        thread_id: &ThreadId,
        run_id: &RunId,
        scope_id: &CheckpointScopeId,
    ) -> Result<(), Failure> {
        let Some(context) = self.capture_context(thread_id, run_id, scope_id).await? else {
            return Ok(());
        };
        let context = Arc::new(context);
        let captured_at = self.inner.env.clock.now();
        let side_chat = serde_json::to_value(&context.thread.lineage)
            .is_ok_and(|lineage| lineage["sideChat"] == true);
        let enabled = self.inner.host.takes_checkpoints();
        // Also without checkpoints: the Git status of each is read again after the turn.
        let repositories = if side_chat {
            Vec::new()
        } else {
            self.repository_scopes(&context.scope, &context.thread)
                .await?
                .unwrap_or_default()
        };
        let mut all = vec![&context.scope];
        all.extend(&repositories);
        let mut nested = if repositories.is_empty() || !enabled {
            HashMap::new()
        } else {
            nested_paths(&all).await
        };
        let root_paths = nested.remove(&context.scope.id).unwrap_or_default();
        let run = &context.run;
        let baseline_ordinal = run.ordinal.saturating_sub(1);
        let root = async {
            let captures_before = self.inner.folders.captures(&context.scope.cwd);
            let materialize = |ordinal: u64| {
                self.baseline_record(
                    &context.scope,
                    ordinal,
                    &context.root_node.id,
                    run.requested_at,
                    side_chat || !enabled,
                )
            };
            let thread_start = if baseline_ordinal == 0 || context.preserved.contains(&0) {
                None
            } else {
                Some(materialize(0).await?)
            };
            let baseline = if context.preserved.contains(&baseline_ordinal) {
                None
            } else {
                Some(materialize(baseline_ordinal).await?)
            };
            let (checkpoint, _) = self
                .shoot(Shot {
                    scope: &context.scope,
                    run_id: &run.id,
                    node_id: &context.root_node.id,
                    ordinal: run.ordinal,
                    app_run_ordinal: Some(run.ordinal),
                    captured_at,
                    force_missing: side_chat || !enabled,
                    exclude_paths: root_paths,
                    captures_before: Some(captures_before),
                    clean_head: None,
                })
                .await?;
            Ok::<_, Error>((thread_start, baseline, checkpoint))
        };
        let others = async {
            let slots = Arc::new(Semaphore::new(REPOSITORY_CONCURRENCY));
            let mut tasks = JoinSet::new();
            // Files only ever go back in a worktree. Elsewhere, where a folder can hold dozens of
            // repositories, their rows would be of no use without a snapshot.
            let shown = enabled || context.thread.worktree_path.is_some();
            let recorded = repositories.iter().filter(|_| shown).cloned();
            for (index, repository) in recorded.enumerate() {
                let excluded = nested.remove(&repository.id).unwrap_or_default();
                let effects = self.clone();
                let context = Arc::clone(&context);
                let slots = Arc::clone(&slots);
                tasks.spawn(async move {
                    let _slot = slots.acquire_owned().await.ok();
                    let captured = effects
                        .shoot_repository(context, repository, captured_at, excluded, enabled)
                        .await;
                    (index, captured)
                });
            }
            let mut captured = BTreeMap::new();
            while let Some(done) = tasks.join_next().await {
                let (index, capture) = done.map_err(|error| {
                    Failure::Execution(format!("Checkpoint capture stopped: {error}"))
                })?;
                if let Some(capture) = capture? {
                    captured.insert(index, capture);
                }
            }
            Ok::<_, Failure>(captured)
        };
        let (root, others) = tokio::join!(root, others);
        let (thread_start, baseline, checkpoint) = root?;
        self.commit_capture(
            &context,
            thread_start,
            baseline,
            checkpoint,
            others?.into_values().collect(),
            captured_at,
        )
        .await?;
        self.after_turn(&context.scope.cwd, &repositories).await;
        Ok(())
    }

    /// Git status and pull requests of the folders the turn worked in may have changed.
    async fn after_turn(&self, cwd: &str, repositories: &[OrchestrationV2CheckpointScope]) {
        let mut cwds = vec![cwd.to_owned()];
        cwds.extend(repositories.iter().map(|scope| scope.cwd.clone()));
        self.inner.host.workspace_changed(cwds).await;
    }

    /// Stores the checkpoints, settling a run that a late Stop or an old server left open. Stop
    /// and deletion may commit while git captures, so the run is read again in the same
    /// transaction.
    async fn commit_capture(
        &self,
        context: &Arc<Context>,
        thread_start: Option<OrchestrationV2Checkpoint>,
        baseline: Option<OrchestrationV2Checkpoint>,
        checkpoint: OrchestrationV2Checkpoint,
        repositories: Vec<RepositoryCapture>,
        captured_at: DateTimeUtc,
    ) -> Result<(), Error> {
        let context = Arc::clone(context);
        let ids = Arc::clone(&self.inner.env.ids);
        self.inner.sessions.barrier(&context.thread.id).await;
        self.inner
            .env
            .store
            .transact(move |tx| {
                let run = &context.run;
                let thread_id = &run.thread_id;
                let Some(current) = reads::run(tx.conn(), &run.id)? else {
                    return Ok(());
                };
                if current.active_attempt_id != run.active_attempt_id {
                    return Ok(());
                }
                let status = status_of(&current.status);
                let waiting = status == "waiting";
                if !waiting && !is_settled(&status) {
                    return Ok(());
                }
                // A Stop accepted after the provider's turn ended stored only its request.
                let stop = if waiting || status == "completed" {
                    let result = ids::run_signal_turn_item(&run.id, "interrupt-result");
                    let request = ids::run_signal_turn_item(&run.id, "interrupt-request");
                    match reads::turn_item(tx.conn(), &result)? {
                        Some(_) => None,
                        None => reads::turn_item(tx.conn(), &request)?,
                    }
                } else {
                    None
                };
                let stop = stop
                    .filter(|item| matches!(item, OrchestrationV2TurnItem::RunInterruptRequest(_)));
                let settled = if stop.is_none() {
                    "completed"
                } else {
                    "interrupted"
                };
                let settles = waiting || stop.is_some();
                let driver = context.provider_thread.driver.clone();
                let instance = run.provider_instance_id.clone();
                let meta = |run_id: Option<&RunId>, node_id: &NodeId, with_driver: bool| {
                    let id = ids.allocate(IdRequest::Event);
                    let mut meta =
                        EventMeta::new(record(Value::from(id))?, thread_id.clone(), captured_at);
                    meta.run_id = run_id.cloned();
                    meta.node_id = Some(node_id.clone());
                    meta.driver = with_driver.then(|| driver.clone());
                    meta.provider_instance_id = Some(instance.clone());
                    Ok::<_, Error>(meta)
                };
                let captured = |checkpoint: &OrchestrationV2Checkpoint| {
                    Ok::<DomainEvent, Error>(
                        meta(checkpoint.run_id.as_ref(), &checkpoint.node_id, true)?
                            .event(EventBody::CheckpointCaptured(Box::new(checkpoint.clone()))),
                    )
                };
                let root = &context.root_node;
                let mut events = Vec::new();
                for repository in &repositories {
                    if let Some(scope) = &repository.scope {
                        events.push(
                            meta(Some(&run.id), &root.id, false)?
                                .event(EventBody::CheckpointScopeCreated(Box::new(scope.clone()))),
                        );
                    }
                    if let Some(baseline) = &repository.baseline {
                        events.push(captured(baseline)?);
                    }
                    events.push(captured(&repository.checkpoint)?);
                }
                // Root records come last: a client that takes the latest ordinal-0 baseline
                // gets the thread's.
                for baseline in thread_start.iter().chain(&baseline) {
                    events.push(captured(baseline)?);
                }
                events.push(
                    meta(Some(&run.id), &root.id, true)?
                        .event(EventBody::CheckpointCaptured(Box::new(checkpoint.clone()))),
                );
                let item: OrchestrationV2TurnItem = record(json!({
                    "id": ids::turn_item_from_provider_item(
                        &context.provider_thread.driver,
                        &format!("checkpoint:{}", checkpoint.id),
                    ),
                    "threadId": thread_id,
                    "runId": run.id,
                    "nodeId": root.id,
                    "providerThreadId": context.provider_thread.id,
                    "providerTurnId": root.provider_turn_id,
                    "nativeItemRef": null,
                    "parentItemId": null,
                    "ordinal": run.ordinal * 100 + 99,
                    "status": "completed",
                    "title": null,
                    "startedAt": captured_at,
                    "completedAt": captured_at,
                    "updatedAt": captured_at,
                    "type": "checkpoint",
                    "checkpointId": checkpoint.id,
                    "scopeId": checkpoint.scope_id,
                    "files": checkpoint.files,
                }))?;
                events.push(
                    meta(Some(&run.id), &root.id, true)?
                        .event(EventBody::TurnItemUpdated(Box::new(item))),
                );
                if let Some(OrchestrationV2TurnItem::RunInterruptRequest(request)) = &stop {
                    let result: OrchestrationV2TurnItem = record(json!({
                        "id": ids::run_signal_turn_item(&run.id, "interrupt-result"),
                        "threadId": thread_id,
                        "runId": run.id,
                        "nodeId": root.id,
                        "providerThreadId": context.provider_thread.id,
                        "providerTurnId": root.provider_turn_id,
                        "nativeItemRef": null,
                        "parentItemId": ids::run_signal_turn_item(&run.id, "interrupt-request"),
                        "ordinal": run.ordinal * 100 + 98,
                        "status": "interrupted",
                        "title": "Interrupted",
                        "startedAt": captured_at,
                        "completedAt": captured_at,
                        "updatedAt": captured_at,
                        "type": "run_interrupt_result",
                        "message": request.message,
                    }))?;
                    events.push(
                        meta(Some(&run.id), &root.id, false)?
                            .event(EventBody::TurnItemUpdated(Box::new(result))),
                    );
                }
                let mut updated = current.clone();
                updated.checkpoint_id = Some(checkpoint.id.clone());
                if settles {
                    updated.status = record(Value::from(settled))?;
                    updated.completed_at = Some(captured_at);
                }
                events.push(
                    meta(Some(&run.id), &root.id, false)?
                        .event(EventBody::RunUpdated(Box::new(updated))),
                );
                if settles {
                    let mut node = root.clone();
                    node.status = record(Value::from(settled))?;
                    node.completed_at = Some(captured_at);
                    node.checkpoint_scope_id = Some(context.scope.id.clone());
                    events.push(
                        meta(Some(&run.id), &root.id, false)?
                            .event(EventBody::NodeUpdated(Box::new(node))),
                    );
                }
                let command_id: CommandId = record(Value::from(format!(
                    "command:effect:checkpoint.capture:{}",
                    run.id
                )))?;
                tx.commit(Commit {
                    command_id,
                    thread_id: thread_id.clone(),
                    command_type: "checkpoint.capture".to_owned(),
                    accepted_at: captured_at,
                    plan: Plan {
                        events,
                        ..Plan::default()
                    },
                })?;
                Ok(())
            })
            .await
    }
}
