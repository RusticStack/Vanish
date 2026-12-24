//! Work a stopped turn leaves behind: background commands, native subagents and the provider
//! threads that still report tasks (`settleBackgroundWork`, `endNativeSubagentTrees`,
//! `thread.background-work.settle`).

use std::collections::{HashSet, VecDeque};

use vanish_contracts::{
    CommandId, DateTimeUtc, NodeId, OrchestrationV2ExecutionNode, OrchestrationV2ExecutionNodeKind,
    OrchestrationV2ProviderThread, OrchestrationV2ProviderThreadStatus,
    OrchestrationV2ProviderTurn, OrchestrationV2Run, OrchestrationV2RunAttempt,
    OrchestrationV2RunStatus as RunStatus, OrchestrationV2SubagentOrigin, OrchestrationV2TurnItem,
    OrchestrationV2TurnItemStatus as ItemStatus, ProviderInstanceId, ProviderThreadId,
    ProviderTurnId, ThreadId,
};

use super::tasks::{node_status, stop_streaming};
use super::{Stop, cancel, interrupt};
use crate::decide::PlanBuilder;
use crate::decide::background::{BACKGROUND_ITEM_TYPES, task_id};
use crate::decide::items::TurnItemExt as _;
use crate::decide::messages::is_live;
use crate::model::{DomainEvent, Error, EventBody, StoppedSubagent};

fn is_working(status: ItemStatus) -> bool {
    matches!(
        status,
        ItemStatus::Pending | ItemStatus::Running | ItemStatus::Waiting
    )
}

fn is_persistent_tool(item: &OrchestrationV2TurnItem) -> bool {
    matches!(item, OrchestrationV2TurnItem::DynamicTool(tool)
        if tool.input.get("persistent") == Some(&serde_json::Value::Bool(true)))
}

/// The items Stop ends (`pendingBackgroundTurnItems`).
pub(super) fn pending_items<'a>(
    items: &'a [OrchestrationV2TurnItem],
    runs: &'a [OrchestrationV2Run],
) -> impl Iterator<Item = &'a OrchestrationV2TurnItem> {
    items.iter().filter(|item| {
        BACKGROUND_ITEM_TYPES.contains(&item.item_type())
            && is_working(*item.item_status())
            && !is_persistent_tool(item)
            && !item.item_run_id().is_some_and(|id| {
                runs.iter()
                    .any(|run| run.id == *id && run.status == RunStatus::RolledBack)
            })
    })
}

/// Whether `latest` left background work waiting (`derivePendingBackgroundWork`).
pub(super) fn has_pending(
    latest: &OrchestrationV2Run,
    runs: &[OrchestrationV2Run],
    provider_threads: &[OrchestrationV2ProviderThread],
    active_provider_thread: Option<&ProviderThreadId>,
    items: &[OrchestrationV2TurnItem],
) -> bool {
    !runs.iter().any(is_live)
        && matches!(
            latest.status,
            RunStatus::Cancelled
                | RunStatus::Completed
                | RunStatus::Failed
                | RunStatus::Interrupted
                | RunStatus::Waiting
        )
        && (provider_threads
            .iter()
            .filter(|thread| active_provider_thread.is_none_or(|id| thread.id == *id))
            .any(|thread| {
                thread
                    .pending_background_tasks
                    .iter()
                    .any(|task| !task_id(task).is_empty())
            })
            || pending_items(items, runs).next().is_some())
}

/// A provider-native subagent that died with its process.
pub(super) struct Dying {
    pub thread_id: ThreadId,
    pub subagent_id: NodeId,
    pub child_thread_id: Option<ThreadId>,
    pub native: bool,
    pub provider_instance_id: ProviderInstanceId,
}

impl Dying {
    pub fn of_item(item: &OrchestrationV2TurnItem) -> Option<Self> {
        let OrchestrationV2TurnItem::Subagent(item) = item else {
            return None;
        };
        Some(Self {
            thread_id: item.thread_id.clone(),
            subagent_id: item.subagent_id.clone(),
            child_thread_id: item.child_thread_id.clone(),
            native: item.origin == OrchestrationV2SubagentOrigin::ProviderNative,
            provider_instance_id: item.provider_instance_id.clone(),
        })
    }

    pub fn of_task(task: &vanish_contracts::OrchestrationV2Subagent) -> Self {
        Self {
            thread_id: task.thread_id.clone(),
            subagent_id: task.id.clone(),
            child_thread_id: task.child_thread_id.clone(),
            native: task.origin == OrchestrationV2SubagentOrigin::ProviderNative,
            provider_instance_id: task.provider_instance_id.clone(),
        }
    }
}

/// How an orphaned subagent ended.
struct Outcome<'a> {
    status: ItemStatus,
    completed_at: DateTimeUtc,
    result: Option<&'a str>,
}

fn planned(plan: &PlanBuilder<'_>, matches: impl Fn(&DomainEvent) -> bool) -> bool {
    plan.events().iter().any(matches)
}

/// Ends the dead subagents and everything they started.
pub(super) fn end_native_trees(plan: &mut PlanBuilder<'_>, dying: Vec<Dying>) -> Result<(), Error> {
    let now = plan.decision().now;
    let view = plan.decision().view;
    let mut queue: VecDeque<Dying> = dying.into();
    let mut children = HashSet::new();
    let outcome = Outcome {
        status: ItemStatus::Interrupted,
        completed_at: now,
        result: None,
    };
    while let Some(dead) = queue.pop_front() {
        end_orphaned(plan, &dead.thread_id, &dead.subagent_id, &outcome)?;
        let Some(child) = dead.child_thread_id.filter(|_| dead.native) else {
            continue;
        };
        if !children.insert(child.clone()) || view.thread(&child)?.is_none() {
            continue;
        }
        end_runless_turns(plan, &child, &dead.provider_instance_id, &outcome)?;
        // Runless items are the subagent's; any run there is the user's own.
        queue.extend(
            view.open_turn_items(&child)?
                .iter()
                .filter(|item| item.item_run_id().is_none())
                .filter_map(Dying::of_item),
        );
        queue.extend(
            view.subagents(&child)?
                .iter()
                .filter(|task| {
                    task.origin == OrchestrationV2SubagentOrigin::ProviderNative
                        && task.run_id.is_none()
                })
                .map(Dying::of_task),
        );
    }
    Ok(())
}

/// `endOrphanedNativeSubagent`: the task, its node and its row end as `outcome` says.
fn end_orphaned(
    plan: &mut PlanBuilder<'_>,
    thread_id: &ThreadId,
    subagent_id: &NodeId,
    outcome: &Outcome<'_>,
) -> Result<(), Error> {
    let view = plan.decision().view;
    let now = plan.decision().now;
    let Some(subagent) = view.subagent(subagent_id)?.filter(|task| {
        task.thread_id == *thread_id && task.origin == OrchestrationV2SubagentOrigin::ProviderNative
    }) else {
        return Ok(());
    };
    let node: Option<OrchestrationV2ExecutionNode> = view.record("node", subagent_id.as_str())?;
    let item = view.open_turn_items(thread_id)?.into_iter().find(|item| {
        matches!(item, OrchestrationV2TurnItem::Subagent(item) if item.subagent_id == *subagent_id)
    });
    let written_task = planned(
        plan,
        |event| matches!(event, DomainEvent::SubagentUpdated(event) if event.payload.id == *subagent_id),
    );
    let written_node = planned(
        plan,
        |event| matches!(event, DomainEvent::NodeUpdated(event) if event.payload.id == *subagent_id),
    );
    let instance = subagent.provider_instance_id.clone();
    let run_id = subagent.run_id.clone();
    let driver = subagent.driver.clone();
    let meta = |plan: &mut PlanBuilder<'_>| {
        let mut meta = plan.meta(thread_id)?.node(subagent_id).instance(&instance);
        if let Some(run_id) = &run_id {
            meta = meta.run(run_id);
        }
        Ok::<_, Error>(meta)
    };
    // An idle worker is already settled. Only the live session could still attest it was
    // waiting.
    if subagent.parked.is_some() && subagent.status == ItemStatus::Idle {
        if !written_task {
            let mut updated = subagent;
            updated.parked = None;
            updated.updated_at = now;
            let event = meta(plan)?.driver(&driver);
            plan.push(event, EventBody::SubagentUpdated(Box::new(updated)));
        }
        return Ok(());
    }
    if is_working(subagent.status) && !written_task {
        let mut updated = subagent;
        updated.status = outcome.status;
        updated.completed_at = Some(outcome.completed_at);
        updated.updated_at = now;
        if let Some(result) = outcome.result {
            updated.result = Some(result.to_owned());
        }
        let event = meta(plan)?.driver(&driver);
        plan.push(event, EventBody::SubagentUpdated(Box::new(updated)));
    }
    if let Some(mut node) = node.filter(|node| is_open_node(node.status) && !written_node) {
        node.status = node_status(outcome.status);
        node.completed_at = Some(outcome.completed_at);
        let event = meta(plan)?;
        plan.push(event, EventBody::NodeUpdated(Box::new(node)));
    }
    if let Some(mut item) = item
        && is_working(*item.item_status())
        && !planned(
            plan,
            |event| matches!(event, DomainEvent::TurnItemUpdated(event) if event.payload.item_id() == item.item_id()),
        )
    {
        item.settle(outcome.status, Some(outcome.completed_at), now);
        if let (OrchestrationV2TurnItem::Subagent(item), Some(result)) = (&mut item, outcome.result)
        {
            item.result = Some(result.to_owned());
        }
        let event = meta(plan)?;
        plan.push(event, EventBody::TurnItemUpdated(Box::new(item)));
    }
    Ok(())
}

fn is_open_node(status: vanish_contracts::OrchestrationV2ExecutionNodeStatus) -> bool {
    use vanish_contracts::OrchestrationV2ExecutionNodeStatus as Status;
    matches!(status, Status::Pending | Status::Running | Status::Waiting)
}

/// `endRunlessRootTurns`: the turns a subagent's own thread ran without a run.
fn end_runless_turns(
    plan: &mut PlanBuilder<'_>,
    thread_id: &ThreadId,
    instance: &ProviderInstanceId,
    outcome: &Outcome<'_>,
) -> Result<(), Error> {
    let view = plan.decision().view;
    let now = plan.decision().now;
    let status = node_status(outcome.status);
    let nodes: Vec<OrchestrationV2ExecutionNode> = view.open_records(thread_id, "node")?;
    let items = view.open_turn_items(thread_id)?;
    let turns: Vec<OrchestrationV2ProviderTurn> = view.open_records(thread_id, "provider_turn")?;
    for node in nodes {
        if node.kind != OrchestrationV2ExecutionNodeKind::RootTurn
            || node.run_id.is_some()
            || !is_open_node(node.status)
        {
            continue;
        }
        let node_id = node.id.clone();
        if !planned(
            plan,
            |event| matches!(event, DomainEvent::NodeUpdated(event) if event.payload.id == node_id),
        ) {
            let mut node = node;
            node.status = status;
            node.completed_at = Some(outcome.completed_at);
            let meta = plan.meta(thread_id)?.node(&node_id).instance(instance);
            plan.push(meta, EventBody::NodeUpdated(Box::new(node)));
        }
        for item in &items {
            if item.item_node_id() != Some(&node_id)
                || item.item_run_id().is_some()
                || !is_working(*item.item_status())
                || planned(
                    plan,
                    |event| matches!(event, DomainEvent::TurnItemUpdated(event) if event.payload.item_id() == item.item_id()),
                )
            {
                continue;
            }
            let failed = outcome.status == ItemStatus::Completed
                && matches!(
                    item,
                    OrchestrationV2TurnItem::CommandExecution(_)
                        | OrchestrationV2TurnItem::DynamicTool(_)
                );
            let mut item = item.clone();
            stop_streaming(&mut item);
            let ended = if failed {
                ItemStatus::Failed
            } else {
                outcome.status
            };
            item.settle(ended, Some(outcome.completed_at), now);
            let meta = plan.meta(thread_id)?.node(&node_id).instance(instance);
            plan.push(meta, EventBody::TurnItemUpdated(Box::new(item)));
        }
        for turn in &turns {
            use vanish_contracts::OrchestrationV2ProviderTurnStatus as TurnStatus;
            if turn.node_id != node_id
                || turn.run_attempt_id.is_some()
                || !matches!(turn.status, TurnStatus::Pending | TurnStatus::Running)
                || planned(
                    plan,
                    |event| matches!(event, DomainEvent::ProviderTurnUpdated(event) if event.payload.id == turn.id),
                )
            {
                continue;
            }
            let mut turn = turn.clone();
            turn.status = turn_status(outcome.status);
            turn.completed_at = Some(outcome.completed_at);
            let meta = plan.meta(thread_id)?.node(&node_id).instance(instance);
            plan.push(meta, EventBody::ProviderTurnUpdated(Box::new(turn)));
        }
    }
    Ok(())
}

fn turn_status(status: ItemStatus) -> vanish_contracts::OrchestrationV2ProviderTurnStatus {
    use vanish_contracts::OrchestrationV2ProviderTurnStatus as Status;
    match status {
        ItemStatus::Completed => Status::Completed,
        ItemStatus::Failed => Status::Failed,
        ItemStatus::Cancelled => Status::Cancelled,
        _ => Status::Interrupted,
    }
}

/// What one stopped provider thread took with it.
pub(super) struct Work<'a> {
    pub runs: &'a [OrchestrationV2Run],
    /// The thread's open items.
    pub items: &'a [OrchestrationV2TurnItem],
    pub stopped: &'a ProviderThreadId,
    pub through_ordinal: u64,
}

/// Ends the background work whose process is gone.
pub(super) fn settle_work(
    plan: &mut PlanBuilder<'_>,
    thread_id: &ThreadId,
    work: &Work<'_>,
) -> Result<(), Error> {
    let now = plan.decision().now;
    let view = plan.decision().view;
    let sessions = &plan.decision().facts.sessions;
    let provider_threads = view.provider_threads(thread_id)?;
    let session = |thread: &OrchestrationV2ProviderThread| {
        thread
            .provider_session_id
            .as_ref()
            .and_then(|id| sessions.get(id))
    };
    for item in pending_items(work.items, work.runs) {
        let run = item
            .item_run_id()
            .and_then(|id| work.runs.iter().find(|run| run.id == *id));
        if run.is_some_and(|run| run.ordinal > work.through_ordinal) {
            continue;
        }
        if let Some(owner) = item.item_provider_thread_id()
            && owner != work.stopped
            && provider_threads
                .iter()
                .find(|thread| thread.id == *owner)
                .and_then(session)
                .is_some()
        {
            continue;
        }
        let mut meta = plan.meta(thread_id)?;
        if let Some(run_id) = item.item_run_id() {
            meta = meta.run(run_id);
        }
        if let Some(node_id) = item.item_node_id() {
            meta = meta.node(node_id);
        }
        if let Some(run) = run {
            meta = meta.instance(&run.provider_instance_id);
        }
        let mut ended = item.clone();
        ended.settle(ItemStatus::Interrupted, Some(now), now);
        plan.push(meta, EventBody::TurnItemUpdated(Box::new(ended)));
        // A native subagent died with the process too.
        if let Some(dead) = Dying::of_item(item) {
            end_native_trees(plan, vec![dead])?;
        }
    }
    for thread in provider_threads.iter() {
        if thread.pending_background_tasks.is_empty() {
            continue;
        }
        let live = session(thread);
        // A refused newer start can take ownership and reject the stopped turn's roster clear.
        // Reconcile it without hiding surviving work.
        let survives = if thread.id == *work.stopped {
            live.is_some_and(|session| session.has_background_work)
        } else {
            live.is_some()
        };
        if survives {
            continue;
        }
        let mut updated = thread.clone();
        if updated.status == OrchestrationV2ProviderThreadStatus::Active
            && updated
                .last_run_ordinal
                .is_some_and(|ordinal| ordinal <= work.through_ordinal)
        {
            updated.status = OrchestrationV2ProviderThreadStatus::Idle;
        }
        updated.pending_background_tasks = Vec::new();
        updated.updated_at = now;
        let meta = plan
            .meta(thread_id)?
            .driver(&thread.driver)
            .instance(&thread.provider_instance_id);
        plan.push(meta, EventBody::ProviderThreadUpdated(Box::new(updated)));
    }
    Ok(())
}

/// `thread.background-work.settle`.
pub(super) struct Settle<'c> {
    pub command_id: &'c CommandId,
    pub thread_id: &'c ThreadId,
    pub provider_thread_id: &'c ProviderThreadId,
    pub provider_turn_id: &'c ProviderTurnId,
    pub reason: Option<&'c str>,
    pub subagent: Option<&'c StoppedSubagent>,
}

pub(super) fn settle(plan: &mut PlanBuilder<'_>, settle: &Settle<'_>) -> Result<(), Error> {
    let view = plan.decision().view;
    let thread_id = settle.thread_id;
    if let Some(stopped) = settle.subagent {
        return settle_subagent(plan, thread_id, stopped);
    }
    let turn: Option<OrchestrationV2ProviderTurn> =
        view.record("provider_turn", settle.provider_turn_id.as_str())?;
    let Some(turn) = turn else {
        return Ok(());
    };
    let Some(attempt_id) = &turn.run_attempt_id else {
        return Ok(());
    };
    let attempt: Option<OrchestrationV2RunAttempt> = view.record("attempt", attempt_id.as_str())?;
    let Some(attempt) = attempt else {
        return Ok(());
    };
    let items = interrupt::open_items(
        plan,
        thread_id,
        &["command_execution", "dynamic_tool", "subagent"],
    )?;
    let mut named = vec![attempt.run_id.clone()];
    named.extend(items.iter().filter_map(|item| item.item_run_id().cloned()));
    let runs = interrupt::stop_runs(plan, thread_id, named)?;
    let Some(stopped) = runs.iter().find(|run| run.id == attempt.run_id) else {
        return Ok(());
    };
    if is_live(stopped) && stopped.active_attempt_id.as_ref() != Some(&attempt.id) {
        return Ok(());
    }
    let mut cancellation = None;
    if stopped.status == RunStatus::Running {
        let interrupt = interrupt::Interrupt {
            stop: Stop {
                command_id: settle.command_id,
                thread_id,
                reason: settle.reason,
                stopped_by: None,
            },
            run_id: &stopped.id,
            hold_queue: false,
            allow_already_settled: false,
        };
        cancellation = interrupt::settle_interrupted(plan, &interrupt, &turn, settle.reason)?;
    }
    // A new turn may have started since Stop; its work is not this Stop's.
    if runs.iter().any(|run| run.id != stopped.id && is_live(run)) {
        return Ok(());
    }
    settle_work(
        plan,
        thread_id,
        &Work {
            runs: &runs,
            items: &items,
            stopped: settle.provider_thread_id,
            through_ordinal: stopped.ordinal,
        },
    )?;
    cancel(plan, cancellation);
    Ok(())
}

/// The provider stopped one of its own subagents.
fn settle_subagent(
    plan: &mut PlanBuilder<'_>,
    thread_id: &ThreadId,
    stopped: &StoppedSubagent,
) -> Result<(), Error> {
    let view = plan.decision().view;
    let Some(subagent) = view.subagent(&stopped.id)?.filter(|task| {
        task.thread_id == *thread_id && task.origin == OrchestrationV2SubagentOrigin::ProviderNative
    }) else {
        return Ok(());
    };
    // One started after the stop is another life of it.
    if !is_working(subagent.status)
        || subagent
            .started_at
            .is_some_and(|started| started > stopped.stopped_at)
    {
        return Ok(());
    }
    let outcome = Outcome {
        status: match stopped.outcome.status.as_str() {
            "completed" => ItemStatus::Completed,
            "failed" => ItemStatus::Failed,
            "cancelled" => ItemStatus::Cancelled,
            _ => ItemStatus::Interrupted,
        },
        completed_at: stopped.outcome.completed_at,
        result: stopped.outcome.result.as_deref(),
    };
    end_orphaned(plan, thread_id, &stopped.id, &outcome)?;
    if let Some(child) = &subagent.child_thread_id
        && view.thread(child)?.is_some()
    {
        end_runless_turns(plan, child, &subagent.provider_instance_id, &outcome)?;
    }
    Ok(())
}
