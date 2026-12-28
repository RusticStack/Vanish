//! Runs the user's `git` with the environment, limits and error classification every call shares.

use std::ffi::{OsStr, OsString};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use tokio::sync::Semaphore;
use tokio_util::sync::CancellationToken;

use crate::error::{CommandContext, VcsError};
pub use crate::process::{ChunkSink, OutputMode};
use crate::process::{Failure, Spec};

const DEFAULT_TIMEOUT: Duration = Duration::from_secs(30);
const DEFAULT_MAX_OUTPUT_BYTES: usize = 1_000_000;
const TRUNCATED_MARKER: &str = "\n\n[truncated]";
const CONCURRENCY: usize = 8;
const TRANSIENT_RETRIES: usize = 2;
const TRANSIENT_RETRY_DELAY: Duration = Duration::from_millis(75);

/// The operation name of a checkpoint capture, whose commands retry transient failures.
pub const CHECKPOINT_CAPTURE_OPERATION: &str = "GitVcsDriver.checkpoints.captureCheckpoint";

/// Local and deliberately not a Git repository, even if an object disappears during restore.
pub(crate) const CHECKPOINT_LFS_URL: &str = "file:///dev/null";

/// Shown when a Git command fails because another process holds the index lock.
pub const GIT_INDEX_LOCKED_DETAIL: &str =
    "Git's index is locked. Wait for other Git operations to finish, then try again.";

/// Config that keeps a repository from running its own commands during workspace reads.
pub const WORKSPACE_HARDENED_CONFIG_ARGS: [&str; 4] = [
    "-c",
    "core.fsmonitor=false",
    "-c",
    "core.untrackedCache=false",
];

/// Selectors a server inherits from a hook, unset so Git finds the repository from the directory.
const REPOSITORY_SELECTORS: [&str; 6] = [
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_COMMON_DIR",
    "GIT_INDEX_FILE",
    "GIT_OBJECT_DIRECTORY",
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
];

// A failing `gc --auto` reruns after every fetch and strands a full-size `tmp_pack_*` each time.
const SERVER_CONFIG: [(&str, &str); 4] = [
    // A project can contain a fake bare repository whose config runs commands.
    ("safe.bareRepository", "explicit"),
    ("maintenance.auto", "false"),
    ("gc.auto", "0"),
    // Up to Git 2.43 a fetch fails at a worktree that is still being made.
    ("fetch.hideRefs", "worktrees"),
];

/// Changes to a child's environment: `None` unsets the variable.
pub type EnvChanges = Vec<(OsString, Option<OsString>)>;

/// How a server configures its git.
#[derive(Debug, Clone, Default)]
pub struct GitOptions {
    /// Repository discovery stops here (the server's home), so folders under it never resolve
    /// to a repository around it.
    pub ceiling_directory: Option<PathBuf>,
    /// Applied to every command before the command's own environment.
    pub env: Vec<(OsString, Option<OsString>)>,
}

/// Which concurrency slots a command takes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Lane {
    #[default]
    Foreground,
    /// None: long work, which would hold up the rest.
    CheckpointPreparation,
}

#[derive(Debug)]
struct Shared {
    options: GitOptions,
    permits: Semaphore,
}

/// The git executable and the limits its processes share. Clones share the limits.
#[derive(Debug, Clone)]
pub struct Git {
    shared: Arc<Shared>,
    lane: Lane,
}

impl Default for Git {
    fn default() -> Self {
        Self::new(GitOptions::default())
    }
}

/// The result of a command that ran to completion.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitOutput {
    pub exit_code: i32,
    pub stdout: String,
    pub stderr: String,
    pub stdout_truncated: bool,
    pub stderr_truncated: bool,
    pub stdout_invalid_utf8: bool,
}

/// One git invocation, run in a directory with `git -C`.
#[derive(Debug, Clone)]
#[must_use]
pub struct GitCommand {
    pub(crate) operation: &'static str,
    pub(crate) cwd: PathBuf,
    pub(crate) args: Vec<OsString>,
    pub(crate) env: EnvChanges,
    stdin: Option<Vec<u8>>,
    allow_failure: bool,
    timeout: Duration,
    max_output_bytes: usize,
    output_mode: OutputMode,
    truncation_marker: &'static str,
    spawned: Option<Arc<AtomicBool>>,
    local_lfs: bool,
}

impl GitCommand {
    pub fn new(operation: &'static str, cwd: impl Into<PathBuf>) -> Self {
        Self {
            operation,
            cwd: cwd.into(),
            args: Vec::new(),
            env: Vec::new(),
            stdin: None,
            allow_failure: false,
            timeout: DEFAULT_TIMEOUT,
            max_output_bytes: DEFAULT_MAX_OUTPUT_BYTES,
            output_mode: OutputMode::Truncate,
            truncation_marker: "",
            spawned: None,
            local_lfs: false,
        }
    }

    pub fn arg(mut self, arg: impl AsRef<OsStr>) -> Self {
        self.args.push(arg.as_ref().to_owned());
        self
    }

    /// Only after the checkpoint has checked its objects and the file URL's rewrite rules.
    pub(crate) fn with_checkpoint_lfs(mut self) -> Self {
        self.local_lfs = true;
        self.arg("-c")
            .arg(format!("lfs.url={CHECKPOINT_LFS_URL}"))
            .args([
                "-c",
                "lfs.standalonetransferagent=lfs-standalone-file",
                "-c",
                "lfs.remote.autodetect=false",
                "-c",
                "lfs.remote.searchall=false",
                "-c",
                "lfs.skipdownloaderrors=false",
                "-c",
                "filter.lfs.required=true",
            ])
            .env_remove("GIT_CONFIG")
            .env_remove("GIT_CONFIG_PARAMETERS")
            .env("GIT_NO_LAZY_FETCH", "1")
            .env("GIT_LFS_SKIP_SMUDGE", "0")
            .env("GIT_LFS_SKIP_DOWNLOAD_ERRORS", "0")
    }

    pub fn args<I: IntoIterator<Item = S>, S: AsRef<OsStr>>(mut self, args: I) -> Self {
        self.args
            .extend(args.into_iter().map(|arg| arg.as_ref().to_owned()));
        self
    }

    pub fn env(mut self, name: impl AsRef<OsStr>, value: impl AsRef<OsStr>) -> Self {
        self.env
            .push((name.as_ref().to_owned(), Some(value.as_ref().to_owned())));
        self
    }

    pub fn env_remove(mut self, name: impl AsRef<OsStr>) -> Self {
        self.env.push((name.as_ref().to_owned(), None));
        self
    }

    pub fn envs(mut self, changes: &[(OsString, Option<OsString>)]) -> Self {
        self.env.extend_from_slice(changes);
        self
    }

    pub fn stdin(mut self, input: impl Into<Vec<u8>>) -> Self {
        self.stdin = Some(input.into());
        self
    }

    /// Returns a non-zero exit instead of failing on it.
    pub fn allow_failure(mut self) -> Self {
        self.allow_failure = true;
        self
    }

    pub fn timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    pub fn max_output(mut self, bytes: usize) -> Self {
        self.max_output_bytes = bytes;
        self
    }

    /// Fails once a stream passes the limit, instead of keeping its first bytes.
    pub fn fail_on_output_limit(mut self) -> Self {
        self.output_mode = OutputMode::Error;
        self
    }

    /// Ends truncated output with `[truncated]`.
    pub fn mark_truncation(mut self) -> Self {
        self.truncation_marker = TRUNCATED_MARKER;
        self
    }

    /// Sets `flag` once the process has started.
    pub fn flag_spawn(mut self, flag: &Arc<AtomicBool>) -> Self {
        self.spawned = Some(Arc::clone(flag));
        self
    }

    fn context(&self) -> CommandContext {
        CommandContext {
            operation: self.operation,
            command: "git".to_owned(),
            cwd: self.cwd.to_string_lossy().into_owned(),
            argument_count: self.args.len() + 2,
        }
    }
}

impl Git {
    #[must_use]
    pub fn new(options: GitOptions) -> Self {
        Self {
            shared: Arc::new(Shared {
                options,
                permits: Semaphore::new(CONCURRENCY),
            }),
            lane: Lane::Foreground,
        }
    }

    /// The same git, taking slots from another lane.
    #[must_use]
    pub fn in_lane(&self, lane: Lane) -> Self {
        Self {
            shared: Arc::clone(&self.shared),
            lane,
        }
    }

    /// The value a command's git would see for an environment variable.
    #[must_use]
    pub fn environment(
        &self,
        command_env: &[(OsString, Option<OsString>)],
        name: &str,
    ) -> Option<OsString> {
        let matches = |candidate: &OsStr| {
            if cfg!(windows) {
                candidate.eq_ignore_ascii_case(name)
            } else {
                candidate == name
            }
        };
        command_env
            .iter()
            .rev()
            .chain(self.shared.options.env.iter().rev())
            .find(|(candidate, _)| matches(candidate))
            .map_or_else(|| std::env::var_os(name), |(_, value)| value.clone())
    }

    /// The environment entries that add `git -c` style config without touching the arguments or
    /// the user's files, appended after any the environment already holds.
    #[must_use]
    pub fn config_env(
        &self,
        command_env: &[(OsString, Option<OsString>)],
        entries: &[(&str, &OsStr)],
    ) -> EnvChanges {
        let inherited = self
            .environment(command_env, "GIT_CONFIG_COUNT")
            .map(|value| value.to_string_lossy().into_owned())
            .unwrap_or_default();
        // An invalid count is left alone so Git reports it.
        let Some(count) = parse_config_count(&inherited) else {
            return Vec::new();
        };
        let mut changes: EnvChanges = vec![(
            "GIT_CONFIG_COUNT".into(),
            Some((count + entries.len()).to_string().into()),
        )];
        for (offset, (key, value)) in entries.iter().enumerate() {
            let index = count + offset;
            changes.push((format!("GIT_CONFIG_KEY_{index}").into(), Some(key.into())));
            changes.push((
                format!("GIT_CONFIG_VALUE_{index}").into(),
                Some((*value).to_owned()),
            ));
        }
        changes
    }

    fn environment_changes(&self, command_env: &[(OsString, Option<OsString>)]) -> EnvChanges {
        let mut changes: EnvChanges = REPOSITORY_SELECTORS
            .iter()
            .map(|name| (OsString::from(name), None))
            .collect();
        // Failures are read by English patterns. LANGUAGE leaves LC_CTYPE, which hooks inherit.
        changes.push(("LANGUAGE".into(), Some("C".into())));
        changes.extend(self.shared.options.env.iter().cloned());
        changes.extend_from_slice(command_env);
        let server: Vec<(&str, &OsStr)> = SERVER_CONFIG
            .iter()
            .map(|(key, value)| (*key, OsStr::new(value)))
            .collect();
        changes.extend(self.config_env(command_env, &server));
        if let Some(ceiling) = &self.shared.options.ceiling_directory {
            let mut value = ceiling.clone().into_os_string();
            if let Some(inherited) = self
                .environment(command_env, "GIT_CEILING_DIRECTORIES")
                .filter(|inherited| !inherited.is_empty())
            {
                value.push(if cfg!(windows) { ";" } else { ":" });
                value.push(inherited);
            }
            changes.push(("GIT_CEILING_DIRECTORIES".into(), Some(value)));
        }
        changes
    }

    async fn spawn(
        &self,
        command: &GitCommand,
        sink: Option<&mut ChunkSink<'_>>,
        cancel: &CancellationToken,
    ) -> Result<GitOutput, VcsError> {
        let mut args = vec![OsString::from("-C"), command.cwd.clone().into_os_string()];
        args.extend(command.args.iter().cloned());
        let mut env = self.environment_changes(&command.env);
        if !command.local_lfs && crate::lfs::implicit_checkout(command) {
            env.push(("GIT_LFS_SKIP_SMUDGE".into(), Some("1".into())));
        }
        let spec = Spec {
            program: "git".into(),
            args,
            cwd: None,
            clear_env: false,
            env,
            stdin: command.stdin.clone(),
            timeout: command.timeout,
            max_output_bytes: command.max_output_bytes,
            output_mode: command.output_mode,
            truncation_marker: command.truncation_marker,
            spawned: command.spawned.clone(),
        };
        let output = crate::process::run(spec, sink, cancel)
            .await
            .map_err(|failure| failure_error(command, failure))?;
        let Some(exit_code) = output.code else {
            return Err(VcsError::MissingExitCode {
                context: command.context(),
            });
        };
        if !command.allow_failure && exit_code != 0 {
            return Err(exit_error(command, exit_code, &output.stderr));
        }
        Ok(GitOutput {
            exit_code,
            stdout: output.stdout,
            stderr: output.stderr,
            stdout_truncated: output.stdout_truncated,
            stderr_truncated: output.stderr_truncated,
            stdout_invalid_utf8: output.stdout_invalid_utf8,
        })
    }

    async fn admit(
        &self,
        command: &GitCommand,
        sink: Option<&mut ChunkSink<'_>>,
        cancel: &CancellationToken,
    ) -> Result<GitOutput, VcsError> {
        if self.lane == Lane::CheckpointPreparation {
            return self.spawn(command, sink, cancel).await;
        }
        // The semaphore is never closed, so a failed acquire cannot happen.
        let _permit = tokio::select! {
            () = cancel.cancelled() => return Err(VcsError::Cancelled),
            permit = self.shared.permits.acquire() => permit,
        };
        self.spawn(command, sink, cancel).await
    }

    /// Runs a command to completion.
    ///
    /// # Errors
    /// If git cannot run, times out, exceeds a failing output limit, is cancelled, or exits
    /// non-zero without [`GitCommand::allow_failure`].
    pub async fn run(
        &self,
        command: GitCommand,
        cancel: &CancellationToken,
    ) -> Result<GitOutput, VcsError> {
        let retries = if command.operation == CHECKPOINT_CAPTURE_OPERATION {
            TRANSIENT_RETRIES
        } else {
            0
        };
        let mut result = self.admit(&command, None, cancel).await;
        for _ in 0..retries {
            if !matches!(
                &result,
                Err(VcsError::Exit {
                    retryable: true,
                    ..
                })
            ) {
                break;
            }
            tokio::time::sleep(TRANSIENT_RETRY_DELAY).await;
            result = self.admit(&command, None, cancel).await;
        }
        result
    }

    /// Runs a command, handing every chunk of output to `sink`. Never retried.
    ///
    /// # Errors
    /// As [`Git::run`].
    pub async fn run_streaming(
        &self,
        command: GitCommand,
        sink: &mut ChunkSink<'_>,
        cancel: &CancellationToken,
    ) -> Result<GitOutput, VcsError> {
        self.admit(&command, Some(sink), cancel).await
    }
}

fn parse_config_count(value: &str) -> Option<usize> {
    if value.is_empty() {
        return Some(0);
    }
    let trimmed = value.trim_start_matches([' ', '\t', '\r', '\n', '\x0b', '\x0c']);
    if let Some(zeros) = trimmed.strip_prefix('-') {
        return (!zeros.is_empty() && zeros.bytes().all(|b| b == b'0')).then_some(0);
    }
    let digits = trimmed.strip_prefix('+').unwrap_or(trimmed);
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits.parse().ok()
}

fn failure_error(command: &GitCommand, failure: Failure) -> VcsError {
    let context = command.context();
    match failure {
        Failure::Spawn(source) => VcsError::Spawn { context, source },
        Failure::Read(stream, source) => VcsError::OutputRead {
            context,
            stream,
            source,
        },
        Failure::Limit {
            stream,
            max_bytes,
            observed_bytes,
        } => VcsError::OutputLimit {
            context,
            stream,
            max_bytes,
            observed_bytes,
        },
        Failure::Timeout => VcsError::Timeout {
            context,
            timeout_ms: u64::try_from(command.timeout.as_millis()).unwrap_or(u64::MAX),
        },
        Failure::Cancelled => VcsError::Cancelled,
    }
}

fn exit_error(command: &GitCommand, exit_code: i32, stderr: &str) -> VcsError {
    let lower = stderr.to_lowercase();
    let has = |needles: &[&str]| needles.iter().any(|needle| lower.contains(needle));
    let (is_final, mut detail) = if has(&[
        "authentication failed",
        "not logged in",
        "no oauth token",
        "unauthorized",
    ]) {
        (true, "Authentication failed.")
    } else if has(&[
        "api rate limit",
        "rate limit exceeded",
        "secondary rate limit",
        "too many requests",
        "http 429",
    ]) {
        (true, "API rate limit exceeded.")
    } else {
        (false, "Process exited with a non-zero status.")
    };
    if lower.lines().any(is_index_lock_line) {
        detail = GIT_INDEX_LOCKED_DETAIL;
    }
    VcsError::Exit {
        context: command.context(),
        exit_code,
        detail: detail.to_owned(),
        retryable: !is_final && is_transient(&lower),
    }
}

/// `fatal: Unable to create '…/index.lock': File exists.`, already lowercased.
fn is_index_lock_line(line: &str) -> bool {
    let line = line.trim_end_matches('\r');
    let line = line.strip_suffix('.').unwrap_or(line);
    let Some(path) = line
        .strip_prefix("fatal: unable to create ")
        .and_then(|rest| rest.strip_suffix(": file exists"))
        .and_then(|quoted| quoted.strip_prefix(['\'', '"']))
        .and_then(|quoted| quoted.strip_suffix(['\'', '"']))
    else {
        return false;
    };
    path.ends_with("/index.lock") || path.ends_with("\\index.lock")
}

/// A lock another writer held, or a file that vanished while git read it.
fn is_transient(lower: &str) -> bool {
    lower.lines().any(|line| {
        let after = |marker: &str| line.find(marker).map(|at| &line[at + marker.len()..]);
        after("unable to create ").is_some_and(|rest| {
            [
                ".lock: file exists",
                ".lock': file exists",
                ".lock\": file exists",
            ]
            .iter()
            .any(|end| rest.contains(end))
        }) || ["unable to stat", "lstat(", "error: open("]
            .iter()
            .any(|marker| {
                after(marker).is_some_and(|rest| {
                    rest.find(": no such file or directory")
                        .is_some_and(|at| at > 0)
                })
            })
    })
}

/// Splits `-z` output, dropping the partial name a truncated listing ends with.
#[must_use]
pub(crate) fn split_nul(output: &str, truncated: bool) -> Vec<&str> {
    let mut parts: Vec<&str> = output.split('\0').collect();
    if truncated && parts.last().is_some_and(|last| !last.is_empty()) {
        parts.pop();
    }
    parts.retain(|part| !part.is_empty());
    parts
}

/// Text without its trailing newline.
#[must_use]
pub(crate) fn chomp(text: &str) -> &str {
    text.strip_suffix('\n').unwrap_or(text)
}

/// Whether any stderr line starts with one of `prefixes`; trace output can precede Git's message.
#[must_use]
pub(crate) fn has_stderr_line(stderr: &str, prefixes: &[&str]) -> bool {
    stderr
        .split('\n')
        .any(|line| prefixes.iter().any(|prefix| line.starts_with(prefix)))
}
