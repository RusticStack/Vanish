//! The git layer: repositories, status, refs, worktrees, diffs, commits, sync with remotes and
//! checkpoints, all through the user's `git`.

pub mod binary_format;
pub mod checkpoint;
pub mod collate;
pub mod error;
pub mod git;
mod paths;
mod process;
pub mod repo;

pub use error::{GitCommandError, GitFailureReason, VcsError};
pub use git::{Git, GitCommand, GitOptions, GitOutput, Lane};
pub use paths::{quote_git_path, unquote_git_path};
