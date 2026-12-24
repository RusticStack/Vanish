//! One run of a vendor's program: a prompt on its stdin, bounded output, a deadline.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use tokio::time::Instant;
use tokio_util::sync::CancellationToken;
use vanish_git::process::{self, Failure, OutputMode, Spec};
use vanish_git::text::js_trim;

use crate::{Error, Operation};

/// An answer is far smaller; more than this is a program gone wrong.
const MAX_OUTPUT: usize = 16 * 1024 * 1024;

/// How a vendor's program is started.
pub(crate) struct Command<'a> {
    /// The name in messages: `Claude`.
    pub label: &'static str,
    pub program: PathBuf,
    pub args: Vec<OsString>,
    pub cwd: &'a Path,
    pub clear_env: bool,
    pub env: Vec<(OsString, Option<OsString>)>,
    pub stdin: Option<Vec<u8>>,
}

pub(crate) struct Output {
    /// `None` when a signal ended the program.
    pub code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
}

impl Output {
    pub(crate) fn succeeded(&self) -> bool {
        self.code == Some(0)
    }

    /// The failure of a program that said why on `reported`, on stderr or on stdout.
    pub(crate) fn failure(
        &self,
        operation: Operation,
        label: &str,
        reported: Option<String>,
    ) -> Error {
        let detail = reported.unwrap_or_else(|| {
            let stderr = js_trim(&self.stderr);
            let said = if stderr.is_empty() {
                js_trim(&self.stdout)
            } else {
                stderr
            };
            said.to_owned()
        });
        operation.error(match (detail.is_empty(), self.code) {
            (false, _) => format!("{label} CLI command failed: {detail}"),
            (true, Some(code)) => format!("{label} CLI command failed with code {code}."),
            (true, None) => format!("{label} CLI command was stopped by a signal."),
        })
    }
}

impl Command<'_> {
    /// Runs the program to its end. When `stop` or the deadline comes first, the program and
    /// everything it started are gone before this returns.
    pub(crate) async fn run(
        self,
        operation: Operation,
        deadline: Instant,
        stop: &CancellationToken,
    ) -> Result<Output, Error> {
        let label = self.label;
        let spec = Spec {
            program: self.program.into_os_string(),
            args: self.args,
            cwd: Some(self.cwd.to_owned()),
            clear_env: self.clear_env,
            env: self.env,
            stdin: self.stdin,
            timeout: deadline.saturating_duration_since(Instant::now()),
            max_output_bytes: MAX_OUTPUT,
            output_mode: OutputMode::Truncate,
            truncation_marker: "",
            spawned: None,
        };
        match process::run(spec, None, stop).await {
            Ok(output) => Ok(Output {
                code: output.code,
                stdout: output.stdout,
                stderr: output.stderr,
            }),
            Err(failure) => Err(operation.error(match failure {
                Failure::Spawn(error) if error.kind() == std::io::ErrorKind::NotFound => format!(
                    "{label} CLI (`{}`) is required but not available on PATH.",
                    label.to_ascii_lowercase()
                ),
                Failure::Spawn(error) => {
                    tracing::warn!(%error, "could not start the {label} CLI");
                    format!("Failed to spawn {label} CLI process")
                }
                Failure::Timeout | Failure::Cancelled => {
                    format!("{label} CLI request timed out.")
                }
                Failure::Read(..) | Failure::Limit { .. } => {
                    "Failed to collect process output".to_owned()
                }
            })),
        }
    }
}
