//! Fields every turn item has, whatever its kind.

use vanish_contracts::{
    DateTimeUtc, OrchestrationV2ThreadProjectionTurnItemsItem as ProjectionItem,
    OrchestrationV2TurnItem as TurnItem, ThreadId,
};

/// Binds the struct inside any turn item kind.
macro_rules! any_item {
    ($item:expr, $inner:ident => $body:expr) => {{
        use vanish_contracts::OrchestrationV2TurnItem as Item;
        match $item {
            Item::Notification($inner) => $body,
            Item::UserMessage($inner) => $body,
            Item::AssistantMessage($inner) => $body,
            Item::Reasoning($inner) => $body,
            Item::ProposedPlan($inner) => $body,
            Item::TodoList($inner) => $body,
            Item::UserInputRequest($inner) => $body,
            Item::FileChange($inner) => $body,
            Item::CommandExecution($inner) => $body,
            Item::FileSearch($inner) => $body,
            Item::WebSearch($inner) => $body,
            Item::ApprovalRequest($inner) => $body,
            Item::Checkpoint($inner) => $body,
            Item::RunInterruptRequest($inner) => $body,
            Item::RunInterruptResult($inner) => $body,
            Item::SystemNotice($inner) => $body,
            Item::Error($inner) => $body,
            Item::Compaction($inner) => $body,
            Item::Handoff($inner) => $body,
            Item::Fork($inner) => $body,
            Item::ThreadCreated($inner) => $body,
            Item::SecretRequest($inner) => $body,
            Item::LinkRequest($inner) => $body,
            Item::HandoffRequest($inner) => $body,
            Item::Subagent($inner) => $body,
            Item::DynamicTool($inner) => $body,
        }
    }};
}
pub(crate) use any_item;

pub(crate) fn thread_id(item: &TurnItem) -> &ThreadId {
    any_item!(item, i => &i.thread_id)
}

pub(crate) fn updated_at(item: &TurnItem) -> DateTimeUtc {
    any_item!(item, i => i.updated_at)
}

/// When the item's work began, or its last change when it never said.
pub(crate) fn began_at(item: &TurnItem) -> DateTimeUtc {
    any_item!(item, i => i.started_at.unwrap_or(i.updated_at))
}

/// The item itself, from a thread projection's list.
pub(crate) fn from_projection(item: ProjectionItem) -> TurnItem {
    macro_rules! same {
        ($($kind:ident)+) => {
            match item {
                $(ProjectionItem::$kind(inner) => TurnItem::$kind(inner),)+
            }
        };
    }
    same!(Notification UserMessage AssistantMessage Reasoning ProposedPlan TodoList
        UserInputRequest FileChange CommandExecution FileSearch WebSearch ApprovalRequest Checkpoint
        RunInterruptRequest RunInterruptResult SystemNotice Error Compaction Handoff Fork
        ThreadCreated SecretRequest LinkRequest HandoffRequest Subagent DynamicTool)
}

/// The same item as a thread projection lists it.
pub(crate) fn into_projection(item: TurnItem) -> ProjectionItem {
    macro_rules! same {
        ($($kind:ident)+) => {
            match item {
                $(TurnItem::$kind(inner) => ProjectionItem::$kind(inner),)+
            }
        };
    }
    same!(Notification UserMessage AssistantMessage Reasoning ProposedPlan TodoList
        UserInputRequest FileChange CommandExecution FileSearch WebSearch ApprovalRequest Checkpoint
        RunInterruptRequest RunInterruptResult SystemNotice Error Compaction Handoff Fork
        ThreadCreated SecretRequest LinkRequest HandoffRequest Subagent DynamicTool)
}
