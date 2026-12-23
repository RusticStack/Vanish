//! Where the data lives, who owns it, and noticing changes to files.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "tests"
)]

use std::ffi::OsString;
use std::path::Path;
use std::time::Duration;

use vanish_settings::ownership::{self, OwnerLock, RuntimeState};
use vanish_settings::paths::{self, DataFolderError, DataPaths};
use vanish_settings::watch;

#[test]
fn the_data_folder_is_never_another_programs() {
    let home = tempfile::tempdir().unwrap();
    let home = home.path();
    let none = |_: &str| None;
    let base = paths::base_dir(None, home, &none).unwrap();
    assert_eq!(base, home.join(".vanish"));
    assert_ne!(base, home.join(".t3"));
    // T3 Code's variable does not move it.
    let other = home.join("t3-elsewhere");
    let env = |name: &str| (name == "T3CODE_HOME").then(|| OsString::from(other.as_os_str()));
    assert_eq!(
        paths::base_dir(None, home, &env).unwrap(),
        home.join(".vanish")
    );
    for foreign in [
        home.join(".t3"),
        home.join(".t3").join("userdata"),
        home.join(".orca"),
        other.clone(),
        // Holds them.
        home.to_path_buf(),
    ] {
        let refused = paths::base_dir(Some(&foreign), home, &env);
        assert!(
            matches!(refused, Err(DataFolderError::Foreign { .. })),
            "{foreign:?}"
        );
    }
    assert!(matches!(
        paths::base_dir(Some(Path::new("relative")), home, &none),
        Err(DataFolderError::Relative { .. })
    ));
    let data = DataPaths::new(base);
    data.ensure().unwrap();
    assert!(data.state_dir.is_dir());
    assert!(!home.join(".t3").exists());
}

#[test]
fn one_server_owns_a_data_folder() {
    let folder = tempfile::tempdir().unwrap();
    let state_dir = folder.path().join("userdata");
    let lock = OwnerLock::claim(&state_dir).unwrap();
    assert!(OwnerLock::claim(&state_dir).is_err());
    drop(lock);
    OwnerLock::claim(&state_dir).unwrap();

    let path = folder.path().join("server-runtime.json");
    let state = RuntimeState::current(Some("0.0.0.0"), 4100, None);
    assert_eq!(state.origin, "http://127.0.0.1:4100");
    let published = ownership::publish(&path, &state).unwrap();
    assert_eq!(ownership::read(&path).unwrap().port, 4100);
    drop(published);
    assert!(!path.exists());
}

async fn changed(watch: &mut watch::Watch) {
    tokio::time::timeout(Duration::from_secs(20), watch.changed())
        .await
        .expect("no change noticed")
        .expect("watch ended");
}

#[tokio::test]
async fn a_replaced_file_and_a_replaced_folder_are_noticed() {
    let folder = tempfile::tempdir().unwrap();
    let nested = folder.path().join("state");
    std::fs::create_dir(&nested).unwrap();
    let file = nested.join("settings.json");
    let mut watch = watch::file(&file);
    std::fs::write(&file, "1").unwrap();
    changed(&mut watch).await;
    // Editors save by renaming over the file.
    std::fs::write(nested.join("tmp"), "2").unwrap();
    std::fs::rename(nested.join("tmp"), &file).unwrap();
    changed(&mut watch).await;
    // The folder itself is replaced, and changes in the new one still arrive.
    std::fs::rename(&nested, folder.path().join("old")).unwrap();
    std::fs::create_dir(&nested).unwrap();
    std::fs::write(&file, "3").unwrap();
    changed(&mut watch).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    while tokio::time::timeout(Duration::from_millis(500), watch.changed())
        .await
        .is_ok()
    {}
    std::fs::write(&file, "4").unwrap();
    changed(&mut watch).await;
}
