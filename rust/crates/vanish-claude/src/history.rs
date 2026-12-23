//! Stored conversations, read and changed only through the SDK's own functions. Nothing here
//! knows the transcript format beyond the fields of `SessionMessage`.

use std::path::Path;

use serde_json::{Value, json};

use crate::account::Account;
use crate::host::{Claude, HostError};

/// What Claude Code sends to continue an interrupted turn.
pub const RESUME_PROMPT: &str = "Continue from where you left off.";

impl Claude {
    /// The SDK's functions read the account from their process's environment, and whole
    /// transcripts into memory, so each call gets a short-lived worker of its own.
    async fn history(
        &self,
        account: &Account,
        method: &str,
        args: Value,
    ) -> Result<Value, HostError> {
        self.with_environment(account.environment())
            .call_sdk(method, args)
            .await
    }

    /// Copies a conversation into a new one, up to and including `up_to`. Returns the SDK's
    /// `{ sessionId }`.
    ///
    /// # Errors
    ///
    /// When the worker or the SDK fails.
    pub async fn fork_session(
        &self,
        account: &Account,
        session_id: &str,
        cwd: &Path,
        up_to: Option<&str>,
        title: Option<&str>,
    ) -> Result<Value, HostError> {
        let mut options = json!({ "dir": cwd });
        if let Some(up_to) = up_to {
            options["upToMessageId"] = json!(up_to);
        }
        if let Some(title) = title {
            options["title"] = json!(title);
        }
        self.history(account, "forkSession", json!([session_id, options]))
            .await
    }

    /// The conversation's messages as the SDK's `getSessionMessages` returns them.
    ///
    /// # Errors
    ///
    /// When the worker or the SDK fails.
    pub async fn session_messages(
        &self,
        account: &Account,
        session_id: &str,
        cwd: &Path,
    ) -> Result<Value, HostError> {
        let options = json!({ "dir": cwd, "includeSystemMessages": true });
        self.history(account, "getSessionMessages", json!([session_id, options]))
            .await
    }

    /// A subagent's messages.
    ///
    /// # Errors
    ///
    /// When the worker or the SDK fails.
    pub async fn subagent_messages(
        &self,
        account: &Account,
        session_id: &str,
        agent_id: &str,
        cwd: &Path,
    ) -> Result<Value, HostError> {
        self.history(
            account,
            "getSubagentMessages",
            json!([session_id, agent_id, { "dir": cwd }]),
        )
        .await
    }

    /// The call that first launched a subagent, from the first message stored for it.
    pub(crate) async fn subagent_launch(
        &self,
        account: &Account,
        session_id: &str,
        agent_id: &str,
        cwd: Option<&Path>,
    ) -> Option<String> {
        let mut options = json!({ "limit": 1 });
        if let Some(cwd) = cwd {
            options["dir"] = json!(cwd);
        }
        let messages = self
            .history(
                account,
                "getSubagentMessages",
                json!([session_id, agent_id, options]),
            )
            .await
            .inspect_err(|error| tracing::warn!(%error, "could not look up a resumed subagent"))
            .ok()?;
        messages[0]["parent_tool_use_id"]
            .as_str()
            .map(str::to_owned)
    }

    /// Sets the conversation's title.
    ///
    /// # Errors
    ///
    /// When the worker or the SDK fails.
    pub async fn rename_session(
        &self,
        account: &Account,
        session_id: &str,
        title: &str,
        cwd: &Path,
    ) -> Result<(), HostError> {
        self.history(
            account,
            "renameSession",
            json!([session_id, title, { "dir": cwd }]),
        )
        .await
        .map(drop)
    }
}

fn blocks(message: &Value) -> Vec<&Value> {
    message["message"]["content"]
        .as_array()
        .into_iter()
        .flatten()
        .collect()
}

/// Where to resume a conversation that ends on an interrupt, so the CLI does not answer the
/// interrupt rows. `None` resumes at its end. Takes `session_messages`.
#[must_use]
pub fn resume_session_at(messages: &[Value]) -> Option<String> {
    const STOPPED: &str = "[Request interrupted by user]";
    const STOPPED_IN_TOOL: &str = "[Request interrupted by user for tool use]";
    let mut end = messages.len();
    let mut in_tool = false;
    while let Some(message) = end.checked_sub(1).map(|i| &messages[i]) {
        let content = &message["message"]["content"];
        let blocks = blocks(message);
        let is_text = |b: &&Value| {
            b["type"] == "text" && (b["text"] == STOPPED || b["text"] == STOPPED_IN_TOOL)
        };
        let plain = content == STOPPED || content == STOPPED_IN_TOOL;
        if message["type"] != "user" || (blocks.is_empty() && !plain) {
            break;
        }
        if plain || blocks.iter().all(is_text) {
            in_tool |=
                content == STOPPED_IN_TOOL || blocks.iter().any(|b| b["text"] == STOPPED_IN_TOOL);
            end -= 1;
            continue;
        }
        let rejected = |b: &&Value| {
            b["type"] == "tool_result"
                && b["is_error"] == true
                && b["content"].as_str().is_some_and(|c| {
                    c.starts_with("The user doesn't want to proceed with this tool use.")
                })
        };
        if in_tool && blocks.iter().all(rejected) {
            end -= 1;
            continue;
        }
        break;
    }
    if end == messages.len() {
        return None;
    }
    // A steer taken mid-turn is stored only as a queued command, which cannot be resumed at.
    while end > 0 && messages[end - 1]["isQueuedCommand"] == true {
        end -= 1;
    }
    messages.get(end.checked_sub(1)?)?["uuid"]
        .as_str()
        .map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn resumes_before_the_rows_an_interrupt_left() {
        let user = |uuid: &str, block: Value| json!({ "type": "user", "uuid": uuid, "message": { "content": [block] } });
        let messages = [
            json!({ "type": "assistant", "uuid": "a", "message": { "content": [] } }),
            user(
                "r",
                json!({ "type": "tool_result", "is_error": true, "content": "The user doesn't want to proceed with this tool use. x" }),
            ),
            user(
                "i",
                json!({ "type": "text", "text": "[Request interrupted by user for tool use]" }),
            ),
        ];
        assert_eq!(resume_session_at(&messages).as_deref(), Some("a"));
        assert_eq!(resume_session_at(&messages[..1]), None);
    }
}
