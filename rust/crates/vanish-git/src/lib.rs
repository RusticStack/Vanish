//! The git layer: repositories, status, refs, worktrees, diffs, commits, sync with remotes and
//! checkpoints, all through the user's `git`.

pub mod binary_format;
pub mod branch_name;
pub mod branches;
pub mod broadcaster;
pub mod checkout_guard;
pub mod checkpoint;
pub mod collate;
pub mod commit;
mod decode;
pub mod driver;
pub mod error;
pub mod exec;
pub mod git;
pub mod homes;
pub mod hooks;
mod included;
pub mod lfs;
pub mod mirrors;
pub mod moves;
mod paths;
pub mod process;
pub mod push;
pub mod refs;
pub mod remote_url;
pub mod repo;
pub mod review;
pub mod stacked;
pub mod status;
pub mod sync;
pub mod text;
mod trace2;
mod vanish_project;
pub mod worktree;

pub use driver::{DriverError, DriverPaths, GitDriver};
pub use error::{GitCommandError, GitFailureReason, VcsError};
pub use exec::CommitDriver;
pub use git::{Git, GitCommand, GitOptions, GitOutput};
pub use hooks::HookPolicy;
pub use paths::{quote_git_path, unquote_git_path};
