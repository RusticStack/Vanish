//! Programs that own a single local profile and speak ACP over stdio.

/// The placeholder used when a CLI does not name its model until the first turn.
pub const CLI_DEFAULT: &str = "cli-default";

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum Cli {
    Devin,
    Grok,
}

impl Cli {
    #[must_use]
    pub fn from_driver(driver: &str) -> Option<Self> {
        match driver {
            "devin" => Some(Self::Devin),
            "grok" => Some(Self::Grok),
            _ => None,
        }
    }

    /// The program name is also the driver id. `grok-build` opens the editor.
    #[must_use]
    pub fn driver(self) -> &'static str {
        match self {
            Self::Devin => "devin",
            Self::Grok => "grok",
        }
    }

    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Devin => "Devin",
            Self::Grok => "Grok Build",
        }
    }

    #[must_use]
    pub fn arguments(self) -> &'static [&'static str] {
        match self {
            Self::Devin => &["acp", "--process-model", "in-process"],
            Self::Grok => &["--no-auto-update", "agent", "stdio"],
        }
    }

    /// A Devin plan exit offers several once-only approvals. One switches the
    /// entire session to bypass. A single approval must never pick that option.
    pub fn permission_options(self, params: &mut serde_json::Value) {
        let Some(options) = params
            .get_mut("options")
            .and_then(serde_json::Value::as_array_mut)
        else {
            return;
        };
        options.retain(|option| {
            let id = option["optionId"].as_str().map(str::trim);
            match self {
                Self::Devin => id != Some("plan_bypass"),
                // Only this grant is known to expire at the end of the session.
                Self::Grok => option["kind"] != "allow_always" || id == Some("allow-edits-session"),
            }
        });
    }

    /// Only commands that the agent identifies as skills belong in the picker.
    #[must_use]
    pub fn skill_name(self, command: &serde_json::Value) -> Option<&str> {
        let name = command["name"].as_str()?.trim();
        let meta = &command["_meta"];
        let skill = match self {
            Self::Devin => meta["cognition.ai/category"] == "Skills",
            Self::Grok => {
                meta["bareName"].is_string()
                    || (meta["scope"].is_string() && meta["path"].is_string())
            }
        };
        let name = name.strip_prefix('$').or_else(|| skill.then_some(name))?;
        (!name.is_empty()
            && name.len() <= 256
            && name
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-' | b':')))
        .then_some(name)
    }

    /// Keep adjacent replies separate and name tools that have only a generic title.
    pub fn normalize(self, update: &mut serde_json::Value) {
        if self != Self::Devin {
            return;
        }
        let kind = update["sessionUpdate"].as_str();
        let meta = &update["_meta"];
        let key = match kind {
            Some("agent_message_chunk" | "agent_thought_chunk") => {
                ("messageId", "cognition.ai/streamingMessageId")
            }
            Some("tool_call" | "tool_call_update")
                if matches!(update["title"].as_str(), None | Some("" | "Tool")) =>
            {
                ("title", "cognition.ai/inferenceToolName")
            }
            _ => return,
        };
        if let Some(value) = meta[key.1].as_str().filter(|value| !value.is_empty()) {
            update[key.0] = value.to_owned().into();
        }
    }

    #[must_use]
    pub fn sign_in(self) -> &'static str {
        match self {
            Self::Devin => {
                "Run devin auth login in a terminal on the computer running Vanish, then refresh Devin."
            }
            Self::Grok => {
                "Run grok login in a terminal on the computer running Vanish, then refresh Grok Build."
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::option_of_kind;
    use serde_json::json;

    #[test]
    fn devin_plan_exit_never_offers_bypass_as_a_one_time_approval() {
        let mut params = json!({"options":[
            {"optionId":"plan_bypass","kind":"allow_once"},
            {"optionId":"plan_exit","kind":"allow_once"},
            {"optionId":"no","kind":"reject_once"}
        ]});
        Cli::Devin.permission_options(&mut params);
        assert_eq!(
            option_of_kind(&params, "allow_once").and_then(|option| option["optionId"].as_str()),
            Some("plan_exit")
        );
        params["options"] = json!([{"optionId":" plan_bypass ","kind":"allow_once"}]);
        Cli::Devin.permission_options(&mut params);
        assert!(option_of_kind(&params, "allow_once").is_none());
    }

    #[test]
    fn grok_only_offers_the_session_edit_grant_with_its_actual_scope() {
        let mut params = json!({"options":[
            {"optionId":"permanent","kind":"allow_always"},
            {"optionId":"allow-edits-session","kind":"allow_always"},
            {"optionId":"one","kind":"allow_once"}
        ]});
        Cli::Grok.permission_options(&mut params);
        assert_eq!(
            option_of_kind(&params, "allow_always").unwrap()["optionId"],
            "allow-edits-session"
        );
        let choices = crate::approval_options(&params);
        assert!(
            choices
                .iter()
                .any(|button| button.label == "Allow all edits this session")
        );
    }

    #[test]
    fn grok_keeps_workflows_as_commands_and_uses_the_advertised_skill_name() {
        let skill = json!({"name":"plugin:review","_meta":{"bareName":"review","qualifiedName":"plugin:review"}});
        assert_eq!(Cli::Grok.skill_name(&skill), Some("plugin:review"));
        let flow = json!({"name":"review","_meta":{"workflowPath":"test","workflowSource":"user"}});
        assert_eq!(Cli::Grok.skill_name(&flow), None);
    }

    #[test]
    fn devin_groups_chunks_and_names_anonymous_tools_only() {
        let mut chunk = json!({"sessionUpdate":"agent_message_chunk","_meta":{"cognition.ai/streamingMessageId":"one"}});
        Cli::Devin.normalize(&mut chunk);
        assert_eq!(chunk["messageId"], "one");
        let mut tool = json!({"sessionUpdate":"tool_call","title":"Tool","_meta":{"cognition.ai/inferenceToolName":"Search"}});
        Cli::Devin.normalize(&mut tool);
        assert_eq!(tool["title"], "Search");
        tool["title"] = json!("Find uses");
        Cli::Devin.normalize(&mut tool);
        assert_eq!(tool["title"], "Find uses");
    }
}
