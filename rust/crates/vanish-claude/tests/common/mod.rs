#![allow(
    clippy::expect_used,
    clippy::panic,
    reason = "test helpers fail by panicking"
)]
// Each test binary uses its own part of this.
#![allow(dead_code)]

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::Duration;

use vanish_claude::{Account, Claude, Event, Session, WorkerConfig};

/// A config folder that does not exist.
pub const NO_ACCOUNT: &str = "/vanish-test-no-account";

pub fn crate_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn file_url(path: &std::path::Path) -> String {
    let path = path.display().to_string().replace('\\', "/");
    format!(
        "file://{}{path}",
        if path.starts_with('/') { "" } else { "/" }
    )
}

/// A worker that loads the fake SDK.
pub fn fake_worker(idle_timeout: Duration) -> Claude {
    let hooks = crate_dir().join("tests/fake/hooks.mjs");
    Claude::new(WorkerConfig {
        // The Node.js that ships can be tried with `VANISH_TEST_NODE`.
        runtime: std::env::var_os("VANISH_TEST_NODE").map_or("node".into(), PathBuf::from),
        runtime_args: vec!["--import".into(), file_url(&hooks).into()],
        script: crate_dir().join("worker/worker.mjs"),
        idle_timeout,
    })
}

/// An account whose `claude` environment is this process's, plus `extra`.
pub fn account(extra: &[(&str, &str)]) -> Account {
    let mut env: BTreeMap<String, String> = std::env::vars().collect();
    // No test may look into the real account of whoever runs it.
    env.insert("CLAUDE_CONFIG_DIR".to_owned(), NO_ACCOUNT.to_owned());
    env.extend(
        extra
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned())),
    );
    Account {
        base_env: Some(env),
        ..Account::default()
    }
}

pub async fn next(session: &mut Session) -> Option<Event> {
    tokio::time::timeout(Duration::from_secs(30), session.next_event())
        .await
        .expect("an event within 30 s")
}
