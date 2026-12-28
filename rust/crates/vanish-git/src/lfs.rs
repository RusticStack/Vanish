//! Large files in the current checkout. Looking at the panel never downloads anything.

#![expect(clippy::result_large_err, reason = "Git's shared wire error")]

mod endpoints;

use std::io::Read;
use std::path::{Component, Path};
use std::time::Duration;

use tokio_util::sync::CancellationToken;

use crate::git::EnvChanges;
use crate::status::exec::Call;
use crate::{Git, GitCommand, GitCommandError, GitFailureReason};

pub use endpoints::Endpoint;
use endpoints::{Check, Plan};

const READ: &str = "GitVcsDriver.lfsStatus";
const DOWNLOAD: &str = "GitVcsDriver.downloadLargeFiles";
/// Git LFS itself stops looking for a pointer at this many bytes.
pub(crate) const POINTER_MAX_BYTES: u64 = 1024;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Status {
    pub installed: bool,
    pub missing_files: u64,
    pub missing_bytes: u64,
    pub download: Option<Endpoint>,
    pub upload: Option<Endpoint>,
}

pub struct Panel {
    pub homes: crate::homes::Homes,
    pub git_push_remote: Option<String>,
    /// Omitted when there are no tracked LFS paths and neither transfer has an override.
    pub large_files: Result<Option<Status>, GitCommandError>,
}

// A checkout can introduce a new .lfsconfig while Git is already running its filters.
// The previous checkout cannot authorize that address. Moves have stricter filter
// controls of their own.
pub(crate) fn implicit_checkout(command: &GitCommand) -> bool {
    if command.operation == "MoveGit" {
        return false;
    }
    let mut args = command
        .args
        .iter()
        .map(|arg| arg.to_str().unwrap_or_default());
    while let Some(arg) = args.next() {
        match arg {
            "-c" | "-C" | "--git-dir" | "--work-tree" | "--namespace" | "--config-env" => {
                let _ = args.next();
            }
            option if option.starts_with('-') => {}
            "clone" | "checkout" | "switch" | "pull" | "merge" | "rebase" | "cherry-pick"
            | "revert" | "restore" | "checkout-index" => return true,
            "worktree" => return args.next() == Some("add"),
            "submodule" => return args.next() == Some("update"),
            "sparse-checkout" => {
                return matches!(
                    args.next(),
                    Some("set" | "add" | "init" | "reapply" | "disable")
                );
            }
            "read-tree" => {
                return args.any(|option| {
                    option.starts_with('-') && !option.starts_with("--") && option.contains('u')
                });
            }
            "reset" => {
                return args
                    .take_while(|&arg| arg != "--")
                    .any(|arg| matches!(arg, "--hard" | "--merge" | "--keep"));
            }
            _ => return false,
        }
    }
    false
}

pub(crate) fn pointer(text: &str) -> Option<(&str, u64)> {
    let mut lines = text.lines();
    match lines.next()? {
        "version https://git-lfs.github.com/spec/v1"
        | "version https://hawser.github.com/spec/v1" => {}
        _ => return None,
    }
    let oid = lines
        .find(|line| !line.starts_with("ext-"))?
        .strip_prefix("oid sha256:")?;
    if oid.len() != 64 || !oid.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let size = lines.next()?.strip_prefix("size ")?.parse().ok()?;
    lines.next().is_none().then_some((oid, size))
}

// Git lists tracked paths even under a directory replaced locally by a symlink.
fn working_pointer(root: &Path, name: &str) -> std::io::Result<Option<u64>> {
    let mut path = root.to_path_buf();
    let mut parts = Path::new(name).components().peekable();
    while let Some(part) = parts.next() {
        let Component::Normal(part) = part else {
            return Ok(None);
        };
        path.push(part);
        let metadata = std::fs::symlink_metadata(&path)?;
        if parts.peek().is_some() {
            if !metadata.is_dir() {
                return Ok(None);
            }
        } else if !metadata.is_file() || metadata.len() >= POINTER_MAX_BYTES {
            return Ok(None);
        }
    }
    let mut bytes = Vec::new();
    std::fs::File::open(path)?
        .take(POINTER_MAX_BYTES)
        .read_to_end(&mut bytes)?;
    Ok(std::str::from_utf8(&bytes)
        .ok()
        .and_then(pointer)
        .map(|(_, size)| size))
}

async fn count(
    git: &Git,
    root: &Path,
    cancel: &CancellationToken,
) -> Result<Option<(u64, u64)>, GitCommandError> {
    // Let Git resolve nested attributes against the index. Only stat the matching paths,
    // including on machines without git-lfs. A deleted or edited file isn't a pointer.
    let files = Call::new(
        READ,
        root,
        [
            "ls-files",
            "-z",
            "--cached",
            "--deduplicate",
            "--",
            ":(top,attr:filter=lfs)",
        ],
    )
    .env("GIT_NO_LAZY_FETCH", "1")
    .max_output(16 * 1024 * 1024)
    .run(git, cancel)
    .await?;
    let failed = || {
        GitCommandError::new(
            READ,
            root,
            "Could not read the Git LFS pointers in this checkout.",
        )
    };
    if files.stdout_invalid_utf8 {
        return Err(failed());
    }
    if files.stdout.is_empty() {
        return Ok(None);
    }
    let directory = root.to_owned();
    let stop = cancel.clone();
    let counts = tokio::task::spawn_blocking(move || {
        let (mut count, mut bytes) = (0_u64, 0_u64);
        for name in files.stdout.split_terminator('\0') {
            if stop.is_cancelled() {
                return None;
            }
            match working_pointer(&directory, name) {
                Ok(Some(size)) => {
                    count += 1;
                    bytes = bytes.checked_add(size)?;
                }
                Ok(None) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(_) => return None,
            }
        }
        Some((count, bytes))
    })
    .await
    .map_err(|_| failed())?;
    counts.map(Some).ok_or_else(failed)
}

/// Inspect only local files and settings, even when the checkout tracks a different remote.
///
/// # Errors
/// If Git cannot list the checkout or the effective LFS destination is ambiguous.
pub async fn status(
    git: &Git,
    cwd: &Path,
    cancel: &CancellationToken,
) -> Result<Status, GitCommandError> {
    let plan = Plan::read(git, cwd, Check::Files, cancel).await?;
    let (installed, files) = tokio::try_join!(
        installed(git, &plan.root, cancel),
        count(git, &plan.root, cancel),
    )?;
    Ok(summary(plan, installed, files))
}

/// Read remote choices and local LFS details together. A checkout without LFS
/// doesn't need to start git-lfs just to find out whether it is installed.
///
/// # Errors
/// If Git cannot list the remotes. LFS failures are reported alongside them.
pub async fn for_panel(
    git: &Git,
    cwd: &Path,
    cancel: &CancellationToken,
) -> Result<Panel, GitCommandError> {
    let (homes, plan) = Plan::for_panel(git, cwd, cancel).await?;
    let mut git_push_remote = None;
    let large_files = async {
        let mut plan = plan?;
        let files = count(git, &plan.root, cancel).await?;
        git_push_remote = plan.git_push_remote.take();
        if files.is_none() && plan.download.is_none() && plan.upload.is_none() {
            return Ok(None);
        }
        let installed = installed(git, &plan.root, cancel).await?;
        Ok(Some(summary(plan, installed, files)))
    }
    .await;
    Ok(Panel {
        homes,
        git_push_remote,
        large_files,
    })
}

/// Only resolve the endpoint. Reviewing a push does not need to count pointers.
///
/// # Errors
/// If the effective upload address cannot be verified.
pub async fn upload_endpoint(
    git: &Git,
    cwd: &Path,
    cancel: &CancellationToken,
) -> Result<Option<Endpoint>, GitCommandError> {
    Ok(Plan::read(git, cwd, Check::Push(None), cancel)
        .await?
        .upload
        .map(|t| t.endpoint))
}

async fn installed(
    git: &Git,
    root: &Path,
    cancel: &CancellationToken,
) -> Result<bool, GitCommandError> {
    let version = Call::new(READ, root, ["lfs", "version"])
        .env("GIT_NO_LAZY_FETCH", "1")
        .allow_failure()
        .run(git, cancel)
        .await?;
    Ok(version.exit_code == 0)
}

fn summary(plan: Plan, installed: bool, files: Option<(u64, u64)>) -> Status {
    let (missing_files, missing_bytes) = files.unwrap_or_default();
    Status {
        installed,
        missing_files,
        missing_bytes,
        download: plan.download.map(|target| target.endpoint),
        upload: plan.upload.map(|target| target.endpoint),
    }
}

fn confirmation_error(cwd: &Path) -> GitCommandError {
    GitCommandError {
        reason: Some(GitFailureReason::LfsConfirmationRequired),
        ..GitCommandError::new(
            READ,
            cwd,
            "Refresh the Git panel and confirm the Git LFS address before continuing.",
        )
    }
}

/// Download and check out only the current ref, preserving local modifications.
///
/// # Errors
/// If no primary exists, confirmation is missing or stale, or Git LFS cannot finish.
pub async fn download(
    git: &Git,
    cwd: &Path,
    confirmed: Option<&str>,
    cancel: &CancellationToken,
) -> Result<Status, GitCommandError> {
    let plan = Plan::read(git, cwd, Check::Files, cancel).await?;
    let primary = plan.primary.as_deref().ok_or_else(|| {
        GitCommandError::new(
            DOWNLOAD,
            cwd,
            "Choose a primary remote before downloading large files.",
        )
    })?;
    let env = plan.environment(git, false, confirmed)?;
    // Pull fetches and checks out the current ref in one pass. Its own network
    // timeouts apply, and cancellation still stops a long transfer.
    let out = Call::new(DOWNLOAD, &plan.root, ["lfs", "pull", "--", primary])
        .envs(&env)
        .env("GIT_TERMINAL_PROMPT", "0")
        .timeout(Duration::MAX)
        .allow_failure()
        .run(git, cancel)
        .await?;
    if out.exit_code != 0 {
        return Err(GitCommandError::new(
            DOWNLOAD,
            cwd,
            "Could not download large files. Check that Git LFS is installed and that you have access to the selected Git LFS server.",
        ));
    }
    if out
        .stdout
        .contains("Skipping object checkout, Git LFS is not installed")
    {
        return Err(GitCommandError::new(
            DOWNLOAD,
            cwd,
            "Git LFS skipped checkout. Set up Git LFS in this clone, then download the large files again.",
        ));
    }
    status(git, cwd, cancel).await
}

/// Called immediately before every push, including pushes without a panel open.
pub(crate) async fn guard_push(
    git: &Git,
    cwd: &Path,
    remote: Option<&str>,
    confirmed: Option<&str>,
    cancel: &CancellationToken,
) -> Result<EnvChanges, GitCommandError> {
    Plan::read(git, cwd, Check::Push(remote), cancel)
        .await?
        .environment(git, true, confirmed)
}

// Only git-lfs's structured missing/corrupt record can supply a filename. Never send
// the hook's free-form text, which often includes credentials and signed URLs.
fn missing_name(line: &str) -> Option<&str> {
    let line = line.trim();
    let record = line
        .strip_prefix("(missing) ")
        .or_else(|| line.strip_prefix("(corrupt) "))?;
    let (name, oid) = record.strip_suffix(')')?.rsplit_once(" (")?;
    (oid.len() == 64
        && oid.bytes().all(|b| b.is_ascii_hexdigit())
        && !name.is_empty()
        && name.len() <= 240
        && !name.contains([':', '@', '?', '#', '=', '&'])
        && !name.contains(char::is_control))
    .then_some(name)
}

pub(crate) fn push_failure(stdout: &str, stderr: &str) -> Option<String> {
    // An ordinary hook can fail after git-lfs has printed successful transfer progress.
    // Git's final error can also contain a repository URL that happens to mention LFS.
    let mut text = String::new();
    for line in stdout.split(['\n', '\r']).chain(stderr.split(['\n', '\r'])) {
        if !line.starts_with("Uploading LFS objects:")
            && !line.starts_with("error: failed to push some refs to ")
        {
            text.push_str(line);
            text.push('\n');
        }
    }
    let lower = text.to_ascii_lowercase();
    let has = |markers: &[&str]| markers.iter().any(|marker| lower.contains(marker));
    let status = |code: &str| {
        lower
            .split(|ch: char| !ch.is_ascii_alphanumeric())
            .any(|part| part == code)
    };
    if !has(&[
        "git lfs",
        "git-lfs",
        "lfs:",
        "lfs objects",
        "/info/lfs",
        "/objects/batch",
        "batch response:",
        "batch request:",
    ]) {
        return None;
    }
    if let Some(name) = text.lines().find_map(missing_name) {
        return Some(format!(
            "Git LFS could not upload “{name}”. Restore the missing or corrupt large file locally and push again."
        ));
    }
    let detail = if has(&[
        "missing or corrupt local objects",
        "missing local object",
        "missing object",
        "object does not exist on disk",
        "no such file or directory",
    ]) {
        "Git LFS could not upload a missing or corrupt large file. Restore it locally and push again."
    } else if has(&[
        "quota",
        "storage limit",
        "bandwidth limit",
        "insufficient storage",
    ]) {
        "The Git LFS server has reached its quota. Free space or increase the quota before pushing large files."
    } else if has(&[
        "too large",
        "file size limit",
        "maximum file size",
        "exceeds the limit",
    ]) || status("413")
    {
        "A large file exceeds the Git LFS server’s size limit. Reduce the file size before pushing."
    } else if has(&[
        "authentication",
        "authorization",
        "unauthorized",
        "forbidden",
        "access denied",
        "permission denied",
    ]) || status("401")
        || status("403")
    {
        "The Git LFS server refused access to large files. Check your Git sign-in and write access before pushing."
    } else if has(&[
        "could not resolve",
        "no such host",
        "dial tcp",
        "connection refused",
        "connection reset",
        "network is unreachable",
        "timed out",
        "timeout",
        "failed to connect",
    ]) {
        "Could not reach the Git LFS server. Check your connection and the large-file address, then push again."
    } else {
        return None;
    };
    Some(detail.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_implicit_checkouts_skip_smudge() {
        for args in [
            "clone --progress -- origin project",
            "-c core.hooksPath=/dev/null checkout --track topic",
            "-c checkout.workers=4 worktree add -- directory topic",
            "submodule update --init --recursive",
            "sparse-checkout set --stdin",
            "read-tree -m -u old new",
            "pull --ff-only",
            "merge --ff-only",
            "reset --hard HEAD",
            "rebase main",
            "cherry-pick HEAD",
        ] {
            let command = GitCommand::new("test", ".").args(args.split_whitespace());
            assert!(implicit_checkout(&command), "{args}");
        }
        for args in [
            "lfs pull -- primary",
            "lfs checkout",
            "push -- origin main",
            "worktree list",
            "status --porcelain",
            "fetch -- origin branch",
            "reset --quiet HEAD -- --hard",
            "read-tree --reset HEAD",
            "submodule foreach git status",
        ] {
            let command = GitCommand::new("test", ".").args(args.split_whitespace());
            assert!(!implicit_checkout(&command), "{args}");
        }
        let restore = GitCommand::new("GitVcsDriver.checkpoints.restoreCheckpoint", ".")
            .args(["restore", "--worktree"]);
        assert!(implicit_checkout(&restore));
    }

    #[test]
    fn lfs_diagnostics_are_actionable_and_do_not_repeat_credentials() {
        for (error, expected) in [
            ("batch response: Authorization error", "sign-in"),
            ("Git LFS upload failed: missing local object", "Restore"),
            ("batch request: HTTP 413", "size limit"),
            (
                "batch response: This repository is over its data quota",
                "quota",
            ),
            ("batch request: dial tcp: no such host", "connection"),
        ] {
            let stderr =
                format!("{error} https://user:secret@files.invalid/objects/batch?token=hidden");
            let message = push_failure("", &stderr).unwrap();
            assert!(message.contains(expected), "{message}");
            assert!(!message.contains("secret") && !message.contains("hidden"));
        }
        assert_eq!(push_failure("", "fatal: Authentication failed"), None);
        assert_eq!(
            push_failure(
                "Uploading LFS objects: 100%",
                "fatal: Authentication failed\nerror: failed to push some refs to 'https://example.invalid/git-lfs'"
            ),
            None
        );
        assert_eq!(
            push_failure("git-lfs version 3", "lint failed on 0413ab"),
            None
        );
    }

    #[test]
    fn only_a_structured_filename_is_disclosed() {
        let id = "a".repeat(64);
        assert_eq!(
            missing_name(&format!("  (missing) model a.bin ({id})")),
            Some("model a.bin")
        );
        assert!(missing_name(&format!("  (missing) https://secret@host/path ({id})")).is_none());
        assert!(missing_name("  (missing) some diagnostic").is_none());
    }
}
