//! The keybindings file, and the rules compared with recorded ones.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "tests"
)]

use std::sync::Arc;

use serde_json::{Value, json};
use vanish_contracts::{
    KeybindingRule, ServerConfigIssue, ServerRemoveKeybindingInput, ServerUpsertKeybindingInput,
};
use vanish_settings::keybindings::Keybindings;
use vanish_settings::keybindings::rules::{self, DEFAULT_RESOLVED, DEFAULT_RULES, MAX_KEYBINDINGS};

fn fixture() -> Value {
    serde_json::from_str(include_str!("fixtures/keybindings.json")).unwrap()
}

fn parse<T: serde::de::DeserializeOwned>(value: Value) -> T {
    serde_json::from_value(value).unwrap()
}

/// A recorded rule, or a condition in it, for a computer that is no Mac.
fn without_mac(value: &mut Value) {
    if let Some(when) = value["when"].as_str() {
        value["when"] = when
            .replace(" && !isMac", "")
            .replace("isMac || ", "")
            .into();
    }
    if value["right"]["node"]["name"] == "isMac" {
        *value = value["left"].take();
    } else if value["left"]["name"] == "isMac" {
        *value = value["right"].take();
    }
    for part in ["whenAst", "left", "right"] {
        if value.get(part).is_some() {
            without_mac(&mut value[part]);
        }
    }
}

#[test]
fn defaults_and_compiled_rules_match_the_recording() {
    let fixture = fixture();
    // The recording has shortcuts for macOS too, which there is no Vanish for, and the others say
    // that they are not for it.
    let recorded = |name: &str, for_mac: fn(&Value) -> bool| {
        let mut rules = fixture[name].clone();
        let list = rules.as_array_mut().unwrap();
        list.retain(|rule| !for_mac(rule));
        list.iter_mut().for_each(without_mac);
        rules
    };
    // These have a shortcut since after the recording: the list of subagents at work is new, and a
    // second thread in the same folder had none. The remotes panel, sidebar search and releasing
    // a session without closing the chat were added later too.
    let ours = |mut rules: Value| {
        let list = rules.as_array_mut().unwrap();
        let before = list.len();
        let new = [
            "thread.goToAgents",
            "chat.newOnBranch",
            "git.homes",
            "thread.releaseSession",
            "sidebar.find",
        ];
        list.retain(|rule| !new.contains(&rule["command"].as_str().unwrap()));
        assert_eq!(list.len() + new.len(), before);
        rules
    };
    assert_eq!(
        ours(serde_json::to_value(&*DEFAULT_RULES).unwrap()),
        recorded("defaults", |rule| rule["when"]
            .as_str()
            .is_some_and(|when| when.ends_with("&& isMac")))
    );
    assert_eq!(
        ours(serde_json::to_value(&*DEFAULT_RESOLVED).unwrap()),
        recorded("resolvedDefaults", |rule| rule["whenAst"]["right"]["name"]
            == "isMac")
    );
    for case in fixture["compiled"].as_array().unwrap() {
        let rule: KeybindingRule = match serde_json::from_value(case["rule"].clone()) {
            Ok(rule) => rule,
            // The contracts refuse it before it can be compiled.
            Err(_) => {
                assert_eq!(case["resolved"], Value::Null, "{case}");
                continue;
            }
        };
        let resolved = serde_json::to_value(rules::compile(&rule)).unwrap();
        assert_eq!(resolved, case["resolved"], "{}", case["rule"]);
    }
}

fn upsert(value: Value) -> ServerUpsertKeybindingInput {
    parse(value)
}

/// Version 0.1.0 wrote its defaults with conditions about `isMac` into the file.
#[test]
fn a_file_that_names_the_mac_still_loads_and_its_defaults_are_defaults() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("keybindings.json");
    let entries = json!([
        {"key": "ctrl+alt+[", "command": "terminal.previous", "when": "terminalFocus && !isMac"},
        {"key": "ctrl+enter", "command": "thread.steerQueuedMessage", "when": "!terminalFocus && (!editableFocus || composerFocus) && (isMac || !composerFocus || composerEmpty)"},
        {"key": "mod+shift+3", "command": "usage.period.month", "when": "usagePageOpen && !isMac"},
        {"key": "mod+y", "command": "chat.new", "when": "terminalFocus || isMac"},
    ]);
    std::fs::write(&path, entries.to_string()).unwrap();
    let state = Keybindings::new(path.clone()).snapshot().unwrap();
    assert!(state.issues.is_empty());
    let conditions = |command: &str| -> Vec<String> {
        let rules = serde_json::to_value(&state.keybindings).unwrap();
        let own = rules.as_array().unwrap().iter();
        own.filter(|rule| rule["command"] == command)
            .map(|rule| rule["whenAst"].to_string())
            .collect()
    };
    let named: Vec<&str> = [
        "terminal.previous",
        "thread.steerQueuedMessage",
        "usage.period.month",
    ]
    .into_iter()
    .filter(|command| {
        conditions(command)
            .iter()
            .any(|when| when.contains("isMac"))
    })
    .collect();
    assert!(named.is_empty(), "{named:?}");
    assert!(conditions("chat.new")[0].contains("isMac"));
}

fn file(path: &std::path::Path) -> Vec<Value> {
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

#[test]
fn a_new_file_gets_the_defaults_and_keeps_the_users_shortcuts() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("keybindings.json");
    let store = Keybindings::new(path.clone());
    store.sync_defaults().unwrap();
    assert_eq!(file(&path).len(), DEFAULT_RULES.len());

    // The user takes a default's shortcut for something else: that default is not added back.
    std::fs::write(&path, r#"[{"key":"mod+b","command":"script.a.run"}]"#).unwrap();
    store.sync_defaults().unwrap();
    let entries = file(&path);
    assert!(!entries.iter().any(|e| e["command"] == "sidebar.toggle"));
    assert_eq!(entries.last().unwrap()["command"], "script.a.run");
    assert!(entries.len() <= MAX_KEYBINDINGS);
}

#[test]
fn problems_are_reported_and_the_file_is_left_alone() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("keybindings.json");
    let store = Keybindings::new(path.clone());

    std::fs::write(&path, "{ nope").unwrap();
    store.sync_defaults().unwrap();
    let state = store.snapshot().unwrap();
    assert!(matches!(
        state.issues[..],
        [ServerConfigIssue::KeybindingsMalformedConfig(_)]
    ));
    let input = upsert(json!({"key": "mod+y", "command": "chat.new"}));
    assert_eq!(
        store.upsert(&input).unwrap_err().detail,
        "expected JSON array"
    );
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "{ nope");

    let text = "[\n // mine\n {\"key\":\"mod+y\",\"command\":\"chat.new\"}, {\"key\":\"mod+\",\"command\":\"chat.new\"},\n]";
    std::fs::write(&path, text).unwrap();
    let state = store.reload().unwrap();
    assert!(matches!(
        &state.issues[..],
        [ServerConfigIssue::KeybindingsInvalidEntry(issue)] if issue.index == 1.0
    ));
    // Saving keeps the entry this build cannot use.
    store
        .upsert(&upsert(json!({"key": "mod+u", "command": "chat.newLocal"})))
        .unwrap();
    assert!(file(&path).iter().any(|e| e["key"] == "mod+"));
}

#[test]
fn saving_and_removing_a_shortcut() {
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("keybindings.json");
    let store = Arc::new(Keybindings::new(path.clone()));
    let mut changes = store.subscribe();

    // Saving one shortcut of a command keeps the other one it had by default.
    store
        .upsert(&upsert(
            json!({"key": "mod+y", "command": "chat.new", "when": "!terminalFocus"}),
        ))
        .unwrap();
    let keys: Vec<Value> = file(&path).iter().map(|e| e["key"].clone()).collect();
    assert_eq!(keys, [json!("mod+n"), json!("mod+shift+o"), json!("mod+y")]);
    assert!(changes.try_recv().is_ok());

    store
        .upsert(&upsert(json!({
            "key": "mod+i", "command": "chat.new", "when": "!terminalFocus",
            "replace": {"key": "mod+y", "command": "chat.new", "when": "!terminalFocus"},
        })))
        .unwrap();
    assert_eq!(file(&path).len(), 3);
    let remove: ServerRemoveKeybindingInput =
        parse(json!({"key": "MOD+I", "command": "chat.new", "when": "!terminalFocus"}));
    store.remove(&remove).unwrap();
    assert_eq!(file(&path).len(), 2);
}
