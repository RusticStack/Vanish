//! Queued runs (`QueuedRunOrder.ts`), and the helpers other planners use on them. Package C.

mod commands;

pub(crate) use commands::disabled_for_project;
pub(crate) mod start;

use std::collections::HashMap;

use vanish_contracts::{
    MessageId, OrchestrationV2AppThread, OrchestrationV2ConversationMessage,
    OrchestrationV2ExecutionNode, OrchestrationV2ExecutionNodeStatus, OrchestrationV2Run,
    OrchestrationV2RunAttempt, OrchestrationV2RunAttemptStatus, OrchestrationV2RunStatus, RunId,
    ThreadId,
};

use super::{PlanBuilder, pull_requests};
use crate::model::{Error, EventBody};

pub(super) use commands::{cancel, decide};

/// The ordinal of the thread's next run.
#[must_use]
pub fn next_run_ordinal(runs: &[OrchestrationV2Run]) -> u64 {
    runs.iter().map(|run| run.ordinal).max().unwrap_or(0) + 1
}

/// A queued run that was cancelled never ran and supersedes nothing.
#[must_use]
pub fn cancelled_before_start(run: &OrchestrationV2Run) -> bool {
    run.status == OrchestrationV2RunStatus::Cancelled
        && run.started_at.is_none()
        && run.restart_continuation_of_run_id.is_none()
}

/// The highest-ordinal run that left the queue.
#[must_use]
pub fn latest_started_run(runs: &[OrchestrationV2Run]) -> Option<&OrchestrationV2Run> {
    runs.iter()
        .filter(|run| {
            run.status != OrchestrationV2RunStatus::Queued && !cancelled_before_start(run)
        })
        .reduce(|latest, run| {
            if run.ordinal > latest.ordinal {
                run
            } else {
                latest
            }
        })
}

/// Which messages a queued run can carry, in the order their lanes take turns at a tie.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Lane {
    Completion,
    Notification,
    Message,
}

fn lane(message: &OrchestrationV2ConversationMessage) -> Lane {
    if message.delegated_completion.is_some() {
        Lane::Completion
    } else if message.notification.is_some() {
        Lane::Notification
    } else {
        Lane::Message
    }
}

/// A delegated completion or wake notification: delivered in request order, never moved by hand.
#[must_use]
pub fn is_automatic_completion_run(
    messages: &[OrchestrationV2ConversationMessage],
    run: &OrchestrationV2Run,
) -> bool {
    messages
        .iter()
        .any(|message| message.id == run.user_message_id && lane(message) != Lane::Message)
}

fn queue_position(run: &OrchestrationV2Run) -> u64 {
    run.queue_position.flatten().unwrap_or(run.ordinal)
}

/// The queued runs in the order they start. Each lane keeps its stored queue order and the lanes
/// interleave by request time, so no kind can hold another back while more of it keeps
/// arriving. `messages` must hold the messages of the queued runs.
#[must_use]
pub fn queued_runs_in_delivery_order<'a>(
    runs: &'a [OrchestrationV2Run],
    messages: &[OrchestrationV2ConversationMessage],
) -> Vec<&'a OrchestrationV2Run> {
    let mut queued: Vec<&OrchestrationV2Run> = runs
        .iter()
        .filter(|run| run.status == OrchestrationV2RunStatus::Queued)
        .collect();
    if queued.len() < 2 {
        return queued;
    }
    let lanes: HashMap<&MessageId, Lane> = messages
        .iter()
        .map(|message| (&message.id, lane(message)))
        .collect();
    queued.sort_by_key(|run| (queue_position(run), run.ordinal));
    let lane_of = |run: &OrchestrationV2Run| {
        lanes
            .get(&run.user_message_id)
            .copied()
            .unwrap_or(Lane::Message)
    };
    if queued.iter().all(|run| lane_of(run) == Lane::Message) {
        return queued;
    }
    let mut waiting: Vec<std::collections::VecDeque<&OrchestrationV2Run>> =
        [Lane::Completion, Lane::Notification, Lane::Message]
            .iter()
            .map(|lane| {
                queued
                    .iter()
                    .copied()
                    .filter(|run| lane_of(run) == *lane)
                    .collect()
            })
            .collect();
    let mut ordered = Vec::with_capacity(queued.len());
    while let Some(lane) = (0..waiting.len())
        .filter(|&lane| !waiting[lane].is_empty())
        .min_by_key(|&lane| waiting[lane].front().map(|run| run.requested_at))
    {
        ordered.extend(waiting[lane].pop_front());
    }
    ordered
}

/// The queued run that starts next, when the queue is not held. `messages` must hold the
/// messages of the queued runs and every message with a notification.
#[must_use]
pub fn next_queued_run<'a>(
    thread: &OrchestrationV2AppThread,
    runs: &'a [OrchestrationV2Run],
    messages: &[OrchestrationV2ConversationMessage],
) -> Option<&'a OrchestrationV2Run> {
    queued_runs_in_delivery_order(runs, messages)
        .into_iter()
        .find(|run| {
            run.queue_held != Some(true)
                && !pull_requests::wake_awaits_read(
                    thread,
                    messages,
                    messages
                        .iter()
                        .find(|message| message.id == run.user_message_id),
                )
        })
}

/// Adds the events that cancel a queued run and what was made for it.
pub fn cancel_queued_run(
    plan: &mut PlanBuilder<'_>,
    thread_id: &ThreadId,
    run_id: &RunId,
) -> Result<(), Error> {
    let view = plan.decision().view;
    let now = plan.decision().now;
    let Some(mut run) = plan
        .live_runs(thread_id)?
        .into_iter()
        .find(|run| run.id == *run_id)
    else {
        return Ok(());
    };
    let root: Option<OrchestrationV2ExecutionNode> = match &run.root_node_id {
        Some(id) => view.record("node", id.as_str())?,
        None => None,
    };
    let attempt: Option<OrchestrationV2RunAttempt> = match &run.active_attempt_id {
        Some(id) => view.record("attempt", id.as_str())?,
        None => None,
    };
    run.status = OrchestrationV2RunStatus::Cancelled;
    run.queue_position = Some(None);
    run.completed_at = Some(now);
    let meta = plan.meta(thread_id)?.of_run(&run);
    let instance = run.provider_instance_id.clone();
    let id = run.id.clone();
    plan.push(meta, EventBody::RunUpdated(Box::new(run)));
    let Some(mut root) = root else {
        return Ok(());
    };
    if let Some(mut attempt) = attempt {
        attempt.status = OrchestrationV2RunAttemptStatus::Cancelled;
        attempt.completed_at = Some(now);
        let meta = plan
            .meta(thread_id)?
            .run(&id)
            .node(&root.id)
            .instance(&instance);
        plan.push(meta, EventBody::RunAttemptUpdated(Box::new(attempt)));
    }
    root.status = OrchestrationV2ExecutionNodeStatus::Cancelled;
    root.completed_at = Some(now);
    let meta = plan
        .meta(thread_id)?
        .run(&id)
        .node(&root.id)
        .instance(&instance);
    plan.push(meta, EventBody::NodeUpdated(Box::new(root)));
    Ok(())
}

/// Moves a queued run to `position`.
pub(super) fn set_position(
    plan: &mut PlanBuilder<'_>,
    run: &OrchestrationV2Run,
    position: u64,
) -> Result<(), Error> {
    let mut meta = plan
        .meta(&run.thread_id)?
        .run(&run.id)
        .instance(&run.provider_instance_id);
    meta.node_id = run.root_node_id.clone();
    let mut run = run.clone();
    run.queue_position = Some(Some(position));
    plan.push(meta, EventBody::RunUpdated(Box::new(run)));
    Ok(())
}
