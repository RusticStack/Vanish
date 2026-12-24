//! Keyboard shortcuts as the server's file and as the app write them. The same keys have other
//! names in each: `mod+arrowup` is `mod+up` in the app.

use serde_json::Value;
use vanish_contracts::{
    KeybindingCommand, KeybindingRule, KeybindingShortcut, KeybindingWhenNode as When,
    ResolvedKeybindingRule, ServerConfig, ServerConfigIssue, ServerRemoveKeybindingInput,
    ServerUpsertKeybindingInput,
};

/// What the US layout types with Shift, and the key it is on.
const SHIFTED: [(&str, &str); 21] = [
    ("!", "1"),
    ("@", "2"),
    ("#", "3"),
    ("$", "4"),
    ("%", "5"),
    ("^", "6"),
    ("&", "7"),
    ("*", "8"),
    ("(", "9"),
    (")", "0"),
    ("~", "`"),
    ("_", "-"),
    ("+", "="),
    ("{", "["),
    ("}", "]"),
    ("|", "\\"),
    (":", ";"),
    ("\"", "'"),
    ("<", ","),
    (">", "."),
    ("?", "/"),
];
/// Keys by the server's name and the app's.
const NAMES: [(&str, &str); 7] = [
    ("arrowup", "up"),
    ("arrowdown", "down"),
    ("arrowleft", "left"),
    ("arrowright", "right"),
    ("=", "plus"),
    ("-", "minus"),
    (" ", "space"),
];

/// A command and its shortcut in the app's words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rule {
    pub command: String,
    pub keys: String,
    /// The condition it works under; none works everywhere.
    pub when: Option<String>,
}

/// The server's shortcuts, in its order: a later one wins.
#[must_use]
pub fn rules(config: &ServerConfig) -> Vec<Rule> {
    config.keybindings.iter().map(rule).collect()
}

/// What is wrong in the server's file.
#[must_use]
pub fn problems(config: &ServerConfig) -> Vec<String> {
    config
        .issues
        .iter()
        .filter_map(|issue| match issue {
            ServerConfigIssue::KeybindingsMalformedConfig(issue) => Some(issue.message.clone()),
            ServerConfigIssue::KeybindingsInvalidEntry(issue) => {
                Some(format!("Entry {}: {}", issue.index + 1.0, issue.message))
            }
            #[expect(unreachable_patterns, reason = "newer servers can send more kinds")]
            _ => None,
        })
        .collect()
}

/// The request that saves a rule, in place of another one.
///
/// # Errors
/// When the command or the keys cannot be saved.
pub fn save(
    config: Option<&ServerConfig>,
    rule: &Rule,
    replaces: Option<&Rule>,
) -> Result<ServerUpsertKeybindingInput, String> {
    let saved = as_saved(rule)?;
    Ok(ServerUpsertKeybindingInput {
        key: saved.key,
        command: saved.command,
        when: saved.when,
        replace: replaces.map(|old| kept(config, old)).transpose()?,
        overrides_only: None,
        keybindings_defaults_digest: None,
    })
}

/// The request that takes a rule out of the file.
///
/// # Errors
/// When the rule cannot be in the file.
pub fn remove(
    config: Option<&ServerConfig>,
    rule: &Rule,
) -> Result<ServerRemoveKeybindingInput, String> {
    let saved = kept(config, rule)?;
    Ok(ServerRemoveKeybindingInput {
        key: saved.key,
        command: saved.command,
        when: saved.when,
        overrides_only: None,
        keybindings_defaults_digest: None,
    })
}

/// The shortcut of a command that works everywhere, in the app's words.
#[must_use]
pub fn shortcut(config: &ServerConfig, command: &str) -> Option<String> {
    config
        .keybindings
        .iter()
        .rev()
        .find(|rule| rule.when_ast.is_none() && command_text(&rule.command) == command)
        .map(|rule| app_keys(&rule.shortcut))
}

/// The command that runs a project's script.
#[must_use]
pub fn script_command(id: &str) -> String {
    format!("script.{id}.run")
}

fn rule(resolved: &ResolvedKeybindingRule) -> Rule {
    Rule {
        command: command_text(&resolved.command).to_owned(),
        keys: app_keys(&resolved.shortcut),
        when: resolved.when_ast.as_ref().map(condition),
    }
}

/// The rule exactly as the server has it: more than one of its names can read the same here.
fn kept(config: Option<&ServerConfig>, wanted: &Rule) -> Result<KeybindingRule, String> {
    let found = config
        .and_then(|config| {
            config
                .keybindings
                .iter()
                .find(|entry| rule(entry) == *wanted)
        })
        .map(|entry| KeybindingRule {
            key: server_text(&entry.shortcut),
            command: entry.command.clone(),
            when: wanted.when.clone(),
        });
    found.map_or_else(|| as_saved(wanted), Ok)
}

fn as_saved(rule: &Rule) -> Result<KeybindingRule, String> {
    let when = rule.when.as_deref().map(str::trim);
    Ok(KeybindingRule {
        key: server_keys(&rule.keys)?,
        command: serde_json::from_value(Value::String(rule.command.clone()))
            .map_err(|_| "This command cannot have a shortcut.".to_owned())?,
        when: when.filter(|when| !when.is_empty()).map(str::to_owned),
    })
}

fn command_text(command: &KeybindingCommand) -> &str {
    match command {
        KeybindingCommand::Member0(known) => known.as_str(),
        KeybindingCommand::Member1(script) => script,
    }
}

fn held(shortcut: &KeybindingShortcut, shift: bool, meta: &'static str) -> Vec<&'static str> {
    [
        (shortcut.mod_key, "mod"),
        (shortcut.meta_key, meta),
        (shortcut.ctrl_key, "ctrl"),
        (shortcut.alt_key, "alt"),
        (shift, "shift"),
    ]
    .into_iter()
    .filter_map(|(held, name)| held.then_some(name))
    .collect()
}

fn app_keys(shortcut: &KeybindingShortcut) -> String {
    let typed = SHIFTED.iter().find(|(typed, _)| *typed == shortcut.key);
    let key = typed.map_or(shortcut.key.as_str(), |(_, plain)| plain);
    let name = NAMES.iter().find(|(server, _)| *server == key);
    let mut parts = held(shortcut, shortcut.shift_key || typed.is_some(), "cmd");
    parts.push(name.map_or(key, |(_, app)| app));
    parts.join("+")
}

fn server_text(shortcut: &KeybindingShortcut) -> String {
    let mut parts = held(shortcut, shortcut.shift_key, "meta");
    parts.push(match shortcut.key.as_str() {
        " " => "space",
        key => key,
    });
    parts.join("+")
}

fn server_keys(keys: &str) -> Result<String, String> {
    let keys = keys.trim().to_lowercase();
    let parts: Vec<&str> = keys
        .split('+')
        .map(|part| match part {
            "cmd" => "meta",
            "space" => "space",
            _ => NAMES
                .iter()
                .find(|(_, app)| *app == part)
                .map_or(part, |(server, _)| server),
        })
        .collect();
    if parts.iter().any(|part| part.is_empty()) {
        return Err("Press the keys of the shortcut.".to_owned());
    }
    Ok(parts.join("+"))
}

/// The condition as one types it, with the parentheses it needs.
fn condition(node: &When) -> String {
    let grouped = |node: &When, inside_and: bool| match node {
        When::Or(_) => format!("({})", condition(node)),
        When::And(_) if !inside_and => format!("({})", condition(node)),
        _ => condition(node),
    };
    match node {
        When::Identifier(name) => name.name.clone(),
        When::Not(not) => format!("!{}", grouped(&not.node, false)),
        When::And(and) => format!(
            "{} && {}",
            grouped(&and.left, true),
            grouped(&and.right, true)
        ),
        When::Or(or) => format!("{} || {}", condition(&or.left), condition(&or.right)),
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use serde_json::json;

    use super::*;

    fn shortcut_of(key: &str, held: &[&str]) -> KeybindingShortcut {
        KeybindingShortcut {
            key: key.to_owned(),
            meta_key: held.contains(&"meta"),
            ctrl_key: held.contains(&"ctrl"),
            shift_key: held.contains(&"shift"),
            alt_key: held.contains(&"alt"),
            mod_key: held.contains(&"mod"),
        }
    }

    #[test]
    fn keys_have_the_app_s_names_and_go_back_to_the_server_s() {
        for (key, held, app, server) in [
            ("arrowup", &["alt"][..], "alt+up", "alt+arrowup"),
            ("=", &["mod"], "mod+plus", "mod+="),
            ("-", &["mod"], "mod+minus", "mod+-"),
            (
                " ",
                &["ctrl", "shift"],
                "ctrl+shift+space",
                "ctrl+shift+space",
            ),
            ("k", &["meta"], "cmd+k", "meta+k"),
            ("escape", &[], "escape", "escape"),
        ] {
            let shortcut = shortcut_of(key, held);
            assert_eq!(app_keys(&shortcut), app);
            assert_eq!(server_keys(app).unwrap(), server);
            assert_eq!(server_text(&shortcut), server);
        }
        // A character typed with Shift is that key with Shift in the app.
        assert_eq!(app_keys(&shortcut_of("+", &["mod"])), "mod+shift+plus");
        assert_eq!(app_keys(&shortcut_of("?", &[])), "shift+/");
        assert!(server_keys("mod+").is_err());
    }

    #[test]
    fn conditions_read_as_they_are_typed() {
        let node = |name: &str| json!({ "type": "identifier", "name": name });
        let read = |value: Value| condition(&serde_json::from_value(value).unwrap());
        let or = json!({ "type": "or", "left": node("a"), "right": node("b") });
        assert_eq!(read(or.clone()), "a || b");
        assert_eq!(
            read(
                json!({ "type": "and", "left": or, "right": { "type": "not", "node": node("c") } })
            ),
            "(a || b) && !c"
        );
    }
}
