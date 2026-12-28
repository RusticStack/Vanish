//! Runs the user's own CLI with bounded output and no terminal.

use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::process::{Child, Command};

/// How to start `gh`.
#[derive(Debug, Clone)]
pub struct GhProgram {
    pub program: PathBuf,
    /// Added to every child's environment.
    pub env: Vec<(&'static str, String)>,
}

impl Default for GhProgram {
    fn default() -> Self {
        Self {
            program: "gh".into(),
            env: Vec::new(),
        }
    }
}

pub(crate) struct Output {
    pub code: Option<i32>,
    pub stdout: Vec<u8>,
    pub truncated: bool,
    pub stderr: String,
}

pub(crate) enum RunError {
    Missing,
    Failed(String),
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

/// Dropping the child kills it.
fn start(gh: &GhProgram, args: Vec<String>, stdin: Stdio, gt: bool) -> Result<Child, RunError> {
    let mut command = Command::new(&gh.program);
    #[cfg(windows)]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
        .args(args)
        // A debug log would hold the Authorization header.
        .env("GH_DEBUG", "")
        .env("GH_PROMPT_DISABLED", "1")
        .env("GH_NO_UPDATE_NOTIFIER", "1")
        .env("GH_PAGER", "")
        .env("NO_COLOR", "1")
        .envs(disabled_session_bus().map(|value| ("DBUS_SESSION_BUS_ADDRESS", value)))
        .envs(gh.env.iter().map(|(name, value)| (name, value)))
        .stdin(stdin)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    if gt {
        // A server or a build may itself run under a CI account. Only gt's
        // locally configured instances and their active users are eligible.
        for key in [
            "GITEA_TOKEN",
            "GITEA_INSTANCE_URL",
            "GITEA_INSTANCE_SSH_HOST",
            "GITEA_CLI_USER",
            "GITEA_CLI_HOST",
            "GITEA_CLI_REPO",
            "GITEA_CLI_DEBUG",
            "GITEA_CLI_PAGER",
        ] {
            command.env_remove(key);
        }
        command
            .env("GITEA_CLI_NO_UPDATE_NOTIFIER", "1")
            .env("GITEA_CLI_ERROR_FORMAT", "json")
            .arg("--no-input");
    }
    command.spawn().map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            RunError::Missing
        } else {
            RunError::Failed(error.to_string())
        }
    })
}

/// Runs `gh` to completion, whatever it exits with; dropping the future kills it.
pub(crate) async fn run(
    gh: &GhProgram,
    args: Vec<String>,
    input: Option<Vec<u8>>,
    timeout: Duration,
    max_output_bytes: usize,
) -> Result<Output, RunError> {
    invoke(gh, args, input, timeout, max_output_bytes, false).await
}

pub(crate) async fn run_gt(
    gt: &GhProgram,
    args: Vec<String>,
    timeout: Duration,
    max: usize,
) -> Result<Output, RunError> {
    invoke(gt, args, None, timeout, max, true).await
}

async fn invoke(
    gh: &GhProgram,
    args: Vec<String>,
    input: Option<Vec<u8>>,
    timeout: Duration,
    max_output_bytes: usize,
    gt: bool,
) -> Result<Output, RunError> {
    let stdin = if input.is_some() {
        Stdio::piped()
    } else {
        Stdio::null()
    };
    let mut child = start(gh, args, stdin, gt)?;
    let stdin = child.stdin.take();
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let failed = |error: std::io::Error| RunError::Failed(error.to_string());
    let run = async {
        // A child that exits before reading all of stdin breaks the pipe; its status says why.
        let write = async move {
            if let (Some(mut pipe), Some(input)) = (stdin, input) {
                let _ = pipe.write_all(&input).await;
                let _ = pipe.shutdown().await;
            }
        };
        let (out, err, ()) = tokio::join!(
            collect(stdout, max_output_bytes),
            collect(stderr, 64 * 1024),
            write
        );
        let (stdout, truncated) = out.map_err(failed)?;
        let (stderr, _) = err.map_err(failed)?;
        let status = child.wait().await.map_err(failed)?;
        Ok(Output {
            code: status.code(),
            stdout,
            truncated,
            stderr: String::from_utf8_lossy(&stderr).into_owned(),
        })
    };
    tokio::time::timeout(timeout, run)
        .await
        .unwrap_or(Err(RunError::Timeout))
}

/// `gh` reads its keyring through godbus, which autolaunches a `dbus-launch` daemon that outlives
/// it when no session bus is configured or discoverable. Only then turn the bus off.
#[cfg(unix)]
fn disabled_session_bus() -> Option<String> {
    use std::os::unix::fs::MetadataExt;

    let address = std::env::var("DBUS_SESSION_BUS_ADDRESS").unwrap_or_default();
    if !address.is_empty() && address != "autolaunch:" {
        return None;
    }
    let uid = std::fs::metadata("/proc/self").ok()?.uid();
    let runtime = PathBuf::from(format!("/run/user/{uid}"));
    if runtime.join("bus").try_exists().unwrap_or(true) {
        return None;
    }
    let session = std::fs::read_to_string(runtime.join("dbus-session")).unwrap_or_default();
    let found = session
        .strip_prefix("DBUS_SESSION_BUS_ADDRESS=")
        .is_some_and(|rest| !rest.trim_end_matches(['\r', '\n']).is_empty());
    (!found).then(|| "disabled:".to_owned())
}

#[cfg(not(unix))]
fn disabled_session_bus() -> Option<String> {
    None
}
