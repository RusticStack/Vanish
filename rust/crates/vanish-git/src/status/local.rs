//! The changes of a working tree: porcelain status, line counts against HEAD, and the saved
//! index refresh that keeps both cheap.

use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use tokio::sync::watch;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use super::exec::{self, Call, trim_ascii};
use super::porcelain::{parse_ahead_behind, parse_numstat, record_path};
use super::totals::TotalsInput;
use super::types::{FileChange, LocalDetails, LocalOptions, WorkingTree};
use super::{
    Bounded, CACHE_CAPACITY, Cache, LAYOUT_TTL, Layout, Status, branch_of_head_ref, cache_path,
    is_oid, lock,
};
use crate::collate::locale_compare;
use crate::error::GitCommandError;
use crate::git::{WORKSPACE_HARDENED_CONFIG_ARGS, chomp};
use crate::paths;

/// Listings of every changed path or tracked entry.
pub(super) const METADATA_MAX_OUTPUT_BYTES: usize = 16 * 1024 * 1024;
const INDEX_REFRESH_SLOW_READ: Duration = Duration::from_millis(200);
/// Only stat calls already take seconds over a drive mount, so wait until a read nears its
/// timeout.
const DRIVE_INDEX_REFRESH_SLOW_READ: Duration = Duration::from_secs(20);
const DRIVE_INDEX_REFRESH_TIMEOUT: Duration = Duration::from_secs(5 * 60);
const DRIVE_INDEX_REFRESH_WAIT: Duration = Duration::from_secs(3);

const INDEX_LOCKED: &str =
    "Git index is locked. Status will resume when the index lock is removed.";

type ConfigValues<'a> = HashMap<&'a str, Option<&'a str>>;

pub(super) struct State {
    /// Index path to the stamp a refresh left, and when, in whole seconds.
    refreshed: Mutex<Bounded<PathBuf, (String, u64)>>,
    /// Drive-mount index path to its stamp when a refresh failed. Retrying the same index would
    /// re-read the whole checkout on every poll.
    failed_drive_refreshes: Mutex<Bounded<PathBuf, String>>,
    drive_refreshes: Mutex<HashMap<PathBuf, watch::Receiver<bool>>>,
    /// Whether an index version holds no submodule.
    without_gitlinks: Cache<(PathBuf, String, bool), bool>,
    copies: AtomicU64,
    mount_info: String,
}

impl State {
    pub(super) fn new() -> Self {
        Self {
            refreshed: Mutex::new(Bounded::new(CACHE_CAPACITY)),
            failed_drive_refreshes: Mutex::new(Bounded::new(CACHE_CAPACITY)),
            drive_refreshes: Mutex::default(),
            without_gitlinks: Cache::new(CACHE_CAPACITY),
            copies: AtomicU64::new(0),
            mount_info: if cfg!(target_os = "linux") {
                std::fs::read_to_string("/proc/self/mountinfo").unwrap_or_default()
            } else {
                String::new()
            },
        }
    }
}

struct IndexStamp {
    size: u64,
    modified: SystemTime,
    key: String,
}

fn index_stamp(path: &Path) -> std::io::Result<IndexStamp> {
    let metadata = std::fs::metadata(path)?;
    let modified = metadata.modified()?;
    let nanos = |time: SystemTime| {
        time.duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_nanos())
    };
    #[cfg(unix)]
    let key = {
        use std::os::unix::fs::MetadataExt;
        format!(
            "{}:{}:{}:{}:{}.{}",
            metadata.dev(),
            metadata.ino(),
            metadata.len(),
            nanos(modified),
            metadata.ctime(),
            metadata.ctime_nsec()
        )
    };
    #[cfg(not(unix))]
    let key = format!(
        "{}:{}:{}",
        metadata.len(),
        nanos(modified),
        metadata.created().map_or(0, nanos)
    );
    Ok(IndexStamp {
        size: metadata.len(),
        modified,
        key,
    })
}

fn set_modified(path: &Path, time: SystemTime) -> std::io::Result<()> {
    let times = std::fs::FileTimes::new()
        .set_accessed(time)
        .set_modified(time);
    std::fs::File::options()
        .write(true)
        .open(path)?
        .set_times(times)
}

fn now_seconds() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs())
}

/// Removes its file when dropped, so an abandoned refresh leaves none behind.
struct RemoveOnDrop(PathBuf);

impl Drop for RemoveOnDrop {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// The value of each key in `config --null --get-regexp` output; a valueless key reads as
/// `None`.
fn config_values(output: &str) -> ConfigValues<'_> {
    output
        .split('\0')
        .filter(|entry| !entry.is_empty())
        .map(|entry| match entry.split_once('\n') {
            Some((key, value)) => (key, Some(value)),
            None => (entry, None),
        })
        .collect()
}

/// Whether the Windows drive mounted over `directory` in `mount_info` holds it.
fn on_windows_mount(mount_info: &str, directory: &str) -> bool {
    let unescape = |field: &str| {
        let mut out = String::with_capacity(field.len());
        let mut rest = field;
        while let Some(at) = rest.find('\\') {
            out.push_str(&rest[..at]);
            let code = rest
                .get(at + 1..at + 4)
                .and_then(|octal| u8::from_str_radix(octal, 8).ok());
            match code {
                Some(byte) => {
                    out.push(char::from(byte));
                    rest = &rest[at + 4..];
                }
                None => {
                    out.push('\\');
                    rest = &rest[at + 1..];
                }
            }
        }
        out.push_str(rest);
        out
    };
    let windows_root = |root: &str| {
        let root = root.strip_suffix('\\').unwrap_or(root);
        let drive = root.len() == 2
            && root.as_bytes()[0].is_ascii_alphabetic()
            && root.as_bytes()[1] == b':';
        let share = root
            .strip_prefix("\\\\")
            .is_some_and(|rest| rest.split('\\').filter(|part| !part.is_empty()).count() == 2);
        drive || share
    };
    let mut deepest: Option<(usize, bool)> = None;
    for line in mount_info.lines() {
        let fields: Vec<&str> = line.split(' ').collect();
        let Some(separator) = fields
            .iter()
            .skip(6)
            .position(|field| *field == "-")
            .map(|at| at + 6)
        else {
            continue;
        };
        let mount_point = unescape(fields.get(4).copied().unwrap_or_default());
        let contains = mount_point == "/"
            || directory == mount_point
            || directory
                .strip_prefix(mount_point.as_str())
                .is_some_and(|rest| mount_point.ends_with('/') || rest.starts_with('/'));
        if !contains || deepest.is_some_and(|(length, _)| length > mount_point.len()) {
            continue;
        }
        // WSL2 mounts drives over 9p with `aname=drvfs;path=C:\`; WSL1 as `drvfs`.
        let options: Vec<&str> = fields
            .get(separator + 3)
            .copied()
            .unwrap_or_default()
            .split([',', ';'])
            .collect();
        let source = if options.contains(&"aname=drvfs") {
            options
                .iter()
                .find_map(|option| option.strip_prefix("path="))
                .map(str::to_owned)
        } else if fields.get(separator + 1) == Some(&"drvfs") {
            fields.get(separator + 2).map(|field| unescape(field))
        } else {
            None
        };
        deepest = Some((
            mount_point.len(),
            source.is_some_and(|source| windows_root(&source)),
        ));
    }
    deepest.is_some_and(|(_, windows)| windows)
}

/// What the porcelain records say.
#[derive(Default)]
struct Porcelain<'a> {
    head: Option<&'a str>,
    head_name: Option<&'a str>,
    upstream: Option<&'a str>,
    unborn: bool,
    ab: Option<&'a str>,
    changed: bool,
    /// Every changed path, both names of a rename.
    paths: HashSet<&'a str>,
    untracked: Vec<&'a str>,
}

fn parse_status(output: &str) -> Porcelain<'_> {
    let mut status = Porcelain::default();
    let mut records = output.split('\0');
    while let Some(line) = records.next() {
        if line == "# branch.oid (initial)" {
            status.unborn = true;
        } else if let Some(oid) = line.strip_prefix("# branch.oid ") {
            status.head = Some(oid.trim()).filter(|oid| !oid.is_empty());
        } else if let Some(name) = line.strip_prefix("# branch.head ") {
            status.head_name = Some(trim_ascii(name));
        } else if let Some(upstream) = line.strip_prefix("# branch.upstream ") {
            status.upstream = Some(trim_ascii(upstream)).filter(|name| !name.is_empty());
        } else if let Some(ab) = line.strip_prefix("# branch.ab ") {
            status.ab = Some(ab.trim());
        } else if !line.is_empty() && !line.starts_with('#') {
            status.changed = true;
            if let Some(path) = record_path(line) {
                status.paths.insert(path);
                if line.starts_with("? ") {
                    status.untracked.push(path);
                }
            }
            // A rename record is followed by its original path. Listing it keeps the deletion
            // selectable when committing only some files.
            if line.starts_with("2 ")
                && let Some(original) = records.next().filter(|path| !path.is_empty())
            {
                status.paths.insert(original);
            }
        }
    }
    status
}

/// What the reads of one status share.
struct Reads<'a> {
    cwd: &'a Path,
    /// Storage for git-lfs that is removed with the read.
    lfs: Option<&'a Path>,
    poll_stat: &'a [&'a str],
}

impl Reads<'_> {
    fn call(&self, operation: &'static str, config: &[String], args: &[&str]) -> Call<'_> {
        let args = config
            .iter()
            .map(String::as_str)
            .chain(self.poll_stat.iter().copied())
            .chain(args.iter().copied());
        let call = Call::new(operation, self.cwd, args)
            .allow_failure()
            .max_output(METADATA_MAX_OUTPUT_BYTES);
        match self.lfs {
            Some(directory) => call.config("lfs.storage", directory),
            None => call,
        }
    }
}

fn hardened() -> Vec<String> {
    WORKSPACE_HARDENED_CONFIG_ARGS.map(str::to_owned).to_vec()
}

impl Status {
    /// Everything status says about `cwd` from the repository alone, without a fetch.
    ///
    /// # Errors
    /// If git fails, or the index is locked.
    pub async fn local_details(
        &self,
        cwd: &Path,
        options: &LocalOptions,
        cancel: &CancellationToken,
    ) -> Result<LocalDetails, GitCommandError> {
        // Boxed, as the layers above would otherwise carry this large future on the stack.
        Box::pin(self.read_local_details(cwd, options, cancel)).await
    }

    async fn read_local_details(
        &self,
        cwd: &Path,
        options: &LocalOptions,
        cancel: &CancellationToken,
    ) -> Result<LocalDetails, GitCommandError> {
        let divergence = !options.without_divergence;
        // Pin the parallel diff to the commit it may be compared with the merge base of.
        let pin_head = options.include_branch_changes;
        let numstat = pin_head || !options.without_numstat;
        let not_a_repository = LocalDetails::default();

        let git_config_unset = self.git().environment(&[], "GIT_CONFIG").is_none();
        let config_call = if git_config_unset {
            Call::new(
                "GitVcsDriver.statusDetails.config",
                cwd,
                ["config", "--list", "-z"],
            )
            .max_output(METADATA_MAX_OUTPUT_BYTES)
        } else {
            Call::new(
                "GitVcsDriver.statusDetails.config",
                cwd,
                [
                    "config",
                    "--null",
                    "--get-regexp",
                    "^(status\\.showuntrackedfiles|core\\.(trustctime|checkstat|fsmonitor|untrackedcache))$",
                ],
            )
        }
        .allow_failure()
        // Only `git config` honors `GIT_CONFIG`; the other commands read the full stack.
        .env_remove("GIT_CONFIG");
        let mut layout_args = vec![
            "--path-format=absolute",
            "--git-path",
            "index",
            "--git-common-dir",
            "--show-toplevel",
            "--absolute-git-dir",
        ];
        if pin_head {
            layout_args.extend(["--verify", "--quiet", "HEAD"]);
        }
        let (config, layout) = tokio::join!(
            config_call.run(self.git(), cancel),
            self.read_paths(cwd, &layout_args, cancel),
        );
        let Some(layout) = layout? else {
            return Ok(not_a_repository);
        };
        if layout.exit_code != 0 && exec::is_non_repository_stderr(&layout.stderr) {
            return Ok(not_a_repository);
        }
        let config = config.ok().filter(|c| {
            if git_config_unset {
                c.exit_code == 0
            } else {
                matches!(c.exit_code, 0 | 1)
            }
        });
        let config_ok = config.is_some();
        let config = config
            .filter(|c| c.exit_code == 0)
            .map(|c| c.stdout)
            .unwrap_or_default();
        let known_config = (git_config_unset && config_ok).then_some(config.as_str());
        let selected = self.selected_primary(cwd, known_config, cancel).await?;
        let values = config_values(&config);
        let value = |key: &str| values.get(key).copied().flatten().map(str::trim);
        // Hidden untracked files could not be committed; `all` stays as configured.
        let untracked_hidden = value("status.showuntrackedfiles")
            .filter(|v| !v.is_empty())
            .is_some_and(|v| {
                !["normal", "all", "true", "yes", "on", "1"]
                    .iter()
                    .any(|shown| v.eq_ignore_ascii_case(shown))
            });
        // With weaker stat checks, an in-place edit restoring size and mtime matches stats a
        // skipped refresh left behind, so only a full refresh keeps the index's stats current.
        let refresh_reusable = config_ok
            && value("core.trustctime")
                .unwrap_or("true")
                .eq_ignore_ascii_case("true")
            && value("core.checkstat")
                .unwrap_or("default")
                .eq_ignore_ascii_case("default");

        let mut fields: Vec<&str> = chomp(&layout.stdout).split('\n').collect();
        let pinned =
            (pin_head && layout.exit_code == 0 && fields.last().is_some_and(|f| is_oid(f)))
                .then(|| fields.pop())
                .flatten();
        // --verify exits 1 after printing the paths on an unborn branch. Old Git may echo
        // --path-format, and paths can contain newlines, so keep the separate lookups.
        let combined = match fields.as_slice() {
            [index, common, root, git_dir]
                if (layout.exit_code == 0 || (pin_head && layout.exit_code == 1))
                    && fields.iter().all(|f| Path::new(f).is_absolute()) =>
            {
                Some((*index, *common, *root, *git_dir))
            }
            _ => None,
        };
        let index = match combined {
            Some((index, ..)) => Some(index.to_owned()),
            None => {
                let Some(result) = self
                    .read_paths(cwd, &["--git-path", "index"], cancel)
                    .await?
                else {
                    return Ok(not_a_repository);
                };
                (result.exit_code == 0).then(|| chomp(&result.stdout).to_owned())
            }
        };
        let index = index.filter(|i| !i.is_empty());
        // Git's own `--path-format=absolute` answer, else the path from `cwd`.
        let index_path = index.as_deref().map(|index| {
            let absolute = std::path::absolute(cwd).unwrap_or_else(|_| cwd.to_path_buf());
            paths::resolve(&absolute, index)
        });
        if let Some(index_path) = &index_path {
            let mut lock_path = index_path.clone().into_os_string();
            lock_path.push(".lock");
            let lock_error = |detail: &str| GitCommandError {
                operation: "GitVcsDriver.statusDetails.indexPath".to_owned(),
                command: "git".to_owned(),
                cwd: cwd.to_string_lossy().into_owned(),
                detail: detail.to_owned(),
                ..GitCommandError::default()
            };
            // Status can succeed while locked, repeatedly running LFS clean filters.
            match tokio::fs::try_exists(&lock_path).await {
                Ok(false) => {}
                Ok(true) => return Err(lock_error(INDEX_LOCKED)),
                Err(_) => return Err(lock_error("Failed to check the Git index lock.")),
            }
        }

        let repository = match combined {
            Some((_, common, root, _)) => Some(std::sync::Arc::new(Layout {
                common_dir: paths::real_path(paths::resolve(cwd, common)).await,
                worktree_root: Some(paths::resolve(cwd, root)),
            })),
            None => self.layout(cwd, cancel).await.unwrap_or_default(),
        };
        let common_dir = repository.as_ref().map(|r| r.common_dir.clone());
        let worktree_root = repository.as_ref().and_then(|r| r.worktree_root.clone());
        let refs_generation = common_dir.as_deref().map(|d| self.inner.refs.current(d));

        let on_drive =
            index_path.is_some() && !options.full_stat_check && self.on_windows_drive(cwd).await;
        let lfs = common_dir.as_deref().and_then(private_lfs);
        let lfs_path = lfs.as_ref().map(tempfile::TempDir::path);
        let relax_stat = match &index_path {
            Some(index_path) if on_drive => {
                !self
                    .drive_index_ready(
                        cwd,
                        worktree_root.as_deref(),
                        index_path,
                        common_dir.clone(),
                    )
                    .await
            }
            _ => false,
        };
        let poll_stat: &[&str] = if relax_stat {
            &["-c", "core.checkStat=minimal"]
        } else {
            &[]
        };
        let reads = Reads {
            cwd,
            lfs: lfs_path,
            poll_stat,
        };

        // Reuse Wave 1 config to compute the base stamp once and start independent
        // branch/totals lookups alongside `status` and `diff-index`.
        let known_inputs = if divergence || pin_head {
            self.base_inputs_with(cwd, common_dir.as_deref(), known_config, cancel)
                .await
        } else {
            None
        };
        let (spec_branch, spec_head) = match (combined, common_dir.as_deref()) {
            (Some((_, _, _, git_dir)), Some(common))
                if divergence || pin_head || selected.is_some() =>
            {
                let branch = std::fs::read_to_string(Path::new(git_dir).join("HEAD"))
                    .ok()
                    .and_then(|text| {
                        let line = trim_ascii(&text);
                        line.strip_prefix("ref: ").and_then(branch_of_head_ref)
                    })
                    .filter(|name| !matches!(name.as_str(), "(detached)" | "(unknown)"));
                let head = if pin_head {
                    pinned.map(str::to_owned)
                } else {
                    branch.as_deref().and_then(|name| {
                        self.resolve_commit_oid(common, &format!("refs/heads/{name}"))
                    })
                };
                (branch, head)
            }
            _ => (None, None),
        };
        let spec_branch = if selected.is_some() && spec_branch.is_none() {
            self.symbolic_branch(cwd, cancel).await?
        } else {
            spec_branch
        };
        let default_hint = common_dir
            .as_ref()
            .and_then(|common| self.inner.default_branches.peek(common))
            .flatten();
        let spec_may_need_ahead = divergence
            && spec_branch.as_deref().is_some_and(|branch| {
                !is_default_name(Some(branch), default_hint.as_deref())
                    || !values.contains_key(format!("branch.{branch}.merge").as_str())
            });
        let spec_ahead_base = spec_may_need_ahead
            .then(|| {
                let (branch, inputs) = (spec_branch.as_deref()?, known_inputs.as_deref()?);
                self.peek_base(cwd, branch, false, inputs).flatten()
            })
            .flatten();
        let spec_merge_base_ref = (pin_head && pinned.is_some())
            .then(|| {
                let (branch, inputs) = (spec_branch.as_deref()?, known_inputs.as_deref()?);
                self.peek_base(cwd, branch, true, inputs).flatten()
            })
            .flatten();

        // Each reader re-hashes every stat-stale file itself, so the refresh saves the hashes
        // first. diff-index does not read status output, so both spawn together.
        // When `pin_head` is set, also start `ls-files --others` as soon as `status` returns so
        // it overlaps the tail of `diff-index`.
        let working_tree = async {
            let skipped_refresh = match &index_path {
                Some(index_path) if !on_drive => {
                    self.save_index_refresh(
                        cwd,
                        index_path,
                        lfs_path,
                        refresh_reusable,
                        None,
                        cancel,
                    )
                    .await
                }
                _ => on_drive,
            };
            // The index can gain a gitlink while the private refresh runs.
            let config = self
                .status_config(
                    cwd,
                    &values,
                    divergence || !refresh_reusable,
                    combined.map(|(index, _, root, _)| (index, root)),
                    cancel,
                )
                .await;
            let mut args = vec!["status", "--porcelain=2", "--branch", "-z"];
            if untracked_hidden {
                args.push("--untracked-files=normal");
            }
            if !divergence {
                args.push("--no-ahead-behind");
            }
            let status_call = reads
                .call("GitVcsDriver.statusDetails.status", &config, &args)
                .tracking(spec_branch.as_deref(), selected.as_deref());
            let argument_count = status_call.args.len();
            let started = Instant::now();
            let status_and_untracked = async {
                let status = status_call.run(self.git(), cancel).await;
                let (spec_listed, spec_branch_exists) = match &status {
                    Ok(output) if pin_head && output.exit_code == 0 => {
                        let parsed = parse_status(&output.stdout);
                        let totals_dir = worktree_root.as_deref().unwrap_or(cwd);
                        let key = parsed.untracked.join("\0");
                        let need_list = !parsed.untracked.is_empty()
                            && !self.totals_backing_off(totals_dir, &key);
                        let check_branch = parsed
                            .head_name
                            .filter(|name| !matches!(*name, "(detached)" | "(unknown)"));
                        let (listed, exists) = tokio::join!(
                            async {
                                if need_list {
                                    Some(
                                        self.list_untracked(totals_dir, &parsed.untracked, cancel)
                                            .await,
                                    )
                                } else {
                                    None
                                }
                            },
                            async {
                                let name = check_branch?;
                                self.branch_exists(totals_dir, name, cancel)
                                    .await
                                    .ok()
                                    .map(|exists| (name.to_owned(), exists))
                            },
                        );
                        (listed, exists)
                    }
                    _ => (None, None),
                };
                (status, spec_listed, spec_branch_exists)
            };
            let ((status, spec_listed, spec_branch_exists), numstat) =
                tokio::join!(status_and_untracked, async {
                    if !numstat {
                        return Ok(String::new());
                    }
                    self.numstat(&reads, pinned.unwrap_or("HEAD"), &config, cancel)
                        .await
                });
            // A timed-out read is slow too; the next poll must refresh instead.
            let slow = if on_drive {
                DRIVE_INDEX_REFRESH_SLOW_READ
            } else {
                INDEX_REFRESH_SLOW_READ
            };
            if skipped_refresh && started.elapsed() >= slow && !relax_stat {
                self.forget_refresh(index_path.as_deref());
            }
            (
                status,
                numstat,
                skipped_refresh,
                argument_count,
                spec_listed,
                spec_branch_exists,
            )
        };
        let remote = async {
            if let Some(remote) = &selected {
                let default = self
                    .resolve_default_branch(cwd, remote, &[], cancel)
                    .await
                    .unwrap_or(None);
                return (true, default);
            }
            let has_remote = match &common_dir {
                Some(common) => self.cached_remote_exists(common, cancel).await,
                None => self
                    .remote_names(cwd, &[], cancel)
                    .await
                    .map(|names| !names.is_empty()),
            }
            .unwrap_or(false);
            let default_branch = if !has_remote {
                None
            } else {
                match &common_dir {
                    Some(common) => self.cached_default_branch(common, cancel).await,
                    None => self.primary_default_branch(cwd, &[], None, cancel).await,
                }
                .unwrap_or(None)
            };
            (has_remote, default_branch)
        };
        let spec_ahead = async {
            let (Some(base), Some(head)) = (&spec_ahead_base, &spec_head) else {
                return None;
            };
            let range = format!("{}..{head}", base.comparison_ref);
            let output = Call::new(
                "GitVcsDriver.computeAheadCountAgainstBase",
                cwd,
                ["rev-list", "--count", "--end-of-options", &range],
            )
            .allow_failure()
            .run(self.git(), cancel)
            .await
            .ok()?;
            let count = if output.exit_code == 0 {
                output.stdout.trim().parse().unwrap_or(0)
            } else {
                0
            };
            Some((base.comparison_ref.as_str(), count))
        };
        let spec_merge_base_and_deleted = async {
            let (mb_pair, deleted) = tokio::join!(
                async {
                    let (Some(base), Some(head)) = (&spec_merge_base_ref, pinned) else {
                        return None;
                    };
                    let mb_key = common_dir.as_deref().and_then(|common| {
                        self.merge_base_cache_key(common, &base.comparison_ref, head)
                    });
                    if let Some(oid) = mb_key.as_ref().and_then(|key| self.peek_merge_base(key)) {
                        return Some((base.comparison_ref.as_str(), oid));
                    }
                    let result = Call::new(
                        "GitVcsDriver.resolveReviewMergeBase",
                        cwd,
                        ["merge-base", "--end-of-options", &base.comparison_ref, head],
                    )
                    .allow_failure()
                    .run(self.git(), cancel)
                    .await
                    .ok()?;
                    let oid = result.stdout.trim();
                    if result.exit_code == 0 && !oid.is_empty() {
                        if let Some(key) = mb_key {
                            self.store_merge_base(key, oid.to_owned());
                        }
                        Some((base.comparison_ref.as_str(), oid.to_owned()))
                    } else {
                        None
                    }
                },
                async {
                    let head = pinned?;
                    let args = WORKSPACE_HARDENED_CONFIG_ARGS.into_iter().chain([
                        "diff",
                        "--cached",
                        "--no-renames",
                        "--name-only",
                        "--diff-filter=D",
                        "-z",
                        head,
                        "--",
                    ]);
                    Call::new(
                        "GitVcsDriver.readUnifiedWorkingTreeReviewDiff.stagedDeletions",
                        cwd,
                        args,
                    )
                    .allow_failure()
                    .max_output(METADATA_MAX_OUTPUT_BYTES)
                    .run(self.git(), cancel)
                    .await
                    .ok()
                    .map(|output| output.stdout)
                },
            );
            // Only speculate `diff-index <merge_base>` when there are no staged deletions
            // (which would force the fallback intent-to-add path anyway).
            let tracked = if let (Some((comparison, mb)), Some(head)) = (&mb_pair, pinned)
                && deleted.as_deref().is_some_and(str::is_empty)
                && mb != head
                && known_config.is_some_and(super::totals::config_allows_direct_untracked)
                && !relax_stat
            {
                let args = WORKSPACE_HARDENED_CONFIG_ARGS.into_iter().chain([
                    "diff-index",
                    "-M",
                    "--raw",
                    "--numstat",
                    "-z",
                    mb,
                    "--",
                ]);
                let diff_cwd = worktree_root.as_deref().unwrap_or(cwd);
                let mut call = Call::new("GitVcsDriver.readBranchChangeTotals", diff_cwd, args)
                    .allow_failure()
                    .max_output(METADATA_MAX_OUTPUT_BYTES);
                if let Some(lfs) = lfs_path {
                    call = call.config("lfs.storage", lfs);
                }
                call.run(self.git(), cancel)
                    .await
                    .ok()
                    .filter(|out| out.exit_code == 0)
                    .map(|out| (mb.clone(), *comparison, out.stdout))
            } else {
                None
            };
            (mb_pair, tracked, deleted)
        };
        let (
            (
                status,
                numstat_result,
                skipped_refresh,
                argument_count,
                spec_listed,
                spec_branch_exists,
            ),
            (has_remote, default_branch),
            spec_ahead,
            (spec_merge_base, spec_tracked_diff, spec_deleted),
        ) = tokio::join!(
            working_tree,
            remote,
            spec_ahead,
            spec_merge_base_and_deleted,
        );

        let status = match status {
            Ok(status) => status,
            Err(_) if !cwd.is_dir() => return Ok(not_a_repository),
            Err(error) => return Err(error),
        };
        if status.exit_code != 0 {
            if exec::is_non_repository_stderr(&status.stderr) {
                return Ok(not_a_repository);
            }
            return Err(GitCommandError {
                operation: "GitVcsDriver.statusDetails.status".to_owned(),
                command: "git".to_owned(),
                cwd: cwd.to_string_lossy().into_owned(),
                argument_count: Some(argument_count),
                exit_code: Some(status.exit_code),
                stdout_length: Some(exec::utf16_len(&status.stdout)),
                stderr_length: Some(exec::utf16_len(&status.stderr)),
                detail: "Git status failed.".to_owned(),
                ..GitCommandError::default()
            });
        }
        let porcelain = parse_status(&status.stdout);
        let branch = match porcelain.head_name {
            // Git uses these markers for a detached or unnamed HEAD, but also accepts them as
            // branch names. Only a symbolic HEAD naming the same branch tells them apart.
            Some(name @ ("(detached)" | "(unknown)")) => self
                .symbolic_branch(cwd, cancel)
                .await
                .ok()
                .flatten()
                .filter(|branch| branch == name),
            other => other.map(str::to_owned),
        };

        if let (Some(_), Some(layout), Some(generation)) = (combined, &repository, refs_generation)
        {
            let key = cache_path(cwd);
            if self.inner.layouts.peek(&key).is_none()
                && self.inner.refs.current(&layout.common_dir) == generation
            {
                self.inner
                    .layouts
                    .set(key, Some(std::sync::Arc::clone(layout)), LAYOUT_TTL);
            }
        }

        // Git omits branch.ab when the upstream ref is gone, e.g. deleted after its PR merged,
        // and also for an unborn HEAD, which can still track a fetched upstream.
        let upstream = porcelain
            .upstream
            .filter(|_| porcelain.ab.is_some() || porcelain.unborn);
        let (mut ahead, mut behind) = match porcelain.ab {
            Some(ab) if divergence => parse_ahead_behind(ab),
            _ => (0, 0),
        };

        let totals_cwd = worktree_root.clone().unwrap_or_else(|| cwd.to_path_buf());
        let roots = self.note_untracked_roots(&totals_cwd, &porcelain.untracked);

        // A checkout or commit between rev-parse and status invalidates the pinned diff.
        let numstat_output = if pinned.is_some_and(|pinned| Some(pinned) != porcelain.head) {
            let reads = Reads {
                cwd,
                lfs: lfs_path,
                poll_stat,
            };
            self.numstat(&reads, "HEAD", &hardened(), cancel).await?
        } else {
            numstat_result?
        };
        let mut order: Vec<&str> = Vec::new();
        let mut stats: HashMap<&str, (u64, u64)> = HashMap::new();
        for stat in parse_numstat(&numstat_output) {
            // A skipped refresh can leave a touched but unchanged binary file stat-dirty,
            // listed with no lines for a path `git status` proved clean.
            if skipped_refresh
                && stat.insertions == 0
                && stat.deletions == 0
                && !porcelain.paths.contains(stat.path)
            {
                if !relax_stat {
                    self.forget_refresh(index_path.as_deref());
                }
                continue;
            }
            let entry = stats.entry(stat.path).or_insert_with(|| {
                order.push(stat.path);
                (0, 0)
            });
            entry.0 += stat.insertions;
            entry.1 += stat.deletions;
        }
        let mut insertions = 0;
        let mut deletions = 0;
        let mut files: Vec<FileChange> = order
            .iter()
            .map(|path| {
                let (added, removed) = stats.get(path).copied().unwrap_or_default();
                insertions += added;
                deletions += removed;
                FileChange {
                    path: (*path).to_owned(),
                    insertions: added,
                    deletions: removed,
                }
            })
            .collect();

        let is_default = is_default_name(branch.as_deref(), default_branch.as_deref());
        let needs_fallback = divergence && upstream.is_none() && branch.is_some();
        let needs_of_default = divergence && branch.is_some() && !is_default;
        let head_matches_spec = spec_branch.as_deref() == branch.as_deref()
            && spec_head.as_deref() == porcelain.head
            && spec_head.is_some();
        let head_matches_pinned = spec_branch.as_deref() == branch.as_deref()
            && pinned.is_some()
            && pinned == porcelain.head;
        let totals_due =
            options.include_branch_changes && !self.totals_backing_off(&totals_cwd, &roots.key);
        let at_root = Some(cwd) == worktree_root.as_deref();
        let (base_ahead, branch_changes) = tokio::join!(
            async {
                match &branch {
                    Some(branch) if needs_fallback || needs_of_default => self
                        .ahead_of_base_with(
                            cwd,
                            branch,
                            "HEAD",
                            known_inputs.as_deref(),
                            spec_ahead.filter(|_| head_matches_spec),
                            cancel,
                        )
                        .await
                        .unwrap_or(0),
                    _ => 0,
                }
            },
            async {
                if !totals_due {
                    return None;
                }
                self.branch_change_totals(
                    TotalsInput {
                        cwd: &totals_cwd,
                        branch: branch.as_deref(),
                        roots: &porcelain.untracked,
                        roots_generation: roots.generation,
                        head: porcelain.head,
                        working_tree: (at_root && pinned.is_some() && pinned == porcelain.head)
                            .then_some((insertions, deletions)),
                        index: combined.map(|(index, ..)| Path::new(index)),
                        common_dir: common_dir.as_deref(),
                        lfs: lfs_path,
                        relax_stat,
                        known_inputs: known_inputs.as_deref(),
                        known_config,
                        spec_merge_base: spec_merge_base
                            .as_ref()
                            .filter(|_| head_matches_pinned)
                            .map(|(comparison, oid)| (*comparison, oid.as_str())),
                        spec_tracked_diff: spec_tracked_diff
                            .as_ref()
                            .filter(|_| head_matches_pinned)
                            .map(|(mb, comparison, out)| (mb.as_str(), *comparison, out.as_str())),
                        known_deleted: spec_deleted
                            .as_deref()
                            .filter(|_| at_root && pinned.is_some() && pinned == porcelain.head),
                        spec_listed,
                        spec_branch_exists: spec_branch_exists
                            .filter(|(name, _)| branch.as_deref() == Some(name.as_str()))
                            .map(|(_, exists)| exists),
                    },
                    cancel,
                )
                .await
                .ok()
            },
        );
        if needs_fallback {
            ahead = base_ahead;
            behind = 0;
        }

        let mut listed: Vec<&str> = porcelain
            .paths
            .iter()
            .copied()
            .filter(|path| !stats.contains_key(path))
            .collect();
        listed.sort_unstable();
        files.extend(listed.into_iter().map(|path| FileChange {
            path: path.to_owned(),
            insertions: 0,
            deletions: 0,
        }));
        files.sort_by(|a, b| locale_compare(&a.path, &b.path));

        Ok(LocalDetails {
            is_repo: true,
            has_origin_remote: has_remote,
            is_default_branch: is_default,
            head_sha: porcelain.head.map(str::to_owned),
            upstream_ref: upstream.map(str::to_owned),
            has_working_tree_changes: porcelain.changed,
            working_tree: WorkingTree {
                root_path: worktree_root.map(|root| root.to_string_lossy().into_owned()),
                files,
                insertions,
                deletions,
                ..WorkingTree::default()
            },
            branch_changes,
            has_upstream: upstream.is_some(),
            ahead_count: ahead,
            behind_count: behind,
            ahead_of_default_count: if needs_of_default { base_ahead } else { 0 },
            branch,
        })
    }

    /// `rev-parse` with `args`; `None` when the directory is gone.
    async fn read_paths(
        &self,
        cwd: &Path,
        args: &[&str],
        cancel: &CancellationToken,
    ) -> Result<Option<crate::git::GitOutput>, GitCommandError> {
        let args = ["rev-parse"].into_iter().chain(args.iter().copied());
        match Call::new("GitVcsDriver.statusDetails.indexPath", cwd, args)
            .allow_failure()
            .run(self.git(), cancel)
            .await
        {
            Ok(output) => Ok(Some(output)),
            Err(_) if !cwd.is_dir() => Ok(None),
            Err(error) => Err(error),
        }
    }

    /// The branch HEAD names.
    pub(super) async fn symbolic_branch(
        &self,
        cwd: &Path,
        cancel: &CancellationToken,
    ) -> Result<Option<String>, GitCommandError> {
        let output = Call::new(
            "GitVcsDriver.statusDetails.markerBranch",
            cwd,
            ["symbolic-ref", "--quiet", "HEAD"],
        )
        .allow_failure()
        .timeout(Duration::from_secs(5))
        .run(self.git(), cancel)
        .await?;
        Ok((output.exit_code == 0)
            .then(|| branch_of_head_ref(&output.stdout))
            .flatten())
    }

    pub(super) async fn empty_tree(
        &self,
        cwd: &Path,
        cancel: &CancellationToken,
    ) -> Result<String, GitCommandError> {
        let null = if cfg!(windows) { "NUL" } else { "/dev/null" };
        let output = Call::new(
            "GitVcsDriver.review.emptyTree",
            cwd,
            ["hash-object", "-t", "tree", null],
        )
        .stdout(self.git(), cancel)
        .await?;
        Ok(output.trim().to_owned())
    }

    /// The `--numstat` listing of the working tree against `revision`. Plumbing: porcelain diff
    /// rewrites indexes despite `GIT_OPTIONAL_LOCKS=0`.
    async fn numstat(
        &self,
        reads: &Reads<'_>,
        revision: &str,
        config: &[String],
        cancel: &CancellationToken,
    ) -> Result<String, GitCommandError> {
        const OPERATION: &str = "GitVcsDriver.statusDetails.numstat";
        let read = |revision: &str, config: &[String]| {
            let args = ["diff-index", "-M", "--numstat", "-z", revision, "--"];
            reads.call(OPERATION, config, &args).run(self.git(), cancel)
        };
        let mut output = read(revision, config).await?;
        if output.exit_code != 0 && exec::is_unborn_head_stderr(&output.stderr) {
            let empty = self.empty_tree(reads.cwd, cancel).await?;
            output = read(&empty, &hardened()).await?;
        }
        if output.exit_code == 0 {
            return Ok(output.stdout);
        }
        Err(GitCommandError {
            operation: OPERATION.to_owned(),
            command: "git".to_owned(),
            cwd: reads.cwd.to_string_lossy().into_owned(),
            argument_count: Some(6),
            exit_code: Some(output.exit_code),
            stdout_length: Some(exec::utf16_len(&output.stdout)),
            stderr_length: Some(exec::utf16_len(&output.stderr)),
            detail: "git diff-index HEAD --numstat failed.".to_owned(),
            ..GitCommandError::default()
        })
    }

    /// The `-c` settings status and numstat run with. A configured file system monitor or
    /// untracked cache is used only in a repository without submodules, whose nested status
    /// would inherit them.
    async fn status_config(
        &self,
        cwd: &Path,
        values: &ConfigValues<'_>,
        must_harden: bool,
        layout: Option<(&str, &str)>,
        cancel: &CancellationToken,
    ) -> Vec<String> {
        let enabled = |key: &str| {
            values
                .get(key)
                .copied()
                .flatten()
                .is_some_and(|v| v.eq_ignore_ascii_case("true"))
        };
        let monitor = enabled("core.fsmonitor");
        let untracked = enabled("core.untrackedcache");
        let Some((index, root)) = layout else {
            return hardened();
        };
        if must_harden || (!monitor && !untracked) {
            return hardened();
        }
        // Before Git 2.37, "true" can run as a hook and hide edits.
        if !self.git_at_least(cwd, 37, cancel).await {
            return hardened();
        }
        // Git 2.38 added --format, avoiding paths and hashes in the bounded listing.
        let modes_only = self.git_at_least(cwd, 38, cancel).await;
        let stamp = |path: &str| index_stamp(Path::new(path)).map(|stamp| stamp.key).ok();
        let Some(before) = stamp(index) else {
            return hardened();
        };
        let root = PathBuf::from(root);
        let load = async {
            let listing = if modes_only {
                "--format=%(objectmode)"
            } else {
                "--stage"
            };
            let args = WORKSPACE_HARDENED_CONFIG_ARGS
                .into_iter()
                .chain(["ls-files", listing, "-z"]);
            let result = Call::new("GitVcsDriver.statusDetails.gitlinks", &root, args)
                .max_output(METADATA_MAX_OUTPUT_BYTES)
                .run(self.git(), cancel)
                .await;
            match result {
                Ok(output) => Ok(!output
                    .stdout
                    .split('\0')
                    .any(|entry| entry.starts_with("160000"))),
                // An oversized listing stays ineligible until the index changes.
                Err(error) if error.output_length.is_some() => Ok(false),
                Err(error) => Err(error),
            }
        };
        let eligible = self
            .inner
            .local
            .without_gitlinks
            .get_or_load(
                &(root.clone(), before.clone(), modes_only),
                |_| Duration::from_secs(u32::MAX.into()),
                load,
            )
            .await
            .unwrap_or(false);
        if !eligible || stamp(index) != Some(before) {
            return hardened();
        }
        vec![
            "-c".to_owned(),
            format!("core.fsmonitor={monitor}"),
            "-c".to_owned(),
            format!("core.untrackedCache={untracked}"),
        ]
    }

    fn forget_refresh(&self, index: Option<&Path>) {
        if let Some(index) = index {
            lock(&self.inner.local.refreshed).remove(index);
        }
    }

    fn record_refresh(&self, index: &Path, key: String) {
        lock(&self.inner.local.refreshed).insert(index.to_path_buf(), (key, now_seconds()));
    }

    /// Refreshes a private copy of the index, so status reads save stale stat data without
    /// holding `index.lock` while git re-hashes files. True when nothing needed refreshing.
    async fn save_index_refresh(
        &self,
        cwd: &Path,
        index: &Path,
        lfs: Option<&Path>,
        may_reuse: bool,
        timeout: Option<Duration>,
        cancel: &CancellationToken,
    ) -> bool {
        // Once refreshed, repeating this while the index is unchanged does nothing. Waiting for
        // the next whole second avoids whole-second ctime ambiguity.
        let skipped = may_reuse
            && lock(&self.inner.local.refreshed)
                .get(index)
                .is_some_and(|(key, at)| {
                    now_seconds() > *at && index_stamp(index).is_ok_and(|now| now.key == *key)
                });
        if skipped {
            return true;
        }
        if let Err(error) = self.refresh_copy(cwd, index, lfs, timeout, cancel).await {
            tracing::debug!(%error, "could not save a refreshed index");
        }
        false
    }

    async fn refresh_copy(
        &self,
        cwd: &Path,
        index: &Path,
        lfs: Option<&Path>,
        timeout: Option<Duration>,
        cancel: &CancellationToken,
    ) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        let original = index_stamp(index)?;
        let number = self.inner.local.copies.fetch_add(1, Ordering::Relaxed) + 1;
        let mut copy = index.as_os_str().to_owned();
        copy.push(format!(".vanish-refresh-{}-{number}", std::process::id()));
        let copy = PathBuf::from(copy);
        if tokio::fs::try_exists(&copy).await? {
            return Err("a refresh copy of this name exists".into());
        }
        tokio::fs::copy(index, &copy).await?;
        let _remove = RemoveOnDrop(copy.clone());
        // A newer timestamp can make Git trust racily clean entries. Round down to whole seconds
        // if the file system rounds the time up.
        set_modified(&copy, original.modified)?;
        let mut copied = index_stamp(&copy)?;
        if copied.modified > original.modified {
            let since = original.modified.duration_since(UNIX_EPOCH)?;
            set_modified(&copy, UNIX_EPOCH + Duration::from_secs(since.as_secs()))?;
            copied = index_stamp(&copy)?;
        }
        if copied.modified > original.modified {
            return Ok(());
        }
        let mut call = Call::new(
            "GitVcsDriver.statusDetails.refreshIndex",
            cwd,
            [
                // Keep fsmonitor off for index writes and leave the untracked cache alone.
                "-c",
                "core.fsmonitor=false",
                "-c",
                "core.untrackedCache=keep",
                // The real index keeps its shared index until the swap, which may not happen.
                "-c",
                "splitIndex.sharedIndexExpire=never",
                "update-index",
                "-q",
                "--ignore-submodules",
                "--refresh",
            ],
        )
        .allow_failure()
        .env("GIT_INDEX_FILE", &copy);
        if let Some(lfs) = lfs {
            call = call.config("lfs.storage", lfs);
        }
        if let Some(timeout) = timeout {
            call = call.timeout(timeout);
        }
        let result = call.run(self.git(), cancel).await?;
        if !matches!(result.exit_code, 0 | 1) {
            return Ok(());
        }
        let refreshed = index_stamp(&copy)?;
        if refreshed.key == copied.key {
            self.record_refresh(index, original.key);
            return Ok(());
        }
        // A size change can mean Git dropped an extension.
        if refreshed.size != original.size {
            return Ok(());
        }
        let (refreshed_bytes, current) =
            tokio::try_join!(tokio::fs::read(&copy), tokio::fs::read(index))?;
        if refreshed_bytes == current {
            self.record_refresh(index, original.key);
            return Ok(());
        }
        let mut lock_path: OsString = index.as_os_str().to_owned();
        lock_path.push(".lock");
        // Nothing awaits from here, so the lock is never left behind.
        std::fs::File::create_new(&lock_path)?;
        let _unlock = RemoveOnDrop(PathBuf::from(lock_path));
        // Rename the file Git wrote to keep its timestamp and avoid a shared inode.
        if index_stamp(index)?.key == original.key {
            std::fs::rename(&copy, index)?;
            self.record_refresh(index, index_stamp(index)?.key);
        }
        Ok(())
    }

    async fn on_windows_drive(&self, cwd: &Path) -> bool {
        if self.inner.local.mount_info.is_empty() {
            return false;
        }
        // A symlinked alias must classify by the mount the checkout really lives on.
        let physical = paths::real_path(cwd).await;
        on_windows_mount(&self.inner.local.mount_info, &physical.to_string_lossy())
    }

    /// Whether the index on a drive mount holds current stats. The refresh runs in the
    /// background, since re-hashing a Windows-written index can outlast the poll.
    async fn drive_index_ready(
        &self,
        cwd: &Path,
        worktree_root: Option<&Path>,
        index: &Path,
        common_dir: Option<PathBuf>,
    ) -> bool {
        let stamp = |index: &Path| index_stamp(index).map(|stamp| stamp.key).ok();
        let refreshed = || {
            let current = stamp(index);
            lock(&self.inner.local.refreshed)
                .get(index)
                .is_some_and(|(key, _)| Some(key) == current.as_ref())
        };
        if refreshed() {
            return true;
        }
        let Some(current) = stamp(index) else {
            return false;
        };
        if lock(&self.inner.local.failed_drive_refreshes).get(index) == Some(&current) {
            return false;
        }
        let key = cache_path(worktree_root.unwrap_or(cwd));
        let mut done = {
            let mut running = self
                .inner
                .local
                .drive_refreshes
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            match running.get(&key) {
                Some(done) => done.clone(),
                None => {
                    let (finished, done) = watch::channel(false);
                    running.insert(key.clone(), done.clone());
                    let status = self.clone();
                    let (cwd, index) = (cwd.to_path_buf(), index.to_path_buf());
                    tokio::spawn(async move {
                        let lfs = common_dir.as_deref().and_then(private_lfs);
                        let cancel = status.inner.shutdown.clone();
                        status
                            .save_index_refresh(
                                &cwd,
                                &index,
                                lfs.as_ref().map(tempfile::TempDir::path),
                                false,
                                Some(DRIVE_INDEX_REFRESH_TIMEOUT),
                                &cancel,
                            )
                            .await;
                        let now = index_stamp(&index).map(|stamp| stamp.key).ok();
                        let saved = lock(&status.inner.local.refreshed)
                            .get(&index)
                            .is_some_and(|(key, _)| Some(key) == now.as_ref());
                        let mut failed = lock(&status.inner.local.failed_drive_refreshes);
                        if saved {
                            failed.remove(&index);
                        } else {
                            failed.insert(index.clone(), current);
                        }
                        drop(failed);
                        status
                            .inner
                            .local
                            .drive_refreshes
                            .lock()
                            .unwrap_or_else(PoisonError::into_inner)
                            .remove(&key);
                        let _ = finished.send(true);
                    });
                    done
                }
            }
        };
        let _ = tokio::time::timeout(DRIVE_INDEX_REFRESH_WAIT, done.wait_for(|done| *done)).await;
        refreshed()
    }
}

/// git-lfs's clean filter copies each file into `<lfs.storage>/tmp` while hashing it and strands
/// that copy when killed. `tmp_objdir-` lets gc collect the folder if the server dies first.
fn private_lfs(common_dir: &Path) -> Option<tempfile::TempDir> {
    tempfile::Builder::new()
        .prefix("tmp_objdir-vanish-status-")
        .tempdir_in(common_dir.join("objects"))
        .ok()
}

pub(super) fn is_default_name(name: Option<&str>, default: Option<&str>) -> bool {
    name.is_some_and(|name| match default {
        Some(default) => name == default,
        None => name == "main" || name == "master",
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drive_mounts_are_told_from_linux_mounts_below_them() {
        let info = "22 1 8:1 / / rw - ext4 /dev/sda rw\n\
            40 22 0:30 / /mnt/c rw - 9p C:\\134 rw,aname=drvfs;path=C:\\;uid=1000\n\
            41 40 8:2 / /mnt/c/linux rw - ext4 /dev/sdb rw";
        assert!(on_windows_mount(info, "/mnt/c/repo"));
        assert!(!on_windows_mount(info, "/mnt/c/linux/repo"));
        assert!(!on_windows_mount(info, "/home/me"));
    }
}
