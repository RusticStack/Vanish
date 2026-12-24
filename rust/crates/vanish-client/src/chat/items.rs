//! The fields every kind of turn item shares.

use vanish_contracts as contracts;
use vanish_contracts::{
    DateTimeUtc, OrchestrationV2ThreadProjectionTurnItemsItem as Projected,
    OrchestrationV2TurnItemStatus as Status,
};

pub type TurnItem = contracts::OrchestrationV2TurnItem;

macro_rules! each_kind {
    ($item:expr, $value:ident => $body:expr) => {
        match $item {
            TurnItem::Notification($value) => $body,
            TurnItem::UserMessage($value) => $body,
            TurnItem::AssistantMessage($value) => $body,
            TurnItem::Reasoning($value) => $body,
            TurnItem::ProposedPlan($value) => $body,
            TurnItem::TodoList($value) => $body,
            TurnItem::UserInputRequest($value) => $body,
            TurnItem::FileChange($value) => $body,
            TurnItem::CommandExecution($value) => $body,
            TurnItem::FileSearch($value) => $body,
            TurnItem::WebSearch($value) => $body,
            TurnItem::ApprovalRequest($value) => $body,
            TurnItem::Checkpoint($value) => $body,
            TurnItem::RunInterruptRequest($value) => $body,
            TurnItem::RunInterruptResult($value) => $body,
            TurnItem::SystemNotice($value) => $body,
            TurnItem::Error($value) => $body,
            TurnItem::Compaction($value) => $body,
            TurnItem::Handoff($value) => $body,
            TurnItem::Fork($value) => $body,
            TurnItem::ThreadCreated($value) => $body,
            TurnItem::SecretRequest($value) => $body,
            TurnItem::LinkRequest($value) => $body,
            TurnItem::HandoffRequest($value) => $body,
            TurnItem::Subagent($value) => $body,
            TurnItem::DynamicTool($value) => $body,
        }
    };
}
pub(crate) use each_kind;

/// The fields every kind of turn item shares.
pub trait TurnItemExt {
    fn id(&self) -> &str;
    fn thread_id(&self) -> &str;
    fn run_id(&self) -> Option<&str>;
    fn node_id(&self) -> Option<&str>;
    fn provider_turn_id(&self) -> Option<&str>;
    fn ordinal(&self) -> u64;
    fn status(&self) -> Status;
    fn updated_at(&self) -> DateTimeUtc;
}

impl TurnItemExt for TurnItem {
    fn id(&self) -> &str {
        each_kind!(self, item => item.id.as_str())
    }
    fn thread_id(&self) -> &str {
        each_kind!(self, item => item.thread_id.as_str())
    }
    fn run_id(&self) -> Option<&str> {
        each_kind!(self, item => item.run_id.as_ref().map(|id| id.as_str()))
    }
    fn node_id(&self) -> Option<&str> {
        each_kind!(self, item => item.node_id.as_ref().map(|id| id.as_str()))
    }
    fn provider_turn_id(&self) -> Option<&str> {
        each_kind!(self, item => item.provider_turn_id.as_ref().map(|id| id.as_str()))
    }
    fn ordinal(&self) -> u64 {
        each_kind!(self, item => item.ordinal)
    }
    fn status(&self) -> Status {
        each_kind!(self, item => item.status)
    }
    fn updated_at(&self) -> DateTimeUtc {
        each_kind!(self, item => item.updated_at)
    }
}

/// The projection's own enum has the same variants as the event's.
pub(crate) fn from_projected(item: Projected) -> TurnItem {
    macro_rules! same {
        ($($kind:ident)*) => {
            match item {
                $(Projected::$kind(value) => TurnItem::$kind(value),)*
            }
        };
    }
    same!(Notification UserMessage AssistantMessage Reasoning ProposedPlan TodoList
        UserInputRequest FileChange CommandExecution FileSearch WebSearch ApprovalRequest
        Checkpoint RunInterruptRequest RunInterruptResult SystemNotice Error Compaction Handoff
        Fork ThreadCreated SecretRequest LinkRequest HandoffRequest Subagent DynamicTool)
}

pub(crate) fn to_projected(item: TurnItem) -> Projected {
    macro_rules! same {
        ($($kind:ident)*) => {
            match item {
                $(TurnItem::$kind(value) => Projected::$kind(value),)*
            }
        };
    }
    same!(Notification UserMessage AssistantMessage Reasoning ProposedPlan TodoList
        UserInputRequest FileChange CommandExecution FileSearch WebSearch ApprovalRequest
        Checkpoint RunInterruptRequest RunInterruptResult SystemNotice Error Compaction Handoff
        Fork ThreadCreated SecretRequest LinkRequest HandoffRequest Subagent DynamicTool)
}
