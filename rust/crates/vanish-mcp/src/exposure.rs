//! Which tools a program lists, and the search for the rest.
//!
//! A list costs tokens in every chat. Claude Code and Codex load tools on demand themselves and
//! get the whole list. Antigravity puts every listed tool into the prompt, so it lists five and
//! finds the others with `tool_search` and runs them with `tool_call`. A call is never refused
//! because the tool was not listed.

use serde_json::value::RawValue;
use serde_json::{Map, Value, json};

use crate::arguments::unknown_arguments;
use crate::catalog::{Audience, Catalog, Tool};
use crate::error::ToolError;

pub const TOOL_SEARCH: &str = "tool_search";
pub const TOOL_CALL: &str = "tool_call";

/// Codex reaches these without its own tool search, by a second registration of the server.
const DIRECT: [&str; 2] = ["vanish_thread_wait", "delegate_task"];
const PROXY: [&str; 5] = [
    "orchestrator_capabilities",
    "delegate_task",
    "task_status",
    TOOL_SEARCH,
    TOOL_CALL,
];

const MAX_RESULTS: usize = 10;
/// Antigravity cuts a tool result at around 10 KB; a cut schema is of no use.
const MAX_BYTES: usize = 8_000;
const CUT_DESCRIPTION: usize = 200;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Exposure {
    #[default]
    All,
    /// The header `x-vanish-direct-tools: 1`.
    Direct,
    /// The header `x-vanish-tool-exposure: deferred-proxy`.
    Proxy,
}

impl Exposure {
    fn lists(self, tool: &Tool) -> bool {
        match self {
            Self::All => tool.name != TOOL_SEARCH && tool.name != TOOL_CALL,
            Self::Direct => DIRECT.contains(&tool.name.as_str()),
            Self::Proxy => PROXY.contains(&tool.name.as_str()),
        }
    }
}

/// The tools of `tools/list`.
#[must_use]
pub fn list(catalog: &Catalog, exposure: Exposure, audience: Audience) -> Vec<&RawValue> {
    catalog
        .all()
        .iter()
        .filter(|tool| exposure.lists(tool) && tool.offered(audience))
        .map(|tool| &*tool.wire)
        .collect()
}

fn score(tool: &Tool, terms: &[String]) -> u32 {
    let description = tool.description.to_lowercase();
    terms
        .iter()
        .map(|term| {
            if *term == tool.name {
                100
            } else if tool.name.contains(term.as_str()) {
                3
            } else {
                u32::from(description.contains(term.as_str()))
            }
        })
        .sum()
}

/// `tool_search`: the best matches, with their schemas while they fit.
#[must_use]
pub fn search(catalog: &Catalog, audience: Audience, query: &str) -> Value {
    let query = query.to_lowercase();
    let mut terms: Vec<String> = query
        .split(|c: char| !(c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_'))
        .filter(|term| !term.is_empty())
        .map(str::to_owned)
        .collect();
    if terms
        .iter()
        .any(|term| matches!(term.as_str(), "remind" | "reminder" | "reminders"))
    {
        terms.push("schedule_task".to_owned());
    }
    let mut found: Vec<(u32, &Tool)> = catalog
        .all()
        .iter()
        .filter(|tool| tool.name != TOOL_SEARCH && tool.name != TOOL_CALL)
        .filter(|tool| tool.offered(audience))
        .map(|tool| (score(tool, &terms), tool))
        .filter(|(score, _)| *score > 0)
        .collect();
    found.sort_by_key(|(score, _)| std::cmp::Reverse(*score));
    let mut results: Vec<Value> = Vec::new();
    // `{"tools":[]}`, then every result and a comma between them.
    let mut bytes = r#"{"tools":[]}"#.len();
    for (_, tool) in found.into_iter().take(MAX_RESULTS) {
        let comma = usize::from(!results.is_empty());
        let compact = json!({"name": tool.name, "description": tool.description});
        let mut full = compact.clone();
        full["inputSchema"] = tool.input_schema.clone();
        let fitting = [full, compact].into_iter().find_map(|result| {
            let size = bytes + comma + result.to_string().len();
            (size <= MAX_BYTES).then_some((size, result))
        });
        let Some((size, result)) = fitting else {
            if results.is_empty() {
                let start: String = tool.description.chars().take(CUT_DESCRIPTION).collect();
                results.push(json!({
                    "name": tool.name,
                    "description": format!("{start} (Truncated: exceeds response budget.)"),
                }));
            }
            break;
        };
        bytes = size;
        results.push(result);
    }
    json!({ "tools": results })
}

/// What `tool_call` runs.
#[derive(Debug, PartialEq)]
pub struct Proxied {
    pub name: String,
    pub arguments: Map<String, Value>,
}

/// Reads the arguments of `tool_call`.
///
/// # Errors
/// When they name no tool that may be run this way.
pub fn proxied(catalog: &Catalog, mut arguments: Map<String, Value>) -> Result<Proxied, ToolError> {
    let unknown: Vec<&str> = arguments
        .keys()
        .map(String::as_str)
        // Antigravity wants this on every call, only to show it.
        .filter(|key| !matches!(*key, "name" | "arguments" | "toolSummary"))
        .collect();
    if !unknown.is_empty() {
        return Err(ToolError::Arguments(unknown_arguments(
            &unknown,
            "name, arguments",
        )));
    }
    let name = arguments
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim()
        .to_owned();
    if name.is_empty() {
        return Err(ToolError::Arguments("name is required.".to_owned()));
    }
    if name == TOOL_CALL || name == TOOL_SEARCH {
        return Err(ToolError::Arguments(format!(
            "Cannot invoke '{name}' via tool_call."
        )));
    }
    let mut inner = match arguments.shift_remove("arguments") {
        None => Map::new(),
        Some(Value::Object(inner)) => inner,
        Some(_) => {
            return Err(ToolError::Arguments(
                "arguments must be a JSON object.".to_owned(),
            ));
        }
    };
    let declared = catalog
        .get(&name)
        .and_then(Tool::properties)
        .is_some_and(|properties| properties.contains_key("toolSummary"));
    if !declared {
        // Models copy it into the arguments of the tool they run.
        inner.shift_remove("toolSummary");
    }
    Ok(Proxied {
        name,
        arguments: inner,
    })
}
