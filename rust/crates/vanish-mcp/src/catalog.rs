//! The tools and their texts. `tools.json` is what a model reads: names, descriptions and
//! argument schemas, one tool per line. Changing it changes how agents behave.

use serde::Deserialize;
use serde_json::value::RawValue;
use serde_json::{Map, Value};

const TOOLS: &str = include_str!("tools.json");

/// What must hold for a tool to be listed. A call is refused for it only without a chat.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum When {
    /// The program keeps the turn open for work in the background (Claude Code).
    BackgroundWait,
    /// The chat is not a subagent.
    NotSubagent,
    /// The setting `threadGroupsEnabled`.
    ThreadGroups,
    /// The setting `workflowsEnabled`.
    Workflows,
    /// The tool acts for the chat that calls it, which a program from outside does not have.
    Chat,
    /// The browser agents share with the user, where there is one and the setting
    /// `enableAgentBrowserAccess` lets them. Such a tool is refused without it.
    Browser,
    /// Android devices, where the settings `enableDeviceSupport` and `enableAgentDeviceAccess` let
    /// agents use them. Such a tool is refused without them.
    Devices,
}

/// What of the caller and the settings [`When`] asks about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Audience {
    pub chat: bool,
    pub background_wait: bool,
    pub subagent: bool,
    pub thread_groups: bool,
    pub workflows: bool,
    pub browser: bool,
    pub devices: bool,
}

impl When {
    fn holds(self, audience: Audience) -> bool {
        match self {
            Self::BackgroundWait => audience.background_wait,
            Self::NotSubagent => !audience.subagent,
            Self::ThreadGroups => audience.thread_groups,
            Self::Workflows => audience.workflows,
            Self::Chat => audience.chat,
            Self::Browser => audience.browser,
            Self::Devices => audience.devices,
        }
    }
}

#[derive(Debug)]
pub struct Tool {
    pub name: String,
    pub description: String,
    pub input_schema: Value,
    pub when: Option<When>,
    /// It changes nothing.
    pub read_only: bool,
    /// The tool as `tools/list` gives it.
    pub wire: Box<RawValue>,
}

impl Tool {
    #[must_use]
    pub fn offered(&self, audience: Audience) -> bool {
        self.when.is_none_or(|when| when.holds(audience))
    }

    /// Whether the tool is about the calling chat and can do nothing without one.
    #[must_use]
    pub fn needs_chat(&self) -> bool {
        matches!(
            self.when,
            Some(When::Chat | When::BackgroundWait | When::Browser | When::Devices)
        )
    }

    /// The arguments the tool takes.
    #[must_use]
    pub fn properties(&self) -> Option<&Map<String, Value>> {
        self.input_schema.get("properties")?.as_object()
    }
}

#[derive(Debug)]
pub struct Catalog {
    tools: Vec<Tool>,
}

impl Catalog {
    /// # Errors
    /// When `tools.json` is not what this module expects. A test loads it.
    pub fn load() -> Result<Self, serde_json::Error> {
        let rows: Vec<Map<String, Value>> = serde_json::from_str(TOOLS)?;
        let tools = rows
            .into_iter()
            .map(|mut row| {
                let when = row
                    .shift_remove("when")
                    .map(serde_json::from_value)
                    .transpose()?;
                let text = |name: &str| {
                    row.get(name)
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_owned()
                };
                Ok(Tool {
                    name: text("name"),
                    description: text("description"),
                    input_schema: row.get("inputSchema").cloned().unwrap_or_default(),
                    when,
                    read_only: row
                        .get("annotations")
                        .and_then(|hints| hints.get("readOnlyHint"))
                        .is_some_and(|hint| *hint == true),
                    wire: serde_json::value::to_raw_value(&row)?,
                })
            })
            .collect::<Result<_, serde_json::Error>>()?;
        Ok(Self { tools })
    }

    #[must_use]
    pub fn all(&self) -> &[Tool] {
        &self.tools
    }

    #[must_use]
    pub fn get(&self, name: &str) -> Option<&Tool> {
        self.tools.iter().find(|tool| tool.name == name)
    }
}
