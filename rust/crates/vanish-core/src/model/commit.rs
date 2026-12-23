//! What goes into one database transaction and what comes out of it.

use std::fmt;

use vanish_contracts::{
    ApplicationProjectEvent, CommandId, DateTimeUtc, OrchestrationV2ProviderRef,
    OrchestrationV2ProviderThread, OrchestrationV2RunStatus, OrchestrationV2Subagent,
    OrchestrationV2TurnItem, ProjectId, ProviderDriverKind, ProviderInstanceId,
    ProviderInteractionMode, ProviderThreadId, RunAttemptId, RunId, RuntimeMode, ThreadId,
    TurnItemId,
};

use super::{DomainEvent, EffectCancellation, Error, PendingEffect, Records, StoredEvent};

/// What a decision wants to happen.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Plan {
    pub events: Vec<DomainEvent>,
    pub effects: Vec<PendingEffect>,
    pub cancel_effects: Option<EffectCancellation>,
    /// This run's `run.updated` replaces only the stored row's `delegatedCompletion`.
    pub delegated_completion_only_run_id: Option<RunId>,
}

/// An accepted command: receipt, events, rows and outbox in one transaction.
#[derive(Debug, Clone, PartialEq)]
pub struct Commit {
    pub command_id: CommandId,
    pub thread_id: ThreadId,
    pub command_type: String,
    pub accepted_at: DateTimeUtc,
    pub plan: Plan,
}

/// A refused command. Only its receipt is stored.
#[derive(Debug, Clone, PartialEq)]
pub struct Rejection {
    pub command_id: CommandId,
    pub thread_id: ThreadId,
    pub command_type: String,
    pub rejected_at: DateTimeUtc,
    pub error: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReceiptStatus {
    Accepted,
    Rejected,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CommandReceipt {
    pub command_id: CommandId,
    /// Absent on a project command's receipt.
    pub thread_id: Option<ThreadId>,
    /// Absent on a thread command's receipt.
    pub project_id: Option<ProjectId>,
    pub command_type: String,
    pub accepted_at: DateTimeUtc,
    pub result_sequence: u64,
    pub status: ReceiptStatus,
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Committed {
    /// The stored one when the command id was already used.
    pub receipt: CommandReceipt,
    pub events: Vec<StoredEvent>,
    /// False when nothing was written: the command id was used, or a source thread was gone.
    pub committed: bool,
    pub cancelled_effects: Vec<String>,
}

/// A project command with its single event. The store assigns the event's sequence.
#[derive(Debug, Clone, PartialEq)]
pub struct ProjectCommit {
    pub command_id: CommandId,
    pub project_id: ProjectId,
    pub command_type: String,
    pub accepted_at: DateTimeUtc,
    pub event: ApplicationProjectEvent,
}

/// A check against the database inside the write transaction.
pub type Condition =
    Box<dyn FnOnce(&vanish_db::rusqlite::Connection) -> Result<bool, Error> + Send>;

/// A condition checked inside the transaction of a [`Write`]. All must hold.
pub enum Guard {
    /// The run still has this attempt and status (`writeIfRunCurrent`).
    RunCurrent {
        thread_id: ThreadId,
        run_id: RunId,
        active_attempt_id: RunAttemptId,
        expected_status: OrchestrationV2RunStatus,
        /// Refuse while this request item is stored without this result item.
        unless_interrupt_requested: Option<(TurnItemId, TurnItemId)>,
    },
    ProviderThreadOwner {
        provider_thread_id: ProviderThreadId,
        run_id: RunId,
        active_attempt_id: RunAttemptId,
        expected_last_run_ordinal: u64,
    },
    ProviderThreadUnchanged(Box<OrchestrationV2ProviderThread>),
    TurnItemUnchanged(Box<OrchestrationV2TurnItem>),
    SubagentUnchanged(Box<OrchestrationV2Subagent>),
    /// No other app thread owns this native session (`unlessNativeThreadOwned`).
    NativeThreadUnowned {
        driver: ProviderDriverKind,
        provider_instance_id: ProviderInstanceId,
        app_thread_id: Option<ThreadId>,
        native_thread_ref: Option<OrchestrationV2ProviderRef>,
    },
    /// Any other condition (`onlyIf`).
    Holds(Condition),
}

impl fmt::Debug for Guard {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::RunCurrent { .. } => "RunCurrent",
            Self::ProviderThreadOwner { .. } => "ProviderThreadOwner",
            Self::ProviderThreadUnchanged(_) => "ProviderThreadUnchanged",
            Self::TurnItemUnchanged(_) => "TurnItemUnchanged",
            Self::SubagentUnchanged(_) => "SubagentUnchanged",
            Self::NativeThreadUnowned { .. } => "NativeThreadUnowned",
            Self::Holds(_) => "Holds",
        })
    }
}

/// Events no command asked for: reactions, provider updates, recovery. No receipt.
#[derive(Debug, Default)]
pub struct Write {
    pub command_id: Option<CommandId>,
    pub events: Vec<DomainEvent>,
    pub effects: Vec<PendingEffect>,
    pub cancel_effects: Option<EffectCancellation>,
    /// The thread `cancel_effects` means when it names none.
    pub thread_id: Option<ThreadId>,
    pub guards: Vec<Guard>,
    pub skip_unchanged_node: bool,
    pub guard_pending_request_cancellations: bool,
    /// Gives this turn item a new position after all others.
    pub move_turn_item_to_end: Option<TurnItemId>,
    /// Puts this turn item at the first position of its run while that is free.
    pub run_start_item: Option<TurnItemId>,
    /// Every `provider-thread.updated` keeps the stored `contextUsage`.
    pub keep_stored_context_usage: bool,
    /// Every `run.updated` replaces only the stored row's `delegatedCompletion`.
    pub delegated_completion_only: bool,
    /// Written while reconciling after a restart: run reactions only start held queued runs.
    pub restart_reconcile: bool,
    /// The writer's clock, for effects queued without any event.
    pub now: Option<DateTimeUtc>,
}

/// What makes an imported thread the same one on a later import.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportOrigin {
    pub driver: ProviderDriverKind,
    /// The vendor's session, thread or conversation id.
    pub native_session_id: String,
}

/// A finished thread from another program, written in one transaction. `records` holds its
/// project, the thread, its provider thread (with the native session id) and its runs,
/// attempts, nodes, messages and turn items.
#[derive(Debug, Clone, PartialEq)]
pub struct ImportedThread {
    pub origin: ImportOrigin,
    /// The other program has this session open: the first turn here continues in a copy. Stored
    /// beside the origin until [`crate::store::Tx::import_forked`].
    pub fork: bool,
    pub records: Records,
}

/// A chat the store already holds: imported earlier, or a session started here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportedChat {
    pub thread_id: ThreadId,
    pub project_id: ProjectId,
    /// The thread's `updated_at` as the last import gave it. Absent for one started here.
    pub updated_at: Option<DateTimeUtc>,
    /// A turn has run here: its history is now ours and an import never replaces it.
    pub ran_here: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Imported {
    /// The stored thread: the earlier one when this origin was imported before.
    pub thread_id: ThreadId,
    pub created: bool,
}

/// The answer to a dispatched command.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DispatchResult {
    pub sequence: u64,
    pub stored_events: Vec<StoredEvent>,
    /// The command id was already accepted.
    pub replayed: bool,
}

/// What differs from one caller of a command to another.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DispatchOptions {
    /// The modes an agent caller may not go above (`DispatchModeLimit`).
    pub mode_limit: Option<(RuntimeMode, ProviderInteractionMode)>,
    /// For the Stop of a `cancel_task`: the task record carrying `cancelledRunId`, written in the
    /// same commit.
    pub cancelled_task: Option<Box<OrchestrationV2Subagent>>,
}

/// What a committed transaction tells subscribers, after it is on disk.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Publication {
    pub events: Vec<StoredEvent>,
    pub project_events: Vec<ApplicationProjectEvent>,
    /// An attention row was written.
    pub attention: bool,
    /// These events came from reconciling after a restart ([`Write::restart_reconcile`]).
    pub restart_reconcile: bool,
}
