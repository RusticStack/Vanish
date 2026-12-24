//! The extra arguments the user gave Claude Code, as far as Vanish has to understand them.

use std::path::{Path, PathBuf};

use serde_json::{Map, Value};
use vanish_settings::files::parse_lenient;

use crate::env::expand_home;

/// Why `--settings` of the launch arguments cannot be used.
#[derive(Debug, thiserror::Error)]
pub enum LaunchSettingsError {
    #[error("The --settings launch argument needs a JSON object or the path of a settings file.")]
    Missing,
    // The text is not shown: it can hold a key.
    #[error("The --settings launch argument is not a valid JSON object.")]
    Invalid,
    #[error("Could not read the settings file '{}' of the launch arguments.", .0.display())]
    File(PathBuf),
}

/// What of `--settings` decides who is signed in where. The rest could start programs.
const SIGN_IN: [&str; 3] = ["ANTHROPIC_API_KEY", "ANTHROPIC_AUTH_TOKEN", "ANTHROPIC_BASE_URL"];

/// The words that follow a flag which always takes a value, even one that looks like a flag.
const TAKES_ANYTHING: &str = "append-system-prompt";

/// The values of `--name value` and `--name=value`. A flag takes the word after it as its value.
pub(crate) fn values(arguments: &[String], name: &str) -> Vec<String> {
    let mut values = Vec::new();
    let mut words = arguments.iter().take_while(|word| *word != "--").peekable();
    while let Some(word) = words.next() {
        let Some(flag) = word.strip_prefix("--") else { continue };
        if let Some((flag, value)) = flag.split_once('=') {
            if flag == name {
                values.push(value.to_owned());
            }
            continue;
        }
        let value = words.next_if(|next| !next.starts_with("--") || flag == TAKES_ANYTHING);
        if flag == name {
            values.push(value.cloned().unwrap_or_default());
        }
    }
    values
}

fn read(contents: &str) -> Option<Map<String, Value>> {
    match parse_lenient(contents) {
        Ok(Value::Object(settings)) => Some(settings),
        _ => None,
    }
}

/// The settings of `--settings`: written there, or in a file relative to `folder`.
pub(crate) fn settings(
    arguments: &[String],
    folder: Option<&Path>,
    home: &Path,
) -> Result<Option<Map<String, Value>>, LaunchSettingsError> {
    let Some(value) = values(arguments, "settings").pop() else { return Ok(None) };
    let value = value.trim();
    if value.is_empty() {
        return Err(LaunchSettingsError::Missing);
    }
    if value.starts_with('{') {
        return read(value).map(Some).ok_or(LaunchSettingsError::Invalid);
    }
    let path = expand_home(value, home);
    let path = folder.map_or_else(|| path.clone(), |folder| folder.join(&path));
    let settings = std::fs::read_to_string(&path).ok().and_then(|contents| read(&contents));
    settings.map(Some).ok_or(LaunchSettingsError::File(path))
}

/// Key, token and address that hold on the whole machine: from the arguments themselves or an
/// absolute file, never from a file of some project.
pub(crate) fn sign_in(arguments: &[String], home: &Path) -> Map<String, Value> {
    let Some(value) = values(arguments, "settings").pop() else { return Map::new() };
    let value = value.trim();
    if !value.starts_with('{') && !expand_home(value, home).is_absolute() {
        return Map::new();
    }
    let settings = settings(arguments, None, home).ok().flatten().unwrap_or_default();
    let env = settings.get("env").and_then(Value::as_object);
    SIGN_IN
        .iter()
        .filter_map(|name| Some(((*name).to_owned(), env?.get(*name)?.clone())))
        .filter(|(_, value)| value.is_string())
        .collect()
}
