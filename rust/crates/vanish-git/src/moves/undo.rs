//! Taking an apply back out: after a failure or a cancel, for a caller whose own next step failed,
//! and after a crash.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use tokio::io::AsyncWriteExt as _;
use tokio_util::sync::CancellationToken;

use super::apply::{Target, checked_out_branches};
use super::error::MoveError;
use super::no_hooks::hookless;
use super::run::{Run, command};
use super::{MoveGit, MoveRefs};
use crate::checkpoint::parse_gitfile_target;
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
    worktree: Option<Checkout>,
}

#[derive(Debug)]
struct Checkout {
    path: PathBuf,
    move_id: String,
}

// In the worktree's own Git metadata, outside the tree the bundle can populate.
const OWNER: &str = "vanish-landing";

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
    /// Once the caller has committed its import, this checkout can never be taken back.
    pub async fn accept(self) {
        if let Some(checkout) = self.undo.worktree
            && let Some(marker) = checkout.marker(&self.undo.common_dir).await
            && let Err(error) = tokio::fs::remove_file(marker).await
        {
            tracing::warn!(%error, "could not clear the receipt of a committed checkout");
        }
    }

    /// Takes the checkout and the branch changes back out, for a caller that fails later. A
    /// branch that someone moved or checked out since stays as it is.
    pub async fn undo(self) {
        self.undo.run().await;
    }
}

impl Undo {
    pub(super) async fn record_checkout(
        &mut self,
        path: &Path,
        move_id: &str,
    ) -> Result<(), MoveError> {
        let marker = marker_path(path, &self.common_dir).await.ok_or_else(|| {
            MoveError::refused(
                "worktree",
                "Could not verify the new checkout's Git registration.",
            )
        })?;
        let written = async {
            let mut file = tokio::fs::File::create_new(marker).await?;
            file.write_all(move_id.as_bytes()).await?;
            file.flush().await
        };
        written
            .await
            .map_err(|error| MoveError::failed("worktree", error))?;
        self.worktree = Some(Checkout {
            path: path.to_owned(),
            move_id: move_id.to_owned(),
        });
        Ok(())
    }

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
        if let Some(checkout) = self.worktree.take()
            && let Ok(Some(worktree)) = listed_worktree(run, &self.root, &checkout.path).await
            && checkout.marker(&self.common_dir).await.is_some()
        {
            // A lock or a submodule can require the second --force.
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

/// Require both halves of the registration. A stale listing or a replacement directory
/// with a .git file that points at some other worktree is not sufficient.
async fn marker_path(path: &Path, common_dir: &Path) -> Option<PathBuf> {
    let path = path.to_owned();
    let worktrees = common_dir.join("worktrees");
    tokio::task::spawn_blocking(move || {
        let link = path.join(".git");
        if !std::fs::symlink_metadata(&path).ok()?.is_dir()
            || !std::fs::symlink_metadata(&link).ok()?.is_file()
        {
            return None;
        }
        let contents = std::fs::read_to_string(&link).ok()?;
        let target = path.join(parse_gitfile_target(&contents)?);
        let admin = dunce::canonicalize(target).ok()?;
        if admin.parent()? != dunce::canonicalize(worktrees).ok()? {
            return None;
        }
        let back = std::fs::read_to_string(admin.join("gitdir")).ok()?;
        let back = admin.join(back.trim_end_matches(['\r', '\n']));
        if dunce::canonicalize(back).ok()? != dunce::canonicalize(link).ok()? {
            return None;
        }
        Some(admin.join(OWNER))
    })
    .await
    .ok()?
}

impl Checkout {
    async fn marker(&self, common_dir: &Path) -> Option<PathBuf> {
        let marker = marker_path(&self.path, common_dir).await?;
        let info = tokio::fs::symlink_metadata(&marker).await.ok()?;
        (info.is_file()
            && info.len() == self.move_id.len() as u64
            && tokio::fs::read(&marker).await.ok()? == self.move_id.as_bytes())
        .then_some(marker)
    }
}

impl MoveGit {
    /// Removes the temporary refs and only a registered checkout still marked by this move.
    /// Older checkouts and incomplete registrations stay for review. Never touches a branch.
    pub async fn discard(&self, repo_root: &Path, worktree_path: &Path, move_id: &str) {
        let steady = CancellationToken::new();
        let run = Run::new(&self.git, &steady);
        // The reason is in the log.
        let Ok(target) = Target::open(run, repo_root).await else {
            return;
        };
        let mut undo = Undo::new(self, &target);
        undo.refs = Some(MoveRefs::new(move_id));
        undo.worktree = Some(Checkout {
            path: worktree_path.to_owned(),
            move_id: move_id.to_owned(),
        });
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
    let wanted = paths::real_path(path).await;
    // The first one is the repository's main checkout.
    for worktree in listed.into_iter().skip(1) {
        let found = paths::real_path(&worktree).await;
        if paths::is_within(&found, &wanted) && paths::is_within(&wanted, &found) {
            return Ok(Some(worktree));
        }
    }
    Ok(None)
}
