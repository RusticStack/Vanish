//! One command run to completion: bounded output, a deadline, and a kill that does not leave
//! the tree behind. Mirrors `processRunner.ts`.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::process::Command;

use super::tree::{ProcessTree, TreeChild};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum OutputMode {
    /// Fail when a stream passes the limit.
    #[default]
    Error,
    /// Keep the first bytes and go on reading.
    Truncate,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum TimeoutBehavior {
    #[default]
    Error,
    /// Succeed with `timed_out` set and no output.
    TimedOutResult,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stream {
    Stdout,
    Stderr,
    ExitCode,
}

impl std::fmt::Display for Stream {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Stdout => "stdout",
            Self::Stderr => "stderr",
            Self::ExitCode => "exitCode",
        })
    }
}

/// Receives every chunk of stdout, including bytes past the buffered limit.
pub type ChunkSink = Box<dyn FnMut(&[u8]) + Send>;

pub struct RunInput {
    pub command: String,
    pub args: Vec<String>,
    /// `command` is a shell and `args` holds one command line for it, passed as written.
    pub shell: bool,
    pub cwd: Option<PathBuf>,
    pub timeout: Duration,
    /// Changes to the inherited environment; `None` removes a variable.
    pub env: Vec<(String, Option<String>)>,
    pub stdin: Option<Vec<u8>>,
    pub on_stdout_chunk: Option<ChunkSink>,
    pub max_output_bytes: usize,
    pub output_mode: OutputMode,
    pub truncated_marker: String,
    pub timeout_behavior: TimeoutBehavior,
}

impl Default for RunInput {
    fn default() -> Self {
        Self {
            command: String::new(),
            args: Vec::new(),
            shell: false,
            cwd: None,
            timeout: Duration::from_secs(60),
            env: Vec::new(),
            stdin: None,
            on_stdout_chunk: None,
            max_output_bytes: 8 * 1024 * 1024,
            output_mode: OutputMode::Error,
            truncated_marker: String::new(),
            timeout_behavior: TimeoutBehavior::Error,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RunOutput {
    pub stdout: String,
    pub stderr: String,
    pub code: Option<i32>,
    pub timed_out: bool,
    pub stdout_truncated: bool,
    pub stderr_truncated: bool,
    pub stdout_invalid_utf8: bool,
    pub stderr_invalid_utf8: bool,
}

#[derive(Debug, thiserror::Error)]
pub enum RunError {
    #[error("Failed to spawn process {invocation}")]
    Spawn {
        invocation: String,
        source: std::io::Error,
    },
    #[error("Failed to write stdin for process {invocation}")]
    Stdin {
        invocation: String,
        source: std::io::Error,
    },
    #[error(
        "Process {invocation} {stream} produced {observed_bytes} bytes, exceeding the {max_bytes} byte limit"
    )]
    OutputLimit {
        invocation: String,
        stream: Stream,
        max_bytes: usize,
        observed_bytes: usize,
    },
    #[error("Failed to read {stream} for process {invocation}")]
    Read {
        invocation: String,
        stream: Stream,
        source: std::io::Error,
    },
    #[error("Process {invocation} timed out after {timeout_ms}ms")]
    Timeout {
        invocation: String,
        timeout_ms: u128,
    },
}

/// Ends the tree when the caller goes away before the command does.
struct Guard(Option<TreeChild>);

impl Drop for Guard {
    fn drop(&mut self) {
        let Some(mut running) = self.0.take() else {
            return;
        };
        match tokio::runtime::Handle::try_current() {
            Ok(runtime) => {
                runtime.spawn(async move { running.tree.end(&mut running.child).await });
            }
            Err(_) => running.tree.kill(),
        }
    }
}

fn command_for(input: &RunInput) -> Command {
    let mut env: crate::types::Env = std::env::vars_os()
        .map(|(k, v)| {
            (
                k.to_string_lossy().into_owned(),
                v.to_string_lossy().into_owned(),
            )
        })
        .collect();
    for (name, value) in &input.env {
        let existing = crate::env::key_of(&env, name).cloned();
        if let Some(existing) = existing {
            env.remove(&existing);
        }
        if let Some(value) = value {
            env.insert(name.clone(), value.clone());
        }
    }
    let here = input.cwd.clone().unwrap_or_else(|| PathBuf::from("."));
    let mut command;
    if input.shell {
        let line = input.args.join(" ");
        command = Command::new(&input.command);
        let is_cmd = Path::new(&input.command)
            .file_stem()
            .is_some_and(|s| s.eq_ignore_ascii_case("cmd"));
        #[cfg(windows)]
        if is_cmd {
            // cmd.exe does not undo argument quoting, so it gets the line as written.
            command.raw_arg(format!("/d /s /c \"{line}\""));
        } else {
            command.arg("-c").arg(line);
        }
        #[cfg(unix)]
        {
            let _ = is_cmd;
            command.arg("-c").arg(line);
        }
    } else {
        // Windows runs only `.exe` by bare name; `npm` and friends are `.cmd` shims, and script
        // entries need node.
        let found = if cfg!(windows) {
            super::find_program(&input.command, &env, &here)
        } else {
            None
        };
        let program = found.unwrap_or_else(|| PathBuf::from(&input.command));
        let script = cfg!(windows)
            && program.extension().is_some_and(|e| {
                ["js", "mjs", "cjs"]
                    .iter()
                    .any(|x| e.eq_ignore_ascii_case(x))
            });
        if script {
            let node = super::find_program("node", &env, &here);
            command = Command::new(node.unwrap_or_else(|| "node".into()));
            command.arg(program);
        } else {
            command = Command::new(program);
        }
        command.args(&input.args);
    }
    for (name, value) in &input.env {
        match value {
            Some(value) => command.env(name, value),
            None => command.env_remove(name),
        };
    }
    if let Some(cwd) = &input.cwd {
        command.current_dir(cwd);
    }
    command
}

struct Collector {
    bytes: Vec<u8>,
    max: usize,
    truncated: bool,
}

impl Collector {
    /// Reads a pipe to its end.
    async fn read(
        &mut self,
        mut pipe: impl AsyncRead + Unpin,
        stream: Stream,
        mode: OutputMode,
        invocation: &str,
        sink: Option<&mut ChunkSink>,
    ) -> Result<(), RunError> {
        let mut sink = sink;
        let mut buffer = vec![0; 16 * 1024];
        loop {
            let length = pipe
                .read(&mut buffer)
                .await
                .map_err(|source| RunError::Read {
                    invocation: invocation.to_owned(),
                    stream,
                    source,
                })?;
            if length == 0 {
                return Ok(());
            }
            let chunk = &buffer[..length];
            if let Some(sink) = sink.as_mut() {
                sink(chunk);
            }
            if self.truncated {
                continue;
            }
            let remaining = self.max - self.bytes.len();
            if chunk.len() > remaining {
                if mode == OutputMode::Error {
                    return Err(RunError::OutputLimit {
                        invocation: invocation.to_owned(),
                        stream,
                        max_bytes: self.max,
                        observed_bytes: self.bytes.len() + chunk.len(),
                    });
                }
                self.truncated = true;
            }
            self.bytes
                .extend_from_slice(&chunk[..chunk.len().min(remaining)]);
        }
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

async fn communicate(
    running: &mut TreeChild,
    input: &mut RunInput,
    invocation: &str,
) -> Result<RunOutput, RunError> {
    let stdin = running.child.stdin.take();
    let stdout = running.child.stdout.take();
    let stderr = running.child.stderr.take();
    let max = input.max_output_bytes;
    let mode = input.output_mode;
    let data = input.stdin.take();

    let write = async move {
        if let (Some(mut pipe), Some(data)) = (stdin, data) {
            pipe.write_all(&data).await?;
            pipe.shutdown().await?;
        }
        Ok::<(), std::io::Error>(())
    };
    let collector = || Collector {
        bytes: Vec::new(),
        max,
        truncated: false,
    };
    let (mut out, mut err) = (collector(), collector());
    let sink = input.on_stdout_chunk.as_mut();
    let read_out = async {
        match stdout {
            Some(pipe) => out.read(pipe, Stream::Stdout, mode, invocation, sink).await,
            None => Ok(()),
        }
    };
    let read_err = async {
        match stderr {
            Some(pipe) => err.read(pipe, Stream::Stderr, mode, invocation, None).await,
            None => Ok(()),
        }
    };
    let (written, ()) = tokio::try_join!(async { Ok::<_, RunError>(write.await) }, async {
        tokio::try_join!(read_out, read_err).map(|_| ())
    },)?;

    let status = running
        .child
        .wait()
        .await
        .map_err(|source| RunError::Read {
            invocation: invocation.to_owned(),
            stream: Stream::ExitCode,
            source,
        })?;
    // A child that exits before reading all of stdin breaks the pipe; its status says why.
    let Some(code) = status.code() else {
        return Err(match written {
            Err(source) => RunError::Stdin {
                invocation: invocation.to_owned(),
                source,
            },
            Ok(()) => RunError::Read {
                invocation: invocation.to_owned(),
                stream: Stream::ExitCode,
                source: std::io::Error::other(status.to_string()),
            },
        });
    };
    let (stdout, stdout_truncated, stdout_invalid_utf8) = out.finish(&input.truncated_marker);
    let (stderr, stderr_truncated, stderr_invalid_utf8) = err.finish(&input.truncated_marker);
    Ok(RunOutput {
        stdout,
        stderr,
        code: Some(code),
        timed_out: false,
        stdout_truncated,
        stderr_truncated,
        stdout_invalid_utf8,
        stderr_invalid_utf8,
    })
}

/// Runs a command to completion. Dropping the future ends the whole tree.
pub async fn run(mut input: RunInput) -> Result<RunOutput, RunError> {
    let invocation = match &input.cwd {
        Some(cwd) => format!("'{}' in '{}'", input.command, cwd.display()),
        None => format!("'{}'", input.command),
    };
    let mut command = command_for(&input);
    command
        .stdin(if input.stdin.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let spawned = ProcessTree::spawn(&mut command).map_err(|source| RunError::Spawn {
        invocation: invocation.clone(),
        source,
    })?;
    let mut guard = Guard(Some(spawned));
    let timeout = input.timeout;
    let result = match guard.0.as_mut() {
        Some(running) => {
            tokio::time::timeout(timeout, communicate(running, &mut input, &invocation)).await
        }
        None => return Ok(RunOutput::default()),
    };
    match result {
        Ok(Ok(output)) => {
            // Descendants the command left behind on purpose keep running.
            guard.0 = None;
            Ok(output)
        }
        failed => {
            if let Some(mut running) = guard.0.take() {
                // Awaited, so the caller's cleanup runs after the processes let go of files.
                running.tree.end(&mut running.child).await;
            }
            match failed {
                Ok(Err(error)) => Err(error),
                _ if input.timeout_behavior == TimeoutBehavior::TimedOutResult => Ok(RunOutput {
                    timed_out: true,
                    ..RunOutput::default()
                }),
                _ => Err(RunError::Timeout {
                    invocation,
                    timeout_ms: timeout.as_millis(),
                }),
            }
        }
    }
}
