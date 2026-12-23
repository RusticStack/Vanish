//! The diff preview: what is uncommitted, what the branch changed, or one commit.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use tokio::sync::Semaphore;
use tokio_util::sync::CancellationToken;

use super::commits::{BaseBranches, Comparison, commit_error};
use super::fingerprint::{Cache, Options, Stats};
use super::patch::{appended_files, diff_hash, parse_numstat, section_names_file, split_patch};
use super::types::{
    ChangeType, CompletionMode, FileSelector, PreviewInput, PreviewResult, ReviewSource, SourceKind,
};
use super::untracked::{METADATA_MAX_OUTPUT_BYTES, UntrackedIndex};
use crate::binary_format::collapse_binary_patches;
use crate::commit::canonical;
use crate::error::GitCommandError;
use crate::exec::{Call, CommitDriver, DriverError, Output, is_unborn_head};
use crate::git::EnvChanges;
use crate::paths;
use crate::repo;
use crate::text::{js_trim, utf16_len};

const PATCH_MAX_OUTPUT_BYTES: usize = 120_000;
const FILE_MAX_OUTPUT_BYTES: usize = 1024 * 1024;
const TRACKED_CAPACITY: usize = 16;
const TRACKED_TTL: Duration = Duration::from_secs(30);
/// Queued previews leave the other half of the shared slots to interactive commands.
const REVIEW_PROCESSES: usize = 4;
/// Keeps a file group's pathspecs below Windows' command-line limit.
const GROUP_PATHSPEC_UNITS: usize = 8_000;

/// Client patch parsers need `a/` and `b/`, blank context lines and submodule summaries, whatever
/// the user's config says.
const DIFF_ARGS: [&str; 14] = [
    "-c",
    "core.fsmonitor=false",
    "-c",
    "core.untrackedCache=false",
    "-c",
    "diff.suppressBlankEmpty=false",
    "diff",
    "--find-renames",
    "--no-color",
    "--no-ext-diff",
    "--no-textconv",
    "--submodule=short",
    "--src-prefix=a/",
    "--dst-prefix=b/",
];

/// The server's own files, which a diff never shows even when a workspace holds them.
#[derive(Debug, Clone, Default)]
pub struct ProtectedPaths {
    pub state_dir: PathBuf,
    pub secrets_dir: PathBuf,
}

impl ProtectedPaths {
    pub(super) async fn contains(&self, target: &Path) -> bool {
        if target.starts_with("/dev/fd") {
            return true;
        }
        let secrets = paths::real_path(&self.secrets_dir).await;
        if !self.secrets_dir.as_os_str().is_empty() && paths::is_within(&secrets, target) {
            return true;
        }
        let state = paths::real_path(&self.state_dir).await;
        !self.state_dir.as_os_str().is_empty()
            && target.parent().is_some_and(|parent| {
                paths::is_within(&state, parent) && paths::is_within(parent, &state)
            })
            && target
                .file_name()
                .is_some_and(|name| name.to_string_lossy().contains(".sqlite"))
    }
}

/// The work tree a preview reads.
#[derive(Debug, Clone)]
pub(super) struct Resolved {
    pub root: PathBuf,
    pub current_branch: Option<String>,
}

#[derive(Debug, Clone, Default)]
struct TrackedDiff {
    stdout: String,
    truncated: bool,
    /// `None` when the file list is only partial.
    stats: Option<Stats>,
}

impl TrackedDiff {
    fn empty() -> Self {
        Self {
            stats: Some(Stats::default()),
            ..Self::default()
        }
    }
}

/// A tracked-only read, kept so the complete read that follows adds only the untracked files.
struct Tracked {
    token: String,
    key: String,
    expires: Instant,
    repository: Resolved,
    comparison: Comparison,
    dirty: TrackedDiff,
    base: TrackedDiff,
}

/// Review diffs over the user's git.
pub struct Reviewer<B> {
    pub(super) driver: CommitDriver,
    pub(super) bases: B,
    pub(super) protected: ProtectedPaths,
    tracked: Mutex<VecDeque<Tracked>>,
}

impl<B> std::fmt::Debug for Reviewer<B> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Reviewer").finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    Patch,
    Metadata,
    /// The bounded patch without statistics: a numstat of a large tree costs seconds.
    Partial,
}

/// One preview request.
struct Read<'a> {
    driver: &'a CommitDriver,
    cwd: PathBuf,
    input: &'a PreviewInput,
    group: &'a [FileSelector],
    path_args: Vec<String>,
    patch_limit: usize,
    cache: tokio::sync::Mutex<Cache>,
}

fn pathspecs<'a>(files: impl IntoIterator<Item = &'a FileSelector>) -> Vec<String> {
    files
        .into_iter()
        .flat_map(|file| {
            std::iter::once(&file.path)
                .chain(file.previous_path.as_ref().filter(|path| !path.is_empty()))
        })
        .map(|path| format!(":(top,literal){path}"))
        .collect()
}

fn selectors_disagree(cwd: &str) -> DriverError {
    GitCommandError {
        command: "git diff".to_owned(),
        ..GitCommandError::new(
            "GitVcsDriver.getReviewDiffPreview",
            Path::new(cwd),
            "Review source selectors must agree.",
        )
    }
    .into()
}

/// The time now as JavaScript's `toISOString` prints it.
fn now() -> String {
    let since = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    iso_8601(since.as_millis() as u64)
}

fn iso_8601(millis: u64) -> String {
    let (seconds, millis) = (millis / 1000, millis % 1000);
    let (days, rest) = (seconds / 86_400, seconds % 86_400);
    // Days since 0000-03-01, in the 400-year cycle of the Gregorian calendar.
    let z = days + 719_468;
    let era = z / 146_097;
    let day_of_era = z % 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted_month = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * shifted_month + 2) / 5 + 1;
    let month = if shifted_month < 10 {
        shifted_month + 3
    } else {
        shifted_month - 9
    };
    let year = year_of_era + era * 400 + u64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{millis:03}Z",
        rest / 3600,
        rest / 60 % 60,
        rest % 60
    )
}

fn empty_result(input: &PreviewInput, sources: Vec<ReviewSource>) -> PreviewResult {
    PreviewResult {
        cwd: input.cwd.clone(),
        generated_at: now(),
        sources,
        incomplete: false,
        completion_token: None,
        completion_mode: None,
    }
}

fn tracked_key(input: &PreviewInput) -> String {
    format!(
        "{:?}",
        (
            &input.cwd,
            &input.base_ref,
            input.source_kind,
            input.ignore_whitespace,
            input.metadata_only,
            input.include_file_fingerprints
        )
    )
}

impl Read<'_> {
    fn diff_args(&self, commit: bool) -> Vec<&'static str> {
        let mut args = DIFF_ARGS.to_vec();
        if commit {
            args.push("--ignore-submodules=none");
        }
        if self.input.ignore_whitespace {
            args.push("--ignore-all-space");
        }
        args
    }

    /// Stats print full ids and so do fingerprinted file-read patches, so the confirmation
    /// compares whole ids, never prefixes.
    fn patch_args(&self) -> &'static [&'static str] {
        if self.input.file.is_some() && self.input.include_file_fingerprints {
            &["--patch", "--full-index"]
        } else {
            &["--patch"]
        }
    }

    fn call(&self, operation: &'static str, args: Vec<&str>, env: Option<&EnvChanges>) -> Call {
        Call::new(operation, &self.cwd, args)
            .args_from(&self.path_args)
            .env(env.map_or(&[][..], Vec::as_slice))
    }

    fn options<'a>(
        &'a self,
        compares_worktree: bool,
        probe_eol: bool,
        env: Option<&'a EnvChanges>,
    ) -> Options<'a> {
        Options {
            cwd: &self.cwd,
            compares_worktree,
            probe_eol,
            env,
        }
    }

    async fn fingerprinted(
        &self,
        stdout: &str,
        options: Options<'_>,
        cancel: &CancellationToken,
    ) -> Result<Stats, DriverError> {
        let parsed = parse_numstat(stdout);
        if !self.input.include_file_fingerprints {
            return Ok(Stats::plain(parsed.files));
        }
        let file_read = self.input.file.as_ref().map(|_| self.group.len());
        let mut cache = self.cache.lock().await;
        self.driver
            .attach_fingerprints(&mut cache, &parsed, &options, file_read, cancel)
            .await
    }

    /// The statistics against `reference`, and the ref they were read against.
    async fn stats(
        &self,
        reference: &str,
        env: Option<&EnvChanges>,
        probe_eol: bool,
        cancel: &CancellationToken,
    ) -> Result<(String, Stats), DriverError> {
        let call = |operation: &'static str, reference: &str| {
            let mut args = self.diff_args(false);
            args.extend(["--raw", "--no-abbrev", "--numstat", "-z", reference, "--"]);
            self.call(operation, args, env)
                .max_output(METADATA_MAX_OUTPUT_BYTES)
        };
        let output = self
            .driver
            .run(
                call("GitVcsDriver.getReviewDiffPreview.stat", reference).allow_failure(),
                cancel,
            )
            .await?;
        if output.exit_code == 0 {
            let stats = self
                .fingerprinted(&output.stdout, self.options(true, probe_eol, env), cancel)
                .await?;
            return Ok((reference.to_owned(), stats));
        }
        if reference == "HEAD" && is_unborn_head(&output.stderr) {
            let empty = self.driver.empty_tree(&self.cwd, cancel).await?;
            let unborn = call("GitVcsDriver.getReviewDiffPreview.unbornStat", &empty);
            let stdout = self.driver.run(unborn, cancel).await?.stdout;
            let stats = self
                .fingerprinted(&stdout, self.options(true, probe_eol, env), cancel)
                .await?;
            return Ok((empty, stats));
        }
        Err(GitCommandError {
            command: "git diff --numstat".to_owned(),
            exit_code: Some(output.exit_code),
            ..GitCommandError::new(
                "GitVcsDriver.getReviewDiffPreview.stat",
                &self.cwd,
                "Could not read complete diff statistics.",
            )
        }
        .into())
    }

    /// The output limit can cut the last file. A group leaves that file out, unless it is the
    /// first one, which a read of it alone cuts at the same place.
    fn finish_patch(&self, mut output: Output) -> Output {
        let cut_line = output
            .stdout
            .rsplit('\n')
            .next()
            .unwrap_or_default()
            .to_owned();
        output.stdout = collapse_binary_patches(output.stdout);
        if !output.stdout_truncated || self.group.len() < 2 {
            return output;
        }
        let sections = split_patch(&output.stdout);
        if sections.len() < 2 && !"diff --git ".starts_with(&cut_line) {
            return output;
        }
        // A cut header line can be the second one of the file above, as in a type change.
        let drop = if cut_line.starts_with("diff --git ") {
            2
        } else {
            1
        };
        let whole = sections[..sections.len().saturating_sub(drop)].concat();
        output.stdout = whole;
        output.stdout_truncated = false;
        output
    }

    async fn patch(
        &self,
        reference: &str,
        env: Option<&EnvChanges>,
        allow_failure: bool,
        cancel: &CancellationToken,
    ) -> Result<Output, DriverError> {
        let mut args = self.diff_args(false);
        args.extend_from_slice(self.patch_args());
        args.extend([reference, "--"]);
        let mut call = self
            .call("GitVcsDriver.getReviewDiffPreview.patch", args, env)
            .stop_at(self.patch_limit);
        if allow_failure {
            call = call.allow_failure();
        }
        Ok(self.finish_patch(self.driver.run(call, cancel).await?))
    }

    /// Keeps a fingerprint only where the patch read after the stat shows the same content.
    async fn confirm(
        &self,
        mut stats: Stats,
        patch: &str,
        compares: Compares<'_>,
        cancel: &CancellationToken,
    ) -> Result<Stats, DriverError> {
        let shown = self.cache.lock().await.forget_if_shown(&stats.files, patch);
        if !shown {
            for file in &mut stats.files {
                file.fingerprint = None;
            }
            return Ok(stats);
        }
        let (after, env, worktree) = match compares {
            Compares::Worktree { reference, env } => (
                self.stats(reference, env, false, cancel).await?.1,
                env,
                true,
            ),
            Compares::Commits { parent, sha } => {
                (self.commit_stats(parent, sha, cancel).await?, None, false)
            }
        };
        let shown = self
            .driver
            .shown_by_patch(&self.options(worktree, false, env), &stats, patch, cancel)
            .await?;
        for (file, shown) in stats.files.iter_mut().zip(shown) {
            let confirmed = shown
                && after.files.iter().any(|next| {
                    next.path == file.path
                        && next.previous_path == file.previous_path
                        && next.fingerprint == file.fingerprint
                });
            if !confirmed {
                file.fingerprint = None;
            }
        }
        Ok(stats)
    }

    async fn commit_stats(
        &self,
        parent: &str,
        sha: &str,
        cancel: &CancellationToken,
    ) -> Result<Stats, DriverError> {
        let mut args = self.diff_args(true);
        args.extend(["--raw", "--no-abbrev", "--numstat", "-z", parent, sha, "--"]);
        let call = self
            .call("GitVcsDriver.getReviewDiffPreview.commitStat", args, None)
            .max_output(METADATA_MAX_OUTPUT_BYTES);
        let stdout = self.driver.run(call, cancel).await?.stdout;
        self.fingerprinted(&stdout, self.options(false, true, None), cancel)
            .await
    }

    async fn tracked(
        &self,
        reference: Option<&str>,
        env: Option<&EnvChanges>,
        mode: Mode,
        indexed: Option<&(String, Stats)>,
        cancel: &CancellationToken,
    ) -> Result<TrackedDiff, DriverError> {
        let Some(reference) = reference else {
            return Ok(TrackedDiff::empty());
        };
        if mode == Mode::Partial {
            let mut output = self.patch(reference, env, true, cancel).await?;
            if output.exit_code != 0 && reference == "HEAD" && is_unborn_head(&output.stderr) {
                let empty = self.driver.empty_tree(&self.cwd, cancel).await?;
                output = self.patch(&empty, env, true, cancel).await?;
            }
            if output.exit_code != 0 {
                return Err(GitCommandError {
                    command: "git diff --patch".to_owned(),
                    exit_code: Some(output.exit_code),
                    ..GitCommandError::new(
                        "GitVcsDriver.getReviewDiffPreview.patch",
                        &self.cwd,
                        "Could not read the diff.",
                    )
                }
                .into());
            }
            return Ok(TrackedDiff {
                stdout: output.stdout,
                truncated: output.stdout_truncated,
                stats: Some(Stats::default()),
            });
        }
        let (read_against, stats) = match indexed {
            Some((indexed_ref, stats))
                if env.is_none() && Some(indexed_ref.as_str()) == Some(reference) =>
            {
                (indexed_ref.clone(), stats.clone())
            }
            _ => self.stats(reference, env, true, cancel).await?,
        };
        if mode == Mode::Metadata || stats.files.is_empty() {
            return Ok(TrackedDiff {
                stats: Some(stats),
                ..TrackedDiff::default()
            });
        }
        let output = self.patch(&read_against, env, false, cancel).await?;
        let stats = if self.input.file.is_some() {
            let compares = Compares::Worktree {
                reference: &read_against,
                env,
            };
            self.confirm(stats, &output.stdout, compares, cancel)
                .await?
        } else {
            stats
        };
        Ok(TrackedDiff {
            stdout: output.stdout,
            truncated: output.stdout_truncated,
            stats: Some(stats),
        })
    }
}

/// What a confirmation reads again.
enum Compares<'a> {
    Worktree {
        reference: &'a str,
        env: Option<&'a EnvChanges>,
    },
    Commits {
        parent: &'a str,
        sha: &'a str,
    },
}

impl<B: BaseBranches> Reviewer<B> {
    #[must_use]
    pub fn new(driver: CommitDriver, bases: B, protected: ProtectedPaths) -> Self {
        let mut driver = driver;
        driver.gate = Some(Arc::new(Semaphore::new(REVIEW_PROCESSES)));
        Self {
            driver,
            bases,
            protected,
            tracked: Mutex::default(),
        }
    }

    pub(super) async fn repository(
        &self,
        cwd: &Path,
        needs_current_branch: bool,
        cancel: &CancellationToken,
    ) -> Result<Option<Resolved>, DriverError> {
        if !cwd.is_dir() {
            return Ok(None);
        }
        let found = match repo::detect_repository(&self.driver.git, cwd, cancel).await {
            Ok(found) => found,
            Err(crate::error::VcsError::Cancelled) => return Err(DriverError::Cancelled),
            Err(error) => {
                return Err(GitCommandError::new(
                    "GitVcsDriver.review.repository",
                    cwd,
                    error.detail(),
                )
                .into());
            }
        };
        let Some(found) = found else {
            return Ok(None);
        };
        let root = paths::resolve(
            canonical(cwd).await.unwrap_or_else(|_| cwd.to_path_buf()),
            &found.root_path,
        );
        let current_branch = if needs_current_branch {
            self.driver
                .current_branch("GitVcsDriver.review.currentBranch", cwd, cancel)
                .await?
        } else {
            None
        };
        Ok(Some(Resolved {
            root,
            current_branch,
        }))
    }

    /// The diffs of a checkout, of one commit, or of single files of either.
    ///
    /// # Errors
    /// If git fails or the request is inconsistent.
    pub async fn preview(
        &self,
        input: &PreviewInput,
        cancel: &CancellationToken,
    ) -> Result<PreviewResult, DriverError> {
        match &input.files {
            Some(files) => self.file_group(input, files, cancel).await,
            None => {
                let group = input.file.as_slice();
                self.read(input, group, None, cancel).await
            }
        }
    }

    /// Answers each file of a group as a read of that file alone would, leaving out any that needs
    /// one. Tracked files, untracked files and renames are read apart.
    async fn file_group(
        &self,
        input: &PreviewInput,
        files: &[FileSelector],
        cancel: &CancellationToken,
    ) -> Result<PreviewResult, DriverError> {
        let Some(kind) = files.first().map(|file| file.source_kind) else {
            return Ok(empty_result(input, Vec::new()));
        };
        if files.iter().any(|file| file.source_kind != kind) {
            return Err(selectors_disagree(&input.cwd));
        }
        let mut answer = empty_result(input, Vec::new());
        let repository = self
            .repository(Path::new(&input.cwd), false, cancel)
            .await?;
        let too_long = utf16_len(&pathspecs(files).join(" ")) > GROUP_PATHSPEC_UNITS;
        let Some(repository) = repository.filter(|_| !too_long) else {
            return Ok(answer);
        };

        struct Part {
            files: Vec<FileSelector>,
            tracked_only: bool,
            untracked: Option<Vec<String>>,
        }
        let part = |files: Vec<FileSelector>| Part {
            files,
            tracked_only: false,
            untracked: None,
        };
        let parts = if kind == SourceKind::Commit {
            vec![part(files.to_vec())]
        } else {
            let others: Vec<&FileSelector> = files
                .iter()
                .filter(|file| file.previous_path.is_none())
                .collect();
            let maybe_untracked: Vec<&FileSelector> = others
                .iter()
                .filter(|file| file.change_type != Some(ChangeType::Change))
                .copied()
                .collect();
            let listed = if maybe_untracked.is_empty() {
                Vec::new()
            } else {
                self.driver
                    .list_untracked(&repository.root, &pathspecs(maybe_untracked), true, cancel)
                    .await?
            };
            // `ls-files` lists a nested repository with a trailing slash; its diff path has none.
            let untracked = |file: &FileSelector| {
                listed
                    .iter()
                    .rev()
                    .find(|path| path.strip_suffix('/').unwrap_or(path) == file.path)
            };
            let (new, tracked): (Vec<&FileSelector>, Vec<&FileSelector>) = others
                .iter()
                .copied()
                .partition(|file| untracked(file).is_some());
            vec![
                Part {
                    files: tracked.into_iter().cloned().collect(),
                    tracked_only: true,
                    untracked: None,
                },
                Part {
                    untracked: Some(
                        others
                            .iter()
                            .filter_map(|file| untracked(file).cloned())
                            .collect(),
                    ),
                    ..part(new.into_iter().cloned().collect())
                },
                part(
                    files
                        .iter()
                        .filter(|file| file.previous_path.is_some())
                        .cloned()
                        .collect(),
                ),
            ]
        };

        for part in parts {
            let Some(first) = part.files.first() else {
                continue;
            };
            let request = PreviewInput {
                file: Some(first.clone()),
                files: None,
                tracked_only: part.tracked_only,
                ..input.clone()
            };
            let preview = self
                .read(&request, &part.files, part.untracked.as_deref(), cancel)
                .await?;
            let Some(shared) = preview.sources.into_iter().find(|s| s.kind == kind) else {
                continue;
            };
            let sections = split_patch(&shared.diff);
            for file in &part.files {
                let stat = shared.files.iter().flatten().find(|stat| {
                    stat.path == file.path && stat.previous_path == file.previous_path
                });
                // Without its index entry a changed file looks deleted here, and is untracked.
                let Some(stat) = stat.filter(|stat| {
                    file.change_type != Some(ChangeType::Change)
                        || stat.change_type != Some(ChangeType::Deleted)
                }) else {
                    continue;
                };
                let Some(section) = sections.iter().find(|s| section_names_file(s, stat)) else {
                    continue;
                };
                let files = vec![stat.clone()];
                answer.sources.push(ReviewSource {
                    diff: (*section).to_owned(),
                    diff_hash: hash(&repository.root, section, &files)?,
                    files: Some(files),
                    id: shared.id.clone(),
                    kind: shared.kind,
                    title: shared.title.clone(),
                    commit_subject: shared.commit_subject.clone(),
                    base_ref: shared.base_ref.clone(),
                    head_ref: shared.head_ref.clone(),
                    merge_base: shared.merge_base.clone(),
                    truncated: shared.truncated,
                    patches_deferred: shared.patches_deferred,
                });
            }
        }
        Ok(answer)
    }

    fn take_tracked(&self, input: &PreviewInput) -> Option<Tracked> {
        let token = input.completion_token.as_deref()?;
        if input.tracked_only {
            return None;
        }
        let mut tracked = self.tracked.lock().unwrap_or_else(PoisonError::into_inner);
        let at = tracked.iter().position(|entry| entry.token == token)?;
        // Taken once, so a later complete read always reads fresh.
        let entry = tracked.remove(at)?;
        (entry.key == tracked_key(input) && Instant::now() <= entry.expires).then_some(entry)
    }

    async fn read(
        &self,
        input: &PreviewInput,
        group: &[FileSelector],
        untracked: Option<&[String]>,
        cancel: &CancellationToken,
    ) -> Result<PreviewResult, DriverError> {
        let file = input.file.as_ref();
        if let (Some(kind), Some(file)) = (input.source_kind, file)
            && file.source_kind != kind
        {
            return Err(selectors_disagree(&input.cwd));
        }
        let kind = file.map(|file| file.source_kind).or(input.source_kind);
        let file_merge_base = file
            .filter(|file| file.source_kind == SourceKind::BranchRange)
            .and(input.merge_base.as_ref());
        let commit_sha = input.commit_sha.as_deref();
        let file_of_commit = file.is_some_and(|file| file.source_kind == SourceKind::Commit);
        let needs_current_branch = commit_sha.is_none()
            && !file_of_commit
            && kind != Some(SourceKind::WorkingTree)
            && file_merge_base.is_none();
        let reuses_tracked = file.is_none() && commit_sha.is_none();
        let mut tracked = if reuses_tracked {
            self.take_tracked(input)
        } else {
            None
        };
        let repository = match &tracked {
            Some(tracked) => Some(tracked.repository.clone()),
            None => {
                self.repository(Path::new(&input.cwd), needs_current_branch, cancel)
                    .await?
            }
        };
        let Some(repository) = repository else {
            return Ok(empty_result(input, Vec::new()));
        };
        let request = Read {
            driver: &self.driver,
            cwd: repository.root.clone(),
            input,
            group,
            path_args: pathspecs(group),
            patch_limit: if file.is_some() {
                FILE_MAX_OUTPUT_BYTES
            } else {
                PATCH_MAX_OUTPUT_BYTES
            },
            cache: tokio::sync::Mutex::new(Cache::new(group.len())),
        };

        if commit_sha.is_some() || file_of_commit {
            let valid = commit_sha
                .filter(|sha| !sha.is_empty())
                .filter(|_| file.is_none() || file_of_commit);
            let Some(sha) = valid else {
                return Err(commit_error(
                    &request.cwd,
                    "Selected commit request is invalid.",
                ));
            };
            return self.read_commit(&request, sha, cancel).await;
        }

        let dirty_ref = (kind != Some(SourceKind::BranchRange)).then_some("HEAD");
        let comparison = match &tracked {
            Some(tracked) => tracked.comparison.clone(),
            None if kind == Some(SourceKind::WorkingTree) => Comparison {
                base_ref: input.base_ref.clone(),
                merge_base: None,
            },
            None => match file_merge_base {
                Some(merge_base) => Comparison {
                    base_ref: input.base_ref.clone(),
                    merge_base: Some(merge_base.as_str().to_owned()),
                },
                None => {
                    self.merge_base(
                        &request.cwd,
                        repository.current_branch.as_deref(),
                        input.base_ref.as_deref(),
                        cancel,
                    )
                    .await?
                }
            },
        };
        let merge_base = comparison.merge_base.as_deref();

        // A file the preview did not list as new is stat-ed against the real index first.
        // `git diff` lists an indexed path as anything but deleted.
        let indexed_ref = if file.is_some()
            && !input.tracked_only
            && untracked.is_none()
            && group
                .iter()
                .all(|file| file.change_type.is_some_and(|kind| kind != ChangeType::New))
        {
            dirty_ref.or(merge_base)
        } else {
            None
        };
        let indexed_stats = match indexed_ref {
            Some(reference) => Some(request.stats(reference, None, true, cancel).await?),
            None => None,
        };
        let indexed = indexed_stats.as_ref().is_some_and(|(_, stats)| {
            group.iter().all(|selected| {
                stats.files.iter().any(|stat| {
                    stat.path == selected.path
                        && stat
                            .change_type
                            .is_some_and(|kind| kind != ChangeType::Deleted)
                })
            })
        });

        let index = if input.tracked_only || indexed {
            Some(UntrackedIndex::default())
        } else {
            let only = match group {
                [file] => Some(file.path.as_str()),
                _ => None,
            };
            self.driver
                .untracked_index(&request.cwd, &request.path_args, only, untracked, cancel)
                .await?
        };
        // Untracked files left out make the file list partial, so the bounded patch is sent
        // instead.
        let complete = index.as_ref().is_some_and(|index| !index.omitted);
        let env = index.as_ref().and_then(|index| index.env.as_ref());
        let mut unchanged = false;
        let (dirty, base) = match &tracked {
            // With no untracked files to add, the tracked read already is the complete diff.
            Some(tracked) if complete && env.is_none() => {
                unchanged = true;
                (tracked.dirty.clone(), tracked.base.clone())
            }
            _ => {
                let mode = if !complete {
                    Mode::Partial
                } else if input.metadata_only && file.is_none() {
                    Mode::Metadata
                } else {
                    Mode::Patch
                };
                let indexed_stats = indexed_stats.as_ref();
                let (mut dirty, mut base) = if merge_base == dirty_ref {
                    let both = request
                        .tracked(dirty_ref, env, mode, indexed_stats, cancel)
                        .await?;
                    (both.clone(), both)
                } else {
                    tokio::try_join!(
                        request.tracked(dirty_ref, env, mode, indexed_stats, cancel),
                        request.tracked(merge_base, env, mode, indexed_stats, cancel)
                    )?
                };
                if !complete {
                    for (reference, diff) in [(dirty_ref, &mut dirty), (merge_base, &mut base)] {
                        if reference.is_some() {
                            diff.stats = None;
                            diff.truncated = true;
                        }
                    }
                }
                (dirty, base)
            }
        };
        drop(index);
        if unchanged && input.completion_delta {
            return Ok(PreviewResult {
                completion_mode: Some(CompletionMode::Unchanged),
                ..empty_result(input, Vec::new())
            });
        }

        let mut completion_token = None;
        if input.tracked_only && reuses_tracked && dirty.stats.is_some() && base.stats.is_some() {
            let token = uuid::Uuid::new_v4().to_string();
            let mut kept = self.tracked.lock().unwrap_or_else(PoisonError::into_inner);
            kept.push_back(Tracked {
                token: token.clone(),
                key: tracked_key(input),
                expires: Instant::now() + TRACKED_TTL,
                repository: repository.clone(),
                comparison: comparison.clone(),
                dirty: dirty.clone(),
                base: base.clone(),
            });
            while kept.len() > TRACKED_CAPACITY {
                kept.pop_front();
            }
            completion_token = Some(token);
        }

        let deferred = input.metadata_only && file.is_none();
        let source = |id: &str,
                      kind: SourceKind,
                      title: String,
                      base_ref: Option<String>,
                      head_ref: Option<String>,
                      merge_base: Option<String>,
                      diff: TrackedDiff|
         -> Result<ReviewSource, DriverError> {
            let files = diff.stats.map(|stats| stats.files);
            Ok(ReviewSource {
                id: id.to_owned(),
                kind,
                title,
                commit_subject: None,
                base_ref,
                head_ref,
                merge_base,
                diff_hash: hash(&request.cwd, &diff.stdout, files.as_deref().unwrap_or(&[]))?,
                diff: diff.stdout,
                truncated: diff.truncated,
                patches_deferred: deferred && files.is_some(),
                files,
            })
        };
        let title = match comparison
            .base_ref
            .as_deref()
            .filter(|base| !base.is_empty())
        {
            Some(base_ref) => format!("Changes vs {base_ref}"),
            None => "Changes".to_owned(),
        };
        let mut sources = vec![
            source(
                "working-tree",
                SourceKind::WorkingTree,
                "Uncommitted".to_owned(),
                Some("HEAD".to_owned()),
                None,
                None,
                dirty,
            )?,
            source(
                "branch-range",
                SourceKind::BranchRange,
                title,
                comparison.base_ref.clone(),
                Some(
                    repository
                        .current_branch
                        .clone()
                        .unwrap_or_else(|| "HEAD".to_owned()),
                ),
                comparison.merge_base.clone(),
                base,
            )?,
        ];
        if let Some(wanted) = input.source_kind {
            sources.retain(|source| source.kind == wanted);
        }

        if input.completion_delta
            && deferred
            && let Some(tracked) = tracked.take()
            && let Some((appended, any)) = appended_sources(&tracked, &sources)
        {
            return Ok(PreviewResult {
                completion_mode: Some(if any {
                    CompletionMode::AppendFiles
                } else {
                    CompletionMode::Unchanged
                }),
                ..empty_result(input, if any { appended } else { Vec::new() })
            });
        }

        Ok(PreviewResult {
            incomplete: input.tracked_only,
            completion_token,
            ..empty_result(input, sources)
        })
    }

    async fn read_commit(
        &self,
        request: &Read<'_>,
        sha: &str,
        cancel: &CancellationToken,
    ) -> Result<PreviewResult, DriverError> {
        let input = request.input;
        let commit = self.review_commit(&request.cwd, sha, cancel).await?;
        let subject = self.commit_subject(&request.cwd, &commit.sha, cancel);
        let diff = async {
            let stats = request
                .commit_stats(&commit.parent, &commit.sha, cancel)
                .await?;
            let output = if input.metadata_only && input.file.is_none() {
                None
            } else {
                let mut args = request.diff_args(true);
                args.extend_from_slice(request.patch_args());
                args.extend([commit.parent.as_str(), commit.sha.as_str(), "--"]);
                let call = request
                    .call("GitVcsDriver.getReviewDiffPreview.commitPatch", args, None)
                    .truncate_at(request.patch_limit);
                Some(request.finish_patch(self.driver.run(call, cancel).await?))
            };
            let (patch, truncated) =
                output.map_or_else(Default::default, |o| (o.stdout, o.stdout_truncated));
            // Attributes and config can still change what git diffs between two fixed commits.
            let stats = if input.file.is_none() {
                stats
            } else {
                let compares = Compares::Commits {
                    parent: &commit.parent,
                    sha: &commit.sha,
                };
                request.confirm(stats, &patch, compares, cancel).await?
            };
            Ok::<_, DriverError>((patch, truncated, stats.files))
        };
        let (subject, (patch, truncated, files)) = tokio::try_join!(subject, diff)?;
        let subject = js_trim(&subject);
        Ok(empty_result(
            input,
            vec![ReviewSource {
                id: commit.sha.clone(),
                kind: SourceKind::Commit,
                title: format!("Commit {}", commit.sha.get(..7).unwrap_or(&commit.sha)),
                commit_subject: (!subject.is_empty()).then(|| subject.to_owned()),
                base_ref: Some(commit.parent.clone()),
                head_ref: Some(commit.sha.clone()),
                merge_base: None,
                diff_hash: hash(&request.cwd, &patch, &files)?,
                diff: patch,
                files: Some(files),
                truncated,
                patches_deferred: input.metadata_only && input.file.is_none(),
            }],
        ))
    }
}

/// Each source with only the files the complete read added; `None` when the tracked files
/// changed meanwhile.
fn appended_sources(
    tracked: &Tracked,
    sources: &[ReviewSource],
) -> Option<(Vec<ReviewSource>, bool)> {
    let mut any = false;
    let mut appended = Vec::with_capacity(sources.len());
    for source in sources {
        let previous = if source.kind == SourceKind::WorkingTree {
            &tracked.dirty
        } else {
            &tracked.base
        };
        let added = appended_files(&previous.stats.as_ref()?.files, source.files.as_ref()?)?;
        any |= !added.is_empty();
        appended.push(ReviewSource {
            files: Some(added),
            ..source.clone()
        });
    }
    Some((appended, any))
}

fn hash(cwd: &Path, diff: &str, files: &[super::types::FileStat]) -> Result<String, DriverError> {
    diff_hash(diff, files).map_err(|_| {
        GitCommandError {
            command: "crypto.digest SHA-256".to_owned(),
            ..GitCommandError::new(
                "GitVcsDriver.getReviewDiffPreview.hash",
                cwd,
                "Failed to hash review diff.",
            )
        }
        .into()
    })
}

#[cfg(test)]
mod tests {
    use super::iso_8601;

    #[test]
    fn prints_times_as_javascript_does() {
        assert_eq!(iso_8601(0), "1970-01-01T00:00:00.000Z");
        assert_eq!(iso_8601(951_827_696_007), "2000-02-29T12:34:56.007Z");
        assert_eq!(iso_8601(1_798_761_599_999), "2026-12-31T23:59:59.999Z");
    }
}
