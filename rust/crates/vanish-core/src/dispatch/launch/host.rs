//! What a launch needs of the server: the programs and folders around a thread's workspace.
//! The server implements [`LaunchHost`]; the launch itself is in the parent module.

use std::sync::Arc;

use vanish_contracts::{
    ChatAttachment, ModelSelection, OrchestrationMessageContext, ProjectId, ThreadId,
};
use vanish_git::GitDriver;
use vanish_workspace::taskfolders::TaskFolders;

use crate::model::BoxFuture;

/// A name for a new worktree's branch, written by a model from the first message. The server
/// picks the model (the source control writer, else the text generation model of the project's
/// settings) and gives up after 20 seconds.
#[derive(Debug, Clone)]
pub struct BranchNameRequest {
    pub project_id: ProjectId,
    /// The worktree, or the project's folder while it is still being made.
    pub cwd: String,
    pub message: String,
    pub attachments: Vec<ChatAttachment>,
    pub context: Option<OrchestrationMessageContext>,
    /// The new thread's own model: its account is the only one that may stand in when the
    /// account chosen for short texts is off, missing or signed out.
    pub model_selection: ModelSelection,
}

/// Whether the project's script may still be typed into the terminal. Asked right before,
/// since the thread's modes can have changed.
pub type MayRun = Arc<dyn Fn() -> BoxFuture<'static, bool> + Send + Sync>;

/// Every line the script prints, for the setup's progress card.
pub type OutputLine = Arc<dyn Fn(&str) + Send + Sync>;

/// The setup script of a new worktree (`ProjectSetupScriptRunner.runForThread`).
#[derive(Clone)]
pub struct SetupScriptRequest {
    pub thread_id: ThreadId,
    pub project_id: ProjectId,
    pub project_root: String,
    pub worktree_path: String,
    pub may_run: MayRun,
    /// Given when the launch follows the script to its end.
    pub on_output_line: Option<OutputLine>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SetupExit {
    /// Nothing was run: the permission was gone when the command's turn came.
    pub skipped: bool,
    pub exit_code: Option<i32>,
}

/// A script that was started in a terminal of the thread.
pub struct SetupScript {
    pub name: String,
    pub command: String,
    pub terminal_id: String,
    pub cwd: String,
    /// The agent starts without waiting for the script.
    pub runs_alongside_agent: bool,
    /// Ends when the script does; `None` when its end is not followed.
    pub completion: Option<BoxFuture<'static, Result<SetupExit, String>>>,
}

pub trait LaunchHost: Send + Sync + 'static {
    /// Git, with the hooks the server allows.
    fn git(&self) -> GitDriver;

    /// The task folders of projects with several repositories. Its calls block; the launch
    /// runs them off the async runtime.
    fn task_folders(&self) -> Arc<TaskFolders>;

    /// Why the project cannot take a new thread right now, a clone that still runs.
    fn project_blocked(&self, project_id: &ProjectId) -> Option<String>;

    /// A project without a folder of its own (Scratch).
    fn is_scratch_project<'a>(&'a self, project_id: &'a ProjectId) -> BoxFuture<'a, bool>;

    /// The folder made for a thread of a managed project, `None` for every other project.
    fn folder_for_thread<'a>(
        &'a self,
        project_id: &'a ProjectId,
        thread_id: &'a ThreadId,
        text: &'a str,
    ) -> BoxFuture<'a, Result<Option<String>, String>>;

    fn generate_branch_name(
        &self,
        request: BranchNameRequest,
    ) -> BoxFuture<'_, Result<String, String>>;

    /// Runs the project's script for a new worktree. `None` when it has none.
    fn start_setup_script(
        &self,
        request: SetupScriptRequest,
    ) -> BoxFuture<'_, Result<Option<SetupScript>, String>>;

    /// Closes the terminal of a cancelled setup and forgets its history.
    fn close_terminal<'a>(
        &'a self,
        thread_id: &'a ThreadId,
        terminal_id: &'a str,
    ) -> BoxFuture<'a, ()>;

    /// The setup script may have linked new skills into the folder.
    fn rescan_workspace<'a>(&'a self, cwd: &'a str) -> BoxFuture<'a, ()>;
}
