//! Delegated tasks, created-thread records, completion delivery. Remote delegated tasks are records and commands only; their transport comes later. Package D.
// Signatures from package 0. Package D implements them and removes this line.
#![allow(unused_variables, dead_code)]

use vanish_contracts::{MessageId, OrchestrationV2CommandMessageDispatch, RunId, ThreadId};

use super::PlanBuilder;
use crate::model::{Command, Error};

/// A new message of a delegated task's thread keeps its parent's record of the task current
/// (`recordSubagentFollowup`). Runs after the message is planned.
pub(super) fn record_followup(
    plan: &mut PlanBuilder<'_>,
    message: &OrchestrationV2CommandMessageDispatch,
) -> Result<(), Error> {
    todo!("package D")
}

/// A completion delivery that reached the parent takes the tasks that finished meanwhile along
/// (`acceptDelegatedCompletionDelivery`). Returns the parent run.
pub(super) fn accept_completion_delivery(
    plan: &mut PlanBuilder<'_>,
    thread_id: &ThreadId,
    message_id: &MessageId,
) -> Result<Option<RunId>, Error> {
    todo!("package D")
}

/// Plans the commands [`super::decide`] sends here.
pub(super) fn decide(plan: &mut PlanBuilder<'_>, command: &Command) -> Result<(), Error> {
    todo!("package D")
}
