//! The worktree rules: which checkouts go, why the others stay, and the checks made again
//! right before anything is deleted.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use vanish_contracts::{
    StorageCleanupReportEntryKind, StorageCleanupReportEntryOutcome, WorktreeKeepWhen,
};
use vanish_git::homes;
use vanish_git::worktree::RemoveWorktreeInput;

use super::host::{Host, PendingDeletion, Project, PullRequestQuery, Snapshot, Thread};
use super::inspect::{self, Head, exists, is_linked_worktree, real_path};
use super::measure::{INCOMPLETE, Walk, measure};
use super::policy::{
    DAY_MS, Rules, days, idle, owner, pull_request_merged, sentence, settlement_chain,
};
use super::{Sweep, entry};
use crate::{files, paths};

/// A settle script may still be about to start.
const SETTLE_GRACE_MS: i64 = 60_000;
/// Walks under a hold, which new sessions wait on, or repeated under one.
const WALK_TIMEOUT: Duration = Duration::from_secs(30);

enum Decision {
    /// Nothing to say: no folder.
    Skip,
    Keep {
        reason: String,
        /// A session stop or finished deletion work can clear the reason.
        waits: bool,
    },
    Removed {
        reason: String,
        bytes: Option<u64>,
    },
}

fn keep(reason: impl Into<String>) -> Result<Decision, String> {
    Ok(Decision::Keep {
        reason: reason.into(),
        waits: false,
    })
}

fn wait(reason: impl Into<String>) -> Result<Decision, String> {
    Ok(Decision::Keep {
        reason: reason.into(),
        waits: true,
    })
}

struct Candidate<'a> {
    thread: &'a Thread,
    /// The live threads whose worktree this is.
    group: Vec<&'a Thread>,
    path: PathBuf,
    key: PathBuf,
}

/// One sweep can see several worktrees and even a change of primary. The
/// effective URL is compared in memory only, never included in a report.
#[derive(Clone, PartialEq, Eq, Hash)]
pub(super) struct MergeSource {
    common: PathBuf,
    config: (SystemTime, u64),
    primary: Option<(String, String)>,
}

pub(super) struct DefaultBranch {
    name: String,
    commit: String,
}

struct World<'a> {
    snapshot: &'a Snapshot,
    by_id: HashMap<&'a str, &'a Thread>,
    roots: Vec<PathBuf>,
    scratch_root: Option<PathBuf>,
    now: i64,
}

/// What a sweep still has to watch for.
#[derive(Debug, Default)]
pub struct Waiting {
    /// A deleted thread's worktree waits for something that a session stop can clear.
    pub waiting: bool,
    /// Worktrees of deleted threads that were kept.
    pub kept: Vec<PathBuf>,
}

fn absolute(path: &Path) -> PathBuf {
    std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf())
}

fn worktree_of(thread: &Thread) -> Option<PathBuf> {
    thread.worktree_path.as_deref().map(absolute)
}

/// Threads bound to another checkout or a folder inside `key` share it.
fn nested_elsewhere<'a>(key: &Path, threads: impl Iterator<Item = &'a Thread>) -> usize {
    threads
        .filter_map(worktree_of)
        .map(|path| paths::key(&path))
        .filter(|other| other != key && other.starts_with(key))
        .count()
}

fn occupies(key: &Path, path: &Path) -> bool {
    paths::key(path).starts_with(key)
}

fn has_terminal(snapshot: &Snapshot, key: &Path) -> bool {
    snapshot.terminals.iter().any(|terminal| {
        occupies(key, &terminal.cwd)
            || terminal
                .worktree_path
                .as_deref()
                .is_some_and(|path| occupies(key, path))
    })
}

fn contains_project<'a>(key: &Path, projects: impl Iterator<Item = &'a Project>) -> bool {
    let mut projects = projects;
    projects.any(|project| occupies(key, &project.workspace_root))
}

fn live(snapshot: &Snapshot) -> impl Iterator<Item = &Thread> {
    snapshot
        .threads
        .iter()
        .filter(|thread| !thread.deleted && thread.worktree_path.is_some())
}

impl<H: Host> Sweep<'_, H> {
    /// The folders whose worktrees cleanup may touch: the server's own and those the settings
    /// name. Never a filesystem root, and nothing that holds another program's folder.
    pub(super) fn managed_roots(&self) -> Vec<PathBuf> {
        let settings = &self.current;
        let configured = std::iter::once(&settings.worktrees_directory)
            .chain(&settings.previous_worktrees_directories)
            .filter_map(|setting| {
                vanish_git::worktree::resolve_worktrees_directory(
                    setting,
                    &self.paths.worktrees_dir,
                    self.home,
                )
            });
        let mut roots: Vec<PathBuf> = std::iter::once(self.paths.worktrees_dir.clone())
            .chain(configured)
            .filter_map(|folder| files::dunce_canonicalize(&folder).ok())
            .filter(|root| root.parent().is_some() && self.foreign.touching(root).is_none())
            .collect();
        roots.sort();
        roots.dedup();
        roots
    }

    /// Why `path` is not a worktree cleanup may remove.
    fn path_reason(&self, roots: &[PathBuf], path: &Path) -> Result<Option<String>, String> {
        let real = real_path(path)?;
        let (Some(parent), Some(name)) = (path.parent(), path.file_name()) else {
            return Ok(Some("outside the managed worktree folder".into()));
        };
        // Symlinked parents are fine, a symlinked worktree folder never.
        if paths::key(&real) != paths::key(&real_path(parent)?.join(name))
            || std::fs::symlink_metadata(path).is_ok_and(|m| m.is_symlink())
        {
            return Ok(Some("worktree is a symbolic link".into()));
        }
        if !roots.iter().any(|root| paths::inside(root, &real))
            || self.foreign.touching(&real).is_some()
        {
            return Ok(Some("outside the managed worktree folder".into()));
        }
        Ok((!is_linked_worktree(path)?).then(|| "not a linked worktree".into()))
    }

    pub(super) async fn worktrees(&mut self) -> Result<Waiting, String> {
        let mut outcome = Waiting::default();
        if !self.policy.any(Rules::any) {
            return Ok(outcome);
        }
        let snapshot = self.host.snapshot().await.map_err(|e| e.to_string())?;
        let world = World {
            snapshot: &snapshot,
            by_id: snapshot
                .threads
                .iter()
                .filter(|thread| !thread.deleted)
                .map(|thread| (thread.id.as_str(), thread))
                .collect(),
            roots: self.managed_roots(),
            scratch_root: files::dunce_canonicalize(&self.paths.scratch_dir).ok(),
            now: self.now,
        };
        let in_scratch = |key: &Path| {
            world
                .scratch_root
                .as_deref()
                .is_some_and(|root| key.parent() == Some(paths::key(root).as_path()))
        };
        // Live threads by the folder they use, in the order first seen.
        let mut order = Vec::new();
        let mut groups: HashMap<PathBuf, Vec<&Thread>> = HashMap::new();
        for thread in live(&snapshot) {
            let Some(path) = worktree_of(thread) else {
                continue;
            };
            let key = paths::key(&path);
            let group = groups.entry(key.clone()).or_insert_with(|| {
                order.push(key);
                Vec::new()
            });
            group.push(thread);
        }
        // A deleted thread without a branch owns only a scratch folder.
        let deleted: Vec<(&Thread, PathBuf)> = snapshot
            .threads
            .iter()
            .filter(|thread| thread.deleted)
            .filter_map(|thread| Some((thread, paths::key(&worktree_of(thread)?))))
            .filter(|(thread, key)| thread.branch.is_some() || in_scratch(key))
            .collect();
        let mut candidates = Vec::new();
        for key in &order {
            let group = groups.get(key).cloned().unwrap_or_default();
            // A deleted thread still owns the worktree its subagents share, but only deletion
            // cleanup acts on it.
            let deleted_owner = deleted.iter().find(|(thread, deleted_key)| {
                deleted_key == key
                    && self.policy.rules(&thread.project_id).on_delete
                    && owner(
                        &std::iter::once(*thread)
                            .chain(group.iter().copied())
                            .collect::<Vec<_>>(),
                    )
                    .is_some_and(|owner| owner.id == thread.id)
            });
            let thread = deleted_owner
                .map(|(thread, _)| *thread)
                .or_else(|| owner(&group))
                .or_else(|| group.first().copied());
            if let Some(thread) = thread
                && let Some(path) = worktree_of(thread)
            {
                candidates.push(Candidate {
                    thread,
                    group,
                    path,
                    key: key.clone(),
                });
            }
        }
        for (thread, key) in &deleted {
            if !groups.contains_key(key)
                && let Some(path) = worktree_of(thread)
            {
                candidates.push(Candidate {
                    thread,
                    group: Vec::new(),
                    path,
                    key: key.clone(),
                });
            }
        }

        let mut dirty = HashMap::new();
        for candidate in &candidates {
            if self.cancel.is_cancelled() {
                break;
            }
            let thread = candidate.thread;
            let rules = self.policy.rules(&thread.project_id).clone();
            if !rules.any() {
                continue;
            }
            let project = snapshot
                .projects
                .iter()
                .find(|p| p.id == thread.project_id && (thread.deleted || !p.deleted));
            let decision = self
                .decide(&world, candidate, &rules, project, &mut dirty)
                .await;
            let record = |outcome, reason: &str, bytes: Option<u64>| {
                entry(
                    StorageCleanupReportEntryKind::Worktree,
                    outcome,
                    sentence(reason),
                    Some(&candidate.path),
                    project.map(|p| p.workspace_root.as_path()),
                    Some(thread),
                    bytes,
                )
            };
            let deleted_waits = thread.deleted && rules.on_delete;
            match decision {
                Ok(Decision::Skip) => {}
                Ok(Decision::Keep { reason, waits }) => {
                    if deleted_waits {
                        outcome.kept.push(candidate.path.clone());
                        outcome.waiting |= waits;
                    }
                    self.entries.push(record(
                        StorageCleanupReportEntryOutcome::Kept,
                        &reason,
                        None,
                    ));
                }
                Ok(Decision::Removed { reason, bytes }) => {
                    self.entries.push(record(
                        StorageCleanupReportEntryOutcome::Removed,
                        &reason,
                        bytes,
                    ));
                }
                Err(error) => {
                    tracing::warn!(thread = %thread.id, %error, "storage cleanup failed for worktree");
                    if deleted_waits {
                        outcome.kept.push(candidate.path.clone());
                    }
                    let mut failed = record(StorageCleanupReportEntryOutcome::Failed, "", None);
                    failed.reason = error;
                    self.entries.push(failed);
                }
            }
        }
        self.orphans(&world.roots, &snapshot, world.scratch_root.as_deref())
            .await;
        Ok(outcome)
    }

    async fn decide(
        &mut self,
        world: &World<'_>,
        candidate: &Candidate<'_>,
        rules: &Rules,
        project: Option<&Project>,
        dirty: &mut HashMap<(String, Option<String>, PathBuf), String>,
    ) -> Result<Decision, String> {
        let Candidate {
            thread,
            group,
            path,
            key,
        } = candidate;
        let thread: &Thread = thread;
        let deleted = thread.deleted;
        let now = world.now;
        let scratch = thread.branch.is_none()
            && world
                .scratch_root
                .as_deref()
                .is_some_and(|root| key.parent() == Some(paths::key(root).as_path()));
        let activity = group
            .iter()
            .map(|t| t.activity_at)
            .max()
            .unwrap_or(thread.activity_at);
        let chain = if deleted {
            Vec::new()
        } else {
            settlement_chain(thread, &world.by_id)
        };
        let settled_thread = chain.last().copied();
        let members: Vec<&Thread> = deleted
            .then_some(thread)
            .into_iter()
            .chain(group.iter().copied())
            .collect();

        if !exists(path)? {
            return Ok(Decision::Skip);
        }
        // Another program's folder is never looked into.
        if self.foreign.touching(key).is_some() {
            return keep("outside the managed worktree folder");
        }
        if deleted && !rules.on_delete {
            return keep("no rules apply");
        }
        if world
            .snapshot
            .task_folders
            .iter()
            .any(|root| occupies(key, root) || occupies(&paths::key(root), path))
        {
            return keep("task folders are not cleaned up");
        }
        let elsewhere = nested_elsewhere(key, live(world.snapshot));
        if elsewhere > 0 || (members.len() > 1 && owner(&members).is_none()) {
            return keep(format!("shared by {} threads", members.len() + elsewhere));
        }
        let Some(project) = project else {
            return keep("project is unavailable");
        };
        if !group.iter().all(|member| idle(member)) {
            return wait("thread is running or has pending work");
        }
        if thread.branch.is_none() && !scratch {
            return keep("thread has no branch");
        }
        if group.iter().any(|member| member.branch != thread.branch) {
            return keep("a subagent thread's branch differs from this worktree's branch");
        }
        if has_terminal(world.snapshot, key) {
            return wait("open terminal");
        }
        if members.iter().any(|member| member.settle_script_queued) {
            return wait("settle script is queued");
        }
        if group.iter().chain(chain.iter().skip(1)).any(|member| {
            member.settled_at.is_some() && now - member.updated_at.max(activity) < SETTLE_GRACE_MS
        }) {
            return wait("settled moments ago");
        }

        let idle_days = (now - activity) / DAY_MS;
        let old = !deleted
            && rules
                .after_days
                .is_some_and(|after| activity < now - i64::from(after) * DAY_MS);
        let settled_for = settled_thread
            .and_then(|t| t.settled_at)
            .map(|at| now - at.max(activity));
        let settled_days = settled_for.unwrap_or(0) / DAY_MS;
        let settled = matches!(
            (settled_for, rules.settled_after_days),
            (Some(since), Some(after)) if since >= i64::from(after) * DAY_MS
        );
        // A worktree is unchanged before its first commit, so only finished threads qualify.
        let unchanged_applies = rules.unchanged && (settled_thread.is_some() || thread.archived);
        let mut eligible = deleted || old || settled;
        let mut removal = if deleted {
            "thread was deleted".to_owned()
        } else if old {
            format!("inactive for {}", days(idle_days))
        } else {
            format!("settled for {}", days(settled_days))
        };
        let not_due = if let Some(after) = rules.after_days.filter(|_| !deleted) {
            format!("inactive for {idle_days} of {}", days(after.into()))
        } else if let Some(after) = rules.settled_after_days {
            match settled_for {
                None => "not settled".to_owned(),
                Some(_) => format!("settled for {settled_days} of {}", days(after.into())),
            }
        } else if rules.on_merge {
            "not merged".to_owned()
        } else if unchanged_applies {
            "has commits beyond the default branch".to_owned()
        } else if rules.unchanged {
            "not settled".to_owned()
        } else {
            "no rules apply".to_owned()
        };

        // The merge and unchanged rules read Git, which a scratch folder does not have.
        if scratch {
            if !eligible {
                return keep(
                    if rules.after_days.is_some() || rules.settled_after_days.is_some() {
                        not_due
                    } else {
                        "no rules apply".to_owned()
                    },
                );
            }
            return self
                .remove_scratch(world, candidate, rules, project, removal)
                .await;
        }
        if !eligible && !unchanged_applies && !rules.on_merge {
            return keep(not_due);
        }

        let dirty_key = (
            thread.project_id.clone(),
            thread.branch.clone(),
            key.clone(),
        );
        if let Some(reason) = dirty.get(&dirty_key) {
            return keep(reason.clone());
        }
        if let Some(reason) = self.path_reason(&world.roots, path)? {
            return keep(reason);
        }
        if contains_project(
            key,
            std::iter::once(project).chain(&world.snapshot.projects),
        ) {
            return keep("contains a project checkout");
        }
        let checks = self.checks();
        let branch = thread.branch.as_deref();
        let head = checks.head(path, branch).await?;
        if head == Head::Unborn {
            return keep("branch ref is missing");
        }
        if head != Head::Unchanged {
            // A deleted owner cannot follow, so its subagents stay on its branch.
            if !deleted {
                self.host.worktree_changed(path).await;
            }
            return keep("repository or branch changed");
        }
        let commit = self.head_commit(path).await?;

        let mut merge_source = None;
        if !eligible {
            let repository = absolute(&project.workspace_root);
            let Some(source) = self.merge_source(&repository, path).await else {
                return keep("primary repository is unavailable or changed");
            };
            let merged = self
                .merged(
                    candidate,
                    rules,
                    &repository,
                    &source,
                    &commit,
                    unchanged_applies,
                    settled_thread.is_some(),
                    &world.by_id,
                )
                .await?;
            match merged {
                Ok(reason) => {
                    removal = reason;
                    eligible = true;
                    merge_source = Some(source);
                }
                Err(Some(reason)) => return keep(reason),
                Err(None) => {}
            }
        }
        if !eligible {
            return keep(not_due);
        }

        // A full status walks the whole checkout, so only a removable worktree pays for it.
        if let Some(changes) = checks.local_changes(path, &rules.keep_when, None).await? {
            dirty.insert(dirty_key, changes.clone());
            return keep(changes);
        }
        if let Some(blocked) = self
            .blocked(world, candidate, project, &chain, None)
            .await?
        {
            return Ok(blocked);
        }
        // Inspected before the hold, so starting a session does not wait for the walk.
        let inspected = measure(checks, path, Walk::Checkout, None).await;
        if let Some(reason) = inspected.keep {
            return keep(reason);
        }

        let _hold = self.host.hold(path).await.map_err(|e| e.to_string())?;
        if let Some(reason) = self.path_reason(&world.roots, path)? {
            return keep(reason);
        }
        let fresh = self.host.snapshot().await.map_err(|e| e.to_string())?;
        if let Some(blocked) = self
            .blocked(world, candidate, project, &chain, Some(&fresh))
            .await?
        {
            return Ok(blocked);
        }
        if checks.head(path, branch).await? != Head::Unchanged {
            return keep("repository or branch changed since check");
        }
        if self.head_commit(path).await? != commit {
            return keep("commit changed since check");
        }
        let mut gitlinks = Vec::new();
        if let Some(changes) = checks
            .local_changes(path, &rules.keep_when, Some(&mut gitlinks))
            .await?
        {
            return keep(changes);
        }
        if self.settings_changed(&thread.project_id)? {
            return keep("settings changed since check");
        }
        let (force, reason) = checks.submodules(path, &rules.keep_when, gitlinks).await;
        if let Some(reason) = reason {
            return keep(reason);
        }
        if force && let Some(changes) = checks.local_changes(path, &rules.keep_when, None).await? {
            return keep(changes);
        }

        // Git removes a worktree through the repository that registered it, which need not be
        // the project's checkout any more.
        let common = if let Some(source) = merge_source {
            let repository = absolute(&project.workspace_root);
            if self.merge_source(&repository, path).await.as_ref() != Some(&source) {
                return keep("primary repository changed since check");
            }
            source.common
        } else {
            self.common_directory(path).await?
        };
        let repository = match (common.file_name(), common.parent()) {
            (Some(name), Some(parent)) if name == ".git" => parent.to_path_buf(),
            _ => common,
        };
        let admin = self.admin_dir(path).await?;
        let input = RemoveWorktreeInput {
            cwd: repository,
            path: path.display().to_string(),
            // Git requires force for submodules; the checks above cannot make removal atomic.
            force,
            allow_untracked: rules.keep_when == WorktreeKeepWhen::TrackedChanges,
        };
        if let Err(error) = self.driver.remove_worktree(&input, self.cancel).await {
            let pending = entry(
                StorageCleanupReportEntryKind::Worktree,
                StorageCleanupReportEntryOutcome::Kept,
                String::new(),
                Some(path),
                Some(&project.workspace_root),
                Some(thread),
                None,
            );
            self.note_leftover(&admin, pending);
            return Err(inspect::first_line(&error.to_string()));
        }
        // The stored branch and path stay, so the next turn recreates the checkout.
        tracing::info!(thread = %thread.id, "storage cleanup removed worktree");
        self.host.worktree_changed(&project.workspace_root).await;
        Ok(Decision::Removed {
            reason: removal,
            bytes: inspected.bytes,
        })
    }

    async fn head_commit(&self, path: &Path) -> Result<String, String> {
        self.driver
            .resolve_commit(path, "HEAD", self.cancel)
            .await
            .map_err(|error| inspect::first_line(&error.to_string()))
    }

    async fn common_directory(&self, path: &Path) -> Result<PathBuf, String> {
        let common = self
            .checks()
            .output(
                "StorageCleanup.worktreeRepository",
                path,
                ["rev-parse", "--git-common-dir"],
            )
            .await?;
        real_path(&path.join(common.stdout.trim_end_matches('\n')))
    }

    async fn merge_source(&self, repository: &Path, path: &Path) -> Option<MergeSource> {
        let common = self.common_directory(repository).await.ok()?;
        if self.common_directory(path).await.ok()? != common {
            return None;
        }
        let config = homes::config_stamp(&common).await?;
        let remote = self
            .driver
            .find_primary_remote_name(repository, self.cancel)
            .await
            .ok()?;
        let primary = if let Some(remote) = remote {
            // Worktree-specific config may give the same name another address.
            let checks = self.checks();
            let address = async |cwd: &Path, name: &str| {
                let out = checks
                    .output(
                        "StorageCleanup.primaryAddress",
                        cwd,
                        ["remote", "get-url", "--", name],
                    )
                    .await
                    .ok()?;
                let url = out.stdout.strip_suffix('\n')?;
                (!out.stdout_invalid_utf8 && !url.is_empty() && !url.contains(char::is_control))
                    .then(|| url.to_owned())
            };
            let url = address(repository, &remote).await?;
            if address(path, &remote).await? != url {
                return None;
            }
            // Git applies insteadOf rewrites before fetching. Different names
            // alone cannot establish that the mirror is a separate repository.
            let mirror = checks
                .status(
                    "StorageCleanup.mirror",
                    repository,
                    ["config", "--local", "--get", "vanish.mirrorRemote"],
                )
                .await
                .ok()?;
            match mirror.exit_code {
                1 if mirror.stdout.is_empty() => {}
                0 => {
                    let name = mirror.stdout.strip_suffix('\n')?;
                    let other = address(repository, name).await?;
                    if homes::same_destination(repository, &url, &other).await {
                        return None;
                    }
                }
                _ => return None,
            }
            Some((remote, url))
        } else {
            None
        };
        Some(MergeSource {
            common,
            config,
            primary,
        })
    }

    /// Ask the primary which commit is its default. A local remote HEAD may
    /// still name a branch from before the address or default branch changed.
    async fn fetch_default(&self, repository: &Path, remote: &str) -> Option<DefaultBranch> {
        let command =
            vanish_git::GitCommand::new("StorageCleanup.resolveDefaultBranch", repository)
                .args(["ls-remote", "--symref", "--", remote, "HEAD"])
                .timeout(Duration::from_secs(20));
        let output = self.checks().run(command).await.ok()?;
        if output.stdout_invalid_utf8 || output.stdout_truncated {
            return None;
        }
        let name = output.stdout.lines().find_map(|line| {
            line.strip_prefix("ref: refs/heads/")?
                .strip_suffix("\tHEAD")
        })?;
        self.driver
            .fetch_remote_tracking_branch(repository, remote, name, self.cancel)
            .await
            .ok()?;
        let reference = format!("refs/remotes/{remote}/{name}");
        let commit = self
            .driver
            .resolve_commit(repository, &reference, self.cancel)
            .await
            .ok()?;
        output
            .stdout
            .lines()
            .any(|line| line.strip_suffix("\tHEAD") == Some(commit.as_str()))
            .then(|| DefaultBranch {
                name: name.to_owned(),
                commit,
            })
    }

    /// The merge and unchanged rules. `Ok(Ok(reason))` removes; `Ok(Err(reason))` keeps, with a
    /// reason of its own or the "not due" one.
    #[expect(clippy::too_many_arguments, reason = "one caller, all of it distinct")]
    async fn merged(
        &mut self,
        candidate: &Candidate<'_>,
        rules: &Rules,
        repository: &Path,
        source: &MergeSource,
        commit: &str,
        unchanged_applies: bool,
        settled: bool,
        by_id: &HashMap<&str, &Thread>,
    ) -> Result<Result<String, Option<String>>, String> {
        let thread = candidate.thread;
        let path = candidate.path.as_path();
        let checks = self.checks();
        let remote = source.primary.as_ref();
        let (branch, base) = if let Some((name, _)) = remote {
            if !self.fetched.contains_key(source) {
                let fetched = self.fetch_default(repository, name).await;
                self.fetched.insert(source.clone(), fetched);
            }
            let Some(Some(default)) = self.fetched.get(source) else {
                return Ok(Err(Some("default branch is unavailable".into())));
            };
            (default.name.clone(), default.commit.clone())
        } else {
            if !unchanged_applies {
                return Ok(Err((!rules.unchanged).then(|| {
                    "no remote is configured for merged-worktree cleanup".into()
                })));
            }
            let head = checks
                .status(
                    "StorageCleanup.resolveProjectBranch",
                    repository,
                    ["symbolic-ref", "--quiet", "HEAD"],
                )
                .await?;
            if head.exit_code != 0 {
                return Ok(Err(Some("project branch is unavailable".into())));
            }
            let default_ref = head.stdout.trim().to_owned();
            let branch = default_ref
                .strip_prefix("refs/heads/")
                .unwrap_or(&default_ref)
                .to_owned();
            let base = self
                .driver
                .resolve_commit(repository, &default_ref, self.cancel)
                .await
                .map_err(|error| inspect::first_line(&error.to_string()))?;
            (branch, base)
        };
        let is_ancestor = async |base: &str| {
            checks
                .status(
                    "StorageCleanup.integratedBranch",
                    path,
                    ["merge-base", "--is-ancestor", commit, base],
                )
                .await
                .map(|output| output.exit_code == 0)
        };
        // A rebase or cherry-pick landing rewrites commits; equal patches still count.
        let integrated = is_ancestor(&base).await? || {
            let range = format!("{base}...{commit}");
            let command = vanish_git::GitCommand::new("StorageCleanup.integratedPatches", path)
                .args(["rev-list", "--cherry-pick", "--right-only", &range])
                .allow_failure()
                .mark_truncation();
            let output = checks.run(command).await?;
            output.exit_code == 0 && !output.stdout_truncated && output.stdout.trim().is_empty()
        };
        let mut reason = None;
        if integrated && unchanged_applies {
            reason = Some(if remote.is_none() {
                "no commits beyond the project branch"
            } else {
                "no commits beyond the default branch"
            });
        }
        if remote.is_none() {
            return Ok(match reason {
                Some(reason) => Ok(reason.into()),
                None => Err((!integrated).then(|| "has commits beyond the project branch".into())),
            });
        }
        // A finished subagent's branch ships through its parent or a direct merge, never a pull
        // request of its own.
        let subagent_finished = rules.on_merge && thread.subagent && settled;
        if reason.is_none() && integrated && subagent_finished {
            reason = Some("work is on the default branch");
        }
        let manual = self.manual;
        let host = self.host;
        let ask = async |thread_id: &str, branch: &str| {
            let query = PullRequestQuery {
                thread_id: thread_id.to_owned(),
                cwd: path.to_path_buf(),
                branch: branch.to_owned(),
                primary_url: remote.and_then(|(_, url)| homes::display_url(url)),
                manual,
            };
            host.pull_request(&query).await.map_err(|e| e.to_string())
        };
        if reason.is_none()
            && rules.on_merge
            && let Some(own) = thread.branch.as_deref()
        {
            let pr = ask(&thread.id, own).await?;
            if pull_request_merged(pr.as_ref(), own, &branch, commit, integrated) {
                reason = Some("pull request was merged");
            }
        }
        // Squash and rebase merges leave a subagent's commits off the default branch, so they
        // count as shipped when a parent's merged pull request head holds them.
        if reason.is_none() && subagent_finished {
            let mut child = thread;
            let mut seen = vec![thread.id.as_str()];
            while reason.is_none() && child.subagent {
                let Some(parent) = child
                    .parent
                    .as_deref()
                    .and_then(|id| by_id.get(id).copied())
                else {
                    break;
                };
                if seen.contains(&parent.id.as_str()) {
                    break;
                }
                seen.push(&parent.id);
                child = parent;
                let Some(theirs) = parent.branch.as_deref() else {
                    continue;
                };
                if Some(theirs) == thread.branch.as_deref() {
                    continue;
                }
                let Some(pr) = ask(&parent.id, theirs).await? else {
                    continue;
                };
                let Some(head) = pr.head_sha.as_deref().filter(|head| {
                    pr.merged
                        && pr.base_ref == branch
                        && (40..=64).contains(&head.len())
                        && head.bytes().all(|b| b.is_ascii_hexdigit())
                }) else {
                    continue;
                };
                if is_ancestor(head).await? {
                    reason = Some("parent's pull request was merged");
                }
            }
        }
        Ok(reason.map(str::to_owned).ok_or(None))
    }

    fn settings_changed(&self, project: &str) -> Result<bool, String> {
        Ok(!self.read_policy()?.same_for(&self.policy, project))
    }

    /// Reads this folder's threads and sessions again so new activity cancels removal. With
    /// `fresh` it looks at the world as it is under the hold.
    async fn blocked(
        &self,
        world: &World<'_>,
        candidate: &Candidate<'_>,
        project: &Project,
        chain: &[&Thread],
        fresh: Option<&Snapshot>,
    ) -> Result<Option<Decision>, String> {
        let Candidate {
            thread, group, key, ..
        } = candidate;
        let deleted = thread.deleted;
        let snapshot = fresh.unwrap_or(world.snapshot);
        let answer = |decision: Result<Decision, String>| decision.map(Some);
        if contains_project(key, std::iter::once(project).chain(&snapshot.projects)) {
            return answer(keep("contains a project checkout"));
        }
        let latest: Vec<&Thread> = match fresh {
            Some(fresh) => live(fresh)
                .filter(|t| worktree_of(t).is_some_and(|path| paths::key(&path) == *key))
                .collect(),
            None => group.clone(),
        };
        if let Some(fresh) = fresh {
            let elsewhere = nested_elsewhere(key, live(fresh));
            if elsewhere > 0 {
                let members = group.len() + usize::from(deleted);
                return answer(keep(format!("shared by {} threads", members + elsewhere)));
            }
        }
        if has_terminal(snapshot, key) {
            return answer(wait("open terminal"));
        }
        if latest.iter().any(|t| t.settle_script_queued) {
            return answer(wait("settle script is queued"));
        }
        if deleted {
            if !self.read_policy()?.rules(&thread.project_id).on_delete {
                return answer(keep("thread or cleanup settings changed since check"));
            }
            let pending = snapshot
                .threads
                .iter()
                .find(|t| t.id == thread.id)
                .map_or(thread.pending_deletion, |t| t.pending_deletion);
            match pending {
                PendingDeletion::None => {}
                PendingDeletion::Running => {
                    return answer(wait("thread deletion is still pending"));
                }
                PendingDeletion::Failed => {
                    return answer(keep("thread deletion is still pending"));
                }
            }
        }
        if let Some(fresh) = fresh {
            let members: Vec<&Thread> = deleted
                .then_some(*thread)
                .into_iter()
                .chain(latest.iter().copied())
                .collect();
            let owner = owner(&members);
            let changed = latest.len() != group.len()
                || owner.is_none_or(|o| o.id != thread.id || o.branch != thread.branch)
                || latest.iter().any(|now| {
                    group.iter().find(|t| t.id == now.id).is_none_or(|before| {
                        now.branch != thread.branch
                            || now.settled_at != before.settled_at
                            || (now.settled_at.is_some() && now.updated_at != before.updated_at)
                            || !idle(now)
                            || now.activity_at != before.activity_at
                    })
                });
            if changed {
                return answer(wait(
                    "thread activity or shared worktree changed since check",
                ));
            }
            if chain.len() > 1 {
                let by_id: HashMap<&str, &Thread> = fresh
                    .threads
                    .iter()
                    .filter(|t| !t.deleted)
                    .map(|t| (t.id.as_str(), t))
                    .collect();
                let latest = by_id
                    .get(thread.id.as_str())
                    .map(|t| settlement_chain(t, &by_id));
                let same = latest
                    .as_ref()
                    .and_then(|c| c.last())
                    .zip(chain.last())
                    .is_some_and(|(now, before)| {
                        now.id == before.id
                            && now.settled_at == before.settled_at
                            && now.updated_at == before.updated_at
                    });
                if !same {
                    return answer(keep("parent settlement changed since check"));
                }
            }
        }
        if snapshot
            .live_session_dirs
            .iter()
            .any(|cwd| occupies(key, cwd))
        {
            return answer(wait("provider session is still open"));
        }
        Ok(None)
    }

    /// Why a scratch folder, whose files nothing can bring back, must stay.
    fn scratch_reason(
        &self,
        snapshot: &Snapshot,
        candidate: &Candidate<'_>,
        rules: &Rules,
    ) -> Result<Option<String>, String> {
        let path = candidate.path.as_path();
        let (Some(parent), Some(name)) = (path.parent(), path.file_name()) else {
            return Ok(Some("folder is a symbolic link".into()));
        };
        if paths::key(&real_path(path)?) != paths::key(&real_path(parent)?.join(name))
            || std::fs::symlink_metadata(path).is_ok_and(|m| m.is_symlink())
        {
            return Ok(Some("folder is a symbolic link".into()));
        }
        // Every file here is untracked, and only "tracked changes" lets cleanup delete those.
        if rules.keep_when != WorktreeKeepWhen::TrackedChanges
            && let Some(file) = inspect::read_dir(path)?
                .iter()
                .filter_map(|file| file.file_name())
                .find(|name| *name != "node_modules")
        {
            return Ok(Some(format!(
                "has local files ({})",
                file.to_string_lossy()
            )));
        }
        // Each run of a scheduled task works on what its earlier runs left in the folder.
        let scheduled = candidate.group.iter().any(|member| {
            snapshot
                .threads
                .iter()
                .any(|t| t.id == member.id && t.scheduled_task)
        });
        Ok(scheduled.then(|| "thread has a scheduled task".into()))
    }

    async fn remove_scratch(
        &self,
        world: &World<'_>,
        candidate: &Candidate<'_>,
        rules: &Rules,
        project: &Project,
        removal: String,
    ) -> Result<Decision, String> {
        let path = candidate.path.as_path();
        if let Some(reason) = self.scratch_reason(world.snapshot, candidate, rules)? {
            return keep(reason);
        }
        if let Some(blocked) = self.blocked(world, candidate, project, &[], None).await? {
            return Ok(blocked);
        }
        let walk = async || {
            let deadline = Some(Instant::now() + WALK_TIMEOUT);
            measure(self.checks(), path, Walk::Folder, deadline).await
        };
        let inspected = walk().await;
        if let Some(reason) = inspected.keep {
            return keep(reason);
        }
        let _hold = self.host.hold(path).await.map_err(|e| e.to_string())?;
        // Walked again under the hold: a repository deleted with the folder is gone for good.
        if let Some(reason) = walk().await.keep {
            return keep(reason);
        }
        // The walk takes time, so the cheap checks run last, right before removal.
        let fresh = self.host.snapshot().await.map_err(|e| e.to_string())?;
        if let Some(reason) = self.scratch_reason(&fresh, candidate, rules)? {
            return keep(reason);
        }
        if let Some(blocked) = self
            .blocked(world, candidate, project, &[], Some(&fresh))
            .await?
        {
            return Ok(blocked);
        }
        if self.settings_changed(&candidate.thread.project_id)? {
            return keep("settings changed since check");
        }
        let real = real_path(path)?;
        if !world
            .scratch_root
            .as_deref()
            .is_some_and(|root| real.parent() == Some(root))
            || self.foreign.touching(&real).is_some()
        {
            return keep(INCOMPLETE);
        }
        // Removes links as links, never what they point at.
        std::fs::remove_dir_all(&real).map_err(|error| format!("{}: {error}", path.display()))?;
        tracing::info!(thread = %candidate.thread.id, "storage cleanup removed scratch folder");
        Ok(Decision::Removed {
            reason: removal,
            bytes: inspected.bytes,
        })
    }
}
