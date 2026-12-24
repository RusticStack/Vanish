//! Short runs of the providers' programs.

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

/// How long a check of a provider may take. `VANISH_<PROVIDER>_PROBE_TIMEOUT_MS` gives a slow computer
/// more time than usual, never less.
pub(crate) fn limit(provider: &str, usual: Duration, env: &Env) -> Duration {
    crate::env::get(env, &format!("VANISH_{provider}_PROBE_TIMEOUT_MS"))
        .and_then(|value| value.trim().parse::<u32>().ok())
        .map_or(usual, |own| usual.max(Duration::from_millis(own.into())))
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
        extensions
            .iter()
            .any(|known| known[1..].eq_ignore_ascii_case(&extension.to_string_lossy()))
    });
    let names: Vec<String> = if has_one {
        vec![name.to_owned()]
    } else {
        extensions
            .iter()
            .map(|extension| format!("{name}{extension}"))
            .collect()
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

/// Where a program is, when it is anywhere.
pub(crate) fn locate(name: &str, env: &Env) -> Option<PathBuf> {
    let found = find(name, env);
    if found.components().count() > 1 {
        return found.is_file().then_some(found);
    }
    std::env::split_paths(crate::env::get(env, "PATH")?)
        .map(|folder| folder.join(&found))
        .find(|program| is_program(program))
}

#[cfg(unix)]
fn is_program(file: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt as _;
    file.metadata()
        .is_ok_and(|data| data.is_file() && data.permissions().mode() & 0o111 != 0)
}

#[cfg(not(unix))]
fn is_program(file: &Path) -> bool {
    file.is_file()
}

#[cfg(test)]
pub(crate) fn write_empty_program(file: &Path) {
    std::fs::write(file, "").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(file, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
}

/// A command of a provider's program with exactly the variables of `env`.
pub(crate) fn command(program: &Path, arguments: &[&str], env: &Env, folder: &Path) -> Command {
    let mut command = Command::new(program);
    command
        .args(arguments)
        .current_dir(folder)
        .env_clear()
        .envs(env);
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

/// Runs a command to its end. It is stopped with everything it started when it takes longer: a
/// launcher script's program would otherwise go on and hold the pipes.
pub(crate) async fn run(command: Command, limit: Duration) -> Result<Output, RunError> {
    let mut tree = Tree::spawn(command).map_err(|error| match error.kind() {
        io::ErrorKind::NotFound => RunError::NotFound,
        _ => RunError::Io(error),
    })?;
    let (stdout, stderr) = (tree.child.stdout.take(), tree.child.stderr.take());
    let work = async {
        let (stdout, stderr) = tokio::try_join!(read(stdout), read(stderr))?;
        let code = tree.child.wait().await?.code();
        Ok(Output {
            code,
            stdout,
            stderr,
        })
    };
    let output = tokio::time::timeout(limit, work)
        .await
        .unwrap_or(Err(RunError::Timeout))?;
    // What a launcher script says when the program behind it is gone.
    if cfg!(windows)
        && (output.code == Some(9009)
            || output
                .stderr
                .contains("is not recognized as an internal or external command"))
    {
        return Err(RunError::NotFound);
    }
    Ok(output)
}

/// Bytes of an installer's output that are kept for the user, from its end.
const KEPT_OUTPUT: usize = 10_000;

/// A program with everything it starts. Dropping it before its end stops them all.
#[derive(Debug)]
pub(crate) struct Tree {
    child: tokio::process::Child,
}

impl Tree {
    pub(crate) fn spawn(mut command: Command) -> io::Result<Self> {
        #[cfg(unix)]
        command.process_group(0);
        let child = command
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()?;
        Ok(Self { child })
    }

    /// Waits for the end. `line` gets each line the program prints.
    pub(crate) async fn finish(mut self, line: impl Fn(&str)) -> io::Result<Output> {
        let (stdout, stderr) = (self.child.stdout.take(), self.child.stderr.take());
        let (stdout, stderr) = tokio::try_join!(tail(stdout, &line), tail(stderr, &line))?;
        let code = self.child.wait().await?.code();
        Ok(Output {
            code,
            stdout,
            stderr,
        })
    }
}

/// Reads to the end and keeps the last part.
async fn tail(stream: Option<impl AsyncRead + Unpin>, line: &impl Fn(&str)) -> io::Result<String> {
    let Some(mut stream) = stream else {
        return Ok(String::new());
    };
    let mut kept: Vec<u8> = Vec::new();
    let mut open: Vec<u8> = Vec::new();
    let mut buffer = [0; 4096];
    loop {
        let read = stream.read(&mut buffer).await?;
        if read == 0 {
            break;
        }
        let bytes = &buffer[..read];
        kept.extend_from_slice(bytes);
        if kept.len() > 2 * KEPT_OUTPUT {
            kept.drain(..kept.len() - KEPT_OUTPUT);
        }
        // Progress bars return to the start of their line instead of ending it.
        for byte in bytes {
            match byte {
                b'\n' | b'\r' => {
                    line(&String::from_utf8_lossy(&open));
                    open.clear();
                }
                _ if open.len() < 4096 => open.push(*byte),
                _ => {}
            }
        }
    }
    kept.drain(..kept.len().saturating_sub(KEPT_OUTPUT));
    Ok(String::from_utf8_lossy(&kept).into_owned())
}

impl Drop for Tree {
    fn drop(&mut self) {
        // There is no id any more once the end was waited for.
        let Some(id) = self.child.id() else { return };
        // Waited for, because the children are only found while their parent still runs.
        if let Err(error) = kill_tree(id) {
            tracing::warn!(%error, "could not stop a program and its children");
        }
    }
}

#[cfg(windows)]
fn kill_tree(id: u32) -> io::Result<()> {
    use std::os::windows::process::CommandExt as _;
    let root =
        std::env::var_os("SystemRoot").map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from);
    std::process::Command::new(root.join("System32").join("taskkill.exe"))
        .args(["/T", "/F", "/PID", &id.to_string()])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(0x0800_0000)
        .status()
        .map(drop)
}

/// The program leads the process group of everything it starts.
#[cfg(unix)]
fn kill_tree(id: u32) -> io::Result<()> {
    use rustix::process::{Pid, Signal, kill_process_group};
    match i32::try_from(id).ok().and_then(Pid::from_raw) {
        Some(group) => Ok(kill_process_group(group, Signal::KILL)?),
        None => Ok(()),
    }
}
