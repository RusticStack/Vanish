//! Listing branches: a cached snapshot per repository, shared by its worktrees, with the current
//! checkout read on every call.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime};

use serde::{Deserialize, Serialize};
use tokio_util::sync::CancellationToken;
use unicode_normalization::UnicodeNormalization;

use crate::collate::locale_compare;
use crate::driver::{
    Cmd, DriverError, GitDriver, RepositoryPaths, Result, blocking, is_match, pattern, same_path,
    trim_ascii,
};
use crate::error::GitCommandError;
use crate::paths;
use crate::worktree::read_operation_branch;

const DEFAULT_LIMIT: usize = 100;
const SNAPSHOT_MAX_OUTPUT_BYTES: usize = 16 * 1024 * 1024;
const SNAPSHOT_CAPACITY: usize = 64;
const SNAPSHOT_TTL: Duration = Duration::from_secs(2 * 60);
const REFRESH_COALESCE_TTL: Duration = Duration::from_secs(5);
const REFRESH_FAILURE_COOLDOWN: Duration = Duration::from_secs(30);

/// A branch or remote-tracking branch.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VcsRef {
    pub name: String,
    pub is_remote: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upstream_ref: Option<String>,
    pub current: bool,
    pub is_default: bool,
    /// The checkout that has the branch, or is rebasing or bisecting it.
    pub worktree_path: Option<String>,
}

/// Which branches a listing holds.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RefKind {
    #[default]
    All,
    Local,
    Remote,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ListRefsInput {
    pub cwd: PathBuf,
    #[serde(default)]
    pub query: Option<String>,
    #[serde(default)]
    pub cursor: Option<usize>,
    /// Also lists remote branches that a local branch already stands for.
    #[serde(default)]
    pub include_matching_remote_refs: bool,
    #[serde(default)]
    pub ref_kind: Option<RefKind>,
    #[serde(default)]
    pub refresh: bool,
    #[serde(default)]
    pub limit: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ListRefsResult {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub is_at_repository_root: Option<bool>,
    pub refs: Vec<VcsRef>,
    pub is_repo: bool,
    pub has_primary_remote: bool,
    pub next_cursor: Option<usize>,
    pub total_count: usize,
}

/// A remote-tracking ref split at its remote's name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteRef {
    pub remote_ref: String,
    pub remote_name: String,
    pub branch_name: String,
}

/// The remote names in `git remote` output, in Git's order.
#[must_use]
pub fn parse_remote_names_in_git_order(stdout: &str) -> Vec<String> {
    stdout
        .split('\n')
        .map(trim_ascii)
        .filter(|name| !name.is_empty())
        .map(str::to_owned)
        .collect()
}

/// The remote names, longest first, so that a remote named like a prefix of another loses.
#[must_use]
pub fn parse_remote_names(stdout: &str) -> Vec<String> {
    let mut names = parse_remote_names_in_git_order(stdout);
    names.sort_by_key(|name| std::cmp::Reverse(crate::driver::utf16_len(name)));
    names
}

/// Splits `<remote>/<branch>` at the first remote that matches.
#[must_use]
pub fn parse_remote_ref<S: AsRef<str>>(name: &str, remote_names: &[S]) -> Option<RemoteRef> {
    let remote_ref = trim_ascii(name);
    let (remote_name, branch_name) = remote_names.iter().find_map(|remote| {
        let branch = remote_ref
            .strip_prefix(remote.as_ref())?
            .strip_prefix('/')?;
        Some((remote.as_ref(), branch))
    })?;
    (!branch_name.is_empty()).then(|| RemoteRef {
        remote_ref: remote_ref.to_owned(),
        remote_name: remote_name.to_owned(),
        branch_name: branch_name.to_owned(),
    })
}

/// The branch a full head ref names. `--short` prints `heads/<name>` when a tag shares the name,
/// so branch reads take the full ref.
#[must_use]
pub fn branch_name_from_head_ref(value: &str) -> Option<String> {
    trim_ascii(value)
        .strip_prefix("refs/heads/")
        .filter(|name| !name.is_empty())
        .map(str::to_owned)
}

/// Matches names holding `query`, ignoring case and whether accents are composed.
fn ref_search_matcher(query: &str) -> impl Fn(&str) -> bool {
    // Lowercasing a query that ends in Σ gives a final ς, while a longer name keeps σ.
    fn fold(value: &str) -> String {
        value.to_lowercase().replace('ς', "σ")
    }
    let literal = fold(query);
    // Decomposing reorders marks and can split a literal match, so both comparisons count.
    let decomposed = fold(&query.nfd().collect::<String>());
    move |name| {
        if name.is_ascii() {
            let lower = name.to_ascii_lowercase();
            [&literal, &decomposed]
                .iter()
                .any(|fold| fold.is_ascii() && lower.contains(fold.as_str()))
        } else {
            fold(name).contains(&literal)
                || fold(&name.nfd().collect::<String>()).contains(&decomposed)
        }
    }
}

/// Every branch of one repository at one moment.
#[derive(Debug)]
pub(crate) struct RefsSnapshot {
    default_branch: Option<String>,
    selected: Option<String>,
    locals: Vec<VcsRef>,
    remotes: Vec<VcsRef>,
    local_names: HashSet<String>,
    has_primary_remote: bool,
    worktree_stamp: Option<String>,
}

#[derive(Debug, Default)]
struct SlotState {
    /// Bumped by every invalidation; a load started before one is not used.
    generation: u64,
    /// The repository's refs generation the snapshot belongs to.
    refs: u64,
    config: Option<(SystemTime, u64)>,
    /// Whether anything has asked for this repository's refs.
    seen: bool,
    snapshot: Option<(Arc<RefsSnapshot>, Instant)>,
    refreshed: Option<Instant>,
    refresh_failure: Option<(GitCommandError, Instant)>,
}

#[derive(Debug, Default)]
struct Slot {
    state: Mutex<SlotState>,
    /// Concurrent lists share one read.
    load: tokio::sync::Mutex<()>,
}

impl Slot {
    fn state(&self) -> std::sync::MutexGuard<'_, SlotState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn invalidate(&self) {
        let mut state = self.state();
        *state = SlotState {
            generation: state.generation + 1,
            refs: state.refs,
            config: state.config,
            seen: true,
            ..SlotState::default()
        };
    }
}

#[derive(Debug, Default)]
pub(crate) struct SnapshotCache {
    /// The second value orders eviction by last use.
    slots: Mutex<HashMap<PathBuf, (Arc<Slot>, u64)>>,
    sequence: std::sync::atomic::AtomicU64,
}

impl SnapshotCache {
    fn next(&self) -> u64 {
        self.sequence
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    }

    fn slot(&self, common_dir: &Path) -> Arc<Slot> {
        let used = self.next();
        let mut slots = self.slots.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((slot, last)) = slots.get_mut(common_dir) {
            *last = used;
            return Arc::clone(slot);
        }
        if slots.len() >= SNAPSHOT_CAPACITY
            && let Some(oldest) = slots
                .iter()
                .min_by_key(|(_, (_, last))| *last)
                .map(|(key, _)| key.clone())
        {
            slots.remove(&oldest);
        }
        let slot = Arc::new(Slot::default());
        slots.insert(common_dir.to_path_buf(), (Arc::clone(&slot), used));
        slot
    }

    fn invalidate(&self, common_dir: &Path) {
        self.slot(common_dir).invalidate();
    }
}

impl GitDriver {
    /// One page of branches: the current one, then defaults, then the rest, most recent first.
    ///
    /// # Errors
    /// If git cannot list the refs. A missing directory or one outside a repository is no error.
    pub async fn list_refs(
        &self,
        input: &ListRefsInput,
        cancel: &CancellationToken,
    ) -> Result<ListRefsResult> {
        let cwd = input.cwd.as_path();
        let Some(repository) = self
            .checkout_repository_paths(cwd, input.refresh, cancel)
            .await?
        else {
            return Ok(ListRefsResult {
                is_at_repository_root: None,
                refs: Vec::new(),
                is_repo: false,
                has_primary_remote: false,
                next_cursor: None,
                total_count: 0,
            });
        };
        // Both caches outlive a checkout made outside the server, so this checkout's branch is
        // read on every call and replaces whatever the cached snapshot claims for it.
        let (snapshot, current) = tokio::join!(
            self.refs_snapshot(&repository.common_dir, input.refresh, cancel),
            self.live_current_branch(
                "GitVcsDriver.listRefs.currentBranch",
                cwd,
                &repository,
                cancel
            ),
        );
        let snapshot = snapshot?;
        let current = current.unwrap_or(None);
        let root = repository.worktree_root.as_deref();
        let root_text = root.map(|root| root.to_string_lossy().into_owned());

        // The snapshot misses a branch created outside the server until it refreshes. An unborn
        // HEAD names a branch with no ref yet, so the ref must exist before it is listed.
        let mut extra = Vec::new();
        if let Some(name) = &current
            && !snapshot.local_names.contains(name)
            && self.branch_exists(cwd, name, cancel).await.unwrap_or(false)
        {
            extra.push(VcsRef {
                name: name.clone(),
                is_remote: false,
                remote_name: None,
                upstream_ref: None,
                current: true,
                is_default: snapshot.default_branch.as_ref() == Some(name),
                worktree_path: root_text.clone(),
            });
        }
        // A refresh coalesces into a snapshot that still misses a branch created outside the
        // server without a checkout, so a refreshed query reads its exact name from Git.
        if input.refresh
            && let Some(name) = &input.query
            && current.as_ref() != Some(name)
            && !snapshot.local_names.contains(name)
            && self.branch_exists(cwd, name, cancel).await.unwrap_or(false)
        {
            extra.push(VcsRef {
                name: name.clone(),
                is_remote: false,
                remote_name: None,
                upstream_ref: None,
                current: false,
                is_default: snapshot.default_branch.as_ref() == Some(name),
                worktree_path: None,
            });
        }
        // A detached checkout still holds the branch it is rebasing or bisecting.
        let operation_branch = match root {
            Some(root) if current.is_none() => {
                let root = root.to_path_buf();
                blocking(move || read_operation_branch(&root)).await?
            }
            _ => None,
        };

        // Local branches as this checkout sees them: current, default, other.
        let extra_count = extra.len();
        let snapshot_locals = snapshot.locals.iter().map(|item| {
            let is_current = current.as_ref() == Some(&item.name);
            let worktree_path = match &root_text {
                None => item.worktree_path.clone(),
                Some(root) if is_current || operation_branch.as_ref() == Some(&item.name) => {
                    Some(root.clone())
                }
                Some(root) if item.worktree_path.as_ref() == Some(root) => None,
                Some(_) => item.worktree_path.clone(),
            };
            VcsRef {
                worktree_path,
                current: is_current,
                ..item.clone()
            }
        });
        let locals: Vec<VcsRef> = extra.into_iter().chain(snapshot_locals).collect();
        let tier = |item: &VcsRef| {
            if item.current {
                0
            } else if item.is_default {
                1
            } else {
                2
            }
        };
        let local_tier = |wanted| locals.iter().filter(move |item| tier(item) == wanted);

        let kind = input.ref_kind.unwrap_or_default();
        let mut default_remotes = Vec::new();
        let mut other_remotes = Vec::new();
        if kind != RefKind::Local {
            // A mixed list follows checkout's precedence for ambiguous short names and hides
            // exact local collisions; a remote-only list hides matching primary branches.
            let primary = snapshot.selected.as_deref().unwrap_or("origin");
            let extra_names: HashSet<&str> = locals[..extra_count]
                .iter()
                .map(|item| item.name.as_str())
                .collect();
            let is_local =
                |name: &str| snapshot.local_names.contains(name) || extra_names.contains(name);
            for item in &snapshot.remotes {
                let hidden = !input.include_matching_remote_refs
                    && ((kind != RefKind::Remote && is_local(&item.name))
                        || (item.remote_name.as_deref() == Some(primary)
                            && item
                                .name
                                .strip_prefix(primary)
                                .and_then(|s| s.strip_prefix('/'))
                                .is_some_and(is_local)));
                if !hidden {
                    if item.is_default {
                        default_remotes.push(item);
                    } else {
                        other_remotes.push(item);
                    }
                }
            }
        }

        let segments: Vec<&VcsRef> = match kind {
            RefKind::Local => local_tier(0)
                .chain(local_tier(1))
                .chain(local_tier(2))
                .collect(),
            RefKind::Remote => default_remotes.into_iter().chain(other_remotes).collect(),
            RefKind::All => local_tier(0)
                .chain(local_tier(1))
                .chain(default_remotes)
                .chain(local_tier(2))
                .chain(other_remotes)
                .collect(),
        };

        let cursor = input.cursor.unwrap_or(0);
        let limit = input.limit.unwrap_or(DEFAULT_LIMIT);
        let matcher = input
            .query
            .as_deref()
            .filter(|query| !query.is_empty())
            .map(ref_search_matcher);
        let mut total_count = 0;
        let mut refs = Vec::new();
        for item in segments {
            if matcher.as_ref().is_some_and(|matches| !matches(&item.name)) {
                continue;
            }
            if total_count >= cursor && total_count < cursor.saturating_add(limit) {
                refs.push(item.clone());
            }
            total_count += 1;
        }
        let next = cursor.saturating_add(refs.len());
        Ok(ListRefsResult {
            is_at_repository_root: repository.is_at_repository_root,
            refs,
            is_repo: true,
            has_primary_remote: snapshot.has_primary_remote,
            next_cursor: (next < total_count).then_some(next),
            total_count,
        })
    }

    async fn refs_snapshot(
        &self,
        common_dir: &Path,
        refresh: bool,
        cancel: &CancellationToken,
    ) -> Result<Arc<RefsSnapshot>> {
        loop {
            let slot = self.shared.snapshots.slot(common_dir);
            let known = self.refs_generations.current(common_dir);
            // A command-line edit in any linked checkout changes the shared config.
            // Check on demand only, without starting Git for every search keystroke.
            let config = crate::homes::config_stamp(common_dir).await;
            let moved = {
                let mut state = slot.state();
                let previous = std::mem::replace(&mut state.refs, known);
                let old = std::mem::replace(&mut state.config, config);
                previous != 0 && (previous != known || old != config)
            };
            // Status saw the refs move since this snapshot was read.
            if moved {
                slot.invalidate();
            }
            let (generation, refresh, refreshed_before) = {
                let mut state = slot.state();
                let refresh = refresh || !state.seen;
                state.seen = true;
                if refresh
                    && let Some((error, at)) = &state.refresh_failure
                    && at.elapsed() < REFRESH_FAILURE_COOLDOWN
                {
                    return Err(error.clone().into());
                }
                if !refresh
                    && let Some((snapshot, at)) = &state.snapshot
                    && at.elapsed() < SNAPSHOT_TTL
                {
                    return Ok(Arc::clone(snapshot));
                }
                (state.generation, refresh, state.refreshed)
            };
            let guard = tokio::select! {
                () = cancel.cancelled() => return Err(DriverError::Cancelled),
                guard = slot.load.lock() => guard,
            };
            // Another caller may have loaded while this one waited.
            let shared = {
                let state = slot.state();
                if state.generation != generation {
                    continue;
                }
                state
                    .snapshot
                    .as_ref()
                    .filter(|(_, at)| {
                        if refresh {
                            state.refreshed.is_some_and(|done| {
                                Some(done) != refreshed_before
                                    || done.elapsed() < REFRESH_COALESCE_TTL
                            })
                        } else {
                            at.elapsed() < SNAPSHOT_TTL
                        }
                    })
                    .map(|(snapshot, _)| Arc::clone(snapshot))
            };
            if let Some(snapshot) = shared {
                if !refresh {
                    return Ok(snapshot);
                }
                // A joined load may have read occupancy before this refresh was requested.
                let worktrees = self.worktree_branch_paths(common_dir, cancel).await;
                if slot.state().generation != generation {
                    continue;
                }
                match worktrees {
                    Ok(Some(worktrees))
                        if snapshot.worktree_stamp.as_ref() != Some(&worktrees.stamp) =>
                    {
                        slot.invalidate();
                        continue;
                    }
                    _ => return Ok(snapshot),
                }
            }
            let loaded = self.load_refs_snapshot(common_dir, cancel).await;
            drop(guard);
            let mut state = slot.state();
            if state.generation != generation {
                continue;
            }
            return match loaded {
                Ok(snapshot) => {
                    let snapshot = Arc::new(snapshot);
                    let now = Instant::now();
                    state.snapshot = Some((Arc::clone(&snapshot), now));
                    state.refresh_failure = None;
                    if refresh {
                        state.refreshed = Some(now);
                    }
                    Ok(snapshot)
                }
                Err(error) => {
                    if refresh && let DriverError::Git(error) = &error {
                        state.refresh_failure = Some(((**error).clone(), Instant::now()));
                    }
                    Err(error)
                }
            };
        }
    }

    async fn load_refs_snapshot(
        &self,
        common_dir: &Path,
        cancel: &CancellationToken,
    ) -> Result<RefsSnapshot> {
        let cwd = repository_cwd(common_dir);
        let git_dir = |args: &[&str]| {
            let mut all = vec!["--git-dir".into(), common_dir.as_os_str().to_owned()];
            all.extend(args.iter().map(std::ffi::OsString::from));
            all
        };
        // Occupancy first, so a concurrent worktree addition changes the cached stamp.
        let worktrees = self.worktree_branch_paths(common_dir, cancel).await?;
        let listing = Cmd::new(
            "GitVcsDriver.listRefs.snapshotRefs",
            cwd,
            git_dir(&[
                "for-each-ref",
                "--format=%(refname)%09%(committerdate:unix)%09%(symref)%09%(upstream)",
                "refs/heads",
                "refs/remotes",
            ]),
        )
        .max_output(SNAPSHOT_MAX_OUTPUT_BYTES)
        .fallback("Git ref snapshot enumeration failed.");
        let remote_list = Cmd::new(
            "GitVcsDriver.listRefs.remoteNames",
            cwd,
            git_dir(&["remote"]),
        )
        .timeout(Duration::from_secs(5))
        .allow_failure();
        let (refs, remote_list, selected) = tokio::join!(
            self.exec(listing, cancel),
            self.exec(remote_list, cancel),
            crate::homes::primary_in(self.git(), cwd, common_dir, cancel)
        );
        let refs = refs?;
        let remote_list = remote_list?;
        let selected = selected?;
        let remote_stdout = if remote_list.exit_code == 0 {
            remote_list.stdout.as_str()
        } else {
            if !remote_list.stderr.trim().is_empty() {
                tracing::warn!(
                    common_dir = %common_dir.display(),
                    exit_code = remote_list.exit_code,
                    "remote name lookup failed; listing refs without remote names"
                );
            }
            ""
        };
        let in_git_order = parse_remote_names_in_git_order(remote_stdout);
        let remote_names = parse_remote_names(remote_stdout);

        // Like `rev-parse --verify`, for-each-ref resolves a symref chain and skips a dangling one.
        let preferred = selected.as_deref().unwrap_or("origin");
        let preferred_head = format!("refs/remotes/{preferred}/HEAD\t");
        let origin_default = refs.stdout.lines().find_map(|line| {
            let target = line.strip_prefix(&preferred_head)?.split('\t').nth(1)?;
            default_branch_from_head_ref(target, preferred)
        });
        // Without an origin, the first remote is primary.
        let fallback = in_git_order.first().filter(|_| {
            selected.is_none()
                && origin_default.is_none()
                && !in_git_order.iter().any(|n| n == "origin")
        });
        let default_branch = match fallback {
            None => origin_default,
            Some(remote) => {
                self.default_branch_name_in(cwd, remote, Some(common_dir), cancel)
                    .await?
            }
        };
        let default_remote = fallback.map_or(preferred, String::as_str);

        let mut locals = Vec::new();
        let mut remotes = Vec::new();
        for line in refs.stdout.split('\n') {
            let mut fields = line.split('\t');
            let full = fields.next().unwrap_or_default();
            let committed: i64 = fields.next().and_then(|at| at.parse().ok()).unwrap_or(0);
            let symref = fields.next().unwrap_or_default();
            let upstream = fields.next().filter(|upstream| !upstream.is_empty());
            if full.is_empty() || !symref.is_empty() {
                continue;
            }
            if let Some(name) = full.strip_prefix("refs/heads/") {
                let upstream_ref = upstream.map(|full| {
                    if let Some(primary) = &selected
                        && let Some(short) = full.strip_prefix("refs/remotes/")
                        && let Some(remote) = parse_remote_ref(short, &remote_names)
                    {
                        return format!("refs/remotes/{primary}/{}", remote.branch_name);
                    }
                    full.to_owned()
                });
                locals.push((
                    committed,
                    VcsRef {
                        name: name.to_owned(),
                        is_remote: false,
                        remote_name: None,
                        upstream_ref,
                        current: false,
                        is_default: default_branch.as_deref() == Some(name),
                        worktree_path: worktrees
                            .as_ref()
                            .and_then(|worktrees| worktrees.paths.get(name))
                            .map(|path| path.to_string_lossy().into_owned()),
                    },
                ));
            } else if let Some(name) = full.strip_prefix("refs/remotes/") {
                let parsed = parse_remote_ref(name, &remote_names);
                let is_default = default_branch.is_some()
                    && parsed.as_ref().is_some_and(|parsed| {
                        parsed.remote_name == default_remote
                            && Some(&parsed.branch_name) == default_branch.as_ref()
                    });
                remotes.push((
                    committed,
                    VcsRef {
                        name: name.to_owned(),
                        is_remote: true,
                        remote_name: parsed.map(|parsed| parsed.remote_name),
                        upstream_ref: None,
                        current: false,
                        is_default,
                        worktree_path: None,
                    },
                ));
            }
        }
        let by_recency = |mut list: Vec<(i64, VcsRef)>| -> Vec<VcsRef> {
            list.sort_by(|(left_at, left), (right_at, right)| {
                right_at
                    .cmp(left_at)
                    .then_with(|| locale_compare(&left.name, &right.name))
            });
            list.into_iter().map(|(_, item)| item).collect()
        };
        let locals = by_recency(locals);
        Ok(RefsSnapshot {
            default_branch,
            selected,
            local_names: locals.iter().map(|item| item.name.clone()).collect(),
            locals,
            remotes: by_recency(remotes),
            has_primary_remote: !remote_names.is_empty(),
            worktree_stamp: worktrees.map(|worktrees| worktrees.stamp),
        })
    }

    /// Whether `refs/heads/<name>` exists.
    pub(crate) async fn branch_exists(
        &self,
        cwd: &Path,
        name: &str,
        cancel: &CancellationToken,
    ) -> Result<bool> {
        let cmd = Cmd::new(
            "GitVcsDriver.branchExists",
            cwd,
            [
                "show-ref",
                "--verify",
                "--quiet",
                &format!("refs/heads/{name}"),
            ],
        )
        .timeout(Duration::from_secs(5));
        self.succeeds(cmd, cancel).await
    }

    /// The checked-out branch; `None` when detached or outside a repository.
    ///
    /// # Errors
    /// If git cannot run.
    pub async fn current_branch(
        &self,
        operation: &'static str,
        cwd: &Path,
        cancel: &CancellationToken,
    ) -> Result<Option<String>> {
        let cmd = Cmd::new(operation, cwd, ["symbolic-ref", "--quiet", "HEAD"])
            .timeout(Duration::from_secs(5))
            .allow_failure();
        let output = self.exec(cmd, cancel).await?;
        Ok((output.exit_code == 0)
            .then(|| branch_name_from_head_ref(&output.stdout))
            .flatten())
    }

    /// The current branch, from the checkout's metadata files when their layout is the ordinary
    /// one, and from git otherwise.
    async fn live_current_branch(
        &self,
        operation: &'static str,
        cwd: &Path,
        repository: &RepositoryPaths,
        cancel: &CancellationToken,
    ) -> Result<Option<String>> {
        let (cwd_owned, repository) = (cwd.to_path_buf(), repository.clone());
        match blocking(move || branch_from_metadata(&cwd_owned, &repository)).await? {
            Some(branch) => Ok(Some(branch)),
            None => self.current_branch(operation, cwd, cancel).await,
        }
    }

    /// Makes the next list read the repository again, after something changed its refs.
    pub async fn invalidate_refs(&self, cwd: &Path) {
        // First, so a cached "not a repository" cannot end the ref invalidation early.
        self.forget_repository_paths(cwd);
        self.invalidate_after(cwd).await;
    }

    /// Runs after every operation that may have changed refs, whether it succeeded or not.
    pub(crate) async fn invalidate_after(&self, cwd: &Path) {
        // The operation may have been cancelled, and this still has to happen.
        let fresh = CancellationToken::new();
        if let Ok(Some(repository)) = self.repository_paths(cwd, false, &fresh).await {
            self.invalidate_snapshots(&repository.common_dir);
            self.forget_repository_paths(cwd);
        }
    }

    pub(crate) fn invalidate_snapshots(&self, common_dir: &Path) {
        self.refs_generations.bump(common_dir);
        self.shared.snapshots.invalidate(common_dir);
    }
}

/// The directory to run git in for work that belongs to the repository rather than a checkout.
pub(crate) fn repository_cwd(common_dir: &Path) -> &Path {
    if common_dir.file_name().is_some_and(|name| name == ".git") {
        common_dir.parent().unwrap_or(common_dir)
    } else {
        common_dir
    }
}

/// The branch a remote's HEAD ref points at.
pub(crate) fn default_branch_from_head_ref(value: &str, remote: &str) -> Option<String> {
    trim_ascii(value)
        .strip_prefix("refs/remotes/")?
        .strip_prefix(remote)?
        .strip_prefix('/')
        .filter(|name| !name.is_empty() && *name != "HEAD")
        .map(str::to_owned)
}

pattern!(
    PLAIN_REF_COMPONENT,
    r"^[0-9A-Za-z_-][0-9A-Za-z_+-]*(?:\.[0-9A-Za-z_+-]+)*$"
);

/// A small regular file's text, not following a link.
fn read_bounded(path: &Path, max_bytes: u64) -> Option<String> {
    let metadata = std::fs::symlink_metadata(path).ok()?;
    (metadata.is_file() && metadata.len() <= max_bytes)
        .then(|| std::fs::read_to_string(path).ok())
        .flatten()
}

/// Reads `ref: refs/heads/<name>` from this checkout's HEAD without starting git, and only when
/// the branch is a loose ref holding an object id, which `symbolic-ref HEAD` would print as is.
/// `None` defers every other layout or state to git.
fn branch_from_metadata(cwd: &Path, repository: &RepositoryPaths) -> Option<String> {
    let git_dir = repository.git_dir.as_deref()?;
    let physical = repository.physical_cwd.as_deref()?;
    let root = repository.worktree_root.as_deref()?;
    // The cached layout belongs to the directory the cwd resolved to when it was read. Below the
    // root, a repository created later in between owns the cwd, and only git sees it.
    if dunce::canonicalize(cwd).ok()? != physical
        || !same_path(root, physical)
        || !physical.is_dir()
    {
        return None;
    }
    let dot_git = root.join(".git");
    let kind = std::fs::symlink_metadata(&dot_git).ok()?;
    let checkout_git_dir = if kind.is_dir() {
        dot_git
    } else {
        let link = read_bounded(&dot_git, 4_096)?;
        let target = link.strip_prefix("gitdir: ")?;
        let target = target.strip_suffix('\n').unwrap_or(target);
        if target.is_empty() || target.contains('\n') {
            return None;
        }
        paths::resolve(root, target)
    };
    if paths::resolve(root, checkout_git_dir) != git_dir {
        return None;
    }
    let head = read_bounded(&git_dir.join("HEAD"), 4_096)?;
    let branch = head.strip_prefix("ref: refs/heads/")?;
    let branch = branch.strip_suffix('\n').unwrap_or(branch);
    let plain = branch.split('/').all(|component| {
        is_match(&PLAIN_REF_COMPONENT, component) && !component.ends_with(".lock")
    });
    if !plain {
        return None;
    }
    let mut loose = repository.common_dir.join("refs").join("heads");
    loose.extend(branch.split('/'));
    let loose = read_bounded(&loose, 256)?;
    let id = loose.strip_suffix('\n').unwrap_or(&loose);
    (matches!(id.len(), 40 | 64) && id.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')))
        .then(|| branch.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_ignores_case_and_accent_composition() {
        let matches = |query, name| ref_search_matcher(query)(name);
        assert!(matches("FEAT", "feature/x"));
        assert!(matches("café", "cafe\u{301}"));
        assert!(matches("cafe\u{301}", "CAFÉ"));
        assert!(matches("café", "café\u{327}"));
        assert!(matches("ΟΔΟΣ", "οδοσήμανση"), "final sigma");
        assert!(!matches("é", "e"));
    }

    #[test]
    fn splits_remote_refs_at_the_longest_remote() {
        let names = parse_remote_names("a\na/b\n");
        let parsed = parse_remote_ref("a/b/main", &names);
        assert_eq!(
            parsed.map(|p| (p.remote_name, p.branch_name)),
            Some(("a/b".into(), "main".into()))
        );
    }
}
