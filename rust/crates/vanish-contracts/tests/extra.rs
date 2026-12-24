//! Digests and sparse settings against `fixtures/extra.json`, produced by the TypeScript.

// Clippy allows these only inside test functions; the helpers here are test code too.
#![allow(clippy::expect_used, clippy::panic, clippy::unwrap_used)]

use serde::Deserialize as _;
use serde_json::{Value, json};
use vanish_contracts::{
    Method, ServerConfig, ServerSettings, ServerSettingsWirePatch, canonical_json_digest,
    server_settings_defaults_digest,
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
    assert_eq!(
        read::<ServerSettings>(&json!({})),
        ServerSettings::default()
    );
    assert_eq!(
        server_settings_defaults_digest(),
        fixtures()["settingsDefaultsDigest"]
    );
}

#[test]
fn server_config_digest_matches() {
    let fixtures = fixtures();
    for case in cases(&fixtures, "configs") {
        let config: ServerConfig = read(&case["input"]);
        let digest = config.snapshot_digest().expect("a config is JSON");
        assert_eq!(digest, case["digest"], "{}", case["input"]);
        let unchanged =
            serde_json::to_value(config.snapshot_unchanged()).expect("an event is JSON");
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
fn every_method_is_found_by_its_name() {
    for method in Method::ALL {
        assert_eq!(Method::from_name(method.name()), Some(*method));
    }
}
