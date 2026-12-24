//! Staging, the commit itself, and what a commit or pull request message is written from.

use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use regex::Regex;
use serde::Serialize;
use tokio_util::sync::CancellationToken;

use crate::binary_format::collapse_binary_patches;
use crate::error::GitCommandError;
use crate::exec::{Call, CommitDriver, DEFAULT_TIMEOUT, DriverError, ProgressSink, pattern};
use crate::git::EnvChanges;
use crate::paths;
use crate::push::branch_from_head_ref;
use crate::text::{js_trim, js_trim_end, trim_ascii, utf16_len};

const METADATA_MAX_OUTPUT_BYTES: usize = 16 * 1024 * 1024;
const PREPARED_PATCH_MAX_OUTPUT_BYTES: usize = 49_000;
const RANGE_SUMMARY_MAX_OUTPUT_BYTES: usize = 19_000;
const RANGE_PATCH_MAX_OUTPUT_BYTES: usize = 59_000;
/// Keeps `ls-files`, which takes no pathspecs on stdin, well below Windows' command-line limit.
const PATHSPEC_CHUNK_UNITS: usize = 8_000;

/// Git commits the full index, including staged submodule updates and paths outside `cwd`.
const COMMIT_DIFF: [&str; 6] = [
    "-c",
    "diff.relative=false",
    "diff",
    "--no-ext-diff",
    "--no-textconv",
    "--ignore-submodules=none",
];

/// Settings that keep a scratch index from touching the real one's shared base.
const SCRATCH_INDEX_CONFIG: [&str; 4] = [
    "-c",
    "core.splitIndex=false",
    "-c",
    "splitIndex.sharedIndexExpire=never",
];

/// Whether preparing a commit reads its patch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PatchDetail {
    /// For a message someone already wrote: only whether there is anything to commit.
    SummaryOnly,
    WithPatch,
}

/// What a commit would contain.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PreparedCommit {
    pub staged_summary: String,
    pub staged_patch: String,
}

/// What to stage as part of the commit; a commit that fails leaves the index as it was.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CommitStage<'a> {
    /// `None` or empty stages everything.
    pub file_paths: Option<&'a [String]>,
    /// Nobody has checked yet that staging finds anything.
    pub unverified: bool,
}

/// How to commit.
pub struct CommitOptions<'a> {
    pub timeout: Duration,
    pub progress: Option<&'a ProgressSink<'a>>,
    /// Fails, committing nothing, when the checkout is on another branch.
    pub expected_branch: Option<&'a str>,
    /// `None` commits what is already staged.
    pub stage: Option<CommitStage<'a>>,
}

impl Default for CommitOptions<'_> {
    fn default() -> Self {
        Self {
            timeout: DEFAULT_TIMEOUT,
            progress: None,
            expected_branch: None,
            stage: None,
        }
    }
}

impl std::fmt::Debug for CommitOptions<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CommitOptions")
            .field("timeout", &self.timeout)
            .field("expected_branch", &self.expected_branch)
            .field("stage", &self.stage)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CommitResult {
    pub commit_sha: String,
    /// The commit exists, but the index could not be brought up to date with it.
    pub index_sync_failed: bool,
}

/// The commits and changes between a base and HEAD.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RangeContext {
    pub commit_summary: String,
    pub diff_summary: String,
    pub diff_patch: String,
}

/// Selected files as git arguments.
struct Pathspecs {
    args: Vec<String>,
    stdin: Option<String>,
}

fn pathspec(path: &str) -> String {
    format!(":(top,literal){path}")
}

fn pathspecs<'a>(paths: impl IntoIterator<Item = &'a String>, from_stdin: bool) -> Pathspecs {
    let specs = paths.into_iter().map(|path| pathspec(path));
    if from_stdin {
        Pathspecs {
            args: vec![
                "--pathspec-from-file=-".to_owned(),
                "--pathspec-file-nul".to_owned(),
            ],
            stdin: Some(specs.map(|spec| spec + "\0").collect()),
        }
    } else {
        Pathspecs {
            args: std::iter::once("--".to_owned()).chain(specs).collect(),
            stdin: None,
        }
    }
}

/// The files a commit was asked to include.
struct Selection {
    specs: Pathspecs,
    file_paths: Vec<String>,
    from_stdin: bool,
}

/// Index records by path, in the order git listed them; a path's stages are concatenated.
#[derive(Default)]
struct IndexEntries {
    order: Vec<String>,
    records: HashMap<String, String>,
}

impl IndexEntries {
    fn parse(stdout: &str) -> Self {
        let mut entries = Self::default();
        for record in stdout.split('\0') {
            if let Some((_, path)) = record.split_once('\t') {
                entries.push(path, record);
            }
        }
        entries
    }

    fn push(&mut self, path: &str, record: &str) {
        if !self.records.contains_key(path) {
            self.order.push(path.to_owned());
        }
        let all = self.records.entry(path.to_owned()).or_default();
        all.push_str(record);
        all.push('\0');
    }

    fn get(&self, path: &str) -> Option<&str> {
        self.records.get(path).map(String::as_str)
    }
}

/// The paths of a NUL-separated list; a cut list loses its last, partial path.
pub(crate) fn nul_paths(stdout: &str, truncated: bool) -> Vec<&str> {
    let mut parts: Vec<&str> = stdout.split('\0').collect();
    if truncated && !stdout.ends_with('\0') {
        parts.pop();
    }
    parts.retain(|part| !part.is_empty());
    parts
}

fn parents(path: &str) -> impl Iterator<Item = &str> {
    path.rmatch_indices('/')
        .map(|(at, _)| &path[..at])
        .filter(|parent| !parent.is_empty())
}

/// Git reads `conflict-marker-size` with atoi and uses 7 unless the result is positive.
fn conflict_marker_size(attribute: Option<&str>) -> usize {
    let attribute = attribute.unwrap_or("");
    let (sign, digits) = match attribute.as_bytes().first() {
        Some(b'-') => ("-", &attribute[1..]),
        Some(b'+') => ("", &attribute[1..]),
        _ => ("", attribute),
    };
    let length = digits.bytes().take_while(u8::is_ascii_digit).count();
    if length == 0 {
        return 7;
    }
    let long: i64 = format!("{sign}{}", &digits[..length]).parse().unwrap_or(-1);
    // Cut to an int, as git does.
    let size = long as i32;
    usize::try_from(size)
        .ok()
        .filter(|&size| size > 0)
        .unwrap_or(7)
}

/// Whether an added line (marked `~`) is an open or close marker of exactly `size`.
fn has_conflict(diff: &str, size: usize) -> bool {
    let (mut open, mut close) = (false, false);
    // Records end at LF alone: a bare CR is content, and git takes one after the marker run.
    for line in diff.split_inclusive('\n') {
        let Some(rest) = line.strip_prefix('~') else {
            continue;
        };
        let Some(&marker @ (b'<' | b'>')) = rest.as_bytes().first() else {
            continue;
        };
        let length = rest.bytes().take_while(|&byte| byte == marker).count();
        let ends = matches!(
            rest.as_bytes().get(length),
            Some(b' ' | b'\t' | b'\r' | b'\n')
        );
        if length == size && ends {
            if marker == b'<' {
                open = true;
            } else {
                close = true;
            }
        }
    }
    open && close
}

/// Where alternates are listed, entries are C-quoted the way git prints those that need it.
fn private_object_env(private: &Path, repository: &Path, count_objects: &str) -> EnvChanges {
    let quoted = |entry: &str| {
        if entry.starts_with('"') {
            entry.to_owned()
        } else {
            format!("\"{}\"", entry.replace('\\', "\\\\").replace('"', "\\\""))
        }
    };
    let alternates: Vec<String> = std::iter::once(quoted(&repository.to_string_lossy()))
        .chain(
            count_objects
                .split('\n')
                .filter_map(|line| line.strip_prefix("alternate: "))
                .map(quoted),
        )
        .collect();
    let separator = if cfg!(windows) { ";" } else { ":" };
    vec![
        ("GIT_OBJECT_DIRECTORY".into(), Some(private.into())),
        (
            "GIT_ALTERNATE_OBJECT_DIRECTORIES".into(),
            Some(alternates.join(separator).into()),
        ),
    ]
}

/// Copies an index keeping its mtime, so git's racy-clean check still distrusts entries from that
/// second.
pub(crate) async fn copy_index(from: &Path, to: &Path) -> std::io::Result<()> {
    let (from, to) = (from.to_path_buf(), to.to_path_buf());
    tokio::task::spawn_blocking(move || {
        let modified = std::fs::metadata(&from)?.modified()?;
        std::fs::copy(&from, &to)?;
        let seconds = modified
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_secs());
        let time: SystemTime = UNIX_EPOCH + Duration::from_secs(seconds);
        std::fs::File::options().write(true).open(&to)?.set_times(
            std::fs::FileTimes::new()
                .set_accessed(time)
                .set_modified(time),
        )
    })
    .await
    .map_err(std::io::Error::other)?
}

/// `realpath`, failing as it does for a path that does not exist.
pub(crate) async fn canonical(path: impl AsRef<Path>) -> std::io::Result<PathBuf> {
    let path = path.as_ref().to_path_buf();
    tokio::task::spawn_blocking(move || dunce::canonicalize(path))
        .await
        .map_err(std::io::Error::other)?
}

pub(crate) fn lock_path(index: &Path) -> PathBuf {
    let mut lock = index.as_os_str().to_owned();
    lock.push(".lock");
    lock.into()
}

/// Git's own lock on an index, held by creating the file and released by removing it.
struct IndexLock(PathBuf);

impl IndexLock {
    fn acquire(index: &Path) -> std::io::Result<Self> {
        let path = lock_path(index);
        std::fs::File::options()
            .write(true)
            .create_new(true)
            .open(&path)?;
        Ok(Self(path))
    }
}

impl Drop for IndexLock {
    fn drop(&mut self) {
        if let Err(error) = std::fs::remove_file(&self.0) {
            tracing::debug!(%error, "could not remove the index lock");
        }
    }
}

fn scratch_directory(beside: Option<&Path>) -> std::io::Result<tempfile::TempDir> {
    let mut builder = tempfile::Builder::new();
    builder.prefix("vanish-commit-index-");
    match beside {
        Some(parent) => builder.tempdir_in(parent),
        None => builder.tempdir(),
    }
}

fn index_env(index: &Path) -> EnvChanges {
    vec![("GIT_INDEX_FILE".into(), Some(index.into()))]
}

fn command_error(
    operation: &'static str,
    command: &str,
    cwd: &Path,
    detail: impl Into<String>,
) -> DriverError {
    GitCommandError {
        command: command.to_owned(),
        ..GitCommandError::new(operation, cwd, detail)
    }
    .into()
}

/// What the real index held before a commit staged into it.
struct IndexSnapshot {
    cwd: PathBuf,
    root: PathBuf,
    index: PathBuf,
    backup: PathBuf,
    head: String,
    staged: Option<IndexEntries>,
    _directory: tempfile::TempDir,
}

impl CommitDriver {
    /// `git rev-parse --git-path <name>` for each name, as absolute paths.
    pub(crate) async fn git_paths(
        &self,
        operation: &'static str,
        cwd: &Path,
        names: &[&str],
        cancel: &CancellationToken,
    ) -> Result<Vec<String>, DriverError> {
        let args =
            std::iter::once("rev-parse").chain(names.iter().flat_map(|&name| ["--git-path", name]));
        let stdout = self.stdout(Call::new(operation, cwd, args), cancel).await?;
        let stdout = stdout.strip_suffix('\n').unwrap_or(&stdout);
        let found: Vec<String> = stdout.split('\n').map(str::to_owned).collect();
        if names.len() == 1 {
            return Ok(vec![stdout.to_owned()]);
        }
        if found.len() == names.len() && found.iter().all(|path| !path.is_empty()) {
            return Ok(found);
        }
        // Git prints literal newlines in metadata paths, so fall back to reading each path alone.
        let mut paths = Vec::with_capacity(names.len());
        for &name in names {
            paths.extend(Box::pin(self.git_paths(operation, cwd, &[name], cancel)).await?);
        }
        Ok(paths)
    }

    pub(crate) async fn empty_tree(
        &self,
        cwd: &Path,
        cancel: &CancellationToken,
    ) -> Result<String, DriverError> {
        let nothing = if cfg!(windows) { "NUL" } else { "/dev/null" };
        let call = Call::new(
            "GitVcsDriver.review.emptyTree",
            cwd,
            ["hash-object", "-t", "tree", nothing],
        );
        Ok(js_trim(&self.stdout(call, cancel).await?).to_owned())
    }

    pub(crate) async fn current_branch(
        &self,
        operation: &'static str,
        cwd: &Path,
        cancel: &CancellationToken,
    ) -> Result<Option<String>, DriverError> {
        let call = Call::new(operation, cwd, ["symbolic-ref", "--quiet", "HEAD"])
            .timeout(Some(Duration::from_secs(5)))
            .allow_failure();
        let output = self.run(call, cancel).await?;
        Ok((output.exit_code == 0)
            .then(|| branch_from_head_ref(&output.stdout).map(str::to_owned))
            .flatten())
    }

    /// Stages `file_paths`, or everything, into the index `env` names (the real one without).
    async fn stage(
        &self,
        cwd: &Path,
        file_paths: Option<&[String]>,
        env: Option<&EnvChanges>,
        cancel: &CancellationToken,
    ) -> Result<Option<Selection>, DriverError> {
        let config: &[&str] = if env.is_some() {
            &SCRATCH_INDEX_CONFIG
        } else {
            &[]
        };
        let index = env.map_or(&[][..], Vec::as_slice);
        let with_config = |operation: &'static str, args: &[&str]| {
            Call::new(operation, cwd, config.iter().chain(args)).env(index)
        };
        let Some(file_paths) = file_paths.filter(|paths| !paths.is_empty()) else {
            self.refuse_conflict_markers(cwd, index, cancel).await?;
            self.run(
                with_config("GitVcsDriver.commit.addAll", &["add", "-A"]),
                cancel,
            )
            .await?;
            return Ok(None);
        };

        // `git add` takes --pathspec-from-file from Git 2.25.
        let from_stdin = self.git_at_least(cwd, 25, cancel).await?;
        let selection = pathspecs(file_paths, from_stdin);
        let selected = |operation: &'static str, args: &[&str], specs: &Pathspecs| {
            with_config(operation, args)
                .args_from(&specs.args)
                .maybe_stdin(specs.stdin.as_deref())
        };
        let staged_ignored = if env.is_some() {
            let ignored = self.staged_ignored(cwd, file_paths, index, cancel).await?;
            let head = Call::new(
                "GitVcsDriver.prepareCommitContext.head",
                cwd,
                ["rev-parse", "--verify", "--quiet", "HEAD"],
            )
            .allow_failure();
            let tree = if self.run(head, cancel).await?.exit_code == 0 {
                "HEAD"
            } else {
                "--empty"
            };
            // Even with GIT_INDEX_FILE, reset clears the repository's merge state.
            let call = with_config(
                "GitVcsDriver.prepareCommitContext.readTree",
                &["read-tree", tree],
            );
            self.run(call, cancel).await?;
            ignored
        } else {
            self.refuse_during_operation(cwd, cancel).await?;
            let ignored = self.staged_ignored(cwd, file_paths, index, cancel).await?;
            // A deletion already staged no longer matches `git add` unless its entry is back.
            let call = Call::new("GitVcsDriver.commit.reset", cwd, ["reset", "--quiet"])
                .args_from(&selection.args)
                .maybe_stdin(selection.stdin.as_deref());
            self.run(call, cancel).await?;
            ignored
        };

        // read-tree and reset drop force-added ignored files, and `add -A` then refuses them.
        if !staged_ignored.order.is_empty() {
            let records: String = staged_ignored
                .order
                .iter()
                .filter_map(|path| staged_ignored.get(path))
                .collect();
            let restore = with_config(
                "GitVcsDriver.commit.restoreStagedIgnored",
                &["update-index", "-z", "--index-info"],
            )
            .stdin(records);
            self.run(restore, cancel).await?;
            // `add -u` refreshes the restored entries without tripping over ignored parents.
            let specs = pathspecs(&staged_ignored.order, from_stdin);
            let call = selected(
                "GitVcsDriver.commit.addSelectedIgnored",
                &["add", "-u"],
                &specs,
            );
            self.run(call, cancel).await?;
        }
        let remaining: Vec<&String> = file_paths
            .iter()
            .filter(|path| staged_ignored.get(path).is_none())
            .collect();
        if !remaining.is_empty() {
            let specs = pathspecs(remaining, from_stdin);
            let call = selected("GitVcsDriver.commit.addSelected", &["add", "-A"], &specs);
            self.run(call, cancel).await?;
        }
        Ok(Some(Selection {
            specs: selection,
            file_paths: file_paths.to_vec(),
            from_stdin,
        }))
    }

    /// The selected files that are staged although ignored.
    async fn staged_ignored(
        &self,
        cwd: &Path,
        file_paths: &[String],
        index: &[(OsString, Option<OsString>)],
        cancel: &CancellationToken,
    ) -> Result<IndexEntries, DriverError> {
        let mut chunks: Vec<Vec<String>> = Vec::new();
        let mut length = 0;
        for path in file_paths {
            let spec = pathspec(path);
            let units = utf16_len(&spec);
            match chunks.last_mut() {
                Some(chunk) if length + units <= PATHSPEC_CHUNK_UNITS => {
                    chunk.push(spec);
                    length += units + 1;
                }
                _ => {
                    chunks.push(vec![spec]);
                    length = units;
                }
            }
        }
        let mut entries = IndexEntries::default();
        for chunk in &chunks {
            let call = Call::new(
                "GitVcsDriver.commit.stagedIgnored",
                cwd,
                [
                    "ls-files",
                    "--cached",
                    "--ignored",
                    "--exclude-standard",
                    "--stage",
                    "--full-name",
                    "-z",
                    "--",
                ],
            )
            .args_from(chunk)
            .env(index)
            .max_output(usize::MAX);
            let listed = IndexEntries::parse(&self.stdout(call, cancel).await?);
            for path in &listed.order {
                // Unmerged paths carry stages 1-3, not one force-added stage-0 entry.
                let Some(records) = listed.get(path) else {
                    continue;
                };
                let record = records.strip_suffix('\0').unwrap_or(records);
                let stage_zero = record
                    .split_once('\t')
                    .is_some_and(|(entry, _)| entry.ends_with(" 0"));
                if !record.contains('\0') && stage_zero {
                    entries.push(path, record);
                }
            }
        }
        Ok(entries)
    }

    /// Like `git commit --only`, a partial commit is refused during a merge, cherry-pick or revert,
    /// before `reset` can discard their state.
    async fn refuse_during_operation(
        &self,
        cwd: &Path,
        cancel: &CancellationToken,
    ) -> Result<(), DriverError> {
        const OPERATION: &str = "GitVcsDriver.commit.mergeHead";
        // A conflicted multi-commit `cherry-pick --no-commit` writes only the sequencer.
        const HEADS: [(&str, &str); 4] = [
            ("MERGE_HEAD", "merge"),
            ("CHERRY_PICK_HEAD", "cherry-pick"),
            ("REVERT_HEAD", "revert"),
            ("sequencer", "cherry-pick or revert"),
        ];
        let names: Vec<&str> = HEADS.iter().map(|(head, _)| *head).collect();
        let found = self.git_paths(OPERATION, cwd, &names, cancel).await?;
        // Git's relative paths use the physical cwd, even when the project uses a symlink.
        let physical = paths::real_path(cwd).await;
        for ((head, operation), path) in HEADS.into_iter().zip(found) {
            let exists = tokio::fs::try_exists(paths::resolve(&physical, &path))
                .await
                .map_err(|_| {
                    command_error(
                        OPERATION,
                        "git commit",
                        cwd,
                        "Could not check whether a merge, cherry-pick or revert is in progress.",
                    )
                })?;
            // Reftable keeps these two as refs with no file under .git. A same-named branch
            // resolves to its full name; an ambiguity warning would blank stdout.
            let in_progress = exists
                || (matches!(head, "CHERRY_PICK_HEAD" | "REVERT_HEAD") && {
                    let call = Call::new(
                        "GitVcsDriver.commit.operationRef",
                        cwd,
                        [
                            "-c",
                            "core.warnAmbiguousRefs=false",
                            "rev-parse",
                            "--verify",
                            "--quiet",
                            "--symbolic-full-name",
                            head,
                        ],
                    )
                    .allow_failure();
                    js_trim(&self.stdout(call, cancel).await?) == head
                });
            if in_progress {
                return Err(command_error(
                    "GitVcsDriver.commit",
                    "git commit",
                    cwd,
                    format!(
                        "Cannot commit selected files during a {operation}. Commit all files to finish the {operation}."
                    ),
                ));
            }
        }
        Ok(())
    }

    /// `add -A` marks unmerged paths resolved, so this refuses while one still has markers.
    async fn refuse_conflict_markers(
        &self,
        cwd: &Path,
        index: &[(OsString, Option<OsString>)],
        cancel: &CancellationToken,
    ) -> Result<(), DriverError> {
        const OPERATION: &str = "GitVcsDriver.commit.conflictMarkers";
        let call = Call::new(
            "GitVcsDriver.commit.unmergedPaths",
            cwd,
            [
                "-c",
                "diff.relative=false",
                "diff",
                "--name-only",
                "--diff-filter=U",
                "-z",
            ],
        )
        .env(index);
        let listed = self.stdout(call, cancel).await?;
        let unmerged = nul_paths(&listed, false);
        if unmerged.is_empty() {
            return Ok(());
        }
        // check-attr reads paths from its own directory; unmerged paths start at the root.
        let top = Call::new(OPERATION, cwd, ["rev-parse", "--show-toplevel"]);
        let top = self.stdout(top, cancel).await?;
        let root = PathBuf::from(top.strip_suffix('\n').unwrap_or(&top));
        let call = Call::new(
            OPERATION,
            &root,
            ["check-attr", "-z", "--stdin", "conflict-marker-size"],
        )
        .env(index)
        .stdin(
            unmerged
                .iter()
                .flat_map(|path| [path, "\0"])
                .collect::<String>(),
        )
        .max_output(usize::MAX);
        let attributes = self.stdout(call, cancel).await?;
        let attributes: Vec<&str> = attributes.split('\0').collect();
        let mut conflicted = Vec::new();
        for (at, &file) in unmerged.iter().enumerate() {
            // Git merges text under -diff, yet `diff --check` skips whatever it calls binary. The
            // lines added to "ours" are read as text; markers "ours" already holds are content.
            let spec = pathspec(file);
            let call = Call::new(
                OPERATION,
                cwd,
                [
                    "-c",
                    "diff.relative=false",
                    "diff",
                    "--ours",
                    "--text",
                    "--no-color",
                    "--no-ext-diff",
                    "--no-textconv",
                    "--submodule=short",
                    "--unified=0",
                    "--output-indicator-new=~",
                    "--",
                    &spec,
                ],
            )
            .env(index)
            .max_output(usize::MAX);
            let added = match self.stdout(call, cancel).await {
                Ok(added) => added,
                Err(DriverError::Cancelled) => return Err(DriverError::Cancelled),
                Err(_) => {
                    return Err(command_error(
                        OPERATION,
                        "git commit",
                        cwd,
                        format!("Could not check {file} for conflict markers."),
                    ));
                }
            };
            let size = conflict_marker_size(attributes.get(at * 3 + 2).copied());
            // A lone "=======" is valid content such as a heading underline.
            if has_conflict(&added, size) {
                conflicted.push(file);
            }
        }
        if conflicted.is_empty() {
            return Ok(());
        }
        Err(command_error(
            "GitVcsDriver.commit",
            "git commit",
            cwd,
            format!(
                "Cannot commit with unresolved merge conflicts in {}. Resolve them, then commit.",
                conflicted.join(", ")
            ),
        ))
    }

    /// What committing `file_paths` (or everything) would record, staged into a scratch index so
    /// the repository is left alone. `None` when there is nothing to commit.
    ///
    /// # Errors
    /// If git or the temporary index fails, or a selection is made during a merge.
    pub async fn prepare_commit_context(
        &self,
        cwd: &Path,
        file_paths: Option<&[String]>,
        detail: PatchDetail,
        cancel: &CancellationToken,
    ) -> Result<Option<PreparedCommit>, DriverError> {
        let failed = |_: std::io::Error| {
            command_error(
                "GitVcsDriver.prepareCommitContext",
                "git",
                cwd,
                "Failed to prepare the temporary commit index.",
            )
        };
        let found = self
            .git_paths(
                "GitVcsDriver.prepareCommitContext.gitPaths",
                cwd,
                &["index", "objects"],
                cancel,
            )
            .await?;
        let [index_value, objects_value] =
            [0, 1].map(|at| found.get(at).map_or("", String::as_str));
        let physical = canonical(cwd).await.map_err(failed)?;
        let index = paths::resolve(&physical, index_value);
        // Dropped last: staging writes blobs here, so a draft leaves nothing behind.
        let directory = scratch_directory(None).map_err(failed)?;
        let scratch = directory.path().join("index");
        let count = Call::new(
            "GitVcsDriver.prepareCommitContext.alternates",
            cwd,
            ["count-objects", "-v"],
        );
        let count = self.stdout(count, cancel).await?;
        let objects = directory.path().join("objects");
        tokio::fs::create_dir(&objects).await.map_err(failed)?;
        let mut env = index_env(&scratch);
        env.extend(private_object_env(
            &objects,
            &paths::resolve(&physical, objects_value),
            &count,
        ));

        if tokio::fs::try_exists(&index).await.map_err(failed)? {
            copy_index(&index, &scratch).await.map_err(failed)?;
            let call = Call::new(
                "GitVcsDriver.prepareCommitContext.expandSplitIndex",
                cwd,
                SCRATCH_INDEX_CONFIG
                    .into_iter()
                    .chain(["update-index", "--no-split-index"]),
            )
            .env(&env);
            self.run(call, cancel).await?;
        } else {
            let call = Call::new(
                "GitVcsDriver.prepareCommitContext.emptyIndex",
                cwd,
                SCRATCH_INDEX_CONFIG
                    .into_iter()
                    .chain(["read-tree", "--empty"]),
            )
            .env(&env);
            self.run(call, cancel).await?;
        }
        self.stage(cwd, file_paths, Some(&env), cancel).await?;

        let diff_cached = |operation: &'static str, args: &[&str]| {
            Call::new(
                operation,
                cwd,
                COMMIT_DIFF.iter().chain(&["--cached"]).chain(args),
            )
            .env(&env)
        };
        let call = diff_cached(
            "GitVcsDriver.prepareCommitContext.stagedSummary",
            &["--name-status"],
        )
        .max_output(METADATA_MAX_OUTPUT_BYTES);
        let summary = js_trim(&self.stdout(call, cancel).await?).to_owned();
        if summary.is_empty() {
            // Like `git commit`, a merge resolved to HEAD's tree still records its merge commit.
            let call = Call::new(
                "GitVcsDriver.prepareCommitContext.mergeHead",
                cwd,
                ["rev-parse", "--git-path", "MERGE_HEAD"],
            );
            let merge_head = self.stdout(call, cancel).await?;
            let merge_head = paths::resolve(&physical, js_trim(&merge_head));
            if !tokio::fs::try_exists(merge_head).await.map_err(failed)? {
                return Ok(None);
            }
        }
        if detail == PatchDetail::SummaryOnly {
            return Ok(Some(PreparedCommit {
                staged_summary: summary,
                staged_patch: String::new(),
            }));
        }
        let call = diff_cached(
            "GitVcsDriver.prepareCommitContext.stagedPatch",
            &["--no-color", "--patch", "--minimal"],
        )
        .truncate_at(PREPARED_PATCH_MAX_OUTPUT_BYTES);
        let patch = self.run(call, cancel).await?.marked();
        Ok(Some(PreparedCommit {
            staged_summary: summary,
            staged_patch: collapse_binary_patches(patch),
        }))
    }

    async fn require_branch(
        &self,
        cwd: &Path,
        expected: Option<&str>,
        cancel: &CancellationToken,
    ) -> Result<(), DriverError> {
        let Some(expected) = expected else {
            return Ok(());
        };
        let current = self
            .current_branch("GitVcsDriver.commit.branch", cwd, cancel)
            .await?;
        if current.as_deref() == Some(expected) {
            return Ok(());
        }
        Err(Call::new("GitVcsDriver.commit", cwd, ["commit"])
            .error(format!(
                "{expected} is no longer checked out at {}. Nothing was committed.",
                cwd.display()
            ))
            .into())
    }

    /// Commits, staging first when asked to.
    ///
    /// # Errors
    /// [`DriverError::NothingToCommit`] when staging finds nothing; otherwise whatever git, a hook
    /// or the index did. The index is then as it was before.
    pub async fn commit(
        &self,
        cwd: &Path,
        subject: &str,
        body: &str,
        options: CommitOptions<'_>,
        cancel: &CancellationToken,
    ) -> Result<CommitResult, DriverError> {
        let nothing = || DriverError::NothingToCommit {
            operation: "GitVcsDriver.commit",
            cwd: cwd.display().to_string(),
            detail: "Staging found no changes.".to_owned(),
        };
        self.require_branch(cwd, options.expected_branch, cancel)
            .await?;
        if let Some(stage) = options.stage.filter(|stage| stage.unverified) {
            let call = Call::new(
                "GitVcsDriver.commit.indexChanges",
                cwd,
                COMMIT_DIFF.iter().chain(&["--cached", "--quiet"]),
            )
            .allow_failure();
            // Staging an empty result would overwrite what is already staged, so this asks a
            // scratch index first.
            if self.run(call, cancel).await?.exit_code != 0
                && self
                    .prepare_commit_context(cwd, stage.file_paths, PatchDetail::SummaryOnly, cancel)
                    .await?
                    .is_none()
            {
                return Err(nothing());
            }
        }

        let mut snapshot = match options.stage {
            Some(_) => Some(self.snapshot_index(cwd, cancel).await?),
            None => None,
        };
        let attempt = async {
            let selection = match options.stage {
                Some(stage) => self.stage(cwd, stage.file_paths, None, cancel).await?,
                None => None,
            };
            if let Some(snapshot) = &mut snapshot {
                snapshot.staged = Some(self.index_entries(&snapshot.root, cancel).await?);
            }
            let has_staged = if let Some(selection) = &selection {
                let call = Call::new(
                    "GitVcsDriver.commit.stagedChanges",
                    cwd,
                    [
                        "commit",
                        "--dry-run",
                        "--short",
                        "--untracked-files=no",
                        "--only",
                    ],
                )
                .args_from(&selection.specs.args)
                .maybe_stdin(selection.specs.stdin.as_deref())
                .truncate_at(1_000_000);
                match self.run(call, cancel).await {
                    Ok(_) => true,
                    Err(error) if error.exit_code() == Some(1) => false,
                    Err(error) => return Err(error),
                }
            } else {
                let call = Call::new(
                    "GitVcsDriver.commit.stagedChanges",
                    cwd,
                    COMMIT_DIFF.iter().chain(&["--cached", "--quiet"]),
                )
                .allow_failure();
                self.run(call, cancel).await?.exit_code != 0
            };
            if !has_staged && !self.merging(cwd, cancel).await? {
                return Err(nothing());
            }
            // Staging can take a while, and another client may switch the checkout meanwhile.
            self.require_branch(cwd, options.expected_branch, cancel)
                .await?;

            // Git labels the UTF-8 bytes of -m with i18n.commitEncoding without converting them.
            let mut args: Vec<&str> = Vec::new();
            if selection.is_some() {
                args.extend(["-c", "core.abbrev=no"]);
            }
            args.extend(["-c", "i18n.commitEncoding=UTF-8", "commit", "-m", subject]);
            let body = js_trim_end(without_leading_blank_lines(body));
            if !body.is_empty() {
                args.extend(["-m", body]);
            }
            let mut call = Call::new("GitVcsDriver.commit.commit", cwd, args)
                .max_output(METADATA_MAX_OUTPUT_BYTES)
                .timeout(Some(options.timeout));
            if let Some(selection) = &selection {
                call = call
                    .args_from(&["--only"])
                    .args_from(&selection.specs.args)
                    .maybe_stdin(selection.specs.stdin.as_deref());
            }
            let output = self
                .run_with_progress(call, options.progress, cancel)
                .await?;
            Ok((selection, output))
        }
        .await;
        let (selection, output) = match attempt {
            Ok(done) => done,
            Err(error) => {
                if let Some(snapshot) = snapshot {
                    // Cancelling the commit must not cancel putting the index back.
                    self.restore_index(snapshot, &CancellationToken::new())
                        .await;
                }
                return Err(error);
            }
        };
        drop(snapshot);

        // Git prints the commit it created even when a post-commit hook has already moved HEAD.
        static CREATED: LazyLock<Option<Regex>> = LazyLock::new(|| {
            pattern(r"(?mR)^\[[^\r\n]*? ([0-9a-f]{40}(?:[0-9a-f]{24})?)\](?: |$)")
        });
        let created = selection.as_ref().and_then(|_| {
            let mut found = CREATED.as_ref()?.captures_iter(&output.stdout);
            let summary = found.next()?.get(1)?.as_str();
            found.next().is_none().then_some(summary)
        });
        let args = match created {
            Some(created) => vec!["rev-list", "--parents", "-1", created, "--"],
            None => vec!["rev-parse", "--verify", "HEAD"],
        };
        let head = self
            .stdout(
                Call::new("GitVcsDriver.commit.revParseHead", cwd, args),
                cancel,
            )
            .await?;
        let mut head = js_trim(&head).split(' ');
        let commit_sha = head.next().unwrap_or("").to_owned();
        let parent = head.next();

        let index_sync_failed = match &selection {
            None => false,
            Some(selection) => {
                let synced = self
                    .sync_selected_index(
                        cwd,
                        selection,
                        created.is_some(),
                        &commit_sha,
                        parent,
                        cancel,
                    )
                    .await;
                match synced {
                    Ok(failed) => failed,
                    Err(DriverError::Cancelled) => return Err(DriverError::Cancelled),
                    // The commit is recorded, so this is reported rather than raised.
                    Err(error) => {
                        tracing::warn!(
                            %error,
                            "committed, but could not sync the selected paths in the index"
                        );
                        true
                    }
                }
            }
        };
        Ok(CommitResult {
            commit_sha,
            index_sync_failed,
        })
    }

    async fn merging(&self, cwd: &Path, cancel: &CancellationToken) -> Result<bool, DriverError> {
        let call = Call::new(
            "GitVcsDriver.commit.mergeHead",
            cwd,
            ["rev-parse", "--git-path", "MERGE_HEAD"],
        );
        let merge_head = self.stdout(call, cancel).await?;
        let physical = paths::real_path(cwd).await;
        tokio::fs::try_exists(paths::resolve(&physical, js_trim(&merge_head)))
            .await
            .map_err(|_| {
                command_error(
                    "GitVcsDriver.commit.mergeHead",
                    "git commit",
                    cwd,
                    "Could not check whether a merge is in progress.",
                )
            })
    }

    async fn index_entries(
        &self,
        root: &Path,
        cancel: &CancellationToken,
    ) -> Result<IndexEntries, DriverError> {
        let call = Call::new(
            "GitVcsDriver.commit.snapshotIndex",
            root,
            ["ls-files", "--stage", "-z"],
        )
        .max_output(usize::MAX);
        Ok(IndexEntries::parse(&self.stdout(call, cancel).await?))
    }

    async fn head_oid(
        &self,
        cwd: &Path,
        cancel: &CancellationToken,
    ) -> Result<String, DriverError> {
        let call = Call::new(
            "GitVcsDriver.commit.snapshotIndex",
            cwd,
            ["rev-parse", "--verify", "--quiet", "HEAD"],
        )
        .allow_failure();
        Ok(js_trim(&self.stdout(call, cancel).await?).to_owned())
    }

    /// A failed `git commit` rolls back its own index lock. Staging into the real index beforehand
    /// needs the same, or a rejected commit replaces what the user had staged.
    async fn snapshot_index(
        &self,
        cwd: &Path,
        cancel: &CancellationToken,
    ) -> Result<IndexSnapshot, DriverError> {
        const OPERATION: &str = "GitVcsDriver.commit.snapshotIndex";
        let failed = |_: std::io::Error| {
            command_error(
                OPERATION,
                "git commit",
                cwd,
                "Could not save the Git index before staging the commit.",
            )
        };
        let location = self
            .git_paths(OPERATION, cwd, &["index"], cancel)
            .await?
            .concat();
        let physical = canonical(cwd).await.map_err(failed)?;
        let link = paths::resolve(&physical, &location);
        let has_index = tokio::fs::try_exists(&link).await.map_err(failed)?;
        let index = match (has_index, link.parent(), link.file_name()) {
            (false, Some(parent), Some(name)) => {
                canonical(parent).await.map_err(failed)?.join(name)
            }
            _ => canonical(&link).await.map_err(failed)?,
        };
        let parent = index.parent().unwrap_or(&physical);
        let directory = scratch_directory(Some(parent)).map_err(failed)?;
        let backup = directory.path().join("index");
        let env = index_env(&backup);
        if has_index {
            copy_index(&index, &backup).await.map_err(failed)?;
        } else {
            // A repository that never staged anything has no index; an empty one is the same.
            let call = Call::new(OPERATION, cwd, ["read-tree", "--empty"]).env(&env);
            self.run(call, cancel).await?;
        }
        // A split index only points at its base, which staging may expire.
        let call = Call::new(
            OPERATION,
            cwd,
            [
                "-c",
                "core.splitIndex=false",
                "update-index",
                "--no-split-index",
            ],
        )
        .env(&env);
        self.run(call, cancel).await?;
        let head = self.head_oid(cwd, cancel).await?;
        // The rename replaces the whole index, so it is compared and patched from the root.
        let top = Call::new(OPERATION, cwd, ["rev-parse", "--show-toplevel"]);
        let top = self.stdout(top, cancel).await?;
        Ok(IndexSnapshot {
            cwd: cwd.to_path_buf(),
            root: PathBuf::from(top.strip_suffix('\n').unwrap_or(&top)),
            index,
            backup,
            head,
            staged: None,
            _directory: directory,
        })
    }

    /// Best effort: a failure is logged and the commit's own error is what the caller sees.
    async fn restore_index(&self, snapshot: IndexSnapshot, cancel: &CancellationToken) {
        let restore = async {
            let _lock = IndexLock::acquire(&snapshot.index)?;
            // The index belongs to whatever is checked out now; a stale one would undo a switch.
            if self.head_oid(&snapshot.cwd, cancel).await? != snapshot.head {
                return Ok(());
            }
            if let Some(staged) = &snapshot.staged {
                // Git unlocks the index while pre-commit runs; entries others staged stay.
                let current = self.index_entries(&snapshot.root, cancel).await?;
                let mut records = String::new();
                let added = current
                    .order
                    .iter()
                    .filter(|path| staged.get(path).is_none());
                for path in staged.order.iter().chain(added) {
                    let (now, before) = (current.get(path), staged.get(path));
                    if now == before {
                        continue;
                    }
                    // Mode 0 removes the path; any full-length object id is accepted with it.
                    let oid = now.or(before).and_then(|entry| entry.split(' ').nth(1));
                    records.push_str("0 ");
                    records.push_str(oid.unwrap_or(""));
                    records.push('\t');
                    records.push_str(path);
                    records.push('\0');
                    records.push_str(now.unwrap_or(""));
                }
                if !records.is_empty() {
                    let call = Call::new(
                        "GitVcsDriver.commit.snapshotIndex",
                        &snapshot.root,
                        [
                            "-c",
                            "core.splitIndex=false",
                            "update-index",
                            "-z",
                            "--index-info",
                        ],
                    )
                    .env(&index_env(&snapshot.backup))
                    .stdin(records);
                    self.run(call, cancel).await?;
                }
            }
            tokio::fs::rename(&snapshot.backup, &snapshot.index).await?;
            Ok::<_, Box<dyn std::error::Error + Send + Sync>>(())
        };
        if let Err(error) = restore.await {
            tracing::warn!(%error, "could not restore the index after a failed commit");
        }
    }

    /// Brings the real index up to date after `commit --only`, which commits from a temporary one.
    /// `true` when that could not be done completely.
    async fn sync_selected_index(
        &self,
        cwd: &Path,
        selection: &Selection,
        created: bool,
        commit_sha: &str,
        parent: Option<&str>,
        cancel: &CancellationToken,
    ) -> Result<bool, DriverError> {
        const OPERATION: &str = "GitVcsDriver.commit.syncSelectedIndex";
        let reset = |specs: &Pathspecs, env: Option<&EnvChanges>| {
            // The real index still references its shared base until the scratch one is published.
            let config: &[&str] = if env.is_some() {
                &["-c", "splitIndex.sharedIndexExpire=never"]
            } else {
                &[]
            };
            Call::new(
                OPERATION,
                cwd,
                config.iter().chain(&["reset", "--quiet", "HEAD"]),
            )
            .args_from(&specs.args)
            .maybe_stdin(specs.stdin.as_deref())
            .env(env.map_or(&[][..], Vec::as_slice))
        };
        if !created {
            self.run(reset(&selection.specs, None), cancel).await?;
            return Ok(false);
        }
        // Excluded entries that already differed from the parent stay as they are in the real
        // index, even if a hook committed another version.
        let base = match parent {
            Some(parent) => parent.to_owned(),
            None => self.empty_tree(cwd, cancel).await?,
        };
        let names = |operation: &'static str, cached: &[&str], from: &str, to: Option<&str>| {
            Call::new(
                operation,
                cwd,
                COMMIT_DIFF
                    .iter()
                    .chain(cached)
                    .chain(&["--name-only", "--no-renames", "-z"])
                    .copied()
                    .chain([from])
                    .chain(to)
                    .chain(["--"]),
            )
            .truncate_at(METADATA_MAX_OUTPUT_BYTES)
        };
        let committed = self
            .run(
                names(
                    "GitVcsDriver.commit.committedPaths",
                    &[],
                    &base,
                    Some(commit_sha),
                ),
                cancel,
            )
            .await?;
        let selected: HashSet<&str> = selection.file_paths.iter().map(String::as_str).collect();
        let is_selected = |path: &str| {
            selected.contains(path) || parents(path).any(|parent| selected.contains(parent))
        };
        let committed_stdout = committed.stdout.clone();
        let extra: Vec<&str> = nul_paths(&committed_stdout, committed.stdout_truncated)
            .into_iter()
            .filter(|path| !is_selected(path))
            .collect();
        if extra.is_empty() {
            self.run(reset(&selection.specs, None), cancel).await?;
            return Ok(committed.stdout_truncated);
        }

        let failed = |_: std::io::Error| {
            command_error(
                OPERATION,
                "git reset",
                cwd,
                "Could not lock or update the Git index after the partial commit.",
            )
        };
        let location = self
            .git_paths(OPERATION, cwd, &["index"], cancel)
            .await?
            .concat();
        let physical = canonical(cwd).await.map_err(failed)?;
        let index = canonical(&paths::resolve(&physical, &location))
            .await
            .map_err(failed)?;
        let directory =
            scratch_directory(Some(index.parent().unwrap_or(&physical))).map_err(failed)?;
        let copy = directory.path().join("index");
        // Git owns writes to the scratch index; the real lock is held from the snapshot until it
        // is installed.
        let _lock = IndexLock::acquire(&index).map_err(failed)?;
        copy_index(&index, &copy).await.map_err(failed)?;
        let env = index_env(&copy);
        let truncated = async {
            let call = Call::new(
                "GitVcsDriver.commit.checkHead",
                cwd,
                ["rev-parse", "--verify", "HEAD"],
            );
            let current = js_trim(&self.stdout(call, cancel).await?).to_owned();
            let mut advanced = String::new();
            if current != commit_sha {
                let call = Call::new(
                    "GitVcsDriver.commit.checkAncestry",
                    cwd,
                    ["merge-base", "--is-ancestor", commit_sha, &current],
                )
                .allow_failure();
                if self.run(call, cancel).await?.exit_code != 0 {
                    self.run(reset(&selection.specs, Some(&env)), cancel)
                        .await?;
                    return Ok(false);
                }
                let call = names(
                    "GitVcsDriver.commit.advancedPaths",
                    &[],
                    commit_sha,
                    Some(&current),
                );
                let output = self.run(call, cancel).await?;
                if output.stdout_truncated {
                    self.run(reset(&selection.specs, Some(&env)), cancel)
                        .await?;
                    return Ok(true);
                }
                advanced = output.stdout;
            }
            let call = names(
                "GitVcsDriver.commit.stagedPaths",
                &["--cached"],
                &base,
                None,
            )
            .env(&env);
            let staged = self.run(call, cancel).await?;
            if staged.stdout_truncated {
                self.run(reset(&selection.specs, Some(&env)), cancel)
                    .await?;
                return Ok(true);
            }
            let excluded: HashSet<&str> = nul_paths(&staged.stdout, false)
                .into_iter()
                .filter(|path| !is_selected(path))
                .chain(nul_paths(&advanced, false))
                .collect();
            let excluded_directories: HashSet<&str> =
                excluded.iter().flat_map(|path| parents(path)).collect();
            // A hook can replace a directory with a file, or the reverse.
            let mut all = selection.file_paths.clone();
            all.extend(
                extra
                    .iter()
                    .filter(|path| {
                        !excluded.contains(*path)
                            && !excluded_directories.contains(*path)
                            && !parents(path).any(|parent| excluded.contains(parent))
                    })
                    .map(|path| (*path).to_owned()),
            );
            let specs = pathspecs(&all, selection.from_stdin);
            self.run(reset(&specs, Some(&env)), cancel).await?;
            Ok::<_, DriverError>(false)
        }
        .await?;
        tokio::fs::rename(&copy, &index).await.map_err(failed)?;
        Ok(committed.stdout_truncated || truncated)
    }

    /// What a pull request's text is written from: the commits and changes since `base_ref`.
    ///
    /// # Errors
    /// If git fails.
    pub async fn read_range_context(
        &self,
        cwd: &Path,
        base_ref: &str,
        cancel: &CancellationToken,
    ) -> Result<RangeContext, DriverError> {
        let two_dots = format!("{base_ref}..HEAD");
        let three_dots = format!("{base_ref}...HEAD");
        let log = Call::new(
            "GitVcsDriver.readRangeContext.log",
            cwd,
            [
                "log",
                "--oneline",
                "--no-color",
                "--no-decorate",
                "--no-show-signature",
                "--encoding=UTF-8",
                "--end-of-options",
                &two_dots,
            ],
        )
        .truncate_at(RANGE_SUMMARY_MAX_OUTPUT_BYTES);
        let stat = Call::new(
            "GitVcsDriver.readRangeContext.diffStat",
            cwd,
            COMMIT_DIFF
                .iter()
                .chain(&["--stat", "--no-color", "--end-of-options", &three_dots]),
        )
        .truncate_at(RANGE_SUMMARY_MAX_OUTPUT_BYTES);
        let patch = Call::new(
            "GitVcsDriver.readRangeContext.diffPatch",
            cwd,
            COMMIT_DIFF.iter().chain(&[
                "--no-color",
                "--submodule=short",
                "--patch",
                "--minimal",
                "--end-of-options",
                &three_dots,
            ]),
        )
        .truncate_at(RANGE_PATCH_MAX_OUTPUT_BYTES);
        let (log, stat, patch) = tokio::try_join!(
            self.run(log, cancel),
            self.run(stat, cancel),
            self.run(patch, cancel)
        )?;
        Ok(RangeContext {
            commit_summary: log.marked(),
            diff_summary: stat.marked(),
            diff_patch: collapse_binary_patches(patch.marked()),
        })
    }
}

/// Removes leading lines holding only spaces and tabs.
pub(crate) fn without_leading_blank_lines(text: &str) -> &str {
    let mut rest = text;
    while let Some((line, after)) = rest.split_once('\n') {
        if !trim_ascii(line).is_empty() || line.contains(['\r', '\x0b', '\x0c']) {
            break;
        }
        rest = after;
    }
    rest
}
