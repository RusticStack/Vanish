//! The agent child process: a replaced environment and a tree kill.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fmt;
use std::path::PathBuf;
use std::process::Stdio;

use tokio::io::AsyncReadExt;
use tokio::process::{Child, ChildStdin, ChildStdout, Command};

use crate::error::Error;

/// How to start an agent program.
#[derive(Clone, Default)]
pub struct Launch {
    pub program: PathBuf,
    pub args: Vec<OsString>,
    /// The whole environment of the child; nothing is inherited.
    pub env: BTreeMap<OsString, OsString>,
    pub cwd: Option<PathBuf>,
    /// The ACP `authenticate` method to call before the session opens.
    pub auth_method: Option<&'static str>,
}

/// Values in `env` may be secrets, so only their names are printed.
impl fmt::Debug for Launch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Launch")
            .field("program", &self.program)
            .field("args", &self.args)
            .field("env", &self.env.keys().collect::<Vec<_>>())
            .field("cwd", &self.cwd)
            .field("auth_method", &self.auth_method)
            .finish()
    }
}

/// A running agent. Dropping it kills the process tree.
#[derive(Debug)]
pub(crate) struct Process {
    child: Child,
}

pub(crate) struct Spawned {
    pub(crate) process: Process,
    pub(crate) stdin: ChildStdin,
    pub(crate) stdout: ChildStdout,
}

pub(crate) fn command(launch: &Launch) -> Command {
    let mut command = Command::new(&launch.program);
    command
        .args(&launch.args)
        .env_clear()
        .envs(&launch.env)
        .kill_on_drop(true);
    if let Some(cwd) = &launch.cwd {
        command.current_dir(cwd);
    }
    #[cfg(windows)]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    #[cfg(unix)]
    command.process_group(0);
    command
}

pub(crate) fn spawn_error(launch: &Launch, source: std::io::Error) -> Error {
    Error::Spawn {
        command: launch.program.display().to_string(),
        source,
    }
}

/// Starts the agent. Its stderr is drained and dropped: it can name the user's account.
pub(crate) fn spawn(launch: &Launch) -> Result<Spawned, Error> {
    let mut child = command(launch)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|source| spawn_error(launch, source))?;
    let (Some(stdin), Some(stdout), Some(mut stderr)) =
        (child.stdin.take(), child.stdout.take(), child.stderr.take())
    else {
        return Err(Error::Transport("the agent has no pipes".into()));
    };
    tokio::spawn(async move {
        let mut buffer = vec![0; 4096];
        while stderr.read(&mut buffer).await.is_ok_and(|read| read > 0) {}
    });
    Ok(Spawned {
        process: Process { child },
        stdin,
        stdout,
    })
}

impl Process {
    /// Waits for the agent to exit and returns its exit code.
    pub(crate) async fn wait(&mut self) -> Option<i32> {
        self.child
            .wait()
            .await
            .ok()
            .and_then(|status| status.code())
    }

    /// Kills the agent and everything it started, then reaps it.
    pub(crate) async fn kill(&mut self) {
        self.kill_tree();
        if let Err(error) = self.child.kill().await {
            tracing::debug!(%error, "agent was already gone");
        }
    }

    fn kill_tree(&mut self) {
        // An exited child's process id may already belong to someone else.
        if !matches!(self.child.try_wait(), Ok(None)) {
            return;
        }
        let Some(pid) = self.child.id() else { return };
        kill_tree(pid);
    }
}

#[cfg(windows)]
fn kill_tree(pid: u32) {
    use std::os::windows::process::CommandExt;
    let root = std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
    let taskkill = PathBuf::from(root).join("System32").join("taskkill.exe");
    let status = std::process::Command::new(taskkill)
        .args(["/T", "/F", "/PID", &pid.to_string()])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(0x0800_0000)
        .status();
    if let Err(error) = status {
        tracing::warn!(%error, pid, "could not stop the agent's process tree");
    }
}

#[cfg(unix)]
fn kill_tree(pid: u32) {
    let group = i32::try_from(pid)
        .ok()
        .and_then(rustix::process::Pid::from_raw);
    if let Some(group) = group
        && let Err(error) =
            rustix::process::kill_process_group(group, rustix::process::Signal::KILL)
    {
        tracing::warn!(%error, pid, "could not stop the agent's process group");
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        self.kill_tree();
    }
}
