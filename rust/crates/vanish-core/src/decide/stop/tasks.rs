//! The subagent tasks a Stop ends: what a stopped run owns, idle delegated follow-ups, and
//! `subagent.stop`.

use std::collections::{HashMap, HashSet};

use vanish_contracts::{
    DateTimeUtc, NodeId, OrchestrationV2AppThreadLineageRelationshipToParent as Relationship,
    OrchestrationV2CommandSubagentStop, OrchestrationV2DelegatedCompletionTaskDelivery,
    OrchestrationV2DelegatedCompletionTaskDeliveryState as DeliveryState,
    OrchestrationV2ExecutionNode, OrchestrationV2ExecutionNodeStatus as NodeStatus,
    OrchestrationV2ProviderThreadStatus, OrchestrationV2ProviderTurn, OrchestrationV2Run,
    OrchestrationV2RunStatus as RunStatus, OrchestrationV2RuntimeRequest,
    OrchestrationV2RuntimeRequestStatus as RequestStatus, OrchestrationV2Subagent,
    OrchestrationV2SubagentOrigin, OrchestrationV2TurnItem,
    OrchestrationV2TurnItemStatus as ItemStatus, ThreadId,
};

use super::{command_id, interrupt};
use crate::decide::items::TurnItemExt as _;
use crate::decide::messages::is_active;
use crate::decide::{PlanBuilder, policy};
use crate::model::{DomainEvent, EffectRequest, EffectSubagent, Error, EventBody};

fn is_working(status: ItemStatus) -> bool {
    matches!(
        status,
        ItemStatus::Pending | ItemStatus::Running | ItemStatus::Waiting
    )
}

fn is_open_node(status: NodeStatus) -> bool {
    matches!(
        status,
        NodeStatus::Pending | NodeStatus::Running | NodeStatus::Waiting
    )
}

/// What a stopped run still has open.
pub(super) struct Open {
    pub subagents: Vec<OrchestrationV2Subagent>,
    /// The run's nodes.
    pub nodes: Vec<OrchestrationV2ExecutionNode>,
    /// The run's messages and request cards that close with it.
    pub child_items: Vec<OrchestrationV2TurnItem>,
}

/// Ends as interrupted what `run` owns (`cascadeTerminalizeRunOwnedSubagents`).
pub(super) fn cascade(
    plan: &mut PlanBuilder<'_>,
    run: &OrchestrationV2Run,
    open: &Open,
    now: DateTimeUtc,
) -> Result<(), Error> {
    let mut threads: HashSet<&ThreadId> = HashSet::from([&run.thread_id]);
    threads.extend(
        open.subagents
            .iter()
            .filter_map(|task| task.child_thread_id.as_ref()),
    );
    let nodes: HashMap<&NodeId, &OrchestrationV2ExecutionNode> =
        open.nodes.iter().map(|node| (&node.id, node)).collect();
    let mut keys: Vec<&NodeId> = open.subagents.iter().map(|task| &task.id).collect();
    let known: HashSet<&NodeId> = keys.iter().copied().collect();
    keys.extend(
        open.nodes
            .iter()
            .map(|node| &node.id)
            .filter(|id| !known.contains(id)),
    );
    for key in keys {
        if let Some(task) = open.subagents.iter().find(|task| task.id == *key)
            && is_working(task.status)
        {
            let meta = plan
                .meta(&task.thread_id)?
                .run(&run.id)
                .node(&task.id)
                .driver(&task.driver)
                .instance(&task.provider_instance_id);
            let mut task = task.clone();
            task.status = ItemStatus::Interrupted;
            task.completed_at = Some(now);
            task.updated_at = now;
            plan.push(meta, EventBody::SubagentUpdated(Box::new(task)));
        }
        if let Some(node) = nodes.get(key)
            && ((node.thread_id == run.thread_id && node.run_id.as_ref() == Some(&run.id))
                || threads.contains(&node.thread_id))
            && is_open_node(node.status)
        {
            let meta = plan
                .meta(&node.thread_id)?
                .run(node.run_id.as_ref().unwrap_or(&run.id))
                .node(&node.id)
                .instance(&run.provider_instance_id);
            let mut node = (*node).clone();
            node.status = NodeStatus::Interrupted;
            node.completed_at = Some(now);
            plan.push(meta, EventBody::NodeUpdated(Box::new(node)));
        }
    }
    for item in &open.child_items {
        if !threads.contains(item.item_thread_id()) || !is_working(*item.item_status()) {
            continue;
        }
        let mut meta = plan
            .meta(item.item_thread_id())?
            .run(item.item_run_id().unwrap_or(&run.id))
            .instance(&run.provider_instance_id);
        if let Some(node_id) = item.item_node_id() {
            meta = meta.node(node_id);
        }
        let mut item = item.clone();
        stop_streaming(&mut item);
        item.settle(ItemStatus::Interrupted, Some(now), now);
        plan.push(meta, EventBody::TurnItemUpdated(Box::new(item)));
    }
    Ok(())
}

pub(super) fn stop_streaming(item: &mut OrchestrationV2TurnItem) {
    match item {
        OrchestrationV2TurnItem::AssistantMessage(item) => item.streaming = false,
        OrchestrationV2TurnItem::Reasoning(item) => item.streaming = false,
        _ => {}
    }
}

pub(super) fn node_status(status: ItemStatus) -> NodeStatus {
    match status {
        ItemStatus::Idle => NodeStatus::Idle,
        ItemStatus::Pending => NodeStatus::Pending,
        ItemStatus::Running => NodeStatus::Running,
        ItemStatus::Waiting => NodeStatus::Waiting,
        ItemStatus::Completed => NodeStatus::Completed,
        ItemStatus::Failed => NodeStatus::Failed,
        ItemStatus::Cancelled => NodeStatus::Cancelled,
        ItemStatus::Interrupted => NodeStatus::Interrupted,
    }
}

/// A delegated task nobody will run, with nothing to hand over.
fn cancelled(mut task: OrchestrationV2Subagent, now: DateTimeUtc) -> OrchestrationV2Subagent {
    task.status = ItemStatus::Cancelled;
    task.completed_at = Some(now);
    task.updated_at = now;
    task.completion_delivery = Some(OrchestrationV2DelegatedCompletionTaskDelivery {
        state: DeliveryState::Disposed,
        observed_by_run_id: None,
        shared_remote_result: None,
    });
    task
}

/// Writes a parent's app-owned task, and sets its node and turn items to the task's status.
/// It only ever ends a task nothing is running, so none of this is thread activity.
fn write_app_task(
    plan: &mut PlanBuilder<'_>,
    thread_id: &ThreadId,
    task: OrchestrationV2Subagent,
    items: &[OrchestrationV2TurnItem],
) -> Result<(), Error> {
    let node: Option<OrchestrationV2ExecutionNode> =
        plan.decision().view.record("node", task.id.as_str())?;
    let node = node.filter(|node| node.thread_id == *thread_id);
    let now = plan.decision().now;
    let id = task.id.clone();
    let status = task.status;
    let completed_at = task.completed_at;
    let mut meta = plan.meta(thread_id)?.node(&id);
    meta.cleanup = true;
    plan.push(meta, EventBody::SubagentUpdated(Box::new(task)));
    if let Some(mut node) = node {
        node.status = node_status(status);
        node.completed_at = completed_at;
        let mut meta = plan.meta(thread_id)?.node(&node.id);
        meta.cleanup = true;
        plan.push(meta, EventBody::NodeUpdated(Box::new(node)));
    }
    for item in items {
        if !matches!(item, OrchestrationV2TurnItem::Subagent(item) if item.subagent_id == id) {
            continue;
        }
        let mut item = item.clone();
        item.settle(status, completed_at, now);
        let mut meta = plan.meta(thread_id)?.node(&id);
        meta.cleanup = true;
        plan.push(meta, EventBody::TurnItemUpdated(Box::new(item)));
    }
    Ok(())
}

/// Stop cancels a delegated follow-up whose child thread is idle, without guessing which
/// finished run owned its result.
pub(super) fn cancel_idle_orphans(
    plan: &mut PlanBuilder<'_>,
    thread_id: &ThreadId,
) -> Result<(), Error> {
    let view = plan.decision().view;
    let now = plan.decision().now;
    let mut items = None;
    let mut idle_children: HashMap<ThreadId, bool> = HashMap::new();
    for recorded in view.active_subagents(thread_id)? {
        let task = planned_task(plan, &recorded).unwrap_or(recorded);
        let Some(child_id) = task.child_thread_id.clone().filter(|_| {
            task.origin == OrchestrationV2SubagentOrigin::AppOwned && is_working(task.status)
        }) else {
            continue;
        };
        let Some(child) = view.thread(&child_id)? else {
            continue;
        };
        let lineage = &child.lineage;
        let forked_from_task = matches!(&child.forked_from,
            Some(vanish_contracts::OrchestrationV2AppThreadForkedFrom::Node(node)) if node.node_id == task.id);
        if lineage.parent_thread_id.as_ref() != Some(thread_id)
            || lineage.relationship_to_parent != Some(Relationship::Subagent)
            || forked_from_task
        {
            continue;
        }
        let runs = view.runs(&child_id)?;
        if runs
            .iter()
            .any(|run| run.delegated_task_id.as_ref() == Some(&task.id))
        {
            continue;
        }
        let idle = match idle_children.get(&child_id) {
            Some(idle) => *idle,
            None => {
                let idle = is_idle(plan, &child_id, &runs)?;
                idle_children.insert(child_id, idle);
                idle
            }
        };
        if !idle {
            continue;
        }
        if items.is_none() {
            items = Some(interrupt::open_items(plan, thread_id, &["subagent"])?);
        }
        write_app_task(
            plan,
            thread_id,
            cancelled(task, now),
            items.as_deref().unwrap_or_default(),
        )?;
    }
    Ok(())
}

fn planned_task(
    plan: &PlanBuilder<'_>,
    recorded: &OrchestrationV2Subagent,
) -> Option<OrchestrationV2Subagent> {
    plan.events().iter().rev().find_map(|event| match event {
        DomainEvent::SubagentUpdated(event) if event.payload.id == recorded.id => {
            Some(event.payload.clone())
        }
        _ => None,
    })
}

/// Nothing runs, waits or is still to continue in the child.
fn is_idle(
    plan: &PlanBuilder<'_>,
    thread_id: &ThreadId,
    runs: &[OrchestrationV2Run],
) -> Result<bool, Error> {
    let view = plan.decision().view;
    if runs
        .iter()
        .any(|run| run.status == RunStatus::Queued || is_active(run))
    {
        return Ok(false);
    }
    if view.provider_threads(thread_id)?.iter().any(|thread| {
        thread.status == OrchestrationV2ProviderThreadStatus::Active
            || !thread.pending_background_tasks.is_empty()
    }) {
        return Ok(false);
    }
    let requests: Vec<OrchestrationV2RuntimeRequest> = view.open_records(thread_id, "request")?;
    if requests
        .iter()
        .any(|request| request.status == RequestStatus::Pending)
    {
        return Ok(false);
    }
    if !interrupt::open_items(
        plan,
        thread_id,
        &["command_execution", "dynamic_tool", "subagent"],
    )?
    .is_empty()
    {
        return Ok(false);
    }
    let pending = view.pending_restart_continuations(thread_id)?;
    Ok(!runs
        .iter()
        .any(|run| pending.iter().any(|id| id == run.id.as_str())))
}

/// `subagent.stop`.
pub(super) fn subagent_stop(
    plan: &mut PlanBuilder<'_>,
    command: &OrchestrationV2CommandSubagentStop,
) -> Result<(), Error> {
    let view = plan.decision().view;
    let now = plan.decision().now;
    let thread_id = &command.thread_id;
    let refused =
        |cause: &str| policy::refused(&command.command_id, "subagent.stop", cause.to_owned());
    if plan.thread(thread_id)?.is_none() {
        return Err(policy::thread_not_found(thread_id));
    }
    let subagent = view
        .subagent(&command.subagent_id)?
        .filter(|task| task.thread_id == *thread_id);
    // Stop cancels app-owned tasks with no bound child run unless they are the child's original
    // task. Bound runs keep their settlement path because results may still arrive. Ended tasks
    // are written again so clients with stale copies see them end.
    if let Some(task) = &subagent
        && task.origin == OrchestrationV2SubagentOrigin::AppOwned
        && task.run_id.as_ref() == Some(&command.run_id)
        && let Some(child_id) = &task.child_thread_id
    {
        let child = view.thread(child_id)?;
        let active = is_working(task.status);
        if active && let Some(child) = &child {
            let forked_from_task = matches!(&child.forked_from,
                Some(vanish_contracts::OrchestrationV2AppThreadForkedFrom::Node(node)) if node.node_id == task.id);
            if forked_from_task
                || view
                    .runs(child_id)?
                    .iter()
                    .any(|run| run.delegated_task_id.as_ref() == Some(&task.id))
            {
                return Ok(());
            }
        }
        let items = view.run_items_of_type(thread_id, &command.run_id, "subagent")?;
        let task = if active {
            cancelled(task.clone(), now)
        } else {
            task.clone()
        };
        return write_app_task(plan, thread_id, task, &items);
    }
    let Some((subagent, native_task_id)) = subagent
        .filter(|task| {
            task.run_id.as_ref() == Some(&command.run_id)
                && task.origin == OrchestrationV2SubagentOrigin::ProviderNative
                && task.driver.as_str() == "claudeAgent"
        })
        .and_then(|task| {
            let reference = task.native_task_ref.as_ref()?;
            let native = reference.strength.as_str() == "strong";
            let id = reference.native_id.clone().filter(|_| native)?;
            Some((task, id))
        })
    else {
        return Err(refused(
            "The requested native subagent cannot be stopped on this run.",
        ));
    };
    if !is_working(subagent.status) {
        return Ok(());
    }
    let run = view.run(thread_id, &command.run_id)?;
    let provider_thread = view.provider_threads(thread_id)?;
    let provider_thread = provider_thread.iter().find(|thread| {
        run.as_ref().and_then(|run| run.provider_thread_id.as_ref()) == Some(&thread.id)
    });
    let turn: Option<OrchestrationV2ProviderTurn> = match provider_thread {
        Some(thread) => view.latest_provider_turn(thread_id, &thread.id)?,
        None => None,
    };
    let owner = provider_thread.and_then(|thread| {
        let session = thread.provider_session_id.clone()?;
        let same = thread.driver == subagent.driver
            && thread.provider_instance_id == subagent.provider_instance_id;
        same.then_some((thread.id.clone(), session))
    });
    let (Some((provider_thread_id, provider_session_id)), Some(turn)) = (owner, turn) else {
        return Err(refused(
            "The requested native subagent has no owning provider session.",
        ));
    };
    let meta = plan
        .meta(thread_id)?
        .run(&command.run_id)
        .node(&subagent.id)
        .instance(&subagent.provider_instance_id);
    let id = subagent.id.clone();
    let mut updated = subagent;
    updated.updated_at = now;
    plan.push(meta, EventBody::SubagentUpdated(Box::new(updated)));
    let command_id = command_id(plan, thread_id)?;
    plan.effect(
        format!("effect:{command_id}:subagent.stop:{id}"),
        thread_id,
        EffectRequest::ProviderTurnInterrupt {
            provider_session_id,
            provider_thread_id,
            provider_turn_id: turn.id,
            subagent: Some(EffectSubagent { id, native_task_id }),
        },
    );
    Ok(())
}
