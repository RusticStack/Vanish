//! The errors that cross module boundaries, with the tag and message clients know. A module adds
//! its own error type only for errors nobody else handles.

use vanish_contracts::{
    CommandId, ProjectId, ProviderInstanceId, ProviderInteractionMode, RuntimeMode,
    RuntimeRequestId, ThreadId,
};

use super::ProviderError;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModeKind {
    Runtime,
    Interaction,
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The catch-all of command handling. `cause` is what the user is told and what a rejected
    /// receipt stores.
    #[error("Failed to dispatch orchestration command {command_type} ({command_id}).")]
    Dispatch {
        command_id: CommandId,
        command_type: String,
        cause: Option<String>,
    },
    #[error("Thread {thread_id} already exists. Use a new thread id.")]
    ThreadAlreadyExists {
        command_id: CommandId,
        thread_id: ThreadId,
    },
    #[error("Orchestration command {command_type} ({command_id}) was rejected before commit.")]
    CommandRejected {
        command_id: CommandId,
        command_type: String,
        cause: Option<String>,
    },
    #[error("Failed to load orchestration projection for thread {thread_id}.")]
    Projection {
        thread_id: ThreadId,
        cause: Option<String>,
    },
    #[error("Failed while streaming orchestration domain events.")]
    DomainEventStream,
    #[error("Provider adapter failed while dispatching orchestration command {command_id}.")]
    ProviderAdapter {
        command_id: CommandId,
        provider_instance_id: ProviderInstanceId,
        cause: Option<String>,
    },
    #[error("Command {command_id} was previously rejected: {detail}")]
    CommandPreviouslyRejected {
        command_id: CommandId,
        command_type: String,
        detail: String,
    },
    #[error(
        "Command {command_id} was already handled for thread {receipt_thread_id} and cannot be \
         replayed for {command_thread_id}."
    )]
    CommandIdConflict {
        command_id: CommandId,
        command_type: String,
        receipt_thread_id: ThreadId,
        command_thread_id: ThreadId,
    },
    /// A command id used again by a command of another type.
    #[error(
        "Command {command_id} was already handled as {receipt_type} and cannot be replayed as \
         {command_type}."
    )]
    CommandTypeConflict {
        command_id: CommandId,
        receipt_type: String,
        command_type: String,
    },
    #[error(
        "This subagent is run by its provider and cannot take messages. Message the parent thread \
         instead."
    )]
    SubagentThreadReadOnly {
        command_id: CommandId,
        thread_id: ThreadId,
    },
    #[error("{}", moved_message(thread_id, label, *departed))]
    ThreadMoved {
        command_id: CommandId,
        thread_id: ThreadId,
        label: String,
        departed: bool,
    },
    #[error(
        "Thread {thread_id} now runs in {runtime_mode}/{interaction_mode} mode, above what this \
         caller may change."
    )]
    ThreadAboveModeLimit {
        command_id: CommandId,
        thread_id: ThreadId,
        mode: ModeKind,
        runtime_mode: RuntimeMode,
        interaction_mode: ProviderInteractionMode,
    },
    #[error(
        "Thread {thread_id} has an active turn. Wait for it to finish, then retry the provider \
         selection change."
    )]
    ProviderSelectionBusy {
        command_id: CommandId,
        thread_id: ThreadId,
    },
    #[error("{}", question_message(thread_id, request_ids))]
    SteerBlockedByQuestion {
        command_id: CommandId,
        thread_id: ThreadId,
        request_ids: Vec<RuntimeRequestId>,
    },
    #[error("Invalid thread history cursor.")]
    InvalidHistoryCursor,
    #[error("Project command invariant failed ({command_type}): {detail}")]
    ProjectInvalid {
        command_type: &'static str,
        detail: String,
    },
    #[error("Project '{project_id}' does not exist for command '{command_type}'.")]
    ProjectMissing {
        command_type: &'static str,
        project_id: ProjectId,
    },
    #[error("Active project '{project_id}' already exists for workspace root '{workspace_root}'.")]
    ProjectWorkspaceConflict {
        workspace_root: String,
        project_id: ProjectId,
    },
    /// `ProjectionStoreThreadNotFoundError`.
    #[error("No orchestration projection exists for thread {thread_id}.")]
    ThreadNotFound { thread_id: ThreadId },
    #[error("Failed to write {event_count} orchestration V2 event(s).")]
    EventSinkWrite {
        event_count: usize,
        command_id: Option<CommandId>,
        cause: String,
    },
    #[error("{}", outbox_message(operation, effect_id.as_deref()))]
    EffectOutbox {
        operation: &'static str,
        effect_id: Option<String>,
        cause: String,
    },
    /// A stored body that the contract types cannot read, or a value they cannot write.
    #[error("Failed to read or write a stored {table} record: {cause}")]
    StoredRecord { table: &'static str, cause: String },
    #[error(transparent)]
    Provider(#[from] ProviderError),
    #[error(transparent)]
    Database(#[from] vanish_db::Error),
}

impl From<vanish_db::rusqlite::Error> for Error {
    fn from(error: vanish_db::rusqlite::Error) -> Self {
        Self::Database(error.into())
    }
}

impl Error {
    /// Today's `_tag`.
    #[must_use]
    pub fn tag(&self) -> &'static str {
        match self {
            Self::Dispatch { .. } => "OrchestratorDispatchError",
            Self::ThreadAlreadyExists { .. } => "OrchestratorThreadAlreadyExistsError",
            Self::CommandRejected { .. } => "OrchestratorCommandRejectedError",
            Self::Projection { .. } => "OrchestratorProjectionError",
            Self::DomainEventStream => "OrchestratorDomainEventStreamError",
            Self::ProviderAdapter { .. } => "OrchestratorProviderAdapterError",
            Self::CommandPreviouslyRejected { .. } => "OrchestratorCommandPreviouslyRejectedError",
            Self::CommandIdConflict { .. } | Self::CommandTypeConflict { .. } => {
                "OrchestratorCommandIdConflictError"
            }
            Self::SubagentThreadReadOnly { .. } => "OrchestratorSubagentThreadReadOnlyError",
            Self::ThreadMoved { .. } => "OrchestratorThreadMovedError",
            Self::ThreadAboveModeLimit { .. } => "OrchestratorThreadAboveModeLimitError",
            Self::ProviderSelectionBusy { .. } => "OrchestratorProviderSelectionBusyError",
            Self::SteerBlockedByQuestion { .. } => "OrchestratorSteerBlockedByQuestionError",
            Self::InvalidHistoryCursor => "InvalidThreadHistoryCursorError",
            Self::ProjectInvalid { .. } => "ProjectCommandInvariantError",
            Self::ProjectMissing { .. } => "ProjectCommandMissingProjectError",
            Self::ProjectWorkspaceConflict { .. } => "ProjectWorkspaceConflictError",
            Self::ThreadNotFound { .. } => "ProjectionStoreThreadNotFoundError",
            Self::EventSinkWrite { .. } => "EventSinkWriteError",
            Self::EffectOutbox { .. } => "EffectOutboxError",
            Self::StoredRecord { .. } => "SchemaError",
            Self::Provider(error) => error.kind.tag(),
            Self::Database(_) => "SqlError",
        }
    }

    /// What a rejected receipt stores and the user reads (`userFacingDispatchErrorMessage`): the
    /// cause where there is one, else the message.
    #[must_use]
    pub fn receipt_message(&self) -> String {
        match self {
            Self::Dispatch {
                cause: Some(cause), ..
            }
            | Self::CommandRejected {
                cause: Some(cause), ..
            }
            | Self::Projection {
                cause: Some(cause), ..
            } => cause.clone(),
            _ => self.to_string(),
        }
    }
}

fn moved_message(thread_id: &ThreadId, label: &str, departed: bool) -> String {
    let _ = thread_id;
    if departed {
        format!("This thread moved to {label}. Continue it there.")
    } else {
        format!("This thread is moving to {label}.")
    }
}

fn question_message(thread_id: &ThreadId, request_ids: &[RuntimeRequestId]) -> String {
    let requests: Vec<&str> = request_ids.iter().map(RuntimeRequestId::as_str).collect();
    format!(
        "Nothing was sent: thread {thread_id} is waiting on a question, and a message cannot reach \
         it. Read the question with vanish_pending_request action read, threadId {thread_id}, and \
         requestId {}. Answer it with action respond only when the answer follows from the user's \
         instructions; otherwise ask the user. Never guess an answer.",
        requests.join(" or ")
    )
}

fn outbox_message(operation: &str, effect_id: Option<&str>) -> String {
    let target = effect_id.map(|id| format!(" for {id}")).unwrap_or_default();
    format!("Orchestration effect outbox {operation} failed{target}.")
}
