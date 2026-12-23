//! What every bridge builds from a provider's updates: native references, item positions, nodes,
//! turn items, streamed text, subagent cards and provider failures. It is the record-building
//! half the three adapters of `Adapters/*.ts` share.
//!
//! Ids come from [`crate::ids`], so the same native item gives the same node, item and message
//! on every update.

use std::collections::HashMap;
use std::sync::LazyLock;
use std::time::Duration;

use indexmap::IndexMap;
use regex::Regex;
use tokio::time::Instant;
use unicode_segmentation::UnicodeSegmentation;
use vanish_contracts::{
    DateTimeUtc, ModelSelection, NodeId, OrchestrationV2Actor, OrchestrationV2AppThread,
    OrchestrationV2AppThreadForkedFrom, OrchestrationV2AppThreadForkedFromNode,
    OrchestrationV2AppThreadLineage, OrchestrationV2AppThreadLineageRelationshipToParent,
    OrchestrationV2ConversationMessage, OrchestrationV2CreationSource,
    OrchestrationV2ExecutionNode, OrchestrationV2ExecutionNodeKind,
    OrchestrationV2ExecutionNodeStatus, OrchestrationV2LatestVisibleMessageSummaryRole,
    OrchestrationV2NativeRefStrength, OrchestrationV2PlanArtifact, OrchestrationV2ProviderFailure,
    OrchestrationV2ProviderFailureClass, OrchestrationV2ProviderRef, OrchestrationV2ProviderRetry,
    OrchestrationV2Subagent, OrchestrationV2SubagentOrigin, OrchestrationV2TurnItem,
    OrchestrationV2TurnItemAssistantMessage, OrchestrationV2TurnItemAssistantMessagePhase,
    OrchestrationV2TurnItemError, OrchestrationV2TurnItemReasoning, OrchestrationV2TurnItemStatus,
    OrchestrationV2TurnItemSubagent, OrchestrationV2TurnItemUserMessage,
    OrchestrationV2UserMessageInputIntent, PlanId, ProviderDriverKind, ProviderInstanceId,
    ProviderThreadId, ProviderTurnId, RunId, ThreadId, ToolActivityIcon, ToolActivitySource,
    ToolActivitySurface, TurnItemId, lit,
};

use crate::ids;
use crate::model::{TerminalStatus, ThreadDisposition, TurnTerminal, Update};

/// `OrchestrationV2ProviderRef` with a native id the provider will keep.
#[must_use]
pub fn strong_ref(driver: &ProviderDriverKind, native_id: &str) -> OrchestrationV2ProviderRef {
    OrchestrationV2ProviderRef {
        driver: driver.clone(),
        native_id: Some(native_id.to_owned()),
        strength: OrchestrationV2NativeRefStrength::Strong,
        fingerprint: None,
    }
}

/// A native id this app made up or that the provider may reuse.
#[must_use]
pub fn weak_ref(driver: &ProviderDriverKind, native_id: &str) -> OrchestrationV2ProviderRef {
    OrchestrationV2ProviderRef {
        strength: OrchestrationV2NativeRefStrength::Weak,
        ..strong_ref(driver, native_id)
    }
}

/// Where an item of a turn sits and when it started. Both stay as first given.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Position {
    pub ordinal: u64,
    pub started_at: DateTimeUtc,
}

/// The ordinals of one native turn: `turn ordinal * 100 + n` in the order items appear.
#[derive(Debug, Default)]
pub struct ItemPositions {
    base: u64,
    items: HashMap<String, Position>,
}

impl ItemPositions {
    #[must_use]
    pub fn new(provider_turn_ordinal: u64) -> Self {
        Self {
            base: provider_turn_ordinal.saturating_mul(100),
            items: HashMap::new(),
        }
    }

    /// The position of `key` (a native item id, or a key of the bridge for a part of one),
    /// given at `now` when it is new.
    pub fn get(&mut self, key: &str, now: DateTimeUtc) -> Position {
        if let Some(position) = self.items.get(key) {
            return *position;
        }
        let position = Position {
            ordinal: self.base + self.items.len() as u64 + 1,
            started_at: now,
        };
        self.items.insert(key.to_owned(), position);
        position
    }

    #[must_use]
    pub fn existing(&self, key: &str) -> Option<Position> {
        self.items.get(key).copied()
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.items.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }
}

/// The ordinals inside a subagent's own thread: 100 for its prompt, then counting up.
#[derive(Debug, Clone)]
pub struct ChildOrdinals {
    next: u64,
}

impl Default for ChildOrdinals {
    fn default() -> Self {
        Self { next: 100 }
    }
}

impl ChildOrdinals {
    pub fn next(&mut self) -> u64 {
        let ordinal = self.next;
        self.next += 1;
        ordinal
    }
}

/// A running, pending or waiting item has no `completedAt`.
#[must_use]
pub fn is_active(status: OrchestrationV2TurnItemStatus) -> bool {
    use OrchestrationV2TurnItemStatus as Status;
    matches!(status, Status::Pending | Status::Running | Status::Waiting)
}

/// The node status that goes with an item status.
#[must_use]
pub fn node_status(status: OrchestrationV2TurnItemStatus) -> OrchestrationV2ExecutionNodeStatus {
    use OrchestrationV2ExecutionNodeStatus as Node;
    use OrchestrationV2TurnItemStatus as Item;
    match status {
        Item::Idle => Node::Idle,
        Item::Pending => Node::Pending,
        Item::Running => Node::Running,
        Item::Waiting => Node::Waiting,
        Item::Completed => Node::Completed,
        Item::Failed => Node::Failed,
        Item::Cancelled => Node::Cancelled,
        Item::Interrupted => Node::Interrupted,
    }
}

/// The fields every turn item has. Build an item from one with [`turn_item!`].
#[derive(Debug, Clone)]
pub struct ItemBase {
    pub id: TurnItemId,
    pub thread_id: ThreadId,
    pub run_id: Option<RunId>,
    pub node_id: Option<NodeId>,
    pub provider_thread_id: Option<ProviderThreadId>,
    pub provider_turn_id: Option<ProviderTurnId>,
    pub native_item_ref: Option<OrchestrationV2ProviderRef>,
    pub parent_item_id: Option<TurnItemId>,
    pub ordinal: u64,
    pub status: OrchestrationV2TurnItemStatus,
    pub title: Option<String>,
    pub started_at: Option<DateTimeUtc>,
    pub completed_at: Option<DateTimeUtc>,
    pub updated_at: DateTimeUtc,
    pub tool_non_execution_kind: Option<String>,
    pub tool_surface: Option<ToolActivitySurface>,
    pub tool_icon: Option<ToolActivityIcon>,
    pub tool_source: Option<ToolActivitySource>,
}

/// `turn_item!(base, CommandExecution(OrchestrationV2TurnItemCommandExecution) { input: .. })`:
/// a turn item of that variant with the fields of an [`ItemBase`] and the ones given.
macro_rules! turn_item {
    ($base:expr, $variant:ident($record:ident) { $($field:ident: $value:expr),* $(,)? }) => {{
        let base: $crate::sessions::bridge::ItemBase = $base;
        vanish_contracts::OrchestrationV2TurnItem::$variant(Box::new(vanish_contracts::$record {
            deferred_work: None,
            tool_non_execution_kind: base.tool_non_execution_kind,
            tool_surface: base.tool_surface,
            tool_icon: base.tool_icon,
            tool_source: base.tool_source,
            id: base.id,
            thread_id: base.thread_id,
            run_id: base.run_id,
            node_id: base.node_id,
            provider_thread_id: base.provider_thread_id,
            provider_turn_id: base.provider_turn_id,
            native_item_ref: base.native_item_ref,
            parent_item_id: base.parent_item_id,
            ordinal: base.ordinal,
            status: base.status,
            title: base.title,
            started_at: base.started_at,
            completed_at: base.completed_at,
            updated_at: base.updated_at,
            r#type: vanish_contracts::lit::$variant,
            $($field: $value,)*
        }))
    }};
}
pub(crate) use turn_item;

/// What the items of one native turn share: the app thread they belong to, the run (none in a
/// subagent's own thread), the provider thread and turn, and the nodes they hang from.
#[derive(Debug, Clone)]
pub struct TurnScope {
    pub driver: ProviderDriverKind,
    pub thread_id: ThreadId,
    pub run_id: Option<RunId>,
    pub provider_thread_id: ProviderThreadId,
    pub provider_turn_id: ProviderTurnId,
    /// Item nodes hang from this node: the run's root node, or a subagent's.
    pub parent_node_id: NodeId,
    pub root_node_id: NodeId,
}

/// A piece of the assistant's answer or of its reasoning, with all text so far.
#[derive(Debug, Clone)]
pub struct TextItem<'a> {
    pub native_item_id: &'a str,
    pub strength: OrchestrationV2NativeRefStrength,
    pub position: Position,
    pub text: &'a str,
    pub completed: bool,
    pub kind: TextKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextKind {
    /// Also writes the thread's message.
    Assistant {
        phase: Option<OrchestrationV2TurnItemAssistantMessagePhase>,
        /// Sent while the turn went on with other work (`delivery: "async"`).
        is_async: bool,
    },
    Reasoning,
}

impl TextKind {
    pub const ANSWER: Self = Self::Assistant {
        phase: None,
        is_async: false,
    };
}

impl TurnScope {
    /// A node of this turn. `native` names the provider's item it stands for.
    #[must_use]
    pub fn node(
        &self,
        id: NodeId,
        kind: OrchestrationV2ExecutionNodeKind,
        status: OrchestrationV2TurnItemStatus,
        native: Option<OrchestrationV2ProviderRef>,
        started_at: DateTimeUtc,
        now: DateTimeUtc,
    ) -> OrchestrationV2ExecutionNode {
        OrchestrationV2ExecutionNode {
            id,
            thread_id: self.thread_id.clone(),
            run_id: self.run_id.clone(),
            parent_node_id: Some(self.parent_node_id.clone()),
            root_node_id: self.root_node_id.clone(),
            kind,
            status: node_status(status),
            counts_for_run: false,
            provider_thread_id: Some(self.provider_thread_id.clone()),
            provider_turn_id: Some(self.provider_turn_id.clone()),
            native_item_ref: native,
            runtime_request_id: None,
            checkpoint_scope_id: None,
            started_at: Some(started_at),
            completed_at: (!is_active(status)).then_some(now),
        }
    }

    #[must_use]
    pub fn node_update(&self, node: OrchestrationV2ExecutionNode) -> Update {
        Update::NodeUpdated {
            driver: self.driver.clone(),
            node: Box::new(node),
        }
    }

    #[must_use]
    pub fn item_update(&self, turn_item: OrchestrationV2TurnItem) -> Update {
        item_update(&self.driver, turn_item)
    }

    /// The fields of a turn item of this turn, started at its position and completed `now`
    /// unless it is still active.
    #[must_use]
    pub fn base(
        &self,
        id: TurnItemId,
        node_id: Option<NodeId>,
        native: Option<OrchestrationV2ProviderRef>,
        position: Position,
        status: OrchestrationV2TurnItemStatus,
        now: DateTimeUtc,
    ) -> ItemBase {
        ItemBase {
            id,
            thread_id: self.thread_id.clone(),
            run_id: self.run_id.clone(),
            node_id,
            provider_thread_id: Some(self.provider_thread_id.clone()),
            provider_turn_id: Some(self.provider_turn_id.clone()),
            native_item_ref: native,
            parent_item_id: None,
            ordinal: position.ordinal,
            status,
            title: None,
            started_at: Some(position.started_at),
            completed_at: (!is_active(status)).then_some(now),
            updated_at: now,
            tool_non_execution_kind: None,
            tool_surface: None,
            tool_icon: None,
            tool_source: None,
        }
    }

    /// The node and the item base of a tool call: the node is `tool_call`, both take their ids
    /// from the native item.
    #[must_use]
    pub fn tool(
        &self,
        native_item_id: &str,
        position: Position,
        status: OrchestrationV2TurnItemStatus,
        now: DateTimeUtc,
    ) -> (Update, ItemBase) {
        let native = strong_ref(&self.driver, native_item_id);
        let node_id = ids::node_from_provider_item(&self.driver, native_item_id);
        let node = self.node(
            node_id.clone(),
            OrchestrationV2ExecutionNodeKind::ToolCall,
            status,
            Some(native.clone()),
            position.started_at,
            now,
        );
        let base = self.base(
            ids::turn_item_from_provider_item(&self.driver, native_item_id),
            Some(node_id),
            Some(native),
            position,
            status,
            now,
        );
        (self.node_update(node), base)
    }

    /// Assistant text: node, message and item. Reasoning: node and item.
    #[must_use]
    pub fn text(&self, item: &TextItem<'_>, now: DateTimeUtc) -> Vec<Update> {
        let status = if item.completed {
            OrchestrationV2TurnItemStatus::Completed
        } else {
            OrchestrationV2TurnItemStatus::Running
        };
        let mut native = strong_ref(&self.driver, item.native_item_id);
        native.strength = item.strength;
        let node_id = ids::node_from_provider_item(&self.driver, item.native_item_id);
        let kind = match item.kind {
            TextKind::Assistant { .. } => OrchestrationV2ExecutionNodeKind::AssistantMessage,
            TextKind::Reasoning => OrchestrationV2ExecutionNodeKind::Reasoning,
        };
        let node = self.node(
            node_id.clone(),
            kind,
            status,
            Some(native.clone()),
            item.position.started_at,
            now,
        );
        let base = self.base(
            ids::turn_item_from_provider_item(&self.driver, item.native_item_id),
            Some(node_id.clone()),
            Some(native),
            item.position,
            status,
            now,
        );
        let TextKind::Assistant { phase, is_async } = item.kind else {
            let reasoning = turn_item!(base, Reasoning(OrchestrationV2TurnItemReasoning) {
                text: item.text.to_owned(),
                text_omitted: None,
                streaming: !item.completed,
            });
            return vec![self.node_update(node), self.item_update(reasoning)];
        };
        let message_id = ids::message_from_provider_item(&self.driver, item.native_item_id);
        let mut message = agent_message(
            message_id.clone(),
            self.thread_id.clone(),
            OrchestrationV2LatestVisibleMessageSummaryRole::Assistant,
            item.text,
            now,
        );
        message.run_id = self.run_id.clone();
        message.node_id = Some(node_id);
        message.streaming = !item.completed;
        message.created_at = item.position.started_at;
        let answer = turn_item!(base, AssistantMessage(OrchestrationV2TurnItemAssistantMessage) {
            phase: phase,
            delivery: is_async.then_some(lit::Async),
            message_id: message_id,
            text: item.text.to_owned(),
            text_omitted: None,
            attachments: None,
            media_sizes: None,
            streaming: !item.completed,
        });
        vec![
            self.node_update(node),
            Update::MessageUpdated {
                driver: self.driver.clone(),
                message: Box::new(message),
            },
            self.item_update(answer),
        ]
    }
}

#[must_use]
pub fn item_update(driver: &ProviderDriverKind, turn_item: OrchestrationV2TurnItem) -> Update {
    Update::TurnItemUpdated {
        driver: driver.clone(),
        turn_item: Box::new(turn_item),
        rate_limited: None,
        retry_model: None,
        session_scoped: None,
    }
}

/// A finished message from the provider, without attachments.
#[must_use]
pub fn agent_message(
    id: vanish_contracts::MessageId,
    thread_id: ThreadId,
    role: OrchestrationV2LatestVisibleMessageSummaryRole,
    text: &str,
    now: DateTimeUtc,
) -> OrchestrationV2ConversationMessage {
    OrchestrationV2ConversationMessage {
        notification: None,
        created_by: OrchestrationV2Actor::Agent,
        creation_source: OrchestrationV2CreationSource::Provider,
        scheduled_task_id: None,
        follows_thread_selection: None,
        sender_thread_id: None,
        linked_sender: None,
        idle_compaction: None,
        workflow_script: None,
        id,
        thread_id,
        run_id: None,
        node_id: None,
        role,
        text: text.to_owned(),
        context: None,
        attachments: Vec::new(),
        media_sizes: None,
        streaming: false,
        created_at: now,
        updated_at: now,
        delegated_completion: None,
    }
}

/// A `turn.terminal` with nothing to say beyond how the turn ended.
#[must_use]
pub fn terminal(
    scope: &TurnScope,
    run_ordinal: u64,
    status: TerminalStatus,
    failure: Option<OrchestrationV2ProviderFailure>,
) -> TurnTerminal {
    TurnTerminal {
        driver: scope.driver.clone(),
        provider_thread_id: scope.provider_thread_id.clone(),
        provider_turn_id: scope.provider_turn_id.clone(),
        run_ordinal,
        status,
        failure: failure.map(Box::new),
        reason: None,
        thread_disposition: ThreadDisposition::Reusable,
        failure_item_ordinal: None,
        failure_item_id: None,
        rate_limited: None,
        model_cooldown: None,
        retry: None,
        retry_started_at: None,
        prompt_dropped: None,
        child_turns_continue: None,
        retained_runtime_request_ids: None,
    }
}

// Streamed text

/// Collects streamed deltas so that each part is written at most once per `interval`, with all
/// its text so far. It holds no timer: the bridge sleeps until [`TextBuffer::due`].
#[derive(Debug)]
pub struct TextBuffer {
    interval: Duration,
    parts: IndexMap<String, Part>,
    due: Option<Instant>,
}

#[derive(Debug, Default)]
struct Part {
    text: String,
    dirty: bool,
}

impl TextBuffer {
    #[must_use]
    pub fn new(interval: Duration) -> Self {
        Self {
            interval,
            parts: IndexMap::new(),
            due: None,
        }
    }

    /// Adds `delta` to the part `key`.
    pub fn append(&mut self, key: &str, delta: &str, now: Instant) {
        if delta.is_empty() {
            return;
        }
        if let Some(part) = self.parts.get_mut(key) {
            part.text.push_str(delta);
            part.dirty = true;
        } else {
            self.parts.insert(
                key.to_owned(),
                Part {
                    text: delta.to_owned(),
                    dirty: true,
                },
            );
        }
        self.due.get_or_insert(now + self.interval);
    }

    /// When [`TextBuffer::take_due`] has something to give.
    #[must_use]
    pub fn due(&self) -> Option<Instant> {
        self.due
    }

    /// The parts that changed since they were last taken, once due.
    pub fn take_due(&mut self, now: Instant) -> Vec<(String, String)> {
        if self.due.is_none_or(|due| due > now) {
            return Vec::new();
        }
        self.due = None;
        self.parts
            .iter_mut()
            .filter(|(_, part)| std::mem::take(&mut part.dirty))
            .map(|(key, part)| (key.clone(), part.text.clone()))
            .collect()
    }

    /// The text of a part so far.
    #[must_use]
    pub fn text(&self, key: &str) -> Option<&str> {
        self.parts.get(key).map(|part| part.text.as_str())
    }

    /// Ends a part: `final_text` when the provider sends the whole text, else what was
    /// collected. `None` when nothing was ever said.
    pub fn finish(&mut self, key: &str, final_text: Option<&str>) -> Option<String> {
        let part = self.parts.shift_remove(key);
        if self.parts.is_empty() {
            self.due = None;
        }
        match final_text {
            Some(text) => Some(text.to_owned()),
            None => part.map(|part| part.text),
        }
    }

    /// Ends every part, in the order they began.
    pub fn finish_all(&mut self) -> Vec<(String, String)> {
        self.due = None;
        self.parts
            .drain(..)
            .map(|(key, part)| (key, part.text))
            .collect()
    }
}

// Subagent cards

/// The title of a subagent's thread.
#[must_use]
pub fn subagent_title(
    parent_title: &str,
    title: Option<&str>,
    prompt: &str,
    ordinal: u64,
) -> String {
    let detail = [title.unwrap_or_default(), prompt]
        .into_iter()
        .map(str::trim)
        .find(|text| !text.is_empty());
    match detail {
        None => format!("{parent_title} subagent {ordinal}"),
        Some(detail) if utf16_len(detail) <= 72 => detail.to_owned(),
        Some(detail) => format!("{}...", grapheme_prefix(detail, 69)),
    }
}

/// What differs in a subagent's thread from its parent's.
#[derive(Debug, Clone)]
pub struct ChildThread {
    pub id: ThreadId,
    pub parent_node_id: NodeId,
    pub active_provider_thread_id: Option<ProviderThreadId>,
    pub provider_instance_id: ProviderInstanceId,
    pub model_selection: ModelSelection,
    pub title: String,
}

/// The app thread of a provider's subagent (`makeSubagentChildThread`): the parent's settings,
/// without what belongs to the parent alone.
#[must_use]
pub fn child_thread(
    parent: &OrchestrationV2AppThread,
    child: ChildThread,
    now: DateTimeUtc,
) -> OrchestrationV2AppThread {
    OrchestrationV2AppThread {
        created_by: OrchestrationV2Actor::Agent,
        creation_source: OrchestrationV2CreationSource::Provider,
        id: child.id,
        title: child.title,
        title_regeneration: Some(None),
        title_renamed: Some(false),
        linked_pull_request: Some(None),
        pull_requests: Some(Vec::new()),
        issues: Some(Vec::new()),
        history_origin: None,
        provider_instance_id: child.provider_instance_id,
        model_selection: child.model_selection,
        active_provider_thread_id: child.active_provider_thread_id,
        lineage: OrchestrationV2AppThreadLineage {
            parent_thread_id: Some(parent.id.clone()),
            relationship_to_parent: Some(
                OrchestrationV2AppThreadLineageRelationshipToParent::Subagent,
            ),
            root_thread_id: parent.lineage.root_thread_id.clone(),
            side_chat: None,
            side_chat_context_thread_id: None,
            workflow_step: None,
        },
        forked_from: Some(OrchestrationV2AppThreadForkedFrom::Node(
            OrchestrationV2AppThreadForkedFromNode {
                r#type: lit::Node,
                node_id: child.parent_node_id,
            },
        )),
        created_at: now,
        updated_at: now,
        archived_at: None,
        settled_override: None,
        settled_at: None,
        snoozed_until: Some(None),
        snoozed_at: Some(None),
        pinned_at: Some(None),
        pin_order_key: Some(None),
        auto_settle_disabled_at: Some(None),
        last_visited_at: None,
        deleted_at: None,
        // Set on the parent only.
        delegated_from: None,
        launched_from: None,
        handoff: None,
        group: None,
        ..parent.clone()
    }
}

/// A message inside a subagent's thread.
#[derive(Debug, Clone)]
pub struct ChildMessage<'a> {
    pub thread_id: &'a ThreadId,
    pub root_node_id: &'a NodeId,
    pub provider_thread_id: Option<&'a ProviderThreadId>,
    pub provider_turn_id: Option<&'a ProviderTurnId>,
    /// Gives the message and item their ids.
    pub native_item_id: &'a str,
    pub native_item_ref: Option<OrchestrationV2ProviderRef>,
    /// The parent thread, on the prompt the parent sent.
    pub sender_thread_id: Option<&'a ThreadId>,
    /// The prompt is a workflow script.
    pub workflow_script: Option<bool>,
    pub role: OrchestrationV2LatestVisibleMessageSummaryRole,
    pub text: &'a str,
    pub ordinal: u64,
}

/// `message.updated` and the matching item (`makeSubagentConversationArtifacts`).
#[must_use]
pub fn child_message(
    driver: &ProviderDriverKind,
    input: ChildMessage<'_>,
    now: DateTimeUtc,
) -> [Update; 2] {
    use OrchestrationV2LatestVisibleMessageSummaryRole as Role;
    let user = input.role == Role::User;
    let message_id = ids::message_from_provider_item(driver, input.native_item_id);
    let mut message = agent_message(
        message_id.clone(),
        input.thread_id.clone(),
        input.role,
        input.text,
        now,
    );
    message.node_id = Some(input.root_node_id.clone());
    message.sender_thread_id = input.sender_thread_id.filter(|_| user).cloned();
    message.workflow_script = input.workflow_script.filter(|_| user);
    let base = ItemBase {
        id: ids::turn_item_from_provider_item(driver, input.native_item_id),
        thread_id: input.thread_id.clone(),
        run_id: None,
        node_id: Some(input.root_node_id.clone()),
        provider_thread_id: input.provider_thread_id.cloned(),
        provider_turn_id: input.provider_turn_id.cloned(),
        native_item_ref: input.native_item_ref,
        parent_item_id: None,
        ordinal: input.ordinal,
        status: OrchestrationV2TurnItemStatus::Completed,
        title: None,
        started_at: Some(now),
        completed_at: Some(now),
        updated_at: now,
        tool_non_execution_kind: None,
        tool_surface: None,
        tool_icon: None,
        tool_source: None,
    };
    let item = if user {
        turn_item!(base, UserMessage(OrchestrationV2TurnItemUserMessage) {
            created_by: OrchestrationV2Actor::Agent,
            creation_source: OrchestrationV2CreationSource::Provider,
            message_id: message_id,
            scheduled_task_id: None,
            sender_thread_id: message.sender_thread_id.clone(),
            linked_sender: None,
            idle_compaction: None,
            workflow_script: message.workflow_script,
            fresh_context: None,
            input_intent: OrchestrationV2UserMessageInputIntent::TurnStart,
            text: input.text.to_owned(),
            text_omitted: None,
            context: None,
            attachments: Vec::new(),
            model_switch: None,
        })
    } else {
        turn_item!(base, AssistantMessage(OrchestrationV2TurnItemAssistantMessage) {
            phase: None,
            delivery: None,
            message_id: message_id,
            text: input.text.to_owned(),
            text_omitted: None,
            attachments: None,
            media_sizes: None,
            streaming: false,
        })
    };
    [
        Update::MessageUpdated {
            driver: driver.clone(),
            message: Box::new(message),
        },
        item_update(driver, item),
    ]
}

/// What a new [`SubagentCard`] is made of.
#[derive(Debug, Clone)]
pub struct NativeSubagent<'a> {
    pub provider_instance_id: ProviderInstanceId,
    pub native_task_id: &'a str,
    pub child_thread_id: ThreadId,
    /// The subagent's provider thread, when it has one.
    pub child_provider_thread_id: Option<ProviderThreadId>,
    pub node_id: NodeId,
    pub child_root_node_id: NodeId,
    pub prompt: String,
    pub title: Option<String>,
    pub model: Option<String>,
    pub model_selection: Option<ModelSelection>,
}

/// A provider's own subagent as the parent thread shows it: the task, its node and its item.
#[derive(Debug, Clone)]
pub struct SubagentCard {
    /// The task record. Change status, result and progress here, then emit.
    pub task: OrchestrationV2Subagent,
    pub turn_item_id: TurnItemId,
    pub turn_item_ordinal: u64,
    /// The parent turn the card belongs to.
    pub provider_thread_id: ProviderThreadId,
    pub provider_turn_id: ProviderTurnId,
    pub root_node_id: NodeId,
    pub child_root_node_id: NodeId,
}

impl SubagentCard {
    /// A running task started by `scope`'s turn.
    #[must_use]
    pub fn new(
        scope: &TurnScope,
        input: NativeSubagent<'_>,
        turn_item_id: TurnItemId,
        turn_item_ordinal: u64,
        now: DateTimeUtc,
    ) -> Self {
        Self {
            turn_item_id,
            turn_item_ordinal,
            provider_thread_id: scope.provider_thread_id.clone(),
            provider_turn_id: scope.provider_turn_id.clone(),
            root_node_id: scope.root_node_id.clone(),
            child_root_node_id: input.child_root_node_id,
            task: OrchestrationV2Subagent {
                id: input.node_id,
                thread_id: scope.thread_id.clone(),
                run_id: scope.run_id.clone(),
                parent_node_id: scope.parent_node_id.clone(),
                origin: OrchestrationV2SubagentOrigin::ProviderNative,
                created_by: OrchestrationV2Actor::Agent,
                driver: scope.driver.clone(),
                provider_instance_id: input.provider_instance_id,
                provider_thread_id: input.child_provider_thread_id,
                child_thread_id: Some(input.child_thread_id),
                remote_child: None,
                remote_result_run_id: None,
                native_task_ref: Some(strong_ref(&scope.driver, input.native_task_id)),
                prompt: input.prompt,
                title: input.title,
                model: input.model,
                model_selection: input.model_selection,
                executed_model: None,
                completion_wake: None,
                completion_delivery: None,
                cancelled_run_id: None,
                status: OrchestrationV2TurnItemStatus::Running,
                parked: None,
                progress: None,
                workflow: None,
                result: None,
                started_at: Some(now),
                completed_at: None,
                updated_at: now,
                prompt_omitted: None,
                result_omitted: None,
            },
        }
    }

    /// Moves the task to `status`: a finished task keeps its first `completedAt`.
    pub fn set_status(&mut self, status: OrchestrationV2TurnItemStatus, now: DateTimeUtc) {
        self.task.status = status;
        self.task.completed_at = if is_active(status) {
            None
        } else {
            self.task.completed_at.or(Some(now))
        };
        self.task.updated_at = now;
    }

    /// `subagent.updated`
    #[must_use]
    pub fn task_update(&self) -> Update {
        Update::SubagentUpdated {
            driver: self.task.driver.clone(),
            subagent: Box::new(self.task.clone()),
            session_scoped: None,
        }
    }

    /// The card in the parent's timeline.
    #[must_use]
    pub fn item_update(&self) -> Update {
        let task = &self.task;
        let base = ItemBase {
            id: self.turn_item_id.clone(),
            thread_id: task.thread_id.clone(),
            run_id: task.run_id.clone(),
            node_id: Some(task.id.clone()),
            provider_thread_id: Some(self.provider_thread_id.clone()),
            provider_turn_id: Some(self.provider_turn_id.clone()),
            native_item_ref: task.native_task_ref.clone(),
            parent_item_id: None,
            ordinal: self.turn_item_ordinal,
            status: task.status,
            title: task.title.clone(),
            started_at: task.started_at,
            completed_at: task.completed_at,
            updated_at: task.updated_at,
            tool_non_execution_kind: None,
            tool_surface: None,
            tool_icon: None,
            tool_source: None,
        };
        let item = turn_item!(base, Subagent(OrchestrationV2TurnItemSubagent) {
            subagent_id: task.id.clone(),
            origin: task.origin,
            driver: task.driver.clone(),
            provider_instance_id: task.provider_instance_id.clone(),
            child_thread_id: task.child_thread_id.clone(),
            remote_child: None,
            prompt: task.prompt.clone(),
            progress: task.progress.clone(),
            result: task.result.clone(),
            prompt_omitted: None,
            result_omitted: None,
        });
        item_update(&task.driver, item)
    }

    /// The `subagent` node in the parent's tree.
    #[must_use]
    pub fn node_update(&self) -> Update {
        let task = &self.task;
        Update::NodeUpdated {
            driver: task.driver.clone(),
            node: Box::new(OrchestrationV2ExecutionNode {
                id: task.id.clone(),
                thread_id: task.thread_id.clone(),
                run_id: task.run_id.clone(),
                parent_node_id: Some(task.parent_node_id.clone()),
                root_node_id: self.root_node_id.clone(),
                kind: OrchestrationV2ExecutionNodeKind::Subagent,
                status: node_status(task.status),
                counts_for_run: false,
                provider_thread_id: Some(self.provider_thread_id.clone()),
                provider_turn_id: Some(self.provider_turn_id.clone()),
                native_item_ref: task.native_task_ref.clone(),
                runtime_request_id: None,
                checkpoint_scope_id: None,
                started_at: task.started_at,
                completed_at: task.completed_at,
            }),
        }
    }

    /// The root node of the subagent's own thread.
    #[must_use]
    pub fn child_root_update(&self) -> Option<Update> {
        let task = &self.task;
        let thread_id = task.child_thread_id.clone()?;
        Some(Update::NodeUpdated {
            driver: task.driver.clone(),
            node: Box::new(OrchestrationV2ExecutionNode {
                id: self.child_root_node_id.clone(),
                thread_id,
                run_id: None,
                parent_node_id: None,
                root_node_id: self.child_root_node_id.clone(),
                kind: OrchestrationV2ExecutionNodeKind::RootTurn,
                status: node_status(task.status),
                counts_for_run: false,
                provider_thread_id: task.provider_thread_id.clone(),
                provider_turn_id: None,
                native_item_ref: task.native_task_ref.clone(),
                runtime_request_id: None,
                checkpoint_scope_id: None,
                started_at: task.started_at,
                completed_at: task.completed_at,
            }),
        })
    }
}

// Provider failures (`failure.ts`)

const MAX_MESSAGE: usize = 4_096;
const MAX_CODE: usize = 128;
const DEFAULT_MESSAGE: &str = "Provider turn failed.";
const REQUEST_TOO_LARGE: &str = "This thread's request is too large for the provider (HTTP 413), so retrying fails the same way. Start a fresh session with /clear, or continue in a new thread.";

#[allow(
    clippy::expect_used,
    reason = "the patterns are constants; a test compiles them"
)]
fn pattern(source: &str) -> Regex {
    Regex::new(source).expect("constant pattern")
}

static TOO_LARGE_STATUS: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"(?i)^\s*(?:(?:API Error|Error|HTTP|status)(?:\s*:)?\s*)?413\b"));
static TOO_LARGE_REASON: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"\b(?:Request Entity|Payload|Content) Too Large\b"));
static URL: LazyLock<Regex> = LazyLock::new(|| pattern(r#"(?i)\bhttps?://[^\s<>"']+"#));
static AUTHORIZATION: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"(?i)\b(Bearer|Basic)\s+[^\s,;]+"));
static QUOTED_SECRET: LazyLock<Regex> = LazyLock::new(|| {
    pattern(
        r#"(?i)(["'][\w-]*(?:access[_-]?token|api[_-]?key|authorization|credential|password|secret|token)["']\s*:\s*["'])[^"']*(["'])"#,
    )
});
static SECRET: LazyLock<Regex> = LazyLock::new(|| {
    pattern(
        r#"(?i)(^|[^\w-])([\w-]*(?:access[_-]?token|api[_-]?key|authorization|credential|password|secret|token)\b\s*[:=]\s*)(?:"[^"]*"|'[^']*'|[^\s,;]+)"#,
    )
});
static KEY: LazyLock<Regex> = LazyLock::new(|| pattern(r"\bsk-[A-Za-z0-9_-]{16,}\b"));

/// Takes credentials out of a URL: no user, query or fragment.
fn redact_url(found: &str) -> String {
    let url = found.trim_end_matches([')', ',', '.', ';', '!', '?']);
    let trailing = &found[url.len()..];
    let Some((scheme, rest)) = url.split_once("://") else {
        return "[REDACTED_URL]".to_owned();
    };
    let rest = rest.split(['?', '#']).next().unwrap_or_default();
    let (authority, path) = match rest.find('/') {
        Some(at) => rest.split_at(at),
        None => (rest, "/"),
    };
    let host = authority.rsplit('@').next().unwrap_or_default();
    if host.is_empty() {
        return "[REDACTED_URL]".to_owned();
    }
    format!(
        "{}://{}{path}{trailing}",
        scheme.to_ascii_lowercase(),
        host.to_ascii_lowercase()
    )
}

/// Provider text as it may be stored and shown.
#[must_use]
pub fn redact(text: &str) -> String {
    let text: String = text
        .chars()
        .map(|c| match c {
            '\0'..='\u{8}' | '\u{b}' | '\u{c}' | '\u{e}'..='\u{1f}' | '\u{7f}' => ' ',
            c => c,
        })
        .collect();
    let text = URL.replace_all(&text, |found: &regex::Captures<'_>| redact_url(&found[0]));
    let text = AUTHORIZATION.replace_all(&text, "$1 [REDACTED]");
    let text = QUOTED_SECRET.replace_all(&text, "${1}[REDACTED]$2");
    let text = SECRET.replace_all(&text, "${1}${2}[REDACTED]");
    let text = KEY.replace_all(&text, "[REDACTED]");
    text.trim().to_owned()
}

fn utf16_len(text: &str) -> usize {
    text.chars().map(char::len_utf16).sum()
}

/// The longest start of `text` of whole characters as people see them, at most `limit` UTF-16
/// units, which is what the clients count.
#[must_use]
pub fn grapheme_prefix(text: &str, limit: usize) -> &str {
    let mut units = 0;
    for (at, grapheme) in text.grapheme_indices(true) {
        units += utf16_len(grapheme);
        if units > limit {
            return &text[..at];
        }
    }
    text
}

fn bounded(text: &str, limit: usize) -> String {
    let text = redact(text);
    if utf16_len(&text) <= limit {
        return text;
    }
    format!("{}…", grapheme_prefix(&text, limit - 1))
}

/// What a bridge knows about a failure.
#[derive(Debug, Clone, Default)]
pub struct Failure<'a> {
    pub class: Option<OrchestrationV2ProviderFailureClass>,
    /// Text that may be shown: the provider's own, or this app's. Without it the failure says
    /// only that the turn failed.
    pub message: Option<&'a str>,
    pub code: Option<&'a str>,
    pub retryable: Option<bool>,
    /// RFC 3339; kept for usage limits.
    pub reset_at: Option<&'a str>,
}

/// `makeProviderFailure`: redacted and bounded.
#[must_use]
pub fn provider_failure(input: &Failure<'_>) -> OrchestrationV2ProviderFailure {
    let too_large = input.message.is_some_and(|message| {
        TOO_LARGE_STATUS.is_match(message) || TOO_LARGE_REASON.is_match(message)
    });
    let message = bounded(
        if too_large {
            REQUEST_TOO_LARGE
        } else {
            input.message.unwrap_or(DEFAULT_MESSAGE)
        },
        MAX_MESSAGE,
    );
    let class = input
        .class
        .unwrap_or(OrchestrationV2ProviderFailureClass::Unknown);
    let reset_at = input
        .reset_at
        .filter(|_| class == OrchestrationV2ProviderFailureClass::UsageLimit)
        .and_then(DateTimeUtc::parse)
        .and_then(|at| {
            serde_json::to_value(at)
                .ok()
                .and_then(|value| value.as_str().map(str::to_owned))
        });
    OrchestrationV2ProviderFailure {
        class,
        message: if message.is_empty() {
            DEFAULT_MESSAGE.to_owned()
        } else {
            message
        },
        code: input
            .code
            .map(|code| bounded(code, MAX_CODE))
            .filter(|code| !code.is_empty()),
        retryable: if too_large {
            Some(false)
        } else {
            input.retryable
        },
        reset_at: reset_at.map(Some),
        verification_url: None,
    }
}

/// The error row of a turn: the failure that ended it, or a retry that is running.
#[derive(Debug, Clone)]
pub struct ErrorItem {
    /// Defaults to the turn's single failure row.
    pub id: Option<TurnItemId>,
    pub ordinal: u64,
    pub failure: OrchestrationV2ProviderFailure,
    pub retry: Option<OrchestrationV2ProviderRetry>,
    /// `failed` for the end of a turn; a retry is `running` until the provider goes on.
    pub status: OrchestrationV2TurnItemStatus,
    pub started_at: DateTimeUtc,
}

/// The thread, run and node an item belongs to.
#[must_use]
pub fn item_scope(item: &OrchestrationV2TurnItem) -> (&ThreadId, Option<&RunId>, Option<&NodeId>) {
    macro_rules! scope {
        ($($variant:ident)*) => {
            match item {
                $(OrchestrationV2TurnItem::$variant(item) => {
                    (&item.thread_id, item.run_id.as_ref(), item.node_id.as_ref())
                })*
            }
        };
    }
    scope!(Notification UserMessage AssistantMessage Reasoning ProposedPlan TodoList UserInputRequest FileChange CommandExecution FileSearch WebSearch ApprovalRequest Checkpoint RunInterruptRequest RunInterruptResult SystemNotice Error Compaction Handoff Fork ThreadCreated SecretRequest LinkRequest HandoffRequest Subagent DynamicTool)
}

/// The id of an item of any kind.
#[must_use]
pub fn item_id(item: &OrchestrationV2TurnItem) -> &TurnItemId {
    macro_rules! id {
        ($($variant:ident)*) => {
            match item {
                $(OrchestrationV2TurnItem::$variant(item) => &item.id,)*
            }
        };
    }
    id!(Notification UserMessage AssistantMessage Reasoning ProposedPlan TodoList UserInputRequest FileChange CommandExecution FileSearch WebSearch ApprovalRequest Checkpoint RunInterruptRequest RunInterruptResult SystemNotice Error Compaction Handoff Fork ThreadCreated SecretRequest LinkRequest HandoffRequest Subagent DynamicTool)
}

/// The thread and id of a plan.
#[must_use]
pub fn plan_scope(plan: &OrchestrationV2PlanArtifact) -> (&ThreadId, &PlanId) {
    match plan {
        OrchestrationV2PlanArtifact::ProposedPlan(plan) => (&plan.thread_id, &plan.id),
        OrchestrationV2PlanArtifact::TodoList(plan) => (&plan.thread_id, &plan.id),
    }
}

/// The id of a turn's single failure row.
#[must_use]
pub fn failure_item_id(
    driver: &ProviderDriverKind,
    provider_turn_id: &ProviderTurnId,
) -> TurnItemId {
    ids::turn_item_from_provider_item(driver, &format!("terminal-failure:{provider_turn_id}"))
}

impl TurnScope {
    /// The id of the turn's single failure row.
    #[must_use]
    pub fn failure_item_id(&self) -> TurnItemId {
        failure_item_id(&self.driver, &self.provider_turn_id)
    }

    pub fn error_item(&self, input: ErrorItem, now: DateTimeUtc) -> OrchestrationV2TurnItem {
        use OrchestrationV2TurnItemStatus as Status;
        let usage_limit = input.failure.class == OrchestrationV2ProviderFailureClass::UsageLimit;
        let failed = if usage_limit {
            "Usage limit reached"
        } else {
            "Provider error"
        };
        let title = match (&input.retry, input.status) {
            (None, _) | (Some(_), Status::Failed) => failed,
            (Some(_), Status::Completed) => "Provider recovered",
            (Some(_), Status::Interrupted | Status::Cancelled) => "Provider retry stopped",
            (Some(_), _) => "Provider retry",
        };
        let id = input.id.unwrap_or_else(|| self.failure_item_id());
        let base = ItemBase {
            id,
            thread_id: self.thread_id.clone(),
            run_id: self.run_id.clone(),
            node_id: Some(self.parent_node_id.clone()),
            provider_thread_id: Some(self.provider_thread_id.clone()),
            provider_turn_id: Some(self.provider_turn_id.clone()),
            native_item_ref: None,
            parent_item_id: None,
            ordinal: input.ordinal,
            status: input.status,
            title: Some(title.to_owned()),
            started_at: Some(input.started_at),
            completed_at: (!is_active(input.status)).then_some(now),
            updated_at: now,
            tool_non_execution_kind: None,
            tool_surface: None,
            tool_icon: None,
            tool_source: None,
        };
        turn_item!(base, Error(OrchestrationV2TurnItemError) {
            failure: input.failure,
            retry: input.retry,
        })
    }
}
