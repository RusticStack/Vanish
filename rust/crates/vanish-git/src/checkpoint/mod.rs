//! Checkpoints: snapshots of a working tree kept as commits under private refs.
//!
//! Capture writes through a scratch index into a private object store and never touches the user's
//! index; restore is the only operation that changes the working tree. Every multi-step operation
//! runs in its own task, so a caller that stops waiting cancels the running git and the cleanup
//! still happens.

mod capture;
mod diff;
mod index_cache;
mod index_file;
mod restore;

use std::collections::HashMap;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use tokio_util::sync::CancellationToken;

use crate::error::VcsError;
use crate::git::{Git, GitCommand, GitOutput, Lane, chomp, has_stderr_line};
use crate::paths;
use crate::repo;

pub use capture::{CaptureInput, PrepareObjects};
pub use diff::{
    AuthoredPathsInput, DiffFormat, DiffInput, FileSummary, is_git_import, parse_numstat,
};
pub use restore::RestoreInput;

use index_cache::IndexCache;

/// Where the server keeps its checkpoint refs.
pub const CHECKPOINT_REFS_PREFIX: &str = "refs/vanish/orchestration-v2/checkpoints";

/// The most a checkpoint diff returns.
pub const DIFF_MAX_OUTPUT_BYTES: usize = 10_000_000;

const WORKSPACE_FILES_MAX_OUTPUT_BYTES: usize = 16 * 1024 * 1024;
const HEAD_MOVES_SCAN_LIMIT: usize = 512;
const HEAD_MARK_TRAILER: &str = "Vanish-Head-Moved-At";
const DELETE_BATCH: usize = 4096;

/// Who the commits are by that this app makes itself.
pub(crate) const IDENTITY: [(&str, &str); 4] = [
    ("GIT_AUTHOR_NAME", "Vanish"),
    ("GIT_AUTHOR_EMAIL", "vanish@localhost"),
    ("GIT_COMMITTER_NAME", "Vanish"),
    ("GIT_COMMITTER_EMAIL", "vanish@localhost"),
];

/// Flush refs and objects before publication, so a crash cannot leave an empty ref. Git 2.36
/// ignores an unknown `batch` without resetting the method, hence the order.
const DURABLE_WRITE: &[&str] = if cfg!(windows) {
    &[
        "-c",
        "core.fsync=objects,reference",
        "-c",
        "core.fsyncMethod=fsync",
        "-c",
        "core.fsyncMethod=batch",
    ]
} else {
    &[
        "-c",
        "core.fsync=objects,reference",
        "-c",
        "core.fsyncMethod=fsync",
    ]
};

/// Checkpoints handle paths beyond Windows' limit even when the user's config does not.
const LONG_PATHS: &[&str] = if cfg!(windows) {
    &["-c", "core.longpaths=true"]
} else {
    &[]
};

/// Scratch split-index writes can expire shared index files the real index still uses, and
/// `ignorestat` would hide later edits from `add -A`.
const INDEX_CONFIG: [&str; 10] = [
    "-c",
    "core.fsmonitor=false",
    "-c",
    "sparse.expectFilesOutsideOfPatterns=false",
    "-c",
    "core.splitIndex=false",
    "-c",
    "splitIndex.sharedIndexExpire=never",
    "-c",
    "core.ignorestat=false",
];

/// A turn's range as its capture found it: commits, so a later capture cannot move them.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CheckpointRange {
    /// The previous checkpoint, or its turn start after a branch switch.
    pub from: String,
    /// The checkpoint just captured.
    pub to: String,
    /// `from`'s commit time, in epoch seconds.
    pub from_captured_at: String,
    /// The HEAD `from` and `to` recorded as first parent; empty for none.
    pub start_head: String,
    pub end_head: String,
    /// The turn changed nothing.
    pub unchanged: bool,
}

struct State {
    git: Git,
    /// One preparation at a time.
    preparing: tokio::sync::Semaphore,
    indexes: IndexCache,
    /// Index files known to hold no hidden entry, by the checksum Git writes over them.
    unflagged: Mutex<HashMap<PathBuf, [u8; 32]>>,
    /// One disposable index made ready ahead of a capture.
    prepared: Mutex<Option<Arc<capture::Prepared>>>,
    remerge_supported: Mutex<Option<bool>>,
}

/// Capture, restore, compare and delete checkpoints. Clones share their caches.
#[derive(Clone)]
pub struct Checkpoints {
    state: Arc<State>,
    lane: Lane,
}

impl Default for Checkpoints {
    fn default() -> Self {
        Self::new(Git::default())
    }
}

impl std::fmt::Debug for Checkpoints {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Checkpoints").finish_non_exhaustive()
    }
}

/// Runs `work` in its own task. Dropping the returned future cancels the token, and the task
/// still runs its cleanup.
async fn owned<T, F, W>(work: W) -> Result<T, VcsError>
where
    T: Send + 'static,
    F: Future<Output = Result<T, VcsError>> + Send + 'static,
    W: FnOnce(CancellationToken) -> F,
{
    let cancel = CancellationToken::new();
    let _guard = cancel.clone().drop_guard();
    tokio::spawn(work(cancel))
        .await
        .unwrap_or(Err(VcsError::Cancelled))
}

/// `Ok(fallback)` for a failed command, except that cancellation still propagates.
fn or_else<T>(result: Result<T, VcsError>, fallback: T) -> Result<T, VcsError> {
    match result {
        Err(VcsError::Cancelled) => Err(VcsError::Cancelled),
        Err(_) => Ok(fallback),
        ok => ok,
    }
}

fn excluded_pathspecs(exclude_paths: &[String]) -> Vec<String> {
    exclude_paths
        .iter()
        .map(|path| format!(":(exclude,literal){path}"))
        .collect()
}

/// The value Git uses for `key` in `config --null --get-regexp` output: the last one. `Some(None)`
/// is a key written without a value.
fn last_config_value<'a>(stdout: &'a str, key: &str) -> Option<Option<&'a str>> {
    stdout
        .split('\0')
        .filter_map(|record| match record.split_once('\n') {
            Some((name, value)) => (name == key).then_some(Some(value)),
            None => (record == key).then_some(None),
        })
        .next_back()
}

/// Git's boolean rules: a valueless key is true, an empty value false, an integer true unless zero.
fn git_bool(value: Option<&str>) -> bool {
    let Some(value) = value else {
        return true;
    };
    if ["true", "yes", "on"]
        .iter()
        .any(|word| value.eq_ignore_ascii_case(word))
    {
        return true;
    }
    let number = value.trim_start();
    let number = number.strip_prefix(['+', '-']).unwrap_or(number);
    let number = number
        .strip_suffix(['k', 'K', 'm', 'M', 'g', 'G'])
        .unwrap_or(number);
    let digits = if let Some(hex) = number
        .strip_prefix("0x")
        .or_else(|| number.strip_prefix("0X"))
    {
        hex.bytes().all(|b| b.is_ascii_hexdigit()).then_some(hex)
    } else if number.starts_with('0') {
        number
            .bytes()
            .all(|b| (b'0'..=b'7').contains(&b))
            .then_some(number)
    } else {
        number.bytes().all(|b| b.is_ascii_digit()).then_some(number)
    };
    digits.is_some_and(|digits| digits.bytes().any(|b| b != b'0'))
}

fn enabled(config: &str, key: &str) -> bool {
    last_config_value(config, key).is_some_and(git_bool)
}

/// One entry of a `log --walk-reflogs` line in `--date=unix` form.
struct HeadMove {
    to: String,
    at: String,
    reason: String,
}

fn parse_head_move(line: &str) -> Option<HeadMove> {
    let (to, rest) = line.split_once(" HEAD@{")?;
    let (at, reason) = rest.split_once("} ")?;
    let hex = !to.is_empty() && to.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
    let digits = !at.is_empty() && at.bytes().all(|b| b.is_ascii_digit());
    (hex && digits).then(|| HeadMove {
        to: to.to_owned(),
        at: at.to_owned(),
        reason: reason.to_owned(),
    })
}

/// Where HEAD's reflog stands: moves share a second, so the mark counts those of its second.
fn head_mark(moves: &[HeadMove], head: Option<&str>) -> Option<String> {
    let last = moves.first()?;
    (Some(last.to.as_str()) == head).then(|| {
        let count = moves.iter().filter(|m| m.at == last.at).count();
        format!("{} {count}", last.at)
    })
}

fn checkpoint_message(checkpoint_ref: &str, head_mark: Option<&str>) -> String {
    match head_mark {
        Some(mark) => {
            format!("vanish checkpoint ref={checkpoint_ref}\n\n{HEAD_MARK_TRAILER}: {mark}")
        }
        None => format!("vanish checkpoint ref={checkpoint_ref}"),
    }
}

impl Checkpoints {
    #[must_use]
    pub fn new(git: Git) -> Self {
        Self {
            state: Arc::new(State {
                git,
                preparing: tokio::sync::Semaphore::new(1),
                indexes: IndexCache::default(),
                unflagged: Mutex::default(),
                prepared: Mutex::default(),
                remerge_supported: Mutex::default(),
            }),
            lane: Lane::Foreground,
        }
    }

    fn git(&self) -> Git {
        self.state.git.in_lane(self.lane)
    }

    /// Runs one checkpoint command in `cwd`.
    async fn run(
        &self,
        command: GitCommand,
        cancel: &CancellationToken,
    ) -> Result<GitOutput, VcsError> {
        self.git().run(command, cancel).await
    }

    async fn resolve_head(
        &self,
        cwd: &Path,
        cancel: &CancellationToken,
    ) -> Result<Option<String>, VcsError> {
        let command = GitCommand::new("GitVcsDriver.checkpoints.resolveHeadCommit", cwd)
            .args(["rev-parse", "--verify", "--quiet", "HEAD^{commit}"])
            .allow_failure();
        let output = self.run(command, cancel).await?;
        let commit = output.stdout.trim();
        Ok((output.exit_code == 0 && !commit.is_empty()).then(|| commit.to_owned()))
    }

    async fn resolve_checkpoint(
        &self,
        cwd: &Path,
        checkpoint_ref: &str,
        cancel: &CancellationToken,
    ) -> Result<Option<String>, VcsError> {
        const OPERATION: &str = "GitVcsDriver.checkpoints.resolveCheckpointCommit";
        let command = GitCommand::new(OPERATION, cwd)
            .args(["rev-parse", "--verify", "--quiet"])
            .arg(format!("{checkpoint_ref}^{{commit}}"))
            .env("LC_ALL", "C")
            .allow_failure();
        let output = self.run(command, cancel).await?;
        // --quiet reports an absent ref as exit 1 with no error; an unreadable object also exits 1
        // but reports an error line.
        if output.exit_code == 1 && !has_stderr_line(&output.stderr, &["error:", "fatal:"]) {
            return Ok(None);
        }
        if output.exit_code != 0 {
            let detail = output.stderr.trim();
            return Err(VcsError::exit(
                OPERATION,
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
        let commit = output.stdout.trim();
        Ok((!commit.is_empty()).then(|| commit.to_owned()))
    }

    /// Whether the folder has this checkpoint.
    ///
    /// # Errors
    /// If Git cannot say, as for an unreadable repository.
    pub async fn has_ref(&self, cwd: &Path, checkpoint_ref: &str) -> Result<bool, VcsError> {
        let cancel = CancellationToken::new();
        Ok(self
            .resolve_checkpoint(cwd, checkpoint_ref, &cancel)
            .await?
            .is_some())
    }

    /// Whether the index may hold gitlinks; an unreadable listing counts as yes.
    async fn has_gitlinks(&self, cwd: &Path, cancel: &CancellationToken) -> Result<bool, VcsError> {
        let command = GitCommand::new("GitVcsDriver.checkpoints.hasGitlinks", cwd).args([
            "ls-files",
            "--format=%(objectmode)",
            "-z",
        ]);
        let output = self.run(command, cancel).await;
        or_else(
            output.map(|out| out.stdout_truncated || out.stdout.contains("160000\0")),
            true,
        )
    }

    async fn list_submodules(
        &self,
        cwd: &Path,
        cancel: &CancellationToken,
    ) -> Result<Vec<PathBuf>, VcsError> {
        let command = GitCommand::new("GitVcsDriver.checkpoints.listSubmodules", cwd).args([
            "submodule",
            "foreach",
            "--quiet",
            r#"printf "%s\0" "$displaypath""#,
        ]);
        let output = self.run(command, cancel).await?;
        // $displaypath is relative to cwd, so "../" marks submodules outside a nested workspace.
        Ok(output
            .stdout
            .split('\0')
            .filter(|entry| !entry.is_empty() && !entry.starts_with("../"))
            .map(|entry| paths::join(cwd, entry))
            .collect())
    }

    /// HEAD's commit when the folder matches it exactly: nothing staged, modified or untracked,
    /// and no entry hidden from status. One status, where a capture stages the whole tree.
    ///
    /// # Errors
    /// If Git cannot read the repository.
    pub async fn resolve_clean_head(&self, cwd: &Path) -> Result<Option<String>, VcsError> {
        let cancel = CancellationToken::new();
        let _guard = cancel.clone().drop_guard();
        // One status reads both, so a moving HEAD cannot pair one commit with another's state.
        let command = GitCommand::new("GitVcsDriver.checkpoints.resolveCleanHead", cwd)
            .args([
                "-c",
                "core.fsmonitor=false",
                "status",
                "--porcelain=v2",
                "--branch",
                "--untracked-files=normal",
                "--ignore-submodules=none",
            ])
            // Refreshing the index would take the lock a user's Git command needs.
            .env("GIT_OPTIONAL_LOCKS", "0")
            .max_output(4096);
        let status = self.run(command, &cancel).await?;
        if status.stdout_truncated
            || status
                .stdout
                .split('\n')
                .any(|line| !line.is_empty() && !line.starts_with("# "))
        {
            return Ok(None);
        }
        let head = status
            .stdout
            .split('\n')
            .find_map(|line| line.strip_prefix("# branch.oid "));
        let Some(head) = head.filter(|head| {
            (40..=64).contains(&head.len())
                && head.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        }) else {
            return Ok(None);
        };
        Ok((!self.has_flagged_entries(cwd, &cancel).await?).then(|| head.to_owned()))
    }

    /// The index beside `.git`, found without a git process.
    async fn direct_index_path(&self, cwd: &Path) -> Option<PathBuf> {
        let entry = paths::join(cwd, ".git");
        let metadata = tokio::fs::metadata(&entry).await.ok()?;
        if metadata.is_dir() {
            return Some(paths::join(entry, "index"));
        }
        let contents = tokio::fs::read_to_string(&entry).await.ok()?;
        let target = parse_gitfile_target(&contents)?;
        Some(paths::join(paths::resolve(cwd, target), "index"))
    }

    async fn read_index_flags(path: &Path) -> Option<bool> {
        let size = tokio::fs::metadata(path).await.ok()?.len();
        if size > index_file::MAX_BYTES {
            return None;
        }
        index_file::has_flagged_entries(&tokio::fs::read(path).await.ok()?)
    }

    /// Status hides edits to assume-unchanged and skip-worktree entries; a capture reads them.
    async fn has_flagged_entries(
        &self,
        cwd: &Path,
        cancel: &CancellationToken,
    ) -> Result<bool, VcsError> {
        let index = self.direct_index_path(cwd).await;
        let key = match &index {
            Some(path) => index_cache::checksum(path).await,
            None => None,
        };
        if let Some(key) = key {
            let unflagged = self
                .state
                .unflagged
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            if unflagged.get(cwd) == Some(&key) {
                return Ok(false);
            }
        }
        let direct = match &index {
            Some(path) => Self::read_index_flags(path).await,
            None => None,
        };
        let flagged = match direct {
            Some(flagged) => flagged,
            None => {
                let command = GitCommand::new("GitVcsDriver.checkpoints.resolveCleanHead", cwd)
                    .args(["ls-files", "-v", "-z"]);
                self.scan_index_flags(command, cancel).await?
            }
        };
        let mut unflagged = self
            .state
            .unflagged
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if flagged {
            unflagged.remove(cwd);
        } else if let Some(key) = key {
            unflagged.insert(cwd.to_path_buf(), key);
        }
        Ok(flagged)
    }

    /// Runs `ls-files -v -z`, looking only at each record's leading tag.
    async fn scan_index_flags(
        &self,
        command: GitCommand,
        cancel: &CancellationToken,
    ) -> Result<bool, VcsError> {
        let mut flagged = false;
        let mut record_start = true;
        let mut sink = |stream, chunk: &[u8]| {
            if stream != crate::error::OutputStream::Stdout {
                return;
            }
            let mut start = 0;
            while start < chunk.len() && !flagged {
                if record_start {
                    let tag = chunk[start];
                    flagged = tag.is_ascii_lowercase() || tag == b'S';
                }
                let end = chunk[start..].iter().position(|&b| b == 0);
                record_start = end.is_some();
                let Some(end) = end else { break };
                start += end + 1;
            }
        };
        self.git()
            .run_streaming(command.max_output(1), &mut sink, cancel)
            .await?;
        Ok(flagged)
    }

    /// Snapshots a folder that was clean at `head` from that commit, without reading its files.
    /// `seen_at` is when it was seen clean, in epoch seconds, if that was earlier than now:
    /// commits made after a checkpoint count as the turn's own work.
    ///
    /// # Errors
    /// If Git cannot write the commit or the ref.
    pub async fn capture_head(
        &self,
        cwd: &Path,
        checkpoint_ref: &str,
        head: &str,
        seen_at: Option<i64>,
    ) -> Result<(), VcsError> {
        let cancel = CancellationToken::new();
        let _guard = cancel.clone().drop_guard();
        let mut moves = self.read_head_moves(cwd, &cancel).await?;
        // Later moves in that same second count only if they end on `head`.
        if let Some(seen_at) = seen_at {
            moves.retain(|m| m.at.parse::<i64>().is_ok_and(|at| at <= seen_at));
        }
        let mark = head_mark(&moves, Some(head));
        let operation = crate::git::CHECKPOINT_CAPTURE_OPERATION;
        let mut command = GitCommand::new(operation, cwd)
            .args(DURABLE_WRITE)
            .arg("commit-tree")
            .arg(format!("{head}^{{tree}}"))
            .args(["-p", head, "-m"])
            .arg(checkpoint_message(checkpoint_ref, mark.as_deref()));
        for (name, value) in IDENTITY {
            command = command.env(name, value);
        }
        if let Some(seen_at) = seen_at {
            command = command.env("GIT_COMMITTER_DATE", format!("@{seen_at} +0000"));
        }
        let commit = self.run(command, &cancel).await?;
        let update = GitCommand::new(operation, cwd).args(DURABLE_WRITE).args([
            "update-ref",
            checkpoint_ref,
            commit.stdout.trim(),
        ]);
        self.run(update, &cancel).await?;
        Ok(())
    }

    /// Newest first: the commit each HEAD move landed on, when, and Git's reason for it.
    async fn read_head_moves(
        &self,
        cwd: &Path,
        cancel: &CancellationToken,
    ) -> Result<Vec<HeadMove>, VcsError> {
        let command = GitCommand::new(crate::git::CHECKPOINT_CAPTURE_OPERATION, cwd)
            .args([
                "-c",
                "log.showSignature=false",
                "log",
                "--walk-reflogs",
                "-n",
            ])
            .arg(HEAD_MOVES_SCAN_LIMIT.to_string())
            .args(["--date=unix", "--format=%H %gd %gs", "HEAD", "--"])
            .allow_failure();
        let moves = self.run(command, cancel).await.map(|output| {
            if output.exit_code != 0 {
                return Vec::new();
            }
            output
                .stdout
                .split('\n')
                .filter_map(parse_head_move)
                .collect()
        });
        or_else(moves, Vec::new())
    }

    /// Names `from`'s commit `to` as well, keeping an existing `to`. False, copying nothing, when
    /// the source is absent or the folder holds populated submodules (which have their own refs).
    ///
    /// # Errors
    /// If the ref cannot be written.
    pub async fn copy_ref(&self, cwd: &Path, from: &str, to: &str) -> Result<bool, VcsError> {
        let cancel = CancellationToken::new();
        let _guard = cancel.clone().drop_guard();
        let commit = self.resolve_checkpoint(cwd, from, &cancel).await?;
        let Some(commit) = commit else {
            return Ok(false);
        };
        if !self.list_submodules(cwd, &cancel).await?.is_empty() {
            return Ok(false);
        }
        // An empty old value creates the ref only if it is absent.
        let update = GitCommand::new(crate::git::CHECKPOINT_CAPTURE_OPERATION, cwd)
            .args(DURABLE_WRITE)
            .args(["update-ref", to, &commit, ""]);
        match self.run(update, &cancel).await {
            Ok(_) => Ok(true),
            Err(error) => match self.resolve_checkpoint(cwd, to, &cancel).await? {
                Some(_) => Ok(true),
                None => Err(error),
            },
        }
    }

    /// Names `from`'s commit `to` as well when a capture of the folder would record the files
    /// that commit holds, for the price of one status instead of staging them all. False,
    /// copying nothing, when anything changed or when that cannot be told without a capture.
    ///
    /// # Errors
    /// If Git cannot read the repository or write the ref.
    pub async fn copy_ref_if_unchanged(
        &self,
        cwd: &Path,
        from: &str,
        to: &str,
        exclude_paths: &[String],
    ) -> Result<bool, VcsError> {
        let this = self.clone();
        let (cwd, from, to) = (cwd.to_path_buf(), from.to_owned(), to.to_owned());
        let exclude_paths = exclude_paths.to_vec();
        owned(move |cancel| async move {
            this.copy_if_unchanged_task(&cwd, &from, &to, &exclude_paths, &cancel)
                .await
        })
        .await
    }

    fn copy_if_unchanged_task<'a>(
        &'a self,
        cwd: &'a Path,
        from: &'a str,
        to: &'a str,
        exclude_paths: &'a [String],
        cancel: &'a CancellationToken,
    ) -> std::pin::Pin<Box<dyn Future<Output = Result<bool, VcsError>> + Send + 'a>> {
        Box::pin(async move {
            let operation = crate::git::CHECKPOINT_CAPTURE_OPERATION;
            // A checkpoint's first parent is the HEAD it was captured on.
            let command = GitCommand::new(operation, cwd)
                .args([
                    "rev-parse",
                    "--path-format=absolute",
                    "--git-common-dir",
                    "--git-path",
                    "index",
                    "--show-toplevel",
                    "--show-prefix",
                ])
                .args([
                    format!("{from}^{{commit}}"),
                    format!("{from}^{{tree}}"),
                    format!("{from}^1"),
                ])
                .allow_failure();
            let resolved = self.run(command, cancel).await?;
            // Git before 2.31 echoes --path-format, and a path with a newline spans lines.
            let lines: Vec<&str> = resolved.stdout.split('\n').collect();
            let &[
                common_dir,
                user_index,
                top_level,
                prefix,
                commit,
                tree,
                head,
                _,
            ] = lines.as_slice()
            else {
                return Ok(false);
            };
            if resolved.exit_code != 0 {
                return Ok(false);
            }
            // A capture keeps no index for an ignored folder; an older one must not be read.
            if self.is_workspace_ignored(cwd, prefix, cancel).await? {
                return Ok(false);
            }
            let unchanged = self
                .index_unchanged(
                    index_cache::Unchanged {
                        cwd,
                        common_dir: Path::new(common_dir),
                        checkpoint_ref: to,
                        top_level: Path::new(top_level),
                        prefix,
                        exclude_paths,
                        head,
                        tree,
                        user_index: Path::new(user_index),
                    },
                    cancel,
                )
                .await?;
            if !unchanged {
                return Ok(false);
            }
            // Submodules keep the checkpoint under the same ref, so each has to be unchanged.
            let modules = paths::join(top_level, ".gitmodules");
            if tokio::fs::try_exists(&modules).await.unwrap_or(true) {
                for submodule in self.list_submodules(cwd, cancel).await? {
                    if !self
                        .copy_if_unchanged_task(&submodule, from, to, &[], cancel)
                        .await?
                    {
                        return Ok(false);
                    }
                }
            }
            let update = GitCommand::new(operation, cwd).args(DURABLE_WRITE).args([
                "update-ref",
                to,
                commit,
            ]);
            self.run(update, cancel).await?;
            Ok(true)
        })
    }

    async fn is_workspace_ignored(
        &self,
        cwd: &Path,
        prefix: &str,
        cancel: &CancellationToken,
    ) -> Result<bool, VcsError> {
        // The root is never ignored. Probe a subdirectory without the trailing slash Git adds to
        // ".", which a blank or whitespace-only ignore line matches as an empty pattern.
        let Some(name) = prefix
            .strip_suffix('/')
            .and_then(|trimmed| trimmed.split('/').next_back())
        else {
            return Ok(false);
        };
        let probe = vec![format!("../{name}")];
        let kept = repo::filter_ignored_paths(&self.state.git, cwd, &probe, cancel).await?;
        Ok(kept.is_empty())
    }

    /// Deletes checkpoints, in the folder and its submodules. Missing refs are not an error.
    ///
    /// # Errors
    /// If git cannot run.
    pub async fn delete_refs(&self, cwd: &Path, refs: &[String]) -> Result<(), VcsError> {
        let this = self.clone();
        let cwd = cwd.to_path_buf();
        let mut seen = std::collections::HashSet::new();
        let refs: Vec<String> = refs
            .iter()
            .filter(|checkpoint_ref| seen.insert(checkpoint_ref.as_str()))
            .cloned()
            .collect();
        owned(move |cancel| async move { this.delete_task(&cwd, &refs, &cancel).await }).await
    }

    fn delete_task<'a>(
        &'a self,
        cwd: &'a Path,
        refs: &'a [String],
        cancel: &'a CancellationToken,
    ) -> std::pin::Pin<Box<dyn Future<Output = Result<(), VcsError>> + Send + 'a>> {
        Box::pin(async move {
            const OPERATION: &str = "GitVcsDriver.checkpoints.deleteCheckpointRefs";
            if refs.is_empty() {
                return Ok(());
            }
            for chunk in refs.chunks(DELETE_BATCH) {
                let stdin: String = chunk
                    .iter()
                    .map(|checkpoint_ref| format!("delete {checkpoint_ref}\0\0"))
                    .collect();
                let batch = GitCommand::new(OPERATION, cwd)
                    .args(["update-ref", "--stdin", "-z"])
                    .stdin(stdin)
                    .allow_failure();
                // A locked or invalid ref aborts the whole transaction; then go one by one.
                if self.run(batch, cancel).await?.exit_code != 0 {
                    for checkpoint_ref in chunk {
                        let single = GitCommand::new(OPERATION, cwd)
                            .args(["update-ref", "-d", checkpoint_ref])
                            .allow_failure();
                        self.run(single, cancel).await?;
                    }
                }
            }
            if !self.has_gitlinks(cwd, cancel).await? {
                return Ok(());
            }
            let submodules = or_else(self.list_submodules(cwd, cancel).await, Vec::new())?;
            for submodule in submodules {
                self.delete_task(&submodule, refs, cancel).await?;
            }
            Ok(())
        })
    }

    /// Removes the kept capture indexes of scopes whose refs were deleted. A scope is a ref
    /// without its last segment, slash included.
    pub async fn remove_capture_indexes(&self, git_common_dir: &Path, scopes: &[String]) {
        index_cache::remove_for_scopes(git_common_dir, scopes).await;
    }
}

/// The git directory a `.git` file names.
#[must_use]
pub fn parse_gitfile_target(contents: &str) -> Option<&str> {
    let target = contents.strip_prefix("gitdir: ")?;
    let target = target.trim_end_matches(['\r', '\n']);
    (!target.is_empty()).then_some(target)
}

/// The object id a command printed.
fn required_oid(
    output: &GitOutput,
    command: &str,
    kind: &str,
    cwd: &Path,
) -> Result<String, VcsError> {
    let oid = chomp(&output.stdout).trim();
    if oid.is_empty() {
        return Err(VcsError::exit(
            crate::git::CHECKPOINT_CAPTURE_OPERATION,
            command,
            cwd,
            0,
            format!("{command} returned an empty {kind} oid."),
        ));
    }
    Ok(oid.to_owned())
}

fn text_path(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}
