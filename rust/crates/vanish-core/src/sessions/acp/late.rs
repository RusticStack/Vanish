//! What the agent does by itself after a turn ended: kept until a continuation run shows it.

use serde_json::Value;
use vanish_acp::{display_text, is_forwarded_child_call};

/// Most updates kept. A continuation run starts soon after the first word of a reply; only the
/// progress of a background command can go on before that.
const MAX_UPDATES: usize = 4_096;
/// Most questions kept.
pub(super) const MAX_REQUESTS: usize = 64;

/// A request of the agent that came without a turn.
pub(super) struct Request {
    pub rpc: Value,
    pub method: String,
    pub params: Value,
}

#[derive(Default)]
pub(super) struct Late {
    pub updates: Vec<Value>,
    pub requests: Vec<Request>,
    /// The core was asked for a run.
    pub requested: bool,
}

fn has_text(update: &Value) -> bool {
    display_text(&update["content"]).is_some_and(|text| !text.is_empty())
}

fn is_progress(update: &Value) -> bool {
    update["sessionUpdate"] == "tool_call_update"
        && matches!(update["status"].as_str(), None | Some("in_progress"))
}

impl Late {
    /// Keeps an update. True when it is a reason to start a run.
    pub(super) fn keep(&mut self, session_id: &str, update: &Value) -> bool {
        let belongs = match update["sessionUpdate"].as_str().unwrap_or_default() {
            "agent_message_chunk" | "agent_thought_chunk" => has_text(update),
            "tool_call" | "tool_call_update" => update["toolCallId"]
                .as_str()
                .is_some_and(|id| !is_forwarded_child_call(id, session_id)),
            "plan" | "plan_update" | "plan_removed" | "tool_call_content_chunk" => true,
            "compaction_update" | "compaction_summary_chunk" => true,
            // The end of a reply, which means nothing without one.
            "usage_update" => !self.updates.is_empty(),
            _ => false,
        };
        if !belongs {
            return false;
        }
        if self.updates.len() >= MAX_UPDATES {
            let oldest = self.updates.iter().position(is_progress).unwrap_or(0);
            self.updates.remove(oldest);
            tracing::warn!("dropped an old update that no run asked for");
        }
        self.updates.push(update.clone());
        match update["sessionUpdate"].as_str().unwrap_or_default() {
            "agent_message_chunk" => {
                display_text(&update["content"]).is_some_and(|text| !text.trim().is_empty())
            }
            "tool_call" | "tool_call_update" => {
                matches!(update["status"].as_str(), Some("completed" | "failed"))
            }
            _ => false,
        }
    }

    pub(super) fn is_empty(&self) -> bool {
        self.updates.is_empty() && self.requests.is_empty() && !self.requested
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_reply_or_a_finished_command_asks_for_a_run() {
        let mut late = Late::default();
        let usage = json!({"sessionUpdate": "usage_update", "used": 1});
        assert!(!late.keep("s", &usage));
        assert!(late.is_empty());
        let progress = json!({"sessionUpdate": "tool_call_update", "toolCallId": "c"});
        assert!(!late.keep("s", &progress));
        let done = json!({
            "sessionUpdate": "tool_call_update", "toolCallId": "c", "status": "completed",
        });
        assert!(late.keep("s", &done));
        let blank = json!({
            "sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": "\n"},
        });
        assert!(!late.keep("s", &blank));
        assert!(!late.keep("s", &usage));
        assert_eq!(late.updates.len(), 4);
    }
}
