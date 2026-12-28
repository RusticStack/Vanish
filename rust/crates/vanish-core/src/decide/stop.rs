//! Stop: `thread.stop`, `run.interrupt`, `subagent.stop` and what the provider reports about
//! stopped work.

mod background;
mod hold;
mod interrupt;
mod tasks;

use vanish_contracts::{
    CommandId, OrchestrationV2Command, OrchestrationV2Run, OrchestrationV2RunStatus as RunStatus,
    OrchestrationV2ThreadReference, RunId, ThreadId,
};

use super::{PlanBuilder, queue};
use crate::model::{
    Command, EffectCancellation, EffectRequest, Error, EventBody, PendingEffect, ServerCommand,
};

/// What one Stop asks for.
#[derive(Clone, Copy)]
pub(super) struct Stop<'c> {
    pub command_id: &'c CommandId,
    pub thread_id: &'c ThreadId,
    pub reason: Option<&'c str>,
    pub stopped_by: Option<&'c OrchestrationV2ThreadReference>,
}

/// The run a queued command goes ahead of.
pub(super) struct QueuedStop<'c> {
    pub command_id: &'c CommandId,
    pub thread_id: &'c ThreadId,
    pub queued_run_id: &'c RunId,
    /// Absent when the running turn is left to finish.
    pub target_run_id: Option<&'c RunId>,
    pub reason: &'c str,
    pub stopped_by: Option<OrchestrationV2ThreadReference>,
}

/// Puts a queued command first and, given a target, stops the run in its way. A stop that
/// fails leaves the command waiting for the turn to end.
pub(super) fn stop_for_queued_command(
    plan: &mut PlanBuilder<'_>,
    stop: &QueuedStop<'_>,
) -> Result<(), Error> {
    let runs = plan.live_runs(stop.thread_id)?;
    let mut messages = Vec::new();
    for run in runs.iter().filter(|run| run.status == RunStatus::Queued) {
        messages.extend(plan.message(&run.user_message_id)?);
    }
    let others = queue::queued_runs_in_delivery_order(&runs, &messages)
        .into_iter()
        .filter(|run| {
            run.id != *stop.queued_run_id && !queue::is_automatic_completion_run(&messages, run)
        });
    for (index, run) in others.enumerate() {
        let position = index as u64 + 2;
        if run.queue_position == Some(Some(position)) {
            continue;
        }
        queue::set_position(plan, run, position)?;
    }
    let Some(target) = stop.target_run_id else {
        return Ok(());
    };
    let mark = plan.mark();
    let interrupt = interrupt::Interrupt {
        stop: Stop {
            command_id: stop.command_id,
            thread_id: stop.thread_id,
            reason: Some(stop.reason),
            stopped_by: stop.stopped_by.as_ref(),
        },
        run_id: target,
        hold_queue: false,
        allow_already_settled: false,
    };
    match interrupt::run_interrupt(plan, &interrupt) {
        Ok(cancellation) => cancel(plan, cancellation),
        Err(error) => {
            tracing::warn!(
                thread_id = stop.thread_id.as_str(),
                run_id = target.as_str(),
                ?error,
                "queued command could not stop the running turn"
            );
            plan.rewind(mark);
        }
    }
    Ok(())
}

pub(super) fn decide(plan: &mut PlanBuilder<'_>, command: &Command) -> Result<(), Error> {
    match command {
        Command::Client(command) => match command.as_ref() {
            OrchestrationV2Command::RunInterrupt(command) => run_interrupt(plan, command, false),
            OrchestrationV2Command::ThreadStop(command) => hold::thread_stop(plan, command),
            OrchestrationV2Command::SubagentStop(command) => tasks::subagent_stop(plan, command),
            _ => Ok(()),
        },
        Command::Server(command) => match command.as_ref() {
            ServerCommand::InterruptIfRunning(command) => run_interrupt(plan, command, true),
            ServerCommand::ThreadInterruptUnresponsive {
                thread_id,
                provider_thread_id,
                provider_turn_id,
                ..
            } => interrupt::unresponsive(plan, thread_id, provider_thread_id, provider_turn_id),
            ServerCommand::ThreadBackgroundWorkSettle {
                command_id,
                thread_id,
                provider_thread_id,
                provider_turn_id,
                reason,
                subagent,
            } => background::settle(
                plan,
                &background::Settle {
                    command_id,
                    thread_id,
                    provider_thread_id,
                    provider_turn_id,
                    reason: reason.as_deref(),
                    subagent: subagent.as_deref(),
                },
            ),
            _ => Ok(()),
        },
    }
}

fn run_interrupt(
    plan: &mut PlanBuilder<'_>,
    command: &vanish_contracts::OrchestrationV2CommandRunInterrupt,
    allow_already_settled: bool,
) -> Result<(), Error> {
    let stop = Stop {
        command_id: &command.command_id,
        thread_id: &command.thread_id,
        reason: command.reason.as_deref(),
        stopped_by: command.stopped_by.as_ref(),
    };
    // A restart left this run stopping, so only the request is still to be recorded.
    if let Some(run_id) = plan.decision().context.pending_restart_stop.clone() {
        if let Some(run) = plan.decision().view.run(stop.thread_id, &run_id)? {
            hold::mark_stopped_run(plan, &stop, &run, false)?;
        }
        return Ok(());
    }
    let hold_queue = command.hold_queue == Some(true);
    let cancellation = interrupt::run_interrupt(
        plan,
        &interrupt::Interrupt {
            stop,
            run_id: &command.run_id,
            hold_queue,
            allow_already_settled,
        },
    )?;
    cancel(plan, cancellation);
    if hold_queue {
        // Stop must still commit when a child cannot be read.
        let mark = plan.mark();
        if let Err(error) = tasks::cancel_idle_orphans(plan, &command.thread_id) {
            tracing::warn!(
                thread_id = command.thread_id.as_str(),
                ?error,
                "Stop could not cancel orphaned delegated follow-ups"
            );
            plan.rewind(mark);
        }
        delegated_tasks_stop(plan, &command.thread_id, command.reason.clone())?;
    }
    Ok(())
}

/// Record the stop and the user's pending move as one command. A later turn is never stopped.
pub(super) fn for_move(
    plan: &mut PlanBuilder<'_>,
    command_id: &CommandId,
    thread_id: &ThreadId,
    run_id: &RunId,
) -> Result<(), Error> {
    let interrupt = interrupt::Interrupt {
        stop: Stop {
            command_id,
            thread_id,
            reason: Some("Stopped to move this thread to another machine"),
            stopped_by: None,
        },
        run_id,
        hold_queue: false,
        allow_already_settled: false,
    };
    let cancellation = interrupt::run_interrupt(plan, &interrupt)?;
    // An ordinary Stop can close a run whose provider vanished. A move needs a live reply.
    if plan.events().iter().any(|event| matches!(event,
        crate::model::DomainEvent::RunUpdated(event) if event.payload.id == *run_id && event.payload.status == RunStatus::Interrupted
    )) {
        return Err(super::policy::refused(command_id, "thread.handoff.update",
            "The agent cannot confirm a stop. Check the thread before moving it.".to_owned()));
    }
    cancel(plan, cancellation);
    Ok(())
}

fn cancel(plan: &mut PlanBuilder<'_>, cancellation: Option<EffectCancellation>) {
    if let Some(cancellation) = cancellation {
        plan.cancel_effects(cancellation);
    }
}

fn delegated_tasks_stop(
    plan: &mut PlanBuilder<'_>,
    thread_id: &ThreadId,
    reason: Option<String>,
) -> Result<(), Error> {
    let command_id = command_id(plan, thread_id)?;
    plan.effect(
        format!("effect:{command_id}:delegated-tasks.stop"),
        thread_id,
        EffectRequest::DelegatedTasksStop { reason },
    );
    Ok(())
}

fn command_id(plan: &PlanBuilder<'_>, thread_id: &ThreadId) -> Result<CommandId, Error> {
    plan.decision()
        .context
        .command_id
        .clone()
        .ok_or_else(|| Error::Projection {
            thread_id: thread_id.clone(),
            cause: Some("a stop needs a command".to_owned()),
        })
}

/// The turn-end checkpoint of a run Stop settled.
fn capture_checkpoint(
    plan: &mut PlanBuilder<'_>,
    run: &OrchestrationV2Run,
    scope_id: vanish_contracts::CheckpointScopeId,
) -> Result<(), Error> {
    let command_id = format!("command:effect:checkpoint.capture:{}", run.id);
    let command_id = CommandId::new(command_id.as_str())
        .map_err(|_| super::plan::invalid_id(&run.thread_id, "command", &command_id))?;
    plan.push_effect(PendingEffect {
        id: format!("effect:checkpoint.capture:{}", run.id),
        command_id,
        thread_id: run.thread_id.clone(),
        request: EffectRequest::CheckpointCapture {
            run_id: run.id.clone(),
            scope_id,
        },
        available_at: None,
    });
    Ok(())
}

/// A turn item as a planned event of its run.
fn push_item(
    plan: &mut PlanBuilder<'_>,
    run: &OrchestrationV2Run,
    node_id: &vanish_contracts::NodeId,
    item: vanish_contracts::OrchestrationV2TurnItem,
) -> Result<(), Error> {
    let meta = plan
        .meta(&run.thread_id)?
        .run(&run.id)
        .node(node_id)
        .instance(&run.provider_instance_id);
    plan.push(meta, EventBody::TurnItemUpdated(Box::new(item)));
    Ok(())
}
