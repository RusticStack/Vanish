//! What a session offers: slash commands, skills, plugins, models and agents, as the SDK
//! reports them. The `claude` program is started without a prompt, so no model is asked.
//! Replaces the listing part of `ClaudeSkills.ts`.

use serde::Deserialize;
use serde_json::Value;

use crate::host::{Claude, HostError};
use crate::options::SessionOptions;
use crate::session::{Control, SessionError};

/// A slash command or skill.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Command {
    /// Without the leading slash.
    pub name: String,
    pub description: String,
    pub argument_hint: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Plugin {
    pub name: String,
    pub path: String,
    pub source: Option<String>,
    pub version: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct Catalog {
    /// Everything that can be sent as `/name`, skills included.
    pub commands: Vec<Command>,
    /// The enabled skills.
    pub skills: Vec<Command>,
    pub plugins: Vec<Plugin>,
    /// The SDK's `ModelInfo` list.
    pub models: Value,
    /// The SDK's `AgentInfo` list.
    pub agents: Value,
}

fn listed<T: for<'de> Deserialize<'de>>(value: &mut Value) -> Result<Vec<T>, SessionError> {
    if value.is_null() {
        return Ok(Vec::new());
    }
    serde_json::from_value(value.take())
        .map_err(|error| HostError::Sdk(format!("unreadable list: {error}")).into())
}

impl Claude {
    /// What a session with these options would offer. `options.start` should name a new
    /// session; nothing is said in it.
    ///
    /// # Errors
    ///
    /// When the worker or the CLI fails.
    pub async fn catalog(&self, options: SessionOptions) -> Result<Catalog, SessionError> {
        let mut session = self.open(options).await?;
        let mut init = session.control(Control::InitializationResult).await?;
        let mut skills = session.control(Control::ReloadSkills).await?;
        let mut plugins = session.control(Control::ReloadPlugins).await?;
        Ok(Catalog {
            commands: listed(&mut init["commands"])?,
            skills: listed(&mut skills["skills"])?,
            plugins: listed(&mut plugins["plugins"])?,
            models: init["models"].take(),
            agents: init["agents"].take(),
        })
    }
}
