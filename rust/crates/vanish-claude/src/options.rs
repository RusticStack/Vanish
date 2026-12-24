//! The SDK options of a session. The worker passes them to `query()` unchanged.

use std::path::PathBuf;
use std::time::Duration;

use serde_json::{Map, Value, json};

use crate::account::Account;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PermissionMode {
    #[default]
    Default,
    AcceptEdits,
    BypassPermissions,
    Plan,
    DontAsk,
    Auto,
}

impl PermissionMode {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::AcceptEdits => "acceptEdits",
            Self::BypassPermissions => "bypassPermissions",
            Self::Plan => "plan",
            Self::DontAsk => "dontAsk",
            Self::Auto => "auto",
        }
    }
}

/// Which conversation a session continues.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionStart {
    New {
        id: String,
    },
    /// `at` cuts the history after that message.
    Resume {
        id: String,
        at: Option<String>,
    },
    /// Continues the conversation under a new id, leaving the original as it is.
    Fork {
        from: String,
        id: String,
    },
    /// The latest conversation of the working directory.
    Continue,
}

#[derive(Debug, Clone)]
pub struct SessionOptions {
    pub account: Account,
    /// The user's installed `claude`; see [`crate::executable::resolve`].
    pub executable: PathBuf,
    /// Come before all others, for an `executable` that starts the program of its last argument.
    pub executable_args: Vec<String>,
    pub cwd: Option<PathBuf>,
    pub model: String,
    pub start: SessionStart,
    pub effort: Option<String>,
    pub permission_mode: PermissionMode,
    pub title: Option<String>,
    /// Predict the user's next message after each turn.
    pub prompt_suggestions: bool,
    /// Appended to Claude Code's own system prompt.
    pub append_system_prompt: Option<String>,
    pub additional_directories: Vec<PathBuf>,
    /// `None` offers Claude Code's full tool set.
    pub tools: Option<Vec<String>>,
    pub allowed_tools: Vec<String>,
    pub disallowed_tools: Vec<String>,
    /// MCP server configurations by name.
    pub mcp_servers: Map<String, Value>,
    /// Servers the caller implements itself; their messages arrive as `Event::Mcp`.
    pub sdk_mcp_servers: Vec<String>,
    /// Flag-level settings.
    pub settings: Map<String, Value>,
    pub plugins: Vec<PathBuf>,
    pub extra_args: Vec<(String, Option<String>)>,
    /// Hook events to receive as `Event::Ask`, such as `Stop`.
    pub hooks: Vec<String>,
    pub elicitation: bool,
    /// Dialog kinds the caller can show, such as `resume_return`.
    pub dialog_kinds: Vec<String>,
    /// The model the plan's scoped weekly limit is for, if a usage report has named it.
    /// Limit notices use it; `Control::Usage` updates it.
    pub overage_model: Option<String>,
    /// How long a sent request may stay silent before the turn fails and the session closes.
    pub unanswered_timeout: Duration,
    /// How long a program may say nothing at all after its first prompt before it is given up.
    pub start_timeout: Duration,
    /// Further variables for the `claude` process, such as `CLAUDE_CODE_RESUME_INTERRUPTED_TURN`.
    pub env: Vec<(String, String)>,
}

impl SessionOptions {
    #[must_use]
    pub fn new(
        account: Account,
        executable: PathBuf,
        model: impl Into<String>,
        start: SessionStart,
    ) -> Self {
        Self {
            account,
            executable,
            executable_args: Vec::new(),
            model: model.into(),
            start,
            cwd: None,
            effort: None,
            permission_mode: PermissionMode::Default,
            title: None,
            prompt_suggestions: false,
            append_system_prompt: None,
            additional_directories: Vec::new(),
            tools: None,
            allowed_tools: Vec::new(),
            disallowed_tools: Vec::new(),
            mcp_servers: Map::new(),
            sdk_mcp_servers: Vec::new(),
            settings: Map::new(),
            plugins: Vec::new(),
            extra_args: Vec::new(),
            hooks: Vec::new(),
            elicitation: false,
            dialog_kinds: Vec::new(),
            env: Vec::new(),
            overage_model: None,
            unanswered_timeout: Duration::from_secs(10 * 60),
            start_timeout: Duration::from_secs(5 * 60),
        }
    }

    pub(crate) fn to_sdk(&self) -> Value {
        let mut settings = self.settings.clone();
        let mut options = Map::new();
        let mut set = |key: &str, value: Value| {
            options.insert(key.to_owned(), value);
        };
        set("pathToClaudeCodeExecutable", json!(self.executable));
        if !self.executable_args.is_empty() {
            set("executableArgs", json!(self.executable_args));
        }
        let mut env = self.account.environment();
        env.extend(self.env.iter().cloned());
        set("env", json!(env));
        set("model", json!(self.model));
        set("permissionMode", json!(self.permission_mode.as_str()));
        if self.permission_mode == PermissionMode::BypassPermissions {
            set("allowDangerouslySkipPermissions", json!(true));
        }
        set(
            "tools",
            self.tools.as_ref().map_or_else(
                || json!({ "type": "preset", "preset": "claude_code" }),
                |t| json!(t),
            ),
        );
        set("includePartialMessages", json!(true));
        set("promptSuggestions", json!(self.prompt_suggestions));
        // Keeps server headers and plugin paths off the command line.
        set("mcpServersDelivery", json!("initialize"));
        set("pluginDelivery", json!("initialize"));
        if settings.get("alwaysThinkingEnabled") != Some(&Value::Bool(false)) {
            set(
                "thinking",
                json!({ "type": "adaptive", "display": "summarized" }),
            );
            settings.insert("showThinkingSummaries".to_owned(), json!(true));
        }
        if !settings.is_empty() {
            set("settings", Value::Object(settings));
        }
        let mut prompt = json!({ "type": "preset", "preset": "claude_code" });
        if let Some(append) = &self.append_system_prompt {
            prompt["append"] = json!(append);
        }
        set("systemPrompt", prompt);
        match &self.start {
            SessionStart::New { id } => set("sessionId", json!(id)),
            SessionStart::Resume { id, at } => {
                set("resume", json!(id));
                if let Some(at) = at {
                    set("resumeSessionAt", json!(at));
                }
            }
            SessionStart::Fork { from, id } => {
                set("resume", json!(from));
                set("forkSession", json!(true));
                set("sessionId", json!(id));
            }
            SessionStart::Continue => set("continue", json!(true)),
        }
        if let Some(cwd) = &self.cwd {
            set("cwd", json!(cwd));
        }
        if let Some(effort) = &self.effort {
            set("effort", json!(effort));
        }
        if let Some(title) = &self.title {
            set("title", json!(title));
        }
        for (key, list) in [
            ("allowedTools", &self.allowed_tools),
            ("disallowedTools", &self.disallowed_tools),
        ] {
            if !list.is_empty() {
                set(key, json!(list));
            }
        }
        if !self.additional_directories.is_empty() {
            set("additionalDirectories", json!(self.additional_directories));
        }
        if !self.mcp_servers.is_empty() {
            set("mcpServers", Value::Object(self.mcp_servers.clone()));
        }
        if !self.plugins.is_empty() {
            let plugins: Vec<Value> = self
                .plugins
                .iter()
                .map(|p| json!({ "type": "local", "path": p }))
                .collect();
            set("plugins", Value::Array(plugins));
        }
        if !self.extra_args.is_empty() {
            let args: Map<String, Value> = self
                .extra_args
                .iter()
                .map(|(k, v)| (k.clone(), json!(v)))
                .collect();
            set("extraArgs", Value::Object(args));
        }
        if !self.dialog_kinds.is_empty() {
            set("supportedDialogKinds", json!(self.dialog_kinds));
        }
        Value::Object(options)
    }
}
