//! When to offer what the user might type next, for the providers that predict it.

use std::sync::LazyLock;

use regex::Regex;
use serde_json::Value;
use vanish_contracts::{
    OrchestrationV2AppThread, OrchestrationV2AppThreadLineageRelationshipToParent,
};

use crate::model::{TurnInput, TurnMessage};

#[allow(clippy::expect_used, reason = "constant patterns")]
static PULL_REQUEST_UPDATE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^Update on pull request #\d+(?: \(|[,:])").expect("constant pattern")
});
#[allow(clippy::expect_used, reason = "constant patterns")]
static ULTRATHINK: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^Ultrathink:\s*").expect("constant pattern"));

/// A thread another agent delegated: no one types in it.
pub(super) fn is_delegated(thread: &OrchestrationV2AppThread) -> bool {
    thread.lineage.relationship_to_parent
        == Some(OrchestrationV2AppThreadLineageRelationshipToParent::Subagent)
        || thread.delegated_from.is_some()
}

/// Whether a person sent this and might send more. Tasks inherit their author's identity.
pub(super) fn can_suggest(input: &TurnInput, steer: Option<&TurnMessage>) -> bool {
    let message = steer.unwrap_or(&input.message);
    let origin = serde_json::to_value(&message.origin).unwrap_or_default();
    let sent_fresh =
        steer.is_some() || (!input.resume && input.restart_continuation_of_run_id.is_none());
    sent_fresh
        && origin["createdBy"] == "user"
        && matches!(origin["creationSource"].as_str(), Some("web" | "mobile"))
        && origin.get("scheduledTaskId").is_none_or(Value::is_null)
        && !is_delegated(&input.app_thread)
        && !(message.attachments.is_empty() && message.text.trim().eq_ignore_ascii_case("/compact"))
}

/// The suggestion to offer, or `None` when it is not worth offering.
pub(super) fn offerable(
    input: &TurnInput,
    message: &TurnMessage,
    inline_context_length: usize,
    suggestion: &str,
) -> Option<String> {
    let text = suggestion.trim();
    // Delegated threads have no one typing, and a model asked to say nothing may send a dash.
    if !text.chars().any(char::is_alphanumeric)
        || is_delegated(&input.app_thread)
        || text.starts_with("Delegated task")
        || PULL_REQUEST_UPDATE.is_match(text)
    {
        return None;
    }
    // A model can echo the placeholder of an attachment-only prompt.
    let unprefixed = ULTRATHINK.replace(text, "").to_lowercase();
    if unprefixed.starts_with("[user attached one or more files without additional text") {
        return None;
    }
    let typed = message
        .text
        .get(inline_context_length..)
        .unwrap_or_default();
    if !message.attachments.is_empty() && typed.trim().to_lowercase() == text.to_lowercase() {
        return None;
    }
    Some(text.to_owned())
}
