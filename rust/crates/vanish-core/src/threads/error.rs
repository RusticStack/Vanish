use vanish_contracts::{MessageId, ProjectId, ProviderInstanceId, RunId, ThreadId};

use crate::model::Error;

/// Why a thread cannot wait for its background tasks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackgroundWaitProblem {
    Unsupported,
    UserActionUnsupported,
    Unavailable,
    Failed,
    Unmatched,
}

/// Why a workflow a program runs was not stopped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StopWorkflowProblem {
    NotRunning,
    Unsupported,
    Unavailable,
    Failed,
}

/// Today's errors of `ThreadManagementService`, and a refused command as it is.
#[derive(Debug, thiserror::Error)]
pub enum ThreadError {
    #[error("{}", not_found(thread_id, project_id.as_ref()))]
    NotFound {
        project_id: Option<ProjectId>,
        thread_id: ThreadId,
    },
    #[error("Run {run_id} does not belong to thread {thread_id}.")]
    RunNotFound { thread_id: ThreadId, run_id: RunId },
    #[error("Thread {thread_id} is archived and cannot receive messages.")]
    Archived { thread_id: ThreadId },
    #[error("Thread {thread_id} has no running turn that can be {}.", if *restart { "restarted" } else { "steered" })]
    NoSteerableRun { thread_id: ThreadId, restart: bool },
    #[error("{problem}")]
    OutputRejected {
        thread_id: ThreadId,
        problem: String,
        /// What a submission got wrong.
        cause: Option<String>,
    },
    #[error("Run {run_id} is not currently interruptible.")]
    NotInterruptible { thread_id: ThreadId, run_id: RunId },
    #[error(
        "Message {message_id} was accepted on thread {thread_id} without a durable run projection."
    )]
    NoDurableRun {
        thread_id: ThreadId,
        message_id: MessageId,
    },
    #[error(
        "Couldn't recreate the missing workspace of thread {thread_id}, so the message was not sent.{}",
        cause_text(cause)
    )]
    WorktreeRestore { thread_id: ThreadId, cause: String },
    #[error("Provider instance \"{instance_id}\" is disabled for project {project_id}.")]
    InstanceDisabled {
        project_id: ProjectId,
        instance_id: ProviderInstanceId,
    },
    #[error("{}", background_text(*problem))]
    BackgroundWait {
        thread_id: ThreadId,
        problem: BackgroundWaitProblem,
    },
    #[error("{}", workflow_text(*problem))]
    StopWorkflow {
        thread_id: ThreadId,
        problem: StopWorkflowProblem,
    },
    #[error(transparent)]
    Core(#[from] Error),
}

impl ThreadError {
    /// Today's `_tag`.
    #[must_use]
    pub fn tag(&self) -> &'static str {
        match self {
            Self::NotFound { .. } => "ThreadManagementThreadNotFoundError",
            Self::RunNotFound { .. } => "ThreadManagementRunNotFoundError",
            Self::Archived { .. } => "ThreadManagementThreadArchivedError",
            Self::NoSteerableRun { .. } => "ThreadManagementNoSteerableRunError",
            Self::OutputRejected { .. } => "ThreadManagementRunOutputRejectedError",
            Self::NotInterruptible { .. } => "ThreadManagementThreadNotInterruptibleError",
            Self::NoDurableRun { .. } => "ThreadManagementDurableRunProjectionError",
            Self::WorktreeRestore { .. } => "ThreadManagementWorktreeRestoreError",
            Self::InstanceDisabled { .. } => "ThreadManagementProviderInstanceDisabledError",
            Self::BackgroundWait { .. } => "ThreadManagementBackgroundWaitError",
            Self::StopWorkflow { .. } => "OrchestrationV2StopWorkflowError",
            Self::Core(error) => error.tag(),
        }
    }
}

fn not_found(thread_id: &ThreadId, project_id: Option<&ProjectId>) -> String {
    match project_id {
        Some(project_id) => format!("Thread {thread_id} was not found in project {project_id}."),
        None => format!("Thread {thread_id} was not found."),
    }
}

fn cause_text(cause: &str) -> String {
    if cause.is_empty() {
        String::new()
    } else {
        format!(" {cause}")
    }
}

fn background_text(problem: BackgroundWaitProblem) -> &'static str {
    match problem {
        BackgroundWaitProblem::Unsupported => {
            "This provider cannot mark background work as awaited."
        }
        BackgroundWaitProblem::UserActionUnsupported => {
            "This provider keeps the thread Working while it waits, so it cannot show that the wait needs the user. Nothing was marked. Tell the user in your message what they must do, then call again without `needsUserAction`."
        }
        BackgroundWaitProblem::Unavailable => "This thread has no live provider session.",
        BackgroundWaitProblem::Failed => "Failed to update the awaited background work.",
        BackgroundWaitProblem::Unmatched => {
            "None of these IDs is running background work on this thread, so this request registers no wait for them. If the task already finished, read its output now. Otherwise pass the task ID of a background command or Monitor you started. Subagent, Agent tool, and Workflow runs already keep the thread working until they finish, and delegate_task IDs don't go here either."
        }
    }
}

fn workflow_text(problem: StopWorkflowProblem) -> &'static str {
    match problem {
        StopWorkflowProblem::NotRunning => "This workflow is no longer running.",
        StopWorkflowProblem::Unsupported => "This provider cannot stop a workflow.",
        StopWorkflowProblem::Unavailable => "This workflow has no live provider task.",
        StopWorkflowProblem::Failed => "Failed to stop the workflow.",
    }
}
