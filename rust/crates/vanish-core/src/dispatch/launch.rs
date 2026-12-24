//! Starting a thread: claim it with its first message, make its workspace, run the project's
//! setup script, release the run (`ThreadLaunchService.ts`, `WorktreeSetupTracker.ts`).
//!
//! Nothing is resumed when the server starts: recovery ends the runs a restart caught in
//! preparation, and a client that repeats a launch under its command id takes it up again.

mod host;

use std::sync::Arc;

use tokio::sync::watch;
use vanish_contracts::{
    ChatAttachment, CommandId, MessageId, ModelSelection, OrchestrationMessageContext,
    OrchestrationV2Actor, OrchestrationV2CreationSource, OrchestrationV2DelegatedFrom,
    OrchestrationV2LinkOrigin, OrchestrationV2LinkedSender, OrchestrationV2ThreadReference,
    ProjectId, ProviderInteractionMode, RunId, RuntimeMode, ScheduledTaskId, ThreadGroup, ThreadId,
    ThreadToolOverrides, WorktreeSetupSnapshot,
};

pub use host::{
    BranchNameRequest, LaunchHost, MayRun, OutputLine, SetupExit, SetupScript, SetupScriptRequest,
};
pub use vanish_contracts::OrchestrationV2ThreadLaunchWorkspaceStrategy as WorkspaceStrategy;

use super::Dispatcher;
use crate::model::{DispatchResult, Error};

#[derive(Debug, Clone)]
pub struct InitialMessage {
    pub message_id: Option<MessageId>,
    pub scheduled_task_id: Option<ScheduledTaskId>,
    pub sender_thread_id: Option<ThreadId>,
    pub linked_sender: Option<OrchestrationV2LinkedSender>,
    pub text: String,
    pub attachments: Vec<ChatAttachment>,
    pub context: Option<OrchestrationMessageContext>,
    /// Ask the first run for a result as data matching this JSON Schema.
    pub output_schema: Option<serde_json::Map<String, serde_json::Value>>,
}

#[derive(Debug, Clone)]
pub struct LaunchInput {
    pub command_id: CommandId,
    pub thread_id: Option<ThreadId>,
    pub reuse_existing_thread: bool,
    /// When the client began to check the project, for the setup card's timing.
    pub project_check_started_at: Option<String>,
    pub project_id: ProjectId,
    pub title: String,
    pub review_pull_request:
        Option<vanish_contracts::OrchestrationV2CommandThreadCreateReviewPullRequest>,
    pub generate_title: bool,
    /// The caller chose `title`, so a first message keeps it.
    pub title_renamed: bool,
    pub model_selection: ModelSelection,
    pub runtime_mode: RuntimeMode,
    pub interaction_mode: ProviderInteractionMode,
    pub tool_overrides: Option<ThreadToolOverrides>,
    pub group: Option<ThreadGroup>,
    pub workspace_strategy: WorkspaceStrategy,
    pub initial_message: Option<InitialMessage>,
    pub imported_native_thread:
        Option<vanish_contracts::OrchestrationV2CommandThreadCreateImportedNativeThread>,
    pub created_by: OrchestrationV2Actor,
    pub creation_source: OrchestrationV2CreationSource,
    pub link_origin: Option<OrchestrationV2LinkOrigin>,
    pub delegated_from: Option<OrchestrationV2DelegatedFrom>,
    pub launched_from: Option<OrchestrationV2ThreadReference>,
    pub workflow_run: Option<vanish_contracts::OrchestrationV2WorkflowOrigin>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Launched {
    pub thread_id: ThreadId,
    /// The run of the first message.
    pub run_id: Option<RunId>,
    /// The launch's last write was accepted before this call.
    pub resumed: bool,
    pub sequence: Option<u64>,
}

/// Why a launch failed. `operation` is one of `ThreadLaunchError`'s operations, or the tag
/// of the two base errors a client shows on their own.
#[derive(Debug, Clone, thiserror::Error)]
#[error("Thread launch failed during {operation}: {detail}")]
pub struct LaunchError {
    pub operation: &'static str,
    pub detail: String,
    pub thread_id: Option<ThreadId>,
}

/// Clones share the launches that are under way.
#[derive(Clone)]
pub struct Launches {
    dispatcher: Dispatcher,
    host: Arc<dyn LaunchHost>,
}

impl Launches {
    #[must_use]
    pub fn new(dispatcher: Dispatcher, host: Arc<dyn LaunchHost>) -> Self {
        Self { dispatcher, host }
    }

    /// Claims the thread and its first message and prepares the workspace in the background.
    /// Repeating it under the same command id resumes it.
    ///
    /// # Errors
    ///
    /// Why the thread could not be claimed. Later failures are stored on its run.
    pub async fn launch(&self, input: LaunchInput) -> Result<Launched, LaunchError> {
        todo!("launch")
    }

    /// The early check of a new worktree's base ref and branch name.
    ///
    /// # Errors
    ///
    /// What the launch would fail with.
    pub async fn check_worktree_base(
        &self,
        project_id: &ProjectId,
        strategy: &WorkspaceStrategy,
        command_id: Option<&CommandId>,
    ) -> Result<(), LaunchError> {
        todo!("launch")
    }

    /// True only when the project's folder is known not to be a Git repository.
    pub async fn is_non_git_project(&self, project_id: &ProjectId) -> bool {
        todo!("launch")
    }

    /// The repositories a worktree child gets in a project with several; `None` leaves the
    /// launch's own choice.
    ///
    /// # Errors
    ///
    /// When that would leave none.
    pub async fn child_worktree_repositories(
        &self,
        project_id: &ProjectId,
        parent_worktree_path: Option<&str>,
    ) -> Result<Option<Vec<String>>, LaunchError> {
        todo!("launch")
    }

    /// `prepared-run.retry`: the command, then the preparation it asks for.
    ///
    /// # Errors
    ///
    /// Why the command was refused.
    pub async fn retry_preparation(
        &self,
        command_id: CommandId,
        thread_id: ThreadId,
        run_id: RunId,
    ) -> Result<DispatchResult, Error> {
        todo!("launch")
    }

    /// Prepares the workspace of a run that is stored as preparing. A failure is stored on the
    /// run.
    pub async fn prepare_run(&self, command_id: CommandId, thread_id: ThreadId, run_id: RunId) {
        todo!("launch")
    }

    /// The thread's workspace setup, now and as it goes on.
    #[must_use]
    pub fn setup(&self, thread_id: &ThreadId) -> watch::Receiver<Option<WorktreeSetupSnapshot>> {
        todo!("launch")
    }

    /// Stops a setup that has not reached its agent yet. False when there is none to stop.
    pub fn cancel_setup(&self, thread_id: &ThreadId) -> bool {
        todo!("launch")
    }
}
