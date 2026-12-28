//! Why a chat's git work could not be packed or applied. The texts are shown to the user.

use std::io;
use std::path::PathBuf;

use super::MAX_BUNDLE_BYTES;
use crate::error::VcsError;

const MIB: u64 = 1024 * 1024;

/// Why git work did not move.
#[derive(Debug, thiserror::Error)]
pub enum MoveError {
    /// The branch, staging area or included files changed during the move.
    #[error("The checkout changed during the move. Review the files and move again.")]
    Changed,
    /// `cwd` has no commit to hand off.
    #[error("{} is not a git checkout with a commit.", .cwd.display())]
    NotARepository { cwd: PathBuf },
    /// The unpushed work is more than one bundle carries.
    #[error(
        "The unpushed work is {} MiB, over the {} MiB a handoff carries. Push the branch, then hand off again.",
        .bundle_bytes.div_ceil(MIB), MAX_BUNDLE_BYTES / MIB
    )]
    TooLarge { bundle_bytes: u64 },
    /// The checkout here lacks the commits the bundle builds on, even after fetching.
    #[error(
        "This checkout lacks the commits the handoff builds on, even after fetching. Push the branch where it came from, then hand off again."
    )]
    MissingBase,
    /// The checkout here lacks those commits, and a remote that may have them could not be fetched.
    #[error(
        "This checkout lacks the commits the handoff builds on, and fetching them from {remote} failed. {reason} Once that works, hand off again."
    )]
    BaseNotFetched {
        remote: String,
        reason: &'static str,
    },
    /// A carried subagent branch is checked out in another worktree here, at another commit.
    #[error(
        "{branch} is checked out in another worktree here and differs. Switch that checkout off it, then hand off again."
    )]
    BranchCheckedOut { branch: String },
    /// The branch here has commits the handed-off work lacks.
    #[error(
        "{branch} here has commits the handed-off work lacks. Reconcile the branches, then hand off again."
    )]
    BranchDiverged { branch: String },
    /// A git step failed, or left something other than what the move needs.
    #[error("{}", step_message(.step, .detail.as_deref()))]
    Step {
        step: String,
        detail: Option<String>,
        #[source]
        source: Option<Box<StepCause>>,
    },
    /// The caller cancelled; what was done has been taken back.
    #[error("The move was cancelled.")]
    Cancelled,
}

/// What a failed step ran into.
#[derive(Debug, thiserror::Error)]
pub enum StepCause {
    #[error(transparent)]
    Git(#[from] VcsError),
    #[error(transparent)]
    Io(#[from] io::Error),
}

fn step_message(step: &str, detail: Option<&str>) -> String {
    detail.map_or_else(|| format!("git {step} failed."), str::to_owned)
}

impl MoveError {
    /// A step that found something the move cannot carry or accept.
    pub(super) fn refused(step: &str, detail: impl Into<String>) -> Self {
        Self::Step {
            step: step.to_owned(),
            detail: Some(detail.into()),
            source: None,
        }
    }

    pub(super) fn failed(step: impl Into<String>, cause: impl Into<StepCause>) -> Self {
        Self::Step {
            step: step.into(),
            detail: None,
            source: Some(Box::new(cause.into())),
        }
    }
}
