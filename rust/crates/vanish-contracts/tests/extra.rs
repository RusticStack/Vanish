//! Digests, sparse settings and scopes against `fixtures/extra.json`, produced by the TypeScript.

use serde_json::{Value, json};
use vanish_contracts::{
    AuthEnvironmentScope as Scope, Method, ServerConfig, ServerSettings, ServerSettingsWirePatch,
    canonical_json_digest, required_scopes, server_settings_defaults_digest,
};

fn fixtures() -> Value {
    serde_json::from_str(include_str!("fixtures/extra.json")).expect("fixtures are JSON")
}

fn read<T: serde::de::DeserializeOwned>(value: &Value) -> T {
    T::deserialize(value).expect("the fixture value is valid")
}

fn cases<'a>(fixtures: &'a Value, key: &str) -> &'a [Value] {
    fixtures[key].as_array().expect("a list of cases")
}

#[test]
fn digests_match() {
    let fixtures = fixtures();
    for case in cases(&fixtures, "digests") {
        let value = &case["value"];
        assert_eq!(canonical_json_digest(value), case["digest"], "{value}");
    }
}

#[test]
fn settings_defaults_match() {
    assert_eq!(read::<ServerSettings>(&json!({})), ServerSettings::default());
    assert_eq!(server_settings_defaults_digest(), fixtures()["settingsDefaultsDigest"]);
}

#[test]
fn server_config_digest_matches() {
    let fixtures = fixtures();
    for case in cases(&fixtures, "configs") {
        let config: ServerConfig = read(&case["input"]);
        assert_eq!(
            config.snapshot_digest().expect("a config is JSON"),
            case["digest"],
            "{}",
            case["input"]
        );
        let unchanged = serde_json::to_value(config.snapshot_unchanged()).expect("an event is JSON");
        assert_eq!(unchanged, case["unchanged"], "{}", case["input"]);
    }
}

#[test]
fn sparse_settings_match() {
    let fixtures = fixtures();
    for case in cases(&fixtures, "settings") {
        let settings: ServerSettings = read(&case["input"]);
        let sparse = settings.to_sparse().expect("settings are JSON");
        assert_eq!(json!(sparse), case["sparse"], "{}", case["input"]);
        assert_eq!(
            ServerSettings::from_sparse(sparse).expect("sparse settings are valid"),
            settings
        );
        let previous: ServerSettings = read(&case["previous"]);
        let patch = ServerSettingsWirePatch::between(&previous, &settings).expect("JSON");
        assert_eq!(json!(patch), case["patch"], "{}", case["input"]);
    }
}

#[test]
fn every_method_needs_the_original_scope() {
    let fixtures = fixtures();
    for method in Method::ALL {
        assert_eq!(
            json!(method.scope()),
            fixtures["scopes"][method.name()],
            "{}",
            method.name()
        );
        assert_eq!(Method::from_name(method.name()), Some(*method));
    }
}

/// The payload rules of `apps/server/src/auth/RpcAuthorization.ts`.
#[test]
fn payloads_raise_the_scope() {
    let scopes = |method: &str, payload: Value| {
        let method = Method::from_name(method).expect("a known method");
        required_scopes(method, &payload).expect("a valid payload")
    };
    let patch = |patch: Value| scopes("server.updateSettings", json!({ "patch": patch }));

    assert_eq!(patch(json!({})), [Scope::SettingsWrite]);
    assert_eq!(
        patch(json!({ "enableAssistantStreaming": true, "enablePreviewTunnel": true })),
        [Scope::SettingsWrite, Scope::AccessWrite]
    );
    assert_eq!(patch(json!({ "mcpServers": {} })), [Scope::ProvidersManage]);
    assert_eq!(
        patch(json!({ "defaultProjectScripts": [] })),
        [Scope::SettingsWrite, Scope::OrchestrationOperate]
    );
    assert_eq!(
        scopes(
            "git.preparePullRequestThread",
            json!({ "cwd": "/w", "reference": "1", "mode": "local" })
        ),
        [Scope::SourceControlWrite]
    );
    assert_eq!(
        scopes(
            "git.preparePullRequestThread",
            json!({ "cwd": "/w", "reference": "1", "mode": "worktree", "threadId": "t" })
        ),
        [Scope::SourceControlWrite, Scope::OrchestrationOperate]
    );
    assert_eq!(
        scopes("server.retryResourceTelemetry", json!({})),
        [Scope::EnvironmentMaintain, Scope::DiagnosticsRead]
    );
}
