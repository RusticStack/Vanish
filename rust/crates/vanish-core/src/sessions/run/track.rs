//! What a run is still waiting for: its child turns, subagents and background work. The same
//! records are what a stopped or failed turn has to end.

use std::collections::{HashMap, HashSet};

use indexmap::{IndexMap, IndexSet};
use vanish_contracts::{
    DateTimeUtc, NodeId, OrchestrationV2ExecutionNode, OrchestrationV2ExecutionNodeKind,
    OrchestrationV2ExecutionNodeStatus, OrchestrationV2ProviderTurnStatus, OrchestrationV2Subagent,
    OrchestrationV2SubagentOrigin, OrchestrationV2TurnItem, OrchestrationV2TurnItemStatus,
    ProviderTurnId, ThreadId, TurnItemId,
};

use super::route::{Routing, can_run_in_background, every_item, item_status};
use crate::model::Update;
use crate::sessions::bridge;

/// Subagents of the run that have not ended, with the rows that show them.
#[derive(Debug, Default, Clone)]
pub(super) struct OpenSubagents {
    pub subagents: IndexMap<NodeId, OrchestrationV2Subagent>,
    /// The parent's subagent rows, by subagent.
    pub turn_items: IndexMap<NodeId, OrchestrationV2TurnItem>,
    pub child_turn_items: IndexMap<TurnItemId, OrchestrationV2TurnItem>,
    pub nodes: IndexMap<NodeId, OrchestrationV2ExecutionNode>,
    /// Kept for the run's lifetime: a subagent can end before its child thread's node does.
    pub child_threads: IndexSet<ThreadId>,
}

#[derive(Debug, Default)]
pub(super) struct Tracked {
    pub open: OpenSubagents,
    child_turns: HashSet<ProviderTurnId>,
    child_subagents: HashMap<NodeId, ThreadId>,
    /// Tool calls and subagents that go on, on the run's threads.
    pub background_items: HashSet<TurnItemId>,
    /// Open tool calls of the root thread, which end only with their process.
    pub root_tool_calls: HashSet<TurnItemId>,
    /// Root turns the provider still counts background work for.
    pub background_turns: HashSet<ProviderTurnId>,
    /// Child threads whose last snapshot reported pending work.
    pub child_work: HashSet<vanish_contracts::ProviderThreadId>,
    /// The last stored root snapshot still reports background work.
    pub root_work: bool,
}

pub(super) fn is_open_node(status: OrchestrationV2ExecutionNodeStatus) -> bool {
    use OrchestrationV2ExecutionNodeStatus as Status;
    matches!(status, Status::Pending | Status::Running | Status::Waiting)
}

fn is_ended_turn(status: OrchestrationV2ProviderTurnStatus) -> bool {
    use OrchestrationV2ProviderTurnStatus as Status;
    matches!(
        status,
        Status::Completed | Status::Interrupted | Status::Failed | Status::Cancelled
    )
}

impl Tracked {
    /// Whether the turns this run drives have all ended.
    pub fn turns_settled(&self) -> bool {
        self.background_turns.is_empty()
            && self.child_turns.is_empty()
            && self.child_subagents.is_empty()
    }

    fn link_child(&mut self, child: Option<&ThreadId>) {
        if let Some(child) = child {
            self.open.child_threads.insert(child.clone());
        }
    }

    /// Follows the lifecycle of what the run owns. `deliverable` is false when the update is held
    /// back from the store.
    pub fn observe(&mut self, update: &Update, routing: &Routing, deliverable: bool) {
        let identity = &routing.identity;
        let owned_child = |thread_id: &ThreadId| {
            *thread_id != identity.thread_id && routing.threads.contains(thread_id)
        };
        match update {
            Update::ProviderTurnUpdated { provider_turn, .. } => {
                let root = provider_turn.run_attempt_id.as_ref() == Some(&identity.attempt_id)
                    || routing.root_provider_turn_id.as_ref() == Some(&provider_turn.id);
                if root {
                    return;
                }
                if is_ended_turn(provider_turn.status) {
                    self.child_turns.remove(&provider_turn.id);
                } else {
                    self.child_turns.insert(provider_turn.id.clone());
                }
            }
            Update::SubagentUpdated { subagent, .. } => {
                let of_run = subagent.run_id.as_ref() == Some(&identity.run_id);
                let of_child = owned_child(&subagent.thread_id);
                let active = bridge::is_active(subagent.status);
                if of_run || of_child {
                    if active {
                        self.child_subagents
                            .insert(subagent.id.clone(), subagent.thread_id.clone());
                    } else {
                        self.child_subagents.remove(&subagent.id);
                    }
                }
                // A provider records nested native subagents on the child thread, without a run;
                // they end with this run too.
                if of_run
                    || (of_child
                        && subagent.run_id.is_none()
                        && subagent.origin == OrchestrationV2SubagentOrigin::ProviderNative)
                {
                    self.link_child(subagent.child_thread_id.as_ref());
                    if active {
                        self.open
                            .subagents
                            .insert(subagent.id.clone(), subagent.as_ref().clone());
                    } else {
                        self.open.subagents.shift_remove(&subagent.id);
                    }
                }
            }
            Update::NodeUpdated { node, .. } => {
                let of_run = node.kind == OrchestrationV2ExecutionNodeKind::Subagent
                    && node.run_id.as_ref() == Some(&identity.run_id);
                let of_child = owned_child(&node.thread_id)
                    && node
                        .run_id
                        .as_ref()
                        .is_none_or(|run| *run == identity.run_id);
                if !of_run && !of_child {
                    return;
                }
                if is_open_node(node.status) {
                    self.open
                        .nodes
                        .insert(node.id.clone(), node.as_ref().clone());
                } else {
                    self.open.nodes.shift_remove(&node.id);
                }
            }
            Update::TurnItemUpdated { turn_item, .. } => {
                let (thread_id, run_id, _) = bridge::item_scope(turn_item);
                let id = bridge::item_id(turn_item);
                let active = bridge::is_active(item_status(turn_item));
                let of_run = run_id == Some(&identity.run_id);
                let of_child = owned_child(thread_id);
                let inherited = *thread_id == identity.thread_id && routing.inherits(id, run_id);
                // The router forgets an inherited item as it ends, so ending takes no ownership.
                if !active {
                    self.background_items.remove(id);
                } else if can_run_in_background(turn_item) && (of_run || of_child || inherited) {
                    self.background_items.insert(id.clone());
                }
                if *thread_id == identity.thread_id
                    && matches!(
                        turn_item.as_ref(),
                        OrchestrationV2TurnItem::CommandExecution(_)
                            | OrchestrationV2TurnItem::DynamicTool(_)
                    )
                {
                    if active {
                        self.root_tool_calls.insert(id.clone());
                    } else {
                        self.root_tool_calls.remove(id);
                    }
                }
                if of_child && (run_id.is_none() || of_run) && deliverable {
                    if active {
                        self.open
                            .child_turn_items
                            .insert(id.clone(), turn_item.as_ref().clone());
                    } else {
                        self.open.child_turn_items.shift_remove(id);
                    }
                }
                if of_run && let OrchestrationV2TurnItem::Subagent(item) = turn_item.as_ref() {
                    self.link_child(item.child_thread_id.as_ref());
                    if active {
                        self.open
                            .turn_items
                            .insert(item.subagent_id.clone(), turn_item.as_ref().clone());
                    } else {
                        self.open.turn_items.shift_remove(&item.subagent_id);
                    }
                }
            }
            _ => {}
        }
    }

    /// Drops what belongs to a child thread the router just gave to another run.
    pub fn hand_off(&mut self, moved: &OrchestrationV2Subagent, routing: &Routing) {
        let Some(child) = &moved.child_thread_id else {
            return;
        };
        let mut subagents = HashSet::from([moved.id.clone()]);
        subagents.extend(
            self.open
                .subagents
                .values()
                .filter(|subagent| subagent.thread_id == *child)
                .map(|subagent| subagent.id.clone()),
        );
        let items: HashSet<TurnItemId> = self
            .open
            .child_turn_items
            .values()
            .chain(self.open.turn_items.values())
            .filter(|item| {
                let (thread_id, _, node_id) = bridge::item_scope(item);
                thread_id == child || node_id == Some(&moved.id)
            })
            .map(|item| bridge::item_id(item).clone())
            .collect();
        self.open.subagents.retain(|id, _| !subagents.contains(id));
        self.open.turn_items.shift_remove(&moved.id);
        self.open
            .child_turn_items
            .retain(|_, item| bridge::item_scope(item).0 != child);
        self.open
            .nodes
            .retain(|id, node| *id != moved.id && node.thread_id != *child);
        self.open.child_threads.shift_remove(child);
        self.child_subagents
            .retain(|id, thread| !subagents.contains(id) && thread != child);
        self.child_turns
            .retain(|turn| routing.provider_turns.contains_key(turn));
        self.background_turns
            .retain(|turn| routing.provider_turns.contains_key(turn));
        // The router now rejects the moved thread's snapshots, so none would clear its entry.
        self.child_work
            .retain(|thread| routing.provider_threads.contains(thread));
        self.background_items.retain(|id| !items.contains(id));
    }
}

/// What ends the run's subagents when its turn was stopped or failed.
pub(super) enum Ended {
    Subagent(Box<OrchestrationV2Subagent>),
    /// The node with the run it is recorded under.
    Node(Box<OrchestrationV2ExecutionNode>),
    Item(Box<OrchestrationV2TurnItem>),
}

/// The status an ended subagent, node and item get.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Cut {
    Interrupted,
    Failed,
    Cancelled,
}

impl Cut {
    pub fn item(self) -> OrchestrationV2TurnItemStatus {
        match self {
            Self::Interrupted => OrchestrationV2TurnItemStatus::Interrupted,
            Self::Failed => OrchestrationV2TurnItemStatus::Failed,
            Self::Cancelled => OrchestrationV2TurnItemStatus::Cancelled,
        }
    }
}

/// Ends an item, which then no longer streams.
pub(in crate::sessions) fn end_item(
    item: &mut OrchestrationV2TurnItem,
    status: OrchestrationV2TurnItemStatus,
    completed_at: DateTimeUtc,
    now: DateTimeUtc,
) {
    match item {
        OrchestrationV2TurnItem::AssistantMessage(item) => item.streaming = false,
        OrchestrationV2TurnItem::Reasoning(item) => item.streaming = false,
        OrchestrationV2TurnItem::ProposedPlan(item) => item.streaming = false,
        _ => {}
    }
    every_item!(item, item => {
        item.status = status;
        item.completed_at = Some(completed_at);
        item.updated_at = now;
    });
}

impl OpenSubagents {
    /// Everything still open, ended as `cut` (`cascadeTerminalizeRunOwnedSubagents`).
    pub fn ended(
        &self,
        run_thread: &ThreadId,
        run_id: &vanish_contracts::RunId,
        cut: Cut,
        at: DateTimeUtc,
    ) -> Vec<Ended> {
        // The lifetime links, not the open rows: those may have ended before a child's node.
        let mut children = self.child_threads.clone();
        children.extend(
            self.subagents
                .values()
                .filter_map(|subagent| subagent.child_thread_id.clone()),
        );
        children.extend(self.turn_items.values().filter_map(|item| match item {
            OrchestrationV2TurnItem::Subagent(item) => item.child_thread_id.clone(),
            _ => None,
        }));
        let keys: IndexSet<&NodeId> = self
            .subagents
            .keys()
            .chain(self.turn_items.keys())
            .chain(self.nodes.keys())
            .collect();
        let mut ended = Vec::new();
        for key in keys {
            if let Some(subagent) = self.subagents.get(key)
                && bridge::is_active(subagent.status)
            {
                let mut subagent = subagent.clone();
                subagent.status = cut.item();
                subagent.completed_at = Some(at);
                subagent.updated_at = at;
                ended.push(Ended::Subagent(Box::new(subagent)));
            }
            if let Some(node) = self.nodes.get(key)
                && ((node.thread_id == *run_thread && node.run_id.as_ref() == Some(run_id))
                    || children.contains(&node.thread_id))
                && is_open_node(node.status)
            {
                let mut node = node.clone();
                node.status = match cut {
                    Cut::Interrupted => OrchestrationV2ExecutionNodeStatus::Interrupted,
                    Cut::Failed => OrchestrationV2ExecutionNodeStatus::Failed,
                    Cut::Cancelled => OrchestrationV2ExecutionNodeStatus::Cancelled,
                };
                node.completed_at = Some(at);
                ended.push(Ended::Node(Box::new(node)));
            }
            if let Some(item) = self.turn_items.get(key)
                && bridge::item_scope(item).1 == Some(run_id)
                && bridge::is_active(item_status(item))
            {
                let mut item = item.clone();
                end_item(&mut item, cut.item(), at, at);
                ended.push(Ended::Item(Box::new(item)));
            }
        }
        for item in self.child_turn_items.values() {
            if children.contains(bridge::item_scope(item).0) && bridge::is_active(item_status(item))
            {
                let mut item = item.clone();
                end_item(&mut item, cut.item(), at, at);
                ended.push(Ended::Item(Box::new(item)));
            }
        }
        ended
    }
}
