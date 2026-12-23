//! What cleanup needs from the parts of the server that own chats, runs and terminals.

use std::future::Future;
use std::path::PathBuf;

#[derive(Debug, Clone, thiserror::Error)]
#[error("{0}")]
pub struct HostError(pub String);

pub type HostResult<T> = Result<T, HostError>;

#[derive(Debug, Clone, Default)]
pub struct Snapshot {
    pub projects: Vec<Project>,
    /// Every thread, deleted ones too.
    pub threads: Vec<Thread>,
    /// Working folders of provider sessions whose process is alive.
    pub live_session_dirs: Vec<PathBuf>,
    /// Terminals that are starting or running.
    pub terminals: Vec<Terminal>,
    /// Roots of task folders (several checkouts side by side). Cleanup leaves them alone.
    pub task_folders: Vec<PathBuf>,
}

#[derive(Debug, Clone)]
pub struct Project {
    pub id: String,
    pub workspace_root: PathBuf,
    pub deleted: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum PendingDeletion {
    /// The work a deletion starts has finished or was cancelled.
    #[default]
    None,
    Running,
    /// Failed work is never retried, so it does not clear by itself.
    Failed,
}

/// Times are milliseconds since 1970.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Thread {
    pub id: String,
    pub project_id: String,
    pub title: String,
    pub branch: Option<String>,
    pub worktree_path: Option<PathBuf>,
    /// The thread's status is one of idle, completed, interrupted, failed, cancelled or rolled
    /// back.
    pub at_rest: bool,
    pub active_run: bool,
    pub background_tasks: bool,
    pub pending_request: bool,
    pub queued_turn: bool,
    /// A run waits for a usage limit to reset and will continue by itself.
    pub held_for_limit_reset: bool,
    /// The latest of: created, last user message, last run requested, started, completed.
    pub activity_at: i64,
    pub updated_at: i64,
    pub settled_at: Option<i64>,
    /// The user marked the thread as not to be settled.
    pub kept_active: bool,
    pub pinned: bool,
    pub archived: bool,
    pub parent: Option<String>,
    pub root: String,
    pub subagent: bool,
    pub side_chat: bool,
    /// The thread this one was forked from at a run; it still shows that history.
    pub forked_from: Option<String>,
    pub deleted: bool,
    pub pending_deletion: PendingDeletion,
    pub settle_script_queued: bool,
    /// An enabled scheduled task runs in this thread.
    pub scheduled_task: bool,
    /// File name of the thread's provider log, in the provider logs folder.
    pub provider_log: Option<String>,
    pub checkpoint_scopes: Vec<CheckpointScope>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckpointScope {
    pub id: String,
    /// The ref folder of the scope, ending in `/`.
    pub ref_prefix: String,
    pub cwd: Option<PathBuf>,
    /// The scope records a repository of its own rather than the thread's checkout.
    pub repository_scoped: bool,
}

#[derive(Debug, Clone)]
pub struct Terminal {
    pub cwd: PathBuf,
    pub worktree_path: Option<PathBuf>,
}

/// What a removal must keep others out of while it runs.
#[derive(Debug, Clone, Copy)]
pub enum Hold<'a> {
    /// No provider session or terminal starts in this folder.
    Workspace(&'a std::path::Path),
    /// No command changes these threads. Given parents before children.
    Threads(&'a [String]),
}

#[derive(Debug, Clone)]
pub struct PullRequestQuery {
    pub cwd: PathBuf,
    /// The pull request of a branch, or else of a commit.
    pub branch: Option<String>,
    pub commit: Option<String>,
    /// A person asked, so a failed lookup is retried.
    pub manual: bool,
}

#[derive(Debug, Clone)]
pub struct PullRequest {
    pub merged: bool,
    pub head_ref: String,
    pub base_ref: String,
    pub head_sha: Option<String>,
    /// The server checked this pull request out onto the branch asked about, under another name.
    pub checked_out: bool,
}

pub trait Host: Send + Sync + 'static {
    /// Released when dropped.
    type Guard: Send;

    fn snapshot(&self) -> impl Future<Output = HostResult<Snapshot>> + Send;

    fn hold(&self, hold: Hold<'_>) -> impl Future<Output = HostResult<Self::Guard>> + Send;

    fn pull_request(
        &self,
        query: &PullRequestQuery,
    ) -> impl Future<Output = HostResult<Option<PullRequest>>> + Send;

    /// A checkout changed branch or was removed: reconcile the thread and refresh Git status.
    fn worktree_changed(&self, path: &std::path::Path) -> impl Future<Output = ()> + Send;

    /// Deletes the records of checkpoint scopes of deleted threads, with their checkpoints.
    fn delete_checkpoint_scopes(
        &self,
        ids: &[String],
    ) -> impl Future<Output = HostResult<()>> + Send;
}
