//! One git call of the status code, with its environment and its errors.

use std::ffi::{OsStr, OsString};
use std::path::Path;
use std::time::Duration;

use tokio_util::sync::CancellationToken;

pub(crate) use crate::driver::is_non_repository_stderr;
use crate::driver::{classify_git_failure, failure_detail};
use crate::error::{GitCommandError, VcsError};
use crate::git::{Git, GitCommand, GitOutput, Lane};
pub(crate) use crate::text::{trim_ascii, utf16_len};

const DEFAULT_TIMEOUT: Duration = Duration::from_secs(30);
const DEFAULT_MAX_OUTPUT_BYTES: usize = 1_000_000;

#[derive(Debug)]
#[must_use]
pub(crate) struct Call<'a> {
    pub operation: &'static str,
    pub cwd: &'a Path,
    pub args: Vec<OsString>,
    /// Arguments put first that errors do not count, such as the ones that turn hooks off.
    pub prefix: Vec<OsString>,
    pub env: Vec<(OsString, Option<OsString>)>,
    /// Settings added through the environment, so they never show in the arguments.
    pub config: Vec<(String, OsString)>,
    pub stdin: Option<Vec<u8>>,
    pub timeout: Duration,
    pub max_output: usize,
    pub allow_failure: bool,
    /// What a failure says instead of the classified reason.
    pub failure_detail: Option<&'static str>,
}

impl<'a> Call<'a> {
    pub(crate) fn new<I, S>(operation: &'static str, cwd: &'a Path, args: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        Self {
            operation,
            cwd,
            args: args.into_iter().map(|a| a.as_ref().to_owned()).collect(),
            prefix: Vec::new(),
            env: Vec::new(),
            config: Vec::new(),
            stdin: None,
            timeout: DEFAULT_TIMEOUT,
            max_output: DEFAULT_MAX_OUTPUT_BYTES,
            allow_failure: false,
            failure_detail: None,
        }
    }

    pub(crate) fn allow_failure(mut self) -> Self {
        self.allow_failure = true;
        self
    }

    pub(crate) fn timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    pub(crate) fn max_output(mut self, bytes: usize) -> Self {
        self.max_output = bytes;
        self
    }

    pub(crate) fn env(mut self, name: impl AsRef<OsStr>, value: impl AsRef<OsStr>) -> Self {
        self.env
            .push((name.as_ref().to_owned(), Some(value.as_ref().to_owned())));
        self
    }

    pub(crate) fn env_remove(mut self, name: impl AsRef<OsStr>) -> Self {
        self.env.push((name.as_ref().to_owned(), None));
        self
    }

    pub(crate) fn envs(mut self, changes: &[(OsString, Option<OsString>)]) -> Self {
        self.env.extend_from_slice(changes);
        self
    }

    pub(crate) fn config(mut self, key: impl Into<String>, value: impl Into<OsString>) -> Self {
        self.config.push((key.into(), value.into()));
        self
    }

    /// Ask Git for the same merge branch and its counts on the chosen primary,
    /// without rewriting the user's own tracking settings.
    pub(super) fn tracking(self, branch: Option<&str>, primary: Option<&str>) -> Self {
        match (branch, primary) {
            (Some(branch), Some(remote)) => self.config(format!("branch.{branch}.remote"), remote),
            _ => self,
        }
    }

    pub(crate) fn stdin(mut self, input: impl Into<Vec<u8>>) -> Self {
        self.stdin = Some(input.into());
        self
    }

    pub(crate) fn error(&self, detail: impl Into<String>) -> GitCommandError {
        GitCommandError {
            operation: self.operation.to_owned(),
            command: "git".to_owned(),
            cwd: self.cwd.to_string_lossy().into_owned(),
            argument_count: Some(self.args.len()),
            detail: detail.into(),
            ..GitCommandError::default()
        }
    }

    pub(crate) async fn run(
        mut self,
        git: &Git,
        cancel: &CancellationToken,
    ) -> Result<GitOutput, GitCommandError> {
        // Concurrent status polls must not take index.lock to save refreshed indexes.
        let mut env: Vec<(OsString, Option<OsString>)> =
            vec![("GIT_OPTIONAL_LOCKS".into(), Some("0".into()))];
        env.append(&mut self.env);
        if cfg!(windows) {
            self.config
                .push(("core.longpaths".to_owned(), "true".into()));
        }
        if !self.config.is_empty() {
            let entries: Vec<(&str, &OsStr)> = self
                .config
                .iter()
                .map(|(key, value)| (key.as_str(), value.as_os_str()))
                .collect();
            let added = git.config_env(&env, &entries);
            env.extend(added);
        }
        let mut command = GitCommand::new(self.operation, self.cwd)
            .args(&self.prefix)
            .args(&self.args)
            .envs(&env)
            .allow_failure()
            .timeout(self.timeout)
            .max_output(self.max_output)
            .fail_on_output_limit();
        if let Some(input) = self.stdin.take() {
            command = command.stdin(input);
        }
        // Work with a longer deadline than usual does not hold one of the shared slots.
        let lane = if self.timeout > DEFAULT_TIMEOUT {
            Lane::CheckpointPreparation
        } else {
            Lane::Foreground
        };
        let output = git
            .in_lane(lane)
            .run(command, cancel)
            .await
            .map_err(|error| match error {
                VcsError::Timeout { .. } => self.error("Git command timed out."),
                VcsError::Spawn { .. } => self.error("Failed to spawn Git process."),
                VcsError::OutputLimit {
                    max_bytes,
                    observed_bytes,
                    ..
                } => GitCommandError {
                    output_length: Some(observed_bytes),
                    ..self.error(format!(
                        "Git output exceeded {max_bytes} bytes and was truncated."
                    ))
                },
                VcsError::Cancelled => self.error("Interrupted"),
                _ => self.error("Failed to read Git process output."),
            })?;
        // `git -C` on a missing directory exits 128; clients know that as a failure to spawn.
        if output.exit_code == 128 && !self.cwd.is_dir() {
            return Err(self.error("Failed to spawn Git process."));
        }
        if !self.allow_failure && output.exit_code != 0 {
            let reason = classify_git_failure(&output.stderr);
            return Err(GitCommandError {
                exit_code: Some(output.exit_code),
                stdout_length: Some(utf16_len(&output.stdout)),
                stderr_length: Some(utf16_len(&output.stderr)),
                reason,
                ..self.error(
                    self.failure_detail
                        .unwrap_or_else(|| failure_detail(reason)),
                )
            });
        }
        Ok(output)
    }

    /// Standard output of a command that must succeed, or of any exit with `allow_failure`.
    pub(crate) async fn stdout(
        self,
        git: &Git,
        cancel: &CancellationToken,
    ) -> Result<String, GitCommandError> {
        Ok(self.run(git, cancel).await?.stdout)
    }
}

pub(crate) fn is_unborn_head_stderr(stderr: &str) -> bool {
    let lower = stderr.to_lowercase();
    lower.contains("bad revision 'head'")
        || (lower.contains("unknown revision") && lower.contains("path not in the working tree"))
}
