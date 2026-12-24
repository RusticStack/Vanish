//! Taking an apply back out: after a failure or a cancel, for a caller whose own next step failed,
//! and after a crash.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use tokio_util::sync::CancellationToken;

use super::apply::{Target, checked_out_branches};
use super::error::MoveError;
use super::no_hooks::hookless;
use super::run::{Run, command};
use super::{MoveGit, MoveRefs};
use crate::driver::KeyedLocks;
use crate::git::{EnvChanges, Git};
use crate::paths;

/// What an apply has done so far. It is taken back in reverse, and never with the caller's
/// token: a cancel must not stop the cleaning up.
#[derive(Debug)]
pub(super) struct Undo {
    git: Git,
    locks: Arc<KeyedLocks<PathBuf>>,
    root: PathBuf,
    common_dir: PathBuf,
    env: EnvChanges,
    pub(super) refs: Option<MoveRefs>,
    pub(super) branches: Vec<BranchChange>,
    pub(super) worktree: Option<PathBuf>,
}

/// A branch that was created, or moved forward from `previous`.
#[derive(Debug)]
pub(super) struct BranchChange {
    /// The full ref name.
    pub(super) name: String,
    pub(super) previous: Option<String>,
    pub(super) commit: String,
}

/// An applied move.
#[derive(Debug)]
pub struct Applied {
    /// The branch the worktree is on; `None` when it is detached, as when another checkout here
    /// already has the branch.
    pub branch: Option<String>,
    pub(super) undo: Undo,
}

impl Applied {
    /// Takes the checkout and the branch changes back out, for a caller that fails later. A
    /// branch that someone moved or checked out since stays as it is.
    pub async fn undo(self) {
        self.undo.run().await;
    }
}

impl Undo {
    pub(super) fn new(moves: &MoveGit, target: &Target) -> Self {
        Self {
            git: moves.git.clone(),
            locks: Arc::clone(&moves.locks),
            root: target.root.clone(),
            common_dir: target.common_dir.clone(),
            env: target.env.clone(),
            refs: None,
            branches: Vec::new(),
            worktree: None,
        }
    }

    pub(super) async fn run(mut self) {
        if self.refs.is_none() && self.branches.is_empty() && self.worktree.is_none() {
            return;
        }
        let _claim = self.locks.get(self.common_dir.clone()).lock_owned().await;
        self.run_claimed().await;
    }

    /// Undoes everything while the caller holds the repository's lock. Failures are logged where
    /// git runs, and what is left can still be undone.
    pub(super) async fn run_claimed(&mut self) {
        let steady = CancellationToken::new();
        let git = self.git.clone();
        let run = Run::new(&git, &steady);
        if let Some(worktree) = self.worktree.take() {
            // Twice: git keeps a worktree locked that it was still creating when it was stopped.
            let remove = ["worktree", "remove", "--force", "--force"];
            let remove = hookless(&self.root, remove).arg(worktree).envs(&self.env);
            let _ = run.run(remove).await;
        }
        let changes = std::mem::take(&mut self.branches);
        if !changes.is_empty() {
            self.restore(run, changes).await;
        }
        self.delete_refs().await;
    }

    pub(super) async fn delete_refs(&mut self) {
        if let Some(refs) = self.refs.take() {
            let steady = CancellationToken::new();
            let run = Run::new(&self.git, &steady);
            let _ = refs.delete(run, &self.root, &self.env).await;
        }
    }

    async fn restore(&self, run: Run<'_>, changes: Vec<BranchChange>) {
        let Ok(checked_out) = checked_out_branches(run, &self.root).await else {
            return;
        };
        for change in changes.into_iter().rev() {
            if checked_out.contains(&change.name) {
                continue;
            }
            let update = hookless(&self.root, ["update-ref"]).envs(&self.env);
            // Only while it is where the apply left it.
            let update = match &change.previous {
                Some(previous) => update.args([&change.name, previous, &change.commit]),
                None => update.args(["-d", &change.name, &change.commit]),
            };
            let _ = run.run(update).await;
        }
    }
}

impl MoveGit {
    /// Cleans up after an apply that a crash cut off: removes the worktree with everything in it
    /// if git lists it, and the move's temporary refs. Best effort, and never touches a branch.
    pub async fn discard(&self, repo_root: &Path, worktree_path: &Path, move_id: &str) {
        let steady = CancellationToken::new();
        let run = Run::new(&self.git, &steady);
        // The reason is in the log.
        let Ok(target) = Target::open(run, repo_root).await else {
            return;
        };
        let mut undo = Undo::new(self, &target);
        undo.refs = Some(MoveRefs::new(move_id));
        undo.worktree = listed_worktree(run, &target.root, worktree_path)
            .await
            .unwrap_or_default();
        undo.run().await;
    }
}

/// The worktree at `path` as git spells it; `None` when git lists none there.
async fn listed_worktree(
    run: Run<'_>,
    repository: &Path,
    path: &Path,
) -> Result<Option<PathBuf>, MoveError> {
    let mut listed = Vec::new();
    let list = command(repository, ["worktree", "list", "--porcelain", "-z"]);
    run.records(list, 0, |field| {
        if let Some(worktree) = field.strip_prefix("worktree ") {
            listed.push(PathBuf::from(worktree));
        }
    })
    .await?;
    let wanted = resolved(path).await;
    // The first one is the repository's main checkout.
    for worktree in listed.into_iter().skip(1) {
        let found = resolved(&worktree).await;
        if paths::is_within(&found, &wanted) && paths::is_within(&wanted, &found) {
            return Ok(Some(worktree));
        }
    }
    Ok(None)
}

/// The real path, also of a folder that is gone while the one around it is there.
async fn resolved(path: &Path) -> PathBuf {
    match (path.parent(), path.file_name()) {
        (Some(parent), Some(name)) if !tokio::fs::try_exists(path).await.unwrap_or(false) => {
            paths::real_path(parent).await.join(name)
        }
        _ => paths::real_path(path).await,
    }
}
