//! The extra arguments the user gave Claude Code, as far as Vanish has to understand them.

use std::path::{Path, PathBuf};

use serde_json::{Map, Value};
use vanish_claude::PermissionMode;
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

/// Why a chat cannot start with the user's launch arguments.
#[derive(Debug, thiserror::Error)]
pub enum LaunchArgumentError {
    #[error("{0} Fix it in the Claude launch arguments, then send the message again.")]
    Settings(#[from] LaunchSettingsError),
    #[error(
        "The --{0} launch argument has no {1}. Add it after the flag in the Claude launch arguments, then send the message again."
    )]
    Missing(&'static str, &'static str),
    #[error(
        "Claude has no permission mode '{0}'. Fix the --permission-mode launch argument in the Claude launch arguments, then send the message again."
    )]
    Mode(String),
    #[error("Claude could not read the --append-system-prompt-file launch argument at {}. Fix the path in the Claude launch arguments, then send the message again.", .0.display())]
    File(PathBuf),
}

/// What the user's launch arguments mean for one chat.
#[derive(Debug, Default)]
pub(crate) struct Chat {
    pub settings: Map<String, Value>,
    pub system_prompt: Option<String>,
    /// `--plugin-dir`
    pub plugins: Vec<PathBuf>,
    /// `--add-dir`
    pub folders: Vec<PathBuf>,
    /// What overrules the chat's own permission mode.
    pub permission_mode: Option<PermissionMode>,
    /// All other flags, as they are.
    pub others: Vec<(String, Option<String>)>,
}

/// Flags with their values; the last of a name counts.
fn flags(arguments: &[String]) -> Vec<(String, Option<String>)> {
    let mut flags: Vec<(String, Option<String>)> = Vec::new();
    let mut words = arguments.iter().take_while(|word| *word != "--").peekable();
    while let Some(word) = words.next() {
        let Some(flag) = word.strip_prefix("--") else {
            continue;
        };
        let (flag, value) = match flag.split_once('=') {
            Some((flag, value)) => (flag, Some(value.to_owned())),
            None => (
                flag,
                words
                    .next_if(|next| !next.starts_with("--") || flag == TAKES_ANYTHING)
                    .cloned(),
            ),
        };
        match flags.iter_mut().find(|(known, _)| known == flag) {
            Some((_, known)) => *known = value,
            None => flags.push((flag.to_owned(), value)),
        }
    }
    flags
}

fn permission_mode(name: &str) -> Option<PermissionMode> {
    use PermissionMode::{AcceptEdits, Auto, BypassPermissions, Default, DontAsk, Plan};
    [Default, AcceptEdits, BypassPermissions, Plan, DontAsk, Auto]
        .into_iter()
        .find(|mode| mode.as_str() == name)
}

/// Reads the launch arguments for a chat in `folder`.
pub(crate) fn chat(
    arguments: &[String],
    folder: Option<&Path>,
    home: &Path,
) -> Result<Chat, LaunchArgumentError> {
    let mut chat = Chat {
        settings: settings(arguments, folder, home)?.unwrap_or_default(),
        plugins: values(arguments, "plugin-dir")
            .into_iter()
            .filter(|path| !path.is_empty())
            .map(PathBuf::from)
            .collect(),
        folders: crate::skills::claude::added_folders(arguments)
            .into_iter()
            .map(PathBuf::from)
            .collect(),
        ..Chat::default()
    };
    let (mut mode, mut skips) = (None, false);
    let (mut inline, mut file) = (None, None);
    for (name, value) in flags(arguments) {
        match (name.as_str(), value) {
            ("settings" | "add-dir", _) => {}
            // Claude Code reports the missing path itself.
            ("plugin-dir", Some(_)) => {}
            ("permission-mode", value) => mode = value,
            ("dangerously-skip-permissions", value) => {
                skips = value.is_none_or(|value| value == "true")
            }
            ("append-system-prompt", value) => {
                inline = Some(
                    value.ok_or(LaunchArgumentError::Missing("append-system-prompt", "text"))?,
                );
            }
            ("append-system-prompt-file", value) => {
                let value = value.filter(|value| !value.is_empty());
                let path = value.ok_or(LaunchArgumentError::Missing(
                    "append-system-prompt-file",
                    "file path",
                ))?;
                let path = expand_home(&path, home);
                let path = folder.map_or_else(|| path.clone(), |folder| folder.join(&path));
                let text =
                    std::fs::read_to_string(&path).map_err(|_| LaunchArgumentError::File(path))?;
                let text = text.strip_suffix('\n').unwrap_or(&text);
                file = Some(text.strip_suffix('\r').unwrap_or(text).to_owned());
            }
            (_, value) => chat.others.push((name, value)),
        }
    }
    chat.permission_mode = match mode.as_deref() {
        None => skips.then_some(PermissionMode::BypassPermissions),
        Some(name) => {
            Some(permission_mode(name).ok_or_else(|| LaunchArgumentError::Mode(name.to_owned()))?)
        }
    };
    let prompts: Vec<String> = [file, inline]
        .into_iter()
        .flatten()
        .filter(|text| !text.is_empty())
        .collect();
    chat.system_prompt = (!prompts.is_empty()).then(|| prompts.join("\n\n"));
    Ok(chat)
}

/// What of `--settings` decides who is signed in where. The rest could start programs.
const SIGN_IN: [&str; 3] = [
    "ANTHROPIC_API_KEY",
    "ANTHROPIC_AUTH_TOKEN",
    "ANTHROPIC_BASE_URL",
];

/// The words that follow a flag which always takes a value, even one that looks like a flag.
const TAKES_ANYTHING: &str = "append-system-prompt";

/// The values of `--name value` and `--name=value`. A flag takes the word after it as its value.
pub(crate) fn values(arguments: &[String], name: &str) -> Vec<String> {
    let mut values = Vec::new();
    let mut words = arguments.iter().take_while(|word| *word != "--").peekable();
    while let Some(word) = words.next() {
        let Some(flag) = word.strip_prefix("--") else {
            continue;
        };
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
    let Some(value) = values(arguments, "settings").pop() else {
        return Ok(None);
    };
    let value = value.trim();
    if value.is_empty() {
        return Err(LaunchSettingsError::Missing);
    }
    if value.starts_with('{') {
        return read(value).map(Some).ok_or(LaunchSettingsError::Invalid);
    }
    let path = expand_home(value, home);
    let path = folder.map_or_else(|| path.clone(), |folder| folder.join(&path));
    let settings = std::fs::read_to_string(&path)
        .ok()
        .and_then(|contents| read(&contents));
    settings.map(Some).ok_or(LaunchSettingsError::File(path))
}

/// Key, token and address that hold on the whole machine: from the arguments themselves or an
/// absolute file, never from a file of some project.
pub(crate) fn sign_in(arguments: &[String], home: &Path) -> Map<String, Value> {
    let Some(value) = values(arguments, "settings").pop() else {
        return Map::new();
    };
    let value = value.trim();
    if !value.starts_with('{') && !expand_home(value, home).is_absolute() {
        return Map::new();
    }
    let settings = settings(arguments, None, home)
        .ok()
        .flatten()
        .unwrap_or_default();
    let env = settings.get("env").and_then(Value::as_object);
    SIGN_IN
        .iter()
        .filter_map(|name| Some(((*name).to_owned(), env?.get(*name)?.clone())))
        .filter(|(_, value)| value.is_string())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn launch_arguments_reach_a_chat() {
        let folder = tempfile::tempdir().unwrap();
        std::fs::write(folder.path().join("more.txt"), "From a file.\r\n").unwrap();
        std::fs::write(folder.path().join("own.json"), r#"{ "model": "x" }"#).unwrap();
        let read = |text: &str| {
            chat(
                &vanish_codex::tokenize(text),
                Some(folder.path()),
                Path::new("/home"),
            )
        };
        let found = read(
            "--settings own.json --append-system-prompt-file more.txt --append-system-prompt '--Say hi' --add-dir a b --plugin-dir p --plugin-dir=q --verbose --debug api --debug=mcp --dangerously-skip-permissions",
        )
        .unwrap();
        assert_eq!(found.settings["model"], "x");
        assert_eq!(
            found.system_prompt.as_deref(),
            Some("From a file.\n\n--Say hi")
        );
        assert_eq!(found.folders, [Path::new("a"), Path::new("b")]);
        assert_eq!(found.plugins, [Path::new("p"), Path::new("q")]);
        assert_eq!(
            found.permission_mode,
            Some(PermissionMode::BypassPermissions)
        );
        assert!(read("--permission-mode sometimes").is_err());
        assert_eq!(
            found.others,
            [
                ("verbose".to_owned(), None),
                ("debug".to_owned(), Some("mcp".to_owned()))
            ]
        );
        let error = read("--append-system-prompt-file gone.txt")
            .unwrap_err()
            .to_string();
        assert!(error.contains("gone.txt"));
        assert!(read("--append-system-prompt").is_err());
        let error = read(r#"--settings '{"env": {"ANTHROPIC_API_KEY": "secret"'"#)
            .unwrap_err()
            .to_string();
        assert!(!error.contains("secret"));
        assert!(read("").unwrap().others.is_empty());
    }
}
