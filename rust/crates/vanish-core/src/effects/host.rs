//! What effects need from the parts of the server outside this crate. The server implements
//! it; tests use a double.

use vanish_contracts::{ModelSelection, OrchestrationV2AppThread, ProviderInstanceId, ThreadId};

use crate::model::{BoxFuture, Error, ProjectRecord};
use vanish_contracts::{ChatAttachment, ProjectId};

/// A lease held until it is dropped.
pub type Hold = Box<dyn Send>;

/// Why a turn cannot start in its workspace.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceFailure {
    /// `worktree-recreate-failure`, `worktree-setup-failure`, `compact-without-workspace`.
    pub signal: &'static str,
    pub title: String,
    pub message: String,
    pub code: Option<String>,
}

/// A repository inside a thread's workspace that gets checkpoints of its own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepositoryFolder {
    pub path: String,
    pub name: String,
    /// Where it sits in the project; the path when not given.
    pub repository_path: Option<String>,
}

/// How a server command typed as a message ended (provider sign-out).
pub type PromptCommandResult = Result<(), String>;

/// What a title is made from. The host picks the model and instructions from the settings and
/// runs the provider's own program once.
#[derive(Debug, Clone)]
pub struct TitleRequest {
    pub thread_id: ThreadId,
    pub project_id: ProjectId,
    pub project_title: String,
    pub cwd: String,
    pub message: String,
    pub attachments: Vec<ChatAttachment>,
    /// The thread's own model: its account may stand in when the one chosen for titles cannot
    /// run, and no other may.
    pub model_selection: ModelSelection,
    pub previous_title: Option<String>,
    /// The title and history a fork came from.
    pub fork_source: Option<TitleForkSource>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TitleForkSource {
    pub title: String,
    pub history: String,
}

pub trait Host: Send + Sync + 'static {
    /// Called only for a delegated start, after returning its place in the turns lane.
    fn wait_for_delegation(&self) -> BoxFuture<'_, ()> {
        Box::pin(async {})
    }

    fn background_busy(&self) -> BoxFuture<'_, bool> {
        Box::pin(async { false })
    }

    /// One title from one short run of the provider's program: every call is a model call. The
    /// error is what the program said.
    fn generate_title<'a>(
        &'a self,
        request: &'a TitleRequest,
    ) -> BoxFuture<'a, Result<String, String>>;

    /// Leases for a turn that is starting in `cwd`: restores and local git changes wait, and
    /// storage cleanup leaves the folder alone. `project` is given when the thread works in
    /// the project's own checkout.
    fn lease_turn_start<'a>(
        &'a self,
        cwd: &'a str,
        project: Option<&'a ProjectRecord>,
    ) -> BoxFuture<'a, Hold>;

    /// Whether git may be asked to recreate this worktree: paths come from clients.
    fn is_managed_worktree(&self, worktree: &str) -> bool;

    /// Leases for a rewind in a worktree; with `restores_files` turn starts there wait too.
    fn lease_rollback<'a>(&'a self, worktree: &'a str, restores_files: bool)
    -> BoxFuture<'a, Hold>;

    /// Recreates a thread's removed worktree and runs its setup script once. With `compaction`
    /// a removed worktree is not recreated: the request fails instead.
    fn prepare_workspace<'a>(
        &'a self,
        thread: &'a OrchestrationV2AppThread,
        compaction: bool,
    ) -> BoxFuture<'a, Result<(), WorkspaceFailure>>;

    /// Recheck a moved instruction before opening the provider and again at delivery.
    fn check_import<'a>(
        &'a self,
        _thread_id: &'a ThreadId,
        _destination: &'a vanish_contracts::OrchestrationV2ImportDestination,
        _before_open: bool,
    ) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(async { Err("Could not confirm the destination of this move.".to_owned()) })
    }

    /// What a chat that was imported starts with when its account does not have the model it was
    /// given; `None` when it has. The error is for the person: the account cannot tell.
    fn offered_selection<'a>(
        &'a self,
        _selection: &'a ModelSelection,
    ) -> BoxFuture<'a, Result<Option<ModelSelection>, String>> {
        Box::pin(std::future::ready(Ok(None)))
    }

    /// A command of the server typed as a message, such as `/logout`; `None` when it is not
    /// one and the text goes to the agent. Only a person's own message can sign out.
    fn prompt_command<'a>(
        &'a self,
        instance_id: &'a ProviderInstanceId,
        text: &'a str,
        sent_by_person: bool,
    ) -> BoxFuture<'a, Option<PromptCommandResult>>;

    /// Whether turns leave snapshots of the files, to go back to and to compare with. Without them
    /// no Git runs and no file is read for a checkpoint; a turn only leaves the row that a rewind
    /// of the chat needs.
    fn takes_checkpoints(&self) -> bool {
        true
    }

    /// The tracked Git folders and submodules the thread reaches besides its own; `None` when
    /// they cannot be read.
    fn repository_folders<'a>(
        &'a self,
        thread: &'a OrchestrationV2AppThread,
    ) -> BoxFuture<'a, Option<Vec<RepositoryFolder>>>;

    /// A turn ended in these folders: status, branches and pull requests may have changed.
    fn workspace_changed<'a>(&'a self, cwds: Vec<String>) -> BoxFuture<'a, ()>;

    fn cleanup_scheduled_tasks<'a>(
        &'a self,
        thread_id: &'a ThreadId,
    ) -> BoxFuture<'a, Result<(), Error>>;

    /// Closes the thread's terminals and releases its device claims.
    fn cleanup_terminals<'a>(&'a self, thread_id: &'a ThreadId)
    -> BoxFuture<'a, Result<(), Error>>;

    fn cleanup_previews<'a>(&'a self, thread_id: &'a ThreadId) -> BoxFuture<'a, Result<(), Error>>;

    fn cleanup_attachments<'a>(
        &'a self,
        attachment_ids: &'a [String],
    ) -> BoxFuture<'a, Result<(), Error>>;
}
