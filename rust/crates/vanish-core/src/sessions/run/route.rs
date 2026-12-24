//! Which of a session's updates belong to one run (`routeProviderEvent`). A run goes on taking
//! its background work and subagents after its root turn ended, while the next run of the same
//! session takes its own.

use std::collections::{HashMap, HashSet};

use vanish_contracts::{
    OrchestrationV2AppThreadLineageRelationshipToParent as Relationship,
    OrchestrationV2ExecutionNodeKind, OrchestrationV2PlanArtifact, OrchestrationV2SubagentOrigin,
    OrchestrationV2TurnItem, OrchestrationV2TurnItemStatus, ProviderThreadId, ProviderTurnId,
    RunAttemptId, RunId, ThreadId, TurnItemId,
};

use crate::model::Update;
use crate::sessions::bridge;

/// The run that asks.
#[derive(Debug, Clone)]
pub(super) struct Identity {
    pub thread_id: ThreadId,
    pub run_id: RunId,
    pub attempt_id: RunAttemptId,
    pub provider_thread_id: ProviderThreadId,
}

/// What the run has come to own.
pub(super) struct Routing {
    pub identity: Identity,
    pub threads: HashSet<ThreadId>,
    /// After the root turn ended, new children belong to the live run unless their coordinator
    /// still holds this run open.
    pub root_turn_ended: bool,
    workflow_member_parents: HashMap<ThreadId, ThreadId>,
    pub provider_threads: HashSet<ProviderThreadId>,
    pub provider_turns: HashMap<ProviderTurnId, ProviderThreadId>,
    /// Background work an earlier, stopped run left running, with that run.
    inherited: HashMap<TurnItemId, RunId>,
    pub root_provider_turn_id: Option<ProviderTurnId>,
}

/// Tool calls and subagents, which can go on after their turn.
pub(super) fn can_run_in_background(item: &OrchestrationV2TurnItem) -> bool {
    matches!(
        item,
        OrchestrationV2TurnItem::CommandExecution(_)
            | OrchestrationV2TurnItem::DynamicTool(_)
            | OrchestrationV2TurnItem::Subagent(_)
    )
}

macro_rules! every_item {
    ($item:ident, $bound:ident => $body:expr) => {
        $crate::sessions::run::route::every_item!(@ $item, $bound => $body, Notification UserMessage AssistantMessage
            Reasoning ProposedPlan TodoList UserInputRequest FileChange CommandExecution FileSearch
            WebSearch ApprovalRequest Checkpoint RunInterruptRequest RunInterruptResult
            SystemNotice Error Compaction Handoff Fork ThreadCreated SecretRequest LinkRequest
            HandoffRequest Subagent DynamicTool)
    };
    (@ $item:ident, $bound:ident => $body:expr, $($variant:ident)*) => {
        match $item {
            $(OrchestrationV2TurnItem::$variant($bound) => $body,)*
        }
    };
}
pub(super) use every_item;

/// The status of an item of any kind.
pub(in crate::sessions) fn item_status(
    item: &OrchestrationV2TurnItem,
) -> OrchestrationV2TurnItemStatus {
    every_item!(item, item => item.status)
}

fn plan_run_id(plan: &OrchestrationV2PlanArtifact) -> Option<&RunId> {
    match plan {
        OrchestrationV2PlanArtifact::TodoList(plan) => plan.run_id.as_ref(),
        OrchestrationV2PlanArtifact::ProposedPlan(plan) => plan.run_id.as_ref(),
    }
}

impl Routing {
    pub fn new(
        identity: Identity,
        provider_turn_id: Option<ProviderTurnId>,
        related_threads: impl IntoIterator<Item = ThreadId>,
        related_provider_threads: impl IntoIterator<Item = ProviderThreadId>,
        inherited: HashMap<TurnItemId, RunId>,
    ) -> Self {
        let mut threads: HashSet<ThreadId> = related_threads.into_iter().collect();
        threads.insert(identity.thread_id.clone());
        let mut provider_threads: HashSet<ProviderThreadId> =
            related_provider_threads.into_iter().collect();
        provider_threads.insert(identity.provider_thread_id.clone());
        let provider_turns = provider_turn_id
            .iter()
            .map(|turn| (turn.clone(), identity.provider_thread_id.clone()))
            .collect();
        Self {
            identity,
            threads,
            root_turn_ended: false,
            workflow_member_parents: HashMap::new(),
            provider_threads,
            provider_turns,
            inherited,
            root_provider_turn_id: provider_turn_id,
        }
    }

    /// Whether the item is background work the run took over from an earlier one.
    pub fn inherits(&self, item_id: &TurnItemId, run_id: Option<&RunId>) -> bool {
        run_id.is_some() && self.inherited.get(item_id) == run_id
    }

    pub fn owns_child_thread(&self, thread_id: &ThreadId) -> bool {
        *thread_id != self.identity.thread_id && self.threads.contains(thread_id)
    }

    fn owns_run(&self, run_id: Option<&RunId>) -> bool {
        run_id == Some(&self.identity.run_id)
    }

    /// ACP plan ids are session-scoped, so a turn can update a plan an earlier turn of this thread
    /// reported. Only an active root turn adopts those rows, never a lingering run.
    fn adopts_earlier_plan(&self, thread_id: &ThreadId) -> bool {
        *thread_id == self.identity.thread_id && !self.root_turn_ended
    }

    /// Whether the run takes `update`, learning from it what else it owns.
    pub fn route(&mut self, update: &Update) -> bool {
        match update {
            Update::ProviderSessionUpdated { .. }
            | Update::BackgroundWorkLost { .. }
            | Update::CommandOutputDelta { .. }
            | Update::PromptSuggestionUpdated { .. }
            | Update::ContinuationRequested { .. } => false,
            Update::AppThreadCreated { app_thread, .. } => {
                if app_thread.id == self.identity.thread_id {
                    return true;
                }
                let lineage = &app_thread.lineage;
                let owned = lineage.relationship_to_parent == Some(Relationship::Subagent)
                    && lineage.parent_thread_id.as_ref().is_some_and(|parent| {
                        self.threads.contains(parent)
                            && (!self.root_turn_ended
                                || self.workflow_member_parents.get(&app_thread.id) == Some(parent))
                    });
                if owned {
                    self.threads.insert(app_thread.id.clone());
                }
                owned
            }
            Update::ThreadModelSelectionUpdated { thread_id, .. } => {
                *thread_id == self.identity.thread_id
            }
            Update::ProviderThreadUpdated {
                provider_thread, ..
            } => {
                let belongs = self.provider_threads.contains(&provider_thread.id)
                    || provider_thread
                        .app_thread_id
                        .as_ref()
                        .is_some_and(|thread| self.threads.contains(thread));
                if belongs {
                    self.provider_threads.insert(provider_thread.id.clone());
                }
                belongs
            }
            Update::ProviderTurnUpdated {
                thread_id,
                provider_turn,
                ..
            } => {
                let root = provider_turn.run_attempt_id.as_ref() == Some(&self.identity.attempt_id);
                let belongs = root
                    || (provider_turn.provider_thread_id != self.identity.provider_thread_id
                        && self
                            .provider_threads
                            .contains(&provider_turn.provider_thread_id))
                    || self.provider_turns.contains_key(&provider_turn.id)
                    || thread_id
                        .as_ref()
                        .is_some_and(|thread| self.owns_child_thread(thread));
                if belongs {
                    self.provider_turns.insert(
                        provider_turn.id.clone(),
                        provider_turn.provider_thread_id.clone(),
                    );
                    if root {
                        self.root_provider_turn_id = Some(provider_turn.id.clone());
                    }
                }
                belongs
            }
            Update::NodeUpdated { node, .. } => {
                let belongs = self.owns_run(node.run_id.as_ref())
                    || self.owns_child_thread(&node.thread_id)
                    || (matches!(
                        node.kind,
                        OrchestrationV2ExecutionNodeKind::TodoList
                            | OrchestrationV2ExecutionNodeKind::Plan
                    ) && self.adopts_earlier_plan(&node.thread_id));
                if belongs && let Some(provider_thread) = &node.provider_thread_id {
                    self.provider_threads.insert(provider_thread.clone());
                }
                belongs
            }
            Update::SubagentUpdated { subagent, .. } => {
                // A child handed to another run leaves this one.
                if subagent.origin == OrchestrationV2SubagentOrigin::ProviderNative
                    && subagent.thread_id == self.identity.thread_id
                    && subagent.run_id.is_some()
                    && !self.owns_run(subagent.run_id.as_ref())
                    && let Some(child) = &subagent.child_thread_id
                    && self.owns_child_thread(child)
                {
                    self.threads.remove(child);
                    if let Some(provider_thread) = &subagent.provider_thread_id {
                        self.provider_threads.remove(provider_thread);
                        self.provider_turns
                            .retain(|_, thread| thread != provider_thread);
                    }
                    return false;
                }
                let belongs = self.owns_run(subagent.run_id.as_ref())
                    || self.owns_child_thread(&subagent.thread_id);
                if !self.owns_run(subagent.run_id.as_ref()) {
                    return belongs;
                }
                // A resume gives a child thread to the live run, which may not have seen it made.
                if !self.root_turn_ended
                    && bridge::is_active(subagent.status)
                    && subagent.origin == OrchestrationV2SubagentOrigin::ProviderNative
                    && let Some(child) = &subagent.child_thread_id
                {
                    self.threads.insert(child.clone());
                }
                let (Some(workflow), Some(coordinator)) =
                    (&subagent.workflow, &subagent.child_thread_id)
                else {
                    return belongs;
                };
                for member in &workflow.agents {
                    if let Some(child) = &member.child_thread_id {
                        self.workflow_member_parents
                            .insert(child.clone(), coordinator.clone());
                    }
                }
                true
            }
            Update::MessageUpdated { message, .. } => {
                self.owns_run(message.run_id.as_ref()) || self.owns_child_thread(&message.thread_id)
            }
            Update::SteerUpdated { run_id, .. } => self.owns_run(Some(run_id)),
            Update::TurnItemUpdated { turn_item, .. } => {
                let (thread_id, run_id, _) = bridge::item_scope(turn_item);
                if self.owns_run(run_id)
                    || self.owns_child_thread(thread_id)
                    || (matches!(
                        turn_item.as_ref(),
                        OrchestrationV2TurnItem::TodoList(_)
                            | OrchestrationV2TurnItem::ProposedPlan(_)
                    ) && self.adopts_earlier_plan(thread_id))
                {
                    return true;
                }
                let id = bridge::item_id(turn_item);
                let inherited = *thread_id == self.identity.thread_id
                    && run_id.is_some()
                    && self.inherited.get(id) == run_id
                    && can_run_in_background(turn_item);
                if inherited && !bridge::is_active(item_status(turn_item)) {
                    self.inherited.remove(id);
                }
                inherited
            }
            Update::PlanUpdated { plan, .. } => {
                let (thread_id, _) = bridge::plan_scope(plan);
                self.owns_run(plan_run_id(plan))
                    || self.owns_child_thread(thread_id)
                    || self.adopts_earlier_plan(thread_id)
            }
            Update::RuntimeRequestUpdated {
                thread_id,
                runtime_request,
                ..
            } => {
                thread_id
                    .as_ref()
                    .is_some_and(|thread| self.owns_child_thread(thread))
                    || runtime_request
                        .provider_turn_id
                        .as_ref()
                        .is_some_and(|turn| self.provider_turns.contains_key(turn))
            }
            Update::BackgroundWorkUpdated {
                provider_turn_id, ..
            } => self.provider_turns.contains_key(provider_turn_id),
            Update::TurnTerminal(terminal) => {
                let root = self.root_provider_turn_id.as_ref() == Some(&terminal.provider_turn_id);
                self.root_turn_ended |= root;
                root
            }
        }
    }
}
