//! What this crate asks of Git. `vanish-git` supplies the process; the commands and
//! the reading of their output stay here.

use std::io;
use std::path::Path;
use std::time::Duration;

#[derive(Debug)]
pub struct GitRequest<'a> {
    pub cwd: &'a Path,
    pub args: &'a [String],
    pub stdin: &'a [u8],
    /// The process is killed past this and `run` fails.
    pub timeout: Duration,
}

/// Runs `git`, handing stdout over as it arrives. Returns the exit code.
pub trait Git: Send + Sync {
    fn run(&self, request: &GitRequest<'_>, stdout: &mut dyn FnMut(&[u8])) -> io::Result<i32>;
}

pub(crate) struct Output {
    pub code: i32,
    pub stdout: Vec<u8>,
    pub truncated: bool,
}

/// Runs `git` keeping at most `limit` bytes of stdout. `None` when it could not run.
pub(crate) fn collect(
    git: &dyn Git,
    cwd: &str,
    args: &[&str],
    stdin: &[u8],
    timeout: Duration,
    limit: usize,
) -> Option<Output> {
    let args: Vec<String> = args.iter().map(|&a| a.to_owned()).collect();
    let mut stdout = Vec::new();
    let mut truncated = false;
    let request = GitRequest {
        cwd: Path::new(cwd),
        args: &args,
        stdin,
        timeout,
    };
    let code = git
        .run(&request, &mut |chunk| {
            let room = limit - stdout.len();
            truncated |= chunk.len() > room;
            stdout.extend_from_slice(&chunk[..chunk.len().min(room)]);
        })
        .inspect_err(|error| tracing::debug!(%error, cwd, "git did not run"))
        .ok()?;
    Some(Output {
        code,
        stdout,
        truncated,
    })
}

/// NUL-terminated records, decoded leniently.
pub(crate) fn records(bytes: &[u8]) -> impl Iterator<Item = String> {
    bytes
        .split(|&b| b == 0)
        .filter(|record| !record.is_empty())
        .map(|record| String::from_utf8_lossy(record).into_owned())
}

/// The folders `git worktree list` names, older Git included.
pub(crate) fn worktree_paths(git: &dyn Git, cwd: &str) -> Vec<String> {
    let list = |extra: &[&str]| {
        let mut args = vec!["worktree", "list", "--porcelain"];
        args.extend_from_slice(extra);
        collect(
            git,
            cwd,
            &args,
            b"",
            Duration::from_secs(5),
            4 * 1024 * 1024,
        )
    };
    let Some(mut output) = list(&["-z"]) else {
        return Vec::new();
    };
    let mut separator = 0;
    if output.code == 129 {
        let Some(plain) = list(&[]) else {
            return Vec::new();
        };
        output = plain;
        separator = b'\n';
    }
    if output.code != 0 {
        return Vec::new();
    }
    let mut paths = Vec::new();
    let mut current: Option<String> = None;
    let mut prunable = false;
    for line in output.stdout.split(|&b| b == separator) {
        let line = String::from_utf8_lossy(line);
        let line = line.trim_end_matches('\r');
        if let Some(path) = line.strip_prefix("worktree ") {
            paths.extend(current.take().filter(|_| !prunable));
            current = Some(path.to_owned());
            prunable = false;
        } else if line == "prunable" || line.starts_with("prunable ") {
            prunable = true;
        }
    }
    paths.extend(current.filter(|_| !prunable));
    paths
}
