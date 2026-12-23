//! Two identical repositories, one for the TypeScript driver and one for the Rust one.

#![allow(dead_code)]

use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use vanish_git::{CommitDriver, DriverError};
use vanish_git::{Git, GitOptions};

use crate::support::{Oracle, git_env, normalize_root, run, snapshot};

/// Fixed identity and dates, so both sides create the same commits.
pub const IDENTITY: [(&str, &str); 6] = [
    ("GIT_AUTHOR_NAME", "A"),
    ("GIT_AUTHOR_EMAIL", "a@example.com"),
    ("GIT_AUTHOR_DATE", "@1700000100 +0000"),
    ("GIT_COMMITTER_NAME", "A"),
    ("GIT_COMMITTER_EMAIL", "a@example.com"),
    ("GIT_COMMITTER_DATE", "@1700000100 +0000"),
];

pub fn driver(state_dir: &Path) -> CommitDriver {
    let env = git_env()
        .into_iter()
        .chain(IDENTITY.map(|(name, value)| (name.into(), value.into())))
        .map(|(name, value)| (name, Some(value)))
        .collect();
    let git = Git::new(GitOptions {
        ceiling_directory: None,
        env,
    });
    CommitDriver::new(git, state_dir)
}

/// The same repository twice: the TypeScript side works on `ts`, the Rust side on `rust`.
pub struct Pair {
    _directory: tempfile::TempDir,
    pub ts: PathBuf,
    pub rust: PathBuf,
    pub state: PathBuf,
}

impl Pair {
    pub fn new(setup: impl Fn(&Path)) -> Self {
        let directory = tempfile::tempdir().unwrap();
        let base = dunce::canonicalize(directory.path()).unwrap();
        let (ts, rust, state) = (base.join("t"), base.join("r"), base.join("state"));
        for root in [&ts, &rust] {
            std::fs::create_dir_all(root.join("work")).unwrap();
            setup(root);
        }
        Self {
            _directory: directory,
            ts,
            rust,
            state,
        }
    }

    pub fn assert_same_state(&self, context: &str) {
        let state = |root: &Path| {
            let mut state = snapshot(&root.join("work"));
            let remote = root.join("remote.git");
            if remote.exists() {
                state.push_str("== remote\n");
                state.push_str(&run(
                    &remote,
                    &["for-each-ref", "--format=%(refname) %(objectname)"],
                ));
            }
            normalize_root(&root.join("work"), &normalize_root(root, &state))
        };
        let (ts, rust) = (state(&self.ts), state(&self.rust));
        if ts != rust {
            let first = ts
                .lines()
                .zip(rust.lines())
                .position(|(a, b)| a != b)
                .unwrap_or_else(|| ts.lines().count().min(rust.lines().count()));
            let around = |text: &str| {
                text.lines()
                    .skip(first.saturating_sub(3))
                    .take(8)
                    .collect::<Vec<_>>()
                    .join("\n")
            };
            panic!(
                "{context}: repository state differs at line {first}\n--- TypeScript\n{}\n--- Rust\n{}",
                around(&ts),
                around(&rust)
            );
        }
    }
}

pub fn oracle() -> Option<Oracle> {
    let oracle = Oracle::start_script("commit.mjs", &IDENTITY);
    if oracle.is_none() {
        assert!(
            std::env::var_os("VANISH_TS_SERVER").is_none(),
            "VANISH_TS_SERVER is set but the oracle did not start"
        );
        eprintln!("skipped: the TypeScript code is not available");
    }
    oracle
}

/// An answer with the temporary root spelled the same on both sides.
pub fn normalized(root: &Path, value: &Value) -> Value {
    serde_json::from_str(&normalize_root(root, &value.to_string())).unwrap()
}

pub fn without_nulls(value: Value) -> Value {
    match value {
        Value::Object(map) => Value::Object(
            map.into_iter()
                .filter(|(_, value)| !value.is_null())
                .map(|(key, value)| (key, without_nulls(value)))
                .collect(),
        ),
        other => other,
    }
}

pub fn error_json(error: &DriverError) -> Value {
    let mut out = json!({ "tag": error.tag(), "detail": error.detail() });
    if let DriverError::NothingToCommit { operation, .. } = error {
        out["operation"] = json!(operation);
    }
    if let Some(command) = error.command_error() {
        out["operation"] = json!(command.operation);
        out["command"] = json!(command.command);
        out["argumentCount"] = json!(command.argument_count);
        out["exitCode"] = json!(command.exit_code);
        out["stdoutLength"] = json!(command.stdout_length);
        out["stderrLength"] = json!(command.stderr_length);
        out["outputLength"] = json!(command.output_length);
        out["reason"] = json!(command.reason);
    }
    if let DriverError::PushHooksUnapproved { hooks, .. } = error {
        out["hooks"] = json!(hooks);
    }
    without_nulls(out)
}

pub fn answer<T: serde::Serialize>(result: Result<T, DriverError>) -> Value {
    match result {
        Ok(value) => json!({ "ok": value }),
        Err(error) => json!({ "error": error_json(&error) }),
    }
}

pub fn compare(pair: &Pair, context: &str, ts: &Value, rust: &Value) {
    eprintln!("compare: {context}");
    assert_eq!(
        without_nulls(normalized(&pair.ts, ts)),
        without_nulls(normalized(&pair.rust, rust)),
        "{context}: answers differ (left TypeScript, right Rust)"
    );
    pair.assert_same_state(context);
}

pub fn cwd_text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}
