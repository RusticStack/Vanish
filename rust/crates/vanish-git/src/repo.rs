//! What a directory is to git: its repository, remotes, ignored and listed files.

use std::collections::HashSet;
use std::path::Path;

use tokio_util::sync::CancellationToken;

use crate::error::VcsError;
use crate::git::{
    Git, GitCommand, WORKSPACE_HARDENED_CONFIG_ARGS, chomp, has_stderr_line, split_nul,
};
use crate::paths;

/// The operation of the error raised when Git cannot say whether a directory is a work tree.
pub const WORK_TREE_PROBE_OPERATION: &str = "GitVcsDriver.probeWorkTree";

const WORKSPACE_FILES_MAX_OUTPUT_BYTES: usize = 16 * 1024 * 1024;
const CHECK_IGNORE_MAX_STDIN_BYTES: usize = 256 * 1024;

/// A git work tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Repository {
    pub root_path: String,
    /// The common git directory, as Git spells it from the probed directory.
    pub metadata_path: Option<String>,
}

/// A configured remote.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Remote {
    pub name: String,
    pub url: String,
    pub push_url: Option<String>,
    pub is_primary: bool,
}

/// The files git knows about in a directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceFiles {
    pub paths: Vec<String>,
    pub truncated: bool,
}

/// The work tree `cwd` belongs to, or `None` outside one.
///
/// # Errors
/// If Git cannot say (a broken repository) or reports the directory as outside its work tree.
pub async fn detect_repository(
    git: &Git,
    cwd: &Path,
    cancel: &CancellationToken,
) -> Result<Option<Repository>, VcsError> {
    const OPERATION: &str = "GitVcsDriver.detectRepository";
    // One spawn answers all three; outside a work tree it exits non-zero or prints "false".
    let command = GitCommand::new(OPERATION, cwd)
        .args([
            "rev-parse",
            "--is-inside-work-tree",
            "--show-toplevel",
            "--git-common-dir",
        ])
        .env("LC_ALL", "C")
        .allow_failure()
        .max_output(16_384);
    let output = match git.run(command, cancel).await {
        Ok(output) => output,
        Err(VcsError::Spawn { source, .. }) if source.kind() == std::io::ErrorKind::NotFound => {
            return Ok(None);
        }
        Err(error) => return Err(error),
    };
    if output.exit_code != 0 {
        // A non-repository exits 128 like a broken one, so only Git's message (pinned to the C
        // locale) or a missing directory tells them apart. Git before 2.38 answers "false" for a
        // bare repository and then fails on --show-toplevel.
        if output.stdout.starts_with("false")
            || has_stderr_line(
                &output.stderr,
                &[
                    "fatal: not a git repository",
                    "fatal: cannot use bare repository",
                ],
            )
            || !tokio::fs::try_exists(cwd).await.unwrap_or(true)
        {
            return Ok(None);
        }
        let detail = output.stderr.trim();
        return Err(VcsError::exit(
            WORK_TREE_PROBE_OPERATION,
            "git rev-parse",
            cwd,
            output.exit_code,
            if detail.is_empty() {
                "git rev-parse failed"
            } else {
                detail
            },
        ));
    }

    let lines: Vec<&str> = chomp(&output.stdout).split('\n').collect();
    if lines.first().map(|line| line.trim()) != Some("true") {
        let command = GitCommand::new(OPERATION, cwd).args(["rev-parse", "--absolute-git-dir"]);
        let git_dir = git.run(command, cancel).await?;
        let metadata = paths::real_path(chomp(&git_dir.stdout)).await;
        if paths::is_within(&metadata, &paths::real_path(cwd).await) {
            return Ok(None);
        }
        return Err(VcsError::RepositoryDetection {
            operation: OPERATION,
            cwd: cwd.to_string_lossy().into_owned(),
            detail: "Git reports that this directory is outside its work tree. Check core.worktree and the GIT_WORK_TREE environment variable.".to_owned(),
        });
    }
    // A newline inside a path breaks the line framing; ask for each path on its own.
    if let &[_, root, common] = lines.as_slice() {
        return Ok(Some(Repository {
            root_path: root.to_owned(),
            metadata_path: (!common.is_empty()).then(|| common.to_owned()),
        }));
    }
    let root = GitCommand::new(OPERATION, cwd).args(["rev-parse", "--show-toplevel"]);
    let root = git.run(root, cancel).await?;
    let common = GitCommand::new(OPERATION, cwd).args(["rev-parse", "--git-common-dir"]);
    let common = match git.run(common, cancel).await {
        Ok(output) => Some(chomp(&output.stdout).to_owned()),
        Err(VcsError::Cancelled) => return Err(VcsError::Cancelled),
        Err(_) => None,
    };
    Ok(Some(Repository {
        root_path: chomp(&root.stdout).to_owned(),
        metadata_path: common.filter(|path| !path.is_empty()),
    }))
}

/// Tracked and unignored files, relative to `cwd`.
///
/// # Errors
/// If `git ls-files` fails.
pub async fn list_workspace_files(
    git: &Git,
    cwd: &Path,
    cancel: &CancellationToken,
) -> Result<WorkspaceFiles, VcsError> {
    const OPERATION: &str = "GitVcsDriver.listWorkspaceFiles";
    let command = GitCommand::new(OPERATION, cwd)
        .args(WORKSPACE_HARDENED_CONFIG_ARGS)
        .args([
            "ls-files",
            "--cached",
            "--others",
            "--exclude-standard",
            "-z",
        ])
        .allow_failure()
        .timeout(std::time::Duration::from_secs(20))
        .max_output(WORKSPACE_FILES_MAX_OUTPUT_BYTES)
        .mark_truncation();
    let output = git.run(command, cancel).await?;
    if output.exit_code != 0 {
        let detail = output.stderr.trim();
        return Err(VcsError::exit(
            OPERATION,
            "git ls-files",
            cwd,
            output.exit_code,
            if detail.is_empty() {
                "git ls-files failed"
            } else {
                detail
            },
        ));
    }
    Ok(WorkspaceFiles {
        paths: split_nul(&output.stdout, output.stdout_truncated)
            .into_iter()
            .map(str::to_owned)
            .collect(),
        truncated: output.stdout_truncated,
    })
}

/// The configured remotes that have a fetch URL.
///
/// # Errors
/// If `git remote -v` fails.
pub async fn list_remotes(
    git: &Git,
    cwd: &Path,
    cancel: &CancellationToken,
) -> Result<Vec<Remote>, VcsError> {
    const OPERATION: &str = "GitVcsDriver.listRemotes";
    let command = GitCommand::new(OPERATION, cwd)
        .args(["remote", "-v"])
        .allow_failure()
        .timeout(std::time::Duration::from_secs(5))
        .max_output(64 * 1024);
    let output = git.run(command, cancel).await?;
    if output.exit_code != 0 {
        let detail = output.stderr.trim();
        return Err(VcsError::exit(
            OPERATION,
            "git remote -v",
            cwd,
            output.exit_code,
            if detail.is_empty() {
                "git remote -v failed"
            } else {
                detail
            },
        ));
    }
    Ok(parse_remotes(&output.stdout))
}

/// Parses `git remote -v`, keeping the order remotes first appear in.
fn parse_remotes(output: &str) -> Vec<Remote> {
    let mut found: Vec<(&str, Option<&str>, Option<&str>)> = Vec::new();
    for line in output.lines() {
        // Git uses a tab before the URL and one space before the direction; both can occur in
        // URLs. Partial clones append the promisor filter, e.g. `(fetch) [blob:none]`.
        let Some((name, rest)) = line.split_once('\t') else {
            continue;
        };
        let mut rest = rest;
        if rest.ends_with(']')
            && let Some(open) = rest.rfind(" [")
        {
            rest = rest[..open].trim_end();
        }
        let (url, fetch) = if let Some(url) = rest.strip_suffix(" (fetch)") {
            (url, true)
        } else if let Some(url) = rest.strip_suffix(" (push)") {
            (url, false)
        } else {
            continue;
        };
        if name.is_empty() || url.is_empty() {
            continue;
        }
        let at = match found.iter().position(|(existing, ..)| *existing == name) {
            Some(at) => at,
            None => {
                found.push((name, None, None));
                found.len() - 1
            }
        };
        if fetch {
            found[at].1 = Some(url);
        } else {
            found[at].2 = Some(url);
        }
    }
    found
        .into_iter()
        .filter_map(|(name, url, push_url)| {
            Some(Remote {
                name: name.to_owned(),
                url: url?.to_owned(),
                push_url: push_url.map(str::to_owned),
                is_primary: name == "origin",
            })
        })
        .collect()
}

/// `relative_paths` without the ones git ignores.
///
/// # Errors
/// If `git check-ignore` fails.
pub async fn filter_ignored_paths(
    git: &Git,
    cwd: &Path,
    relative_paths: &[String],
    cancel: &CancellationToken,
) -> Result<Vec<String>, VcsError> {
    const OPERATION: &str = "GitVcsDriver.filterIgnoredPaths";
    if relative_paths.is_empty() {
        return Ok(Vec::new());
    }
    // ./ avoids leading : pathspec magic; check-ignore rejects --literal-pathspecs.
    let mut chunks: Vec<String> = Vec::new();
    let mut chunk = String::new();
    for path in relative_paths {
        let bytes = path.len() + 3;
        if !chunk.is_empty() && chunk.len() + bytes > CHECK_IGNORE_MAX_STDIN_BYTES {
            chunks.push(std::mem::take(&mut chunk));
        }
        chunk.push_str("./");
        chunk.push_str(path);
        chunk.push('\0');
        if chunk.len() >= CHECK_IGNORE_MAX_STDIN_BYTES {
            chunks.push(std::mem::take(&mut chunk));
        }
    }
    if !chunk.is_empty() {
        chunks.push(chunk);
    }

    let mut ignored = HashSet::new();
    for chunk in chunks {
        let command = GitCommand::new(OPERATION, cwd)
            .args(WORKSPACE_HARDENED_CONFIG_ARGS)
            .args(["check-ignore", "--no-index", "-z", "--stdin"])
            .stdin(chunk)
            .allow_failure()
            .timeout(std::time::Duration::from_secs(20))
            .max_output(WORKSPACE_FILES_MAX_OUTPUT_BYTES)
            .mark_truncation();
        let output = git.run(command, cancel).await?;
        if output.exit_code != 0 && output.exit_code != 1 {
            let detail = output.stderr.trim();
            return Err(VcsError::exit(
                OPERATION,
                "git check-ignore",
                cwd,
                output.exit_code,
                if detail.is_empty() {
                    "git check-ignore failed"
                } else {
                    detail
                },
            ));
        }
        for path in split_nul(&output.stdout, output.stdout_truncated) {
            if let Some(path) = path.strip_prefix("./") {
                ignored.insert(path.to_owned());
            }
        }
    }
    Ok(relative_paths
        .iter()
        .filter(|path| !ignored.contains(path.as_str()))
        .cloned()
        .collect())
}

/// `git init`.
///
/// # Errors
/// If git fails.
pub async fn init_repository(
    git: &Git,
    cwd: &Path,
    cancel: &CancellationToken,
) -> Result<(), VcsError> {
    let command = GitCommand::new("GitVcsDriver.initRepository", cwd)
        .arg("init")
        .timeout(std::time::Duration::from_secs(10))
        .max_output(64 * 1024);
    git.run(command, cancel).await?;
    Ok(())
}
