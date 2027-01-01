//! The settings service on a temporary folder, and patches compared with recorded ones.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "tests"
)]

use std::sync::Arc;

use serde_json::{Value, json};
use vanish_contracts::{
    ProviderInstanceMutation, ServerSettings, ServerSettingsOperation, ServerSettingsPatch,
};
use vanish_http::secrets::SecretStore;
use vanish_settings::settings::{Settings, patch};

fn typed(value: &Value) -> Value {
    let typed: ServerSettings = serde_json::from_value(value.clone()).unwrap();
    serde_json::to_value(typed).unwrap()
}

/// What the recorded server told and took under names of older clients. Nothing here reads them.
const OLDER: [&str; 9] = [
    "automaticGitFetchInterval",
    "backgroundActivityProfile",
    "compactIdleThreads",
    "projectAgentBrowserAccessOverrides",
    "projectAutoPullOverrides",
    "projectScriptOverrides",
    "providerHealthRefreshInterval",
    "sourceControlHosts",
    "textGenerators",
];
/// For older clients, the recorded server kept `providerInstances` of a project when a patch left it
/// out. Here the whole entry is replaced.
const KEEPS_ACCOUNTS: usize = 40;

#[test]
fn patches_change_settings_as_recorded() {
    let fixture: Value =
        serde_json::from_str(include_str!("fixtures/settings-patches.json")).unwrap();
    let mut expected = fixture["start"].clone();
    // As in every file that was read.
    expected["idleCompaction"] = "onReturn".into();
    for (step, case) in fixture["steps"].as_array().unwrap().iter().enumerate() {
        let current = typed(&expected);
        for (key, value) in case["changed"].as_object().unwrap() {
            expected[key] = value.clone();
        }
        let is_older = |name: &str| OLDER.contains(&name);
        let patched = case["patch"].as_object().unwrap();
        if step == KEEPS_ACCOUNTS || patched.keys().any(|name| is_older(name)) {
            continue;
        }
        let sent: ServerSettingsPatch = serde_json::from_value(case["patch"].clone()).unwrap();
        let sent = serde_json::to_value(sent).unwrap();
        let actual = typed(&patch::apply(&current, &sent));
        let expected = typed(&expected);
        for (key, value) in expected.as_object().unwrap() {
            if !is_older(key) {
                assert_eq!(&actual[key], value, "step {step} {}: {key}", case["patch"]);
            }
        }
    }
}

fn store() -> (tempfile::TempDir, Settings) {
    let folder = tempfile::tempdir().unwrap();
    let secrets = SecretStore::open(folder.path().join("secrets")).unwrap();
    let settings = Settings::new(folder.path().join("settings.json"), secrets);
    (folder, settings)
}

fn change(value: Value) -> ServerSettingsPatch {
    serde_json::from_value(value).unwrap()
}

fn file(settings: &Settings) -> Value {
    serde_json::from_str(&std::fs::read_to_string(settings.path()).unwrap()).unwrap()
}

fn json_of(settings: &Arc<ServerSettings>) -> Value {
    serde_json::to_value(settings.as_ref()).unwrap()
}

#[test]
fn protecting_this_pc_is_opt_in_and_disabling_restores_the_original_file() {
    let (_folder, store) = store();
    assert!(!store.get().unwrap().protect_this_pc);
    let enabled = store
        .update(&change(json!({"protectThisPc": true})))
        .unwrap();
    assert!(enabled.protect_this_pc);
    assert_eq!(file(&store), json!({"protectThisPc": true}));
    let disabled = store
        .update(&change(json!({"protectThisPc": false})))
        .unwrap();
    assert!(!disabled.protect_this_pc);
    assert_eq!(file(&store), json!({}));
}

#[test]
fn new_threads_have_full_access_until_the_user_chooses_otherwise() {
    let (_folder, store) = store();
    let mode = |store: &Settings| json_of(&store.get().unwrap())["defaultRuntimeMode"].clone();
    assert_eq!(mode(&store), "full-access");
    store
        .update(&change(json!({"defaultRuntimeMode": "approval-required"})))
        .unwrap();
    assert_eq!(mode(&store), "approval-required");
}

#[test]
fn the_file_holds_only_what_differs_from_the_defaults() {
    let (_folder, store) = store();
    let mut changes = store.subscribe();
    let updated = store
        .update(&change(json!({"addProjectBaseDirectory": "~/code"})))
        .unwrap();
    assert_eq!(json_of(&updated)["addProjectBaseDirectory"], "~/code");
    assert!(changes.try_recv().is_ok());
    assert_eq!(file(&store), json!({"addProjectBaseDirectory": "~/code"}));
}

#[test]
fn secrets_are_kept_apart_and_never_sent_to_clients() {
    let (folder, store) = store();
    std::fs::write(
        store.path(),
        r#"{"providerInstances":{"codex":{"driver":"codex","environment":[
            {"name":"TOKEN","value":"sk-typed","sensitive":true}]}}}"#,
    )
    .unwrap();
    let settings = store.get().unwrap();
    assert_eq!(
        json_of(&settings)["providerInstances"]["codex"]["environment"][0]["value"],
        "sk-typed"
    );
    let sent = serde_json::to_string(&store.for_client(&settings).unwrap()).unwrap();
    assert!(!sent.contains("sk-typed"));
    // The next save moves it out of the file, and it is still in force.
    let saved = store
        .update(&change(json!({"addProjectBaseDirectory": "x"})))
        .unwrap();
    assert!(
        !std::fs::read_to_string(store.path())
            .unwrap()
            .contains("sk-typed")
    );
    assert_eq!(
        json_of(&saved)["providerInstances"]["codex"]["environment"][0]["value"],
        "sk-typed"
    );
    assert!(
        std::fs::read_dir(folder.path().join("secrets"))
            .unwrap()
            .count()
            > 0
    );
}

#[test]
fn an_older_file_that_names_what_is_gone_still_loads() {
    let (_folder, store) = store();
    std::fs::write(
        store.path(),
        r#"{"addProjectBaseDirectory": "~/code",
            "secretProviders": {"work": {"kind": "one_password", "label": "Work"}},
            "usageLimitSources": {"work": {"kind": "http", "url": "https://a.example/quota"}},
            "compactIdleThreads": true, "backgroundActivityProfile": "performance",
            "projectScriptOverrides": {"p": []}, "deviceOnboardingCompleted": true,
            "observability": {"otlpLogsUrl": "http://localhost:4318"},
            "providerInstances": {
                "codex": {"driver": "codex", "environment": [{"name": "TOKEN", "value": "",
                    "sensitive": true, "secret": {"provider": "work", "reference": "op://a/b"}}]},
                "agy": {"driver": "antigravity",
                    "config": {"apiKey": {"provider": "work", "reference": "op://a/c"}}}},
            "sourceControlHosts": {"github": {"tokens": {
                "github.com": {"provider": "work", "reference": "op://a/d"}}}}}"#,
    )
    .unwrap();
    let settings = json_of(&store.get().unwrap());
    assert_eq!(*store.file_failure().borrow(), None);
    assert_eq!(settings["addProjectBaseDirectory"], "~/code");
    let accounts = &settings["providerInstances"];
    assert_eq!(accounts["codex"]["environment"][0]["value"], "");
    assert_eq!(accounts["agy"]["config"]["apiKey"], "");
    store
        .update(&change(json!({"addProjectBaseDirectory": "x"})))
        .unwrap();
    assert!(!file(&store).to_string().contains("work"));
}

#[test]
fn an_unreadable_file_is_kept_and_refuses_changes() {
    let (_folder, store) = store();
    std::fs::write(store.path(), "{ broken").unwrap();
    let settings = json_of(&store.get().unwrap());
    assert_eq!(settings["defaultRuntimeMode"], "approval-required");
    assert_eq!(settings["enableAgentBrowserAccess"], false);
    let mut failure = store.file_failure();
    assert!(failure.borrow_and_update().is_some());
    let error = store
        .update(&change(json!({"addProjectBaseDirectory": "x"})))
        .unwrap_err();
    assert_eq!(error.operation, ServerSettingsOperation::ReadFile);
    assert_eq!(std::fs::read_to_string(store.path()).unwrap(), "{ broken");
    // Another fault is told, without the value that is wrong.
    std::fs::write(store.path(), r#"{"providerInstances": "sk-typed"}"#).unwrap();
    store.reload().unwrap();
    assert!(failure.has_changed().unwrap());
    let told = failure.borrow_and_update().clone().unwrap();
    assert!(
        told.contains("expected") && !told.contains("sk-typed"),
        "{told}"
    );
    // A repair is told also when the settings stay what they were.
    std::fs::write(store.path(), "{}").unwrap();
    store.reload().unwrap();
    assert_eq!(*failure.borrow_and_update(), None);
}

#[test]
fn hand_written_shapes_are_read() {
    let (_folder, store) = store();
    std::fs::write(
        store.path(),
        r#"{
          // as server docs write one
          "mcpServers": {"db": {"command": "db-mcp", "env": {"A": "1"}, "disabled": true}},
          "providerInstances": {"work": {"driver": "codex", "binaryPath": "/opt/codex",
            "config": {"enabled": false}}},
        }"#,
    )
    .unwrap();
    let settings = json_of(&store.get().unwrap());
    assert_eq!(settings["mcpServers"]["db"]["transport"]["type"], "stdio");
    assert_eq!(settings["mcpServers"]["db"]["enabled"], false);
    let work = &settings["providerInstances"]["work"];
    assert_eq!(work["config"]["binaryPath"], "/opt/codex");
    assert_eq!(work["enabled"], false);
}

#[test]
fn a_disabled_text_generation_provider_is_replaced() {
    let (_folder, store) = store();
    let updated = store
        .update(&change(json!({"providerInstances": {
            "codex": {"driver": "codex", "enabled": false},
        }})))
        .unwrap();
    assert_eq!(
        json_of(&updated)["textGenerationModelSelection"]["instanceId"],
        "claudeAgent"
    );
}

/// The original also falls back to Antigravity. Google's terms do not allow it as a model for
/// short texts, so a choice of it counts like one of an account that is off.
#[test]
fn agents_for_chats_only_are_never_the_text_generation_provider() {
    for driver in ["antigravity", "devin", "grok"] {
        check_text_fallback(driver);
    }
}

fn check_text_fallback(driver: &str) {
    let (_folder, store) = store();
    let chosen = |instances| {
        let updated = store.update(&change(json!({ "providerInstances": instances })));
        let updated = json_of(&updated.unwrap());
        updated["textGenerationModelSelection"]["instanceId"].clone()
    };
    let off = |driver: &str| json!({ "driver": driver, "enabled": false });
    let id = if driver == "antigravity" {
        "agy"
    } else {
        driver
    };
    let agent = json!({ "driver": driver, "enabled": true });
    let nobody = json!({ "codex": off("codex"), "claudeAgent": off("claudeAgent"), (id): agent });
    assert_eq!(chosen(nobody), "codex");

    let selection = json!({ "instanceId": id, "model": "any" });
    let stored = json!({ "textGenerationModelSelection": selection });
    store.update(&change(stored)).unwrap();
    let on = json!({ "driver": "codex", "enabled": true });
    assert_eq!(chosen(json!({ "codex": on, (id): agent })), "codex");
}

#[test]
fn removing_an_instance_forgets_it_and_leaves_its_account_folder() {
    let (folder, store) = store();
    let account = folder.path().join("account");
    std::fs::create_dir(&account).unwrap();
    std::fs::write(account.join("login"), "vendor's own").unwrap();
    let instance = json!({"driver": "codex", "config": {"homePath": account}});
    let create: ProviderInstanceMutation = serde_json::from_value(
        json!({"operation": "create", "instanceId": "work", "instance": instance}),
    )
    .unwrap();
    let nothing = change(json!({}));
    store.update_provider_instance(&create, &nothing).unwrap();
    let error = store
        .update_provider_instance(&create, &nothing)
        .unwrap_err();
    assert_eq!(
        error.operation,
        ServerSettingsOperation::CreateProviderInstance
    );
    store
        .update(&change(
            json!({"defaultModelSelection": {"instanceId": "work", "model": "m"}}),
        ))
        .unwrap();

    let remove: ProviderInstanceMutation =
        serde_json::from_value(json!({"operation": "remove", "instanceId": "work"})).unwrap();
    let updated = json_of(&store.update_provider_instance(&remove, &nothing).unwrap());
    assert_eq!(updated["providerInstances"].get("work"), None);
    assert_eq!(updated["defaultModelSelection"], Value::Null);
    assert_eq!(
        std::fs::read_to_string(account.join("login")).unwrap(),
        "vendor's own"
    );
}
