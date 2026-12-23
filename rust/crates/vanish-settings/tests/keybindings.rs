//! The keybindings file, and the rules compared with the TypeScript output.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "tests"
)]

use std::sync::Arc;

use serde_json::{Value, json};
use vanish_contracts::{
    KeybindingRule, ResolvedKeybindingRule, ServerConfigIssue, ServerRemoveKeybindingInput,
    ServerUpsertKeybindingInput,
};
use vanish_settings::keybindings::Keybindings;
use vanish_settings::keybindings::rules::{self, DEFAULT_RESOLVED, DEFAULT_RULES, MAX_KEYBINDINGS};

fn fixture() -> Value {
    serde_json::from_str(include_str!("fixtures/keybindings.json")).unwrap()
}

fn parse<T: serde::de::DeserializeOwned>(value: Value) -> T {
    serde_json::from_value(value).unwrap()
}

#[test]
fn defaults_and_compiled_rules_match_the_typescript() {
    let fixture = fixture();
    assert_eq!(
        serde_json::to_value(&*DEFAULT_RULES).unwrap(),
        fixture["defaults"]
    );
    assert_eq!(
        serde_json::to_value(&*DEFAULT_RESOLVED).unwrap(),
        fixture["resolvedDefaults"]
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

#[test]
fn overrides_alone_rebuild_the_rules_or_everything_is_sent() {
    assert!(rules::extract_overrides(&DEFAULT_RESOLVED).is_empty());
    for custom in [
        json!([{"key": "mod+shift+y", "command": "sidebar.toggle"}]),
        json!([{"key": "mod+b", "command": "chat.new"}]),
        json!([{"key": "mod+k", "command": "script.test.run"}]),
    ] {
        let custom: Vec<KeybindingRule> = parse(custom);
        let resolved = rules::merge_with_defaults(rules::compile_all(&custom));
        let overrides = rules::extract_overrides(&resolved);
        let rebuilt = rules::merge_with_defaults(overrides);
        assert_eq!(rebuilt.len(), resolved.len());
        let commands = |rules: &[ResolvedKeybindingRule]| {
            let mut names: Vec<String> = rules
                .iter()
                .map(|r| serde_json::to_string(r).unwrap())
                .collect();
            names.sort();
            names
        };
        assert_eq!(commands(&rebuilt), commands(&resolved));
    }
}

fn upsert(value: Value) -> ServerUpsertKeybindingInput {
    parse(value)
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
