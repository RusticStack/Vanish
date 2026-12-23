//! Queued runs (`QueuedRunOrder.ts`), and the helpers other planners use on them. Package C.
// Signatures from package 0. Package C implements them and removes this line.
#![allow(unused_variables, dead_code)]

use vanish_contracts::{OrchestrationV2Run, RunId, ThreadId};

use super::PlanBuilder;
use crate::model::{Command, Error};

/// Plans the commands [`super::decide`] sends here.
pub(super) fn decide(plan: &mut PlanBuilder<'_>, command: &Command) -> Result<(), Error> {
    todo!("package C")
}

/// The ordinal of the thread's next run.
pub fn next_run_ordinal(runs: &[OrchestrationV2Run]) -> u64 {
    todo!("package C")
}

/// The queued run that starts next, when the queue is not held.
pub fn next_queued_run(runs: &[OrchestrationV2Run]) -> Option<&OrchestrationV2Run> {
    todo!("package C")
}

/// Adds the events that cancel a queued run and what was made for it.
pub fn cancel_queued_run(
    plan: &mut PlanBuilder<'_>,
    thread_id: &ThreadId,
    run_id: &RunId,
) -> Result<(), Error> {
    todo!("package C")
}
