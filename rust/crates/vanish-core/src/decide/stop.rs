//! Stop: `thread.stop`, `run.interrupt`, `subagent.stop` and background work. Package C.
// Signatures from package 0. Package C implements them and removes this line.
#![allow(unused_variables, dead_code)]

use vanish_contracts::{OrchestrationV2CommandMessageDispatch, RunId};

use super::PlanBuilder;
use crate::model::{Command, Error};

/// Stops the run a queued message must go ahead of (`stopRunForQueuedCommand`).
pub(super) fn stop_for_queued_command(
    plan: &mut PlanBuilder<'_>,
    command: &OrchestrationV2CommandMessageDispatch,
    queued_run_id: &RunId,
    target_run_id: &RunId,
    reason: &str,
) -> Result<(), Error> {
    todo!("package C: run.interrupt")
}

/// Plans the commands [`super::decide`] sends here.
pub(super) fn decide(plan: &mut PlanBuilder<'_>, command: &Command) -> Result<(), Error> {
    todo!("package C")
}
