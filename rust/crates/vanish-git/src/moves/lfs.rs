//! Git LFS files move as their pointers, so the files they stand for must be on the remote.

use std::collections::HashSet;
use std::path::Path;

use super::error::MoveError;
use super::run::{Run, command};

/// Pointer files are smaller than this: the spec's limit, and git-lfs's own cutoff.
const POINTER_MAX_BYTES: u64 = 1024;
/// 250 SHA-256 ids are about 16,000 characters, well under Windows' 32,767 for a command line.
const GREP_BATCH: usize = 250;

/// The blobs in `tree` that are pointers. Only blobs small enough are read: searching the whole
/// tree costs seconds and gigabytes of memory in a repository with large binaries.
async fn pointers(
    run: Run<'_>,
    repository: &Path,
    tree: &str,
) -> Result<(HashSet<String>, Option<u64>), MoveError> {
    let mut candidates = HashSet::new();
    let mut bytes = Some(0_u64);
    let listing = command(
        repository,
        ["ls-tree", "-r", "-l", "-z", "--full-tree", tree],
    );
    run.records(listing, 0, |entry| {
        let Some((header, _)) = entry.split_once('\t') else {
            bytes = None;
            return;
        };
        let mut fields = header.split_ascii_whitespace().skip(1);
        let kind = fields.next();
        if kind == Some("commit") {
            return;
        }
        let (Some("blob"), Some(oid), Some(size)) = (
            kind,
            fields.next(),
            fields.next().and_then(|size| size.parse::<u64>().ok()),
        ) else {
            bytes = None;
            return;
        };
        // The receiving submodule uses this same walk for its capacity check.
        bytes = bytes.and_then(|total| total.checked_add(size));
        if size < POINTER_MAX_BYTES {
            candidates.insert(oid.to_owned());
        }
    })
    .await?;
    let candidates: Vec<String> = candidates.into_iter().collect();
    let mut pointers = HashSet::new();
    for batch in candidates.chunks(GREP_BATCH) {
        let grep = command(
            repository,
            [
                "grep",
                "--name-only",
                "-z",
                "--all-match",
                "--extended-regexp",
                "-e",
                "^version https://(git-lfs[.]github[.]com|hawser[.]github[.]com)/spec/v1\r?$",
                "-e",
                "^oid sha256:[0-9a-f]{64}\r?$",
                "-e",
                "^size [0-9]+\r?$",
            ],
        )
        .args(batch)
        .arg("--")
        .allow_failure();
        let found = run.run(grep).await?;
        // Exit 1 means no blob matches.
        if !matches!(found.exit_code, 0 | 1) || found.stdout_truncated {
            return Err(MoveError::refused(
                "grep",
                "The checkout could not be checked for Git LFS files.",
            ));
        }
        let blobs = found.stdout.split('\0').filter(|blob| !blob.is_empty());
        pointers.extend(blobs.map(str::to_owned));
    }
    Ok((pointers, bytes))
}

/// A submodule is cloned there under its own LFS settings, which a move does not vet.
pub(super) async fn require_none(
    run: Run<'_>,
    repository: &Path,
    tree: &str,
) -> Result<(), MoveError> {
    check_submodule(run, repository, tree).await.map(drop)
}

/// Reuse the LFS scan to size a submodule after its pinned commit is available.
pub(super) async fn check_submodule(
    run: Run<'_>,
    repository: &Path,
    tree: &str,
) -> Result<Option<u64>, MoveError> {
    let (found, bytes) = pointers(run, repository, tree).await?;
    if found.is_empty() {
        return Ok(bytes);
    }
    Err(MoveError::refused(
        "grep",
        "Thread moves do not support Git LFS files inside submodules.",
    ))
}

/// The two trees of a checkout whose index is restored there.
#[derive(Debug, Clone, Copy)]
pub(super) struct CheckoutTrees<'a> {
    pub(super) index: &'a str,
    pub(super) working: &'a str,
}

/// Whether `trees` hold LFS pointers, after checking that `remote` has every file they name.
pub(super) async fn require_on_remote(
    run: Run<'_>,
    top_level: &Path,
    tip: &str,
    remote: Option<&str>,
    trees: &[&str],
    checkout: Option<CheckoutTrees<'_>>,
) -> Result<bool, MoveError> {
    let mut missing = HashSet::new();
    for tree in trees.iter().collect::<HashSet<_>>() {
        missing.extend(pointers(run, top_level, tree).await?.0);
    }
    if missing.is_empty() {
        return Ok(false);
    }
    let unstaged = match checkout {
        Some(trees) if trees.index != trees.working => {
            changes_a_pointer(run, top_level, trees, &missing).await?
        }
        _ => false,
    };
    if let Some(remote) = remote {
        remove_pushed(run, top_level, tip, remote, &mut missing).await?;
    }
    if !missing.is_empty() {
        return Err(MoveError::refused(
            "lfs",
            "Git LFS files changed here are not on the remote yet. Commit and push them, then move again.",
        ));
    }
    if unstaged {
        return Err(MoveError::refused(
            "lfs",
            "Stage the changes to Git LFS files before moving, so git lfs pull preserves the same files there.",
        ));
    }
    Ok(true)
}

/// `git lfs pull` fills the files of the index. After an unstaged rename it would bring the old
/// path back and leave the new one a pointer, so paths are compared as well as blobs.
async fn changes_a_pointer(
    run: Run<'_>,
    top_level: &Path,
    trees: CheckoutTrees<'_>,
    pointers: &HashSet<String>,
) -> Result<bool, MoveError> {
    let diff = command(
        top_level,
        [
            "diff-tree",
            "-r",
            "--raw",
            "--no-abbrev",
            "--no-renames",
            "-z",
            trees.index,
            trees.working,
        ],
    );
    let (mut changed, mut is_header) = (false, true);
    run.records(diff, 0, |record| {
        if is_header {
            let mut blobs = record.split(' ').skip(2);
            let (before, after) = (blobs.next(), blobs.next());
            changed |= before != after
                && [before, after]
                    .into_iter()
                    .flatten()
                    .any(|blob| pointers.contains(blob));
        }
        is_header = !is_header;
    })
    .await?;
    Ok(changed)
}

/// Removes the pointers that the history `remote` has names.
async fn remove_pushed(
    run: Run<'_>,
    top_level: &Path,
    tip: &str,
    remote: &str,
    pointers: &mut HashSet<String>,
) -> Result<(), MoveError> {
    let remotes = format!("--remotes={remote}");
    let mut bases = Vec::new();
    let mut pushed = true;
    let unpushed = command(
        top_level,
        ["rev-list", "--boundary", tip, "--not", &remotes],
    );
    run.records(unpushed, b'\n', |line| {
        pushed = false;
        if let Some(base) = line.trim().strip_prefix('-') {
            bases.push(base.to_owned());
        }
    })
    .await?;
    if pushed {
        bases.push(tip.to_owned());
    }
    for base in &bases {
        if pointers.is_empty() {
            return Ok(());
        }
        let blobs = command(
            top_level,
            [
                "ls-tree",
                "-r",
                "-z",
                "--full-tree",
                "--format=%(objectname)",
                base,
            ],
        );
        run.records(blobs, 0, |blob| {
            pointers.remove(blob);
        })
        .await?;
    }
    if pointers.is_empty() {
        return Ok(());
    }
    // A restored file can be in none of those trees but still in the remote's history.
    let history = command(
        top_level,
        ["rev-list", "--objects", "--no-object-names", &remotes],
    );
    run.records(history, b'\n', |oid| {
        pointers.remove(oid.trim());
    })
    .await
}
