//! Starting a program of the user that outlives this server.

use std::io;
use std::path::PathBuf;
use std::process::Stdio;

use tokio::process::Command;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Launch {
    pub(crate) program: PathBuf,
    pub(crate) args: Vec<String>,
    /// Added to the inherited environment.
    pub(crate) env: Vec<(String, String)>,
}

/// Starts the program without a console or a shell and does not wait for it. The runtime collects
/// it when it ends.
pub(crate) fn start(launch: &Launch) -> io::Result<()> {
    let mut command = command(launch);
    command.args(&launch.args);
    command.spawn().map(drop)
}

fn command(launch: &Launch) -> Command {
    let mut command = Command::new(&launch.program);
    command
        .envs(launch.env.iter().map(|(key, value)| (key, value)))
        // An Electron editor would run as Node and end at once.
        .env_remove("ELECTRON_RUN_AS_NODE")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    command.creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW);
    #[cfg(unix)]
    command.process_group(0);
    command
}

/// Starts the program with a command line it reads by its own rules.
#[cfg(windows)]
pub(crate) fn start_verbatim(launch: &Launch) -> io::Result<()> {
    let mut command = command(launch);
    for arg in &launch.args {
        command.raw_arg(arg);
    }
    command.spawn().map(drop)
}
