//! Ids (`IdAllocator.ts`): the random source behind [`IdSource`], and the ids derived from
//! other ids, which are the same every time. Pure: no clock, no global random source. Package A.
// Signatures from package 0. Package A implements them and removes this line.
#![allow(unused_variables, dead_code)]

use vanish_contracts::{
    CommandId, MessageId, NodeId, ProviderDriverKind, ProviderInstanceId, ProviderSessionId,
    ProviderThreadId, ProviderTurnId, RunAttemptId, RunId, RuntimeRequestId, ThreadId, TurnItemId,
};

use crate::model::{IdRequest, IdSource};

/// The live id source. Event ids are time ordered, so new index entries stay together.
pub struct RandomIds {
    clock: std::sync::Arc<dyn crate::model::Clock>,
}

impl RandomIds {
    #[must_use]
    pub fn new(clock: std::sync::Arc<dyn crate::model::Clock>) -> Self {
        Self { clock }
    }
}

impl IdSource for RandomIds {
    fn allocate(&self, request: IdRequest<'_>) -> String {
        todo!("package A")
    }
}

#[must_use]
pub fn thread_from_provider_thread(
    driver: &ProviderDriverKind,
    provider_instance_id: Option<&ProviderInstanceId>,
    native_thread_id: &str,
) -> ThreadId {
    todo!("package A")
}

/// Hashed: agents quote these ids back to tools.
#[must_use]
pub fn subagent_thread(
    driver: &ProviderDriverKind,
    provider_instance_id: Option<&ProviderInstanceId>,
    native_thread_id: &str,
) -> ThreadId {
    todo!("package A")
}

/// `derive.providerSession`.
#[must_use]
pub fn shared_provider_session(provider_instance_id: &ProviderInstanceId) -> ProviderSessionId {
    todo!("package A")
}

#[must_use]
pub fn delegated_task_node(command_id: &CommandId) -> NodeId {
    todo!("package A")
}

#[must_use]
pub fn delegated_task_thread(command_id: &CommandId) -> ThreadId {
    todo!("package A")
}

#[must_use]
pub fn delegated_task_message(command_id: &CommandId) -> MessageId {
    todo!("package A")
}

#[must_use]
pub fn delegated_task_turn_item(command_id: &CommandId) -> TurnItemId {
    todo!("package A")
}

#[must_use]
pub fn created_thread_turn_item(command_id: &CommandId) -> TurnItemId {
    todo!("package A")
}

#[must_use]
pub fn run(thread_id: &ThreadId, ordinal: u64) -> RunId {
    todo!("package A")
}

#[must_use]
pub fn run_attempt(run_id: &RunId, attempt_ordinal: u64) -> RunAttemptId {
    todo!("package A")
}

#[must_use]
pub fn root_node(run_id: &RunId) -> NodeId {
    todo!("package A")
}

#[must_use]
pub fn root_node_attempt(run_id: &RunId, attempt_ordinal: u64) -> NodeId {
    todo!("package A")
}

#[must_use]
pub fn user_turn_item(message_id: &MessageId) -> TurnItemId {
    todo!("package A")
}

#[must_use]
pub fn run_signal_turn_item(run_id: &RunId, signal: &str) -> TurnItemId {
    todo!("package A")
}

#[must_use]
pub fn pending_provider_thread(
    driver: &ProviderDriverKind,
    attempt_id: &RunAttemptId,
) -> ProviderThreadId {
    todo!("package A")
}

#[must_use]
pub fn provider_thread(
    driver: &ProviderDriverKind,
    provider_instance_id: Option<&ProviderInstanceId>,
    native_thread_id: &str,
) -> ProviderThreadId {
    todo!("package A")
}

#[must_use]
pub fn reimported_provider_thread(
    provider_thread_id: &ProviderThreadId,
    thread_id: &ThreadId,
) -> ProviderThreadId {
    todo!("package A")
}

#[must_use]
pub fn provider_turn(driver: &ProviderDriverKind, native_turn_id: &str) -> ProviderTurnId {
    todo!("package A")
}

#[must_use]
pub fn node_from_provider_item(driver: &ProviderDriverKind, native_item_id: &str) -> NodeId {
    todo!("package A")
}

#[must_use]
pub fn message_from_provider_item(driver: &ProviderDriverKind, native_item_id: &str) -> MessageId {
    todo!("package A")
}

#[must_use]
pub fn turn_item_from_provider_item(
    driver: &ProviderDriverKind,
    native_item_id: &str,
) -> TurnItemId {
    todo!("package A")
}

#[must_use]
pub fn approval_node(request_id: &RuntimeRequestId) -> NodeId {
    todo!("package A")
}

#[must_use]
pub fn approval_turn_item(request_id: &RuntimeRequestId) -> TurnItemId {
    todo!("package A")
}
