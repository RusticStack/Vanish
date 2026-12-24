//! What the user wrote before, to bring it back with the arrow keys.

use vanish_contracts::{
    OrchestrationV2Actor as Actor, OrchestrationV2LatestVisibleMessageSummaryRole as Role,
};

use super::links;
use crate::chat::ChatData;

/// The text the user sent `before` messages ago, 0 for the newest. Equal texts in a row count
/// once.
#[must_use]
pub fn written_before(data: &ChatData, before: usize) -> Option<String> {
    let mut texts: Vec<&str> = data
        .messages
        .values()
        .rev()
        .filter(|message| {
            message.role == Role::User
                && message.created_by == Actor::User
                && message.scheduled_task_id.is_none()
                && message.sender_thread_id.is_none()
                && message.notification.is_none()
                && message.delegated_completion.is_none()
                && !message.text.trim().is_empty()
        })
        .map(|message| message.text.trim())
        .collect();
    texts.dedup();
    let text = links::without_context_links(texts.get(before)?, Some("thread"));
    Some(text.trim().to_owned())
}
