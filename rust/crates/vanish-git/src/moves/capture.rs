//! What a move saw before it made any commits. Git's status alone cannot distinguish
//! two edits of an already dirty file, or edits hidden by assume-unchanged.

use std::collections::BTreeSet;
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use sha2::{Digest as _, Sha256};
use tokio_util::sync::CancellationToken;

use super::run::{Run, command, status};
use super::{MoveError, MoveGit, TrackedFolder};
use crate::status::record_path;

/// Changed working files before compression. No object, ref or private index is made to
/// calculate this estimate.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Preview {
    pub estimated_bytes: u64,
    pub untracked: Vec<String>,
    /// Ignored files and whole ignored directories, without descending into the latter.
    pub ignored: u64,
}

impl Preview {
    pub(super) fn include(&mut self, root: &Path, other: Self) {
        self.estimated_bytes = self.estimated_bytes.saturating_add(other.estimated_bytes);
        self.ignored += other.ignored;
        self.untracked.extend(
            other
                .untracked
                .into_iter()
                .map(|name| format!("[{}] {name}", root.display())),
        );
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Checkout {
    pub(super) root: PathBuf,
    fingerprint: [u8; 32],
}

/// The source state against which to check a package after sending it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Capture {
    pub(super) main: Checkout,
    pub(super) extras: Vec<Checkout>,
    pub(super) tracked: Vec<TrackedFolder>,
    pub(super) branches: Vec<(String, String)>,
    pub files: Preview,
}

impl MoveGit {
    /// Estimates changed file sizes and lists the nonignored files outside the index.
    ///
    /// # Errors
    /// If this checkout cannot be inspected or the operation was cancelled.
    pub async fn preview(
        &self,
        cwd: &Path,
        extras: &[PathBuf],
        cancel: &CancellationToken,
    ) -> Result<Preview, MoveError> {
        let run = Run::new(&self.git, cancel);
        let root = run.top_level(cwd).await?;
        let (mut preview, _) = inspect(run, &root, Inspect::Preview).await?;
        if !extras.is_empty() {
            let repository = run.common_dir(&root).await?;
            for cwd in extras {
                if !tokio::fs::try_exists(cwd).await.unwrap_or(false)
                    || !self.can_pack(cwd, cancel).await
                {
                    if cancel.is_cancelled() {
                        return Err(MoveError::Cancelled);
                    }
                    continue;
                }
                let extra = run.top_level(cwd).await?;
                if extra != root && run.common_dir(&extra).await? == repository {
                    let (files, _) = inspect(run, &extra, Inspect::Preview).await?;
                    preview.include(&extra, files);
                }
            }
        }
        Ok(preview)
    }

    /// Check once more after upload, before asking the other computer to take ownership.
    ///
    /// # Errors
    /// When any included checkout changed, is unavailable or the operation was cancelled.
    pub async fn revalidate(
        &self,
        capture: &Capture,
        cancel: &CancellationToken,
    ) -> Result<(), MoveError> {
        let run = Run::new(&self.git, cancel);
        for folder in &capture.tracked {
            super::pack::require_clean(run, folder, &capture.main.root).await?;
        }
        for (name, commit) in &capture.branches {
            let current = run
                .answer(
                    &capture.main.root,
                    ["rev-parse", "--verify", "--quiet", name],
                )
                .await?;
            if current.as_ref() != Some(commit) {
                return Err(MoveError::Changed);
            }
        }
        for checkout in capture.extras.iter().chain([&capture.main]) {
            let (_, current) = inspect(run, &checkout.root, Inspect::Capture).await?;
            if current != *checkout {
                return Err(MoveError::Changed);
            }
        }
        Ok(())
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Inspect {
    Preview,
    Capture,
}

pub(super) async fn record(run: Run<'_>, root: &Path) -> Result<(Preview, Checkout), MoveError> {
    inspect(run, root, Inspect::Capture).await
}

async fn inspect(
    run: Run<'_>,
    root: &Path,
    mode: Inspect,
) -> Result<(Preview, Checkout), MoveError> {
    let mut stamp = Sha256::new();
    let mut changed = BTreeSet::new();
    let mut removed = BTreeSet::new();
    let mut preview = Preview::default();
    let mut submodules = Vec::new();
    let mut invalid = false;
    let mut listing = status(root, ["--ignore-submodules=none", "--untracked-files=all"]).args([
        "--branch",
        "--no-ahead-behind",
        "--no-renames",
    ]);
    if mode == Inspect::Preview {
        listing = listing.arg("--ignored=matching");
    }
    run.records(listing, 0, |row| {
        if row.starts_with("! ") {
            preview.ignored += 1;
            return;
        }
        if row.starts_with("# ")
            && !row.starts_with("# branch.oid ")
            && !row.starts_with("# branch.head ")
        {
            return;
        }
        stamp.update(row.as_bytes());
        stamp.update([0]);
        if row.starts_with("# ") {
            return;
        }
        let Some(path) = record_path(row) else {
            invalid = true;
            return;
        };
        if row.starts_with("? ") || row.starts_with("1 .A ") {
            // An intent-to-add entry has no blob in the staged tree either.
            preview.untracked.push(path.to_owned());
        } else if row.starts_with("1 D") {
            // Resetting the private index to HEAD would track this path again, even
            // if it is now ignored. --no-renames includes the old name of a rename.
            removed.insert(path.to_owned());
        } else if row.starts_with("1 ") {
            // The status row has the committed and staged submodule ids but only a
            // "changed" bit for the checked-out one.
            if row
                .split(' ')
                .nth(2)
                .is_some_and(|field| field.starts_with("SC"))
            {
                submodules.push(path.to_owned());
            }
            if row.split(' ').nth(5) == Some("000000") {
                return;
            }
        }
        changed.insert(path.to_owned());
    })
    .await?;
    if invalid {
        return Err(MoveError::Changed);
    }
    for path in &preview.untracked {
        removed.remove(path);
    }
    if mode == Inspect::Capture {
        for path in submodules {
            let head = run
                .answer(&root.join(path), ["rev-parse", "--verify", "HEAD"])
                .await?;
            stamp.update(head.unwrap_or_default().as_bytes());
        }
        // Hash logical entries, including mode and flags. A refresh of cached stat
        // fields in a user's index should not invalidate an otherwise identical move.
        let index = command(
            root,
            [
                "--no-optional-locks",
                "ls-files",
                "-v",
                "--stage",
                "-z",
                "--full-name",
            ],
        );
        run.records(index, 0, |entry| {
            stamp.update(entry.as_bytes());
            stamp.update([0]);
            if !entry.starts_with('H')
                && let Some((_, name)) = entry.split_once('\t')
            {
                changed.insert(name.to_owned());
            }
        })
        .await?;
    }
    let cancel = run.cancel.clone();
    let root = root.to_path_buf();
    tokio::task::spawn_blocking(move || {
        let mut buffer = vec![0; 64 * 1024];
        for path in changed {
            if cancel.is_cancelled() {
                return Err(MoveError::Cancelled);
            }
            if path.contains(char::REPLACEMENT_CHARACTER) {
                return Err(MoveError::refused(
                    "status",
                    "A changed file name could not be read exactly. Review its name before moving.",
                ));
            }
            let file = root.join(&path);
            let info = match fs::symlink_metadata(&file) {
                Ok(info) => info,
                Err(error) if matches!(error.kind(), io::ErrorKind::NotFound | io::ErrorKind::NotADirectory) => continue,
                Err(error) => return Err(MoveError::failed("status", error)),
            };
            if info.is_dir() {
                continue;
            }
            if removed.contains(&path) {
                return Err(match mode {
                    Inspect::Preview => MoveError::refused("status", format!(
                        "{} is staged for removal but still exists outside the list of files to move. Move it out of the checkout or finish the removal before trying again.",
                        crate::quote_git_path(&path)
                    )),
                    Inspect::Capture => MoveError::Changed,
                });
            }
            preview.estimated_bytes = preview.estimated_bytes.saturating_add(info.len());
            if mode == Inspect::Capture {
                stamp.update(path.as_bytes());
                stamp.update([0]);
                stamp.update(info.len().to_be_bytes());
                if info.is_symlink() {
                    let target =
                        fs::read_link(&file).map_err(|error| MoveError::failed("status", error))?;
                    stamp.update(target.as_os_str().as_encoded_bytes());
                } else if info.is_file() {
                    let mut reader = fs::File::open(&file)
                        .map_err(|error| MoveError::failed("status", error))?;
                    let mut left = info.len();
                    while left != 0 {
                        if cancel.is_cancelled() {
                            return Err(MoveError::Cancelled);
                        }
                        let n = reader
                            .read(&mut buffer)
                            .map_err(|error| MoveError::failed("status", error))?;
                        if n == 0 || n as u64 > left {
                            return Err(MoveError::Changed);
                        }
                        stamp.update(&buffer[..n]);
                        left -= n as u64;
                    }
                    let after = reader
                        .metadata()
                        .map_err(|error| MoveError::failed("status", error))?;
                    if after.len() != info.len() || after.modified().ok() != info.modified().ok() {
                        return Err(MoveError::Changed);
                    }
                } else {
                    return Err(MoveError::refused(
                        "status",
                        "A special file cannot travel in a move.",
                    ));
                }
            }
        }
        Ok((
            preview,
            Checkout {
                root,
                fingerprint: stamp.finalize().into(),
            },
        ))
    })
    .await
    .map_err(|error| MoveError::failed("status", io::Error::from(error)))?
}
