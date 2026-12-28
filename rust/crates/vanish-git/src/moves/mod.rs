//! Moves a chat's git work to another computer as one git bundle: the commits no remote has, a
//! commit of the working tree, one of the staged version, one of changed files byte for byte, and
//! the branches of its subagents.
//!
//! Packing leaves the checkout as it is. Applying touches only the checkout it creates, moves an
//! existing branch only forward, runs no hook, and undoes what it did when a step fails.

mod apply;
mod capture;
mod error;
mod exact;
mod lfs;
mod no_hooks;
mod pack;
mod run;
mod snapshot;
mod submodules;
mod undo;

use std::path::{Path, PathBuf};
use std::sync::Arc;

pub use apply::{AppliedBranch, ApplyInput};
pub use capture::{Capture, Preview};
pub use error::{MoveError, StepCause};
pub use pack::{ExtraWork, PackInput, Package, PackedExtra, TrackedFolder};
pub use undo::Applied;

use crate::driver::KeyedLocks;
use crate::git::{EnvChanges, Git};
use no_hooks::hookless;
use run::Run;

/// A larger bundle is refused; the branch has to be pushed first.
pub const MAX_BUNDLE_BYTES: u64 = 50 * 1024 * 1024;

/// The most subagent branches one move carries.
pub const MAX_BRANCHES: usize = 500;

/// Starts the name of every branch a move makes for a subagent's work.
pub const MOVED_BRANCH_PREFIX: &str = "vanish/moved/";

/// Packs and applies moves. Clones share the lock that lets one move at a time claim branches and
/// worktrees of a repository.
#[derive(Debug, Clone)]
pub struct MoveGit {
    git: Git,
    locks: Arc<KeyedLocks<PathBuf>>,
}

impl MoveGit {
    #[must_use]
    pub fn new(git: Git) -> Self {
        Self {
            git,
            locks: Arc::default(),
        }
    }
}

/// The temporary refs a bundle is made from and fetched into.
#[derive(Debug, Clone)]
struct MoveRefs {
    snapshot: String,
    index: String,
    exact: String,
    branches: String,
}

impl MoveRefs {
    fn new(move_id: &str) -> Self {
        let name = |name: &str| format!("refs/vanish/moves/{move_id}/{name}");
        Self {
            snapshot: name("snapshot"),
            index: name("index"),
            exact: name("exact"),
            branches: name("branches"),
        }
    }

    /// Deletes those that exist.
    async fn delete(
        &self,
        run: Run<'_>,
        repository: &Path,
        env: &EnvChanges,
    ) -> Result<(), MoveError> {
        let changes: String = [&self.snapshot, &self.index, &self.exact, &self.branches]
            .into_iter()
            .map(|name| format!("delete {name}\0\0"))
            .collect();
        let delete = hookless(repository, ["update-ref", "-z", "--stdin"])
            .envs(env)
            .stdin(changes);
        run.run(delete).await.map(drop)
    }
}
