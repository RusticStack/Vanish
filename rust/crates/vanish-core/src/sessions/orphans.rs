//! What ends a native subagent nothing drives any more (`endOrphanedNativeSubagent`,
//! `endRunlessRootTurns`). Releasing a session and recovery after a restart both write these.

use std::collections::HashSet;

use vanish_contracts::{
    DateTimeUtc, EventId, NodeId, OrchestrationV2ExecutionNode, OrchestrationV2ExecutionNodeKind,
    OrchestrationV2ExecutionNodeStatus, OrchestrationV2ProviderTurn,
    OrchestrationV2ProviderTurnStatus, OrchestrationV2Subagent, OrchestrationV2SubagentOrigin,
    OrchestrationV2TurnItem, OrchestrationV2TurnItemStatus, ProviderInstanceId, ThreadId,
};

use super::bridge;
use super::run::item_status;
use crate::model::{DomainEvent, Error, EventBody, EventMeta, IdRequest, IdSource};

/// The records an ending looks at. Callers read them in the transaction that writes the events.
#[derive(Default)]
pub(crate) struct Records<'a> {
    pub subagents: &'a [OrchestrationV2Subagent],
    pub nodes: &'a [OrchestrationV2ExecutionNode],
    pub turn_items: &'a [OrchestrationV2TurnItem],
    pub provider_turns: &'a [OrchestrationV2ProviderTurn],
}

/// How the work ended. Rows an event of `emitted` already ends are left alone.
#[derive(Clone, Copy)]
pub(crate) struct Ended<'a> {
    /// Completed, failed, interrupted or cancelled.
    pub status: OrchestrationV2TurnItemStatus,
    pub completed_at: DateTimeUtc,
    pub now: DateTimeUtc,
    pub emitted: &'a [DomainEvent],
}

pub(super) fn event_id(ids: &dyn IdSource) -> Result<EventId, Error> {
    EventId::new(&ids.allocate(IdRequest::Event)).map_err(|error| Error::StoredRecord {
        table: "events",
        cause: error.to_string(),
    })
}

/// The ids of the rows `emitted` already writes, per kind.
#[derive(Default)]
struct Written<'a> {
    subagents: HashSet<&'a str>,
    nodes: HashSet<&'a str>,
    turn_items: HashSet<&'a str>,
    provider_turns: HashSet<&'a str>,
}

impl<'a> Written<'a> {
    fn of(emitted: &'a [DomainEvent]) -> Self {
        let mut written = Self::default();
        for event in emitted {
            match event {
                DomainEvent::SubagentUpdated(event) => {
                    written.subagents.insert(event.payload.id.as_str());
                }
                DomainEvent::NodeUpdated(event) => {
                    written.nodes.insert(event.payload.id.as_str());
                }
                DomainEvent::TurnItemUpdated(event) => {
                    written
                        .turn_items
                        .insert(bridge::item_id(&event.payload).as_str());
                }
                DomainEvent::ProviderTurnUpdated(event) => {
                    written.provider_turns.insert(event.payload.id.as_str());
                }
                _ => {}
            }
        }
        written
    }
}

fn node_status(status: OrchestrationV2TurnItemStatus) -> OrchestrationV2ExecutionNodeStatus {
    bridge::node_status(status)
}

/// Ends a provider's own subagent: its record, its node and the row that shows it.
pub(crate) fn end_orphaned_native_subagent(
    ids: &dyn IdSource,
    records: &Records<'_>,
    subagent_id: &NodeId,
    result: Option<Option<String>>,
    ended: Ended<'_>,
) -> Result<Vec<DomainEvent>, Error> {
    let Some(subagent) = records
        .subagents
        .iter()
        .find(|subagent| subagent.id == *subagent_id)
        .filter(|subagent| subagent.origin == OrchestrationV2SubagentOrigin::ProviderNative)
    else {
        return Ok(Vec::new());
    };
    let written = Written::of(ended.emitted);
    let meta = || -> Result<EventMeta, Error> {
        let mut meta = EventMeta::new(event_id(ids)?, subagent.thread_id.clone(), ended.now);
        meta.run_id = subagent.run_id.clone();
        meta.node_id = Some(subagent_id.clone());
        meta.provider_instance_id = Some(subagent.provider_instance_id.clone());
        Ok(meta)
    };
    let subagent_event = |next: OrchestrationV2Subagent| -> Result<DomainEvent, Error> {
        let mut meta = meta()?;
        meta.driver = Some(subagent.driver.clone());
        Ok(meta.event(EventBody::SubagentUpdated(Box::new(next))))
    };
    let mut events = Vec::new();
    let id = subagent_id.as_str();
    // An idle worker is already settled; only the live session could say it was waiting.
    if subagent.parked.is_some() && subagent.status == OrchestrationV2TurnItemStatus::Idle {
        if !written.subagents.contains(id) {
            let mut next = subagent.clone();
            next.parked = None;
            next.updated_at = ended.now;
            events.push(subagent_event(next)?);
        }
        return Ok(events);
    }
    if bridge::is_active(subagent.status) && !written.subagents.contains(id) {
        let mut next = subagent.clone();
        next.status = ended.status;
        next.completed_at = Some(ended.completed_at);
        next.updated_at = ended.now;
        if let Some(result) = &result {
            next.result = result.clone();
        }
        events.push(subagent_event(next)?);
    }
    if let Some(node) = records.nodes.iter().find(|node| node.id == *subagent_id)
        && is_open(node.status)
        && !written.nodes.contains(id)
    {
        let mut node = node.clone();
        node.status = node_status(ended.status);
        node.completed_at = Some(ended.completed_at);
        events.push(meta()?.event(EventBody::NodeUpdated(Box::new(node))));
    }
    let item = records.turn_items.iter().find(|item| {
        matches!(item, OrchestrationV2TurnItem::Subagent(item) if item.subagent_id == *subagent_id)
    });
    if let Some(OrchestrationV2TurnItem::Subagent(item)) = item
        && bridge::is_active(item.status)
        && !written.turn_items.contains(item.id.as_str())
    {
        let mut item = item.clone();
        item.status = ended.status;
        item.completed_at = Some(ended.completed_at);
        item.updated_at = ended.now;
        if let Some(result) = result {
            item.result = result;
        }
        events.push(meta()?.event(EventBody::TurnItemUpdated(Box::new(
            OrchestrationV2TurnItem::Subagent(item),
        ))));
    }
    Ok(events)
}

fn is_open(status: OrchestrationV2ExecutionNodeStatus) -> bool {
    use OrchestrationV2ExecutionNodeStatus as Status;
    matches!(status, Status::Pending | Status::Running | Status::Waiting)
}

fn turn_status(status: OrchestrationV2TurnItemStatus) -> OrchestrationV2ProviderTurnStatus {
    use OrchestrationV2TurnItemStatus as Status;
    match status {
        Status::Completed => OrchestrationV2ProviderTurnStatus::Completed,
        Status::Failed => OrchestrationV2ProviderTurnStatus::Failed,
        Status::Cancelled => OrchestrationV2ProviderTurnStatus::Cancelled,
        _ => OrchestrationV2ProviderTurnStatus::Interrupted,
    }
}

/// Ends the turns of a native child thread, which have no run of their own.
pub(crate) fn end_runless_root_turns(
    ids: &dyn IdSource,
    thread_id: &ThreadId,
    provider_instance_id: &ProviderInstanceId,
    records: &Records<'_>,
    ended: Ended<'_>,
) -> Result<Vec<DomainEvent>, Error> {
    let written = Written::of(ended.emitted);
    let meta = || -> Result<EventMeta, Error> {
        let mut meta = EventMeta::new(event_id(ids)?, thread_id.clone(), ended.now);
        meta.provider_instance_id = Some(provider_instance_id.clone());
        Ok(meta)
    };
    let mut events = Vec::new();
    for node in records.nodes {
        if node.kind != OrchestrationV2ExecutionNodeKind::RootTurn
            || node.run_id.is_some()
            || !is_open(node.status)
        {
            continue;
        }
        let scoped = || -> Result<EventMeta, Error> {
            let mut meta = meta()?;
            meta.node_id = Some(node.id.clone());
            Ok(meta)
        };
        if !written.nodes.contains(node.id.as_str()) {
            let mut next = node.clone();
            next.status = node_status(ended.status);
            next.completed_at = Some(ended.completed_at);
            events.push(scoped()?.event(EventBody::NodeUpdated(Box::new(next))));
        }
        for item in records.turn_items {
            let (_, run_id, node_id) = bridge::item_scope(item);
            if node_id != Some(&node.id)
                || run_id.is_some()
                || !bridge::is_active(item_status(item))
                || written.turn_items.contains(bridge::item_id(item).as_str())
            {
                continue;
            }
            // A tool call cut off by a completed turn never reported its result.
            let status = match item {
                OrchestrationV2TurnItem::CommandExecution(_)
                | OrchestrationV2TurnItem::DynamicTool(_)
                    if ended.status == OrchestrationV2TurnItemStatus::Completed =>
                {
                    OrchestrationV2TurnItemStatus::Failed
                }
                _ => ended.status,
            };
            let mut next = item.clone();
            super::run::end_item(&mut next, status, ended.completed_at, ended.now);
            events.push(scoped()?.event(EventBody::TurnItemUpdated(Box::new(next))));
        }
        for turn in records.provider_turns {
            use OrchestrationV2ProviderTurnStatus as Status;
            if turn.node_id != node.id
                || turn.run_attempt_id.is_some()
                || !matches!(turn.status, Status::Pending | Status::Running)
                || written.provider_turns.contains(turn.id.as_str())
            {
                continue;
            }
            let mut next = turn.clone();
            next.status = turn_status(ended.status);
            next.completed_at = Some(ended.completed_at);
            events.push(scoped()?.event(EventBody::ProviderTurnUpdated(Box::new(next))));
        }
    }
    Ok(events)
}
