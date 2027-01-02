//! How to open a session, and what the agent says about it.

use std::path::PathBuf;
use std::time::Duration;

use serde_json::{Value, json};

use crate::antigravity::{self, ASKS_FIRST, OwnMcpTools};
use crate::policy::RuntimePolicy;
use crate::process::Launch;

/// Who the client says it is. It must be this app's own name.
#[derive(Debug, Clone)]
pub struct ClientInfo {
    pub name: String,
    pub title: String,
    pub version: String,
}

impl Default for ClientInfo {
    fn default() -> Self {
        Self {
            name: "vanish".into(),
            title: "Vanish".into(),
            version: env!("CARGO_PKG_VERSION").into(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct SessionOptions {
    pub launch: Launch,
    pub cwd: PathBuf,
    pub client: ClientInfo,
    /// A vendor-managed CLI with its own ACP extensions.
    pub cli: Option<crate::Cli>,
    /// A chat can service terminal requests. A discovery probe cannot.
    pub client_terminal: bool,
    /// The session to continue instead of starting one.
    pub resume: Option<String>,
    /// The session to copy into a new one. Needs [`SessionInfo::can_fork`].
    pub fork: Option<String>,
    /// ACP `McpServer` objects, passed to the agent as they are.
    pub mcp_servers: Vec<Value>,
    pub own_mcp_tools: Option<OwnMcpTools>,
    pub system_prompt_append: Option<String>,
    pub policy: RuntimePolicy,
    /// Folders besides `cwd` the agent may read through the client, such as attachments.
    pub read_roots: Vec<PathBuf>,
    /// How long each request of the startup may take.
    pub startup: Duration,
}

impl SessionOptions {
    /// Defaults: a new session that asks before acting.
    #[must_use]
    pub fn new(launch: Launch, cwd: impl Into<PathBuf>) -> Self {
        let cwd = cwd.into();
        Self {
            launch,
            client: ClientInfo::default(),
            cli: None,
            client_terminal: false,
            resume: None,
            fork: None,
            mcp_servers: Vec::new(),
            own_mcp_tools: None,
            system_prompt_append: None,
            policy: RuntimePolicy {
                cwd: Some(cwd.clone()),
                ..RuntimePolicy::default()
            },
            read_roots: Vec::new(),
            startup: Duration::from_secs(90),
            cwd,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Model {
    pub id: String,
    pub name: String,
}

/// What the agent reported about itself and the session.
#[derive(Debug, Clone, Default)]
pub struct SessionInfo {
    pub session_id: String,
    /// The `initialize` response.
    pub agent: Value,
    /// `configOptions` of the session.
    pub config_options: Value,
    /// `modes` of the session.
    pub modes: Value,
    /// `availableCommands` of the session.
    pub commands: Value,
}

impl SessionInfo {
    /// The agent's release, when it names one.
    #[must_use]
    pub fn version(&self) -> Option<[u32; 3]> {
        antigravity::parse_version(self.agent["agentInfo"]["version"].as_str()?)
    }

    /// Whether the agent can copy a session: `agy` 1.5.23 and later.
    #[must_use]
    pub fn can_fork(&self) -> bool {
        !self.agent["agentCapabilities"]["sessionCapabilities"]["fork"].is_null()
    }

    /// Either way back into a conversation accepted by the ACP connection.
    #[must_use]
    pub fn can_resume(&self) -> bool {
        let capabilities = &self.agent["agentCapabilities"];
        capabilities["sessionCapabilities"]["resume"].is_object()
            || capabilities["loadSession"] == true
    }

    /// The option with this id, or else the first of this category.
    #[must_use]
    pub fn option(&self, id_or_category: &str) -> Option<&Value> {
        let options = self.config_options.as_array()?;
        options
            .iter()
            .find(|option| option["id"] == id_or_category)
            .or_else(|| {
                options
                    .iter()
                    .find(|option| option["category"] == id_or_category)
            })
    }

    /// The models the session lists, and nothing the agent did not report.
    #[must_use]
    pub fn models(&self) -> Vec<Model> {
        let Some(option) = self.option("model") else {
            return Vec::new();
        };
        let mut models = Vec::<Model>::new();
        for (value, name) in select_values(option) {
            if value.trim().is_empty() || models.iter().any(|model| model.id == value) {
                continue;
            }
            let name = if name.trim().is_empty() { value } else { name };
            models.push(Model {
                id: value.to_owned(),
                name: name.to_owned(),
            });
        }
        models
    }

    /// The model the session runs on.
    #[must_use]
    pub fn current_model(&self) -> Option<&str> {
        self.option("model")?["currentValue"].as_str()
    }

    /// The setting that chooses the mode, on agents that have it as an option.
    fn mode_option(&self) -> Option<&Value> {
        let options = self.config_options.as_array()?;
        options
            .iter()
            .find(|option| option["category"] == "mode" && option["type"] == "select")
    }

    /// The ids of the modes the session can be put in.
    #[must_use]
    pub fn mode_ids(&self) -> Vec<&str> {
        match self.mode_option() {
            Some(option) => select_values(option).map(|(value, _)| value).collect(),
            None => self.modes["availableModes"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|mode| mode["id"].as_str())
                .collect(),
        }
    }

    /// The id of the option that chooses the mode, when it is one, and the current mode.
    #[must_use]
    pub fn current_mode(&self) -> (Option<&str>, Option<&str>) {
        match self.mode_option() {
            Some(option) => (option["id"].as_str(), option["currentValue"].as_str()),
            None => (None, self.modes["currentModeId"].as_str()),
        }
    }

    /// Takes over the settings a `session/update` reports.
    pub fn apply(&mut self, update: &Value) {
        match update["sessionUpdate"].as_str() {
            Some("config_option_update") => {
                self.config_options = update["configOptions"].clone();
            }
            Some("available_commands_update") => {
                self.commands = update["availableCommands"].clone();
            }
            Some("current_mode_update") => {
                let mode = update["currentModeId"].clone();
                if let Some(option) = self
                    .config_options
                    .as_array_mut()
                    .into_iter()
                    .flatten()
                    .find(|option| option["category"] == "mode" && option["type"] == "select")
                {
                    option["currentValue"] = mode.clone();
                }
                if let Some(modes) = self.modes.as_object_mut() {
                    modes.insert("currentModeId".into(), mode);
                }
            }
            _ => {}
        }
    }

    /// The request that puts the session in the first of the `wanted` modes it has, or else in the
    /// one that asks first. `None` when it is already there.
    #[must_use]
    pub fn mode_request(&self, wanted: &[&str]) -> Option<(&'static str, Value)> {
        let available = self.mode_ids();
        let offered = |mode: &&str| available.contains(mode);
        let found = wanted.iter().copied().find(offered);
        let target = found.or_else(|| [ASKS_FIRST, "ask"].into_iter().find(offered))?;
        if found.is_none() {
            tracing::warn!(?wanted, ?available, target, "the agent has no such mode");
        }
        if self.current_mode().1 == Some(target) {
            return None;
        }
        Some(match self.mode_option() {
            Some(option) => (
                "session/set_config_option",
                json!({
                    "sessionId": self.session_id,
                    "configId": option["id"],
                    "value": target,
                }),
            ),
            None => (
                "session/set_mode",
                json!({"sessionId": self.session_id, "modeId": target}),
            ),
        })
    }
}

/// The `(value, name)` pairs of a select option, with groups flattened.
pub fn select_values(option: &Value) -> impl Iterator<Item = (&str, &str)> {
    option["options"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|entry| match entry["options"].as_array() {
            Some(group) => group.iter().collect(),
            None => vec![entry],
        })
        .filter_map(|entry| {
            let value = entry["value"].as_str()?;
            Some((value, entry["name"].as_str().unwrap_or_default()))
        })
}

#[cfg(test)]
mod tests {
    use super::SessionInfo;
    use serde_json::json;

    #[test]
    fn session_release_requires_an_advertised_way_back_in() {
        let supports = |capabilities| {
            SessionInfo {
                agent: json!({"agentCapabilities": capabilities}),
                ..Default::default()
            }
            .can_resume()
        };
        assert!(!supports(json!({})));
        assert!(!supports(
            json!({"loadSession": false, "sessionCapabilities": {"fork": {}}})
        ));
        assert!(supports(json!({"loadSession": true})));
        assert!(supports(json!({"sessionCapabilities": {"resume": {}}})));
    }
}
