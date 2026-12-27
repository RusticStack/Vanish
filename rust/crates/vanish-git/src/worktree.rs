//! Creating, listing and removing worktrees. Removal deletes user files, so it mirrors Git's own
//! refusals first and then removes the folder whole or not at all.

use std::collections::HashMap;
use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, PoisonError};
use std::time::{Duration, SystemTime};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio_util::sync::CancellationToken;

use crate::branches::{BranchOperations, DeleteBranchInput, refuse_option_like};
use crate::driver::{
    Cmd, DriverError, GitDriver, Pattern, Result, blocking, canonical, classify_git_failure,
    failure_detail, is_match, path_exists, pattern, text, utf16_len,
};
use crate::error::{GitCommandError, OutputStream};
use crate::git::{GitOutput, chomp, split_nul};
use crate::included;
use crate::paths;
use crate::refs::repository_cwd;
use crate::vanish_project::{PROJECT_FILE_NAME, parse_project_file};

/// Git's own removal and the checks that mirror it share one bound.
const REMOVE_TIMEOUT: Duration = Duration::from_secs(5 * 60);
/// A refresh re-reads every checked-out file.
const INDEX_REFRESH_TIMEOUT: Duration = Duration::from_secs(5 * 60);
const LIST_MAX_OUTPUT_BYTES: usize = 16 * 1024 * 1024;
const INDEX_LIST_MAX_BYTES: usize = 64 * 1024 * 1024;
const STATUS_CHECK_MAX_BYTES: usize = 64 * 1024;
const PENDING_LINE_MAX_BYTES: usize = 64 * 1024;
/// UTF-8 bytes of the branch name kept in a generated folder name, leaving room on Windows.
const NAME_PREFIX_MAX_BYTES: usize = 23;
const LIST_CONCURRENCY: usize = 8;
const REMOVE_OPERATION: &str = "GitVcsDriver.removeWorktree";
const CREATE_OPERATION: &str = "GitVcsDriver.createWorktree";

/// How far a new worktree's submodules are checked out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SubmoduleMode {
    Recursive,
    TopLevel,
    None,
}

/// What turned submodules off.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum SubmodulesDisabledBy {
    #[serde(rename = "vanish.json")]
    ProjectFile,
    #[serde(rename = "settings")]
    Settings,
}

/// What a worktree creation is doing, in order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorktreeProgress {
    BranchCreated,
    Checkout {
        percent: u64,
        completed: u64,
        total: u64,
    },
    /// The worktree exists; from here on a cancel keeps it and its branch.
    Claimed(PathBuf),
    /// The ignored files that `.worktreeinclude` names.
    IncludedFiles {
        done: usize,
        total: usize,
    },
    SubmodulesDisabled(SubmodulesDisabledBy),
    SubmodulesStarted,
    SubmoduleLine(String),
    SubmodulesFinished {
        ok: bool,
        detail: Option<String>,
    },
}

pub type ProgressSink = dyn Fn(WorktreeProgress) + Send + Sync;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateWorktreeInput {
    pub cwd: PathBuf,
    pub ref_name: String,
    #[serde(default)]
    pub new_ref_name: Option<String>,
    #[serde(default)]
    pub base_ref_name: Option<String>,
    /// `None` picks a folder under the worktrees directory.
    pub path: Option<String>,
}

#[derive(Clone, Default)]
pub struct CreateWorktreeOptions {
    /// The server setting for where worktrees go; empty means the default.
    pub worktrees_directory: String,
    /// The environment's submodule setting, which wins over `vanish.json`.
    pub submodules: Option<SubmoduleMode>,
    /// Waits for the index to be rewritten instead of finishing that in the background.
    pub refresh_index_before_returning: bool,
    pub progress: Option<Arc<ProgressSink>>,
}

impl std::fmt::Debug for CreateWorktreeOptions {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CreateWorktreeOptions")
            .field("worktrees_directory", &self.worktrees_directory)
            .field("submodules", &self.submodules)
            .field(
                "refresh_index_before_returning",
                &self.refresh_index_before_returning,
            )
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Worktree {
    pub path: String,
    pub ref_name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CreateWorktreeResult {
    pub worktree: Worktree,
    /// Says which files that `.worktreeinclude` names are missing there, when some are.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub not_copied: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoveWorktreeInput {
    pub cwd: PathBuf,
    pub path: String,
    #[serde(default)]
    pub force: bool,
    /// Removes a worktree whose only changes are untracked files.
    #[serde(default)]
    pub allow_untracked: bool,
}

/// Which branch each worktree holds, and a value that changes when that does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct WorktreeBranches {
    pub(crate) paths: HashMap<String, PathBuf>,
    pub(crate) stamp: String,
}

/// A background refresh of one new worktree's index.
#[derive(Debug)]
pub(crate) struct IndexRefresh {
    cancel: CancellationToken,
    task: tokio::task::JoinHandle<()>,
}

pattern!(
    CHECKOUT_PROGRESS,
    r"Updating files:\s+([0-9]+)%\s+\(([0-9]+)/([0-9]+)\)"
);
pattern!(
    CREATION_LOCK_REASON,
    r"^vanish-create-[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$"
);

/// The folder new worktrees go in. `None` for a filesystem root or a setting that is not
/// absolute on this machine.
#[must_use]
pub fn resolve_worktrees_directory(
    setting: &str,
    default_dir: &Path,
    home: &Path,
) -> Option<PathBuf> {
    if setting.is_empty() {
        return Some(default_dir.to_path_buf());
    }
    let expanded = if setting == "~" {
        home.to_path_buf()
    } else if let Some(rest) = setting
        .strip_prefix("~/")
        .or_else(|| setting.strip_prefix("~\\"))
    {
        paths::join(home, rest)
    } else {
        PathBuf::from(setting)
    };
    if !expanded.has_root() {
        return None;
    }
    let resolved = paths::resolve(home, expanded);
    resolved.parent().is_some().then_some(resolved)
}

/// Removes `path` only while it is an empty directory; `false` when something is in it.
///
/// # Errors
/// If the directory cannot be removed for another reason.
pub fn remove_empty_directory(path: &Path) -> io::Result<bool> {
    match std::fs::remove_dir(path) {
        Ok(()) => Ok(true),
        Err(error) if error.kind() == io::ErrorKind::DirectoryNotEmpty => Ok(false),
        Err(error) => Err(error),
    }
}

/// The branch a detached worktree is rebasing or bisecting, which Git keeps in use.
pub(crate) fn read_operation_branch(worktree: &Path) -> Option<String> {
    let read = |file: PathBuf| {
        std::fs::read_to_string(file)
            .map(|content| content.trim().to_owned())
            .unwrap_or_default()
    };
    let dot_git = worktree.join(".git");
    let link = read(dot_git.clone());
    let git_dir = match link.strip_prefix("gitdir: ") {
        Some(target) => paths::resolve(worktree, target),
        None => dot_git,
    };
    for state in ["rebase-merge", "rebase-apply"] {
        let name = read(git_dir.join(state).join("head-name"));
        if let Some(branch) = name.strip_prefix("refs/heads/") {
            return Some(branch.to_owned());
        }
    }
    Some(read(git_dir.join("BISECT_START"))).filter(|branch| !branch.is_empty())
}

/// `(branch, path)` of the attached worktrees, and the paths of the detached ones.
fn parse_worktree_branches(listing: &str) -> (Vec<(&str, &str)>, Vec<&str>) {
    let mut attached = Vec::new();
    let mut detached = Vec::new();
    let (mut path, mut branch, mut is_detached, mut prunable) = (None, None, false, false);
    // The trailing empty field closes the last record.
    for field in listing.split('\0').chain([""]) {
        if field.is_empty() {
            if let Some(path) = path.filter(|_| !prunable) {
                if let Some(branch) = branch {
                    attached.push((branch, path));
                } else if is_detached {
                    detached.push(path);
                }
            }
            (path, branch, is_detached, prunable) = (None, None, false, false);
        } else if let Some(value) = field.strip_prefix("worktree ") {
            path = Some(value);
        } else if let Some(value) = field.strip_prefix("branch refs/heads/") {
            branch = Some(value);
        } else if field == "detached" {
            is_detached = true;
        } else if field == "prunable" || field.starts_with("prunable ") {
            prunable = true;
        }
    }
    (attached, detached)
}

fn occupancy(listing: &str, common_dir: &Path) -> WorktreeBranches {
    let (attached, detached) = parse_worktree_branches(listing);
    let busy = detached.into_iter().filter_map(|path| {
        read_operation_branch(Path::new(path)).map(|branch| (branch, path.to_owned()))
    });
    let attached = attached
        .into_iter()
        .map(|(branch, path)| (branch.to_owned(), path.to_owned()));
    let common_dir = paths::resolve(common_dir, common_dir);
    let existing: Vec<(String, PathBuf)> = attached
        .chain(busy)
        .map(|(branch, path)| {
            let path = paths::resolve(&common_dir, path);
            (branch, path)
        })
        // Without core.worktree, Git reports a separate git dir as the main checkout.
        .filter(|(_, path)| *path != common_dir && path.exists())
        .collect();
    let mut stamp: Vec<String> = existing
        .iter()
        .filter_map(|(branch, path)| serde_json::to_string(&(branch, text(path))).ok())
        .collect();
    stamp.sort();
    WorktreeBranches {
        stamp: stamp.join("\n"),
        paths: existing.into_iter().collect(),
    }
}

/// Splits streamed output into lines; Git redraws progress with a bare CR.
#[derive(Default)]
struct Lines(Vec<u8>);

impl Lines {
    fn push(&mut self, chunk: &[u8], emit: &mut dyn FnMut(&str)) {
        for piece in chunk.split_inclusive(|byte| matches!(byte, b'\r' | b'\n')) {
            match piece.split_last() {
                Some((b'\r' | b'\n', head)) => {
                    self.0.extend_from_slice(head);
                    self.finish(emit);
                }
                _ => self.0.extend_from_slice(piece),
            }
            // A line this long is no use to anyone.
            if self.0.len() > PENDING_LINE_MAX_BYTES {
                self.0.clear();
            }
        }
    }

    fn finish(&mut self, emit: &mut dyn FnMut(&str)) {
        if !self.0.is_empty() {
            emit(&String::from_utf8_lossy(&self.0));
            self.0.clear();
        }
    }
}

fn checkout_progress(line: &str) -> Option<WorktreeProgress> {
    let found = CHECKOUT_PROGRESS.as_ref()?.captures(line)?;
    let number = |at: usize| found[at].parse::<u64>().ok();
    Some(WorktreeProgress::Checkout {
        percent: number(1)?.min(100),
        completed: number(2)?,
        total: number(3)?,
    })
}

fn report(progress: Option<&Arc<ProgressSink>>, event: WorktreeProgress) {
    if let Some(progress) = progress {
        progress(event);
    }
}

/// The declared submodule paths that stay inside the repository, from
/// `submodule.<name>.path\n<path>` records.
fn declared_submodules(listing: &str) -> Vec<String> {
    split_nul(listing, false)
        .into_iter()
        .filter_map(|record| {
            let (_, declared) = record.split_once('\n')?;
            let mut segments = Vec::new();
            for segment in declared.split('/') {
                match segment {
                    "" | "." => {}
                    ".." => {
                        segments.pop()?;
                    }
                    segment => segments.push(segment),
                }
            }
            (!declared.starts_with('/') && !segments.is_empty()).then(|| segments.join("/"))
        })
        .collect()
}

impl GitDriver {
    /// Which branch every worktree of the repository holds; `None` when Git cannot list them.
    pub(crate) async fn worktree_branch_paths(
        &self,
        common_dir: &Path,
        cancel: &CancellationToken,
    ) -> Result<Option<WorktreeBranches>> {
        let cwd = repository_cwd(common_dir);
        let git_dir = [OsString::from("--git-dir"), common_dir.into()];
        let cmd = Cmd::new("GitVcsDriver.readWorktreeBranchPaths", cwd, git_dir)
            .max_output(LIST_MAX_OUTPUT_BYTES)
            .allow_failure();
        let output = self.worktree_list(cmd, cancel).await?;
        if output.exit_code != 0 {
            return Ok(None);
        }
        let common_dir = common_dir.to_path_buf();
        blocking(move || Some(occupancy(&output.stdout, &common_dir))).await
    }

    /// `worktree list --porcelain` with NUL-separated fields, also from Git before 2.36.
    async fn worktree_list(&self, mut cmd: Cmd, cancel: &CancellationToken) -> Result<GitOutput> {
        cmd.args
            .extend(["worktree", "list", "--porcelain"].map(OsString::from));
        let mut separated = cmd.clone().allow_failure();
        separated.args.push("-z".into());
        let output = self.exec(separated, cancel).await?;
        if output.exit_code == 0 {
            return Ok(output);
        }
        let mut output = self.exec(cmd, cancel).await?;
        output.stdout = output.stdout.replace('\n', "\0");
        Ok(output)
    }

    /// The worktrees of this repository that are what Git says they are, main one included.
    ///
    /// # Errors
    /// If git cannot list them.
    pub async fn list_worktree_paths(
        &self,
        cwd: &Path,
        include: Option<&(dyn Fn(&Path) -> bool + Send + Sync)>,
        cancel: &CancellationToken,
    ) -> Result<Vec<PathBuf>> {
        let cmd = Cmd::new("GitVcsDriver.listWorktreePaths", cwd, [] as [&str; 0])
            .max_output(LIST_MAX_OUTPUT_BYTES)
            .truncate();
        let listed = self.worktree_list(cmd, cancel).await?;
        if listed.stdout_truncated {
            return Ok(Vec::new());
        }
        let candidates: Vec<(PathBuf, bool)> = listed
            .stdout
            .split("\0\0")
            .enumerate()
            .filter_map(|(index, record)| {
                let mut fields = record.split('\0');
                let worktree = Path::new(fields.next()?.strip_prefix("worktree ")?);
                let skipped = fields.any(|field| {
                    field == "bare" || field == "prunable" || field.starts_with("prunable ")
                });
                (!skipped && worktree.is_absolute())
                    .then(|| (paths::resolve(worktree, worktree), index == 0))
            })
            .filter(|(worktree, _)| include.is_none_or(|include| include(worktree)))
            .collect();
        if candidates.is_empty() {
            return Ok(Vec::new());
        }
        let Some(common_dir) = self.read_common_dir(cwd, cancel).await? else {
            return Ok(Vec::new());
        };
        let mut checks = tokio::task::JoinSet::new();
        let mut valid = vec![false; candidates.len()];
        for (index, (worktree, main)) in candidates.iter().enumerate() {
            if checks.len() >= LIST_CONCURRENCY
                && let Some(Ok((index, ok))) = checks.join_next().await
            {
                valid[index] = ok;
            }
            let (driver, cancel) = (self.clone(), cancel.clone());
            let (worktree, common_dir, main) = (worktree.clone(), common_dir.clone(), *main);
            checks.spawn(async move {
                let ok = driver
                    .is_listed_worktree(&worktree, &common_dir, main, &cancel)
                    .await;
                (index, ok.unwrap_or(false))
            });
        }
        while let Some(checked) = checks.join_next().await {
            if let Ok((index, ok)) = checked {
                valid[index] = ok;
            }
        }
        if cancel.is_cancelled() {
            return Err(DriverError::Cancelled);
        }
        Ok(candidates
            .into_iter()
            .zip(valid)
            .filter_map(|((worktree, _), ok)| ok.then_some(worktree))
            .collect())
    }

    /// Locked registrations outlive their checkouts and Git can list a metadata directory as the
    /// main worktree, so the directory itself is probed.
    async fn is_listed_worktree(
        &self,
        worktree: &Path,
        common_dir: &Path,
        main: bool,
        cancel: &CancellationToken,
    ) -> Result<bool> {
        let Some(physical) = canonical(worktree).await else {
            return Ok(false);
        };
        let read = |flags: &'static [&'static str]| {
            let mut args = vec!["rev-parse", "--is-inside-git-dir", "--is-inside-work-tree"];
            args.extend(flags);
            let cmd = Cmd::new("GitVcsDriver.validateWorktreePath", &physical, args)
                .timeout(Duration::from_secs(5));
            async move {
                let output = self.exec(cmd, cancel).await?;
                let paths = output
                    .stdout
                    .strip_prefix("false\ntrue\n")
                    .and_then(|rest| rest.strip_suffix('\n'))
                    .filter(|_| !output.stdout_truncated);
                Ok::<_, DriverError>(paths.map(str::to_owned))
            }
        };
        const FLAGS: [&str; 3] = ["--show-toplevel", "--git-common-dir", "--absolute-git-dir"];
        let Some(layout) = read(&FLAGS).await? else {
            return Ok(false);
        };
        let mut found: Vec<String> = layout.split('\n').map(str::to_owned).collect();
        // Git separates paths with LF, which can also be part of a path. Separate reads must
        // account for the whole response before the field boundaries can be trusted.
        if found.len() > FLAGS.len() {
            found.clear();
            for flags in [
                &["--show-toplevel"] as &[_],
                &["--git-common-dir"],
                &["--absolute-git-dir"],
            ] {
                found.push(read(flags).await?.unwrap_or_default());
            }
        }
        let [root, common_output, git_dir] = found.as_slice() else {
            return Ok(false);
        };
        if common_output.is_empty()
            || !Path::new(root).is_absolute()
            || !Path::new(git_dir).is_absolute()
            || found.join("\n") != layout
        {
            return Ok(false);
        }
        let same = |left: &Path, right: &Path| crate::driver::same_path(left, right);
        if canonical(Path::new(root))
            .await
            .is_none_or(|root| !same(&root, &physical))
        {
            return Ok(false);
        }
        let candidate_common = self.resolve_git_dir_output(&physical, common_output).await;
        if !same(common_dir, &candidate_common) {
            return Ok(false);
        }
        let Some(admin) = canonical(Path::new(git_dir)).await else {
            return Ok(false);
        };
        if main {
            return Ok(same(common_dir, &admin));
        }
        // A linked entry must point back from its own admin directory.
        if admin
            .parent()
            .is_none_or(|parent| !same(&common_dir.join("worktrees"), parent))
        {
            return Ok(false);
        }
        let Ok(link) = tokio::fs::read_to_string(admin.join("gitdir")).await else {
            return Ok(false);
        };
        let link = chomp(&link);
        let registered = paths::resolve(&admin, link.strip_suffix('\r').unwrap_or(link));
        if registered.file_name().is_none_or(|name| name != ".git") {
            return Ok(false);
        }
        let Some(parent) = registered.parent() else {
            return Ok(false);
        };
        Ok(canonical(parent)
            .await
            .is_some_and(|root| same(&root, &physical)))
    }

    /// # Errors
    /// If git cannot prune.
    pub async fn prune_worktrees(&self, cwd: &Path, cancel: &CancellationToken) -> Result<()> {
        let result = self.prune(cwd, cancel).await;
        self.invalidate_after(cwd).await;
        result
    }

    async fn prune(&self, cwd: &Path, cancel: &CancellationToken) -> Result<()> {
        let cmd = Cmd::new("GitVcsDriver.pruneWorktrees", cwd, ["worktree", "prune"])
            .timeout(Duration::from_secs(15))
            .fallback("git worktree prune failed");
        self.exec(cmd, cancel).await.map(drop)
    }

    /// Adds a worktree on an existing branch, or on a new one started at `ref_name`.
    ///
    /// # Errors
    /// If Git refuses; a new branch is removed again unless the worktree was claimed. A failing
    /// hook keeps its worktree, as with plain Git.
    pub async fn create_worktree(
        &self,
        input: &CreateWorktreeInput,
        options: &CreateWorktreeOptions,
        cancel: &CancellationToken,
    ) -> Result<CreateWorktreeResult> {
        let result = self.create_unchecked(input, options, cancel).await;
        self.invalidate_after(&input.cwd).await;
        result
    }

    async fn generated_worktree_path(
        &self,
        cwd: &Path,
        target_branch: &str,
        setting: &str,
        cancel: &CancellationToken,
    ) -> Result<PathBuf> {
        let Some(parent) =
            resolve_worktrees_directory(setting, &self.paths.worktrees_dir, &self.paths.home_dir)
        else {
            let detail = format!(
                "The worktree location \"{setting}\" must be an absolute folder on this machine, not a drive root. Change it in Settings → Worktrees."
            );
            return Err(add_error(cwd, detail).into());
        };
        let common_dir = self.common_dir(cwd, cancel).await?;
        let identity = format!("{}\0{target_branch}", text(&common_dir));
        let hash: String = Sha256::digest(identity.as_bytes())
            .iter()
            .take(8)
            .map(|byte| format!("{byte:02x}"))
            .collect();
        let mut prefix = String::new();
        for c in target_branch.chars() {
            if prefix.len() + c.len_utf8() > NAME_PREFIX_MAX_BYTES {
                break;
            }
            prefix.push(if c == '/' { '-' } else { c });
        }
        // Resolve sub/.. before taking the basename.
        let mut path = parent;
        if let Some(name) = paths::resolve(cwd, cwd).file_name() {
            path.push(name);
        }
        path.push(format!("{prefix}-{hash}"));
        Ok(path)
    }

    /// The sparse-checkout patterns `vanish.json` asks for, read from the ref being checked out: a
    /// new worktree has no files yet.
    async fn sparse_patterns(
        &self,
        cwd: &Path,
        ref_name: &str,
        cancel: &CancellationToken,
    ) -> Result<Option<String>> {
        // `git show` does not read a lone - as the previous checkout either.
        let revision = if ref_name == "-" { "@{-1}" } else { ref_name };
        let show = Cmd::new(
            "GitVcsDriver.createWorktree.readProjectFile",
            cwd,
            ["show", &format!("{revision}:{PROJECT_FILE_NAME}")],
        )
        .allow_failure();
        let shown = self.exec(show, cancel).await?;
        if shown.exit_code != 0 {
            return Ok(None);
        }
        let Some(file) = parse_project_file(&shown.stdout) else {
            tracing::warn!("vanish.json is invalid; checking out the full worktree");
            return Ok(None);
        };
        let Some(named) = file.sparse_patterns_path else {
            return Ok(None);
        };
        // Git reads <ref>:./path from the working directory, so keep it repository-relative.
        let mut relative = named.as_str();
        while let Some(rest) = relative.strip_prefix("./") {
            relative = rest;
        }
        if !relative.split('/').any(|segment| segment == "..") {
            let blob = Cmd::new(
                "GitVcsDriver.createWorktree.readSparsePatterns",
                cwd,
                ["cat-file", "blob", &format!("{revision}:{relative}")],
            )
            .allow_failure();
            let blob = self.exec(blob, cancel).await?;
            if blob.exit_code == 0 {
                return Ok(Some(blob.stdout));
            }
        }
        let detail = format!(
            "vanish.json names the sparse-checkout pattern file \"{named}\", which is not a file in {ref_name}."
        );
        Err(add_error(cwd, detail).into())
    }

    /// Runs a checkout without a deadline, reporting its progress.
    async fn checkout(
        &self,
        cmd: Cmd,
        progress: Option<&Arc<ProgressSink>>,
        cancel: &CancellationToken,
    ) -> Result<()> {
        // Large checkouts and post-checkout hooks can run for many minutes, and hooks and filter
        // drivers may print without bound; only progress lines are read.
        let cmd = cmd.no_timeout().truncate();
        let Some(progress) = progress else {
            return self.exec(cmd, cancel).await.map(drop);
        };
        // Git prints progress to a pipe only once this delay has passed.
        let cmd = cmd.env("GIT_PROGRESS_DELAY", "0");
        let mut lines = Lines::default();
        let mut emit = |line: &str| {
            if let Some(event) = checkout_progress(line) {
                progress(event);
            }
        };
        let mut sink = |stream: OutputStream, chunk: &[u8]| {
            if stream == OutputStream::Stderr {
                lines.push(chunk, &mut emit);
            }
        };
        let result = self.exec_streaming(&cmd, Some(&mut sink), cancel).await;
        lines.finish(&mut emit);
        result.map(drop)
    }

    async fn create_unchecked(
        &self,
        input: &CreateWorktreeInput,
        options: &CreateWorktreeOptions,
        cancel: &CancellationToken,
    ) -> Result<CreateWorktreeResult> {
        let cwd = input.cwd.as_path();
        refuse_option_like(CREATE_OPERATION, cwd, &input.ref_name)?;
        if let Some(new) = &input.new_ref_name {
            refuse_option_like(CREATE_OPERATION, cwd, new)?;
        }
        // Git reports the prefix from its physical cwd, so aliases and 8.3 names need no care.
        let prefix = Cmd::new(
            "GitVcsDriver.createWorktree.checkRoot",
            cwd,
            ["rev-parse", "--show-prefix"],
        );
        let is_root = self.stdout(prefix, cancel).await?.trim().is_empty();
        // A tracked subfolder is a monorepo package; an untracked one only sits inside.
        if !is_root {
            let tracked = Cmd::new(
                "GitVcsDriver.createWorktree.checkTracked",
                cwd,
                ["rev-parse", "--verify", "--quiet", "HEAD:./"],
            );
            if !self.succeeds(tracked, cancel).await? {
                let root = self
                    .worktree_root(cwd, cancel)
                    .await?
                    .map_or_else(|| "an ancestor folder".to_owned(), |root| text(&root));
                let cwd_text = text(cwd);
                let detail = format!(
                    "Cannot create a worktree from \"{cwd_text}\" because it is not tracked by the Git repository at \"{root}\" that contains it. Add the repository root as a project to create a worktree of that repository, or run git init in the project folder to give it its own repository."
                );
                return Err(add_error(cwd, detail).into());
            }
        }
        let target_branch = input.new_ref_name.as_ref().unwrap_or(&input.ref_name);
        let requested = match &input.path {
            Some(path) => PathBuf::from(path),
            None => {
                self.generated_worktree_path(
                    cwd,
                    target_branch,
                    &options.worktrees_directory,
                    cancel,
                )
                .await?
            }
        };
        // Read before the branch exists, so a missing pattern file leaves nothing behind.
        let patterns = self.sparse_patterns(cwd, &input.ref_name, cancel).await?;
        // Older Git still creates worktrees, but cannot prove ownership after a cancel.
        let lock_reason = match &input.new_ref_name {
            Some(_) => {
                let help = Cmd::new(
                    "GitVcsDriver.createWorktree.capabilities",
                    cwd,
                    ["worktree", "add", "-h"],
                )
                .allow_failure();
                let help = self.exec(help, cancel).await?;
                (help.stdout.contains("--reason") || help.stderr.contains("--reason"))
                    .then(|| format!("vanish-create-{}", uuid::Uuid::new_v4()))
            }
            None => None,
        };
        let workers = self
            .read_config_value(cwd, "checkout.workers", cancel)
            .await?
            .unwrap_or_else(|| "0".to_owned());
        let workers = format!("checkout.workers={workers}");
        let base = match (&input.new_ref_name, &input.base_ref_name) {
            (Some(_), Some(base)) if !base.is_empty() => {
                self.resolve_branch_base(cwd, base, cancel).await?
            }
            _ => None,
        };

        let creation_key = format!(
            "{}\0{target_branch}",
            text(&self.common_dir(cwd, cancel).await?)
        );
        let creating = self
            .shared
            .creation_locks
            .lock(creation_key, cancel)
            .await?;
        let mut created_branch = false;
        let mut claimed = false;
        let result = async {
            if let Some(new) = &input.new_ref_name {
                let operations = BranchOperations {
                    create: "GitVcsDriver.createWorktree.createBranch",
                    resolve: "GitVcsDriver.createWorktree.createBranch.resolveStartPoint",
                    track: "GitVcsDriver.createWorktree.createBranch.track",
                };
                // Not cancellable, so the cleanup below knows whether this call made it.
                self.create_branch_at(
                    &operations,
                    cwd,
                    new,
                    &input.ref_name,
                    "git branch failed",
                    &CancellationToken::new(),
                )
                .await?;
                created_branch = true;
                report(options.progress.as_ref(), WorktreeProgress::BranchCreated);
                if cancel.is_cancelled() {
                    return Err(DriverError::Cancelled);
                }
            }
            // Later steps run git inside the worktree, so resolve a relative path the way
            // `worktree add` does.
            let mut path = paths::resolve(cwd, &requested);
            if input.path.is_none() {
                // The name is stable per branch, so a folder left by an earlier worktree must
                // not block it.
                let base_path = path.clone().into_os_string();
                let mut suffix = 2_u64;
                while path_exists(&path).await {
                    let mut next = base_path.clone();
                    next.push(format!("-{suffix}"));
                    path = PathBuf::from(next);
                    suffix += 1;
                }
            }
            self.add_worktree(
                input,
                &path,
                &workers,
                patterns.as_deref(),
                lock_reason.as_deref(),
                options.progress.as_ref(),
                cancel,
            )
            .await?;
            if cancel.is_cancelled() {
                return Err(DriverError::Cancelled);
            }
            report(
                options.progress.as_ref(),
                WorktreeProgress::Claimed(path.clone()),
            );
            claimed = true;
            Ok(path)
        }
        .await;

        // The cleanup runs whether or not the caller is still waiting.
        let cleanup = CancellationToken::new();
        if let (Err(error), Some(new), true, false) =
            (&result, &input.new_ref_name, created_branch, claimed)
        {
            // A failed hook keeps its worktree, as Git does; only a cancel abandons it.
            let cancelled = matches!(error, DriverError::Cancelled);
            let removed = match &lock_reason {
                Some(reason) if cancelled => {
                    self.release_registration(cwd, reason, Release::Remove, &cleanup)
                        .await
                }
                _ => Ok(()),
            };
            let deleted = match removed {
                Ok(()) => {
                    let delete = DeleteBranchInput {
                        cwd: cwd.to_path_buf(),
                        ref_name: new.clone(),
                        force: true,
                    };
                    self.delete_local_branch(&delete, &cleanup).await
                }
                Err(error) => Err(error),
            };
            if let Err(error) = deleted {
                tracing::warn!(%error, "could not clean up a failed worktree or its branch");
            }
        }
        if let Some(reason) = &lock_reason
            && let Err(error) = self
                .release_registration(cwd, reason, Release::Unlock, &cleanup)
                .await
        {
            tracing::warn!(%error, "could not unlock a created worktree");
        }
        drop(creating);
        let path = result?;

        let source = if is_root {
            Some(cwd.to_path_buf())
        } else {
            self.worktree_root(cwd, cancel).await?
        };
        let mut not_copied = None;
        if let Some(source) = source {
            let sink = options.progress.clone();
            let progress = move |done, total| {
                report(
                    sink.as_ref(),
                    WorktreeProgress::IncludedFiles { done, total },
                );
            };
            not_copied = included::copy(self.git(), &source, &path, progress, cancel).await;
        }
        if cancel.is_cancelled() {
            return Err(DriverError::Cancelled);
        }

        self.update_worktree_submodules(
            &path,
            options.submodules,
            options.progress.as_ref(),
            cancel,
        )
        .await?;
        // Before the worktree is returned: a refresh holds index.lock, so running it in the
        // background would race the setup script's and the agent's own git commands.
        match self
            .refresh_new_index(&path, options.refresh_index_before_returning, cancel)
            .await
        {
            Err(DriverError::Cancelled) => return Err(DriverError::Cancelled),
            Err(error) => tracing::warn!(
                %error,
                "worktree index refresh failed; Git re-reads its files until the index is rewritten"
            ),
            Ok(()) => {}
        }
        if let (Some(new), Some(base)) = (&input.new_ref_name, &base) {
            let key = format!("branch.{new}.vanish-merge-base");
            let mut written = self
                .write_config_value(cwd, &key, &base.branch_name, cancel)
                .await;
            // The base key names a branch on the host; this one keeps the remote it came from.
            if written.is_ok() && base.base_ref.starts_with("refs/remotes/") {
                let key = format!("branch.{new}.vanish-merge-base-ref");
                written = self
                    .write_config_value(cwd, &key, &base.base_ref, cancel)
                    .await;
            }
            match written {
                Err(DriverError::Cancelled) => return Err(DriverError::Cancelled),
                Err(error) => tracing::warn!(
                    %error,
                    "worktree base-ref configuration failed; using base-branch fallback"
                ),
                Ok(()) => {}
            }
        }
        Ok(CreateWorktreeResult {
            worktree: Worktree {
                path: text(&path),
                ref_name: target_branch.clone(),
            },
            not_copied,
        })
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "the one call site passes what it has already worked out"
    )]
    async fn add_worktree(
        &self,
        input: &CreateWorktreeInput,
        path: &Path,
        workers: &str,
        patterns: Option<&str>,
        lock_reason: Option<&str>,
        progress: Option<&Arc<ProgressSink>>,
        cancel: &CancellationToken,
    ) -> Result<()> {
        let cwd = input.cwd.as_path();
        let checkout_ref = input.new_ref_name.as_ref().unwrap_or(&input.ref_name);
        let mut args: Vec<OsString> = ["-c", workers, "worktree", "add"].map(Into::into).to_vec();
        if patterns.is_some() {
            args.push("--no-checkout".into());
        }
        if let Some(reason) = lock_reason {
            args.extend(["--lock", "--reason", reason].map(OsString::from));
        }
        args.extend(["--".into(), path.into(), checkout_ref.into()]);
        let add = Cmd::new(CREATE_OPERATION, cwd, args)
            .fallback("git worktree add failed")
            .retries_unfinished_worktree();
        let reported = progress.filter(|_| patterns.is_none());
        self.checkout(add, reported, cancel).await?;
        let Some(patterns) = patterns else {
            return Ok(());
        };
        let sparse = async {
            // The first sparse-checkout in a repository enables extensions.worktreeConfig.
            let set = Cmd::new(
                "GitVcsDriver.createWorktree.sparseCheckout",
                path,
                ["sparse-checkout", "set", "--no-cone", "--stdin"],
            )
            .stdin(patterns)
            .writes_shared_config();
            self.exec(set, cancel).await?;
            let checkout = Cmd::new(
                "GitVcsDriver.createWorktree.checkout",
                path,
                ["-c", workers, "checkout"],
            )
            .fallback("git checkout failed");
            self.checkout(checkout, progress, cancel).await
        }
        .await;
        if sparse.is_err() {
            // A worktree without its files is no use.
            let cleanup = CancellationToken::new();
            let removed = match lock_reason {
                Some(reason) => {
                    self.release_registration(cwd, reason, Release::Remove, &cleanup)
                        .await
                }
                None => {
                    let remove = RemoveWorktreeInput {
                        cwd: cwd.to_path_buf(),
                        path: text(path),
                        force: true,
                        allow_untracked: false,
                    };
                    self.remove_unchecked(&remove, &cleanup).await
                }
            };
            if let Err(error) = removed {
                tracing::warn!(%error, "could not remove a worktree that has no files");
            }
        }
        sparse
    }

    /// Unlocks, and maybe removes, the worktree registered with this creation's lock reason,
    /// which Git writes before checkout or hooks can run.
    async fn release_registration(
        &self,
        cwd: &Path,
        reason: &str,
        release: Release,
        cancel: &CancellationToken,
    ) -> Result<()> {
        let Some(common_dir) = self.read_common_dir(cwd, cancel).await? else {
            return Ok(());
        };
        let registrations = common_dir.join("worktrees");
        let wanted = reason.to_owned();
        let found: Vec<PathBuf> = blocking(move || {
            let entries = std::fs::read_dir(registrations).into_iter().flatten();
            entries
                .flatten()
                .filter_map(|entry| {
                    let admin = entry.path();
                    let locked = std::fs::read_to_string(admin.join("locked")).ok()?;
                    let locked = chomp(&locked);
                    if locked.strip_suffix('\r').unwrap_or(locked) != wanted {
                        return None;
                    }
                    // gitdir is relative with worktree.useRelativePaths.
                    let link = std::fs::read_to_string(admin.join("gitdir")).ok()?;
                    let link = chomp(&link);
                    let link = link.strip_suffix('\r').unwrap_or(link);
                    paths::resolve(&admin, link).parent().map(Path::to_path_buf)
                })
                .collect()
        })
        .await?;
        for worktree in found {
            let args = [
                OsString::from("worktree"),
                "unlock".into(),
                "--".into(),
                worktree.clone().into(),
            ];
            self.exec(
                Cmd::new("GitVcsDriver.createWorktree.unlock", cwd, args),
                cancel,
            )
            .await?;
            if release == Release::Remove {
                let remove = RemoveWorktreeInput {
                    cwd: cwd.to_path_buf(),
                    path: text(&worktree),
                    force: true,
                    allow_untracked: false,
                };
                Box::pin(self.remove_unchecked(&remove, cancel)).await?;
            }
        }
        Ok(())
    }

    /// Whether HEAD has a `.gitmodules`; sparse patterns can leave it out of the working tree.
    pub(crate) async fn has_gitmodules(
        &self,
        repository: &Path,
        cancel: &CancellationToken,
    ) -> Result<bool> {
        let cmd = Cmd::new(
            "GitVcsDriver.findSubmodules",
            repository,
            ["ls-tree", "-z", "HEAD", "--", ":/.gitmodules"],
        );
        Ok(!self.stdout(cmd, cancel).await?.is_empty())
    }

    /// Fills the submodules `worktree add` leaves empty. A failure is reported through
    /// `progress` and logged, not returned: the worktree stays usable.
    ///
    /// # Errors
    /// Only when cancelled.
    pub async fn update_worktree_submodules(
        &self,
        worktree: &Path,
        setting: Option<SubmoduleMode>,
        progress: Option<&Arc<ProgressSink>>,
        cancel: &CancellationToken,
    ) -> Result<()> {
        let has_submodules = match self.has_gitmodules(worktree, cancel).await {
            Ok(has) => has,
            Err(DriverError::Cancelled) => return Err(DriverError::Cancelled),
            Err(_) => return Ok(()),
        };
        if !has_submodules {
            return Ok(());
        }
        let (mode, source) = match setting {
            Some(mode) => (mode, SubmodulesDisabledBy::Settings),
            None => match self.project_submodules(worktree, cancel).await? {
                Some(mode) => (mode, SubmodulesDisabledBy::ProjectFile),
                None => (SubmoduleMode::Recursive, SubmodulesDisabledBy::Settings),
            },
        };
        if mode == SubmoduleMode::None {
            report(progress, WorktreeProgress::SubmodulesDisabled(source));
            return Ok(());
        }
        report(progress, WorktreeProgress::SubmodulesStarted);
        let filled = async {
            // Registering URLs writes the shared config; the clones that follow do not.
            let init = Cmd::new(
                "GitVcsDriver.createWorktree.initSubmodules",
                worktree,
                ["submodule", "init"],
            )
            .writes_shared_config();
            self.exec(init, cancel).await?;
            self.check_out_unchecked_submodules(worktree, mode, progress, cancel)
                .await?;
            self.submodule_update(worktree, mode, &[], progress, cancel)
                .await
        }
        .await;
        let failure = match filled {
            Ok(()) => None,
            Err(DriverError::Cancelled) => return Err(DriverError::Cancelled),
            Err(error) => {
                tracing::warn!(%error, "submodule checkout failed; submodules may be incomplete");
                match self
                    .check_out_unchecked_submodules(worktree, mode, progress, cancel)
                    .await
                {
                    Ok(()) => {}
                    Err(DriverError::Cancelled) => return Err(DriverError::Cancelled),
                    Err(retry) => {
                        tracing::warn!(%retry, "could not check out the submodules that did clone");
                    }
                }
                Some(error.to_string())
            }
        };
        report(
            progress,
            WorktreeProgress::SubmodulesFinished {
                ok: failure.is_none(),
                detail: failure,
            },
        );
        Ok(())
    }

    async fn project_submodules(
        &self,
        worktree: &Path,
        cancel: &CancellationToken,
    ) -> Result<Option<SubmoduleMode>> {
        let show = Cmd::new(
            "GitVcsDriver.createWorktree.readProjectFile",
            worktree,
            ["show", &format!("HEAD:{PROJECT_FILE_NAME}")],
        )
        .allow_failure();
        match self.exec(show, cancel).await {
            Ok(shown) if shown.exit_code == 0 => match parse_project_file(&shown.stdout) {
                Some(file) => Ok(file.worktree_submodules),
                None => {
                    tracing::warn!("vanish.json is invalid; initializing submodules recursively");
                    Ok(None)
                }
            },
            Err(DriverError::Cancelled) => Err(DriverError::Cancelled),
            Ok(_) | Err(_) => Ok(None),
        }
    }

    async fn submodule_update(
        &self,
        repository: &Path,
        mode: SubmoduleMode,
        forced: &[String],
        progress: Option<&Arc<ProgressSink>>,
        cancel: &CancellationToken,
    ) -> Result<()> {
        let mut args = vec!["submodule", "update", "--init"];
        if mode == SubmoduleMode::Recursive {
            args.push("--recursive");
        }
        // Git reports transfer progress to a pipe only when forced.
        if progress.is_some() {
            args.push("--progress");
        }
        // A clone left by a failed update already has HEAD at the gitlink, so Git would skip it.
        // Literal, so `lib[1]` cannot also match `lib1` and discard its edits; --checkout, since
        // a configured merge or rebase would not fill an existing clone.
        let literal: Vec<String> = forced
            .iter()
            .map(|path| format!(":(literal){path}"))
            .collect();
        if !literal.is_empty() {
            args.extend(["--force", "--checkout", "--"]);
            args.extend(literal.iter().map(String::as_str));
        }
        // Cloning scales with the remote, so it runs until it ends or is cancelled.
        let cmd = Cmd::new(
            "GitVcsDriver.createWorktree.updateSubmodules",
            repository,
            args,
        )
        .no_timeout()
        .truncate();
        let Some(progress) = progress else {
            return self.exec(cmd, cancel).await.map(drop);
        };
        let cmd = cmd.env("LANGUAGE", "C");
        let (mut out, mut err) = (Lines::default(), Lines::default());
        let mut emit = |line: &str| progress(WorktreeProgress::SubmoduleLine(line.to_owned()));
        let mut sink = |stream: OutputStream, chunk: &[u8]| match stream {
            OutputStream::Stderr => err.push(chunk, &mut emit),
            _ => out.push(chunk, &mut emit),
        };
        let result = self.exec_streaming(&cmd, Some(&mut sink), cancel).await;
        out.finish(&mut emit);
        err.finish(&mut emit);
        result.map(drop)
    }

    /// Git clones a submodule before checking it out, and a failure in between leaves a clone
    /// whose HEAD matches the gitlink, so Git skips it unless forced. A clone with no index has
    /// no checkout whose edits could be lost.
    async fn check_out_unchecked_submodules(
        &self,
        repository: &Path,
        mode: SubmoduleMode,
        progress: Option<&Arc<ProgressSink>>,
        cancel: &CancellationToken,
    ) -> Result<()> {
        if !self.has_gitmodules(repository, cancel).await? {
            return Ok(());
        }
        let list = Cmd::new(
            "GitVcsDriver.createWorktree.listSubmodules",
            repository,
            [
                "config",
                "-z",
                "--blob",
                "HEAD:.gitmodules",
                "--get-regexp",
                r"^submodule\..*\.path$",
            ],
        )
        .allow_failure();
        let listed = self.exec(list.clone(), cancel).await?;
        // Exit 1 means no submodule declares a path.
        if !matches!(listed.exit_code, 0 | 1) {
            let reason = classify_git_failure(&listed.stderr);
            return Err(GitCommandError {
                reason,
                ..list.failed(&listed, failure_detail(reason))
            }
            .into());
        }
        let mut declared = if listed.exit_code == 0 {
            declared_submodules(&listed.stdout)
        } else {
            Vec::new()
        };
        if declared.is_empty() {
            return Ok(());
        }
        // .gitmodules only declares; a path that is no gitlink in HEAD would recurse into what
        // is already being checked.
        let mut args = vec!["--literal-pathspecs", "ls-tree", "-z", "HEAD", "--"];
        args.extend(declared.iter().map(String::as_str));
        let gitlinks = Cmd::new("GitVcsDriver.createWorktree.listGitlinks", repository, args);
        let gitlinks = self.stdout(gitlinks, cancel).await?;
        let gitlinks: Vec<&str> = split_nul(&gitlinks, false)
            .into_iter()
            .filter(|entry| entry.starts_with("160000 "))
            .filter_map(|entry| entry.split_once('\t').map(|(_, path)| path))
            .collect();
        declared.retain(|path| gitlinks.contains(&path.as_str()));
        let mut unchecked = Vec::new();
        let mut checked_out = Vec::new();
        for path in declared {
            let directory = paths::join(repository, &path);
            if !path_exists(&directory.join(".git")).await {
                continue;
            }
            let index = Cmd::new(
                "GitVcsDriver.createWorktree.findSubmoduleIndex",
                &directory,
                ["rev-parse", "--git-path", "index"],
            );
            let index = self.stdout(index, cancel).await?;
            if path_exists(&paths::resolve(&directory, index.trim())).await {
                checked_out.push(directory);
            } else {
                unchecked.push(path);
            }
        }
        if !unchecked.is_empty() {
            self.submodule_update(repository, mode, &unchecked, progress, cancel)
                .await?;
        }
        if mode == SubmoduleMode::Recursive {
            for directory in checked_out {
                Box::pin(self.check_out_unchecked_submodules(&directory, mode, progress, cancel))
                    .await?;
            }
        }
        Ok(())
    }

    async fn refresh_index(
        &self,
        worktree: &Path,
        index_file: Option<&Path>,
        cancel: &CancellationToken,
    ) -> Result<()> {
        // Older Git (such as 2.30) skips the write when racy entries merely check out clean.
        let mut cmd = Cmd::new(
            "GitVcsDriver.createWorktree.refreshIndex",
            worktree,
            ["update-index", "-q", "--refresh", "--force-write-index"],
        )
        .timeout(INDEX_REFRESH_TIMEOUT);
        if let Some(index) = index_file {
            cmd = cmd.env("GIT_INDEX_FILE", index);
        }
        self.exec(cmd, cancel).await.map(drop)
    }

    /// A checkout stamps most files in the second it writes the index, and Git re-reads every
    /// file stamped in that second or later on each status, diff and add. The server's own git
    /// calls never rewrite a worktree's index, so refresh it once.
    async fn refresh_new_index(
        &self,
        worktree: &Path,
        before_returning: bool,
        cancel: &CancellationToken,
    ) -> Result<()> {
        let index = Cmd::new(
            "GitVcsDriver.createWorktree.indexPath",
            worktree,
            ["rev-parse", "--git-path", "index"],
        );
        let index = paths::resolve(worktree, self.stdout(index, cancel).await?.trim());
        let checkout_second = modified_second(&index).await;
        self.refresh_index(worktree, None, cancel).await?;
        let (Some(checkout), Some(refreshed)) = (checkout_second, modified_second(&index).await)
        else {
            return Ok(());
        };
        if refreshed > checkout {
            return Ok(());
        }
        // The refresh finished within the checkout's second, so its index is just as racy. Wait
        // that second out and refresh again. Two seconds or more means this clock does not match
        // the file timestamps, as on a share stamped by another machine.
        let settled = SystemTime::UNIX_EPOCH + Duration::from_millis((checkout + 1) * 1000 + 50);
        let Ok(delay) = settled.duration_since(SystemTime::now()) else {
            return self.refresh_index(worktree, None, cancel).await;
        };
        if delay >= Duration::from_secs(2) {
            return Ok(());
        }
        if before_returning {
            tokio::select! {
                () = cancel.cancelled() => return Err(DriverError::Cancelled),
                () = tokio::time::sleep(delay) => {}
            }
            return self.refresh_index(worktree, None, cancel).await;
        }
        self.refresh_in_background(worktree.to_path_buf(), index, checkout, delay);
        Ok(())
    }

    /// Waiting would hold up the caller, and refreshing in place later would hold the index lock
    /// while its setup script and agent run Git. So a copy is refreshed and then swapped in.
    fn refresh_in_background(
        &self,
        worktree: PathBuf,
        index: PathBuf,
        checkout_second: u64,
        delay: Duration,
    ) {
        let cancel = CancellationToken::new();
        let driver = self.clone();
        let key = worktree.clone();
        let task = {
            let cancel = cancel.clone();
            tokio::spawn(async move {
                tokio::select! {
                    () = cancel.cancelled() => return,
                    () = tokio::time::sleep(delay) => {}
                }
                if let Err(error) = driver
                    .swap_in_refreshed_index(&worktree, &index, checkout_second, &cancel)
                    .await
                {
                    tracing::debug!(%error, "could not refresh a new worktree's index");
                }
            })
        };
        let mut refreshes = self
            .shared
            .index_refreshes
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        refreshes.retain(|_, refresh| !refresh.task.is_finished());
        if let Some(previous) = refreshes.insert(key, IndexRefresh { cancel, task }) {
            previous.cancel.cancel();
        }
    }

    async fn swap_in_refreshed_index(
        &self,
        worktree: &Path,
        index: &Path,
        checkout_second: u64,
        cancel: &CancellationToken,
    ) -> Result<()> {
        let sibling = |suffix: &str| {
            let mut name = index.as_os_str().to_owned();
            name.push(suffix);
            PathBuf::from(name)
        };
        let copy = sibling(".vanish-refresh");
        let lock = sibling(".lock");
        let swap_error = || GitCommandError {
            command: "swap refreshed index".to_owned(),
            ..GitCommandError::new(
                "GitVcsDriver.createWorktree.swapRefreshedIndex",
                worktree,
                "Failed to swap the refreshed worktree index.",
            )
        };
        let refreshed = async {
            let copied = {
                let (index, copy) = (index.to_path_buf(), copy.clone());
                blocking(move || copy_index(&index, &copy, checkout_second))
                    .await?
                    .map_err(|_| swap_error())?
            };
            self.refresh_index(worktree, Some(&copy), cancel).await?;
            let (index, copy) = (index.to_path_buf(), copy.clone());
            blocking(move || swap_index(&index, &copy, &lock, &copied))
                .await?
                .map_err(|_| DriverError::from(swap_error()))
        }
        .await;
        if let Err(error) = tokio::fs::remove_file(&copy).await
            && error.kind() != io::ErrorKind::NotFound
        {
            tracing::debug!(%error, "could not delete a copied index");
        }
        refreshed
    }

    /// Waits for the background index refreshes, for shutdown and tests.
    pub async fn finish_index_refreshes(&self) {
        let tasks: Vec<IndexRefresh> = self
            .shared
            .index_refreshes
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .drain()
            .map(|(_, refresh)| refresh)
            .collect();
        for refresh in tasks {
            // A task that panicked has nothing left to wait for.
            let _ = refresh.task.await;
        }
    }

    async fn stop_index_refresh(&self, worktree: &Path) {
        let refresh = self
            .shared
            .index_refreshes
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(worktree);
        if let Some(refresh) = refresh {
            refresh.cancel.cancel();
            let _ = refresh.task.await;
        }
    }

    /// Removes a worktree and its folder. Without `force`, local changes, untracked files and
    /// populated submodules keep it; a locked worktree always stays. Ignored files do not count.
    ///
    /// # Errors
    /// With Git's own wording when the worktree stays.
    pub async fn remove_worktree(
        &self,
        input: &RemoveWorktreeInput,
        cancel: &CancellationToken,
    ) -> Result<()> {
        let result = self.remove_unchecked(input, cancel).await;
        self.invalidate_after(&input.cwd).await;
        result
    }

    async fn remove_unchecked(
        &self,
        input: &RemoveWorktreeInput,
        cancel: &CancellationToken,
    ) -> Result<()> {
        let cwd = input.cwd.as_path();
        // Git also matches a worktree by its short name, which can name a different folder than
        // this path. Resolving it once keeps Git and the folder deletion on one directory.
        let target = paths::resolve(cwd, &input.path);
        self.stop_index_refresh(&target).await;
        let (cmd, output) = self.remove_linked_worktree(input, &target, cancel).await?;
        if output.exit_code == 0 {
            // Git for Windows reports success without removing junctions or their parents.
            if path_exists(&target).await {
                let path = target.clone();
                match blocking(move || remove_leftover_links(&path)).await? {
                    Ok(true) => {}
                    Ok(false) => {
                        tracing::warn!("kept files written after git removed the worktree");
                    }
                    Err(error) => tracing::warn!(%error, "failed to delete leftover links"),
                }
            }
            return Ok(());
        }
        // Threads share paths and outside Git can remove worktrees.
        let stderr = output.stderr.to_lowercase();
        if (stderr.contains("is not a working tree")
            || stderr.contains("cannot remove working tree"))
            && !path_exists(&target).await
        {
            return self.prune(cwd, cancel).await;
        }
        Err(GitCommandError {
            operation: REMOVE_OPERATION.to_owned(),
            cwd: text(cwd),
            exit_code: Some(output.exit_code),
            stdout_length: Some(utf16_len(&output.stdout)),
            stderr_length: Some(utf16_len(&output.stderr)),
            ..cmd.error("git worktree remove failed")
        }
        .into())
    }

    /// Git drops a worktree's metadata even when it fails to delete the folder partway, and Git
    /// for Windows before 2.54 also follows junctions. So mirror Git's checks, remove the folder
    /// whole or not at all without following links, and only then let Git drop the metadata.
    /// Returns the final git command and what it answered.
    async fn remove_linked_worktree(
        &self,
        input: &RemoveWorktreeInput,
        target: &Path,
        cancel: &CancellationToken,
    ) -> Result<(Cmd, GitOutput)> {
        // Deleting through a symlink would only unlink the alias and leave the checkout.
        let worktree = canonical(target)
            .await
            .unwrap_or_else(|| target.to_path_buf());
        let annexed = {
            let worktree = worktree.clone();
            blocking(move || annexed_admin_dir(&worktree)).await?
        };
        let git_file = worktree.join(".git");
        let Some(admin) = annexed else {
            return self.remove_checked(input, &worktree, cancel).await;
        };
        // git-annex keeps a symlink where Git wants a file. Swap it for the file Git wrote.
        let link = format!("gitdir: {}\n", text(&admin));
        let replaced = match tokio::fs::remove_file(&git_file).await {
            Ok(()) => tokio::fs::write(&git_file, &link).await,
            Err(error) => Err(error),
        };
        if replaced.is_err() {
            let message = format!("failed to replace '{}'", text(&git_file));
            return Err(refusal(&input.cwd, &message).into());
        }
        let result = self.remove_checked(input, &worktree, cancel).await;
        // A kept worktree's annexed files resolve only through the symlink.
        if path_exists(&worktree).await {
            let restored = blocking(move || {
                std::fs::remove_file(&git_file)?;
                symlink_dir(&admin, &git_file).or_else(|_| std::fs::write(&git_file, &link))
            })
            .await?;
            if let Err(error) = restored {
                tracing::warn!(%error, "could not restore a git-annex worktree link");
            }
        }
        result
    }

    async fn remove_checked(
        &self,
        input: &RemoveWorktreeInput,
        worktree: &Path,
        cancel: &CancellationToken,
    ) -> Result<(Cmd, GitOutput)> {
        let cwd = input.cwd.as_path();
        let git_file = worktree.join(".git");
        let linked = tokio::fs::metadata(&git_file)
            .await
            .is_ok_and(|metadata| metadata.is_file());
        let remove_args = |lead: Vec<OsString>| {
            let mut args = lead;
            args.extend(["worktree", "remove"].map(OsString::from));
            if input.force {
                args.push("--force".into());
            }
            args.extend(["--".into(), worktree.into()]);
            args
        };
        let run = |cwd: &Path, args: Vec<OsString>| {
            Cmd::new(REMOVE_OPERATION, cwd, args)
                .timeout(REMOVE_TIMEOUT)
                .truncate()
                .allow_failure()
        };
        if !linked {
            // Git's own check honors status.showUntrackedFiles=no and would delete them.
            let lead = ["-c", "status.showUntrackedFiles=normal"].map(OsString::from);
            let cmd = run(cwd, remove_args(lead.to_vec()));
            let output = self.exec(cmd.clone(), cancel).await?;
            return Ok((cmd, output));
        }

        let git = |cwd: &Path, args: &[&str]| {
            Cmd::new(REMOVE_OPERATION, cwd, args)
                .max_output(INDEX_LIST_MAX_BYTES)
                .timeout(REMOVE_TIMEOUT)
        };
        let refuse = |message: &str| DriverError::from(refusal(cwd, message));
        let shown = text(worktree);
        let not_a_worktree = || refuse(&format!("'{shown}' is not a working tree"));

        // A registered worktree of this repository: its `.git` names an admin directory under
        // the common `worktrees/`, whose `gitdir` points back.
        let admin = match self
            .stdout(git(worktree, &["rev-parse", "--absolute-git-dir"]), cancel)
            .await
        {
            Ok(output) => paths::resolve(worktree, chomp(&output)),
            Err(DriverError::Cancelled) => return Err(DriverError::Cancelled),
            Err(_) => return Err(not_a_worktree()),
        };
        // safe.bareRepository=explicit refuses to discover a bare repository from its own
        // folder, so the common directory comes from the worktree.
        let common = git(worktree, &["rev-parse", "--git-common-dir"]);
        let common = paths::resolve(worktree, chomp(&self.stdout(common, cancel).await?));
        if !same_entry(cwd, &common).await? {
            let theirs = git(cwd, &["rev-parse", "--git-common-dir"]);
            let theirs = paths::resolve(cwd, chomp(&self.stdout(theirs, cancel).await?));
            if !same_entry(&theirs, &common).await? {
                return Err(not_a_worktree());
            }
        }
        // Folders, not `.git` files: a hard-linked copy of the checkout shares its `.git` file.
        let backlink = tokio::fs::read_to_string(admin.join("gitdir"))
            .await
            .ok()
            .map(|link| paths::resolve(&admin, link.trim()))
            .filter(|link| link.file_name().is_some_and(|name| name == ".git"));
        let points_back = match backlink.as_deref().and_then(Path::parent) {
            Some(parent) => same_entry(parent, worktree).await?,
            None => false,
        };
        let registered = match admin.parent() {
            Some(parent) => same_entry(parent, &common.join("worktrees")).await?,
            None => false,
        };
        if !points_back || !registered {
            return Err(not_a_worktree());
        }
        // Git counts the file's existence as a lock. At most one --force is passed, which never
        // removes a locked worktree. Anything but a confirmed absence refuses.
        let lock_file = admin.join("locked");
        match tokio::fs::metadata(&lock_file).await {
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(_) => {
                return Err(refuse(&format!("cannot inspect the lock of '{shown}'")));
            }
            Ok(_) => {
                let reason = tokio::fs::read_to_string(&lock_file)
                    .await
                    .unwrap_or_default();
                return Err(refuse(&locked_message(reason.trim())));
            }
        }
        if !input.force {
            // Bound like Git's own check, so core.worktree cannot point it elsewhere.
            let bound = |args: &[&str]| {
                git(worktree, args)
                    .env("GIT_DIR", &git_file)
                    .env("GIT_WORK_TREE", worktree)
            };
            let submodules =
                || refuse("working trees containing submodules cannot be moved or removed");
            // An unreadable path counts as present, so a doubt refuses.
            let present =
                |path: PathBuf| async move { tokio::fs::try_exists(path).await.unwrap_or(true) };
            if present(admin.join("modules")).await {
                return Err(submodules());
            }
            let index = self
                .stdout(bound(&["ls-files", "--stage", "-z"]), cancel)
                .await?;
            for entry in index.split('\0') {
                if !entry.starts_with("160000 ") {
                    continue;
                }
                let submodule = entry.split_once('\t').map_or(entry, |(_, path)| path);
                if present(paths::join(worktree, submodule).join(".git")).await {
                    return Err(submodules());
                }
            }
            // Untracked files are left to the folder removal, so a refusal keeps them.
            let untracked = if input.allow_untracked {
                "--untracked-files=no"
            } else {
                "--untracked-files=normal"
            };
            let status = bound(&[
                "status",
                "--porcelain",
                untracked,
                "--ignore-submodules=none",
            ])
            .max_output(STATUS_CHECK_MAX_BYTES)
            .truncate();
            let status = self.exec(status, cancel).await?;
            if !status.stdout.is_empty() || status.stdout_truncated {
                return Err(refuse(&format!(
                    "'{shown}' contains modified or untracked files, use --force to delete it"
                )));
            }
        }
        if cancel.is_cancelled() {
            return Err(DriverError::Cancelled);
        }
        // On its own thread, so a caller that goes away cannot stop it halfway.
        let folder = worktree.to_path_buf();
        if let Err(error) = blocking(move || remove_worktree_contents(&folder)).await? {
            tracing::warn!(%error, "could not delete a worktree's folder");
            return Err(refuse(&format!("failed to delete '{shown}'")));
        }
        // The folder is gone, so Git only drops the metadata. The caller's cwd may have been
        // inside it; the common directory survives and is named explicitly.
        let mut git_dir = OsString::from("--git-dir=");
        git_dir.push(&common);
        let cmd = run(&common, remove_args(vec![git_dir]));
        let output = self.exec(cmd.clone(), &CancellationToken::new()).await?;
        Ok((cmd, output))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Release {
    Unlock,
    Remove,
}

fn add_error(cwd: &Path, detail: String) -> GitCommandError {
    GitCommandError {
        command: "git worktree add".to_owned(),
        ..GitCommandError::new(CREATE_OPERATION, cwd, detail)
    }
}

/// A refusal of Git's, worded the way it prints them.
fn refusal(cwd: &Path, message: &str) -> GitCommandError {
    GitCommandError {
        command: "git worktree remove".to_owned(),
        ..GitCommandError::new(REMOVE_OPERATION, cwd, format!("fatal: {message}"))
    }
}

/// Callers may show only the first line. The reason alone cannot prove a lock is stale.
fn locked_message(reason: &str) -> String {
    if is_match(&CREATION_LOCK_REASON as &Pattern, reason) {
        format!(
            "cannot remove a locked working tree ({reason}). If Vanish worktree creation was interrupted, confirm this is still your lock and that Git and all hooks have stopped. Save any local work, run 'git worktree unlock -- .' from the worktree root, then retry cleanup."
        )
    } else if reason.is_empty() {
        "cannot remove a locked working tree;\nuse 'remove -f -f' to override or unlock first"
            .to_owned()
    } else {
        format!(
            "cannot remove a locked working tree, lock reason: {reason}\nuse 'remove -f -f' to override or unlock first"
        )
    }
}

/// Whether two paths are one directory entry. Windows ignores case; elsewhere two repositories
/// can differ only in case, so the files themselves are compared.
async fn same_entry(left: &Path, right: &Path) -> Result<bool> {
    let (left, right) = (left.to_path_buf(), right.to_path_buf());
    blocking(move || {
        #[cfg(windows)]
        {
            let real = |path| dunce::canonicalize(path).map(|p| text(&p).to_lowercase());
            matches!((real(left), real(right)), (Ok(a), Ok(b)) if a == b)
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            let identity = |path| std::fs::metadata(path).map(|m| (m.dev(), m.ino()));
            matches!((identity(left), identity(right)), (Ok(a), Ok(b)) if a == b)
        }
    })
    .await
}

fn symlink_dir(target: &Path, link: &Path) -> io::Result<()> {
    #[cfg(windows)]
    {
        std::os::windows::fs::symlink_dir(target, link)
    }
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(target, link)
    }
}

/// git-annex replaces a linked worktree's `.git` file with a symlink to its admin directory, so
/// its symlinks into `.git/annex` resolve. That directory, when it points back here.
fn annexed_admin_dir(worktree: &Path) -> Option<PathBuf> {
    let link = std::fs::read_link(worktree.join(".git")).ok()?;
    let admin = paths::resolve(worktree, link);
    let backlink = std::fs::read_to_string(admin.join("gitdir")).ok()?;
    let back = paths::resolve(&admin, backlink.trim());
    let back = dunce::canonicalize(back.parent()?).ok()?;
    (back == dunce::canonicalize(worktree).ok()?).then_some(admin)
}

/// Removes a link itself, never what it points at.
fn remove_link(link: &Path) -> io::Result<()> {
    // Windows removes a link to a directory, junctions included, as a directory.
    std::fs::remove_file(link).or_else(|error| std::fs::remove_dir(link).map_err(|_| error))
}

/// Unlinks links under `target` without following them and removes the directories that leaves
/// empty. `false` when anything else remains.
fn remove_leftover_links(target: &Path) -> io::Result<bool> {
    if std::fs::read_link(target).is_ok() {
        remove_link(target)?;
        return Ok(true);
    }
    if !std::fs::metadata(target)?.is_dir() {
        return Ok(false);
    }
    let mut empty = true;
    for entry in std::fs::read_dir(target)? {
        let entry = entry?;
        if entry.file_type()?.is_file() || !remove_leftover_links(&entry.path())? {
            empty = false;
        }
    }
    // Only an empty directory goes, so files written since the listing stay.
    Ok(empty && remove_empty_directory(target)?)
}

/// Moves a tree file by file. Links move as links, so nothing outside is followed, and a source
/// directory goes only once empty.
fn move_tree(from: &Path, to: &Path, moved_links: &mut Vec<PathBuf>) -> io::Result<()> {
    let permissions = std::fs::metadata(from)?.permissions();
    // Moving back, a directory that was never removed is already there and keeps its mode.
    let created = match std::fs::create_dir(to) {
        Ok(()) => true,
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => false,
        Err(error) => return Err(error),
    };
    let mut entries = std::fs::read_dir(from)?.collect::<io::Result<Vec<_>>>()?;
    // .git moves last, so a worktree whose move was killed is still one.
    entries.sort_by_key(|entry| entry.file_name() == ".git");
    for entry in entries {
        let (source, target) = (entry.path(), to.join(entry.file_name()));
        let kind = entry.file_type()?;
        // False for symlinks and junctions.
        if kind.is_dir() {
            move_tree(&source, &target, moved_links)?;
        } else {
            std::fs::rename(&source, &target)?;
            if kind.is_symlink() {
                moved_links.push(target);
            }
        }
    }
    if created {
        std::fs::set_permissions(to, permissions)?;
    }
    std::fs::remove_dir(from)
}

/// Windows will not delete a read-only file through every filesystem.
fn clear_read_only(directory: &Path) {
    let Ok(entries) = std::fs::read_dir(directory) else {
        return;
    };
    for entry in entries.flatten() {
        let Ok(metadata) = entry.metadata() else {
            continue;
        };
        if metadata.is_symlink() {
            continue;
        }
        let mut permissions = metadata.permissions();
        if permissions.readonly() {
            #[expect(
                clippy::permissions_set_readonly_false,
                reason = "the file is about to be deleted"
            )]
            permissions.set_readonly(false);
            // The delete that follows reports what still fails.
            let _ = std::fs::set_permissions(entry.path(), permissions);
        }
        if metadata.is_dir() {
            clear_read_only(&entry.path());
        }
    }
}

/// Removes a worktree's folder, or leaves it as it was. Deleting in place cannot be undone when
/// it stops partway, so every file is first moved into a folder beside the worktree. A file that
/// cannot move, or a directory something keeps writing into, stops that and everything moves
/// back. Only a folder that is gone is deleted.
fn remove_worktree_contents(worktree: &Path) -> io::Result<()> {
    let (Some(parent), Some(name)) = (worktree.parent(), worktree.file_name()) else {
        return Err(io::Error::from(io::ErrorKind::InvalidInput));
    };
    let mut prefix = name.to_owned();
    prefix.push(".removing-");
    // Beside the worktree, so the moves stay on its filesystem.
    let aside = tempfile::Builder::new()
        .prefix(&prefix)
        .tempdir_in(parent)?
        .keep();
    let mut links = Vec::new();
    if let Err(cause) = move_tree(worktree, &aside, &mut links) {
        if let Err(restore) = move_tree(&aside, worktree, &mut Vec::new()) {
            return Err(io::Error::other(format!(
                "could not put back the files moved to '{}': {cause}; {restore}",
                text(&aside)
            )));
        }
        return Err(cause);
    }
    // A link into the worktree, such as a junction in .next, now points nowhere.
    for link in links {
        remove_link(&link)?;
    }
    for attempt in 0..3 {
        if std::fs::remove_dir_all(&aside).is_ok() {
            return Ok(());
        }
        clear_read_only(&aside);
        std::thread::sleep(Duration::from_millis(100 * attempt));
    }
    std::fs::remove_dir_all(&aside).map_err(|error| {
        io::Error::new(
            error.kind(),
            format!(
                "'{}' is still there after deleting it: {error}",
                text(&aside)
            ),
        )
    })
}

async fn modified_second(file: &Path) -> Option<u64> {
    let modified = tokio::fs::metadata(file).await.ok()?.modified().ok()?;
    let since = modified.duration_since(SystemTime::UNIX_EPOCH).ok()?;
    Some(since.as_secs())
}

/// Tells whether the index was rewritten.
#[derive(Debug, PartialEq, Eq)]
struct IndexStamp {
    size: u64,
    file: u64,
    modified: Option<SystemTime>,
}

fn index_stamp(index: &Path) -> io::Result<IndexStamp> {
    let metadata = std::fs::metadata(index)?;
    #[cfg(unix)]
    let file = std::os::unix::fs::MetadataExt::ino(&metadata);
    // Windows has no stable inode here; the modification time has 100ns resolution.
    #[cfg(windows)]
    let file = 0;
    Ok(IndexStamp {
        size: metadata.len(),
        file,
        modified: metadata.modified().ok(),
    })
}

/// Copies the index, keeping the checkout's timestamp so the refresh still re-reads the files
/// stamped in it.
fn copy_index(index: &Path, copy: &Path, checkout_second: u64) -> io::Result<IndexStamp> {
    let stamp = index_stamp(index)?;
    std::fs::copy(index, copy)?;
    let time = SystemTime::UNIX_EPOCH + Duration::from_secs(checkout_second);
    std::fs::File::options().write(true).open(copy)?.set_times(
        std::fs::FileTimes::new()
            .set_accessed(time)
            .set_modified(time),
    )?;
    Ok(stamp)
}

/// Takes index.lock with a hard link, which fails when Git holds it, and renames it over the
/// index only if that is still the one that was copied. Synchronous, so the lock is held briefly.
fn swap_index(index: &Path, copy: &Path, lock: &Path, copied: &IndexStamp) -> io::Result<()> {
    std::fs::hard_link(copy, lock)?;
    let swapped = index_stamp(index).and_then(|now| {
        if now == *copied {
            std::fs::rename(lock, index)
        } else {
            std::fs::remove_file(lock)
        }
    });
    if swapped.is_err() {
        // The error being returned matters more than this one.
        let _ = std::fs::remove_file(lock);
    }
    swapped
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_progress_lines_across_chunks() {
        let mut lines = Lines::default();
        let mut seen = Vec::new();
        let mut emit = |line: &str| seen.push(line.to_owned());
        lines.push(b"Updating files:  5", &mut emit);
        lines.push(
            b"0% (1/2)\rUpdating files: 100% (2/2), done.\r\n\ntail",
            &mut emit,
        );
        lines.finish(&mut emit);
        assert_eq!(
            seen,
            [
                "Updating files:  50% (1/2)",
                "Updating files: 100% (2/2), done.",
                "tail"
            ]
        );
        assert_eq!(
            checkout_progress(&seen[0]),
            Some(WorktreeProgress::Checkout {
                percent: 50,
                completed: 1,
                total: 2
            })
        );
    }

    #[test]
    fn keeps_submodule_paths_inside_the_repository() {
        let listing = "submodule.a.path\nlib/./a\0submodule.b.path\n../out\0submodule.c.path\n/abs\0submodule.d.path\n.\0";
        assert_eq!(declared_submodules(listing), ["lib/a"]);
    }

    #[test]
    fn a_folder_that_cannot_move_stays_whole() {
        // Restores what it moved: the aside folder is gone and every file is back.
        let root = tempfile::tempdir().unwrap();
        let tree = root.path().join("tree");
        std::fs::create_dir_all(tree.join("sub")).unwrap();
        std::fs::write(tree.join("a"), "a").unwrap();
        std::fs::write(tree.join("sub/b"), "b").unwrap();
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            // No delete sharing, so the file cannot be renamed.
            let held = std::fs::OpenOptions::new()
                .read(true)
                .share_mode(1)
                .open(tree.join("sub/b"))
                .unwrap();
            assert!(remove_worktree_contents(&tree).is_err());
            drop(held);
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let locked = tree.join("sub");
            std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o500)).unwrap();
            // Root ignores the mode.
            let failed = remove_worktree_contents(&tree).is_err();
            if !failed {
                return;
            }
            std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o700)).unwrap();
        }
        assert_eq!(std::fs::read_to_string(tree.join("a")).unwrap(), "a");
        assert_eq!(std::fs::read_to_string(tree.join("sub/b")).unwrap(), "b");
        assert_eq!(std::fs::read_dir(root.path()).unwrap().count(), 1);

        remove_worktree_contents(&tree).unwrap();
        assert_eq!(std::fs::read_dir(root.path()).unwrap().count(), 0);
    }
}
