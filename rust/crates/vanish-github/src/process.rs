//! One child process with bounded output and a deadline; dropping the future kills it.

use std::ffi::OsString;
use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::process::Command;

#[derive(Debug)]
pub(crate) struct Spec {
    pub program: OsString,
    pub args: Vec<OsString>,
    pub cwd: Option<PathBuf>,
    pub env: Vec<(&'static str, String)>,
    pub stdin: Option<Vec<u8>>,
    pub timeout: Duration,
    pub max_output_bytes: usize,
}

#[derive(Debug)]
pub(crate) struct Output {
    pub code: Option<i32>,
    pub stdout: Vec<u8>,
    pub stdout_truncated: bool,
    pub stderr: String,
}

#[derive(Debug)]
pub(crate) enum Failure {
    Spawn(std::io::Error),
    Read(std::io::Error),
    Timeout,
}

/// Keeps the first `max` bytes and drains the rest, so the child never blocks on a full pipe.
async fn collect<R: AsyncRead + Unpin>(
    pipe: Option<R>,
    max: usize,
) -> std::io::Result<(Vec<u8>, bool)> {
    let mut bytes = Vec::new();
    let mut truncated = false;
    let Some(mut pipe) = pipe else {
        return Ok((bytes, truncated));
    };
    let mut buffer = vec![0_u8; 16 * 1024];
    loop {
        let length = pipe.read(&mut buffer).await?;
        if length == 0 {
            return Ok((bytes, truncated));
        }
        let room = max - bytes.len();
        truncated |= length > room;
        bytes.extend_from_slice(&buffer[..length.min(room)]);
    }
}

pub(crate) fn command(program: &OsString) -> Command {
    #[cfg_attr(not(windows), allow(unused_mut))]
    let mut command = Command::new(program);
    #[cfg(windows)]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command.kill_on_drop(true);
    command
}

pub(crate) async fn run(spec: Spec) -> Result<Output, Failure> {
    let mut command = command(&spec.program);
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
    for (name, value) in &spec.env {
        command.env(name, value);
    }
    let mut child = command.spawn().map_err(Failure::Spawn)?;
    let stdin = child.stdin.take();
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let input = spec.stdin;
    let run = async {
        // A child that exits before reading all of stdin breaks the pipe; its status says why.
        let write = async move {
            if let (Some(mut pipe), Some(input)) = (stdin, input) {
                let _ = pipe.write_all(&input).await;
                let _ = pipe.shutdown().await;
            }
        };
        let (out, err, ()) = tokio::join!(
            collect(stdout, spec.max_output_bytes),
            collect(stderr, 64 * 1024),
            write
        );
        let (stdout, stdout_truncated) = out.map_err(Failure::Read)?;
        let (stderr, _) = err.map_err(Failure::Read)?;
        let status = child.wait().await.map_err(Failure::Read)?;
        Ok(Output {
            code: status.code(),
            stdout,
            stdout_truncated,
            stderr: String::from_utf8_lossy(&stderr).into_owned(),
        })
    };
    tokio::time::timeout(spec.timeout, run)
        .await
        .unwrap_or(Err(Failure::Timeout))
}
