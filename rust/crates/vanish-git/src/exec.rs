//! Git commands run for a client: the failure text a person reads, the hooks a command may start,
//! and live progress from its output and hooks. Every call still goes through [`Git`].

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use encoding_rs::UTF_8;
use regex::Regex;
use tokio::sync::{OnceCell, Semaphore};
use tokio_util::sync::CancellationToken;

use crate::decode;
pub(crate) use crate::driver::DriverError;
use crate::driver::{classify_git_failure, failure_detail};
use crate::error::{GitCommandError, GitFailureReason, OutputStream, VcsError};
use crate::git::{EnvChanges, Git, GitCommand, Lane};
use crate::hooks::{HookLimits, HookPolicy};
use crate::text::utf16_len;
use crate::trace2::{HookEvent, HookFinished, Trace2};

pub(crate) const DEFAULT_TIMEOUT: Duration = Duration::from_secs(30);
const DEFAULT_MAX_OUTPUT_BYTES: usize = 1_000_000;

/// What a running command reports.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CommandProgress<'a> {
    /// A line of output, without its terminator.
    Output {
        stream: OutputStream,
        line: &'a str,
    },
    HookStarted(&'a str),
    HookFinished(&'a HookFinished),
}

/// Receives progress on the task that runs the command; it must not block.
pub type ProgressSink<'p> = dyn Fn(CommandProgress<'_>) + Send + Sync + 'p;

/// What happens at the output limit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Limit {
    Fail,
    /// Keep the first bytes and read on.
    Keep,
    /// Keep the first bytes and end git there, as a success.
    Stop,
}

/// One git command and how to run it.
#[derive(Debug, Clone)]
#[must_use]
pub(crate) struct Call {
    pub operation: &'static str,
    pub cwd: PathBuf,
    pub args: Vec<OsString>,
    pub env: EnvChanges,
    pub stdin: Option<Vec<u8>>,
    pub allow_failure: bool,
    /// `None` waits as long as hooks or the network take.
    pub timeout: Option<Duration>,
    pub max_output: usize,
    pub limit: Limit,
    /// The one kind of command an approved push lets run the repository's hooks.
    pub pushes: bool,
    /// Ask for English messages even where hooks would otherwise inherit the user's language.
    pub english: bool,
}

impl Call {
    pub(crate) fn new<I, S>(operation: &'static str, cwd: &Path, args: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        Self {
            operation,
            cwd: cwd.to_path_buf(),
            args: args
                .into_iter()
                .map(|arg| arg.as_ref().to_owned())
                .collect(),
            env: Vec::new(),
            stdin: None,
            allow_failure: false,
            timeout: Some(DEFAULT_TIMEOUT),
            max_output: DEFAULT_MAX_OUTPUT_BYTES,
            limit: Limit::Fail,
            pushes: false,
            english: false,
        }
    }

    pub(crate) fn env(mut self, changes: &[(OsString, Option<OsString>)]) -> Self {
        self.env.extend_from_slice(changes);
        self
    }

    pub(crate) fn var(mut self, name: &str, value: impl AsRef<OsStr>) -> Self {
        self.env
            .push((name.into(), Some(value.as_ref().to_owned())));
        self
    }

    /// Appends arguments.
    pub(crate) fn args_from<S: AsRef<OsStr>>(mut self, args: &[S]) -> Self {
        self.args
            .extend(args.iter().map(|arg| arg.as_ref().to_owned()));
        self
    }

    pub(crate) fn unset(mut self, name: &str) -> Self {
        self.env.push((name.into(), None));
        self
    }

    pub(crate) fn stdin(mut self, input: impl Into<Vec<u8>>) -> Self {
        self.stdin = Some(input.into());
        self
    }

    pub(crate) fn maybe_stdin(mut self, input: Option<&str>) -> Self {
        self.stdin = input.map(|input| input.as_bytes().to_vec());
        self
    }

    pub(crate) fn allow_failure(mut self) -> Self {
        self.allow_failure = true;
        self
    }

    pub(crate) fn timeout(mut self, timeout: Option<Duration>) -> Self {
        self.timeout = timeout;
        self
    }

    pub(crate) fn max_output(mut self, bytes: usize) -> Self {
        self.max_output = bytes;
        self
    }

    /// Keeps the first `bytes` of each stream.
    pub(crate) fn truncate_at(mut self, bytes: usize) -> Self {
        self.max_output = bytes;
        self.limit = Limit::Keep;
        self
    }

    pub(crate) fn stop_at(mut self, bytes: usize) -> Self {
        self.max_output = bytes;
        self.limit = Limit::Stop;
        self
    }

    pub(crate) fn pushes(mut self) -> Self {
        self.pushes = true;
        self
    }

    pub(crate) fn english(mut self) -> Self {
        self.english = true;
        self
    }

    /// An error about this command with its own explanation.
    pub(crate) fn error(&self, detail: impl Into<String>) -> GitCommandError {
        GitCommandError {
            argument_count: Some(self.args.len()),
            ..GitCommandError::new(self.operation, &self.cwd, detail)
        }
    }
}

/// What a command that ran to completion printed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Output {
    pub exit_code: i32,
    pub stdout: String,
    pub stderr: String,
    pub stdout_truncated: bool,
    pub stderr_truncated: bool,
}

impl Output {
    /// Stdout, ending with `[truncated]` when the limit cut it.
    pub(crate) fn marked(self) -> String {
        let mut stdout = self.stdout;
        if self.stdout_truncated {
            stdout.push_str("\n\n[truncated]");
        }
        stdout
    }
}

/// Git for client operations. Clones share the limits of the [`Git`] inside.
#[derive(Debug, Clone)]
pub struct CommitDriver {
    pub(crate) git: Git,
    /// Where the launchers of approved push hooks are written.
    pub(crate) state_dir: Arc<Path>,
    pub(crate) hooks: HookPolicy,
    /// A slot taken before the shared one, so this kind of work never fills them all.
    pub(crate) gate: Option<Arc<Semaphore>>,
    version: Arc<OnceCell<String>>,
}

impl CommitDriver {
    #[must_use]
    pub fn new(git: Git, state_dir: impl Into<PathBuf>) -> Self {
        Self {
            git,
            state_dir: state_dir.into().into(),
            hooks: HookPolicy::All,
            gate: None,
            version: Arc::default(),
        }
    }

    /// The same driver, letting only these repository hooks run.
    #[must_use]
    pub fn with_hooks(&self, hooks: HookPolicy) -> Self {
        Self {
            hooks,
            ..self.clone()
        }
    }

    /// The hook policy in force.
    #[must_use]
    pub fn hook_policy(&self) -> &HookPolicy {
        &self.hooks
    }

    /// Whether the user's git is at least 2.`minor`.
    pub(crate) async fn git_at_least(
        &self,
        cwd: &Path,
        minor: u32,
        cancel: &CancellationToken,
    ) -> Result<bool, DriverError> {
        let version = self
            .version
            .get_or_try_init(|| async {
                let call = Call::new("GitVcsDriver.version", cwd, ["version"]);
                self.run(call, cancel).await.map(|output| output.stdout)
            })
            .await;
        match version {
            Ok(version) => Ok(version_at_least(version, minor)),
            Err(DriverError::Cancelled) => Err(DriverError::Cancelled),
            Err(_) => Ok(false),
        }
    }

    pub(crate) async fn run(
        &self,
        call: Call,
        cancel: &CancellationToken,
    ) -> Result<Output, DriverError> {
        self.run_with_progress(call, None, cancel).await
    }

    pub(crate) async fn stdout(
        &self,
        call: Call,
        cancel: &CancellationToken,
    ) -> Result<String, DriverError> {
        self.run(call, cancel).await.map(|output| output.stdout)
    }

    pub(crate) async fn run_with_progress(
        &self,
        call: Call,
        progress: Option<&ProgressSink<'_>>,
        cancel: &CancellationToken,
    ) -> Result<Output, DriverError> {
        // Boxed: reading the hooks runs git commands of its own through `spawn`.
        let limits = Box::pin(self.hook_limits(&call, cancel)).await?;
        self.spawn(&call, limits.as_ref(), progress, cancel).await
    }

    fn environment(&self, call: &Call, limits: Option<&HookLimits>) -> EnvChanges {
        let mut env: EnvChanges = Vec::new();
        if !call.english {
            // The runner asks for English everywhere; hooks of a commit keep the user's language.
            env.push(("LANGUAGE".into(), self.git.environment(&[], "LANGUAGE")));
        }
        // Concurrent status polls must not take index.lock to save refreshed indexes.
        env.push(("GIT_OPTIONAL_LOCKS".into(), Some("0".into())));
        env.extend_from_slice(&call.env);
        let off: Vec<String> = limits
            .map(|limits| {
                limits
                    .off
                    .iter()
                    .map(|name| format!("hook.{name}.enabled"))
                    .collect()
            })
            .unwrap_or_default();
        let mut config: Vec<(&str, &OsStr)> = off
            .iter()
            .map(|key| (key.as_str(), OsStr::new("false")))
            .collect();
        // Git for Windows needs this past 260 characters; the system setting alone is not enough.
        if cfg!(windows) {
            config.push(("core.longpaths", OsStr::new("true")));
        }
        if !config.is_empty() {
            let changes = self.git.config_env(&env, &config);
            env.extend(changes);
        }
        env
    }

    /// Runs the command with the hooks `limits` leaves it.
    pub(crate) async fn spawn(
        &self,
        call: &Call,
        limits: Option<&HookLimits>,
        progress: Option<&ProgressSink<'_>>,
        cancel: &CancellationToken,
    ) -> Result<Output, DriverError> {
        let trace = if call.pushes || progress.is_some() {
            Some(Trace2::new().map_err(|_| call.error("Failed to create Git trace monitor."))?)
        } else {
            None
        };
        let mut env = self.environment(call, limits);
        if let Some(trace) = &trace {
            env.push(("GIT_TRACE2_EVENT".into(), Some(trace.path().into())));
        }
        let mut command = GitCommand::new(call.operation, &call.cwd);
        if let Some(limits) = limits {
            // On the command line, which every Git reads and which wins over all other config.
            let mut hooks_path = OsString::from("core.hooksPath=");
            hooks_path.push(&limits.hooks_path);
            command = command.arg("-c").arg(hooks_path);
        }
        command = command
            .args(&call.args)
            .envs(&env)
            .allow_failure()
            .timeout(call.timeout.unwrap_or(Duration::MAX))
            // Both streams are collected here as bytes, to decode them.
            .max_output(0);
        if let Some(stdin) = &call.stdin {
            command = command.stdin(stdin.clone());
        }

        // Long commands (hooks, pushes) hold no slot, so they cannot starve everything else.
        let bounded = call
            .timeout
            .is_some_and(|timeout| timeout <= DEFAULT_TIMEOUT);
        let _gate = match &self.gate {
            Some(gate) if bounded => tokio::select! {
                () = cancel.cancelled() => return Err(DriverError::Cancelled),
                permit = gate.acquire() => Some(permit),
            },
            _ => None,
        };
        let git = if bounded {
            self.git.clone()
        } else {
            self.git.in_lane(Lane::CheckpointPreparation)
        };

        let stop = cancel.child_token();
        let pre_push_failure = Mutex::new(None);
        let report = |event: HookEvent| match event {
            HookEvent::Started(name) => {
                if let Some(progress) = progress {
                    progress(CommandProgress::HookStarted(&name));
                }
            }
            HookEvent::Finished(hook) => {
                // Hook output reaches stderr unprefixed or as its own `error:` lines, so only
                // the trace can tell that a pre-push hook stopped the push.
                if call.pushes
                    && hook.hook_name == "pre-push"
                    && !hook.nested
                    && hook.exit_code != Some(0)
                {
                    let status = hook.exit_code.map_or_else(
                        || "failed".to_owned(),
                        |code| format!("exited with status {code}"),
                    );
                    *pre_push_failure
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner) = Some(format!(
                        "The pre-push hook {status}. Push this branch from a terminal to see its output."
                    ));
                }
                if let Some(progress) = progress {
                    progress(CommandProgress::HookFinished(&hook));
                }
            }
        };

        let mut stdout = Capture::new(OutputStream::Stdout, call, progress);
        let mut stderr = Capture::new(OutputStream::Stderr, call, progress);
        let mut over_limit = None;
        let result = {
            let mut sink = |stream: OutputStream, chunk: &[u8]| {
                // A hook's start is in the trace before its first output.
                if let Some(trace) = &trace {
                    trace.drain(&mut { report });
                }
                let capture = match stream {
                    OutputStream::Stdout => &mut stdout,
                    OutputStream::Stderr => &mut stderr,
                };
                if over_limit.is_some() {
                    return;
                }
                if let Some(observed) = capture.push(chunk) {
                    let stops = match call.limit {
                        Limit::Fail => true,
                        Limit::Stop => stream == OutputStream::Stdout,
                        Limit::Keep => false,
                    };
                    if stops {
                        over_limit = Some(observed);
                        stop.cancel();
                    }
                }
            };
            let run = git.run_streaming(command, &mut sink, &stop);
            tokio::pin!(run);
            loop {
                tokio::select! {
                    result = &mut run => break result,
                    () = changed(trace.as_ref()) => {
                        if let Some(trace) = &trace {
                            trace.drain(&mut { report });
                        }
                    }
                }
            }
        };
        if let Some(trace) = &trace {
            trace.finish(&mut { report });
        }

        let exit_code = match (result, over_limit) {
            (_, Some(observed)) if call.limit == Limit::Fail && !cancel.is_cancelled() => {
                return Err(GitCommandError {
                    output_length: Some(observed),
                    ..call.error(format!(
                        "Git output exceeded {} bytes and was truncated.",
                        call.max_output
                    ))
                }
                .into());
            }
            // Ending git there fails it; the read itself succeeded.
            (Ok(_) | Err(VcsError::Cancelled), Some(_)) if !cancel.is_cancelled() => 0,
            (Ok(output), _) => output.exit_code,
            (Err(error), _) => return Err(run_error(call, &error)),
        };
        let stdout = stdout.finish();
        let stderr = stderr.finish();
        let output = Output {
            exit_code,
            stdout: decode::git_text(stdout.0, stdout.1),
            stderr: decode::git_text(stderr.0, stderr.1),
            stdout_truncated: stdout.1,
            stderr_truncated: stderr.1,
        };
        if output.exit_code != 0 {
            // A directory that is gone reads as git that could not be started.
            if !call.cwd.is_dir() {
                return Err(call.error("Failed to spawn Git process.").into());
            }
            if !call.allow_failure {
                let pre_push = pre_push_failure
                    .into_inner()
                    .unwrap_or_else(PoisonError::into_inner);
                return Err(exit_error(call, &output, pre_push).into());
            }
        }
        Ok(output)
    }
}

async fn changed(trace: Option<&Trace2>) {
    match trace {
        Some(trace) => trace.changed().await,
        None => std::future::pending().await,
    }
}

/// One output stream: its first bytes, and its lines for whoever watches.
struct Capture<'a, 'p> {
    stream: OutputStream,
    bytes: Vec<u8>,
    max: usize,
    truncated: bool,
    lines: Option<(encoding_rs::Decoder, String, &'a ProgressSink<'p>)>,
}

impl<'a, 'p> Capture<'a, 'p> {
    fn new(stream: OutputStream, call: &Call, progress: Option<&'a ProgressSink<'p>>) -> Self {
        Self {
            stream,
            bytes: Vec::new(),
            max: call.max_output,
            truncated: false,
            lines: progress.map(|progress| {
                (
                    UTF_8.new_decoder_without_bom_handling(),
                    String::new(),
                    progress,
                )
            }),
        }
    }

    /// Takes a chunk; the total size seen when it passed the limit.
    fn push(&mut self, chunk: &[u8]) -> Option<usize> {
        if self.truncated {
            return None;
        }
        let room = self.max - self.bytes.len();
        let over = (chunk.len() > room).then(|| self.bytes.len() + chunk.len());
        let chunk = &chunk[..chunk.len().min(room)];
        self.truncated = over.is_some();
        self.bytes.extend_from_slice(chunk);
        self.emit(chunk, false);
        over
    }

    fn emit(&mut self, chunk: &[u8], last: bool) {
        let Some((decoder, pending, progress)) = &mut self.lines else {
            return;
        };
        pending.reserve(chunk.len() * 3 + 8);
        let _ = decoder.decode_to_string(chunk, pending, last);
        let mut start = 0;
        // Git redraws progress with a bare CR, which also ends a line.
        while let Some(end) = pending[start..].find(['\r', '\n']) {
            if end > 0 {
                progress(CommandProgress::Output {
                    stream: self.stream,
                    line: &pending[start..start + end],
                });
            }
            start += end + 1;
        }
        pending.drain(..start);
        if last && !pending.is_empty() {
            progress(CommandProgress::Output {
                stream: self.stream,
                line: pending,
            });
            pending.clear();
        }
    }

    fn finish(mut self) -> (Vec<u8>, bool) {
        if !self.truncated {
            self.emit(&[], true);
        } else if let Some((_, pending, progress)) = &self.lines
            && !pending.is_empty()
        {
            progress(CommandProgress::Output {
                stream: self.stream,
                line: pending,
            });
        }
        (self.bytes, self.truncated)
    }
}

fn run_error(call: &Call, error: &VcsError) -> DriverError {
    let detail = match error {
        VcsError::Cancelled => return DriverError::Cancelled,
        VcsError::Spawn { .. } => "Failed to spawn Git process.",
        VcsError::Timeout { .. } => "Git command timed out.",
        VcsError::MissingExitCode { .. } => "Failed to read Git process exit code.",
        _ => "Failed to read Git process output.",
    };
    call.error(detail).into()
}

fn exit_error(call: &Call, output: &Output, pre_push: Option<String>) -> GitCommandError {
    let reason = if pre_push.is_some() {
        Some(GitFailureReason::PushHookFailed)
    } else {
        classify_git_failure(&output.stderr)
    };
    let detail = pre_push.unwrap_or_else(|| failure_detail(reason).to_owned());
    GitCommandError {
        exit_code: Some(output.exit_code),
        stdout_length: Some(utf16_len(&output.stdout)),
        stderr_length: Some(utf16_len(&output.stderr)),
        reason,
        ..call.error(detail)
    }
}

/// Patterns that are all literals in this file, so compiling them cannot fail.
pub(crate) fn pattern(source: &str) -> Option<Regex> {
    Regex::new(source)
        .inspect_err(|error| tracing::error!(%error, source, "invalid pattern"))
        .ok()
}

pub(crate) fn is_unborn_head(stderr: &str) -> bool {
    let stderr = stderr.to_lowercase();
    stderr.contains("bad revision 'head'")
        || (stderr.contains("unknown revision") && stderr.contains("path not in the working tree"))
}

fn version_at_least(version: &str, minor: u32) -> bool {
    let Some(numbers) = version.strip_prefix("git version ") else {
        return false;
    };
    let mut parts = numbers.split(|c: char| !c.is_ascii_digit());
    let major: u32 = parts.next().and_then(|part| part.parse().ok()).unwrap_or(0);
    let found: u32 = parts.next().and_then(|part| part.parse().ok()).unwrap_or(0);
    major > 2 || (major == 2 && found >= minor)
}
