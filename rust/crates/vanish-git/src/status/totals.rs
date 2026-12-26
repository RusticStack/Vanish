//! What the whole branch changes against its base: the working tree diffed against the merge
//! base, with untracked files added to a disposable index so their lines count.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use super::exec::{self, Call};
use super::local::METADATA_MAX_OUTPUT_BYTES;
use super::porcelain::parse_numstat;
use super::types::BranchChanges;
use super::{Bounded, CACHE_CAPACITY, Status, lock};
use crate::binary_format::is_binary_format;
use crate::checkpoint::index_file;
use crate::error::GitCommandError;
use crate::git::{WORKSPACE_HARDENED_CONFIG_ARGS, split_nul};
use crate::paths;

const UNTRACKED_MAX_FILES: usize = 5_000;
const UNTRACKED_MAX_BYTES: u64 = 256 * 1024 * 1024;
/// Git treats a buffer as binary only if a NUL byte sits in the first 8,000 bytes.
const GIT_BINARY_SNIFF_BYTES: usize = 8_000;
const PARALLEL_STAT_THRESHOLD: usize = 64;
const STAT_THREADS: usize = 4;
const RETRY_MIN: Duration = Duration::from_secs(60);
const RETRY_MAX: Duration = Duration::from_secs(30 * 60);

const OPERATION: &str = "GitVcsDriver.readBranchChangeTotals";

#[derive(Debug, Clone)]
struct Generation {
    roots: String,
    number: u64,
    /// The oldest generation whose roots are all still listed.
    kept_since: u64,
}

#[derive(Debug, Clone)]
struct Failure {
    /// The untracked roots, or the HEAD and merge base, that failed.
    key: String,
    count: u32,
    retry_at: Instant,
    detail: String,
}

struct Maps {
    sequence: u64,
    generations: Bounded<PathBuf, Generation>,
    /// Scans of untracked files that could not be counted.
    untracked: Bounded<PathBuf, Failure>,
    /// Diffs that failed.
    diffs: Bounded<PathBuf, Failure>,
}

pub(super) struct State(Mutex<Maps>);

impl State {
    pub(super) fn new() -> Self {
        Self(Mutex::new(Maps {
            sequence: 0,
            generations: Bounded::new(CACHE_CAPACITY),
            untracked: Bounded::new(CACHE_CAPACITY),
            diffs: Bounded::new(CACHE_CAPACITY),
        }))
    }
}

fn retry_delay(count: u32) -> Duration {
    RETRY_MIN
        .saturating_mul(2_u32.saturating_pow(count.saturating_sub(1)))
        .min(RETRY_MAX)
}

/// Whether every root that was scanned is still in `roots_key`.
fn includes(roots_key: &str, scanned: &str) -> bool {
    if scanned.is_empty() {
        return true;
    }
    let roots: HashSet<&str> = roots_key.split('\0').filter(|r| !r.is_empty()).collect();
    scanned.split('\0').all(|root| roots.contains(root))
}

/// The untracked roots one status listed.
pub(super) struct Roots {
    pub key: String,
    pub generation: u64,
}

pub(super) struct TotalsInput<'a> {
    pub cwd: &'a Path,
    pub branch: Option<&'a str>,
    pub roots: &'a [&'a str],
    pub roots_generation: u64,
    pub head: Option<&'a str>,
    /// The diff against HEAD the caller already has for this directory.
    pub working_tree: Option<(u64, u64)>,
    pub index: Option<&'a Path>,
    pub common_dir: Option<&'a Path>,
    pub lfs: Option<&'a Path>,
    pub relax_stat: bool,
    pub known_inputs: Option<&'a str>,
    pub known_config: Option<&'a str>,
    pub spec_merge_base: Option<(&'a str, &'a str)>,
    /// Output of `diff-index -M --raw --numstat -z <merge_base>` run speculatively in Wave 2.
    pub spec_tracked_diff: Option<(&'a str, &'a str, &'a str)>,
    pub known_deleted: Option<&'a str>,
    /// Output of `ls-files --others` started right after `status` returned.
    pub spec_listed: Option<Result<Vec<String>, String>>,
    /// Result of `branch_exists` started right after `status` returned.
    pub spec_branch_exists: Option<bool>,
}

enum Untracked {
    /// The index to diff with; `None` is the real one.
    Index(Option<(tempfile::TempDir, PathBuf)>),
    Unavailable(String),
}

fn scan_error(cwd: &Path, command: &str, detail: impl Into<String>) -> GitCommandError {
    GitCommandError {
        operation: OPERATION.to_owned(),
        command: command.to_owned(),
        cwd: cwd.to_string_lossy().into_owned(),
        detail: detail.into(),
        ..GitCommandError::default()
    }
}

/// Git trusts a racily clean entry against a newer index, so the copy keeps whole seconds.
/// Returns whether Git still needs to expand a possible split index.
fn copy_index(from: &Path, to: &Path) -> std::io::Result<bool> {
    let modified = std::fs::metadata(from)?.modified()?;
    let bytes = std::fs::read(from)?;
    let size = bytes.len() as u64;
    std::fs::write(to, &bytes)?;
    let seconds = modified
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs());
    let time: SystemTime = UNIX_EPOCH + Duration::from_secs(seconds);
    std::fs::File::options().write(true).open(to)?.set_times(
        std::fs::FileTimes::new()
            .set_accessed(time)
            .set_modified(time),
    )?;
    // The flags reader only accepts complete, non-split indexes. Check the bytes written,
    // since the real index can change between status and the copy.
    Ok(size > index_file::MAX_DIFF_BYTES || index_file::has_flagged_entries(&bytes).is_none())
}

/// Whether `config --list -z` enables anything that can change how Git diffs untracked files.
pub(super) fn config_allows_direct_untracked(config: &str) -> bool {
    for entry in config.split('\0').filter(|entry| !entry.is_empty()) {
        let (key, value) = match entry.split_once('\n') {
            Some((key, value)) => (key, Some(value)),
            None => (entry, None),
        };
        if key.starts_with("filter.") || key == "diff.external" {
            return false;
        }
        if key == "core.attributesfile" && value.is_some_and(|v| !v.is_empty()) {
            return false;
        }
        if key.starts_with("diff.")
            && (key.ends_with(".command") || key.ends_with(".textconv") || key.ends_with(".binary"))
        {
            return false;
        }
    }
    true
}

/// Whether `diff-index -M --raw --numstat -z` contains only additions and in-place modifications
/// (no deletions, type changes, conflicts, renames, or copies that could pair with untracked files).
fn raw_only_adds_or_modifies(output: &str) -> bool {
    let mut parts = output.split('\0');
    while let Some(part) = parts.next() {
        let Some(rest) = part.strip_prefix(':') else {
            continue;
        };
        let Some(status_field) = rest.split(' ').nth(4) else {
            return false;
        };
        if !matches!(status_field, "A" | "M") {
            return false;
        }
        // Skip the path that follows a `-z` raw header.
        if parts.next().is_none() {
            return false;
        }
    }
    true
}

/// Counts lines of a single untracked regular file exactly as `git diff-index --numstat` does
/// for an intent-to-add entry without attributes or filters.
fn count_file_lines(path: &Path) -> std::io::Result<u64> {
    use std::io::Read;

    let mut file = std::fs::File::open(path)?;
    let mut buf = [0_u8; 32 * 1024];
    let mut seen = 0_usize;
    let mut lines = 0_u64;
    let mut last = None;
    loop {
        let read = file.read(&mut buf)?;
        if read == 0 {
            break;
        }
        let chunk = &buf[..read];
        if seen < GIT_BINARY_SNIFF_BYTES {
            let sniff = &chunk[..chunk.len().min(GIT_BINARY_SNIFF_BYTES - seen)];
            if sniff.contains(&0) {
                return Ok(0);
            }
        }
        seen = seen.saturating_add(read);
        lines += chunk.iter().filter(|&&b| b == b'\n').count() as u64;
        last = chunk.last().copied();
    }
    if let Some(byte) = last
        && byte != b'\n'
    {
        lines += 1;
    }
    Ok(lines)
}

enum DirectUntracked {
    Counted(u64),
    OverBudget,
    Fallback,
}

fn direct_untracked_insertions(
    cwd: &Path,
    index: &Path,
    common_dir: &Path,
    candidates: &[String],
) -> DirectUntracked {
    if candidates.len() > UNTRACKED_MAX_FILES
        || candidates.iter().any(|path| {
            path.ends_with('/') || path == ".gitattributes" || path.ends_with("/.gitattributes")
        })
    {
        return DirectUntracked::Fallback;
    }
    let info_attributes = common_dir.join("info").join("attributes");
    match std::fs::metadata(&info_attributes) {
        Ok(meta) if meta.len() > 0 => return DirectUntracked::Fallback,
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(_) => return DirectUntracked::Fallback,
    }
    let Ok(index_bytes) = std::fs::read(index) else {
        return DirectUntracked::Fallback;
    };
    if index_bytes.len() as u64 > index_file::MAX_DIFF_BYTES
        || index_file::has_no_gitattributes(&index_bytes) != Some(true)
    {
        return DirectUntracked::Fallback;
    }
    // Check each directory above the untracked files (plus root) for `.gitattributes`.
    let mut dirs = HashSet::new();
    dirs.insert("");
    for path in candidates {
        let mut rest = path.as_str();
        while let Some((parent, _)) = rest.rsplit_once('/') {
            if !dirs.insert(parent) {
                break;
            }
            rest = parent;
        }
    }
    for dir in dirs {
        let attr_path = if dir.is_empty() {
            cwd.join(".gitattributes")
        } else {
            paths::resolve(cwd, dir).join(".gitattributes")
        };
        match std::fs::symlink_metadata(attr_path) {
            Ok(_) => return DirectUntracked::Fallback,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => return DirectUntracked::Fallback,
        }
    }

    // Stat all candidates (in parallel when large) to enforce regular-file check and byte budget.
    fn stat_candidate<'a>(cwd: &Path, path: &'a str) -> Result<Option<(u64, &'a str)>, ()> {
        match std::fs::symlink_metadata(paths::resolve(cwd, path)) {
            Ok(metadata) if metadata.is_file() && !metadata.file_type().is_symlink() => {
                Ok(Some((metadata.len(), path)))
            }
            Ok(_) => Err(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(_) => Err(()),
        }
    }
    let files: Result<Vec<(u64, &str)>, ()> = if candidates.len() >= PARALLEL_STAT_THRESHOLD {
        let chunk_size = candidates.len().div_ceil(STAT_THREADS);
        std::thread::scope(|scope| {
            let handles: Vec<_> = candidates
                .chunks(chunk_size)
                .map(|chunk| {
                    scope.spawn(move || {
                        let mut out = Vec::with_capacity(chunk.len());
                        for path in chunk {
                            if let Some(entry) = stat_candidate(cwd, path)? {
                                out.push(entry);
                            }
                        }
                        Ok(out)
                    })
                })
                .collect();
            let mut all = Vec::with_capacity(candidates.len());
            for handle in handles {
                all.extend(handle.join().map_err(|_| ())??);
            }
            Ok(all)
        })
    } else {
        let mut all = Vec::with_capacity(candidates.len());
        for path in candidates {
            match stat_candidate(cwd, path) {
                Ok(Some(entry)) => all.push(entry),
                Ok(None) => {}
                Err(()) => return DirectUntracked::Fallback,
            }
        }
        Ok(all)
    };
    let Ok(files) = files else {
        return DirectUntracked::Fallback;
    };
    let mut total_bytes = 0_u64;
    for &(size, _) in &files {
        total_bytes = total_bytes.saturating_add(size);
        if total_bytes > UNTRACKED_MAX_BYTES {
            return DirectUntracked::OverBudget;
        }
    }
    let count_one = |path: &str| -> Result<u64, ()> {
        if is_binary_format(path) {
            return Ok(0);
        }
        count_file_lines(&paths::resolve(cwd, path)).map_err(|_| ())
    };
    let sum: Result<u64, ()> = if files.len() >= PARALLEL_STAT_THRESHOLD {
        let chunk_size = files.len().div_ceil(STAT_THREADS);
        std::thread::scope(|scope| {
            let handles: Vec<_> = files
                .chunks(chunk_size)
                .map(|chunk| {
                    scope.spawn(move || {
                        let mut subtotal = 0_u64;
                        for &(_, path) in chunk {
                            subtotal += count_one(path)?;
                        }
                        Ok(subtotal)
                    })
                })
                .collect();
            let mut total = 0_u64;
            for handle in handles {
                total += handle.join().map_err(|_| ())??;
            }
            Ok(total)
        })
    } else {
        let mut total = 0_u64;
        for &(_, path) in &files {
            let Ok(lines) = count_one(path) else {
                return DirectUntracked::Fallback;
            };
            total += lines;
        }
        Ok(total)
    };
    match sum {
        Ok(total) => DirectUntracked::Counted(total),
        Err(()) => DirectUntracked::Fallback,
    }
}

/// The paths that fit the budget, smallest first so it does not depend on how names sort, and
/// whether any was left out.
fn fit_budget(cwd: &Path, candidates: Vec<String>) -> (Vec<String>, bool) {
    let stat_one = |path: String| match std::fs::symlink_metadata(paths::resolve(cwd, &path)) {
        Ok(metadata) if metadata.is_file() => Some((metadata.len(), path)),
        Ok(_) => Some((0, path)),
        // A path deleted since it was listed would fail the whole intent-to-add.
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(_) => Some((0, path)),
    };
    let mut sizes: Vec<(u64, String)> = if candidates.len() >= PARALLEL_STAT_THRESHOLD {
        let chunk_size = candidates.len().div_ceil(STAT_THREADS);
        std::thread::scope(|scope| {
            let handles: Vec<_> = candidates
                .chunks(chunk_size)
                .map(|chunk| {
                    let owned = chunk.to_vec();
                    scope.spawn(move || owned.into_iter().filter_map(stat_one).collect::<Vec<_>>())
                })
                .collect();
            let mut all = Vec::with_capacity(candidates.len());
            for handle in handles {
                if let Ok(part) = handle.join() {
                    all.extend(part);
                }
            }
            all
        })
    } else {
        candidates.into_iter().filter_map(stat_one).collect()
    };
    let total = sizes.len();
    sizes.sort_by_key(|(size, _)| *size);
    let mut bytes = 0_u64;
    let fitting: Vec<String> = sizes
        .into_iter()
        .take_while(|(size, _)| {
            bytes = bytes.saturating_add(*size);
            bytes <= UNTRACKED_MAX_BYTES
        })
        .map(|(_, path)| path)
        .collect();
    let omitted = fitting.len() < total;
    (fitting, omitted)
}

impl Status {
    pub(super) fn note_untracked_roots(&self, cwd: &Path, roots: &[&str]) -> Roots {
        let key = roots.join("\0");
        let mut maps = lock(&self.inner.totals.0);
        // Keep the backoff when roots are only added; a removed root may now count.
        if maps
            .untracked
            .get(cwd)
            .is_some_and(|failed| !includes(&key, &failed.key))
        {
            maps.untracked.remove(cwd);
        }
        if let Some(known) = maps.generations.get(cwd)
            && known.roots == key
        {
            let generation = known.number;
            return Roots { key, generation };
        }
        maps.sequence += 1;
        let number = maps.sequence;
        let kept_since = maps
            .generations
            .get(cwd)
            .filter(|known| includes(&key, &known.roots))
            .map_or(number, |known| known.kept_since);
        maps.generations.insert(
            cwd.to_path_buf(),
            Generation {
                roots: key.clone(),
                number,
                kept_since,
            },
        );
        Roots {
            key,
            generation: number,
        }
    }

    pub(super) fn totals_backing_off(&self, cwd: &Path, roots_key: &str) -> bool {
        lock(&self.inner.totals.0)
            .untracked
            .get(cwd)
            .is_some_and(|failed| {
                includes(roots_key, &failed.key) && Instant::now() < failed.retry_at
            })
    }

    async fn merge_base(
        &self,
        input: &TotalsInput<'_>,
        cancel: &CancellationToken,
    ) -> Result<(Option<String>, String), GitCommandError> {
        let cwd = input.cwd;
        let no_base = (None, "HEAD".to_owned());
        let base = match input.branch {
            Some(branch) => self
                .base_without_upstream_with(cwd, branch, true, input.known_inputs, cancel)
                .await
                .unwrap_or_default(),
            None => None,
        };
        let Some(base) = base else {
            return Ok(no_base);
        };
        if let Some((spec_ref, oid)) = input.spec_merge_base
            && spec_ref == base.comparison_ref
        {
            return Ok((Some(base.base_ref), oid.to_owned()));
        }
        let mb_key = match (input.common_dir, input.head) {
            (Some(common), Some(head_oid)) => {
                self.merge_base_cache_key(common, &base.comparison_ref, head_oid)
            }
            _ => None,
        };
        if let Some(oid) = mb_key.as_ref().and_then(|key| self.peek_merge_base(key)) {
            return Ok((Some(base.base_ref), oid));
        }
        let call = Call::new(
            "GitVcsDriver.resolveReviewMergeBase",
            cwd,
            [
                "merge-base",
                "--end-of-options",
                &base.comparison_ref,
                "HEAD",
            ],
        )
        .allow_failure();
        let mut failure = call.error(format!(
            "Could not find a common commit between '{}' and HEAD.",
            base.base_ref
        ));
        let result = call.run(self.git(), cancel).await?;
        let merge_base = result.stdout.trim();
        if result.exit_code == 0 && !merge_base.is_empty() {
            if let Some(key) = mb_key {
                self.store_merge_base(key, merge_base.to_owned());
            }
            return Ok((Some(base.base_ref), merge_base.to_owned()));
        }
        let head = Call::new(
            "GitVcsDriver.resolveReviewMergeBase.head",
            cwd,
            ["rev-parse", "--verify", "--quiet", "HEAD"],
        )
        .allow_failure()
        .run(self.git(), cancel)
        .await?;
        if head.exit_code != 0 {
            return Ok(no_base);
        }
        failure.exit_code = Some(result.exit_code);
        Err(failure)
    }

    /// A temporary index that lists the untracked files under `pathspecs` as intent-to-add.
    async fn untracked_index(
        &self,
        cwd: &Path,
        prelisted: Result<Vec<String>, String>,
        known_index: Option<&Path>,
        known_deleted: Option<&str>,
        cancel: &CancellationToken,
    ) -> Result<Untracked, GitCommandError> {
        let hardened = WORKSPACE_HARDENED_CONFIG_ARGS;
        let listed = match prelisted {
            Ok(listed) => listed,
            Err(detail) => {
                return Ok(Untracked::Unavailable(format!(
                    "Could not list untracked files: {detail}"
                )));
            }
        };
        if listed.is_empty() {
            return Ok(Untracked::Index(None));
        }
        if listed.len() > UNTRACKED_MAX_FILES {
            return Ok(Untracked::Unavailable(
                "Too many untracked files to count.".to_owned(),
            ));
        }
        let prepare_error = || scan_error(cwd, "git diff", "Could not prepare the review index.");
        let index = match known_index {
            Some(index) => index.to_path_buf(),
            None => {
                let output = Call::new(
                    "GitVcsDriver.readUnifiedWorkingTreeReviewDiff.indexPath",
                    cwd,
                    ["rev-parse", "--git-path", "index"],
                )
                .stdout(self.git(), cancel)
                .await?;
                paths::resolve(cwd, crate::git::chomp(&output))
            }
        };
        // Staged deletions never enter the index, so their worktree copies must not spend the
        // budget.
        let owned_deleted;
        let deleted_stdout = match known_deleted {
            Some(stdout) => stdout,
            None => {
                let args = hardened.into_iter().chain([
                    "diff",
                    "--cached",
                    "--no-renames",
                    "--name-only",
                    "--diff-filter=D",
                    "-z",
                    "HEAD",
                    "--",
                ]);
                owned_deleted = Call::new(
                    "GitVcsDriver.readUnifiedWorkingTreeReviewDiff.stagedDeletions",
                    cwd,
                    args,
                )
                .allow_failure()
                .max_output(METADATA_MAX_OUTPUT_BYTES)
                .run(self.git(), cancel)
                .await?;
                &owned_deleted.stdout
            }
        };
        let deleted: HashSet<&str> = deleted_stdout
            .split('\0')
            .filter(|p| !p.is_empty())
            .collect();
        let mut candidates = Vec::with_capacity(listed.len());
        for path in listed {
            if deleted.contains(path.as_str()) {
                continue;
            }
            // A nested repository (listed with a trailing slash) with no commits cannot be
            // indexed.
            if path.ends_with('/') {
                let head = Call::new(
                    "GitVcsDriver.readUnifiedWorkingTreeReviewDiff.nestedRepositoryHead",
                    &paths::resolve(cwd, &path),
                    ["rev-parse", "--verify", "--quiet", "HEAD"],
                )
                .allow_failure()
                .run(self.git(), cancel)
                .await?;
                if head.exit_code == 1 {
                    continue;
                }
            }
            candidates.push(path);
        }
        let owned_cwd = cwd.to_path_buf();
        let (fitting, omitted) =
            tokio::task::spawn_blocking(move || fit_budget(&owned_cwd, candidates))
                .await
                .map_err(|_| prepare_error())?;
        if omitted {
            return Ok(Untracked::Unavailable(
                "Untracked files are too large to count.".to_owned(),
            ));
        }
        if fitting.is_empty() {
            return Ok(Untracked::Index(None));
        }

        let directory = tempfile::Builder::new()
            .prefix(&format!("vanish-review-index-{}-", std::process::id()))
            .tempdir()
            .map_err(|_| prepare_error())?;
        let temporary = directory.path().join("index");
        let config: Vec<&str> = hardened
            .into_iter()
            .chain([
                "-c",
                "core.splitIndex=false",
                "-c",
                "splitIndex.sharedIndexExpire=never",
            ])
            .collect();
        let exists = tokio::fs::try_exists(&index)
            .await
            .map_err(|_| prepare_error())?;
        let expand = if exists {
            let (from, to) = (index.clone(), temporary.clone());
            tokio::task::spawn_blocking(move || copy_index(&from, &to))
                .await
                .map_err(|_| prepare_error())?
                .map_err(|_| prepare_error())?
        } else {
            let args = hardened.into_iter().chain(["read-tree", "--empty"]);
            Call::new("GitVcsDriver.review.emptyIndex", cwd, args)
                .env("GIT_INDEX_FILE", &temporary)
                .run(self.git(), cancel)
                .await?;
            true
        };
        if expand {
            let args = config
                .iter()
                .copied()
                .chain(["update-index", "--no-split-index"]);
            Call::new(
                "GitVcsDriver.readUnifiedWorkingTreeReviewDiff.expandSplitIndex",
                cwd,
                args,
            )
            .env("GIT_INDEX_FILE", &temporary)
            .run(self.git(), cancel)
            .await?;
        }
        let sparse = self.git_at_least(cwd, 34, cancel).await;
        let mut args = config;
        args.extend(["-c", "core.preloadIndex=false"]);
        // Sparse checkout refuses to add untracked files outside the cone. Turning it off instead
        // corrupts a sparse index's directory entries.
        if !sparse {
            args.extend(["-c", "core.sparseCheckout=false"]);
        }
        args.extend(["--literal-pathspecs", "add"]);
        if sparse {
            args.push("--sparse");
        }
        args.extend([
            "--intent-to-add",
            "--pathspec-from-file=-",
            "--pathspec-file-nul",
        ]);
        let mut input = fitting.join("\0");
        input.push('\0');
        let added = Call::new(
            "GitVcsDriver.readUnifiedWorkingTreeReviewDiff.addUntracked",
            cwd,
            args,
        )
        .env("GIT_INDEX_FILE", &temporary)
        .stdin(input)
        .allow_failure()
        .run(self.git(), cancel)
        .await?;
        // One listed path that vanished or became ignored since ls-files fails the whole add.
        if added.exit_code != 0 {
            return Ok(Untracked::Unavailable(
                "Untracked files changed while they were being counted.".to_owned(),
            ));
        }
        Ok(Untracked::Index(Some((directory, temporary))))
    }

    pub(super) async fn list_untracked(
        &self,
        cwd: &Path,
        roots: &[&str],
        cancel: &CancellationToken,
    ) -> Result<Vec<String>, String> {
        let pathspecs = untracked_pathspecs(roots);
        let args = WORKSPACE_HARDENED_CONFIG_ARGS
            .into_iter()
            .chain(["ls-files", "--others", "--exclude-standard", "-z", "--"])
            .chain(pathspecs.iter().map(String::as_str));
        Call::new("GitVcsDriver.review.listUntracked", cwd, args)
            .max_output(METADATA_MAX_OUTPUT_BYTES)
            .run(self.git(), cancel)
            .await
            .map(|output| {
                split_nul(&output.stdout, output.stdout_truncated)
                    .into_iter()
                    .map(str::to_owned)
                    .collect()
            })
            .map_err(|error| error.detail)
    }

    pub(super) async fn branch_change_totals(
        &self,
        mut input: TotalsInput<'_>,
        cancel: &CancellationToken,
    ) -> Result<BranchChanges, GitCommandError> {
        let cwd = input.cwd;
        // A failed scan keeps its backoff while every root it scanned is still untracked.
        let roots_key = input.roots.join("\0");
        let remembered = lock(&self.inner.totals.0).untracked.get(cwd).cloned();
        let untracked_backed_off = remembered.as_ref().is_some_and(|failed| {
            includes(&roots_key, &failed.key) && Instant::now() < failed.retry_at
        });
        let need_listed = !input.roots.is_empty() && !untracked_backed_off;
        let spec_listed = input.spec_listed.take();
        // Overlap `branch_exists`, `merge_base`, and listing untracked files.
        let (merge_base_res, exists_res, listed_res) = tokio::join!(
            self.merge_base(&input, cancel),
            async {
                match (input.branch, input.spec_branch_exists) {
                    (Some(_), Some(exists)) => Ok(exists),
                    (Some(branch), None) => self.branch_exists(cwd, branch, cancel).await,
                    (None, _) => Ok(true),
                }
            },
            async {
                if !need_listed {
                    return None;
                }
                match spec_listed {
                    Some(listed) => Some(listed),
                    None => Some(self.list_untracked(cwd, input.roots, cancel).await),
                }
            },
        );
        let (mut base_ref, mut merge_base) = merge_base_res?;
        // A rename after `git status` read HEAD moves the base config away, so the base was
        // guessed.
        if !exists_res? {
            (base_ref, merge_base) = (None, "HEAD".to_owned());
        }
        // Untracked files need counting. Otherwise the same base gives the same totals.
        if let Some((insertions, deletions)) = input.working_tree
            && input.roots.is_empty()
            && (merge_base == "HEAD" || Some(merge_base.as_str()) == input.head)
        {
            return Ok(BranchChanges {
                base_ref,
                insertions,
                deletions,
            });
        }
        // A moved HEAD or merge base skips the backoff and diffs again.
        let diff_key = input.head.map(|head| format!("{head}\0{merge_base}"));
        let previous_diff = lock(&self.inner.totals.0).diffs.get(cwd).cloned();
        if let Some(failed) = &previous_diff
            && Some(&failed.key) == diff_key.as_ref()
            && Instant::now() < failed.retry_at
        {
            return Err(scan_error(cwd, "git diff --numstat", failed.detail.clone()));
        }
        if untracked_backed_off && let Some(failed) = &remembered {
            return Err(scan_error(cwd, "git ls-files", failed.detail.clone()));
        }

        // Fast path: when we have a clean tracked diff vs `merge_base` (only A/M, no D/T/U/R/C),
        // no staged deletions, no diff/filter/attributes config, and no `.gitattributes`, count
        // untracked regular files directly in Rust and skip temp index + `git add --intent-to-add`.
        if let (Some(tracked_out), Some(Ok(listed)), Some(index), Some(common_dir), Some(config)) = (
            input
                .spec_tracked_diff
                .filter(|(mb, _, _)| *mb == merge_base)
                .map(|(_, _, out)| out),
            listed_res.as_ref(),
            input.index,
            input.common_dir,
            input.known_config,
        ) && input
            .known_deleted
            .is_some_and(|deleted| deleted.is_empty())
            && config_allows_direct_untracked(config)
            && raw_only_adds_or_modifies(tracked_out)
        {
            let owned_cwd = cwd.to_path_buf();
            let owned_index = index.to_path_buf();
            let owned_common = common_dir.to_path_buf();
            let owned_listed = listed.clone();
            let direct = tokio::task::spawn_blocking(move || {
                direct_untracked_insertions(&owned_cwd, &owned_index, &owned_common, &owned_listed)
            })
            .await;
            match direct {
                Ok(DirectUntracked::Counted(added_untracked)) => {
                    lock(&self.inner.totals.0).untracked.remove(cwd);
                    lock(&self.inner.totals.0).diffs.remove(cwd);
                    let (mut insertions, mut deletions) = (added_untracked, 0);
                    for stat in parse_numstat(tracked_out) {
                        insertions += stat.insertions;
                        deletions += stat.deletions;
                    }
                    return Ok(BranchChanges {
                        base_ref,
                        insertions,
                        deletions,
                    });
                }
                Ok(DirectUntracked::OverBudget) => {
                    let detail = "Untracked files are too large to count.".to_owned();
                    let mut maps = lock(&self.inner.totals.0);
                    if maps.generations.get(cwd).is_some_and(|latest| {
                        latest.kept_since <= input.roots_generation
                            && includes(&latest.roots, &roots_key)
                    }) {
                        let count = remembered
                            .filter(|failed| includes(&roots_key, &failed.key))
                            .map_or(1, |failed| failed.count + 1);
                        maps.untracked.insert(
                            cwd.to_path_buf(),
                            Failure {
                                key: roots_key,
                                count,
                                retry_at: Instant::now() + retry_delay(count),
                                detail: detail.clone(),
                            },
                        );
                    }
                    return Err(scan_error(cwd, "git ls-files", detail));
                }
                _ => {}
            }
        }

        // Status always lists untracked files, so no roots means there are none to scan.
        let untracked = match listed_res {
            Some(listed) => {
                self.untracked_index(cwd, listed, input.index, input.known_deleted, cancel)
                    .await?
            }
            None => Untracked::Index(None),
        };
        let index = match untracked {
            Untracked::Index(index) => index,
            Untracked::Unavailable(detail) => {
                let mut maps = lock(&self.inner.totals.0);
                // A listing that overlapped a removed root is stale, even if the root came back.
                if maps.generations.get(cwd).is_some_and(|latest| {
                    latest.kept_since <= input.roots_generation
                        && includes(&latest.roots, &roots_key)
                }) {
                    let count = remembered
                        .filter(|failed| includes(&roots_key, &failed.key))
                        .map_or(1, |failed| failed.count + 1);
                    maps.untracked.insert(
                        cwd.to_path_buf(),
                        Failure {
                            key: roots_key,
                            count,
                            retry_at: Instant::now() + retry_delay(count),
                            detail: detail.clone(),
                        },
                    );
                }
                return Err(scan_error(cwd, "git ls-files", detail));
            }
        };
        lock(&self.inner.totals.0).untracked.remove(cwd);

        let poll_stat: &[&str] = if input.relax_stat {
            &["-c", "core.checkStat=minimal"]
        } else {
            &[]
        };
        let read = |revision: &str| {
            // Plumbing: porcelain diff refreshes and rewrites the real index.
            let args = WORKSPACE_HARDENED_CONFIG_ARGS
                .into_iter()
                .chain(poll_stat.iter().copied())
                .chain(["diff-index", "-M", "--numstat", "-z", revision, "--"]);
            let mut call = Call::new(OPERATION, cwd, args)
                .allow_failure()
                .max_output(METADATA_MAX_OUTPUT_BYTES);
            if let Some(lfs) = input.lfs {
                call = call.config("lfs.storage", lfs);
            }
            if let Some((_, path)) = &index {
                call = call.env("GIT_INDEX_FILE", path);
            }
            call.run(self.git(), cancel)
        };
        let mut result = match read(&merge_base).await {
            Ok(result) => result,
            Err(error) => {
                if let Some(key) = diff_key {
                    let count = previous_diff
                        .filter(|failed| failed.key == key)
                        .map_or(1, |failed| failed.count + 1);
                    lock(&self.inner.totals.0).diffs.insert(
                        cwd.to_path_buf(),
                        Failure {
                            key,
                            count,
                            retry_at: Instant::now() + retry_delay(count),
                            detail: error.detail.clone(),
                        },
                    );
                }
                return Err(error);
            }
        };
        lock(&self.inner.totals.0).diffs.remove(cwd);
        if result.exit_code != 0
            && merge_base == "HEAD"
            && exec::is_unborn_head_stderr(&result.stderr)
        {
            let empty = self.empty_tree(cwd, cancel).await?;
            result = read(&empty).await?;
        }
        if result.exit_code != 0 {
            return Err(GitCommandError {
                exit_code: Some(result.exit_code),
                ..scan_error(cwd, "git diff --numstat", "Could not read Changes totals.")
            });
        }
        let (mut insertions, mut deletions) = (0, 0);
        for stat in parse_numstat(&result.stdout) {
            insertions += stat.insertions;
            deletions += stat.deletions;
        }
        Ok(BranchChanges {
            base_ref,
            insertions,
            deletions,
        })
    }
}

fn untracked_pathspecs(roots: &[&str]) -> Vec<String> {
    // Bound pathspec matching work and stay below Windows' command-line limit.
    let length: usize = roots.iter().map(|r| exec::utf16_len(r) + 16).sum();
    if roots.len() <= 128 && length < 8_000 {
        roots
            .iter()
            .map(|root| format!(":(top,literal){root}"))
            .collect()
    } else {
        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn line_counter_matches_git_numstat_rules() {
        let dir = tempfile::tempdir().unwrap();
        let write = |name: &str, bytes: &[u8]| {
            let path = dir.path().join(name);
            std::fs::write(&path, bytes).unwrap();
            count_file_lines(&path).unwrap()
        };
        assert_eq!(write("empty.txt", b""), 0);
        assert_eq!(write("nl.txt", b"\n"), 1);
        assert_eq!(write("cr.txt", b"\r"), 1);
        assert_eq!(write("crlf.txt", b"a\r\nb\r\n"), 2);
        assert_eq!(write("nonl.txt", b"a\nb"), 2);
        let mut b7999 = vec![b'a'; 7999];
        b7999.extend_from_slice(b"\0\na");
        assert_eq!(write("b7999.txt", &b7999), 0);
        let mut b8000 = vec![b'a'; 8000];
        b8000.extend_from_slice(b"\0\na");
        assert_eq!(write("b8000.txt", &b8000), 2);
    }

    #[test]
    fn raw_status_filter_rejects_deletions_and_renames() {
        let ok = ":100644 100644 aaaa bbbb M\0src/a.rs\0:000000 100644 0000 bbbb A\0new.rs\x001\t1\tsrc/a.rs\0";
        assert!(raw_only_adds_or_modifies(ok));
        let del = ":100644 000000 aaaa 0000 D\0gone.rs\x000\t5\tgone.rs\0";
        assert!(!raw_only_adds_or_modifies(del));
        let ren = ":100644 100644 aaaa bbbb R100\0old.rs\0new.rs\x000\t0\t\0old.rs\0new.rs\0";
        assert!(!raw_only_adds_or_modifies(ren));
    }
}
