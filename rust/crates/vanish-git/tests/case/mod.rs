//! A repository for the commit driver, and what was recorded of the same steps.

#![allow(dead_code)]

use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;
use vanish_git::push::PushState;
use vanish_git::status::{RemoteOptions, Status};
use vanish_git::{CommitDriver, DriverError, Git, GitCommandError, GitOptions};

use crate::support::{Recording, Scenario, git_env, normalized, run, snapshot};

/// Fixed identity and dates, so that every run creates the same commits.
pub const IDENTITY: [(&str, &str); 6] = [
    ("GIT_AUTHOR_NAME", "A"),
    ("GIT_AUTHOR_EMAIL", "a@example.com"),
    ("GIT_AUTHOR_DATE", "@1700000100 +0000"),
    ("GIT_COMMITTER_NAME", "A"),
    ("GIT_COMMITTER_EMAIL", "a@example.com"),
    ("GIT_COMMITTER_DATE", "@1700000100 +0000"),
];

pub fn git() -> Git {
    let env = git_env()
        .into_iter()
        .chain(IDENTITY.map(|(name, value)| (name.into(), value.into())))
        .map(|(name, value)| (name, Some(value)))
        .collect();
    Git::new(GitOptions {
        ceiling_directory: None,
        env,
    })
}

pub fn driver() -> CommitDriver {
    CommitDriver::new(git())
}

/// The checkout right before a push, as the server reads it.
#[expect(clippy::result_large_err, reason = "the error of vanish-git")]
pub async fn push_state(status: &Status, cwd: &Path) -> Result<PushState, GitCommandError> {
    let options = RemoteOptions {
        await_fetch: true,
        require_divergence: true,
        ..RemoteOptions::default()
    };
    let cancel = CancellationToken::new();
    let details = status.remote_details(cwd, &options, &cancel).await?;
    Ok(PushState {
        branch: details.branch,
        has_upstream: details.has_upstream,
        upstream_ref: details.upstream_ref,
        ahead_count: details.ahead_count,
        behind_count: details.behind_count,
        has_comparable_base: false,
    })
}

pub struct Case<'a> {
    recorded: Scenario<'a>,
    _directory: tempfile::TempDir,
    base: PathBuf,
    /// Holds the repository `work` and its remotes.
    pub root: PathBuf,
    /// Where the driver keeps its files.
    pub state: PathBuf,
}

impl<'a> Case<'a> {
    pub fn new(recording: &'a Recording, name: &str, setup: impl Fn(&Path)) -> Self {
        let directory = tempfile::tempdir().unwrap();
        let base = dunce::canonicalize(directory.path()).unwrap();
        let (root, state) = (base.join("root"), base.join("state"));
        std::fs::create_dir_all(root.join("work")).unwrap();
        setup(&root);
        Self {
            recorded: recording.scenario(name),
            _directory: directory,
            base,
            root,
            state,
        }
    }

    pub fn work(&self) -> PathBuf {
        self.root.join("work")
    }

    pub fn answer(&mut self, step: &str, answer: Value) {
        self.answer_without(step, answer, &[]);
    }

    pub fn answer_without(&mut self, step: &str, answer: Value, gone: &[&str]) {
        let answer = without_nulls(normalized(&self.base, &answer));
        self.recorded.answer_without(step, &answer, gone);
    }

    pub fn state(&mut self, step: &str) {
        let mut state = snapshot(&self.work());
        let remote = self.root.join("remote.git");
        if remote.exists() {
            state.push_str("== remote\n");
            let format = "--format=%(refname) %(objectname)";
            state.push_str(&run(&remote, &["for-each-ref", format]));
        }
        self.recorded.state(step, state);
    }

    pub fn skip(&mut self, step: &str) {
        self.recorded.skip(step);
    }

    pub fn check(&mut self, step: &str, answer: Value) {
        self.answer(step, answer);
        self.state(step);
    }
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

/// The name an error is recorded under.
pub fn tag(error: &DriverError) -> &'static str {
    match error {
        DriverError::Git(_) => "GitCommandError",
        DriverError::NothingToCommit { .. } => "GitNothingToCommitError",
        DriverError::Cancelled => "Interrupted",
        _ => "unknown",
    }
}

pub fn error_json(error: &DriverError) -> Value {
    let mut out = json!({ "tag": tag(error), "detail": error.detail() });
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
    without_nulls(out)
}

pub fn answer<T: serde::Serialize>(result: Result<T, DriverError>) -> Value {
    match result {
        Ok(value) => json!({ "ok": value }),
        Err(error) => json!({ "error": error_json(&error) }),
    }
}
