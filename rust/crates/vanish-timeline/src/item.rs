//! Fields every turn item has, whatever its kind.

use vanish_contracts::{
    DateTimeUtc, OrchestrationV2TurnItem as TurnItem,
    OrchestrationV2TurnItemNotificationDeferredWork as DeferredWork,
    OrchestrationV2TurnItemStatus as Status,
};

/// Runs `$body` with `$v` bound to the item's struct, whichever variant it is.
macro_rules! each {
    ($item:expr, $v:ident => $body:expr) => {
        match $item {
            TurnItem::Notification($v) => $body,
            TurnItem::UserMessage($v) => $body,
            TurnItem::AssistantMessage($v) => $body,
            TurnItem::Reasoning($v) => $body,
            TurnItem::ProposedPlan($v) => $body,
            TurnItem::TodoList($v) => $body,
            TurnItem::UserInputRequest($v) => $body,
            TurnItem::FileChange($v) => $body,
            TurnItem::CommandExecution($v) => $body,
            TurnItem::FileSearch($v) => $body,
            TurnItem::WebSearch($v) => $body,
            TurnItem::ApprovalRequest($v) => $body,
            TurnItem::Checkpoint($v) => $body,
            TurnItem::RunInterruptRequest($v) => $body,
            TurnItem::RunInterruptResult($v) => $body,
            TurnItem::SystemNotice($v) => $body,
            TurnItem::Error($v) => $body,
            TurnItem::Compaction($v) => $body,
            TurnItem::Handoff($v) => $body,
            TurnItem::Fork($v) => $body,
            TurnItem::ThreadCreated($v) => $body,
            TurnItem::SecretRequest($v) => $body,
            TurnItem::LinkRequest($v) => $body,
            TurnItem::HandoffRequest($v) => $body,
            TurnItem::Subagent($v) => $body,
            TurnItem::DynamicTool($v) => $body,
        }
    };
}

pub(crate) use each;

#[derive(Debug, Clone, Copy)]
pub(crate) struct Head<'a> {
    pub id: &'a str,
    pub run_id: Option<&'a str>,
    pub node_id: Option<&'a str>,
    pub provider_turn_id: Option<&'a str>,
    pub ordinal: u64,
    pub status: Status,
    pub title: Option<&'a str>,
    pub started_at: Option<DateTimeUtc>,
    pub completed_at: Option<DateTimeUtc>,
    pub updated_at: DateTimeUtc,
    pub non_execution: Option<&'a str>,
    pub deferred: Option<&'a DeferredWork>,
}

pub(crate) fn head(item: &TurnItem) -> Head<'_> {
    each!(item, v => Head {
        id: v.id.as_str(),
        run_id: v.run_id.as_ref().map(|id| id.as_str()),
        node_id: v.node_id.as_ref().map(|id| id.as_str()),
        provider_turn_id: v.provider_turn_id.as_ref().map(|id| id.as_str()),
        ordinal: v.ordinal,
        status: v.status,
        title: v.title.as_deref(),
        started_at: v.started_at,
        completed_at: v.completed_at,
        updated_at: v.updated_at,
        non_execution: v.tool_non_execution_kind.as_deref(),
        deferred: v.deferred_work.as_ref(),
    })
}

impl Head<'_> {
    pub(crate) fn created_at(&self) -> i64 {
        self.started_at.unwrap_or(self.updated_at).epoch_millis()
    }
}

/// Still pending, running or waiting.
pub(crate) const fn is_active(status: Status) -> bool {
    matches!(status, Status::Pending | Status::Running | Status::Waiting)
}
