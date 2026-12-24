//! Automatic continuations are checked again under the thread lock: what made them due may have
//! changed. A stale one gets an accepted receipt and changes no work, so it is not retried.

use super::*;
use crate::decide::{limit_recovery, restart_note};

/// Whether the usage-limit continuation is still wanted. When not, the thread is rewritten here:
/// a recovery that only has to wait takes a new request id, so it can be asked for again.
pub(super) fn usage_limit_still_due(
    plan: &mut PlanBuilder<'_>,
    command: &MessageDispatch,
    thread: &OrchestrationV2AppThread,
    runs: &[OrchestrationV2Run],
) -> Result<bool, Error> {
    let view = plan.decision().view;
    let now = plan.decision().now;
    let errors = view.turn_items_of_type(&thread.id, "error")?;
    let run = thread_state::usage_limit_blocked_run(runs, &errors, None);
    let recovery = thread.limit_recovery.clone().flatten();
    let pending = pending_request(view, &thread.id)?;
    let snoozed = thread
        .snoozed_until
        .flatten()
        .is_some_and(|until| until > now);
    let due = match (run, &recovery) {
        (Some(run), Some(recovery)) => {
            Some(&run.id) == command.usage_limit_continuation_of_run_id.as_ref()
                && recovery.auto_resume
                && recovery.request_id == command.usage_limit_recovery_request_id
                && recovery.run_id == run.id
                && thread_state::usage_limit_recovery_reset_at(
                    run,
                    &view.runs(&thread.id)?,
                    &errors,
                )
                .as_deref()
                    == Some(recovery.reset_at.as_str())
                && DateTimeUtc::parse(&recovery.reset_at).is_some_and(|reset| reset <= now)
                && thread.archived_at.is_none()
                && thread.deleted_at.is_none()
                && thread.settled_override != Some(Settled::Settled)
                && thread.provider_instance_id == run.provider_instance_id
                && !pending
                && !snoozed
                && limit_recovery::shows_limit(view.conn(), thread, run)?
        }
        _ => false,
    };
    if due {
        return Ok(true);
    }
    let mut rewritten = thread.clone();
    if let Some(mut recovery) = recovery
        && recovery.auto_resume
        && recovery.request_id == command.usage_limit_recovery_request_id
        && Some(&recovery.run_id) == command.usage_limit_continuation_of_run_id.as_ref()
        && (thread.archived_at.is_some()
            || run.is_none_or(|run| run.provider_instance_id != thread.provider_instance_id)
            || pending
            || snoozed)
    {
        recovery.request_id = Some(command.command_id.clone());
        rewritten.limit_recovery = Some(Some(recovery));
    }
    leave_unchanged(plan, rewritten)?;
    Ok(false)
}

/// Whether the continuation of a run the restart cut is still wanted.
pub(super) fn restart_still_due(
    plan: &PlanBuilder<'_>,
    command: &MessageDispatch,
    thread: &OrchestrationV2AppThread,
    runs: &[OrchestrationV2Run],
    source_id: &RunId,
) -> Result<bool, Error> {
    let view = plan.decision().view;
    let now = plan.decision().now;
    let Some(source) = find(runs, source_id) else {
        return Ok(false);
    };
    let turns = run_turns(view, &command.thread_id, &source.id)?;
    if !(restart_note::is_continuation_source(source, &turns)
        || restart_note::continuation_failed_before_prompt(source, &turns))
        || thread.provider_instance_id != source.provider_instance_id
        || runs.iter().any(|run| {
            run.id != source.id
                && run.status != RunStatus::Queued
                && !queue::cancelled_before_start(run)
                && thread_state::run_ran_after(run, source)
        })
    {
        return Ok(false);
    }
    let requests = view.runtime_requests(&thread.id)?;
    let secrets = view.run_items_of_type(&thread.id, &source.id, "secret_request")?;
    Ok(restart_note::continuation_block_reason(
        thread,
        &requests,
        &turns,
        &secrets,
        source,
        now,
        restart_note::is_note_source(source, &turns),
    )
    .is_none()
        && !view.stop_reached(&thread.id, &source.id)?)
}
