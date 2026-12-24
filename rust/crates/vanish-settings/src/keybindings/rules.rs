//! Keybinding rules: parsing, the defaults, and what is sent to clients
//! (`packages/shared/src/keybindings.ts`).

use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

use serde_json::{Value, json};
use vanish_contracts::{
    KeybindingCommand, KeybindingRule, KeybindingShortcut, ResolvedKeybindingRule,
    canonical_json_digest,
};

pub const MAX_KEYBINDINGS: usize = 256;
const MAX_WHEN_DEPTH: usize = 64;

/// `(key, command, when)`; an empty `when` always applies.
const DEFAULTS: &[(&str, &str, &str)] = &[
    ("mod+b", "sidebar.toggle", "!terminalFocus"),
    ("f6", "workspace.focusNext", ""),
    ("shift+f6", "workspace.focusPrevious", ""),
    // Some browsers keep plain F6 for their own toolbars.
    ("mod+f6", "workspace.focusNext", ""),
    ("mod+shift+f6", "workspace.focusPrevious", ""),
    ("mod+[", "navigation.back", "!terminalFocus"),
    ("mod+]", "navigation.forward", "!terminalFocus"),
    ("mod+j", "terminal.toggle", ""),
    ("mod+alt+b", "rightPanel.toggle", ""),
    ("mod+alt+e", "rightPanel.toggleMaximized", ""),
    ("mod+shift+b", "threadPanel.toggle", "!terminalFocus"),
    (
        "mod+t",
        "rightPanel.new",
        "rightPanelOpen && !terminalFocus",
    ),
    ("mod+d", "terminal.split", "terminalFocus"),
    ("mod+shift+d", "terminal.splitVertical", "terminalFocus"),
    ("mod+n", "terminal.new", "terminalFocus"),
    ("mod+w", "terminal.close", "terminalFocus"),
    ("ctrl+alt+[", "terminal.previous", "terminalFocus && !isMac"),
    ("ctrl+alt+]", "terminal.next", "terminalFocus && !isMac"),
    ("mod+w", "rightPanel.close", "!terminalFocus"),
    ("mod+shift+t", "view.reopenClosed", ""),
    ("mod+d", "diff.toggle", "!terminalFocus"),
    ("mod+shift+j", "preview.toggle", ""),
    ("mod+r", "preview.refresh", "previewFocus"),
    ("mod+l", "preview.focusUrl", "previewFocus"),
    ("mod+=", "preview.zoomIn", "previewFocus"),
    ("mod++", "preview.zoomIn", "previewFocus"),
    ("mod+-", "preview.zoomOut", "previewFocus"),
    ("mod+0", "preview.resetZoom", "previewFocus"),
    ("mod+f", "preview.find", "previewFocus"),
    ("mod+k", "commandPalette.toggle", "!terminalFocus"),
    ("mod+p", "filePicker.toggle", "!terminalFocus"),
    ("mod+shift+f", "projectSearch.toggle", "!terminalFocus"),
    ("mod+u", "usage.open", "!terminalFocus"),
    ("mod+s", "composer.stash", "!terminalFocus"),
    (
        "escape",
        "thread.stop",
        "!terminalFocus && !previewFocus && (!editableFocus || (composerFocus && composerEmpty))",
    ),
    (
        "mod+shift+enter",
        "thread.steerQueuedMessage",
        "!terminalFocus",
    ),
    ("alt+arrowup", "thread.editQueuedMessage", "composerFocus"),
    (
        "mod+enter",
        "composer.sendAlternate",
        "composerFocus && turnRunning",
    ),
    (
        "mod+enter",
        "composer.sendBackground",
        "composerFocus && draftThreadRoute",
    ),
    (
        "mod+alt+enter",
        "composer.sendBackground",
        "composerFocus && draftThreadRoute",
    ),
    (
        "mod+alt+enter",
        "composer.sendAndNewThread",
        "composerFocus && !draftThreadRoute",
    ),
    (
        "mod+enter",
        "composer.sendAndNextThread",
        "composerFocus && !draftThreadRoute && !turnRunning",
    ),
    (
        "ctrl+enter",
        "thread.steerQueuedMessage",
        "!terminalFocus && (!editableFocus || composerFocus) && (isMac || !composerFocus || composerEmpty)",
    ),
    ("mod+n", "chat.new", "!terminalFocus"),
    ("mod+shift+o", "chat.new", "!terminalFocus"),
    ("mod+shift+n", "chat.newLocal", "!terminalFocus"),
    ("mod+alt+n", "chat.newWithoutProject", "!terminalFocus"),
    ("mod+f", "chat.find", "!terminalFocus && !previewFocus"),
    ("mod+shift+m", "modelPicker.toggle", "!terminalFocus"),
    ("mod+shift+h", "composer.host", "!terminalFocus"),
    ("mod+shift+e", "composer.effort", "!terminalFocus"),
    (
        "ctrl+shift+,",
        "composer.decreaseEffort",
        "!terminalFocus && !previewFocus && (!editableFocus || composerFocus)",
    ),
    (
        "ctrl+shift+.",
        "composer.increaseEffort",
        "!terminalFocus && !previewFocus && (!editableFocus || composerFocus)",
    ),
    ("mod+shift+a", "composer.mode", "!terminalFocus"),
    ("mod+shift+x", "composer.workspace", "!terminalFocus"),
    ("mod+shift+g", "composer.branch", "!terminalFocus"),
    ("mod+shift+l", "composer.previousWorktree", "!terminalFocus"),
    ("mod+shift+k", "pullRequest.copyNumber", "!terminalFocus"),
    (
        "mod+shift+arrowup",
        "modelPicker.previousProvider",
        "modelPickerOpen",
    ),
    (
        "mod+shift+arrowdown",
        "modelPicker.nextProvider",
        "modelPickerOpen",
    ),
    ("mod+o", "editor.openFavorite", ""),
    ("mod+shift+[", "thread.previous", ""),
    ("mod+shift+]", "thread.next", ""),
    ("cmd+shift+[", "terminal.previous", "terminalFocus && isMac"),
    ("cmd+shift+]", "terminal.next", "terminalFocus && isMac"),
    ("ctrl+tab", "thread.next", "isDesktop"),
    ("ctrl+shift+tab", "thread.previous", "isDesktop"),
    ("mod+shift+c", "thread.copyReference", "!terminalFocus"),
    ("mod+shift+s", "thread.settle", "!terminalFocus"),
    ("mod+shift+p", "thread.pin", "!terminalFocus"),
    ("mod+z", "thread.undo", "!terminalFocus && !editableFocus"),
];

const USAGE_DEFAULTS: &[(&str, &str, &str)] = &[
    ("c", "usage.cost", "usagePageOpen"),
    ("t", "usage.tokens", "usagePageOpen"),
    ("l", "usage.limits", "usagePageOpen"),
    ("mod+shift+1", "usage.period.day", "usagePageOpen"),
    ("mod+shift+2", "usage.period.week", "usagePageOpen"),
    // macOS keeps Cmd+Shift+3 and 4 for screenshots.
    (
        "mod+shift+3",
        "usage.period.month",
        "usagePageOpen && !isMac",
    ),
    (
        "mod+shift+4",
        "usage.period.quarter",
        "usagePageOpen && !isMac",
    ),
    ("mod+alt+3", "usage.period.month", "usagePageOpen && isMac"),
    (
        "mod+alt+4",
        "usage.period.quarter",
        "usagePageOpen && isMac",
    ),
];

fn default_specs() -> impl Iterator<Item = (String, String, Option<String>)> {
    let owned = |&(key, command, when): &(&str, &str, &str)| {
        let when = (!when.is_empty()).then(|| when.to_owned());
        (key.to_owned(), command.to_owned(), when)
    };
    let jumps = |prefix: &'static str, when: &'static str| {
        (1..=9).map(move |n| {
            (
                format!("mod+{n}"),
                format!("{prefix}.{n}"),
                Some(when.to_owned()),
            )
        })
    };
    DEFAULTS
        .iter()
        .map(owned)
        .chain(jumps("thread.jump", "!modelPickerOpen && isDesktop"))
        .chain(jumps("modelPicker.jump", "modelPickerOpen && isDesktop"))
        .chain(USAGE_DEFAULTS.iter().map(owned))
}

/// The bindings a new keybindings file holds, in order.
pub static DEFAULT_RULES: LazyLock<Vec<KeybindingRule>> = LazyLock::new(|| {
    default_specs()
        .filter_map(|(key, command, when)| rule(&key, &command, when.as_deref()))
        .collect()
});

pub static DEFAULT_RESOLVED: LazyLock<Vec<ResolvedKeybindingRule>> =
    LazyLock::new(|| compile_all(&DEFAULT_RULES));

/// Says which defaults a client has, so only overrides need to be sent.
#[must_use]
pub fn defaults_digest() -> &'static str {
    static DIGEST: LazyLock<String> = LazyLock::new(|| {
        canonical_json_digest(&json!({
            "maxCount": MAX_KEYBINDINGS,
            "defaults": *DEFAULT_RESOLVED,
        }))
    });
    &DIGEST
}

fn rule(key: &str, command: &str, when: Option<&str>) -> Option<KeybindingRule> {
    let mut value = json!({"key": key, "command": command});
    if let Some(when) = when {
        value["when"] = when.into();
    }
    serde_json::from_value(value).ok()
}

#[must_use]
pub fn command_name(command: &KeybindingCommand) -> String {
    match serde_json::to_value(command) {
        Ok(Value::String(name)) => name,
        _ => String::new(),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Shortcut {
    key: String,
    meta: bool,
    ctrl: bool,
    shift: bool,
    alt: bool,
    primary: bool,
}

fn parse_shortcut(value: &str) -> Option<Shortcut> {
    let lower = value.to_lowercase();
    let mut tokens: Vec<&str> = lower.split('+').map(str::trim).collect();
    let mut empty = 0;
    while tokens.last() == Some(&"") {
        empty += 1;
        tokens.pop();
    }
    // Two empty tokens at the end spell the plus key.
    match empty {
        0 => {}
        2 => tokens.push("+"),
        _ => return None,
    }
    if tokens.iter().any(|token| token.is_empty()) {
        return None;
    }
    let mut key = None;
    let mut shortcut = Shortcut {
        key: String::new(),
        meta: false,
        ctrl: false,
        shift: false,
        alt: false,
        primary: false,
    };
    for token in tokens {
        match token {
            "cmd" | "meta" => shortcut.meta = true,
            "ctrl" | "control" => shortcut.ctrl = true,
            "shift" => shortcut.shift = true,
            "alt" | "option" => shortcut.alt = true,
            "mod" => shortcut.primary = true,
            token => {
                if key.is_some() || token.contains(char::is_whitespace) {
                    return None;
                }
                key = Some(match token {
                    "space" => " ",
                    "esc" => "escape",
                    other => other,
                });
            }
        }
    }
    shortcut.key = key?.to_owned();
    Some(shortcut)
}

fn encode_shortcut(shortcut: &Shortcut) -> Option<String> {
    let mut parts = Vec::new();
    for (set, name) in [
        (shortcut.primary, "mod"),
        (shortcut.meta, "meta"),
        (shortcut.ctrl, "ctrl"),
        (shortcut.alt, "alt"),
        (shortcut.shift, "shift"),
    ] {
        if set {
            parts.push(name);
        }
    }
    let key = shortcut.key.as_str();
    if key.is_empty() || (key != "+" && key.contains('+')) {
        return None;
    }
    parts.push(if key == " " { "space" } else { key });
    Some(parts.join("+"))
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum When {
    Identifier(String),
    Not(Box<When>),
    And(Box<When>, Box<When>),
    Or(Box<When>, Box<When>),
}

impl When {
    fn encode(&self) -> String {
        match self {
            Self::Identifier(name) => name.clone(),
            Self::Not(node) => format!("!({})", node.encode()),
            Self::And(left, right) => format!("({} && {})", left.encode(), right.encode()),
            Self::Or(left, right) => format!("({} || {})", left.encode(), right.encode()),
        }
    }

    fn json(&self) -> Value {
        match self {
            Self::Identifier(name) => json!({"type": "identifier", "name": name}),
            Self::Not(node) => json!({"type": "not", "node": node.json()}),
            Self::And(left, right) => {
                json!({"type": "and", "left": left.json(), "right": right.json()})
            }
            Self::Or(left, right) => {
                json!({"type": "or", "left": left.json(), "right": right.json()})
            }
        }
    }
}

#[derive(Debug, PartialEq)]
enum Token<'a> {
    Name(&'a str),
    Not,
    And,
    Or,
    Open,
    Close,
}

fn tokenize(expression: &str) -> Option<Vec<Token<'_>>> {
    let mut tokens = Vec::new();
    let mut rest = expression;
    while let Some(first) = rest.chars().next() {
        let (token, length) = if first.is_whitespace() {
            (None, first.len_utf8())
        } else if rest.starts_with("&&") {
            (Some(Token::And), 2)
        } else if rest.starts_with("||") {
            (Some(Token::Or), 2)
        } else if first == '!' {
            (Some(Token::Not), 1)
        } else if first == '(' {
            (Some(Token::Open), 1)
        } else if first == ')' {
            (Some(Token::Close), 1)
        } else if first.is_ascii_alphabetic() || first == '_' {
            let end = rest
                .find(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-')))
                .unwrap_or(rest.len());
            (Some(Token::Name(&rest[..end])), end)
        } else {
            return None;
        };
        tokens.extend(token);
        rest = &rest[length..];
    }
    Some(tokens)
}

struct Parser<'a> {
    tokens: Vec<Token<'a>>,
    at: usize,
}

impl Parser<'_> {
    fn eat(&mut self, token: &Token<'_>) -> bool {
        let found = self.tokens.get(self.at) == Some(token);
        self.at += usize::from(found);
        found
    }

    fn or(&mut self, depth: usize) -> Option<When> {
        let mut left = self.and(depth)?;
        while self.eat(&Token::Or) {
            left = When::Or(Box::new(left), Box::new(self.and(depth)?));
        }
        Some(left)
    }

    fn and(&mut self, depth: usize) -> Option<When> {
        let mut left = self.unary(depth)?;
        while self.eat(&Token::And) {
            left = When::And(Box::new(left), Box::new(self.unary(depth)?));
        }
        Some(left)
    }

    fn unary(&mut self, depth: usize) -> Option<When> {
        let mut negations = 0;
        while self.eat(&Token::Not) {
            negations += 1;
            if negations > MAX_WHEN_DEPTH {
                return None;
            }
        }
        if depth > MAX_WHEN_DEPTH {
            return None;
        }
        let mut node = match self.tokens.get(self.at)? {
            Token::Name(name) => {
                let name = (*name).to_owned();
                self.at += 1;
                When::Identifier(name)
            }
            Token::Open => {
                self.at += 1;
                let node = self.or(depth + 1)?;
                if !self.eat(&Token::Close) {
                    return None;
                }
                node
            }
            _ => return None,
        };
        for _ in 0..negations {
            node = When::Not(Box::new(node));
        }
        Some(node)
    }
}

fn parse_when(expression: &str) -> Option<When> {
    let mut parser = Parser {
        tokens: tokenize(expression)?,
        at: 0,
    };
    let node = parser.or(0)?;
    (parser.at == parser.tokens.len()).then_some(node)
}

/// The rule as clients match it, or `None` when its key or condition does not parse.
#[must_use]
pub fn compile(rule: &KeybindingRule) -> Option<ResolvedKeybindingRule> {
    let shortcut = parse_shortcut(&rule.key)?;
    let mut value = json!({
        "command": rule.command,
        "shortcut": {
            "key": shortcut.key,
            "metaKey": shortcut.meta,
            "ctrlKey": shortcut.ctrl,
            "shiftKey": shortcut.shift,
            "altKey": shortcut.alt,
            "modKey": shortcut.primary,
        },
    });
    if let Some(when) = &rule.when {
        value["whenAst"] = parse_when(when)?.json();
    }
    serde_json::from_value(value).ok()
}

fn last<T>(mut items: Vec<T>) -> Vec<T> {
    let excess = items.len().saturating_sub(MAX_KEYBINDINGS);
    items.drain(..excess);
    items
}

#[must_use]
pub fn compile_all(rules: &[KeybindingRule]) -> Vec<ResolvedKeybindingRule> {
    last(rules.iter().filter_map(compile).collect())
}

/// The defaults of every command `custom` does not name, then `custom`.
#[must_use]
pub fn merge_with_defaults(custom: Vec<ResolvedKeybindingRule>) -> Vec<ResolvedKeybindingRule> {
    if custom.is_empty() {
        return DEFAULT_RESOLVED.clone();
    }
    let overridden: HashSet<String> = custom.iter().map(|r| command_name(&r.command)).collect();
    let mut merged: Vec<_> = DEFAULT_RESOLVED
        .iter()
        .filter(|r| !overridden.contains(&command_name(&r.command)))
        .cloned()
        .collect();
    merged.extend(custom);
    last(merged)
}

/// What two rules must share to be the same entry of the file.
#[must_use]
pub fn identity(rule: &KeybindingRule) -> (String, String, Option<String>) {
    let key = parse_shortcut(&rule.key)
        .and_then(|shortcut| encode_shortcut(&shortcut))
        .unwrap_or_else(|| rule.key.clone());
    let when = rule
        .when
        .as_ref()
        .map(|when| parse_when(when).map_or_else(|| when.clone(), |node| node.encode()));
    (command_name(&rule.command), key, when)
}

/// The shortcut and condition alone: two commands sharing them would fight.
#[must_use]
pub fn shortcut_context(rule: &KeybindingRule) -> Option<(String, Option<String>)> {
    let key = encode_shortcut(&parse_shortcut(&rule.key)?)?;
    let when = rule
        .when
        .as_ref()
        .map(|when| parse_when(when).map_or_else(|| when.clone(), |node| node.encode()));
    Some((key, when))
}

type Grouped<'a> = HashMap<String, Vec<&'a ResolvedKeybindingRule>>;

fn group<'a>(
    rules: &'a [ResolvedKeybindingRule],
    key: impl Fn(&ResolvedKeybindingRule) -> String,
) -> Grouped<'a> {
    let mut grouped = Grouped::new();
    for rule in rules {
        grouped.entry(key(rule)).or_default().push(rule);
    }
    grouped
}

/// The modifiers a rule is pressed with. A send shortcut gains Shift when the composer already
/// uses Mod+Enter to send.
fn modifiers(rule: &ResolvedKeybindingRule, mac: bool, composer_modifier: bool) -> String {
    let shortcut: &KeybindingShortcut = &rule.shortcut;
    let mut shift = shortcut.shift_key;
    if composer_modifier
        && matches!(
            command_name(&rule.command).as_str(),
            "composer.sendAlternate" | "composer.sendBackground" | "composer.sendAndNextThread"
        )
        && shortcut.key == "enter"
        && shortcut.mod_key
        && !(shortcut.meta_key || shortcut.ctrl_key || shortcut.alt_key)
    {
        shift = true;
    }
    let meta = shortcut.meta_key || (mac && shortcut.mod_key);
    let ctrl = shortcut.ctrl_key || (!mac && shortcut.mod_key);
    format!("{meta}|{ctrl}|{shift}|{}", shortcut.alt_key)
}

/// The rules of `resolved` that a client holding the defaults cannot work out itself, or all of
/// them when merging those back would change which shortcut wins.
#[must_use]
pub fn extract_overrides(resolved: &[ResolvedKeybindingRule]) -> Vec<ResolvedKeybindingRule> {
    let by_command = |rule: &ResolvedKeybindingRule| command_name(&rule.command);
    let defaults = group(&DEFAULT_RESOLVED, by_command);
    let current = group(resolved, by_command);
    let overridden: HashSet<&String> = current
        .iter()
        .filter(|(command, rules)| defaults.get(*command) != Some(*rules))
        .map(|(command, _)| command)
        .collect();
    if overridden.is_empty() && resolved == DEFAULT_RESOLVED.as_slice() {
        return Vec::new();
    }
    let overrides: Vec<_> = resolved
        .iter()
        .filter(|rule| overridden.contains(&command_name(&rule.command)))
        .cloned()
        .collect();
    if overrides.len() >= resolved.len() {
        return resolved.to_vec();
    }
    let merged = merge_with_defaults(overrides.clone());
    let same = merged.len() == resolved.len()
        && group(&merged, by_command) == current
        && [(true, false), (true, true), (false, false), (false, true)]
            .into_iter()
            .all(|(mac, composer)| {
                let key = |rule: &ResolvedKeybindingRule| modifiers(rule, mac, composer);
                group(&merged, key) == group(resolved, key)
            });
    if same { overrides } else { resolved.to_vec() }
}
