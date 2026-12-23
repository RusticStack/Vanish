//! Record reads on an open connection, for decisions, reactions, recovery and effects. Client
//! queries have their own SQL in [`crate::read`]. Package A.
// Signatures from package 0. Package A implements them and removes this line.
#![allow(unused_variables, dead_code)]

use vanish_contracts::{
    CommandId, DateTimeUtc, MessageId, OrchestrationV2AppThread, OrchestrationV2Checkpoint,
    OrchestrationV2CheckpointScope, OrchestrationV2ContextHandoff, OrchestrationV2ContextTransfer,
    OrchestrationV2ConversationMessage, OrchestrationV2ExecutionNode, OrchestrationV2PlanArtifact,
    OrchestrationV2ProviderSession, OrchestrationV2ProviderThread, OrchestrationV2ProviderTurn,
    OrchestrationV2Run, OrchestrationV2RunAttempt, OrchestrationV2RuntimeRequest,
    OrchestrationV2Subagent, OrchestrationV2TurnItem, ProjectId, ProviderSessionId, ThreadId,
    TurnItemId,
};
use vanish_db::rusqlite::Connection;

use crate::model::{
    ClaimOptions, CommandReceipt, Effect, Error, ImportOrigin, ProjectRecord, SessionBinding,
    StoredEvent,
};

pub fn thread(
    conn: &Connection,
    thread_id: &ThreadId,
) -> Result<Option<OrchestrationV2AppThread>, Error> {
    todo!("package A")
}

/// By ordinal.
pub fn runs(conn: &Connection, thread_id: &ThreadId) -> Result<Vec<OrchestrationV2Run>, Error> {
    todo!("package A")
}

pub fn run_attempts(
    conn: &Connection,
    thread_id: &ThreadId,
) -> Result<Vec<OrchestrationV2RunAttempt>, Error> {
    todo!("package A")
}

pub fn nodes(
    conn: &Connection,
    thread_id: &ThreadId,
) -> Result<Vec<OrchestrationV2ExecutionNode>, Error> {
    todo!("package A")
}

pub fn subagents(
    conn: &Connection,
    thread_id: &ThreadId,
) -> Result<Vec<OrchestrationV2Subagent>, Error> {
    todo!("package A")
}

/// The task that runs in this thread.
pub fn subagent_of_child(
    conn: &Connection,
    child_thread_id: &ThreadId,
) -> Result<Option<OrchestrationV2Subagent>, Error> {
    todo!("package A")
}

/// Those bound to the thread.
pub fn provider_sessions(
    conn: &Connection,
    thread_id: &ThreadId,
) -> Result<Vec<OrchestrationV2ProviderSession>, Error> {
    todo!("package A")
}

pub fn session_bindings(
    conn: &Connection,
    session_id: &ProviderSessionId,
) -> Result<Vec<SessionBinding>, Error> {
    todo!("package A")
}

pub fn provider_threads(
    conn: &Connection,
    thread_id: &ThreadId,
) -> Result<Vec<OrchestrationV2ProviderThread>, Error> {
    todo!("package A")
}

pub fn provider_turns(
    conn: &Connection,
    thread_id: &ThreadId,
) -> Result<Vec<OrchestrationV2ProviderTurn>, Error> {
    todo!("package A")
}

pub fn runtime_requests(
    conn: &Connection,
    thread_id: &ThreadId,
) -> Result<Vec<OrchestrationV2RuntimeRequest>, Error> {
    todo!("package A")
}

/// By creation time, then id.
pub fn messages(
    conn: &Connection,
    thread_id: &ThreadId,
) -> Result<Vec<OrchestrationV2ConversationMessage>, Error> {
    todo!("package A")
}

pub fn message(
    conn: &Connection,
    message_id: &MessageId,
) -> Result<Option<OrchestrationV2ConversationMessage>, Error> {
    todo!("package A")
}

pub fn plans(
    conn: &Connection,
    thread_id: &ThreadId,
) -> Result<Vec<OrchestrationV2PlanArtifact>, Error> {
    todo!("package A")
}

/// By position.
pub fn turn_items(
    conn: &Connection,
    thread_id: &ThreadId,
) -> Result<Vec<OrchestrationV2TurnItem>, Error> {
    todo!("package A")
}

pub fn turn_item(
    conn: &Connection,
    item_id: &TurnItemId,
) -> Result<Option<OrchestrationV2TurnItem>, Error> {
    todo!("package A")
}

pub fn checkpoint_scopes(
    conn: &Connection,
    thread_id: &ThreadId,
) -> Result<Vec<OrchestrationV2CheckpointScope>, Error> {
    todo!("package A")
}

pub fn checkpoints(
    conn: &Connection,
    thread_id: &ThreadId,
) -> Result<Vec<OrchestrationV2Checkpoint>, Error> {
    todo!("package A")
}

pub fn context_handoffs(
    conn: &Connection,
    thread_id: &ThreadId,
) -> Result<Vec<OrchestrationV2ContextHandoff>, Error> {
    todo!("package A")
}

/// With the thread as source or target.
pub fn context_transfers(
    conn: &Connection,
    thread_id: &ThreadId,
) -> Result<Vec<OrchestrationV2ContextTransfer>, Error> {
    todo!("package A")
}

/// Side chats and subagent threads.
pub fn child_threads(
    conn: &Connection,
    parent_id: &ThreadId,
) -> Result<Vec<OrchestrationV2AppThread>, Error> {
    todo!("package A")
}

/// Threads with unfinished work (`getRecoveryThreadIds`).
pub fn recovery_thread_ids(conn: &Connection) -> Result<Vec<ThreadId>, Error> {
    todo!("package A")
}

pub fn project(conn: &Connection, project_id: &ProjectId) -> Result<Option<ProjectRecord>, Error> {
    todo!("package A")
}

pub fn projects(conn: &Connection) -> Result<Vec<ProjectRecord>, Error> {
    todo!("package A")
}

pub fn receipt(conn: &Connection, command_id: &CommandId) -> Result<Option<CommandReceipt>, Error> {
    todo!("package A")
}

pub fn events_by_command(
    conn: &Connection,
    command_id: &CommandId,
) -> Result<Vec<StoredEvent>, Error> {
    todo!("package A")
}

/// Zero when there is none.
pub fn latest_sequence(conn: &Connection, thread_id: Option<&ThreadId>) -> Result<u64, Error> {
    todo!("package A")
}

/// In order.
pub fn events_after(
    conn: &Connection,
    thread_id: Option<&ThreadId>,
    after: u64,
    through: Option<u64>,
    limit: usize,
) -> Result<Vec<StoredEvent>, Error> {
    todo!("package A")
}

pub fn effect(conn: &Connection, effect_id: &str) -> Result<Option<Effect>, Error> {
    todo!("package A")
}

/// By creation time, then id.
pub fn effects_by_command(conn: &Connection, command_id: &CommandId) -> Result<Vec<Effect>, Error> {
    todo!("package A")
}

/// Each message's first steer effect.
pub fn first_steers(
    conn: &Connection,
    thread_id: &ThreadId,
    message_ids: &[MessageId],
) -> Result<Vec<Effect>, Error> {
    todo!("package A")
}

pub fn unsettled_steer_ids(
    conn: &Connection,
    thread_id: &ThreadId,
    message_id: Option<&MessageId>,
) -> Result<Vec<String>, Error> {
    todo!("package A")
}

pub fn has_unsettled_checkpoint_capture(
    conn: &Connection,
    thread_id: &ThreadId,
) -> Result<bool, Error> {
    todo!("package A")
}

pub fn next_claimable_at(
    conn: &Connection,
    options: &ClaimOptions,
    now: DateTimeUtc,
) -> Result<Option<DateTimeUtc>, Error> {
    todo!("package A")
}

/// The thread that holds this native session, imported or started here.
pub fn thread_by_native_session(
    conn: &Connection,
    origin: &ImportOrigin,
) -> Result<Option<ThreadId>, Error> {
    todo!("package A")
}

/// True for an imported thread that has to continue in a copy ([`crate::model::ImportedThread::fork`]).
pub fn import_fork_pending(conn: &Connection, thread_id: &ThreadId) -> Result<bool, Error> {
    todo!("package A")
}
