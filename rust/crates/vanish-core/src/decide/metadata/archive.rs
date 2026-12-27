//! `thread.archive` and `thread.unarchive`, for a thread, its side chats and its subagents.

use std::collections::{BTreeSet, HashSet};

use vanish_contracts::{
    CommandId, NodeId, OrchestrationV2DomainEventThreadArchivedType as ThreadEvent,
    OrchestrationV2ExecutionNode, OrchestrationV2ExecutionNodeStatus as NodeStatus,
    OrchestrationV2Run, OrchestrationV2RunAttempt,
    OrchestrationV2RunAttemptStatus as AttemptStatus, OrchestrationV2RunStatus as RunStatus,
    OrchestrationV2TurnItem, OrchestrationV2TurnItemStatus as ItemStatus, RuntimeRequestId,
    ThreadId,
};

use super::pull_requests::{put_away_watches, resume_watches};
use crate::decide::items::TurnItemExt as _;
use crate::decide::plan::invalid_id;
use crate::decide::thread_change::Change;
use crate::decide::{PlanBuilder, delegation, requests};
use crate::model::{Command, EffectRequest, Error, EventBody};
use crate::store::reads;

/// Names the commands of what goes along, as it did when only side chats went.
const ALONG: &str = "side-chat";
/// What the item of a run says while its workspace is prepared.
const WORKSPACE_PREPARATION_INPUT: &str = "Preparing workspace";

/// The same command for a thread it reaches, under an id of its own.
pub(super) fn cascaded(
    plan: &PlanBuilder<'_>,
    command: &Command,
    link: &str,
    thread_id: &ThreadId,
) -> Result<Option<Change>, Error> {
    let Some(thread) = plan.thread(thread_id)? else {
        return Ok(None);
    };
    let id = format!("{}:{link}:{thread_id}", command.command_id());
    Ok(Some(Change {
        command_id: CommandId::new(id.as_str())
            .map_err(|_| invalid_id(thread_id, "command", &id))?,
        command_type: command.type_name(),
        thread_id: thread_id.clone(),
        thread,
    }))
}

pub(super) fn archive(plan: &mut PlanBuilder<'_>, command: &Command) -> Result<(), Error> {
    let change = Change::of(plan, command)?;
    if change.thread.archived_at.is_some() {
        return Err(change.refuse_thread("is already archived."));
    }
    if has_running_tasks(plan, &change.thread_id)? {
        return Err(change.refuse_thread(
            "has running delegated tasks. Wait for them or cancel them before archiving.",
        ));
    }
    archive_one(plan, &change)?;
    let mut staying: HashSet<&ThreadId> = HashSet::new();
    for id in &plan.decision().context.cascade {
        let Some(held) = cascaded(plan, command, ALONG, id)? else {
            continue;
        };
        // A busy one stays with all that works for it, and does not keep its parent from being
        // archived.
        let parent = held.thread.lineage.parent_thread_id.as_ref();
        if parent.is_some_and(|parent| staying.contains(parent)) || has_running_tasks(plan, id)? {
            staying.insert(id);
        } else if held.thread.archived_at.is_none() {
            archive_one(plan, &held)?;
        }
    }
    Ok(())
}

/// Brings back the thread and what its archive took along, not what was archived before it.
pub(super) fn unarchive(plan: &mut PlanBuilder<'_>, command: &Command) -> Result<(), Error> {
    let change = Change::of(plan, command)?;
    let Some(archived_at) = change.thread.archived_at else {
        return Err(change.refuse_thread("is not archived."));
    };
    unarchive_one(plan, &change)?;
    for id in &plan.decision().context.cascade {
        if let Some(held) = cascaded(plan, command, ALONG, id)?
            && held.thread.archived_at.is_some_and(|at| at >= archived_at)
        {
            unarchive_one(plan, &held)?;
        }
    }
    Ok(())
}

fn unarchive_one(plan: &mut PlanBuilder<'_>, change: &Change) -> Result<(), Error> {
    let mut thread = (*change.thread).clone();
    thread.archived_at = None;
    if !change.is_settled() {
        resume_watches(&mut thread);
    }
    thread.updated_at = plan.decision().now;
    change.commit(plan, ThreadEvent::ThreadUnarchived, thread)
}

fn has_running_tasks(plan: &PlanBuilder<'_>, thread_id: &ThreadId) -> Result<bool, Error> {
    let mut statement = plan.decision().view.conn().prepare_cached(
        "SELECT 1 FROM subagents WHERE thread_id = ?1
           AND status IN ('pending', 'running', 'waiting') AND child_thread_id IS NOT NULL
           AND json_extract(body, '$.origin') = 'app_owned' LIMIT 1",
    )?;
    Ok(statement.exists([thread_id.as_str()])?)
}

pub(super) fn is_open_node(node: &OrchestrationV2ExecutionNode) -> bool {
    matches!(
        node.status,
        NodeStatus::Pending | NodeStatus::Running | NodeStatus::Waiting
    )
}

/// Ends a run and its records as cancelled.
pub(super) fn cancel_runs(
    plan: &mut PlanBuilder<'_>,
    thread_id: &ThreadId,
    runs: &[OrchestrationV2Run],
) -> Result<(), Error> {
    let now = plan.decision().now;
    for run in runs {
        let mut run = run.clone();
        run.status = RunStatus::Cancelled;
        run.queue_position = Some(None);
        run.completed_at = Some(now);
        let meta = plan
            .meta(thread_id)?
            .run(&run.id)
            .instance(&run.provider_instance_id);
        plan.push(meta, EventBody::RunUpdated(Box::new(run)));
    }
    Ok(())
}

pub(super) fn cancel_attempts_and_nodes(
    plan: &mut PlanBuilder<'_>,
    thread_id: &ThreadId,
    runs: &[OrchestrationV2Run],
) -> Result<(), Error> {
    let view = plan.decision().view;
    let now = plan.decision().now;
    for run in runs {
        for mut attempt in
            view.run_records::<OrchestrationV2RunAttempt>(thread_id, "attempt", &run.id)?
        {
            if !matches!(
                attempt.status,
                AttemptStatus::Pending | AttemptStatus::Running
            ) {
                continue;
            }
            attempt.status = AttemptStatus::Cancelled;
            attempt.completed_at = Some(now);
            let meta = plan
                .meta(thread_id)?
                .run(&run.id)
                .node(&attempt.root_node_id)
                .instance(&run.provider_instance_id);
            plan.push(meta, EventBody::RunAttemptUpdated(Box::new(attempt)));
        }
    }
    let mut open = Vec::new();
    for run in runs {
        let nodes = view.run_records::<OrchestrationV2ExecutionNode>(thread_id, "node", &run.id)?;
        open.extend(
            nodes
                .into_iter()
                .filter(is_open_node)
                .map(|node| (run, node)),
        );
    }
    open.sort_by(|(_, a), (_, b)| (a.started_at, &a.id).cmp(&(b.started_at, &b.id)));
    for (run, node) in open {
        let meta = plan
            .meta(thread_id)?
            .run(&run.id)
            .node(&node.id)
            .instance(&run.provider_instance_id);
        plan.push(meta, EventBody::NodeUpdated(Box::new(cancelled(node, now))));
    }
    Ok(())
}

fn cancelled(
    mut node: OrchestrationV2ExecutionNode,
    now: vanish_contracts::DateTimeUtc,
) -> OrchestrationV2ExecutionNode {
    node.status = NodeStatus::Cancelled;
    node.completed_at = Some(now);
    node
}

/// Archives one thread: queued and preparing runs are cancelled, open questions are closed and
/// its sessions end. A running turn goes on until its session is gone.
fn archive_one(plan: &mut PlanBuilder<'_>, change: &Change) -> Result<(), Error> {
    let view = plan.decision().view;
    let now = plan.decision().now;
    let thread_id = &change.thread_id;
    let sessions = change.live_sessions(plan)?;
    let mut runs = view.live_runs(thread_id)?;
    runs.retain(|run| matches!(run.status, RunStatus::Queued | RunStatus::Preparing));
    let open_items = view.open_turn_items(thread_id)?;

    let mut thread = (*change.thread).clone();
    thread.archived_at = Some(now);
    thread.title_regeneration = Some(None);
    put_away_watches(&mut thread, now);
    thread.updated_at = now;
    change.commit(plan, ThreadEvent::ThreadArchived, thread)?;

    cancel_runs(plan, thread_id, &runs)?;
    for run in runs.iter().filter(|run| run.status == RunStatus::Preparing) {
        let preparation = open_items.iter().find_map(|item| match item {
            OrchestrationV2TurnItem::CommandExecution(item)
                if item.run_id.as_ref() == Some(&run.id)
                    && item.input == WORKSPACE_PREPARATION_INPUT
                    && item.status == ItemStatus::Running =>
            {
                Some(item)
            }
            _ => None,
        });
        let Some(item) = preparation else {
            continue;
        };
        let mut item = item.clone();
        item.title = Some("Workspace preparation cancelled".to_owned());
        let node = item.node_id.clone();
        let mut item = OrchestrationV2TurnItem::CommandExecution(item);
        item.settle(ItemStatus::Cancelled, Some(now), now);
        let mut meta = plan
            .meta(thread_id)?
            .run(&run.id)
            .instance(&run.provider_instance_id);
        meta.node_id = node;
        plan.push(meta, EventBody::TurnItemUpdated(Box::new(item)));
    }
    cancel_attempts_and_nodes(plan, thread_id, &runs)?;
    close_requests(plan, change, &runs, open_items)?;
    delegation::dispose_all(plan, thread_id)?;
    change.detach(plan, &sessions, "Thread archived.", true)?;
    change.effect(plan, "terminal.cleanup", EffectRequest::TerminalCleanup);
    Ok(())
}

/// Closes the pending requests of an archived thread, their nodes and their cards.
fn close_requests(
    plan: &mut PlanBuilder<'_>,
    change: &Change,
    cancelled_runs: &[OrchestrationV2Run],
    open_items: Vec<OrchestrationV2TurnItem>,
) -> Result<(), Error> {
    let conn = plan.decision().view.conn();
    let now = plan.decision().now;
    let thread_id = &change.thread_id;
    let pending = reads::pending_runtime_requests(conn, thread_id)?;
    let ids: BTreeSet<RuntimeRequestId> =
        pending.iter().map(|request| request.id.clone()).collect();
    let nodes: BTreeSet<NodeId> = pending
        .iter()
        .map(|request| request.node_id.clone())
        .collect();
    for request in pending {
        requests::cancel_request(plan, thread_id, request, "The thread was archived.")?;
    }
    for id in &nodes {
        let Some(node) = reads::node(conn, id)? else {
            continue;
        };
        let already = cancelled_runs
            .iter()
            .any(|run| node.run_id.as_ref() == Some(&run.id));
        if already || !is_open_node(&node) {
            continue;
        }
        let mut meta = plan.meta(thread_id)?.node(&node.id);
        meta.run_id.clone_from(&node.run_id);
        plan.push(meta, EventBody::NodeUpdated(Box::new(cancelled(node, now))));
    }
    for mut item in open_items {
        if !requests::request_of(&item).is_some_and(|id| ids.contains(id)) {
            continue;
        }
        let mut meta = plan.meta(thread_id)?;
        meta.run_id = item.item_run_id().cloned();
        meta.node_id = item.item_node_id().cloned();
        item.settle(ItemStatus::Cancelled, Some(now), now);
        plan.push(meta, EventBody::TurnItemUpdated(Box::new(item)));
    }
    Ok(())
}
