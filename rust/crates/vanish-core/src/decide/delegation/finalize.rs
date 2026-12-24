//! The reactions that bring a delegated task's result back to its parent
//! (`finalizeAppOwnedSubagent`, `finalizeDelegatedCompletionDelivery` and
//! `reopenUnreadDelegatedSteers` in `Orchestrator.ts`). Each is a server command the reactions
//! send, so it reads and writes under the parent's lock. Package D.

use std::collections::{BTreeMap, BTreeSet};

use vanish_contracts::{
    CommandId, ContextTransferId, NodeId, OrchestrationV2AppThread,
    OrchestrationV2AppThreadForkedFrom,
    OrchestrationV2AppThreadLineageRelationshipToParent as Relationship,
    OrchestrationV2ContextTransfer, OrchestrationV2ContextTransferStatus,
    OrchestrationV2ContextTransferType, OrchestrationV2ConversationMessage,
    OrchestrationV2DelegatedCompletionCohort,
    OrchestrationV2DelegatedCompletionCohortDisposition as Disposition,
    OrchestrationV2DelegatedCompletionDelivery,
    OrchestrationV2DelegatedCompletionTaskDeliveryState as DeliveryState,
    OrchestrationV2NotificationSource, OrchestrationV2ProviderSessionStatus as SessionStatus,
    OrchestrationV2ProviderThread, OrchestrationV2Run, OrchestrationV2RunStatus as RunStatus,
    OrchestrationV2Subagent, OrchestrationV2TurnItem, OrchestrationV2TurnItemStatus as ItemStatus,
    RunId, ThreadId,
};

use super::{
    allocate_message, delivery, delivery_state, find_run, find_task, is_app_owned,
    is_terminal_task, node_status, plan_completion_delivery, push_item, push_node, push_run,
    push_task, task_node_and_item, thread,
};
use crate::decide::items::TurnItemExt as _;
use crate::decide::plan::PlanBuilder;
use crate::decide::runs::detach_session;
use crate::decide::task_result::{
    ChildOutput, ProgressState, cancel_covers_run, delegated_task_progress,
    delegated_task_report_runs, subagent_result_for_run, terminal_task_status,
};
use crate::decide::thread_state;
use crate::model::{Error, EventBody, IdRequest};
use crate::recovery::notes::{
    delegated_delivery_start_retry, delegated_task_awaits_work, delegated_task_result_run,
    delegated_task_runs, run_outcome,
};

/// The records of a child thread that tell whether its tasks have their result.
struct Child {
    thread: std::rc::Rc<OrchestrationV2AppThread>,
    runs: Vec<OrchestrationV2Run>,
    /// The user messages: prompts, wakes and monitor updates.
    messages: Vec<OrchestrationV2ConversationMessage>,
    subagents: Vec<OrchestrationV2Subagent>,
    provider_threads: Vec<OrchestrationV2ProviderThread>,
    /// The runs holding a steer nobody read yet.
    unread_steers: BTreeSet<RunId>,
}

impl Child {
    fn read(plan: &PlanBuilder<'_>, thread_id: &ThreadId) -> Result<Self, Error> {
        let view = plan.decision().view;
        let open = view.open_turn_items(thread_id)?;
        Ok(Self {
            thread: thread(plan, thread_id)?,
            runs: view.runs(thread_id)?.to_vec(),
            messages: view.bodies(
                "messages",
                "SELECT body FROM messages
                 WHERE thread_id = ?1 AND json_extract(body, '$.role') = 'user'
                 ORDER BY created_at, id",
                [thread_id.as_str()],
            )?,
            subagents: view.subagents(thread_id)?.to_vec(),
            provider_threads: view.provider_threads(thread_id)?.to_vec(),
            unread_steers: open
                .iter()
                .filter(|item| is_unread_steer(item))
                .filter_map(|item| item.item_run_id().cloned())
                .collect(),
        })
    }

    fn run_refs(&self) -> Vec<&OrchestrationV2Run> {
        self.runs.iter().collect()
    }
}

/// A steer, or a launch notice, still pending: its provider has not read it.
pub(crate) fn is_unread_steer(item: &OrchestrationV2TurnItem) -> bool {
    if *item.item_status() != ItemStatus::Pending {
        return false;
    }
    match item {
        OrchestrationV2TurnItem::Notification(item) => matches!(
            &item.source,
            OrchestrationV2NotificationSource::System(source)
                if source.launched_thread_id.is_some()
        ),
        OrchestrationV2TurnItem::UserMessage(item) => {
            matches!(
                item.input_intent.as_str(),
                "steer" | "promoted_queued_to_steer"
            )
        }
        _ => false,
    }
}

/// Whether the child still has something to run before `result_run` can be its result.
fn awaits_follow_up(
    plan: &PlanBuilder<'_>,
    child: &Child,
    task_runs: &[&OrchestrationV2Run],
    result_run: &OrchestrationV2Run,
    settled_continuation_of: Option<&RunId>,
) -> Result<bool, Error> {
    // A background task can settle before the terminal reaction has queued an unread steer.
    if child.unread_steers.contains(&result_run.id) {
        return Ok(true);
    }
    let ids: BTreeSet<&RunId> = task_runs.iter().map(|run| &run.id).collect();
    for run in &child.runs {
        let candidate = Some(&run.id) != settled_continuation_of
            && if ids.contains(&run.id) {
                run.id == result_run.id || thread_state::run_ran_after(run, result_run)
            } else {
                run.restart_cancelled_background_work
                    .iter()
                    .flatten()
                    .any(|work| {
                        crate::decide::restart_note::is_awaited(work)
                            && work.run_id.as_ref().is_some_and(|id| ids.contains(id))
                    })
            };
        if candidate
            && plan
                .decision()
                .view
                .effect(&format!("effect:restart-continuation:{}", run.id))?
                .is_some_and(|effect| {
                    matches!(
                        effect.status,
                        crate::model::EffectStatus::Pending | crate::model::EffectStatus::Running
                    )
                })
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// `delegated_task.finalize`: gives every task of `child_id` that has its result to the parent,
/// and keeps the status of the others in step with the run `sync_run_id`.
pub(super) fn finalize(
    plan: &mut PlanBuilder<'_>,
    parent_id: &ThreadId,
    child_id: &ThreadId,
    sync_run_id: Option<&RunId>,
    settled_continuation_of: Option<&RunId>,
) -> Result<(), Error> {
    let Some(child_thread) = plan.thread(child_id)? else {
        return Ok(());
    };
    let Some(OrchestrationV2AppThreadForkedFrom::Node(forked)) = &child_thread.forked_from else {
        return Ok(());
    };
    if child_thread.lineage.relationship_to_parent != Some(Relationship::Subagent)
        || child_thread.lineage.parent_thread_id.as_ref() != Some(parent_id)
    {
        return Ok(());
    }
    let first_task = forked.node_id.clone();
    let view = plan.decision().view;
    let result_sent = view.context_transfers(child_id)?.iter().any(|transfer| {
        transfer.r#type == OrchestrationV2ContextTransferType::SubagentResult
            && transfer.source_thread_id == *child_id
            && transfer.target_thread_id == *parent_id
    });
    let tasks: Vec<OrchestrationV2Subagent> = view
        .bodies::<OrchestrationV2Subagent>(
            "subagents",
            "SELECT body FROM subagents WHERE child_thread_id = ?1 ORDER BY rowid",
            [child_id.as_str()],
        )?
        .into_iter()
        .filter(|task| {
            task.thread_id == *parent_id
                && is_app_owned(task)
                && !(task.result.is_some() && result_sent)
        })
        .collect();
    if tasks.is_empty() {
        return Ok(());
    }
    let child = Child::read(plan, child_id)?;
    let runs = child.run_refs();
    let unsettled = tasks
        .iter()
        .any(|task| task.id == first_task && task.cancelled_run_id.is_none());
    let progress = delegated_task_progress(
        &runs,
        &child.messages,
        &child.subagents,
        &child.provider_threads,
        unsettled,
    );
    // A cancelled task does not wait for the work its cancel is stopping.
    let cancel_awaits = progress.state == ProgressState::Working && !progress.only_awaits_user_run;
    for task in tasks {
        if task.id == first_task
            && if task.cancelled_run_id.is_some() {
                cancel_awaits
            } else {
                progress.state != ProgressState::ResultAvailable
            }
        {
            continue;
        }
        finalize_task(
            plan,
            parent_id,
            &child,
            &first_task,
            task,
            progress.result_run,
            sync_run_id,
            settled_continuation_of,
        )?;
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn finalize_task(
    plan: &mut PlanBuilder<'_>,
    parent_id: &ThreadId,
    child: &Child,
    first_task: &NodeId,
    task: OrchestrationV2Subagent,
    result_run: Option<&OrchestrationV2Run>,
    sync_run_id: Option<&RunId>,
    settled_continuation_of: Option<&RunId>,
) -> Result<(), Error> {
    let child_id = child.thread.id.clone();
    let all_runs = child.run_refs();
    let task_runs = delegated_task_runs(&child.runs, &child.messages, &task.id);
    let child_run = if task_runs.is_empty() {
        result_run.filter(|_| task.id == *first_task)
    } else {
        delegated_task_result_run(&task_runs)
    };
    let Some(child_run) = child_run else {
        return Ok(());
    };
    let mut outcome = run_outcome(child_run);
    let Some(mut status) = terminal_task_status(outcome) else {
        if child_run.delegated_task_id.is_some() && Some(&child_run.id) == sync_run_id {
            return sync_status(plan, task, child_run);
        }
        return Ok(());
    };
    // A follow-up ends with the work it awaits, as the original task does. A cancelled task does
    // not wait for the background work its cancel is stopping.
    let provider_threads: &[OrchestrationV2ProviderThread] = if task.cancelled_run_id.is_none() {
        &child.provider_threads
    } else {
        &[]
    };
    if delegated_task_awaits_work(&task_runs, &child.subagents, provider_threads) {
        return Ok(());
    }
    let follow_up_runs = if task_runs.is_empty() {
        &all_runs
    } else {
        &task_runs
    };
    if awaits_follow_up(
        plan,
        child,
        follow_up_runs,
        child_run,
        settled_continuation_of,
    )? {
        return Ok(());
    }

    let mut report_from = child_run.clone();
    report_from.status = outcome;
    // A run queued behind the report can end the task without saying anything.
    let report_runs = delegated_task_report_runs(&all_runs, &child.messages, &report_from);
    let mut items = Vec::new();
    let mut messages = Vec::new();
    let mut turns = Vec::new();
    let mut attempts = Vec::new();
    for run in std::iter::once(child_run).chain(report_runs.iter().copied()) {
        let view = plan.decision().view;
        items.extend(view.run_turn_items(&child_id, &run.id)?);
        messages.extend(view.bodies::<OrchestrationV2ConversationMessage>(
            "messages",
            "SELECT body FROM messages
             WHERE thread_id = ?1 AND run_id = ?2 AND json_extract(body, '$.role') = 'assistant'",
            [child_id.as_str(), run.id.as_str()],
        )?);
        let (run_turns, run_attempts) = super::run_turn(plan, &child_id, run)?;
        turns.extend(run_turns);
        if run.id == child_run.id {
            attempts = run_attempts;
        }
    }

    let transfers = plan.decision().view.context_transfers(&child_id)?;
    let sent = transfers.iter().any(|transfer| {
        transfer.r#type == OrchestrationV2ContextTransferType::SubagentResult
            && transfer.source_thread_id == child_id
            && transfer.target_thread_id == *parent_id
            && (transfer.source_point.run_id.as_ref() == Some(&child_run.id)
                || (task.id == *first_task && transfer.source_point.run_id.is_none()))
    });
    // Overlapping follow-ups can settle from one merged wake run, so another task's result from
    // that run does not settle an open follow-up.
    if sent && (task.id == *first_task || task.completed_at.is_some()) {
        return Ok(());
    }

    let Some(task) = find_task(plan, parent_id, &task.id)?
        .filter(|found| is_app_owned(found) && found.child_thread_id.as_ref() == Some(&child_id))
    else {
        return Ok(());
    };
    // A cancelled task's completed run ends it interrupted, as does one whose provider turn its
    // parent's Stop interrupted to kill background work.
    let cancelled = cancel_covers_run(
        &all_runs,
        &child.messages,
        task.cancelled_run_id.as_ref(),
        child_run,
    );
    let stopped = delivery_state(&task) == Some(DeliveryState::Disposed)
        && items.iter().any(|item| {
            item.item_run_id() == Some(&child_run.id)
                && matches!(item, OrchestrationV2TurnItem::RunInterruptRequest(item)
                    if item.provider_turn_id.is_some())
        });
    if (cancelled || stopped) && status == ItemStatus::Completed {
        outcome = RunStatus::Interrupted;
        status = ItemStatus::Interrupted;
    }

    let now = plan.decision().now;
    let mut read_run = child_run.clone();
    read_run.status = outcome;
    let result = subagent_result_for_run(
        &ChildOutput {
            messages: &messages,
            items: &items,
            provider_turns: &turns,
        },
        &report_runs
            .iter()
            .copied()
            .chain(std::iter::once(child_run))
            .collect::<Vec<_>>(),
        &read_run,
    );
    let parent = thread(plan, parent_id)?;
    let parent_run = match &task.run_id {
        Some(run_id) => find_run(plan, parent_id, run_id)?,
        None => None,
    };
    let (node, item) = task_node_and_item(plan, &task)?;
    let mut updated = task.clone();
    updated.provider_thread_id = child_run.provider_thread_id.clone();
    updated.status = status;
    updated.result = Some(result.text.clone());
    updated.completed_at = Some(now);
    updated.updated_at = now;
    // The cancelling parent gets no wake, and the task records the run it settled from.
    if cancelled {
        updated.cancelled_run_id = Some(child_run.id.clone());
        updated.completion_delivery = Some(delivery(DeliveryState::Disposed));
    }
    let completion = plan_completion_delivery(plan, &parent, parent_run.as_ref(), &task, updated)?;

    let id = plan.allocate(IdRequest::ContextTransfer {
        source_thread_id: &child_id,
        target_thread_id: parent_id,
        transfer_type: OrchestrationV2ContextTransferType::SubagentResult.as_str(),
    });
    let mut source_point = thread_state::context_source_point_for_run(
        &child_id,
        &child.provider_threads,
        &turns,
        &attempts,
        child_run,
    );
    source_point.turn_item_id = result.turn_item_id.clone();
    let transfer = OrchestrationV2ContextTransfer {
        id: ContextTransferId::new(id.as_str()).map_err(|_| Error::Projection {
            thread_id: parent_id.clone(),
            cause: Some(format!("the context transfer id {id:?} is not valid")),
        })?,
        r#type: OrchestrationV2ContextTransferType::SubagentResult,
        source_thread_id: child_id.clone(),
        target_thread_id: parent_id.clone(),
        source_point,
        base_point: None,
        source_provider_instance_id: Some(child_run.provider_instance_id.clone()),
        source_token_usage: None,
        target_provider_instance_id: Some(parent_run.as_ref().map_or_else(
            || parent.provider_instance_id.clone(),
            |run| run.provider_instance_id.clone(),
        )),
        target_run_id: parent_run.as_ref().map(|run| run.id.clone()),
        status: OrchestrationV2ContextTransferStatus::Consumed,
        resolution: None,
        created_by: vanish_contracts::OrchestrationV2Actor::System,
        error: None,
        created_at: now,
        updated_at: now,
        consumed_at: Some(now),
    };

    let driver = task.driver.clone();
    push_task(plan, completion.task.clone(), false, now)?;
    let parent_run_id = completion.parent_run.as_ref().map(|run| run.id.clone());
    completion.push_parent(plan, &parent, now)?;
    if let Some(run_id) = parent_run_id {
        plan.delegated_completion_only(&run_id);
    }
    if let Some(mut node) = node {
        node.status = node_status(status);
        node.provider_thread_id = child_run.provider_thread_id.clone();
        node.completed_at = Some(now);
        push_node(plan, node, &driver)?;
    }
    if let Some(OrchestrationV2TurnItem::Subagent(mut item)) = item {
        item.status = status;
        item.result = Some(result.text);
        item.completed_at = Some(now);
        item.updated_at = now;
        push_item(plan, OrchestrationV2TurnItem::Subagent(item), &driver)?;
    }
    let mut meta = plan
        .meta(parent_id)?
        .instance(&child_run.provider_instance_id);
    if let Some(run) = &parent_run {
        meta = meta.run(&run.id);
    }
    meta.occurred_at = now;
    plan.push(meta, EventBody::ContextTransferCreated(Box::new(transfer)));
    Ok(())
}

/// A follow-up's task reads as its run does while the run is not over.
fn sync_status(
    plan: &mut PlanBuilder<'_>,
    task: OrchestrationV2Subagent,
    run: &OrchestrationV2Run,
) -> Result<(), Error> {
    let status = match run.status {
        RunStatus::Queued if run.queue_held == Some(true) => ItemStatus::Idle,
        RunStatus::Queued => ItemStatus::Pending,
        RunStatus::Waiting => ItemStatus::Waiting,
        _ => ItemStatus::Running,
    };
    if task.result.is_some() || task.status == status {
        return Ok(());
    }
    let now = plan.decision().now;
    let (node, item) = task_node_and_item(plan, &task)?;
    let driver = task.driver.clone();
    let mut updated = task;
    updated.status = status;
    updated.completed_at = None;
    updated.updated_at = now;
    push_task(plan, updated, true, now)?;
    if let Some(mut node) = node {
        node.status = node_status(status);
        node.completed_at = None;
        push_node(plan, node, &driver)?;
    }
    if let Some(OrchestrationV2TurnItem::Subagent(mut item)) = item {
        item.status = status;
        item.completed_at = None;
        item.updated_at = now;
        push_item(plan, OrchestrationV2TurnItem::Subagent(item), &driver)?;
    }
    Ok(())
}

/// Writes settled delivery states and, when no wake is outstanding, reserves one for the tasks
/// still pending (`settleDelegatedCompletionTasks`).
fn settle_tasks(
    plan: &mut PlanBuilder<'_>,
    parent: &OrchestrationV2AppThread,
    mut parent_run: OrchestrationV2Run,
    mut cohort: OrchestrationV2DelegatedCompletionCohort,
    subagents: Vec<OrchestrationV2Subagent>,
    mut next: BTreeMap<NodeId, DeliveryState>,
) -> Result<(), Error> {
    let now = plan.decision().now;
    let pending: Vec<NodeId> = subagents
        .iter()
        .filter(|task| {
            is_app_owned(task)
                && task.run_id.as_ref() == Some(&parent_run.id)
                && is_terminal_task(task.status)
                && (delivery_state(task) == Some(DeliveryState::Pending)
                    || next.get(&task.id) == Some(&DeliveryState::Pending))
        })
        .map(|task| task.id.clone())
        .collect();
    if cohort.delivery.is_none()
        && cohort.disposition == Disposition::Open
        && parent.archived_at.is_none()
        && parent.deleted_at.is_none()
        && !pending.is_empty()
    {
        for task_id in &pending {
            next.insert(task_id.clone(), DeliveryState::Claimed);
        }
        cohort.delivery = Some(OrchestrationV2DelegatedCompletionDelivery {
            generation: cohort.next_generation,
            message_id: allocate_message(plan, &parent.id)?,
            task_ids: pending,
        });
        cohort.next_generation += 1;
    }
    for task in subagents {
        let Some(state) = next.get(&task.id) else {
            continue;
        };
        let mut task = task;
        task.completion_delivery = Some(delivery(*state));
        task.updated_at = now;
        push_task(plan, task, true, now)?;
    }
    parent_run.delegated_completion = Some(cohort);
    let run_id = parent_run.id.clone();
    push_run(plan, parent_run, now)?;
    plan.delegated_completion_only(&run_id);
    Ok(())
}

/// `delegated_task.completion-delivery.settle`: the run that carried a wake ended.
pub(super) fn settle_delivery(
    plan: &mut PlanBuilder<'_>,
    thread_id: &ThreadId,
    run_id: &RunId,
) -> Result<(), Error> {
    let parent = thread(plan, thread_id)?;
    let Some(delivery_run) = find_run(plan, thread_id, run_id)? else {
        return Ok(());
    };
    let Some(message) = plan.message(&delivery_run.user_message_id)? else {
        return Ok(());
    };
    let Some(ownership) = message.delegated_completion else {
        return Ok(());
    };
    let Some(parent_run) = find_run(plan, thread_id, &ownership.parent_run_id)? else {
        return Ok(());
    };
    let Some(mut cohort) = parent_run.delegated_completion.clone() else {
        return Ok(());
    };
    let Some(claimed) = cohort.delivery.clone().filter(|claimed| {
        claimed.message_id == delivery_run.user_message_id
            && claimed.generation == ownership.generation
    }) else {
        return Ok(());
    };
    let view = plan.decision().view;
    let subagents = view.run_subagents(thread_id, &parent_run.id)?;
    let retry = if matches!(
        delivery_run.status,
        RunStatus::Failed | RunStatus::Interrupted
    ) && cohort.disposition == Disposition::Open
        && parent.archived_at.is_none()
        && parent.deleted_at.is_none()
        && !view.stop_reached(thread_id, run_id)?
    {
        let history = DeliveryHistory::read(plan, thread_id)?;
        delegated_delivery_start_retry(
            &delivery_run,
            &parent_run.id,
            &claimed.task_ids,
            &history.runs,
            &history.messages,
            &history.provider_turns,
            &plan
                .decision()
                .view
                .run_items_of_type(thread_id, run_id, "error")?,
        )
    } else {
        None
    };
    let next = subagents
        .iter()
        .filter(|task| {
            is_app_owned(task)
                && claimed.task_ids.contains(&task.id)
                && delivery_state(task) == Some(DeliveryState::Claimed)
        })
        .map(|task| {
            let again = retry
                .as_ref()
                .is_some_and(|(tasks, _)| tasks.contains(&task.id));
            let state = if delivery_run.status == RunStatus::Cancelled || again {
                DeliveryState::Pending
            } else {
                DeliveryState::Delivered
            };
            (task.id.clone(), state)
        })
        .collect();
    cohort.delivery = None;
    settle_tasks(plan, &parent, parent_run, cohort, subagents, next)
}

/// The wakes of a thread and how their starts went.
struct DeliveryHistory {
    runs: Vec<OrchestrationV2Run>,
    messages: Vec<OrchestrationV2ConversationMessage>,
    provider_turns: Vec<vanish_contracts::OrchestrationV2ProviderTurn>,
}

impl DeliveryHistory {
    fn read(plan: &PlanBuilder<'_>, thread_id: &ThreadId) -> Result<Self, Error> {
        let view = plan.decision().view;
        let messages: Vec<OrchestrationV2ConversationMessage> = view.bodies(
            "messages",
            "SELECT body FROM messages
             WHERE thread_id = ?1 AND json_extract(body, '$.delegatedCompletion') IS NOT NULL",
            [thread_id.as_str()],
        )?;
        let mut runs = Vec::new();
        let mut provider_turns = Vec::new();
        for message in &messages {
            let Some(run_id) = &message.run_id else {
                continue;
            };
            let Some(run) = view.run(thread_id, run_id)? else {
                continue;
            };
            provider_turns.extend(super::run_turn(plan, thread_id, &run)?.0);
            runs.push(run);
        }
        Ok(Self {
            runs,
            messages,
            provider_turns,
        })
    }
}

/// `delegated_task.completion-delivery.reopen`: a provider can queue a steered wake and drop it
/// unread after its tasks were accepted. Those tasks go back to pending so another wake
/// delivers them. Stop drops queued wakes on purpose.
pub(super) fn reopen_unread(
    plan: &mut PlanBuilder<'_>,
    thread_id: &ThreadId,
    run_id: &RunId,
) -> Result<(), Error> {
    let view = plan.decision().view;
    let wakes: Vec<OrchestrationV2ConversationMessage> = view.bodies(
        "messages",
        "SELECT body FROM messages
         WHERE thread_id = ?1 AND run_id = ?2
           AND json_extract(body, '$.delegatedCompletion') IS NOT NULL
           AND json_extract(body, '$.role') = 'user'",
        [thread_id.as_str(), run_id.as_str()],
    )?;
    if wakes.is_empty() {
        return Ok(());
    }
    let mut unread = Vec::new();
    for wake in wakes {
        let item = view.turn_item(&crate::ids::user_turn_item(&wake.id))?;
        if let Some(OrchestrationV2TurnItem::Notification(item)) = item
            && item.run_id.as_ref() == Some(run_id)
            && matches!(item.status, ItemStatus::Pending | ItemStatus::Cancelled)
        {
            unread.push((wake, item));
        }
    }
    if unread.is_empty() || view.stop_reached(thread_id, run_id)? {
        return Ok(());
    }
    let parent = thread(plan, thread_id)?;
    let now = plan.decision().now;
    let parent_ids: BTreeSet<RunId> = unread
        .iter()
        .filter_map(|(wake, _)| Some(wake.delegated_completion.as_ref()?.parent_run_id.clone()))
        .collect();
    for parent_run_id in parent_ids {
        let Some(parent_run) = find_run(plan, thread_id, &parent_run_id)? else {
            continue;
        };
        let Some(cohort) = parent_run
            .delegated_completion
            .clone()
            .filter(|cohort| cohort.disposition == Disposition::Open)
        else {
            continue;
        };
        // An unaccepted wake is still the cohort's delivery and is offered again as it is.
        let accepted: Vec<_> = unread
            .iter()
            .filter(|(wake, _)| {
                wake.delegated_completion
                    .as_ref()
                    .is_some_and(|ownership| ownership.parent_run_id == parent_run_id)
                    && cohort
                        .delivery
                        .as_ref()
                        .is_none_or(|delivery| delivery.message_id != wake.id)
            })
            .collect();
        if accepted.is_empty() {
            continue;
        }
        let task_ids: BTreeSet<&NodeId> = accepted
            .iter()
            .filter_map(|(wake, _)| wake.delegated_completion.as_ref())
            .flat_map(|ownership| &ownership.task_ids)
            .collect();
        let subagents = plan
            .decision()
            .view
            .run_subagents(thread_id, &parent_run_id)?;
        let next: BTreeMap<NodeId, DeliveryState> = subagents
            .iter()
            .filter(|task| {
                is_app_owned(task)
                    && task_ids.contains(&task.id)
                    && delivery_state(task) == Some(DeliveryState::Delivered)
            })
            .map(|task| (task.id.clone(), DeliveryState::Pending))
            .collect();
        // Interrupted marks a dropped wake as handed to a new one, so it is reopened only once.
        for (_, item) in &accepted {
            let mut item = item.clone();
            item.status = ItemStatus::Interrupted;
            item.completed_at = Some(now);
            item.updated_at = now;
            let mut meta = plan
                .meta(thread_id)?
                .run(run_id)
                .instance(&parent_run.provider_instance_id);
            if let Some(node_id) = &item.node_id {
                meta = meta.node(node_id);
            }
            meta.occurred_at = now;
            plan.push(
                meta,
                EventBody::TurnItemUpdated(Box::new(OrchestrationV2TurnItem::Notification(item))),
            );
        }
        if !next.is_empty() {
            settle_tasks(plan, &parent, parent_run, cohort, subagents, next)?;
        }
    }
    Ok(())
}

/// A finished delegate otherwise keeps its provider process until the idle timeout
/// (`releaseFinishedDelegateSessions`). A follow-up that came meanwhile keeps the process too.
pub(super) fn release_sessions(
    plan: &mut PlanBuilder<'_>,
    command_id: &CommandId,
    thread_id: &ThreadId,
) -> Result<(), Error> {
    let child = Child::read(plan, thread_id)?;
    let progress = delegated_task_progress(
        &child.run_refs(),
        &child.messages,
        &child.subagents,
        &child.provider_threads,
        false,
    );
    // Background tasks nobody awaits still die with the process.
    if progress.state != ProgressState::ResultAvailable
        || child
            .provider_threads
            .iter()
            .any(|thread| !thread.pending_background_tasks.is_empty())
    {
        return Ok(());
    }
    let (view, facts) = (plan.decision().view, plan.decision().facts);
    for session in view.provider_sessions(thread_id)?.iter() {
        // Shared processes unload their threads themselves; only a per-thread process lingers.
        if matches!(
            session.status,
            SessionStatus::Stopped | SessionStatus::Error
        ) || session
            .capabilities
            .sessions
            .supports_multiple_provider_threads_per_session
        {
            continue;
        }
        // A resumed subagent or a command past its wait limit can still report.
        if facts.sessions.get(&session.id).is_some_and(|facts| {
            facts.has_background_work || facts.running_detached_command == Some(true)
        }) {
            continue;
        }
        detach_session(
            plan,
            command_id,
            session,
            thread_id,
            Some("Delegated task finished."),
        )?;
    }
    Ok(())
}
