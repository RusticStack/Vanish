#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use serde_json::json;
use vanish_http::secrets::SecretStore;
use vanish_http::settings_secrets;

#[test]
fn settings_secrets_move_to_the_store_and_back() {
    let dir = tempfile::tempdir().unwrap();
    let store = SecretStore::open(dir.path()).unwrap();
    let typed = json!({
        "textGenerators": { "a": { "apiKey": "sk-typed", "baseUrl": "https://one.example/v1" } },
    });
    let (file, changes) = settings_secrets::plan(&json!({}), &typed);
    assert!(!file.to_string().contains("sk-typed"));
    let undo = settings_secrets::apply(&store, &changes).unwrap();
    let full = settings_secrets::materialize(&file, &store).unwrap();
    assert_eq!(full["textGenerators"]["a"]["apiKey"], "sk-typed");
    let shown = settings_secrets::redact(&file);
    assert_eq!(
        shown["textGenerators"]["a"]["apiKey"],
        settings_secrets::REDACTED
    );

    // A save that sends the marker back keeps the value; one that cannot be written is undone.
    let (file, changes) = settings_secrets::plan(&file, &shown);
    assert!(changes.is_empty());
    let replaced = json!({ "textGenerators": { "a": { "apiKey": "sk-new" } } });
    let (_, changes) = settings_secrets::plan(&file, &replaced);
    settings_secrets::apply(&store, &changes)
        .unwrap()
        .roll_back(&store);
    let full = settings_secrets::materialize(&file, &store).unwrap();
    assert_eq!(full["textGenerators"]["a"]["apiKey"], "sk-typed");

    // A new address does not get the saved key.
    let mut moved = shown;
    moved["textGenerators"]["a"]["baseUrl"] = "https://two.example/v1".into();
    let moved = settings_secrets::without_redirected(&file, &moved);
    assert_eq!(moved["textGenerators"]["a"]["apiKey"], "");

    undo.roll_back(&store);
    let full = settings_secrets::materialize(&file, &store).unwrap();
    assert_eq!(full["textGenerators"]["a"]["apiKey"], "");
    let loaded = settings_secrets::move_inline(&typed, &store);
    assert!(!loaded.to_string().contains("sk-typed"));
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
