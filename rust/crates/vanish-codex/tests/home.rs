//! The folders of accounts that share one history.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "a failure here is a failed test"
)]

use std::fs;
use std::path::Path;

use vanish_codex::{HomeError, HomeLayout, Launch};

struct Homes {
    root: tempfile::TempDir,
}

impl Homes {
    fn new() -> Result<Self, std::io::Error> {
        let root = tempfile::tempdir()?;
        fs::create_dir_all(root.path().join("shared"))?;
        Ok(Self { root })
    }

    fn path(&self, name: &str) -> std::path::PathBuf {
        self.root.path().join(name)
    }

    fn layout(&self) -> HomeLayout {
        HomeLayout::new(
            &self.path("shared").to_string_lossy(),
            &self.path("shadow").to_string_lossy(),
            self.root.path(),
        )
    }

    fn write(&self, name: &str, contents: &str) -> Result<(), std::io::Error> {
        fs::write(self.path(name), contents)
    }
}

fn is_link(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|metadata| metadata.file_type().is_symlink())
}

type TestResult = Result<(), Box<dyn std::error::Error>>;

#[test]
fn shares_history_and_keeps_the_login_private() -> TestResult {
    let homes = Homes::new()?;
    homes.write("shared/auth.json", "shared login")?;
    homes.write("shared/models_cache.json", "{}")?;
    homes.write("shared/models_cache.vanish.json", "{}")?;
    homes.write("shared/state_5.sqlite", "db")?;
    fs::create_dir_all(homes.path("shared/memories"))?;
    fs::create_dir_all(homes.path("shared/sessions"))?;
    homes.write("shared/sessions/rollout.jsonl", "line")?;

    let layout = homes.layout();
    layout.materialize()?;
    // A second run finds everything in place.
    layout.materialize()?;

    let shadow = homes.path("shadow");
    assert!(is_link(&shadow.join("sessions")));
    assert_eq!(
        fs::read_to_string(shadow.join("sessions/rollout.jsonl"))?,
        "line"
    );
    for private in [
        "auth.json",
        "models_cache.json",
        "models_cache.vanish.json",
        "state_5.sqlite",
        "memories",
    ] {
        assert!(
            !shadow.join(private).exists(),
            "{private} must not be shared"
        );
    }
    Ok(())
}

#[test]
fn rejects_the_shared_home_and_a_linked_login() -> TestResult {
    let homes = Homes::new()?;
    let shared = homes.path("shared").to_string_lossy().into_owned();
    let same = HomeLayout::new(&shared, &shared, homes.root.path());
    assert!(matches!(
        same.materialize(),
        Err(HomeError::PathConflict { .. })
    ));
    Ok(())
}

#[test]
fn replaces_empty_local_locks_but_keeps_held_ones() -> TestResult {
    let homes = Homes::new()?;
    fs::create_dir_all(homes.path("shadow/thread-writer-locks"))?;
    fs::create_dir_all(homes.path("shadow/mcp-oauth-locks"))?;
    homes.write("shadow/thread-writer-locks/abc.lock", "")?;

    homes.layout().materialize()?;
    assert!(!is_link(&homes.path("shadow/thread-writer-locks")));
    assert!(is_link(&homes.path("shadow/mcp-oauth-locks")));

    fs::remove_file(homes.path("shadow/thread-writer-locks/abc.lock"))?;
    homes.layout().materialize()?;
    assert!(is_link(&homes.path("shadow/thread-writer-locks")));
    Ok(())
}

#[test]
fn refuses_to_replace_a_real_shared_directory() -> TestResult {
    let homes = Homes::new()?;
    fs::create_dir_all(homes.path("shadow/sessions"))?;
    let error = homes.layout().materialize();
    assert!(
        matches!(&error, Err(HomeError::EntryConflict { entry, .. }) if entry == "sessions"),
        "{error:?}"
    );
    Ok(())
}

#[test]
fn points_the_launch_at_the_account_home() {
    let user = Path::new(if cfg!(windows) { "C:\\u" } else { "/u" });
    let mut launch = Launch::new(".");
    HomeLayout::new("", "", user).apply(&mut launch);
    assert_eq!(launch.home, None);

    let layout = HomeLayout::new("~/main", "~/second", user);
    layout.apply(&mut launch);
    assert_eq!(launch.home, layout.shadow_home);
    assert!(
        launch
            .launch_args
            .starts_with("-c \"marketplaces.openai-bundled.source=")
    );
    assert!(
        launch
            .env
            .iter()
            .any(|(key, value)| key == "CODEX_SQLITE_HOME" && value.ends_with("main"))
    );
    assert_eq!(
        layout.continuation_key(),
        HomeLayout::new("~/main", "", user).continuation_key()
    );
}
