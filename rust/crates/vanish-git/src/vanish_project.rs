//! The parts of a repository's `vanish.json` that shape a new worktree.

use std::borrow::Cow;

use serde_json::Value;

use crate::driver::{Pattern, pattern};
use crate::worktree::SubmoduleMode;

pub(crate) const PROJECT_FILE_NAME: &str = "vanish.json";

const PATH_MAX_LENGTH: usize = 512;
const COMMAND_MAX_LENGTH: usize = 4_096;
const MAX_SCRIPTS: usize = 50;

#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct ProjectFile {
    pub(crate) worktree_submodules: Option<SubmoduleMode>,
    pub(crate) sparse_patterns_path: Option<String>,
}

// Strings are matched along with comments so that a URL inside one stays whole.
pattern!(COMMENTS, r#"("(?:[^"\\]|\\.)*")|//[^\r\n]*|/\*[\s\S]*?\*/"#);
// A comma right after an opener trails nothing, so it is left for the parser to reject.
pattern!(
    TRAILING_COMMAS,
    r#"("(?:[^"\\]|\\.)*")|([\[{]\s*,)|,(\s*[}\]])"#
);

fn replace<'t>(
    pattern: &Pattern,
    text: &'t str,
    replacement: impl Fn(&regex::Captures<'_>) -> String,
) -> Cow<'t, str> {
    pattern.as_ref().map_or(Cow::Borrowed(text), |regex| {
        regex.replace_all(text, |found: &regex::Captures<'_>| replacement(found))
    })
}

/// JSON with comments and trailing commas.
fn parse_lenient_json(text: &str) -> Option<Value> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let text = replace(&COMMENTS, text, |found| {
        found.get(1).map_or(" ", |m| m.as_str()).to_owned()
    });
    let text = replace(&TRAILING_COMMAS, &text, |found| {
        found
            .get(1)
            .or_else(|| found.get(2))
            .or_else(|| found.get(3))
            .map_or_else(String::new, |m| m.as_str().to_owned())
    });
    serde_json::from_str(&text).ok()
}

/// A string that is non-empty, within `max` UTF-16 units, and not blank; trimmed.
fn trimmed(value: &Value, max: Option<usize>) -> Option<&str> {
    let text = value.as_str()?;
    if max.is_some_and(|max| text.encode_utf16().count() > max) {
        return None;
    }
    Some(text.trim()).filter(|text| !text.is_empty())
}

fn optional(object: &Value, key: &str, valid: impl Fn(&Value) -> bool) -> bool {
    object.get(key).is_none_or(valid)
}

fn is_script(script: &Value) -> bool {
    let text = |key| script.get(key).and_then(|v| trimmed(v, None)).is_some();
    script.is_object()
        && text("name")
        && text("command")
        && optional(script, "icon", |icon| {
            matches!(
                icon.as_str(),
                Some("play" | "test" | "lint" | "configure" | "build" | "debug")
            )
        })
        && [
            "runOnWorktreeCreate",
            "runOnSettle",
            "stopOnSettle",
            "async",
            "autoOpenPreview",
        ]
        .iter()
        .all(|key| optional(script, key, Value::is_boolean))
        && optional(script, "previewUrl", |url| trimmed(url, None).is_some())
}

/// `None` when the file is not valid, which callers treat as no file.
pub(crate) fn parse_project_file(text: &str) -> Option<ProjectFile> {
    let file = parse_lenient_json(text)?;
    if !file.is_object() {
        return None;
    }
    let command = |v: &Value| trimmed(v, Some(COMMAND_MAX_LENGTH)).is_some();
    let valid = optional(&file, "$schema", Value::is_string)
        && optional(&file, "iconPath", |v| {
            trimmed(v, Some(PATH_MAX_LENGTH)).is_some()
        })
        && optional(&file, "defaultThreadEnvMode", |v| {
            matches!(v.as_str(), Some("local" | "worktree"))
        })
        && optional(&file, "ignoreRepositories", |v| {
            v.as_array()
                .is_some_and(|list| list.iter().all(Value::is_string))
        })
        && optional(&file, "worktreeLayout", |layout| {
            layout.get("create").is_some_and(command) && optional(layout, "remove", command)
        })
        && optional(&file, "scripts", |v| {
            v.as_array()
                .is_some_and(|list| list.len() <= MAX_SCRIPTS && list.iter().all(is_script))
        });
    if !valid {
        return None;
    }
    let worktree_submodules = match file.get("worktreeSubmodules") {
        None => None,
        Some(mode) => Some(serde_json::from_value(mode.clone()).ok()?),
    };
    let sparse_patterns_path = match file.get("worktreeSparsePatternsPath") {
        None => None,
        Some(path) => Some(trimmed(path, Some(PATH_MAX_LENGTH))?.to_owned()),
    };
    Some(ProjectFile {
        worktree_submodules,
        sparse_patterns_path,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_comments_and_trailing_commas() {
        let file = parse_project_file(
            "\u{feff}{ // note\n \"$schema\": \"https://x/y\", /* a */ \"worktreeSubmodules\": \"top-level\",\n \"scripts\": [{\"name\":\"a\",\"command\":\"b\",},], }",
        );
        assert_eq!(
            file.and_then(|file| file.worktree_submodules),
            Some(SubmoduleMode::TopLevel)
        );
    }

    #[test]
    fn one_bad_field_voids_the_file() {
        for text in [
            "{,}",
            "[]",
            r#"{"worktreeSubmodules": null}"#,
            r#"{"worktreeSparsePatternsPath": "p", "scripts": [{"name": " ", "command": "x"}]}"#,
        ] {
            assert_eq!(parse_project_file(text), None, "{text}");
        }
    }
}
