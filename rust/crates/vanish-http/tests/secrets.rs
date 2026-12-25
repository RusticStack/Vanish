#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use serde_json::{Value, json};
use vanish_http::secrets::SecretStore;
use vanish_http::settings_secrets::{self, Change};

#[test]
fn a_typed_key_moves_to_the_store_and_only_a_marker_is_shown() {
    let dir = tempfile::tempdir().unwrap();
    let store = SecretStore::open(dir.path()).unwrap();
    let account = json!({ "driver": "antigravity", "config": { "apiKey": "sk-typed" } });
    let typed = json!({ "providerInstances": { "agy": account } });
    let key = |settings: &Value| settings["providerInstances"]["agy"]["config"]["apiKey"].clone();
    let file = settings_secrets::move_inline(&typed, &store);
    assert!(!file.to_string().contains("sk-typed"));
    let full = settings_secrets::materialize(&file, &store).unwrap();
    assert_eq!(key(&full), "sk-typed");
    let shown = settings_secrets::redact(&file);
    assert_eq!(key(&shown), settings_secrets::REDACTED);

    // A save that sends the marker back keeps the value; one without the account forgets it.
    let (file, changes) = settings_secrets::plan(&file, &shown);
    assert!(changes.is_empty());
    let (_, changes) = settings_secrets::plan(&file, &json!({}));
    assert!(matches!(&changes[..], [Change::Remove { .. }]));
}

#[test]
fn stored_secrets_are_private_files_under_safe_names() {
    let dir = tempfile::tempdir().unwrap();
    let store = SecretStore::open(dir.path().join("secrets")).unwrap();
    store.set("key", b"one").unwrap();
    store.set("key", b"two").unwrap();
    assert_eq!(store.get("key").unwrap().as_deref(), Some(&b"two"[..]));
    let files: Vec<_> = std::fs::read_dir(dir.path().join("secrets"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(files, ["key.bin"]);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = |path: &std::path::Path| path.metadata().unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&dir.path().join("secrets")), 0o700);
        assert_eq!(mode(&dir.path().join("secrets/key.bin")), 0o600);
    }
    for name in ["", "../key", "a\\b", "key:stream", "a\0b"] {
        assert!(store.set(name, b"x").is_err(), "{name:?}");
        assert!(store.get(name).is_err(), "{name:?}");
    }
    store.remove("key").unwrap();
    store.remove("key").unwrap();
    assert_eq!(store.get("key").unwrap(), None);
}
