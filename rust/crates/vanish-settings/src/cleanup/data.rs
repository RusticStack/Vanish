//! The server's own data: browser artifacts, rotated logs, the checkpoint refs of deleted
//! threads, and Git metadata a failed removal left behind.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use vanish_contracts::{
    StorageCleanupReportEntry, StorageCleanupReportEntryKind, StorageCleanupReportEntryOutcome,
};
use vanish_git::GitCommand;
use vanish_git::checkpoint::{CHECKPOINT_REFS_PREFIX, Checkpoints};

use super::host::{Hold, Host, PendingDeletion, Snapshot, Thread};
use super::inspect::{self, exists, real_path};
use super::policy::{DAY_MS, Policy};
use super::{Sweep, entry, number};
use crate::{files, ownership::epoch_millis, paths};

const LEFTOVERS: &str = "storage-cleanup-leftovers.json";
/// Up to here each deleted scope's refs are listed by name; beyond, all of them at once.
const REF_PATTERN_LIMIT: usize = 64;

/// Git deletes a checkout before its metadata. When the metadata then cannot be deleted, no
/// checkout is left for a sweep to find, so it is written down and retried.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Leftover {
    admin_dir: PathBuf,
    entry: StorageCleanupReportEntry,
}

/// Ids of `threads`, parents before their children: the order commands lock them in.
fn lock_order<'a>(threads: impl Iterator<Item = &'a Thread>) -> Vec<String> {
    let mut pending: std::collections::BTreeMap<&str, &Thread> =
        threads.map(|thread| (thread.id.as_str(), thread)).collect();
    let mut ordered = Vec::with_capacity(pending.len());
    while let Some((_, first)) = pending.pop_first() {
        let mut chain = vec![first.id.clone()];
        let mut current = first;
        while let Some(parent) = current.parent.as_deref().and_then(|id| pending.remove(id)) {
            chain.push(parent.id.clone());
            current = parent;
        }
        ordered.extend(chain.into_iter().rev());
    }
    ordered
}

/// Threads a live run fork still shows the history of, however many forks away.
fn retained(snapshot: &Snapshot) -> HashSet<&str> {
    let by_id: HashMap<&str, &Thread> = snapshot
        .threads
        .iter()
        .map(|thread| (thread.id.as_str(), thread))
        .collect();
    let mut retained = HashSet::new();
    for thread in snapshot.threads.iter().filter(|thread| !thread.deleted) {
        let mut source = thread.forked_from.as_deref();
        while let Some(id) = source {
            if !retained.insert(id) {
                break;
            }
            source = by_id
                .get(id)
                .and_then(|thread| thread.forked_from.as_deref());
        }
    }
    retained
}

/// Deleted threads nothing shows any more and no deletion work is still running for.
fn expired_threads(snapshot: &Snapshot) -> HashMap<&str, &Thread> {
    let retained = retained(snapshot);
    snapshot
        .threads
        .iter()
        .filter(|thread| {
            thread.deleted
                && thread.pending_deletion != PendingDeletion::Running
                && !retained.contains(thread.id.as_str())
        })
        .map(|thread| (thread.id.as_str(), thread))
        .collect()
}

#[derive(Default)]
struct Repository<'a> {
    cwd: PathBuf,
    prefixes: BTreeSet<&'a str>,
    /// Scopes this repository is known to hold, so their records can go.
    scopes: BTreeSet<&'a str>,
}

impl<H: Host> Sweep<'_, H> {
    pub(super) async fn checkpoint_refs(&mut self) -> Result<(), String> {
        let snapshot = self.host.snapshot().await.map_err(|e| e.to_string())?;
        let threads = expired_threads(&snapshot);
        if threads.values().all(|t| t.checkpoint_scopes.is_empty()) {
            return Ok(());
        }
        // Ownership comes from deleted threads only, never from absence here: another server
        // can own refs in the same repository.
        let mut owner_of_prefix: HashMap<&str, (&str, &str)> = HashMap::new();
        let mut owner_of_scope: HashMap<&str, &str> = HashMap::new();
        let mut targets: HashMap<PathBuf, BTreeSet<&str>> = HashMap::new();
        // The checkout each scope's refs must be found from before its records may go.
        let mut checkouts: HashMap<PathBuf, Vec<(&str, Option<PathBuf>)>> = HashMap::new();
        for thread in threads.values() {
            let root = snapshot
                .projects
                .iter()
                .find(|project| project.id == thread.project_id)
                .map(|project| project.workspace_root.as_path());
            let own_namespace = format!("{CHECKPOINT_REFS_PREFIX}/");
            for scope in &thread.checkpoint_scopes {
                let prefix = scope.ref_prefix.as_str();
                if !prefix.starts_with(&own_namespace)
                    || !prefix.ends_with('/')
                    || prefix.len() == own_namespace.len()
                {
                    continue;
                }
                owner_of_prefix.insert(prefix, (thread.id.as_str(), scope.id.as_str()));
                owner_of_scope.insert(&scope.id, &thread.id);
                if let Some(cwd) = &scope.cwd {
                    checkouts
                        .entry(cwd.clone())
                        .or_default()
                        .push((&scope.id, None));
                    if !scope.repository_scoped
                        && thread.worktree_path.as_ref() == Some(cwd)
                        && let Some(root) = root
                    {
                        checkouts
                            .entry(root.to_path_buf())
                            .or_default()
                            .push((&scope.id, Some(cwd.clone())));
                    }
                }
                // A worktree may be gone; its refs live in the shared repository.
                for cwd in [scope.cwd.as_deref(), thread.worktree_path.as_deref(), root]
                    .into_iter()
                    .flatten()
                {
                    targets.entry(cwd.to_path_buf()).or_default().insert(prefix);
                }
            }
        }

        let checks = self.checks();
        let mut repositories: HashMap<PathBuf, Repository<'_>> = HashMap::new();
        for (cwd, prefixes) in &targets {
            if !cwd.is_dir() || self.foreign.containing(cwd).is_some() {
                continue;
            }
            let ask = async |argument: &str| {
                let output = checks
                    .status(
                        "StorageCleanup.checkpointRepository",
                        cwd,
                        ["rev-parse", "--path-format=absolute", argument],
                    )
                    .await
                    .ok()?;
                (output.exit_code == 0 && !output.stdout_truncated)
                    .then(|| files::dunce_canonicalize(Path::new(output.stdout.trim())).ok())?
            };
            let Some(common) = ask("--git-common-dir").await else {
                continue;
            };
            let repository = repositories.entry(common).or_insert_with(|| Repository {
                cwd: cwd.clone(),
                ..Repository::default()
            });
            repository.prefixes.extend(prefixes);
            // Git answers from an enclosing repository when a nested one is gone.
            let Some(scopes) = checkouts.get(cwd) else {
                continue;
            };
            let top = ask("--show-toplevel").await;
            if top.is_none() || top != files::dunce_canonicalize(cwd).ok() {
                continue;
            }
            repository.scopes.extend(
                scopes
                    .iter()
                    .filter(|(_, removed)| removed.as_ref().is_none_or(|path| !path.exists()))
                    .map(|(scope, _)| *scope),
            );
        }

        let mut cleaned: BTreeSet<&str> = BTreeSet::new();
        for (common, repository) in repositories {
            let patterns: Vec<&str> = if repository.prefixes.len() <= REF_PATTERN_LIMIT {
                repository
                    .prefixes
                    .iter()
                    .map(|prefix| prefix.trim_end_matches('/'))
                    .collect()
            } else {
                vec![CHECKPOINT_REFS_PREFIX]
            };
            let command = GitCommand::new("StorageCleanup.listCheckpointRefs", &repository.cwd)
                .args(["for-each-ref", "--format=%(refname)"])
                .args(&patterns)
                .max_output(16 * 1024 * 1024);
            let listing = match checks.run(command).await {
                Ok(listing) => listing,
                Err(error) => {
                    tracing::warn!(%error, "checkpoint ref cleanup failed");
                    continue;
                }
            };
            let owners = repository
                .prefixes
                .iter()
                .filter_map(|prefix| owner_of_prefix.get(prefix))
                .filter_map(|(thread, _)| threads.get(thread).copied());
            let ids = lock_order(owners);
            let _hold = self
                .host
                .hold(Hold::Threads(&ids))
                .await
                .map_err(|e| e.to_string())?;
            let fresh = self.host.snapshot().await.map_err(|e| e.to_string())?;
            let current = expired_threads(&fresh);
            let prefixes: HashSet<&str> = repository
                .prefixes
                .iter()
                .copied()
                .filter(|prefix| {
                    owner_of_prefix
                        .get(prefix)
                        .is_some_and(|(thread, _)| current.contains_key(thread))
                })
                .collect();
            let owned: Vec<String> = prefixes.iter().map(|&p| p.to_owned()).collect();
            Checkpoints::new(self.git.clone())
                .remove_capture_indexes(&common, &owned)
                .await;
            let mut lines: Vec<&str> = listing.stdout.lines().collect();
            if listing.stdout_truncated {
                lines.pop();
            }
            let turn = |name: &str| {
                let number = name.strip_suffix("-start");
                let digits = number.unwrap_or(name);
                !digits.is_empty()
                    && digits.bytes().all(|b| b.is_ascii_digit())
                    && (digits == "0" || !digits.starts_with('0'))
                    && !(number.is_some() && digits == "0")
            };
            let refs: Vec<(&str, &str)> = lines
                .into_iter()
                .filter_map(|reference| {
                    let at = reference.rfind('/')? + 1;
                    let prefix = *prefixes.get(&reference[..at])?;
                    turn(&reference[at..]).then_some((prefix, reference))
                })
                .collect();
            if !refs.is_empty() {
                let input: String = refs
                    .iter()
                    .map(|(_, reference)| format!("delete {reference}\0\0"))
                    .collect();
                // A symbolic ref is removed itself, never the branch or tag it names.
                let command =
                    GitCommand::new("StorageCleanup.deleteCheckpointRefs", &repository.cwd)
                        .args(["update-ref", "--no-deref", "-z", "--stdin"])
                        .stdin(input);
                if let Err(error) = checks.run(command).await {
                    tracing::warn!(%error, "checkpoint ref cleanup failed");
                    continue;
                }
                tracing::info!(
                    count = refs.len(),
                    "storage cleanup removed checkpoint refs"
                );
            }
            // A cut off listing can hide refs of any scope; the next sweep lists what is left.
            if listing.stdout_truncated {
                continue;
            }
            cleaned.extend(repository.scopes.iter().filter(|scope| {
                owner_of_scope
                    .get(*scope)
                    .is_some_and(|thread| current.contains_key(thread))
            }));
            // Refs found here prove this repository held the scope.
            cleaned.extend(
                refs.iter()
                    .filter_map(|(prefix, _)| owner_of_prefix.get(prefix))
                    .map(|(_, scope)| *scope),
            );
        }
        if cleaned.is_empty() {
            return Ok(());
        }
        let ids = lock_order(
            cleaned
                .iter()
                .filter_map(|scope| owner_of_scope.get(scope))
                .filter_map(|thread| threads.get(thread).copied()),
        );
        let _hold = self
            .host
            .hold(Hold::Threads(&ids))
            .await
            .map_err(|e| e.to_string())?;
        let fresh = self.host.snapshot().await.map_err(|e| e.to_string())?;
        let current = expired_threads(&fresh);
        let scopes: Vec<String> = cleaned
            .into_iter()
            .filter(|scope| {
                owner_of_scope
                    .get(scope)
                    .is_some_and(|thread| current.contains_key(thread))
            })
            .map(str::to_owned)
            .collect();
        self.host
            .delete_checkpoint_scopes(&scopes)
            .await
            .map_err(|e| e.to_string())
    }

    fn leftovers_path(&self) -> PathBuf {
        self.paths.state_dir.join(LEFTOVERS)
    }

    /// Only a missing file is empty: an unreadable one may hold records a write would replace.
    fn read_leftovers(&self) -> Result<Vec<Leftover>, String> {
        match std::fs::read_to_string(self.leftovers_path()) {
            Ok(text) => serde_json::from_str(&text).map_err(|error| error.to_string()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
            Err(error) => Err(error.to_string()),
        }
    }

    fn write_leftovers(&self, leftovers: &[Leftover]) -> Result<(), String> {
        let path = self.leftovers_path();
        let written = if leftovers.is_empty() {
            match std::fs::remove_file(&path) {
                Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error),
                _ => Ok(()),
            }
        } else {
            files::pretty_json(&leftovers)
                .map_err(std::io::Error::from)
                .and_then(|bytes| files::write_atomic(&path, &bytes))
        };
        written.map_err(|error| error.to_string())
    }

    pub(super) async fn admin_dir(&self, worktree: &Path) -> Result<PathBuf, String> {
        let output = self
            .checks()
            .output(
                "StorageCleanup.worktreeAdminDir",
                worktree,
                ["rev-parse", "--absolute-git-dir"],
            )
            .await?;
        Ok(PathBuf::from(output.stdout.trim()))
    }

    /// Remembers `admin` if its checkout went and it did not.
    pub(super) fn note_leftover(&self, admin: &Path, entry: StorageCleanupReportEntry) {
        let named = admin.parent().and_then(Path::file_name);
        let gone = entry
            .path
            .as_deref()
            .is_some_and(|path| matches!(Path::new(path).try_exists(), Ok(false)));
        if named.is_none_or(|name| name != "worktrees") || !gone || !admin.exists() {
            return;
        }
        let written = self.read_leftovers().and_then(|mut leftovers| {
            leftovers.retain(|leftover| leftover.admin_dir != admin);
            leftovers.push(Leftover {
                admin_dir: admin.to_path_buf(),
                entry,
            });
            self.write_leftovers(&leftovers)
        });
        if let Err(error) = written {
            tracing::warn!(%error, "storage cleanup could not record leftover git metadata");
        }
    }

    async fn remove_leftover(&self, admin: &Path) -> Result<bool, String> {
        if admin
            .parent()
            .and_then(Path::file_name)
            .is_none_or(|name| name != "worktrees")
            || self.foreign.containing(admin).is_some()
        {
            return Err("it is not the metadata of a worktree".into());
        }
        // Pruning by hand frees the name, and a worktree made since may have taken it.
        if let Ok(gitdir) = std::fs::read_to_string(admin.join("gitdir")) {
            let git_file = admin.join(gitdir.trim());
            if exists(&git_file)?
                && let Some(checkout) = git_file.parent()
                && real_path(&self.admin_dir(checkout).await?)? == real_path(admin)?
            {
                return Ok(false);
            }
        }
        if std::fs::symlink_metadata(admin).is_ok_and(|m| m.is_symlink()) {
            return Err("it is a symbolic link".into());
        }
        std::fs::remove_dir_all(admin).map_err(|error| error.to_string())?;
        Ok(true)
    }

    pub(super) async fn retry_leftovers(&mut self) {
        let leftovers = match self.read_leftovers() {
            Ok(leftovers) => leftovers,
            Err(error) => {
                tracing::warn!(%error, "storage cleanup could not read leftover git metadata");
                self.entries.push(entry(
                    StorageCleanupReportEntryKind::Worktree,
                    StorageCleanupReportEntryOutcome::Failed,
                    format!(
                        "Could not read the record of leftover git metadata: {}",
                        inspect::first_line(&error)
                    ),
                    Some(&self.leftovers_path()),
                    None,
                    None,
                    None,
                ));
                return;
            }
        };
        let count = leftovers.len();
        let mut remaining = Vec::new();
        for leftover in leftovers {
            if matches!(leftover.admin_dir.try_exists(), Ok(false)) {
                continue;
            }
            let mut report = leftover.entry.clone();
            match self.remove_leftover(&leftover.admin_dir).await {
                Ok(false) => continue,
                Ok(true) => {
                    report.outcome = StorageCleanupReportEntryOutcome::Removed;
                    report.reason = "Deleted git metadata an earlier cleanup left behind".into();
                }
                Err(error) => {
                    tracing::warn!(%error, "storage cleanup failed for leftover git metadata");
                    report.outcome = StorageCleanupReportEntryOutcome::Failed;
                    report.reason = format!(
                        "Git metadata at {} could not be deleted: {}",
                        leftover.admin_dir.display(),
                        inspect::first_line(&error)
                    );
                    remaining.push(leftover);
                }
            }
            self.entries.push(report);
        }
        if remaining.len() != count
            && let Err(error) = self.write_leftovers(&remaining)
        {
            tracing::warn!(%error, "storage cleanup could not update leftover git metadata");
        }
    }

    /// Browser artifacts and rotated logs past their age.
    pub(super) async fn data_files(&mut self) {
        for (kind, days, root, label, singular) in [
            (
                StorageCleanupReportEntryKind::BrowserArtifacts,
                self.policy.browser_artifacts_after_days,
                self.paths.browser_artifacts_dir.clone(),
                "browser artifacts",
                "browser artifact",
            ),
            (
                StorageCleanupReportEntryKind::Logs,
                self.policy.logs_after_days,
                self.paths.logs_dir.clone(),
                "rotated logs",
                "rotated log",
            ),
        ] {
            let Some(days) = days else {
                continue;
            };
            let mut removed = (0u64, 0u64);
            let logs = kind == StorageCleanupReportEntryKind::Logs;
            let failure = self
                .clean_files(&root, days, logs, &mut removed)
                .await
                .err();
            let (count, bytes) = removed;
            let reason = match &failure {
                Some(error) => inspect::first_line(error),
                None if count == 0 => "No expired files".to_owned(),
                None => format!(
                    "Removed {count} {}",
                    if count == 1 { singular } else { label }
                ),
            };
            let outcome = match failure {
                Some(_) => StorageCleanupReportEntryOutcome::Failed,
                None if count == 0 => StorageCleanupReportEntryOutcome::Kept,
                None => StorageCleanupReportEntryOutcome::Removed,
            };
            let mut report = entry(kind, outcome, reason, None, None, None, None);
            if count > 0 {
                report.bytes = Some(number(bytes));
                report.files = Some(number(count));
            }
            self.entries.push(report);
        }
    }

    async fn clean_files(
        &mut self,
        root: &Path,
        days: u32,
        logs: bool,
        removed: &mut (u64, u64),
    ) -> Result<(), String> {
        if !exists(root)? {
            return Ok(());
        }
        // A symlinked parent is fine, a symlinked folder is not.
        let real = real_path(root)?;
        let (Some(parent), Some(name)) = (root.parent(), root.file_name()) else {
            return Ok(());
        };
        if paths::key(&real) != paths::key(&real_path(parent)?.join(name))
            || std::fs::symlink_metadata(root).is_ok_and(|m| m.is_symlink())
            || self.foreign.touching(&real).is_some()
        {
            return Ok(());
        }
        let doomed = if logs {
            let snapshot = self.host.snapshot().await.map_err(|e| e.to_string())?;
            deleted_logs(&snapshot, &real)
        } else {
            HashMap::new()
        };
        let before = self.now - i64::from(days) * DAY_MS;
        let expired = |metadata: &std::fs::Metadata| {
            metadata
                .modified()
                .is_ok_and(|at| epoch_millis(at) < before)
        };
        let mut owned_logs = Vec::new();
        let mut pending = vec![real.clone()];
        while let Some(directory) = pending.pop() {
            for target in inspect::read_dir(&directory)? {
                let owners = doomed.get(&paths::key(&target));
                let name = target.file_name().unwrap_or_default().to_string_lossy();
                let eligible = !logs || is_rotated(&name) || owners.is_some();
                let metadata =
                    std::fs::symlink_metadata(&target).map_err(|error| error.to_string())?;
                if metadata.is_symlink()
                    || (metadata.is_file() && !eligible)
                    || files::dunce_canonicalize(&target).ok().as_ref() != Some(&target)
                {
                    continue;
                }
                if metadata.is_dir() && logs {
                    pending.push(target);
                } else if metadata.is_file() && eligible && expired(&metadata) {
                    if owners.is_some() {
                        owned_logs.push(target);
                    } else if !self.remove_file(&target, &metadata, days, logs, removed)? {
                        return Ok(());
                    }
                }
            }
        }
        if owned_logs.is_empty() {
            return Ok(());
        }
        // Held so that importing the thread again cannot write to a log being removed.
        let ids: BTreeSet<String> = owned_logs
            .iter()
            .filter_map(|log| doomed.get(&paths::key(log)))
            .flatten()
            .cloned()
            .collect();
        let ids: Vec<String> = ids.into_iter().collect();
        let _hold = self
            .host
            .hold(Hold::Threads(&ids))
            .await
            .map_err(|e| e.to_string())?;
        let fresh = self.host.snapshot().await.map_err(|e| e.to_string())?;
        let current = deleted_logs(&fresh, &real);
        for target in owned_logs {
            // Owners new since the lock wait for the next sweep.
            let all_held = current
                .get(&paths::key(&target))
                .is_some_and(|owners| owners.iter().all(|owner| ids.contains(owner)));
            let Ok(metadata) = std::fs::symlink_metadata(&target) else {
                continue;
            };
            if all_held
                && metadata.is_file()
                && expired(&metadata)
                && files::dunce_canonicalize(&target).ok().as_ref() == Some(&target)
                && !self.remove_file(&target, &metadata, days, logs, removed)?
            {
                return Ok(());
            }
        }
        Ok(())
    }

    /// `false` once the setting that allowed this changed.
    fn remove_file(
        &self,
        target: &Path,
        metadata: &std::fs::Metadata,
        days: u32,
        logs: bool,
        removed: &mut (u64, u64),
    ) -> Result<bool, String> {
        let current: Policy = self.read_policy()?;
        let allowed = if logs {
            current.logs_after_days
        } else {
            current.browser_artifacts_after_days
        };
        if allowed != Some(days) {
            return Ok(false);
        }
        std::fs::remove_file(target).map_err(|error| format!("{}: {error}", target.display()))?;
        removed.0 += 1;
        removed.1 += metadata.len();
        Ok(true)
    }
}

/// Ends in `.log.N` or `.ndjson.N`.
fn is_rotated(name: &str) -> bool {
    name.rsplit_once('.').is_some_and(|(stem, number)| {
        !number.is_empty()
            && number.bytes().all(|b| b.is_ascii_digit())
            && (stem.ends_with(".log") || stem.ends_with(".ndjson"))
    })
}

/// The provider logs only deleted threads own, by path. A deleted thread's base log is never
/// rotated, so only this marks it as expired.
fn deleted_logs(snapshot: &Snapshot, logs_root: &Path) -> HashMap<PathBuf, Vec<String>> {
    let file = |thread: &Thread| {
        let name = thread.provider_log.as_deref()?;
        // A name, never a path.
        (Path::new(name).file_name()? == name)
            .then(|| paths::key(&logs_root.join("provider").join(name)))
    };
    // Ids that share a file name keep it while any of them is live.
    let live: HashSet<PathBuf> = snapshot
        .threads
        .iter()
        .filter(|thread| !thread.deleted)
        .filter_map(file)
        .collect();
    let mut logs: HashMap<PathBuf, Vec<String>> = HashMap::new();
    for thread in snapshot.threads.iter().filter(|thread| thread.deleted) {
        if let Some(path) = file(thread).filter(|path| !live.contains(path)) {
            logs.entry(path).or_default().push(thread.id.clone());
        }
    }
    logs
}
