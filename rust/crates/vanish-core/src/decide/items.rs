//! The fields every turn item variant has. Package C.

use vanish_contracts::{
    DateTimeUtc, NodeId, OrchestrationV2ProviderRef, OrchestrationV2TurnItem,
    OrchestrationV2TurnItemStatus, ProviderThreadId, ProviderTurnId, RunId, ThreadId, TurnItemId,
};

macro_rules! each {
    ($item:expr, $inner:ident => $body:expr) => {
        match $item {
            OrchestrationV2TurnItem::Notification($inner) => $body,
            OrchestrationV2TurnItem::UserMessage($inner) => $body,
            OrchestrationV2TurnItem::AssistantMessage($inner) => $body,
            OrchestrationV2TurnItem::Reasoning($inner) => $body,
            OrchestrationV2TurnItem::ProposedPlan($inner) => $body,
            OrchestrationV2TurnItem::TodoList($inner) => $body,
            OrchestrationV2TurnItem::UserInputRequest($inner) => $body,
            OrchestrationV2TurnItem::FileChange($inner) => $body,
            OrchestrationV2TurnItem::CommandExecution($inner) => $body,
            OrchestrationV2TurnItem::FileSearch($inner) => $body,
            OrchestrationV2TurnItem::WebSearch($inner) => $body,
            OrchestrationV2TurnItem::ApprovalRequest($inner) => $body,
            OrchestrationV2TurnItem::Checkpoint($inner) => $body,
            OrchestrationV2TurnItem::RunInterruptRequest($inner) => $body,
            OrchestrationV2TurnItem::RunInterruptResult($inner) => $body,
            OrchestrationV2TurnItem::SystemNotice($inner) => $body,
            OrchestrationV2TurnItem::Error($inner) => $body,
            OrchestrationV2TurnItem::Compaction($inner) => $body,
            OrchestrationV2TurnItem::Handoff($inner) => $body,
            OrchestrationV2TurnItem::Fork($inner) => $body,
            OrchestrationV2TurnItem::ThreadCreated($inner) => $body,
            OrchestrationV2TurnItem::SecretRequest($inner) => $body,
            OrchestrationV2TurnItem::LinkRequest($inner) => $body,
            OrchestrationV2TurnItem::HandoffRequest($inner) => $body,
            OrchestrationV2TurnItem::Subagent($inner) => $body,
            OrchestrationV2TurnItem::DynamicTool($inner) => $body,
        }
    };
}

macro_rules! fields {
    ($($name:ident: $type:ty,)*) => {
        $(fn $name(&self) -> $type;)*
    };
}

pub trait TurnItemExt {
    fields! {
        item_id: &TurnItemId,
        item_thread_id: &ThreadId,
        item_run_id: Option<&RunId>,
        item_node_id: Option<&NodeId>,
        item_provider_thread_id: Option<&ProviderThreadId>,
        item_provider_turn_id: Option<&ProviderTurnId>,
        item_native_ref: Option<&OrchestrationV2ProviderRef>,
        item_ordinal: u64,
        item_status: &OrchestrationV2TurnItemStatus,
        item_title: Option<&str>,
        item_started_at: Option<DateTimeUtc>,
        item_updated_at: DateTimeUtc,
        item_type: &'static str,
    }

    /// Sets the status and `updatedAt`; a settled status also `completedAt`.
    fn settle(
        &mut self,
        status: OrchestrationV2TurnItemStatus,
        completed_at: Option<DateTimeUtc>,
        now: DateTimeUtc,
    );

    /// Sets the status and `updatedAt`, leaving `completedAt`.
    fn set_status(&mut self, status: OrchestrationV2TurnItemStatus, now: DateTimeUtc);
}

impl TurnItemExt for OrchestrationV2TurnItem {
    fn item_id(&self) -> &TurnItemId {
        each!(self, item => &item.id)
    }

    fn item_thread_id(&self) -> &ThreadId {
        each!(self, item => &item.thread_id)
    }

    fn item_run_id(&self) -> Option<&RunId> {
        each!(self, item => item.run_id.as_ref())
    }

    fn item_node_id(&self) -> Option<&NodeId> {
        each!(self, item => item.node_id.as_ref())
    }

    fn item_provider_thread_id(&self) -> Option<&ProviderThreadId> {
        each!(self, item => item.provider_thread_id.as_ref())
    }

    fn item_provider_turn_id(&self) -> Option<&ProviderTurnId> {
        each!(self, item => item.provider_turn_id.as_ref())
    }

    fn item_native_ref(&self) -> Option<&OrchestrationV2ProviderRef> {
        each!(self, item => item.native_item_ref.as_ref())
    }

    fn item_ordinal(&self) -> u64 {
        each!(self, item => item.ordinal)
    }

    fn item_status(&self) -> &OrchestrationV2TurnItemStatus {
        each!(self, item => &item.status)
    }

    fn item_title(&self) -> Option<&str> {
        each!(self, item => item.title.as_deref())
    }

    fn item_started_at(&self) -> Option<DateTimeUtc> {
        each!(self, item => item.started_at)
    }

    fn item_updated_at(&self) -> DateTimeUtc {
        each!(self, item => item.updated_at)
    }

    fn item_type(&self) -> &'static str {
        match self {
            Self::Notification(_) => "notification",
            Self::UserMessage(_) => "user_message",
            Self::AssistantMessage(_) => "assistant_message",
            Self::Reasoning(_) => "reasoning",
            Self::ProposedPlan(_) => "proposed_plan",
            Self::TodoList(_) => "todo_list",
            Self::UserInputRequest(_) => "user_input_request",
            Self::FileChange(_) => "file_change",
            Self::CommandExecution(_) => "command_execution",
            Self::FileSearch(_) => "file_search",
            Self::WebSearch(_) => "web_search",
            Self::ApprovalRequest(_) => "approval_request",
            Self::Checkpoint(_) => "checkpoint",
            Self::RunInterruptRequest(_) => "run_interrupt_request",
            Self::RunInterruptResult(_) => "run_interrupt_result",
            Self::SystemNotice(_) => "system_notice",
            Self::Error(_) => "error",
            Self::Compaction(_) => "compaction",
            Self::Handoff(_) => "handoff",
            Self::Fork(_) => "fork",
            Self::ThreadCreated(_) => "thread_created",
            Self::SecretRequest(_) => "secret_request",
            Self::LinkRequest(_) => "link_request",
            Self::HandoffRequest(_) => "handoff_request",
            Self::Subagent(_) => "subagent",
            Self::DynamicTool(_) => "dynamic_tool",
        }
    }

    fn settle(
        &mut self,
        status: OrchestrationV2TurnItemStatus,
        completed_at: Option<DateTimeUtc>,
        now: DateTimeUtc,
    ) {
        each!(self, item => {
            item.status = status;
            item.completed_at = completed_at;
            item.updated_at = now;
        });
    }

    fn set_status(&mut self, status: OrchestrationV2TurnItemStatus, now: DateTimeUtc) {
        each!(self, item => {
            item.status = status;
            item.updated_at = now;
        });
    }
}
