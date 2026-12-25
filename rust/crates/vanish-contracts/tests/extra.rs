//! Digests against the recorded ones of `fixtures/extra.json`.

// Clippy allows these only inside test functions; the helpers here are test code too.
#![allow(clippy::expect_used, clippy::panic, clippy::unwrap_used)]

use serde_json::{Value, json};
use vanish_contracts::{Method, ServerSettings, canonical_json_digest};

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
}

#[test]
fn every_method_is_found_by_its_name() {
    for method in Method::ALL {
        assert_eq!(Method::from_name(method.name()), Some(*method));
    }
}
