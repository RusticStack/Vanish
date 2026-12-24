//! Reads a call's arguments. Names the tool does not take are refused, because a dropped argument
//! makes a tool do something else than was asked. Below the first level more is allowed.

use serde::de::DeserializeOwned;
use serde_json::{Map, Value};
use serde_path_to_error::Segment;

use crate::catalog::Tool;
use crate::error::ToolError;

/// Where `null` sets a value back, which the short schema does not say.
const RESETS: [(&str, &[&str]); 1] = [(
    "vanish_project_update",
    &[
        "defaultModelSelection",
        "projectIcon",
        "faviconPath",
        "defaultThreadEnvMode",
    ],
)];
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

fn invalid(tool: &Tool, why: &str) -> ToolError {
    ToolError::Arguments(format!(
        "Invalid parameters for tool '{}': {why}",
        tool.name
    ))
}

/// Checks the arguments against the tool's schema and leaves out every `null` that stands for an
/// argument that was not given.
///
/// # Errors
/// Says what does not fit and where.
pub fn check(
    tool: &Tool,
    mut arguments: Map<String, Value>,
) -> Result<Map<String, Value>, ToolError> {
    let properties = tool.properties();
    let unknown: Vec<&str> = arguments
        .keys()
        .map(String::as_str)
        .filter(|name| !properties.is_some_and(|all| all.contains_key(*name)))
        .collect();
    if !unknown.is_empty() {
        let accepted = properties
            .map(|all| {
                all.keys()
                    .map(String::as_str)
                    .collect::<Vec<_>>()
                    .join(", ")
            })
            .filter(|names| !names.is_empty())
            .unwrap_or_else(|| "none".to_owned());
        return Err(invalid(tool, &unknown_arguments(&unknown, &accepted)));
    }
    for (name, value) in &mut arguments {
        // Some models give an object as its JSON text.
        let object = properties
            .and_then(|all| all.get(name)?.get("type"))
            .is_some_and(|kind| kind == "object");
        if object
            && let Some(parsed) = value
                .as_str()
                .and_then(|text| serde_json::from_str::<Map<String, Value>>(text).ok())
        {
            *value = Value::Object(parsed);
        }
    }
    let resets: Vec<String> = RESETS
        .iter()
        .filter(|(name, _)| *name == tool.name)
        .flat_map(|(_, fields)| *fields)
        .filter(|field| arguments.get(**field).is_some_and(Value::is_null))
        .map(|field| (*field).to_owned())
        .collect();
    let mut value = Value::Object(arguments);
    let mut path = Vec::new();
    if let Err(why) = fit(&tool.input_schema, &mut value, &mut path) {
        let place: String = path.iter().rev().map(|step| format!("[{step}]")).collect();
        let why = if place.is_empty() {
            why
        } else {
            format!("{why}\n  at {place}")
        };
        return Err(invalid(tool, &why));
    }
    match value {
        Value::Object(mut arguments) => {
            arguments.extend(resets.into_iter().map(|field| (field, Value::Null)));
            Ok(arguments)
        }
        _ => Ok(Map::new()),
    }
}

/// The checked arguments as the type a tool works with.
///
/// # Errors
/// Says what does not fit.
pub fn decode<T: DeserializeOwned>(
    tool: &Tool,
    arguments: Map<String, Value>,
) -> Result<T, ToolError> {
    let read = serde_path_to_error::deserialize(Value::Object(arguments));
    read.map_err(|error| {
        let steps: String = error
            .path()
            .iter()
            .filter_map(|step| match step {
                Segment::Seq { index } => Some(format!("[{index}]")),
                Segment::Map { key } => Some(format!("[{}]", quoted(key))),
                Segment::Enum { .. } | Segment::Unknown => None,
            })
            .collect();
        let why = error.into_inner().to_string();
        let why = match why.strip_prefix("expected ") {
            Some("a URL") => "Expected an http(s) URL".to_owned(),
            Some(what) => match what.strip_prefix("a string matching ") {
                Some(pattern) => format!("Expected a string matching the RegExp {pattern}"),
                None => format!("Expected {what}"),
            },
            None => why,
        };
        if steps.is_empty() {
            invalid(tool, &why)
        } else {
            invalid(tool, &format!("{why}\n  at {steps}"))
        }
    })
}

fn takes_null(schema: &Value) -> bool {
    match schema.get("anyOf").and_then(Value::as_array) {
        Some(all) => all.iter().any(takes_null),
        None => schema.get("type").is_none_or(|kind| kind == "null"),
    }
}

/// `tools.json` uses few keywords; a test keeps it to those this function knows. On an error
/// `path` holds the way to the wrong value, innermost step first.
fn fit(schema: &Value, value: &mut Value, path: &mut Vec<String>) -> Result<(), String> {
    if let Some(all) = schema.get("anyOf").and_then(Value::as_array) {
        return any(all, value, path);
    }
    let kind = schema.get("type").and_then(Value::as_str);
    let fits = match kind {
        Some("string") => value.is_string(),
        Some("boolean") => value.is_boolean(),
        Some("number") => value.is_number(),
        Some("integer") => value.as_f64().is_some_and(|number| number.fract() == 0.0),
        Some("null") => value.is_null(),
        Some("array") => value.is_array(),
        Some("object") => value.is_object(),
        _ => true,
    };
    let names = schema.get("enum").and_then(Value::as_array);
    if !fits || names.is_some_and(|names| !names.contains(value)) {
        return Err(match (names, kind) {
            (Some(names), _) => {
                let names: Vec<String> = names.iter().map(Value::to_string).collect();
                format!("Expected {}", names.join(" | "))
            }
            (None, kind) => format!("Expected {}", kind.unwrap_or_default()),
        });
    }
    bounds(schema, value)?;
    match value {
        Value::Array(items) => {
            let Some(schema) = schema.get("items") else {
                return Ok(());
            };
            for (index, item) in items.iter_mut().enumerate() {
                fit(schema, item, path).inspect_err(|_| path.push(index.to_string()))?;
            }
        }
        Value::Object(fields) => {
            let properties = schema.get("properties").and_then(Value::as_object);
            let required = schema.get("required").and_then(Value::as_array);
            let needed =
                |name: &str| required.is_some_and(|names| names.iter().any(|one| one == name));
            fields.retain(|name, value| {
                !value.is_null()
                    || needed(name)
                    || properties
                        .and_then(|all| all.get(name))
                        .is_none_or(takes_null)
            });
            for name in required.into_iter().flatten().filter_map(Value::as_str) {
                if !fields.contains_key(name) {
                    path.push(quoted(name));
                    return Err("Missing key".to_owned());
                }
            }
            let rest = schema
                .get("additionalProperties")
                .filter(|rest| rest.is_object());
            for (name, field) in fields.iter_mut() {
                if let Some(schema) = properties.and_then(|all| all.get(name)).or(rest) {
                    fit(schema, field, path).inspect_err(|_| path.push(quoted(name)))?;
                }
            }
        }
        _ => {}
    }
    Ok(())
}

fn quoted(name: &str) -> String {
    Value::from(name).to_string()
}

/// The first form that fits. If none does, the error of the one that came furthest.
fn any(all: &[Value], value: &mut Value, path: &mut Vec<String>) -> Result<(), String> {
    let mut closest: Option<(String, Vec<String>)> = None;
    for schema in all {
        let mut tried = value.clone();
        let mut steps = Vec::new();
        match fit(schema, &mut tried, &mut steps) {
            Ok(()) => {
                *value = tried;
                return Ok(());
            }
            Err(why) => {
                if closest
                    .as_ref()
                    .is_none_or(|(_, best)| steps.len() > best.len())
                {
                    closest = Some((why, steps));
                }
            }
        }
    }
    let (why, steps) = closest.unwrap_or_default();
    path.extend(steps);
    Err(why)
}

fn bounds(schema: &Value, value: &Value) -> Result<(), String> {
    let limit = |name: &str| schema.get(name).and_then(Value::as_f64);
    let (size, low, high, what) = match value {
        Value::Number(number) => (
            number.as_f64().unwrap_or_default(),
            limit("minimum"),
            limit("maximum"),
            "a value",
        ),
        Value::String(text) => (
            // Lengths are counted as JavaScript does.
            count(text.encode_utf16().count()),
            limit("minLength"),
            limit("maxLength"),
            "a value with a length",
        ),
        Value::Array(items) => (
            count(items.len()),
            limit("minItems"),
            limit("maxItems"),
            "a value with a length",
        ),
        _ => return Ok(()),
    };
    let numeric = value.is_number();
    if let Some(low) = low.filter(|low| size < *low) {
        let relation = if numeric {
            "greater than or equal to"
        } else {
            "of at least"
        };
        return Err(format!("Expected {what} {relation} {low}"));
    }
    if let Some(high) = high.filter(|high| size > *high) {
        let relation = if numeric {
            "less than or equal to"
        } else {
            "of at most"
        };
        return Err(format!("Expected {what} {relation} {high}"));
    }
    Ok(())
}

fn count(length: usize) -> f64 {
    u32::try_from(length).map_or(f64::MAX, f64::from)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::catalog::Catalog;

    /// A keyword [`fit`] does not know would be told to the model and not be kept.
    #[test]
    fn knows_every_keyword_of_the_tools() {
        fn walk(schema: &Value, tool: &str) {
            for (key, value) in schema.as_object().unwrap() {
                match key.as_str() {
                    "type" => assert!(value.is_string(), "{tool}: {value}"),
                    "properties" => value
                        .as_object()
                        .unwrap()
                        .values()
                        .for_each(|one| walk(one, tool)),
                    "anyOf" => value
                        .as_array()
                        .unwrap()
                        .iter()
                        .for_each(|one| walk(one, tool)),
                    "items" => walk(value, tool),
                    "additionalProperties" => {
                        if value.is_object() {
                            walk(value, tool);
                        }
                    }
                    "description" | "enum" | "required" | "minimum" | "maximum" | "minLength"
                    | "maxLength" | "minItems" | "maxItems" => {}
                    other => panic!("{tool} uses {other}"),
                }
            }
        }
        for tool in Catalog::load().unwrap().all() {
            walk(&tool.input_schema, &tool.name);
        }
    }

    fn read(tool: &str, arguments: Value) -> Result<Value, String> {
        let catalog = Catalog::load().unwrap();
        let Value::Object(arguments) = arguments else {
            panic!("not an object");
        };
        check(catalog.get(tool).unwrap(), arguments)
            .map(Value::Object)
            .map_err(|error| error.to_string())
    }

    #[test]
    fn null_stands_for_an_argument_left_out_unless_it_means_something() {
        assert_eq!(
            read(
                "vanish_thread_read",
                json!({"threadId": "a", "limit": null})
            ),
            Ok(json!({"threadId": "a"}))
        );
        assert_eq!(
            read(
                "vanish_queue",
                json!({"action": "reorder", "beforeRunId": null})
            ),
            Ok(json!({"action": "reorder", "beforeRunId": null}))
        );
        assert_eq!(
            read(
                "delegate_task",
                json!({"task": "a", "target": {"model": null, "driverKind": "codex"}})
            ),
            Ok(json!({"task": "a", "target": {"driverKind": "codex"}}))
        );
    }

    #[test]
    fn null_sets_a_project_value_back() {
        let update = json!({"projectId": "a", "title": null, "projectIcon": null});
        assert_eq!(
            read("vanish_project_update", update),
            Ok(json!({"projectId": "a", "projectIcon": null}))
        );
    }

    #[test]
    fn says_where_an_argument_is_wrong() {
        assert_eq!(
            read(
                "create_threads",
                json!({"threads": [{"prompt": "a"}, {"prompt": 1}]})
            ),
            Err(
                "Invalid parameters for tool 'create_threads': Expected string\n  at \
                 [\"threads\"][1][\"prompt\"]"
                    .to_owned()
            )
        );
        assert_eq!(
            read("create_threads", json!({"threads": []})),
            Err(
                "Invalid parameters for tool 'create_threads': Expected a value with a length of \
                 at least 1\n  at [\"threads\"]"
                    .to_owned()
            )
        );
    }
}
