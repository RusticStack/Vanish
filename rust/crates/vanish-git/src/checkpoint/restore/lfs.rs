//! Prove local availability before a restore can touch either files or staging.

use std::collections::BTreeSet;
use std::path::Path;

use tokio_util::sync::CancellationToken;

use super::{Checkpoints, OPERATION, enabled};
use crate::checkpoint::{WORKSPACE_FILES_MAX_OUTPUT_BYTES, last_config_value};
use crate::error::{OutputStream, VcsError};
use crate::git::{CHECKPOINT_LFS_URL, GitCommand, chomp};
use crate::{lfs, paths};

/// Reuse restore's existing listing. A name can span two output chunks.
#[derive(Default)]
pub(super) struct Attributes {
    found: bool,
    partial: Vec<u8>,
}

impl Attributes {
    pub(super) fn observe(&mut self, bytes: &[u8]) {
        if self.found {
            return;
        }
        for part in bytes.split_inclusive(|&byte| byte == 0) {
            if !part.ends_with(&[0]) {
                self.partial.extend_from_slice(part);
                break;
            }
            if self.partial.is_empty() {
                self.found = part.ends_with(b".gitattributes\0");
            } else {
                self.partial.extend_from_slice(part);
                self.found = self.partial.ends_with(b".gitattributes\0");
                self.partial.clear();
            }
            if self.found {
                break;
            }
        }
    }

    pub(super) async fn may_use_lfs(&self, cwd: &Path, config: &str) -> bool {
        let configured = ["filter.lfs.process", "filter.lfs.smudge"]
            .iter()
            .any(|key| {
                last_config_value(config, key)
                    .flatten()
                    .is_some_and(|v| !v.is_empty())
            });
        if !configured {
            return false;
        }
        // A subfolder or linked worktree can inherit attributes outside this listing.
        self.found
            || last_config_value(config, "core.attributesfile").is_some()
            || !tokio::fs::metadata(cwd.join(".git"))
                .await
                .is_ok_and(|m| m.is_dir())
            || tokio::fs::try_exists(cwd.join(".git/info/attributes"))
                .await
                .unwrap_or(true)
    }
}

fn unavailable(cwd: &Path) -> VcsError {
    VcsError::exit(
        OPERATION,
        "git restore",
        cwd,
        1,
        "Cannot undo until the checkpoint’s Git LFS objects are available locally. Check the large files and try again.",
    )
}

fn probe(cwd: &Path) -> GitCommand {
    GitCommand::new(OPERATION, cwd)
        .env("GIT_NO_LAZY_FETCH", "1")
        .env_remove("GIT_CONFIG")
        .env_remove("GIT_CONFIG_PARAMETERS")
        .max_output(WORKSPACE_FILES_MAX_OUTPUT_BYTES)
        .fail_on_output_limit()
}

pub(super) async fn check(
    checkpoints: &Checkpoints,
    cwd: &Path,
    commit: &str,
    scope: &[String],
    config: &str,
    cancel: &CancellationToken,
) -> Result<bool, VcsError> {
    let listing = probe(cwd)
        .env("GIT_ATTR_SOURCE", commit)
        .args(["ls-files", "-z", "--cached", "--full-name", "--deduplicate"])
        .arg(format!("--with-tree={commit}"))
        .args(["--", ":(attr:filter=lfs)"])
        .args(&scope[1..]);
    let mut files = checkpoints.run(listing, cancel).await?;
    if files.stdout_invalid_utf8 {
        return Err(unavailable(cwd));
    }
    if enabled(config, "core.sparsecheckout") && !files.stdout.is_empty() {
        let rules = probe(cwd)
            .args(["sparse-checkout", "check-rules", "-z"])
            .stdin(files.stdout);
        files = checkpoints.run(rules, cancel).await?;
    }
    if files.stdout.is_empty() {
        return Ok(false);
    }
    // Git LFS applies insteadOf even to an explicit file URL. Never follow such a rewrite.
    if config.split_terminator('\0').any(|entry| {
        entry.split_once('\n').is_some_and(|(key, value)| {
            key.starts_with("url.")
                && key.ends_with(".insteadof")
                && CHECKPOINT_LFS_URL.starts_with(value)
        })
    }) {
        return Err(VcsError::exit(
            OPERATION,
            "git restore",
            cwd,
            1,
            "Git would redirect the local Git LFS address. Check the URL rewrite settings before undoing.",
        ));
    }
    let input: String = files
        .stdout
        .split_terminator('\0')
        .map(|file| format!("{commit}:{file}\0"))
        .collect();
    let sizes = probe(cwd)
        .args(["cat-file", "--batch-check", "-Z"])
        .stdin(input);
    let sizes = checkpoints.run(sizes, cancel).await?;
    let mut blobs = BTreeSet::new();
    for row in sizes.stdout.split_terminator('\0') {
        // A path only present in the current index will be removed, not checked out.
        if row.ends_with(" missing") {
            continue;
        }
        let Some((oid, size)) = row.split_once(" blob ") else {
            continue;
        };
        if size
            .parse::<u64>()
            .is_ok_and(|bytes| bytes < lfs::POINTER_MAX_BYTES)
        {
            blobs.insert(oid);
        }
    }
    if blobs.is_empty() {
        return Ok(false);
    }
    let common = probe(cwd).args(["rev-parse", "--path-format=absolute", "--git-common-dir"]);
    let common = checkpoints.run(common, cancel).await?;
    let storage = last_config_value(config, "lfs.storage")
        .flatten()
        .filter(|v| !v.is_empty())
        .unwrap_or("lfs");
    let objects = paths::resolve(chomp(&common.stdout), storage).join("objects");
    let blobs: Vec<_> = blobs.into_iter().collect();
    let mut found = false;
    for batch in blobs.chunks(512) {
        let command = probe(cwd)
            .args(["cat-file", "--batch"])
            .stdin(batch.join("\n") + "\n")
            .max_output(1024 * 1024);
        // Non-pointer blobs can be binary, so split the batch by byte length, before decoding.
        let mut bytes = Vec::new();
        let mut collect = |stream, chunk: &[u8]| {
            if stream == OutputStream::Stdout {
                bytes.extend_from_slice(chunk);
            }
        };
        checkpoints
            .git()
            .run_streaming(command, &mut collect, cancel)
            .await?;
        let (root, count, stop) = (objects.clone(), batch.len(), cancel.clone());
        let local = tokio::task::spawn_blocking(move || available(&bytes, count, &root, &stop))
            .await
            .map_err(|_| unavailable(cwd))?;
        if cancel.is_cancelled() {
            return Err(VcsError::Cancelled);
        }
        found |= local.ok_or_else(|| unavailable(cwd))?;
    }
    Ok(found)
}

// Keep a batch's metadata reads on one worker. The filter itself reads the full objects.
fn available(
    mut rest: &[u8],
    count: usize,
    objects: &Path,
    cancel: &CancellationToken,
) -> Option<bool> {
    let mut found = false;
    for _ in 0..count {
        if cancel.is_cancelled() {
            return None;
        }
        let end = rest.iter().position(|&b| b == b'\n')?;
        let header = std::str::from_utf8(&rest[..end]).ok()?;
        let size = header.split_once(" blob ")?.1.parse().ok()?;
        let (blob, next) = rest[end + 1..].split_at_checked(size)?;
        rest = next.strip_prefix(b"\n")?;
        if let Some((oid, size)) = std::str::from_utf8(blob).ok().and_then(lfs::pointer) {
            found = true;
            if size > 0 {
                let path = objects.join(&oid[..2]).join(&oid[2..4]).join(oid);
                let metadata = std::fs::symlink_metadata(path).ok()?;
                if !metadata.is_file() || metadata.len() != size {
                    return None;
                }
            }
        }
    }
    Some(found)
}
