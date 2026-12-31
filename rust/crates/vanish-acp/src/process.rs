//! The agent child process: a replaced environment and a tree kill.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fmt;
use std::path::PathBuf;
use std::process::Stdio;

use tokio::io::AsyncReadExt;
use tokio::process::{ChildStdin, ChildStdout, Command};
use vanish_terminal::process::OwnedChild;

use crate::error::Error;

#[derive(Clone, Default)]
pub struct Launch {
    pub program: PathBuf,
    pub args: Vec<OsString>,
    /// The whole environment of the child; nothing is inherited.
    pub env: BTreeMap<OsString, OsString>,
    pub cwd: Option<PathBuf>,
    /// The ACP `authenticate` method to call before the session opens.
    pub auth_method: Option<&'static str>,
    /// Where the agent keeps files of its own, such as its plans.
    pub own_files: Option<PathBuf>,
    /// Where each program gets a folder that has it ask before it changes something, see
    /// [`crate::Agent::ask_first`]. Without one, its own settings decide.
    pub gates: Option<PathBuf>,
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
            .field("own_files", &self.own_files)
            .field("gates", &self.gates)
            .finish()
    }
}

/// A running agent. Dropping it kills it and everything it started.
#[derive(Debug)]
pub(crate) struct Process(OwnedChild);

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
    let mut command = command(launch);
    command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut agent =
        OwnedChild::spawn(&mut command).map_err(|source| spawn_error(launch, source))?;
    let child = &mut agent.child;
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
        process: Process(agent),
        stdin,
        stdout,
    })
}

impl Process {
    pub(crate) fn pids(&self) -> Option<Vec<u32>> {
        self.0.members().pids()
    }

    /// Waits for the agent to exit and returns its exit code.
    pub(crate) async fn wait(&mut self) -> Option<i32> {
        let status = self.0.child.wait().await;
        status.ok().and_then(|status| status.code())
    }

    /// Kills the agent and everything it started, then reaps it.
    pub(crate) async fn kill(&mut self) {
        self.0.kill().await;
    }

    /// The agent did what it was for; the browser it opened for the user stays.
    pub(crate) fn let_go(&mut self) {
        self.0.let_go();
    }
}
