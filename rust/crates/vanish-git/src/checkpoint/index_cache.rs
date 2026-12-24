//! Each checkpoint scope keeps the scratch index of its last capture, so the next capture's
//! `git add` trusts the stat data of files it already hashed instead of rehashing every untracked
//! or modified file. The indexes live in the common Git directory, never in the work tree.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use tokio_util::sync::CancellationToken;

use super::capture::{mtime_seconds, set_mtime};
use super::{
    Checkpoints, INDEX_CONFIG, enabled, index_file, last_config_value, or_else, text_path,
};
use crate::error::VcsError;
use crate::git::{CHECKPOINT_CAPTURE_OPERATION as OPERATION, EnvChanges, GitCommand};
use crate::paths;

const DIRECTORY: &str = "vanish-checkpoint-indexes";
/// Archived threads stop capturing; their indexes age out instead of waiting for a delete.
const IDLE: Duration = Duration::from_secs(14 * 24 * 60 * 60);
const MAX_INDEXES: usize = 32;
const LIST_MAX_OUTPUT_BYTES: usize = 16 * 1024 * 1024;

#[derive(Default)]
pub(super) struct IndexCache {
    last_saved: Mutex<Option<Location>>,
}

/// Where one scope keeps the index of one folder.
#[derive(Debug, Clone)]
pub(super) struct Location {
    scope: String,
    cwd: String,
    directory: PathBuf,
}

#[derive(Serialize, Deserialize)]
struct Meta {
    scope: String,
    cwd: String,
    tree: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    checksum: Option<String>,
    fingerprint: String,
}

/// Refs of one scope differ only in their last segment, the ordinal.
fn scope_of(checkpoint_ref: &str) -> &str {
    checkpoint_ref
        .rfind('/')
        .map_or("", |at| &checkpoint_ref[..=at])
}

/// Names directories that outlive this process: with another hash they would be orphans.
fn hash_hex(value: &str) -> String {
    let units: Vec<u16> = value.encode_utf16().collect();
    let mut hash: i32 = 5381;
    for &unit in units.iter().rev() {
        hash = hash.wrapping_mul(33) ^ i32::from(unit);
    }
    let bits = hash as u32;
    let optimized = (bits & 0xbfff_ffff) | ((bits >> 1) & 0x4000_0000);
    format!("{optimized:08x}")
}

impl Location {
    pub(super) fn new(common_dir: &Path, checkpoint_ref: &str, cwd: &Path) -> Self {
        let scope = scope_of(checkpoint_ref);
        let cwd = text_path(cwd);
        let directory = paths::join(
            paths::join(common_dir, DIRECTORY),
            format!("{}-{}", hash_hex(scope), hash_hex(&cwd)),
        );
        Self {
            scope: scope.to_owned(),
            cwd,
            directory,
        }
    }
}

/// Removes the capture indexes of scopes whose refs were deleted. Best effort.
pub(super) async fn remove_for_scopes(common_dir: &Path, scopes: &[String]) {
    let root = paths::join(common_dir, DIRECTORY);
    let prefixes: Vec<String> = scopes
        .iter()
        .map(|scope| format!("{}-", hash_hex(scope)))
        .collect();
    let Ok(mut entries) = tokio::fs::read_dir(&root).await else {
        return;
    };
    while let Ok(Some(entry)) = entries.next_entry().await {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if prefixes.iter().any(|prefix| name.starts_with(prefix)) {
            let _ = tokio::fs::remove_dir_all(entry.path()).await;
        }
    }
}

/// The trailer of an index, a digest over all of it, which a rewritten file cannot fake.
pub(super) async fn checksum(path: &Path) -> Option<[u8; 32]> {
    use tokio::io::{AsyncReadExt, AsyncSeekExt};
    let mut file = tokio::fs::File::open(path).await.ok()?;
    let size = file.metadata().await.ok()?.len();
    // Header is 12 bytes; the trailer is a SHA-1 or SHA-256 digest, read as the last 32 bytes.
    if size < 44 {
        return None;
    }
    file.seek(std::io::SeekFrom::Start(size - 32)).await.ok()?;
    let mut tail = [0_u8; 32];
    file.read_exact(&mut tail).await.ok()?;
    // `index.skipHash` writes a zero trailer, which identifies nothing.
    tail[12..].iter().any(|&byte| byte != 0).then_some(tail)
}

pub(super) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// What identifies a file's content without reading it.
async fn stat_signature(path: &Path) -> String {
    let Ok(metadata) = tokio::fs::metadata(path).await else {
        return "-".to_owned();
    };
    let nanos = |time: std::io::Result<SystemTime>| {
        time.ok()
            .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
            .map(|since| since.as_nanos().to_string())
            .unwrap_or_default()
    };
    #[cfg(unix)]
    let identity = std::os::unix::fs::MetadataExt::ino(&metadata).to_string();
    #[cfg(windows)]
    let identity = nanos(metadata.created());
    format!(
        "{}:{}:{identity}",
        nanos(metadata.modified()),
        metadata.len()
    )
}

pub(super) struct Claim<'a> {
    pub location: &'a Location,
    pub fingerprint: &'a str,
    pub top_level: &'a Path,
    pub prefix: &'a str,
    pub exclude_paths: &'a [String],
    pub head: &'a str,
    pub index_file: &'a Path,
    pub env: &'a EnvChanges,
}

pub(super) struct Claimed {
    pub tree: String,
    pub checksum: Option<String>,
}

pub(super) struct Unchanged<'a> {
    pub cwd: &'a Path,
    pub common_dir: &'a Path,
    pub checkpoint_ref: &'a str,
    pub top_level: &'a Path,
    pub prefix: &'a str,
    pub exclude_paths: &'a [String],
    /// The commit the index was captured on.
    pub head: &'a str,
    pub tree: &'a str,
    pub user_index: &'a Path,
}

/// Which paths, from the work tree root, a capture stages. `None` to rebuild.
struct Staged {
    prefix: String,
    excluded: Vec<String>,
}

impl Staged {
    fn new(prefix: &str, exclude_paths: &[String]) -> Option<Self> {
        let excluded: Vec<String> = exclude_paths
            .iter()
            .map(|entry| {
                let entry = entry.strip_prefix("./").unwrap_or(entry);
                format!("{prefix}{}", entry.trim_end_matches('/'))
            })
            .collect();
        if excluded
            .iter()
            .any(|entry| entry == prefix || entry.split('/').any(|part| part == ".."))
        {
            return None;
        }
        Some(Self {
            prefix: prefix.to_owned(),
            excluded,
        })
    }

    fn contains(&self, path: &str) -> bool {
        path.starts_with(&self.prefix)
            && !self.excluded.iter().any(|entry| {
                path.strip_prefix(entry.as_str())
                    .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
            })
    }
}

/// Every leading directory of `path`, longest first.
fn parents(path: &str) -> impl Iterator<Item = &str> {
    path.rmatch_indices('/')
        .filter(|&(at, _)| at > 0)
        .map(|(at, _)| &path[..at])
}

impl Checkpoints {
    /// What decides the blob `git add` records for a file whose stat is unchanged, outside the
    /// files a capture stages: conversion config and attribute files above the folder or outside
    /// the tree.
    pub(super) async fn fingerprint(
        &self,
        cwd: &Path,
        config: &str,
        common_dir: &Path,
        top_level: &Path,
        prefix: &str,
        cancel: &CancellationToken,
    ) -> Result<String, VcsError> {
        let variable = |name: &str| {
            self.state
                .git
                .environment(&[], name)
                .filter(|value| !value.is_empty())
        };
        // Git expands ~, ~user and %(prefix) itself, so only a configured value costs a command.
        let global: Option<PathBuf> = if last_config_value(config, "core.attributesfile").is_none()
        {
            variable("XDG_CONFIG_HOME")
                .map(|base| paths::join(base, "git/attributes"))
                .or_else(|| {
                    variable("HOME").map(|home| paths::join(home, ".config/git/attributes"))
                })
        } else {
            let command = GitCommand::new(OPERATION, cwd)
                .args(["config", "--type=path", "--get", "core.attributesFile"])
                .allow_failure();
            let output = self.run(command, cancel).await?;
            let value = output.stdout.strip_suffix('\n').unwrap_or(&output.stdout);
            (!value.is_empty()).then(|| PathBuf::from(value))
        };
        // Files inside the folder are staged, so a change to a .gitattributes there shows in the
        // tree; an ignored one above it, the root included, does not.
        let mut directories = vec![""];
        directories.extend(
            prefix
                .match_indices('/')
                .filter(|&(at, _)| at + 1 < prefix.len())
                .map(|(at, _)| &prefix[..=at]),
        );
        let mut signatures = vec![
            stat_signature(&paths::join(common_dir, "info/attributes")).await,
            match global {
                // Git reads relative paths after moving to the work tree root.
                Some(global) => stat_signature(&paths::resolve(top_level, global)).await,
                None => "-".to_owned(),
            },
        ];
        for directory in directories {
            let file = paths::join(top_level, format!("{directory}.gitattributes"));
            signatures.push(stat_signature(&file).await);
        }
        Ok(format!("{config}\0{}", signatures.join("\0")))
    }

    /// Of captured paths HEAD lacks, the ones a rebuilt index would leave out: unstaged paths
    /// that are now ignored, and paths inside a directory that became a repository. `None` when
    /// Git cannot say.
    async fn no_longer_staged(
        &self,
        top_level: &Path,
        candidates: &[&str],
        cancel: &CancellationToken,
    ) -> Result<Option<HashSet<String>>, VcsError> {
        // ./ avoids leading : pathspec magic; check-ignore rejects --literal-pathspecs.
        let stdin: String = candidates
            .iter()
            .map(|path| format!("./{path}\0"))
            .collect();
        let command = GitCommand::new(OPERATION, top_level)
            .args(["check-ignore", "-z", "--stdin"])
            .max_output(stdin.len())
            .fail_on_output_limit()
            .stdin(stdin)
            .allow_failure();
        let output = self.run(command, cancel).await?;
        if output.exit_code > 1 {
            return Ok(None);
        }
        let ignored: HashSet<&str> = output
            .stdout
            .split('\0')
            .map(|path| path.strip_prefix("./").unwrap_or(path))
            .collect();
        let mut directories = HashSet::new();
        for path in candidates {
            for directory in parents(path) {
                if !directories.insert(directory) {
                    break;
                }
            }
        }
        let mut repositories = HashSet::new();
        for directory in directories {
            let git = paths::join(top_level, format!("{directory}/.git"));
            if tokio::fs::try_exists(git).await.unwrap_or(false) {
                repositories.insert(directory);
            }
        }
        Ok(Some(
            candidates
                .iter()
                .filter(|path| {
                    ignored.contains(**path)
                        || parents(path).any(|directory| repositories.contains(directory))
                })
                .map(|path| (*path).to_owned())
                .collect(),
        ))
    }

    /// Of captured paths HEAD lacks, the ones no longer spelled as on disk. Where the filesystem
    /// ignores case, `git add -A` matches a renamed file to the kept entry and keeps its old
    /// spelling; a rebuilt index records the new one.
    async fn respelled(
        &self,
        top_level: &Path,
        candidates: &[&str],
        fingerprint: &str,
        head: &str,
        cancel: &CancellationToken,
    ) -> Result<HashSet<String>, VcsError> {
        // The fingerprint starts with the capture's Git config. Unicode precomposition is a
        // macOS setting, so names are compared as they are.
        let ignores_case = enabled(fingerprint, "core.ignorecase");
        let precompose = last_config_value(fingerprint, "core.precomposeunicode").is_some();
        if !ignores_case && !precompose {
            return Ok(HashSet::new());
        }
        let mut directories = HashSet::from([""]);
        for path in candidates {
            directories.extend(path.match_indices('/').map(|(at, _)| &path[..at]));
        }
        let mut listings: HashMap<&str, HashSet<String>> = HashMap::new();
        for directory in directories {
            let Ok(mut entries) =
                tokio::fs::read_dir(paths::join(top_level, format!("{directory}/."))).await
            else {
                continue;
            };
            let mut names = HashSet::new();
            while let Ok(Some(entry)) = entries.next_entry().await {
                names.insert(entry.file_name().to_string_lossy().into_owned());
            }
            listings.insert(directory, names);
        }
        // The first component, with the folders before it, that is not on disk under this name.
        let misspelled = |path: &str| {
            let mut start = 0;
            let mut found = Vec::new();
            for part in path.split('/') {
                let parent = if start == 0 { "" } else { &path[..start - 1] };
                let end = start + part.len();
                if !listings
                    .get(parent)
                    .is_some_and(|names| names.contains(part))
                {
                    found.push((end, end == path.len()));
                }
                start = end + 1;
            }
            found
        };
        let suspects: Vec<&str> = candidates
            .iter()
            .copied()
            .filter(|path| !misspelled(path).is_empty())
            .collect();
        let mut folders: Vec<&str> = Vec::new();
        for path in &suspects {
            for (end, leaf) in misspelled(path) {
                if !leaf && !folders.contains(&&path[..end]) {
                    folders.push(&path[..end]);
                }
            }
        }
        if folders.is_empty() || !ignores_case {
            return Ok(suspects.into_iter().map(str::to_owned).collect());
        }
        // With core.ignorecase, Git spells a new file's folders as HEAD does, whatever the disk
        // says, so a folder HEAD tracks under this spelling is not a rename.
        let command = GitCommand::new(OPERATION, top_level)
            .args(["ls-tree", "-d", "--name-only", "-z", head, "--"])
            .args(&folders)
            .env("GIT_LITERAL_PATHSPECS", "1")
            .allow_failure()
            .max_output(LIST_MAX_OUTPUT_BYTES);
        let listed = self.run(command, cancel).await?;
        let mut tracked = HashSet::new();
        if listed.exit_code == 0 && !listed.stdout_truncated {
            // A folder listed with one beneath it is reported only through the deeper one.
            for folder in listed
                .stdout
                .split('\0')
                .filter(|folder| !folder.is_empty())
            {
                tracked.insert(folder);
                tracked.extend(parents(folder));
            }
        }
        Ok(suspects
            .into_iter()
            .filter(|path| {
                misspelled(path)
                    .into_iter()
                    .any(|(end, leaf)| leaf || !tracked.contains(&path[..end]))
            })
            .map(str::to_owned)
            .collect())
    }

    /// Moves the scope's index (or copies this folder's last saved one) to `index_file` and makes
    /// it hold what a rebuilt index would before `git add`: HEAD outside the staged pathspec and
    /// for changed gitlinks, and otherwise every captured path `git add -A` would still stage.
    /// `None` to rebuild.
    pub(super) async fn claim_index(
        &self,
        claim: Claim<'_>,
        cancel: &CancellationToken,
    ) -> Result<Option<Claimed>, VcsError> {
        or_else(self.try_claim(claim, cancel).await, None)
    }

    async fn try_claim(
        &self,
        claim: Claim<'_>,
        cancel: &CancellationToken,
    ) -> Result<Option<Claimed>, VcsError> {
        let location = claim.location;
        let recent = self
            .state
            .indexes
            .last_saved
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        let meta_name = "meta.json";
        let borrowed = match &recent {
            Some(recent)
                if recent.cwd == location.cwd
                    && recent.directory != location.directory
                    && recent.directory.parent() == location.directory.parent()
                    && !tokio::fs::try_exists(location.directory.join(meta_name))
                        .await
                        .unwrap_or(true) =>
            {
                Some(recent)
            }
            _ => None,
        };
        let source = borrowed.unwrap_or(location);
        let meta_file = source.directory.join(meta_name);
        let Ok(raw) = tokio::fs::read_to_string(&meta_file).await else {
            return Ok(None);
        };
        // Claimed before use: a capture that fails from here on leaves nothing to trust.
        if borrowed.is_none() && tokio::fs::remove_file(&meta_file).await.is_err() {
            return Ok(None);
        }
        let Ok(meta) = serde_json::from_str::<Meta>(&raw) else {
            return Ok(None);
        };
        if meta.scope != source.scope
            || meta.cwd != location.cwd
            || meta.fingerprint != claim.fingerprint
        {
            return Ok(None);
        }
        let index = source.directory.join(format!("index.{}", meta.tree));
        if borrowed.is_none() {
            // A rename keeps the index's timestamp, which Git's racy-entry check depends on.
            if tokio::fs::rename(&index, claim.index_file).await.is_err() {
                return Ok(None);
            }
        } else {
            // Leave the other scope's index for its own diff and next capture. A copy advances
            // the timestamp Git uses to detect racy edits, so round it down to the source's.
            let Some(at) = mtime_seconds(&index, -1)
                .await
                .and_then(|at| u64::try_from(at).ok())
                .filter(|&at| at > 0)
            else {
                return Ok(None);
            };
            if tokio::fs::copy(&index, claim.index_file).await.is_err()
                || set_mtime(claim.index_file, at).await.is_err()
            {
                return Ok(None);
            }
        }
        let Some(staged) = Staged::new(claim.prefix, claim.exclude_paths) else {
            return Ok(None);
        };

        let diff = GitCommand::new(OPERATION, claim.top_level)
            .args([
                "diff-tree",
                "-r",
                "-z",
                "--raw",
                "--no-abbrev",
                "--no-renames",
                &meta.tree,
                claim.head,
            ])
            .max_output(LIST_MAX_OUTPUT_BYTES)
            .fail_on_output_limit();
        let diff = self.run(diff, cancel).await?;
        // Records are ":<old mode> <new mode> <old oid> <new oid> <status>" NUL <path> NUL.
        let mut fields = diff.stdout.split('\0');
        let mut updates: Vec<String> = Vec::new();
        let mut candidates: Vec<(&str, &str)> = Vec::new();
        let mut kept: Vec<&str> = Vec::new();
        while let (Some(status), Some(path)) = (fields.next(), fields.next()) {
            let mut parts = status.strip_prefix(':').unwrap_or(status).split(' ');
            let old_mode = parts.next().unwrap_or("");
            let new_mode = parts.next().unwrap_or("");
            let old = parts.next().unwrap_or("");
            let new = parts.next().unwrap_or("");
            // U+FFFD marks a name that is not UTF-8 and cannot be fed back to Git from here.
            if path.contains('\u{FFFD}') {
                return Ok(None);
            }
            if !staged.contains(path)
                || old_mode == "000000"
                // add -A leaves an unpopulated submodule's entry as it finds it, and runs git
                // status inside a nested checkout whose gitlink HEAD lacks.
                || old_mode == "160000"
                || new_mode == "160000"
            {
                // HEAD's entry, as a rebuilt index holds it; add -A then decides as it would.
                updates.push(if new_mode == "000000" {
                    format!("0 {old}\t{path}")
                } else {
                    format!("{new_mode} {new}\t{path}")
                });
            } else if new_mode == "000000" {
                candidates.push((path, old));
            } else {
                kept.push(old);
            }
        }

        if !candidates.is_empty() {
            let paths: Vec<&str> = candidates.iter().map(|&(path, _)| path).collect();
            let Some(dropped) = self
                .no_longer_staged(claim.top_level, &paths, cancel)
                .await?
            else {
                return Ok(None);
            };
            let renamed = self
                .respelled(
                    claim.top_level,
                    &paths,
                    claim.fingerprint,
                    claim.head,
                    cancel,
                )
                .await?;
            for &(path, oid) in &candidates {
                if dropped.contains(path) || renamed.contains(path) {
                    updates.push(format!("0 {oid}\t{path}"));
                } else {
                    kept.push(oid);
                }
            }
        }

        if !kept.is_empty() {
            // Only refs keep objects from gc; a blob whose checkpoint was deleted may be gone.
            let mut seen = HashSet::new();
            kept.retain(|oid| seen.insert(*oid));
            let stdin: String = kept.iter().map(|oid| format!("{oid}\n")).collect();
            let command = GitCommand::new(OPERATION, claim.top_level)
                .args(["cat-file", "--batch-check=%(objectname) %(objecttype)"])
                .stdin(stdin)
                .max_output(kept.len() * 128)
                .fail_on_output_limit();
            let objects = self.run(command, cancel).await?;
            let present: HashSet<&str> = objects.stdout.split('\n').collect();
            if kept
                .iter()
                .any(|oid| !present.contains(format!("{oid} blob").as_str()))
            {
                return Ok(None);
            }
        }

        if !updates.is_empty() {
            // Restore the timestamp Git's racy check reads; update-index advances it.
            let Some(time) = mtime_seconds(claim.index_file, 0)
                .await
                .and_then(|at| u64::try_from(at).ok())
                .filter(|&at| at > 0)
            else {
                return Ok(None);
            };
            let stdin: String = updates.iter().map(|update| format!("{update}\0")).collect();
            let command = GitCommand::new(OPERATION, claim.top_level)
                .args(INDEX_CONFIG)
                .args(["update-index", "-z", "--index-info"])
                .envs(claim.env)
                .stdin(stdin);
            self.run(command, cancel).await?;
            if set_mtime(claim.index_file, time).await.is_err() {
                return Ok(None);
            }
        }
        Ok(Some(Claimed {
            tree: meta.tree,
            checksum: meta.checksum,
        }))
    }

    /// Whether a capture now would write `tree` again: the scope's index is the one that wrote
    /// it, and a capture's `git add -A` would change nothing a rebuilt index would not also
    /// hold. It only reads. False when Git cannot say.
    pub(super) async fn index_unchanged(
        &self,
        input: Unchanged<'_>,
        cancel: &CancellationToken,
    ) -> Result<bool, VcsError> {
        or_else(self.try_unchanged(input, cancel).await, false)
    }

    async fn try_unchanged(
        &self,
        input: Unchanged<'_>,
        cancel: &CancellationToken,
    ) -> Result<bool, VcsError> {
        let location = Location::new(input.common_dir, input.checkpoint_ref, input.cwd);
        let directory = &location.directory;
        let Ok(raw) = tokio::fs::read_to_string(directory.join("meta.json")).await else {
            return Ok(false);
        };
        let Ok(meta) = serde_json::from_str::<Meta>(&raw) else {
            return Ok(false);
        };
        if meta.tree != input.tree || meta.scope != location.scope || meta.cwd != location.cwd {
            return Ok(false);
        }
        let config = self
            .read_capture_config(input.cwd, OPERATION, cancel)
            .await?;
        let fingerprint = self
            .fingerprint(
                input.cwd,
                &format!("{}\0{}", config.exit_code, config.stdout),
                input.common_dir,
                input.top_level,
                input.prefix,
                cancel,
            )
            .await?;
        let Some(staged) = Staged::new(input.prefix, input.exclude_paths) else {
            return Ok(false);
        };
        if meta.fingerprint != fingerprint {
            return Ok(false);
        }
        let kept_index = directory.join(format!("index.{}", meta.tree));
        // The first column compares the index with HEAD, the second the files with the index.
        let command = GitCommand::new(OPERATION, input.cwd)
            .args(INDEX_CONFIG)
            .args([
                "status",
                "--porcelain=v2",
                "--branch",
                "-z",
                "--no-renames",
                "--untracked-files=all",
                // A gitlink records the commit a nested checkout is on, not the files in it.
                "--ignore-submodules=dirty",
                "--",
                ".",
            ])
            // A status that refreshes the index would rewrite the timestamp its racy check reads.
            .env("GIT_INDEX_FILE", &kept_index)
            .env("GIT_OPTIONAL_LOCKS", "0")
            .max_output(LIST_MAX_OUTPUT_BYTES);
        let status = self.run(command, cancel).await?;
        if status.stdout_truncated {
            return Ok(false);
        }
        let mut head = None;
        let mut added: Vec<&str> = Vec::new();
        let mut deleted: Vec<&str> = Vec::new();
        for record in status
            .stdout
            .split('\0')
            .filter(|record| !record.is_empty())
        {
            if record.starts_with("# ") {
                head = record.strip_prefix("# branch.oid ").or(head);
                continue;
            }
            if let Some(path) = record.strip_prefix("? ") {
                if staged.contains(path) {
                    return Ok(false);
                }
                continue;
            }
            // "1 <XY> <sub> <mH> <mI> <mW> <hH> <hI> <path>"; an unmerged entry is a change.
            let fields: Vec<&str> = record.splitn(9, ' ').collect();
            let &["1", state, _, _, index_mode, _, _, _, path] = fields.as_slice() else {
                return Ok(false);
            };
            let mut state = state.chars();
            let (staged_state, tree_state) = (state.next(), state.next());
            if !staged.contains(path) {
                // A capture holds HEAD's entry for a path it does not stage.
                if staged_state != Some('.') {
                    return Ok(false);
                }
                continue;
            }
            if tree_state != Some('.') {
                return Ok(false);
            }
            if !matches!(staged_state, Some('A' | 'D')) {
                continue;
            }
            // U+FFFD marks a name that is not UTF-8, which the checks below could not look up.
            if path.contains('\u{FFFD}') {
                return Ok(false);
            }
            if staged_state == Some('D') {
                deleted.push(path);
                continue;
            }
            // A rebuilt index stages a nested checkout HEAD lacks afresh; claim drops it.
            if index_mode == "160000" {
                return Ok(false);
            }
            added.push(path);
        }
        if head != Some(input.head) {
            return Ok(false);
        }
        // Status lists a file that came back as untracked, unless it is ignored; add -A stages it
        // either way, since HEAD tracks it. A dangling symlink counts as present.
        for path in &deleted {
            let file = paths::join(input.top_level, path);
            if tokio::fs::symlink_metadata(file).await.is_ok() {
                return Ok(false);
            }
        }
        // Status against the kept index skips newly force-added ignored paths; check the real one.
        let user_size = match tokio::fs::metadata(input.user_index).await {
            Ok(metadata) => Some(metadata.len()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(_) => return Ok(false),
        };
        if let Some(user_size) = user_size {
            let Ok(kept_metadata) = tokio::fs::metadata(&kept_index).await else {
                return Ok(false);
            };
            let mut needs_git = true;
            if user_size <= index_file::MAX_DIFF_BYTES
                && kept_metadata.len() <= index_file::MAX_DIFF_BYTES
            {
                let (Ok(user), Ok(kept)) = (
                    tokio::fs::read(input.user_index).await,
                    tokio::fs::read(&kept_index).await,
                ) else {
                    return Ok(false);
                };
                let ignored: HashSet<String> =
                    deleted.iter().map(|path| (*path).to_owned()).collect();
                let comparison = index_file::Comparison {
                    prefix: input.prefix,
                    ignore_case: enabled(&meta.fingerprint, "core.ignorecase"),
                    ignore_paths: (!ignored.is_empty()).then_some(&ignored),
                };
                needs_git = index_file::has_additional_entries(&user, Some(&kept), &comparison)
                    != Some(false);
            }
            if needs_git {
                let command = GitCommand::new(OPERATION, input.cwd)
                    .args([
                        "-c",
                        "diff.relative=false",
                        "diff",
                        "--cached",
                        "--name-only",
                        "-z",
                        "--no-renames",
                        "--ignore-submodules=none",
                        "--no-color",
                        "--no-ext-diff",
                        "--no-textconv",
                        "--ita-visible-in-index",
                        "--diff-filter=A",
                        "--",
                        ".",
                    ])
                    .args(super::excluded_pathspecs(input.exclude_paths))
                    .env("GIT_OPTIONAL_LOCKS", "0")
                    .max_output(LIST_MAX_OUTPUT_BYTES)
                    .fail_on_output_limit();
                let additions = self.run(command, cancel).await?;
                let captured: HashSet<&str> = added.iter().copied().collect();
                if additions
                    .stdout
                    .split('\0')
                    .any(|path| !path.is_empty() && !captured.contains(path))
                {
                    return Ok(false);
                }
            }
        }
        if added.is_empty() {
            return Ok(true);
        }
        if !self
            .respelled(
                input.top_level,
                &added,
                &meta.fingerprint,
                input.head,
                cancel,
            )
            .await?
            .is_empty()
        {
            return Ok(false);
        }
        Ok(self
            .no_longer_staged(input.top_level, &added, cancel)
            .await?
            .is_some_and(|dropped| dropped.is_empty()))
    }

    /// Keeps a published capture's index, hard-linked before anything else rewrote it, for the
    /// next one. Best effort.
    pub(super) async fn save_index(
        &self,
        location: &Location,
        index_file: &Path,
        tree: &str,
        fingerprint: &str,
    ) {
        if let Err(error) = self.try_save(location, index_file, tree, fingerprint).await {
            tracing::debug!(%error, "could not keep the capture index");
        }
        let _ = tokio::fs::remove_file(index_file).await;
    }

    async fn try_save(
        &self,
        location: &Location,
        index_file: &Path,
        tree: &str,
        fingerprint: &str,
    ) -> std::io::Result<()> {
        let directory = &location.directory;
        tokio::fs::create_dir_all(directory).await?;
        let index_checksum = checksum(index_file).await;
        // Named by its tree, so a racing save cannot pair one capture's index with another's meta.
        let name = format!("index.{tree}");
        tokio::fs::rename(index_file, directory.join(&name)).await?;
        let meta = Meta {
            scope: location.scope.clone(),
            cwd: location.cwd.clone(),
            tree: tree.to_owned(),
            checksum: index_checksum.map(|bytes| hex(&bytes)),
            fingerprint: fingerprint.to_owned(),
        };
        let meta_file = directory.join("meta.json");
        let temporary = directory.join("meta.json.tmp");
        tokio::fs::write(&temporary, serde_json::to_vec(&meta)?).await?;
        tokio::fs::rename(&temporary, &meta_file).await?;
        *self
            .state
            .indexes
            .last_saved
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(location.clone());

        let mut entries = tokio::fs::read_dir(directory).await?;
        while let Some(entry) = entries.next_entry().await? {
            let entry_name = entry.file_name();
            let entry_name = entry_name.to_string_lossy();
            if entry_name.starts_with("index.") && entry_name != name.as_str() {
                let _ = tokio::fs::remove_file(entry.path()).await;
            }
        }

        let Some(root) = directory.parent() else {
            return Ok(());
        };
        let mut others = Vec::new();
        let mut entries = tokio::fs::read_dir(root).await?;
        while let Some(entry) = entries.next_entry().await? {
            let path = entry.path();
            if path == *directory {
                continue;
            }
            let modified = entry
                .metadata()
                .await
                .and_then(|metadata| metadata.modified())
                .unwrap_or(UNIX_EPOCH);
            others.push((modified, path));
        }
        others.sort_by_key(|&(modified, _)| std::cmp::Reverse(modified));
        let now = SystemTime::now();
        for (at, (modified, path)) in others.into_iter().enumerate() {
            let idle = now.duration_since(modified).unwrap_or_default();
            if at >= MAX_INDEXES - 1 || idle > IDLE {
                let _ = tokio::fs::remove_dir_all(path).await;
            }
        }
        Ok(())
    }
}
