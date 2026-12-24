//! Checking a thread's worktree out again after it was removed, after
//! `restoreMissingWorktree.ts`. Everything here blocks.

use std::collections::HashSet;
use std::fs;
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};

use sha2::{Digest, Sha256};
use vanish_contracts::{ProjectId, TaskFolder};

use crate::lease::Leases;
use crate::paths;
use crate::taskfolders::{
    Checkout, Claimed, Failure, NewWorktree, ProjectCommands, TaskFolders, TaskHost, Worktrees,
    real_location,
};
use crate::types::Cancel;

/// `git worktree remove` skips pnpm junctions on Windows, leaving these without a checkout.
const LEFTOVERS: [&str; 2] = ["node_modules", ".next"];
/// In the worktree's Git admin folder: it outlasts a restart and leaves with the worktree.
const PENDING_SUBMODULES: &str = "vanish-submodules-pending";

#[derive(Debug, Clone, thiserror::Error)]
pub enum RestoreError {
    #[error("Could not recreate the worktree for branch '{branch}' at {path}.")]
    Recreate {
        path: String,
        branch: String,
        cause: String,
    },
    #[error(
        "Could not recreate branch '{branch}' at {path}: the project workspace has no commit to start it from."
    )]
    NoBase { path: String, branch: String },
    #[error("{0}")]
    Blocked(String),
}

#[derive(Debug, Clone)]
pub struct RestoreThread {
    pub project_id: ProjectId,
    pub worktree_path: Option<String>,
    pub branch: Option<String>,
    /// From the thread's link origin.
    pub commands: ProjectCommands,
}

fn resolve(path: &str) -> String {
    paths::absolute(path).unwrap_or_else(|_| path.to_owned())
}

fn exists(path: &str) -> bool {
    fs::metadata(path).is_ok()
}

/// Only folders holding nothing but leftovers are cleared, never user files.
fn is_leftover(path: &str) -> bool {
    if Path::new(path).join(".git").exists() {
        return false;
    }
    let Ok(mut entries) = fs::read_dir(path) else {
        return false;
    };
    entries.all(|entry| {
        entry.is_ok_and(|entry| {
            let name = entry.file_name();
            LEFTOVERS.iter().any(|leftover| name == *leftover)
                && fs::metadata(entry.path()).is_ok_and(|info| info.is_dir())
        })
    })
}

fn is_removed(path: &str) -> bool {
    match Path::new(path).try_exists() {
        Ok(true) => is_leftover(path),
        Ok(false) => true,
        Err(_) => false,
    }
}

/// The folder itself stays: Windows cannot remove one that is still a process's cwd.
fn clear_leftovers(path: &str) -> std::io::Result<()> {
    for entry in fs::read_dir(path)? {
        let entry = entry?;
        // Neither call follows a link.
        if entry.file_type()?.is_dir() {
            fs::remove_dir_all(entry.path())?;
        } else {
            fs::remove_file(entry.path()).or_else(|_| fs::remove_dir(entry.path()))?;
        }
    }
    Ok(())
}

fn submodules_mark(worktree: &str) -> Option<String> {
    let pointer = fs::read_to_string(paths::join(worktree, ".git")).ok()?;
    let target = pointer
        .strip_prefix("gitdir: ")?
        .trim_end_matches(['\r', '\n']);
    (!target.is_empty()).then(|| paths::join(&paths::resolve(worktree, target), PENDING_SUBMODULES))
}

fn write_submodules_mark(worktree: &str) -> Option<String> {
    let mark = submodules_mark(worktree)?;
    fs::write(&mark, "")
        .inspect_err(|error| tracing::warn!(%error, worktree, "submodules not marked pending"))
        .ok()?;
    Some(mark)
}

pub struct Restorer {
    git: Arc<dyn Worktrees>,
    host: Arc<dyn TaskHost>,
    tasks: Arc<TaskFolders>,
    leases: Leases,
    /// Where threads without a project keep their folders.
    scratch_root: String,
    pending_setup: String,
    running: Mutex<HashSet<String>>,
    /// Markers that could not be written.
    unwritten: Mutex<HashSet<String>>,
}

/// Held while a checkout's setup runs.
pub struct SetupRun<'a> {
    restorer: &'a Restorer,
    key: String,
}

impl Drop for SetupRun<'_> {
    fn drop(&mut self) {
        lock(&self.restorer.running).remove(&self.key);
    }
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Restorer {
    #[must_use]
    pub fn new(
        git: Arc<dyn Worktrees>,
        host: Arc<dyn TaskHost>,
        tasks: Arc<TaskFolders>,
        leases: Leases,
        scratch_root: String,
        state_dir: &str,
    ) -> Self {
        Self {
            git,
            host,
            tasks,
            leases,
            scratch_root,
            pending_setup: paths::join(state_dir, "pending-worktree-setup"),
            running: Mutex::default(),
            unwritten: Mutex::default(),
        }
    }

    fn setup_marker(&self, worktree: &str) -> String {
        let hash = Sha256::digest(resolve(worktree).as_bytes());
        let name: String = hash.iter().map(|byte| format!("{byte:02x}")).collect();
        paths::join(&self.pending_setup, &name)
    }

    /// Kept on disk until setup succeeds, so a failed or restarted setup runs again.
    pub fn mark_setup_pending(&self, worktree: &str) {
        let written = fs::create_dir_all(&self.pending_setup)
            .and_then(|()| fs::write(self.setup_marker(worktree), ""));
        if let Err(error) = written {
            tracing::warn!(%error, worktree, "failed to record pending worktree setup");
            lock(&self.unwritten).insert(resolve(worktree));
        }
    }

    fn is_setup_pending(&self, worktree: &str) -> bool {
        lock(&self.unwritten).contains(&resolve(worktree)) || exists(&self.setup_marker(worktree))
    }

    /// Whether a recreated checkout still needs its setup and none is running.
    #[must_use]
    pub fn pending_setup(&self, worktree: &str) -> bool {
        !lock(&self.running).contains(&resolve(worktree)) && self.is_setup_pending(worktree)
    }

    /// The right to run a checkout's setup, so threads sharing it run it once. `recreated`
    /// gives it even when the marker could not be written.
    #[must_use]
    pub fn begin_setup(&self, worktree: &str, recreated: bool) -> Option<SetupRun<'_>> {
        let key = resolve(worktree);
        if !lock(&self.running).insert(key.clone()) {
            return None;
        }
        let run = SetupRun {
            restorer: self,
            key,
        };
        (recreated || self.is_setup_pending(worktree)).then_some(run)
    }

    /// A marker left behind would rerun setup, so this fails instead.
    pub fn setup_done(&self, worktree: &str) -> std::io::Result<()> {
        match fs::remove_file(self.setup_marker(worktree)) {
            Ok(()) => {}
            // A file where the folder belongs means there is no marker.
            Err(error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
                ) => {}
            Err(error) => return Err(error),
        }
        lock(&self.unwritten).remove(&resolve(worktree));
        Ok(())
    }

    /// Whether git may be asked to recreate `worktree`: paths come from clients.
    #[must_use]
    pub fn is_managed_worktree(&self, worktree: &str) -> bool {
        if !paths::is_absolute(worktree)
            || paths::is_network_path(worktree)
            || resolve(worktree) != worktree
        {
            return false;
        }
        let candidate = real_location(worktree);
        self.host
            .managed_worktree_directories()
            .iter()
            .map(|root| real_location(root))
            .filter(|root| !paths::is_root(root))
            .any(|root| {
                paths::relative_within(&root, &candidate).is_some_and(|relative| {
                    let segments: Vec<&str> = relative.split(['/', '\\']).collect();
                    segments.len() == 2 && segments.iter().all(|s| !s.is_empty() && *s != "..")
                })
            })
    }

    /// The checkout of a thread that is gone or holds only leftovers, which restoring would
    /// check out again.
    #[must_use]
    pub fn find_removed(&self, thread: &RestoreThread) -> Option<String> {
        let worktree = thread.worktree_path.as_deref()?;
        thread.branch.as_ref()?;
        let Some(folder) = self.tasks.find(worktree).ok().flatten() else {
            return (is_removed(worktree) && self.is_managed_worktree(worktree))
                .then(|| worktree.to_owned());
        };
        // A plain project folder may hold nothing but its repositories' links.
        if !folder.project_is_worktree
            && Path::new(&folder.project_path)
                .try_exists()
                .is_ok_and(|there| !there)
        {
            return Some(folder.project_path);
        }
        folder
            .project_is_worktree
            .then_some(&folder.project_path)
            .into_iter()
            .chain(folder.repositories.iter().map(|r| &r.worktree_path))
            .find(|path| is_removed(path))
            .cloned()
    }

    /// Puts a thread's missing worktree back.
    pub fn restore(&self, thread: &RestoreThread) -> Result<(), RestoreError> {
        let _lease = thread
            .worktree_path
            .as_deref()
            .map(|path| self.leases.workspace(&resolve(path)));
        self.restore_leased(thread)
    }

    /// [`Self::restore`] for a caller already holding the worktree's workspace lease.
    pub fn restore_leased(&self, thread: &RestoreThread) -> Result<(), RestoreError> {
        let Some(worktree) = thread.worktree_path.as_deref() else {
            return Ok(());
        };
        let recreated = match thread.branch.as_deref() {
            None => {
                self.recreate_scratch_folder(thread, worktree);
                false
            }
            Some(branch) => match self.tasks.find(worktree).ok().flatten() {
                Some(folder) => self.restore_task_folder(thread, &folder, worktree, branch)?,
                None => self.restore_worktree(thread, worktree, branch)?,
            },
        };
        if recreated {
            self.mark_setup_pending(worktree);
        }
        Ok(())
    }

    /// Storage cleanup prunes idle folders of threads without a project, which have no
    /// branch. Only an empty folder directly inside their own root comes back.
    fn recreate_scratch_folder(&self, thread: &RestoreThread, folder: &str) {
        if resolve(folder) != folder || Path::new(folder).try_exists().unwrap_or(true) {
            return;
        }
        let Ok(Some(project)) = self.host.project(&thread.project_id) else {
            return;
        };
        let parent = paths::parent(folder);
        let root = &self.scratch_root;
        let real_root = paths::real_path(root).unwrap_or_else(|_| root.clone());
        if parent != resolve(&project.workspace_root) || (parent != *root && parent != real_root) {
            return;
        }
        tracing::warn!(folder, "recreating missing scratch folder");
        // Turn start reports a folder that is still missing.
        if let Err(error) = fs::create_dir_all(folder) {
            tracing::warn!(%error, folder, "could not recreate it");
        }
    }

    /// A failed hook can leave a usable checkout, whose setup is then still to run.
    fn mark_retained(&self, worktree: &str) {
        if Path::new(worktree).join(".git").exists() {
            self.mark_setup_pending(worktree);
        }
    }

    fn finish_submodules(&self, repository: &str, worktree: &str) -> Result<(), Failure> {
        let Some(mark) = submodules_mark(worktree).filter(|mark| exists(mark)) else {
            return Ok(());
        };
        tracing::warn!(worktree, "finishing an interrupted worktree checkout");
        self.git.update_submodules(repository, worktree)?;
        let _ = fs::remove_file(mark);
        Ok(())
    }

    fn restore_task_folder(
        &self,
        thread: &RestoreThread,
        folder: &TaskFolder,
        worktree: &str,
        branch: &str,
    ) -> Result<bool, RestoreError> {
        // An empty plain project folder lost only its repositories: it counts only when gone.
        let gone = || {
            if folder.project_is_worktree {
                is_removed(worktree)
            } else {
                !Path::new(worktree).try_exists().unwrap_or(true)
            }
        };
        let removed = gone();
        let wrap = |path: &str, cause: String| RestoreError::Recreate {
            path: path.to_owned(),
            branch: branch.to_owned(),
            cause,
        };
        let no_base = Mutex::new(None);
        let failed_at = Mutex::new(None);
        let commands = thread.commands;
        let permission = move || commands;
        let restored = self
            .tasks
            .restore(folder, branch, &permission, &|checkout: &Checkout| {
                tracing::warn!(
                    worktree = checkout.worktree_path,
                    branch,
                    "recreating missing worktree"
                );
                let path = &checkout.worktree_path;
                let result = if is_leftover(path) {
                    clear_leftovers(path).map_err(|e| wrap(path, e.to_string()))
                } else {
                    Ok(())
                }
                .and_then(|()| self.recreate(&checkout.repository_path, path, branch));
                result.map_err(|error| {
                    let detail = error.to_string();
                    match &error {
                        RestoreError::NoBase { .. } => *lock(&no_base) = Some(error.clone()),
                        _ => *lock(&failed_at) = Some(error.clone()),
                    }
                    Failure::new(detail)
                })
            });
        let result = match restored {
            Ok(()) => {
                let project = folder
                    .project_is_worktree
                    .then_some((&folder.project_root, &folder.project_path));
                project
                    .into_iter()
                    .chain(
                        folder
                            .repositories
                            .iter()
                            .map(|r| (&r.repository_path, &r.worktree_path)),
                    )
                    .try_for_each(|(repository, path)| {
                        self.finish_submodules(repository, path)
                            .map_err(|cause| wrap(worktree, cause.detail))
                    })
            }
            Err(cause) => {
                let recreate = lock(&no_base).take().or_else(|| lock(&failed_at).take());
                Err(recreate.unwrap_or_else(|| {
                    if cause.detail.ends_with("Move it away and try again.") {
                        RestoreError::Blocked(cause.detail)
                    } else {
                        wrap(worktree, cause.detail)
                    }
                }))
            }
        };
        if let Err(error) = result {
            if removed {
                self.mark_retained(worktree);
            }
            return Err(error);
        }
        // Setup ran in the thread's own folder, so only that coming back needs it again.
        Ok(removed && !gone() && matches!(self.host.project(&thread.project_id), Ok(Some(_))))
    }

    fn restore_worktree(
        &self,
        thread: &RestoreThread,
        worktree: &str,
        branch: &str,
    ) -> Result<bool, RestoreError> {
        let there = Path::new(worktree).try_exists().unwrap_or(true);
        let leftover = there && is_leftover(worktree);
        let pending =
            there && !leftover && submodules_mark(worktree).is_some_and(|mark| exists(&mark));
        if (there && !leftover && !pending) || !self.is_managed_worktree(worktree) {
            return Ok(false);
        }
        let Ok(Some(project)) = self.host.project(&thread.project_id) else {
            return Ok(false);
        };
        let wrap = |cause: String| RestoreError::Recreate {
            path: worktree.to_owned(),
            branch: branch.to_owned(),
            cause,
        };
        if pending {
            self.finish_submodules(&project.workspace_root, worktree)
                .map_err(|cause| wrap(cause.detail))?;
            return Ok(true);
        }
        tracing::warn!(worktree, branch, "recreating missing worktree");
        let cleared = if leftover {
            clear_leftovers(worktree).map_err(|e| wrap(e.to_string()))
        } else {
            Ok(())
        };
        cleared
            .and_then(|()| self.recreate(&project.workspace_root, worktree, branch))
            .inspect_err(|_| self.mark_retained(worktree))?;
        Ok(true)
    }

    /// Where a branch that exists nowhere starts again.
    fn recreate_base(
        &self,
        cwd: &str,
        remote: Option<&str>,
    ) -> Result<Option<(String, Option<String>)>, Failure> {
        if let Some(current) = self.git.current_branch(cwd) {
            let name = format!("refs/heads/{current}");
            if self.git.has_commit(cwd, &name)? {
                return Ok(Some((name.clone(), Some(name))));
            }
        }
        if let Some(remote) = remote {
            let head = format!("refs/remotes/{remote}/HEAD");
            if self.git.has_commit(cwd, &head)? {
                // From the commit, so the thread's branch does not track the default branch.
                let commit = self.git.remote_tracking_commit(cwd, "HEAD", remote)?;
                return Ok(Some((commit, Some(head))));
            }
        }
        Ok(self
            .git
            .has_commit(cwd, "HEAD")?
            .then(|| ("HEAD".to_owned(), None)))
    }

    fn recreate(&self, cwd: &str, worktree: &str, branch: &str) -> Result<(), RestoreError> {
        let wrap = |cause: Failure| RestoreError::Recreate {
            path: worktree.to_owned(),
            branch: branch.to_owned(),
            cause: cause.detail,
        };
        self.git.prune_worktrees(cwd).map_err(wrap)?;
        let local = self.git.local_branches(cwd).map_err(wrap)?;
        let (ref_name, new_ref_name, base_ref_name) = if local.iter().any(|b| b == branch) {
            (branch.to_owned(), None, None)
        } else {
            let remote = self.git.primary_remote(cwd);
            // A push keeps the tracking ref current, so this reads it without fetching.
            match self.git.published_branch_ref(cwd, branch).map_err(wrap)? {
                Some(pushed) => (pushed, Some(branch), None),
                None => {
                    let base = self.recreate_base(cwd, remote.as_deref()).map_err(wrap)?;
                    let Some((ref_name, base_ref)) = base else {
                        return Err(RestoreError::NoBase {
                            path: worktree.to_owned(),
                            branch: branch.to_owned(),
                        });
                    };
                    (ref_name, Some(branch), base_ref)
                }
            }
        };
        let mut mark = None;
        let made = self.git.create_worktree(
            &NewWorktree {
                repository: cwd,
                ref_name: &ref_name,
                new_ref_name,
                base_ref_name: base_ref_name.as_deref(),
                path: worktree,
            },
            &Cancel::default(),
            &mut |claimed| {
                if claimed == Claimed::Worktree {
                    mark = write_submodules_mark(worktree);
                }
            },
        );
        match made {
            Ok(()) => {
                if let Some(mark) = mark {
                    let _ = fs::remove_file(mark);
                }
                Ok(())
            }
            Err(cause) => {
                // A failed hook can leave the worktree before it was claimed.
                if mark.is_none() {
                    write_submodules_mark(worktree);
                }
                Err(wrap(cause))
            }
        }
    }
}
