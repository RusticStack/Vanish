//! Folders in the managed places that no thread uses. They are only reported, never removed.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use vanish_contracts::{StorageCleanupReportEntryKind, StorageCleanupReportEntryOutcome};

use super::host::{Host, Snapshot};
use super::inspect::{is_linked_worktree, read_dir};
use super::measure::{Walk, measure};
use super::{Sweep, entry};
use crate::{files, ownership::epoch_millis, paths};

/// A new folder may belong to a thread that is still being made.
const GRACE_MS: i64 = 60 * 60 * 1000;
const MEASURE_BUDGET: Duration = Duration::from_secs(30);

/// Real folders in `parent`; links are not followed.
fn folders(parent: &Path) -> Vec<PathBuf> {
    read_dir(parent)
        .unwrap_or_default()
        .into_iter()
        .filter(|path| {
            std::fs::symlink_metadata(path).is_ok_and(|m| m.is_dir())
                && files::dunce_canonicalize(path)
                    .is_ok_and(|real| paths::key(&real) == paths::key(path))
        })
        .collect()
}

fn git_root(path: &Path) -> Option<PathBuf> {
    path.ancestors()
        .find(|folder| folder.join(".git").exists())
        .map(Path::to_path_buf)
}

impl<H: Host> Sweep<'_, H> {
    pub(super) async fn orphans(
        &mut self,
        roots: &[PathBuf],
        snapshot: &Snapshot,
        scratch_root: Option<&Path>,
    ) {
        let referenced: HashSet<PathBuf> = snapshot
            .threads
            .iter()
            .filter_map(|thread| thread.worktree_path.as_deref())
            .map(paths::key)
            .collect();
        let mut above = HashSet::new();
        let roots_keys: Vec<PathBuf> = roots.iter().map(|root| paths::key(root)).collect();
        for path in &referenced {
            for folder in path.ancestors().skip(1) {
                if !roots_keys
                    .iter()
                    .any(|root| folder.starts_with(root) && folder != root)
                {
                    break;
                }
                above.insert(folder.to_path_buf());
            }
        }
        let projects: Vec<PathBuf> = snapshot
            .projects
            .iter()
            .filter(|project| project.workspace_root.exists())
            .map(|project| paths::key(&project.workspace_root))
            .collect();
        // Inside a project, other than one holding the whole managed folder.
        let in_project = |target: &Path, root: &Path| {
            let (target, root) = (paths::key(target), paths::key(root));
            projects.iter().any(|project| {
                !(root.starts_with(project) && root != *project) && target.starts_with(project)
            })
        };

        let now = self.now;
        let foreign = self.foreign;
        let mut found: Vec<(PathBuf, &'static str)> = Vec::new();
        let mut seen = HashSet::new();
        let mut report = |folder: &Path, scratch: bool| {
            let key = paths::key(folder);
            if referenced.contains(&key)
                || above.contains(&key)
                || projects.iter().any(|project| project.starts_with(&key))
                || foreign.touching(&key).is_some()
                || !seen.insert(key)
            {
                return;
            }
            let fresh = std::fs::metadata(folder)
                .and_then(|m| m.modified())
                .is_ok_and(|at| epoch_millis(at) > now - GRACE_MS);
            if fresh {
                return;
            }
            let linked = is_linked_worktree(folder).unwrap_or(false);
            let reason = if linked {
                "No thread uses this worktree"
            } else if scratch {
                "No thread uses this folder"
            } else {
                "No thread uses this folder, and it isn't a git worktree"
            };
            found.push((folder.to_path_buf(), reason));
        };

        // Worktrees sit at <root>/<repository>/<branch> or <root>/<name>.
        let mut plain = Vec::new();
        for root in roots {
            for first in folders(root) {
                if in_project(&first, root) || referenced.contains(&paths::key(&first)) {
                    continue;
                }
                if first.join(".git").exists() {
                    if is_linked_worktree(&first).unwrap_or(false) {
                        report(&first, false);
                    }
                    continue;
                }
                for folder in folders(&first) {
                    if in_project(&folder, root) {
                        continue;
                    }
                    if folder.join(".git").exists() {
                        report(&folder, false);
                    } else {
                        plain.push((folder, root.clone()));
                    }
                }
            }
        }
        // Worktrees can sit deeper inside a plain folder; the projects' Git knows them.
        let mut registered = Vec::new();
        if !plain.is_empty() {
            let repositories: HashSet<PathBuf> = projects
                .iter()
                .filter_map(|project| git_root(project))
                .collect();
            let inside: Vec<PathBuf> = plain.iter().map(|(folder, _)| paths::key(folder)).collect();
            let include = move |worktree: &Path| {
                let worktree = paths::key(worktree);
                inside
                    .iter()
                    .any(|folder| worktree.starts_with(folder) && worktree != *folder)
            };
            for repository in repositories {
                if let Ok(paths) = self
                    .driver
                    .list_worktree_paths(&repository, Some(&include), self.cancel)
                    .await
                {
                    registered.extend(paths);
                }
            }
        }
        for (folder, root) in &plain {
            let folder_key = paths::key(folder);
            let nested: Vec<&PathBuf> = registered
                .iter()
                .filter(|worktree| {
                    paths::key(worktree).starts_with(&folder_key)
                        && !in_project(worktree, root)
                        && is_linked_worktree(worktree).unwrap_or(false)
                })
                .collect();
            if nested.is_empty() {
                report(folder, false);
            }
            for worktree in nested {
                report(worktree, false);
            }
        }
        if let Some(scratch_root) = scratch_root {
            for folder in folders(scratch_root) {
                report(&folder, true);
            }
        }

        self.measure_orphans(&found).await;
        for (path, reason) in found {
            let bytes = self.memory.orphan_sizes.get(&path).copied().flatten();
            self.entries.push(entry(
                StorageCleanupReportEntryKind::Worktree,
                StorageCleanupReportEntryOutcome::Kept,
                reason.to_owned(),
                Some(&path),
                None,
                None,
                bytes,
            ));
        }
    }

    /// Sizes within a time budget: unknown folders first, known ones again when a person asks.
    async fn measure_orphans(&mut self, found: &[(PathBuf, &'static str)]) {
        let present: HashMap<&PathBuf, ()> = found.iter().map(|(path, _)| (path, ())).collect();
        self.memory
            .orphan_sizes
            .retain(|path, _| present.contains_key(path));
        let (known, unknown): (Vec<&PathBuf>, Vec<&PathBuf>) = found
            .iter()
            .map(|(path, _)| path)
            .partition(|path| self.memory.orphan_sizes.contains_key(*path));
        let again = if self.manual { known } else { Vec::new() };
        let deadline = Instant::now() + MEASURE_BUDGET;
        for (index, path) in unknown.into_iter().chain(again).enumerate() {
            // The first folder always gets a full walk, so every sweep makes progress.
            if index > 0 && Instant::now() >= deadline {
                break;
            }
            let until = if index == 0 {
                Instant::now() + MEASURE_BUDGET
            } else {
                deadline
            };
            let measured = measure(self.checks(), path, Walk::Size, Some(until)).await;
            self.memory
                .orphan_sizes
                .insert(path.clone(), measured.bytes);
        }
    }
}
