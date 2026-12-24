//! What a raw tool call did: its action, search terms, paths and titles
//! (`shared/toolActivity`).

use serde_json::Value;
use vanish_contracts::OrchestrationV2TurnItemFileChange as FileChange;

use crate::text::{trimmed, wire};

pub(crate) fn input_str<'a>(input: &'a Value, key: &str) -> Option<&'a str> {
    input.get(key).and_then(Value::as_str).and_then(trimmed)
}

/// `create`, `edit`, `move` or `delete`, when the item is one kind of change.
pub(crate) fn file_change_operation(item: &FileChange) -> Option<String> {
    let changes = item.changes.as_deref().unwrap_or_default();
    if changes.is_empty() {
        return item
            .operation
            .as_ref()
            .map(|operation| wire(operation).into());
    }
    let [change] = changes else { return None };
    let operation = wire(&change.operation);
    Some(
        match operation.as_str() {
            "add" | "added" | "create" => "create",
            "modify" | "modified" | "update" | "edit" => {
                let moved = change
                    .old_path
                    .as_deref()
                    .is_some_and(|old| !old.is_empty() && old != change.path);
                if moved { "move" } else { "edit" }
            }
            "delete" | "deleted" => "delete",
            "move" => "move",
            _ => return None,
        }
        .to_owned(),
    )
}

pub(crate) fn is_javascript_repl(tool_name: &str) -> bool {
    matches!(tool_name, "js" | "cua_repl.js" | "node_repl.js")
}

/// Code that drives the computer through the `sky` object.
pub(crate) fn drives_computer(tool_name: &str, input: &Value) -> bool {
    if tool_name == "cua_repl.js" {
        return true;
    }
    let Some(code) = input.get("code").and_then(Value::as_str) else {
        return false;
    };
    is_javascript_repl(tool_name)
        && (code.contains("\"@oai/sky\"")
            || code.contains("'@oai/sky'")
            || code.contains("\"@oai/sky'")
            || code.contains("'@oai/sky\"")
            || code.match_indices("sky").any(|(at, _)| {
                !code[..at]
                    .chars()
                    .next_back()
                    .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_')
                    && code[at + 3..].trim_start().starts_with('.')
            }))
}

/// The title of a JavaScript or skill call.
pub(crate) fn dynamic_tool_title(
    tool_name: Option<&str>,
    input: &Value,
    retained: Option<&str>,
) -> Option<String> {
    let name = tool_name?;
    if is_javascript_repl(name) {
        let meaningful = retained
            .and_then(trimmed)
            .filter(|title| !title.eq_ignore_ascii_case("js") && !title.eq_ignore_ascii_case(name));
        if let Some(shown) = input_str(input, "title").or(meaningful) {
            return Some(shown.to_owned());
        }
        return Some(if drives_computer(name, input) {
            "Computer use".to_owned()
        } else {
            "Run JavaScript".to_owned()
        });
    }
    if name != "Skill" {
        return None;
    }
    input_str(input, "skill").map(|skill| format!("Skill: {skill}"))
}

const PATH_KEYS: [&str; 8] = [
    "path",
    "filePath",
    "file_path",
    "relativePath",
    "filename",
    "fileName",
    "newPath",
    "oldPath",
];
const NESTED_KEYS: [&str; 7] = [
    "locations",
    "item",
    "input",
    "result",
    "rawInput",
    "data",
    "changes",
];
const MAX_PATHS: usize = 8;

fn collect<'a>(value: &'a Value, paths: &mut Vec<&'a str>, depth: usize) {
    if depth > 4 || paths.len() >= MAX_PATHS {
        return;
    }
    match value {
        Value::Array(entries) => {
            for entry in entries {
                collect(entry, paths, depth + 1);
            }
        }
        Value::Object(record) => {
            for key in PATH_KEYS {
                let Some(candidate) = record.get(key).and_then(Value::as_str) else {
                    continue;
                };
                if candidate.trim().is_empty() || paths.contains(&candidate) {
                    continue;
                }
                if paths.len() >= MAX_PATHS {
                    return;
                }
                paths.push(candidate);
            }
            for key in NESTED_KEYS {
                if let Some(nested) = record.get(key) {
                    collect(nested, paths, depth + 1);
                }
            }
        }
        _ => {}
    }
}

/// Paths named by a tool's input, at most eight. `wrapped` is true when the
/// input sits under an `input` key, which costs one level of depth.
pub(crate) fn file_paths(value: &Value, wrapped: bool) -> Vec<&str> {
    let mut paths = Vec::new();
    collect(value, &mut paths, usize::from(wrapped));
    paths
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Activity {
    Command,
    Read,
    FileChange,
    Search,
    Other,
}

/// The action a tool name stands for (`Grep`, `read_file`, `bash`).
pub(crate) fn classify_name(name: Option<&str>) -> Activity {
    let Some(name) = name.and_then(trimmed) else {
        return Activity::Other;
    };
    if name.contains("__") || name.contains('.') || name.contains('/') {
        return Activity::Other;
    }
    let token: String = name
        .chars()
        .filter(|c| !(c.is_whitespace() || *c == '_' || *c == '-'))
        .flat_map(char::to_lowercase)
        .collect();
    match token.as_str() {
        "find" | "grep" | "glob" | "rg" | "ls" => Activity::Search,
        "terminal" | "bash" | "shell" => Activity::Command,
        "read" | "readfile" => Activity::Read,
        _ => Activity::Other,
    }
}

/// The action of a dynamic tool call, from its `kind` and name.
pub(crate) fn classify(kind: Option<&str>, name: Option<&str>) -> Activity {
    let kind = kind.and_then(trimmed).map(str::to_lowercase);
    let by_name = classify_name(name);
    match kind.as_deref() {
        Some("execute") => Activity::Command,
        Some("edit" | "move" | "delete" | "write") => Activity::FileChange,
        Some("search") => Activity::Search,
        _ if by_name == Activity::Search => Activity::Search,
        Some("read") => Activity::Read,
        _ => by_name,
    }
}

const QUERY_KEYS: [&str; 6] = ["pattern", "query", "searchTerm", "regex", "grep", "needle"];
const GLOB_KEYS: [&str; 6] = [
    "glob",
    "globPattern",
    "glob_pattern",
    "include",
    "filePattern",
    "file_pattern",
];
const TARGET_KEYS: [&str; 6] = [
    "path",
    "target_directory",
    "targetDirectory",
    "directory",
    "cwd",
    "root",
];

/// `Searched x in y` for a search tool's input.
pub(crate) fn search_label(input: &Value) -> Option<String> {
    let first = |keys: &[&str]| keys.iter().find_map(|key| input_str(input, key));
    search_label_from(
        first(&QUERY_KEYS),
        first(&GLOB_KEYS),
        first(&TARGET_KEYS).and_then(|path| {
            path.split(['/', '\\'])
                .rfind(|part| !part.is_empty() && *part != ".")
        }),
    )
}

pub(crate) fn search_label_from(
    query: Option<&str>,
    glob: Option<&str>,
    target: Option<&str>,
) -> Option<String> {
    Some(match (query, glob, target) {
        (Some(query), glob, target) if target.or(glob).is_some() => {
            format!("Searched {query} in {}", target.or(glob)?)
        }
        (_, Some(glob), Some(target)) => format!("Searched files {glob} in {target}"),
        (_, Some(glob), None) => format!("Searched files {glob}"),
        (Some(query), ..) => format!("Searched {query}"),
        (None, None, Some(target)) => format!("Searched in {target}"),
        (None, None, None) => return None,
    })
}

pub(crate) fn read_label(path: &str, extra: usize) -> String {
    let suffix = if extra > 0 {
        format!(" +{extra} more")
    } else {
        String::new()
    };
    match path.trim() {
        "" => format!("Read file{suffix}"),
        path => format!("Read {path}{suffix}"),
    }
}
