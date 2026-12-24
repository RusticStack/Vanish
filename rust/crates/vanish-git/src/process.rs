//! One child process: bounded output, a deadline, and a kill that does not leave the tree behind.

use std::ffi::OsString;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::{Child, Command};
use tokio_util::sync::CancellationToken;

use crate::error::OutputStream;

/// SIGTERM to SIGKILL, so git can remove its lock files (Unix).
#[cfg(unix)]
const FORCE_KILL_AFTER: Duration = Duration::from_secs(1);
/// A child in uninterruptible sleep survives SIGKILL; stop waiting for it.
const RELEASE_AFTER: Duration = Duration::from_secs(3);

/// What happens when a stream passes its byte limit.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum OutputMode {
    /// Keep the first bytes and go on reading.
    #[default]
    Truncate,
    /// Stop the process and fail.
    Error,
}

/// Receives every chunk of output, including bytes past the buffered limit.
pub type ChunkSink<'a> = dyn FnMut(OutputStream, &[u8]) + Send + 'a;

#[derive(Debug)]
pub struct Spec {
    pub program: OsString,
    pub args: Vec<OsString>,
    pub cwd: Option<PathBuf>,
    /// Start from an empty environment instead of this process's own.
    pub clear_env: bool,
    /// Changes to the environment, in order; `None` removes the variable.
    pub env: Vec<(OsString, Option<OsString>)>,
    pub stdin: Option<Vec<u8>>,
    pub timeout: Duration,
    pub max_output_bytes: usize,
    pub output_mode: OutputMode,
    pub truncation_marker: &'static str,
    pub spawned: Option<Arc<AtomicBool>>,
}

#[derive(Debug)]
pub struct Output {
    pub code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
    pub stdout_truncated: bool,
    pub stderr_truncated: bool,
    pub stdout_invalid_utf8: bool,
}

#[derive(Debug)]
pub enum Failure {
    Spawn(std::io::Error),
    Read(OutputStream, std::io::Error),
    Limit {
        stream: OutputStream,
        max_bytes: usize,
        observed_bytes: usize,
    },
    Timeout,
    Cancelled,
}

/// A running child that is killed, with its descendants, if its owner goes away first.
struct Guard(Option<Child>);

impl Drop for Guard {
    fn drop(&mut self) {
        let Some(mut child) = self.0.take() else {
            return;
        };
        match tokio::runtime::Handle::try_current() {
            Ok(runtime) => {
                runtime.spawn(terminate(child));
            }
            Err(_) => {
                let _ = child.start_kill();
            }
        }
    }
}

#[cfg(windows)]
async fn terminate(mut child: Child) {
    if let Some(pid) = child.id() {
        // /T takes the helpers git started (hooks, filters, ssh) with it.
        let mut kill = Command::new("taskkill");
        kill.args(["/pid", &pid.to_string(), "/T", "/F"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        hide_console(&mut kill);
        let killed = tokio::time::timeout(RELEASE_AFTER, kill.status()).await;
        if !matches!(killed, Ok(Ok(status)) if status.success()) {
            let _ = child.start_kill();
        }
    }
    let _ = tokio::time::timeout(RELEASE_AFTER, child.wait()).await;
}

#[cfg(unix)]
async fn terminate(mut child: Child) {
    use rustix::process::{Pid, Signal, kill_process_group};

    let group = child
        .id()
        .and_then(|pid| i32::try_from(pid).ok())
        .and_then(Pid::from_raw);
    let Some(group) = group else {
        return;
    };
    let _ = kill_process_group(group, Signal::TERM);
    if tokio::time::timeout(FORCE_KILL_AFTER, child.wait())
        .await
        .is_err()
    {
        let _ = kill_process_group(group, Signal::KILL);
        let _ = tokio::time::timeout(RELEASE_AFTER, child.wait()).await;
    }
}

#[cfg(windows)]
fn hide_console(command: &mut Command) {
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    command.creation_flags(CREATE_NO_WINDOW);
}

#[cfg(unix)]
fn hide_console(command: &mut Command) {
    command.process_group(0);
}

struct Collector {
    stream: OutputStream,
    bytes: Vec<u8>,
    max: usize,
    truncated: bool,
}

impl Collector {
    fn new(stream: OutputStream, max: usize) -> Self {
        Self {
            stream,
            bytes: Vec::new(),
            max,
            truncated: false,
        }
    }

    fn push(&mut self, chunk: &[u8], mode: OutputMode) -> Result<(), Failure> {
        if self.truncated {
            return Ok(());
        }
        let remaining = self.max - self.bytes.len();
        if chunk.len() > remaining {
            if mode == OutputMode::Error {
                return Err(Failure::Limit {
                    stream: self.stream,
                    max_bytes: self.max,
                    observed_bytes: self.bytes.len() + chunk.len(),
                });
            }
            self.truncated = true;
        }
        self.bytes
            .extend_from_slice(&chunk[..chunk.len().min(remaining)]);
        Ok(())
    }

    /// The text, and whether the bytes were not UTF-8.
    fn finish(mut self, marker: &str) -> (String, bool, bool) {
        // A byte cap can cut the last character; drop that valid incomplete tail.
        if self.truncated
            && let Err(error) = std::str::from_utf8(&self.bytes)
            && error.error_len().is_none()
        {
            self.bytes.truncate(error.valid_up_to());
        }
        let (mut text, invalid) = match String::from_utf8(self.bytes) {
            Ok(text) => (text, false),
            Err(error) => (String::from_utf8_lossy(error.as_bytes()).into_owned(), true),
        };
        if self.truncated {
            text.push_str(marker);
        }
        (text, self.truncated, invalid)
    }
}

/// Runs a program to its end.
///
/// # Errors
///
/// When it cannot start, is stopped by the deadline or `cancel`, or passes the output limit.
pub async fn run(
    spec: Spec,
    sink: Option<&mut ChunkSink<'_>>,
    cancel: &CancellationToken,
) -> Result<Output, Failure> {
    if cancel.is_cancelled() {
        return Err(Failure::Cancelled);
    }
    let mut command = Command::new(&spec.program);
    command
        .args(&spec.args)
        .stdin(if spec.stdin.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(cwd) = &spec.cwd {
        command.current_dir(cwd);
    }
    if spec.clear_env {
        command.env_clear();
    }
    for (name, value) in &spec.env {
        match value {
            Some(value) => command.env(name, value),
            None => command.env_remove(name),
        };
    }
    hide_console(&mut command);
    let mut child = Guard(Some(command.spawn().map_err(Failure::Spawn)?));
    if let Some(spawned) = &spec.spawned {
        spawned.store(true, Ordering::Release);
    }

    let result = tokio::select! {
        biased;
        () = cancel.cancelled() => Err(Failure::Cancelled),
        result = tokio::time::timeout(spec.timeout, communicate(&mut child, &spec, sink)) => {
            result.unwrap_or(Err(Failure::Timeout))
        }
    };
    match (result, child.0.take()) {
        (Ok(output), _) => Ok(output),
        (Err(failure), Some(child)) => {
            // Awaited, so the caller's cleanup runs after git has let go of its files.
            terminate(child).await;
            Err(failure)
        }
        (Err(failure), None) => Err(failure),
    }
}

/// Reads from a pipe that may already be closed; 0 means it is.
async fn read_some<R: tokio::io::AsyncRead + Unpin>(
    pipe: Option<&mut R>,
    buffer: &mut [u8],
) -> std::io::Result<usize> {
    match pipe {
        Some(pipe) => pipe.read(buffer).await,
        None => Ok(0),
    }
}

async fn communicate(
    guard: &mut Guard,
    spec: &Spec,
    mut sink: Option<&mut ChunkSink<'_>>,
) -> Result<Output, Failure> {
    let Some(child) = guard.0.as_mut() else {
        return Err(Failure::Cancelled);
    };
    let stdin = child.stdin.take();
    let mut stdout = child.stdout.take();
    let mut stderr = child.stderr.take();

    // A child that exits before reading all of stdin breaks the pipe; its status says why.
    let write = async move {
        if let (Some(mut pipe), Some(input)) = (stdin, spec.stdin.as_deref()) {
            let _ = pipe.write_all(input).await;
            let _ = pipe.shutdown().await;
        }
    };

    let mut out = Collector::new(OutputStream::Stdout, spec.max_output_bytes);
    let mut err = Collector::new(OutputStream::Stderr, spec.max_output_bytes);
    let read = async {
        let mut out_buffer = vec![0_u8; 32 * 1024];
        let mut err_buffer = vec![0_u8; 8 * 1024];
        while stdout.is_some() || stderr.is_some() {
            tokio::select! {
                read = read_some(stdout.as_mut(), &mut out_buffer), if stdout.is_some() => {
                    match read {
                        Ok(0) => stdout = None,
                        Ok(length) => {
                            let chunk = &out_buffer[..length];
                            if let Some(sink) = sink.as_mut() {
                                sink(OutputStream::Stdout, chunk);
                            }
                            out.push(chunk, spec.output_mode)?;
                        }
                        Err(error) => return Err(Failure::Read(OutputStream::Stdout, error)),
                    }
                }
                read = read_some(stderr.as_mut(), &mut err_buffer), if stderr.is_some() => {
                    match read {
                        Ok(0) => stderr = None,
                        Ok(length) => {
                            let chunk = &err_buffer[..length];
                            if let Some(sink) = sink.as_mut() {
                                sink(OutputStream::Stderr, chunk);
                            }
                            err.push(chunk, spec.output_mode)?;
                        }
                        Err(error) => return Err(Failure::Read(OutputStream::Stderr, error)),
                    }
                }
            }
        }
        Ok(())
    };
    let (read, ()) = tokio::join!(read, write);
    read?;

    let status = child
        .wait()
        .await
        .map_err(|error| Failure::Read(OutputStream::Stdout, error))?;
    let (stdout, stdout_truncated, stdout_invalid_utf8) = out.finish(spec.truncation_marker);
    let (stderr, stderr_truncated, _) = err.finish(spec.truncation_marker);
    Ok(Output {
        code: status.code(),
        stdout,
        stderr,
        stdout_truncated,
        stderr_truncated,
        stdout_invalid_utf8,
    })
}
