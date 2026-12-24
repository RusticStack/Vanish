//! The checked-in `vanish.json` at a project's root, and what its scripts run with.

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::Path;

use crate::blocking;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

pub const FILE_NAME: &str = "vanish.json";
const MAX_SCRIPTS: usize = 50;
const PATH_MAX: usize = 512;
const COMMAND_MAX: usize = 4096;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EnvMode {
    Local,
    Worktree,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Submodules {
    Recursive,
    TopLevel,
    None,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ScriptIcon {
    Play,
    Test,
    Lint,
    Configure,
    Build,
    Debug,
}

/// A key that is there must hold a value: `null` is not the same as leaving it out.
fn present<'de, D: Deserializer<'de>, T: Deserialize<'de>>(
    deserializer: D,
) -> Result<Option<T>, D::Error> {
    T::deserialize(deserializer).map(Some)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Script {
    pub name: String,
    pub command: String,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub icon: Option<ScriptIcon>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub run_on_worktree_create: Option<bool>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub run_on_settle: Option<bool>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub stop_on_settle: Option<bool>,
    #[serde(
        default,
        rename = "async",
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub run_async: Option<bool>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub preview_url: Option<String>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub auto_open_preview: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorktreeLayout {
    pub create: String,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub remove: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectFile {
    #[serde(default, rename = "$schema", deserialize_with = "present")]
    pub schema: Option<String>,
    #[serde(default, deserialize_with = "present")]
    pub icon_path: Option<String>,
    #[serde(default, deserialize_with = "present")]
    pub default_thread_env_mode: Option<EnvMode>,
    #[serde(default, deserialize_with = "present")]
    pub worktree_submodules: Option<Submodules>,
    #[serde(default, deserialize_with = "present")]
    pub ignore_repositories: Option<Vec<String>>,
    #[serde(default, deserialize_with = "present")]
    pub worktree_layout: Option<WorktreeLayout>,
    #[serde(default, deserialize_with = "present")]
    pub worktree_sparse_patterns_path: Option<String>,
    #[serde(default, deserialize_with = "present")]
    pub scripts: Option<Vec<Script>>,
}

/// Trims in place; false when the text is empty or longer than `max` UTF-16 units.
fn trimmed(text: &mut String, max: usize) -> bool {
    if text.encode_utf16().count() > max {
        return false;
    }
    *text = text
        .trim_matches(|c: char| c.is_whitespace() || c == '\u{feff}')
        .to_owned();
    !text.is_empty()
}

fn validate(file: &mut ProjectFile) -> bool {
    let optional = |text: &mut Option<String>, max| text.as_mut().is_none_or(|t| trimmed(t, max));
    let any = usize::MAX;
    optional(&mut file.icon_path, PATH_MAX)
        && optional(&mut file.worktree_sparse_patterns_path, PATH_MAX)
        && file.worktree_layout.as_mut().is_none_or(|layout| {
            trimmed(&mut layout.create, COMMAND_MAX) && optional(&mut layout.remove, COMMAND_MAX)
        })
        && file.scripts.as_mut().is_none_or(|scripts| {
            scripts.len() <= MAX_SCRIPTS
                && scripts.iter_mut().all(|script| {
                    trimmed(&mut script.name, any)
                        && trimmed(&mut script.command, any)
                        && optional(&mut script.preview_url, any)
                })
        })
}

/// Drops comments and trailing commas, leaving strings alone.
#[must_use]
pub fn strip_lenient_json(input: &str) -> String {
    let input = input.strip_prefix('\u{feff}').unwrap_or(input);
    let bytes = input.as_bytes();
    let string_end = |from: usize| {
        let mut at = from + 1;
        while at < bytes.len() {
            match bytes[at] {
                b'"' => return Some(at + 1),
                b'\\' if matches!(bytes.get(at + 1), Some(b'\n' | b'\r')) => return None,
                b'\\' => at += 2,
                _ => at += 1,
            }
        }
        None
    };

    let mut plain = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let rest = &bytes[at..];
        if rest[0] == b'"'
            && let Some(end) = string_end(at)
        {
            plain.extend_from_slice(&bytes[at..end]);
            at = end;
        } else if rest.starts_with(b"//") {
            at += rest
                .iter()
                .position(|b| matches!(b, b'\n' | b'\r'))
                .unwrap_or(rest.len());
            plain.push(b' ');
        } else if rest.starts_with(b"/*")
            && let Some(close) = rest[2..].windows(2).position(|pair| pair == b"*/")
        {
            at += close + 4;
            plain.push(b' ');
        } else {
            plain.push(rest[0]);
            at += 1;
        }
    }

    let bytes = &plain[..];
    let next_solid = |from: usize| {
        (from..bytes.len()).find(|&i| !matches!(bytes[i], b' ' | b'\t' | b'\n' | b'\r'))
    };
    let string_end = |from: usize| {
        let mut at = from + 1;
        while at < bytes.len() {
            match bytes[at] {
                b'"' => return Some(at + 1),
                b'\\' => at += 2,
                _ => at += 1,
            }
        }
        None
    };
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        match bytes[at] {
            b'"' if string_end(at).is_some() => {
                let end = string_end(at).unwrap_or(bytes.len());
                out.extend_from_slice(&bytes[at..end]);
                at = end;
                continue;
            }
            // A comma right after an opener trails nothing, so it stays for the parser to refuse.
            b'[' | b'{' => {
                if let Some(comma) = next_solid(at + 1).filter(|&i| bytes[i] == b',') {
                    out.extend_from_slice(&bytes[at..=comma]);
                    at = comma + 1;
                    continue;
                }
            }
            b',' if next_solid(at + 1).is_some_and(|i| matches!(bytes[i], b'}' | b']')) => {
                at += 1;
                continue;
            }
            _ => {}
        }
        out.push(bytes[at]);
        at += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Reads a `vanish.json` text. `None` when it is not one the server accepts.
#[must_use]
pub fn parse(text: &str) -> Option<ProjectFile> {
    let value: Value = serde_json::from_str(&strip_lenient_json(text)).ok()?;
    let objects = |value: &Value| {
        value.is_object()
            && value.get("worktreeLayout").is_none_or(Value::is_object)
            && value
                .get("scripts")
                .and_then(Value::as_array)
                .is_none_or(|scripts| scripts.iter().all(Value::is_object))
    };
    if !objects(&value) {
        return None;
    }
    let mut file: ProjectFile = serde_json::from_value(value).ok()?;
    validate(&mut file).then_some(file)
}

/// The project's `vanish.json`. A broken one is logged and counts as none.
#[must_use]
pub fn load(workspace_root: &str) -> Option<ProjectFile> {
    let path = Path::new(workspace_root).join(FILE_NAME);
    let read = path.clone();
    let text = match blocking::run(workspace_root, move || fs::read(&read)).flatten() {
        Ok(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
        Err(error) => {
            if error.kind() != io::ErrorKind::NotFound {
                tracing::warn!(%error, path = %path.display(), "failed to read vanish.json");
            }
            return None;
        }
    };
    let file = parse(&text);
    if file.is_none() {
        tracing::warn!(path = %path.display(), "failed to decode vanish.json");
    }
    file
}

/// What a project script's process gets on top of the server's environment.
#[must_use]
pub fn script_environment(
    project_root: &str,
    worktree_path: Option<&str>,
) -> BTreeMap<&'static str, String> {
    let mut environment = BTreeMap::from([("VANISH_PROJECT_ROOT", project_root.to_owned())]);
    if let Some(worktree) = worktree_path.filter(|path| !path.is_empty()) {
        environment.insert("VANISH_WORKTREE_PATH", worktree.to_owned());
    }
    environment
}
