//! Reads a call's arguments. Names the tool does not take are refused, because a dropped argument
//! makes a tool do something else than was asked. Below the first level more is allowed.

use serde::de::DeserializeOwned;
use serde_json::{Map, Value};

use crate::catalog::Tool;
use crate::error::ToolError;

const MAX_NAMED: usize = 5;
const MAX_NAME_CHARS: usize = 64;

#[must_use]
pub fn unknown_arguments(unknown: &[&str], accepted: &str) -> String {
    let named: Vec<String> = unknown
        .iter()
        .take(MAX_NAMED)
        .map(|name| Value::String(name.chars().take(MAX_NAME_CHARS).collect()).to_string())
        .collect();
    let more = match unknown.len() - named.len() {
        0 => String::new(),
        more => format!(" and {more} more"),
    };
    format!(
        "Unknown argument{} {}{more}. Accepted arguments: {accepted}.",
        if unknown.len() == 1 { "" } else { "s" },
        named.join(", "),
    )
}

/// Refuses names the tool does not take.
///
/// # Errors
/// Names the unknown ones.
pub fn check_names(tool: &Tool, arguments: &Map<String, Value>) -> Result<(), ToolError> {
    let properties = tool.properties();
    let unknown: Vec<&str> = arguments
        .keys()
        .map(String::as_str)
        .filter(|name| !properties.is_some_and(|all| all.contains_key(*name)))
        .collect();
    if unknown.is_empty() {
        return Ok(());
    }
    let accepted = properties
        .map(|all| all.keys().map(String::as_str).collect::<Vec<_>>().join(", "))
        .filter(|names| !names.is_empty())
        .unwrap_or_else(|| "none".to_owned());
    Err(ToolError::Arguments(unknown_arguments(&unknown, &accepted)))
}

/// The arguments as the type a tool works with. `null` stands for an argument that was left out,
/// except where the schema gives `null` a meaning.
///
/// # Errors
/// Says what does not fit.
pub fn decode<T: DeserializeOwned>(
    tool: &Tool,
    mut arguments: Map<String, Value>,
) -> Result<T, ToolError> {
    let properties = tool.properties();
    arguments.retain(|name, value| {
        !value.is_null()
            || properties
                .and_then(|all| all.get(name))
                .is_some_and(takes_null)
    });
    serde_json::from_value(Value::Object(arguments))
        .map_err(|error| ToolError::Arguments(error.to_string()))
}

fn takes_null(schema: &Value) -> bool {
    let is_null = |kind: &Value| kind == "null";
    match schema.get("type") {
        Some(Value::Array(kinds)) => kinds.iter().any(is_null),
        Some(kind) => is_null(kind),
        None => schema
            .get("anyOf")
            .and_then(Value::as_array)
            .is_some_and(|all| all.iter().any(takes_null)),
    }
}
