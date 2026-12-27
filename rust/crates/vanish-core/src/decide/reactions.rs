//! Server commands the reactions send that change one thread only: releasing held messages nobody
//! reviews, and queueing a restart continuation again.

use std::collections::BTreeSet;

use vanish_contracts::{
    DateTimeUtc, MessageId, OrchestrationV2Actor, OrchestrationV2ConversationMessage,
    OrchestrationV2ProviderTurn, OrchestrationV2RunStatus as RunStatus, RunId, ThreadId,
};

use super::plan::PlanBuilder;
use super::{View, thread_state};
use crate::model::{Command, EffectRequest, Error, EventBody, PendingEffect, ServerCommand};
use crate::recovery::notes::continuation_start_retry_delay_ms;

/// The runs a restart cut that `run` goes on from.
fn continued_runs(
    view: &View<'_>,
    thread_id: &ThreadId,
    run: &RunId,
) -> Result<BTreeSet<RunId>, Error> {
    let mut found = BTreeSet::new();
    let mut next = Some(run.clone());
    while let Some(id) = next.take() {
        next = view
            .run(thread_id, &id)?
            .and_then(|run| run.restart_continuation_of_run_id)
            .filter(|source| found.insert(source.clone()));
    }
    Ok(found)
}

/// A hold waits for a person to review what they queued. Nobody reviews messages from agents, the
/// server or scheduled tasks, so a later completed run releases those unless it was stopped. What
/// a restart held behind a `/compact` only waits for that to be done.
fn release_holds(
    plan: &mut PlanBuilder<'_>,
    thread_id: &ThreadId,
    completed_run_id: &RunId,
) -> Result<(), Error> {
    let view = plan.decision().view;
    let runs = view.run_window(thread_id, &[completed_run_id])?;
    let held: Vec<_> = runs
        .iter()
        .filter(|run| run.status == RunStatus::Queued && run.queue_held == Some(true))
        .collect();
    // Only the newest run completing shows the thread moved past the hold; a late update to an
    // older run, overtaken by a failure or Stop, does not.
    if held.is_empty()
        || thread_state::latest_executed_run(&runs).map(|run| &run.id) != Some(completed_run_id)
        || view
            .run_items_of_type(thread_id, completed_run_id, "run_interrupt_request")?
            .iter()
            .any(|item| {
                use super::items::TurnItemExt as _;
                item.item_status().as_str() == "completed"
            })
    {
        return Ok(());
    }
    let Some(thread) = plan.thread(thread_id)? else {
        return Ok(());
    };
    if thread_state::worktree_pending(thread.worktree_path.as_deref(), &runs) {
        return Ok(());
    }
    let compacted = continued_runs(view, thread_id, completed_run_id)?;
    let mut unattended = BTreeSet::<MessageId>::new();
    for run in &held {
        let waited_for = run.queue_held_for_run_id.as_ref();
        if waited_for.is_some_and(|id| compacted.contains(id)) {
            unattended.insert(run.user_message_id.clone());
            continue;
        }
        let message: Option<OrchestrationV2ConversationMessage> =
            view.message(&run.user_message_id)?;
        if message.is_some_and(|message| {
            message.created_by != OrchestrationV2Actor::User || message.scheduled_task_id.is_some()
        }) {
            unattended.insert(run.user_message_id.clone());
        }
    }
    for run in held {
        if !unattended.contains(&run.user_message_id) {
            continue;
        }
        let mut released = run.clone();
        released.queue_held = Some(false);
        let meta = plan
            .meta(thread_id)?
            .run(&released.id)
            .instance(&released.provider_instance_id);
        plan.push(meta, EventBody::RunUpdated(Box::new(released)));
    }
    Ok(())
}

/// Under load a resumed provider can time out before taking the prompt; the restart still owes the
/// turn.
fn retry_continuation(
    plan: &mut PlanBuilder<'_>,
    command: &Command,
    thread_id: &ThreadId,
    run_id: &RunId,
) -> Result<(), Error> {
    let view = plan.decision().view;
    if view.stop_reached(thread_id, run_id)? {
        return Ok(());
    }
    let runs = view.runs(thread_id)?;
    let Some(run) = runs.iter().find(|run| run.id == *run_id) else {
        return Ok(());
    };
    // The attempts of the whole chain count against the same budget.
    let mut turns: Vec<OrchestrationV2ProviderTurn> = Vec::new();
    let mut seen = BTreeSet::new();
    let mut current = Some(run);
    while let Some(run) = current
        && seen.insert(&run.id)
    {
        turns.extend(view.run_records::<OrchestrationV2ProviderTurn>(
            thread_id,
            "provider_turn",
            &run.id,
        )?);
        current = runs
            .iter()
            .find(|other| Some(&other.id) == run.restart_continuation_of_run_id.as_ref());
    }
    let items = view.run_items_of_type(thread_id, run_id, "error")?;
    let Some(delay) = continuation_start_retry_delay_ms(run, &runs, &turns, &items) else {
        return Ok(());
    };
    // A start retry is not a crash: the crash budget goes on unchanged.
    let previous = match &run.restart_continuation_of_run_id {
        Some(of) => view.effect(&format!("effect:restart-continuation:{of}"))?,
        None => None,
    };
    let process_loss_count = previous.and_then(|effect| match effect.request {
        EffectRequest::ProviderRuntimeContinue {
            process_loss_count, ..
        } => process_loss_count,
        _ => None,
    });
    let now = plan.decision().now;
    let delay = i64::try_from(delay).unwrap_or(i64::MAX);
    plan.push_effect(PendingEffect {
        id: format!("effect:restart-continuation:{run_id}"),
        command_id: command.command_id().clone(),
        thread_id: thread_id.clone(),
        request: EffectRequest::ProviderRuntimeContinue {
            source_run_id: run_id.clone(),
            process_loss_count,
            cause: None,
        },
        available_at: DateTimeUtc::from_epoch_millis(now.epoch_millis().saturating_add(delay)).ok(),
    });
    Ok(())
}

pub(super) fn decide(plan: &mut PlanBuilder<'_>, command: &Command) -> Result<(), Error> {
    match command {
        Command::Server(server) => match server.as_ref() {
            ServerCommand::ThreadHoldsRelease {
                thread_id,
                completed_run_id,
                ..
            } => release_holds(plan, thread_id, completed_run_id),
            ServerCommand::RestartContinuationRetry {
                thread_id, run_id, ..
            } => retry_continuation(plan, command, thread_id, run_id),
            _ => Err(super::policy::refused(
                command.command_id(),
                server.type_name(),
                "Not a reaction command.",
            )),
        },
        Command::Client(_) => Ok(()),
    }
}
