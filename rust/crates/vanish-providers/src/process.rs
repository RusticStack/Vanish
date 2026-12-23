//! Short runs of the providers' programs. Replaces the running part of `snapshotProbe.ts`.

use std::io;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::process::Command;

use crate::env::Env;

const MAX_OUTPUT: u64 = 8 * 1024 * 1024;

#[derive(Debug)]
pub(crate) struct Output {
    pub code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum RunError {
    #[error("the program was not found")]
    NotFound,
    #[error("the program could not be run: {0}")]
    Io(#[from] io::Error),
    #[error("the program did not finish in time")]
    Timeout,
    #[error("the program printed too much")]
    TooMuch,
}

/// Finds a program by its name on the `PATH` of `env`. Windows itself would find neither `.cmd`
/// launchers nor a `PATH` that is not this process's.
#[cfg(windows)]
pub(crate) fn find(name: &str, env: &Env) -> PathBuf {
    let plain = PathBuf::from(name);
    let extensions: Vec<&str> = crate::env::get(env, "PATHEXT")
        .unwrap_or(".COM;.EXE;.BAT;.CMD")
        .split(';')
        .filter(|extension| !extension.is_empty())
        .collect();
    let has_one = plain.extension().is_some_and(|extension| {
        extensions.iter().any(|known| known[1..].eq_ignore_ascii_case(&extension.to_string_lossy()))
    });
    let names: Vec<String> = if has_one {
        vec![name.to_owned()]
    } else {
        extensions.iter().map(|extension| format!("{name}{extension}")).collect()
    };
    let folders: Vec<PathBuf> = if plain.components().count() > 1 {
        vec![PathBuf::new()]
    } else {
        std::env::split_paths(crate::env::get(env, "PATH").unwrap_or_default()).collect()
    };
    folders
        .iter()
        .flat_map(|folder| names.iter().map(move |name| folder.join(name)))
        .find(|program| program.is_file())
        .unwrap_or(plain)
}

/// Starting a program looks its name up here, on the `PATH` it gets.
#[cfg(not(windows))]
pub(crate) fn find(name: &str, _env: &Env) -> PathBuf {
    PathBuf::from(name)
}

/// A command of a provider's program with exactly the variables of `env`.
pub(crate) fn command(program: &Path, arguments: &[&str], env: &Env, folder: &Path) -> Command {
    let mut command = Command::new(program);
    command.args(arguments).current_dir(folder).env_clear().envs(env);
    hide_console(&mut command);
    command
}

#[cfg(windows)]
pub(crate) fn hide_console(command: &mut Command) {
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    command.creation_flags(CREATE_NO_WINDOW);
}

#[cfg(not(windows))]
pub(crate) fn hide_console(_command: &mut Command) {}

async fn read(stream: Option<impl AsyncRead + Unpin>) -> Result<String, RunError> {
    let mut bytes = Vec::new();
    if let Some(stream) = stream {
        stream.take(MAX_OUTPUT + 1).read_to_end(&mut bytes).await?;
    }
    if bytes.len() as u64 > MAX_OUTPUT {
        return Err(RunError::TooMuch);
    }
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

/// Runs a command to its end. It is killed when it takes longer.
pub(crate) async fn run(mut command: Command, limit: Duration) -> Result<Output, RunError> {
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let mut child = command.spawn().map_err(|error| match error.kind() {
        io::ErrorKind::NotFound => RunError::NotFound,
        _ => RunError::Io(error),
    })?;
    let (stdout, stderr) = (child.stdout.take(), child.stderr.take());
    let work = async {
        let (stdout, stderr) = tokio::try_join!(read(stdout), read(stderr))?;
        let code = child.wait().await?.code();
        Ok(Output { code, stdout, stderr })
    };
    let output = tokio::time::timeout(limit, work).await.unwrap_or(Err(RunError::Timeout))?;
    // What a launcher script says when the program behind it is gone.
    if cfg!(windows)
        && (output.code == Some(9009)
            || output.stderr.contains("is not recognized as an internal or external command"))
    {
        return Err(RunError::NotFound);
    }
    Ok(output)
}
