//! What a move saw before it made any commits. Git's status alone cannot distinguish
//! two edits of an already dirty file, or edits hidden by assume-unchanged.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use sha1::Sha1;
use sha2::{Digest as _, Sha256};
use tokio_util::sync::CancellationToken;

use super::run::{Run, command, status};
use super::{MoveError, MoveGit, TrackedFolder};
use crate::status::record_path;
use crate::text::hex;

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
    converted: Option<[u8; 32]>,
    fingerprint: [u8; 32],
}

/// Kept only until this checkout's trees are written. A filter may make a different
/// blob from the one whose bytes are on disk.
#[derive(Debug, Default)]
pub(super) struct Working {
    pub(super) index: [u8; 32],
    pub(super) tip: String,
    pub(super) branch: String,
    /// Expected working modes of changes relative to the index. 000000 means deleted.
    pub(super) changed: BTreeMap<String, String>,
    /// Symlinks, Git links and files whose cleaned blob differs from the original.
    objects: BTreeMap<String, String>,
    pub(super) raw: BTreeMap<String, String>,
    pub(super) filtered: BTreeSet<String>,
    hidden: BTreeMap<String, (String, String)>,
}

impl Working {
    pub(super) fn matches(&self, name: &str, oid: &str) -> bool {
        // Unlike hash-object, add consults the index and can keep a tracked
        // file's CRLF. A filter's input must never stand in for its output.
        self.objects
            .get(name)
            .is_some_and(|expected| expected == oid)
            || (!self.filtered.contains(name) && self.raw.get(name).is_some_and(|raw| raw == oid))
    }

    async fn filters(&mut self, run: Run<'_>, root: &Path) -> Result<(), MoveError> {
        let paths: String = self.raw.keys().map(|name| format!("{name}\0")).collect();
        let check = command(root, ["check-attr", "-z", "--stdin", "filter"]).stdin(paths);
        // For each path in order Git writes the path, the attribute's name and its value.
        let mut names = self.raw.keys();
        let mut current = None;
        let mut at = 0;
        let mut invalid = false;
        run.records(check, 0, |field| {
            match at % 3 {
                0 => {
                    current = names.next();
                    invalid |= current.map(String::as_str) != Some(field);
                }
                1 => invalid |= field != "filter",
                _ => {
                    if let Some(name) = current
                        && !matches!(field, "unspecified" | "unset")
                    {
                        self.filtered.insert(name.clone());
                    }
                }
            }
            at += 1;
        })
        .await?;
        if invalid || at != self.raw.len() * 3 {
            return Err(MoveError::Changed);
        }
        Ok(())
    }

    async fn clean_blobs(
        &mut self,
        run: Run<'_>,
        root: &Path,
    ) -> Result<Option<[u8; 32]>, MoveError> {
        if self.raw.is_empty() {
            return Ok(None);
        }
        self.filters(run, root).await?;
        let mut paths = String::new();
        for path in self.raw.keys() {
            paths.push_str(&crate::quote_git_path(path));
            paths.push('\n');
        }
        let hash = command(root, ["hash-object", "--stdin-paths"]).stdin(paths);
        let mut names = self.raw.iter();
        let mut extra = false;
        let mut converted = None;
        run.records(hash, b'\n', |oid| {
            if let Some((name, original)) = names.next() {
                let filtered = self.filtered.contains(name);
                if oid != original || filtered {
                    let stamp = converted.get_or_insert_with(Sha256::new);
                    stamp.update([u8::from(filtered)]);
                    stamp.update(name.as_bytes());
                    stamp.update([0]);
                    stamp.update(oid.as_bytes());
                    self.objects.insert(name.clone(), oid.to_owned());
                }
            } else {
                extra = true;
            }
        })
        .await?;
        if extra || names.next().is_some() {
            return Err(MoveError::Changed);
        }
        Ok(converted.map(|stamp| stamp.finalize().into()))
    }
}

/// Git object names in a SHA-1 or SHA-256 repository.
enum Blob {
    Short(Sha1),
    Long(Sha256),
}

impl Blob {
    fn new(tip: &str, len: u64) -> Self {
        let header = format!("blob {len}\0");
        if tip.len() == 64 {
            Self::Long(Sha256::new_with_prefix(header))
        } else {
            Self::Short(Sha1::new_with_prefix(header))
        }
    }

    fn update(&mut self, bytes: &[u8]) {
        match self {
            Self::Short(hash) => hash.update(bytes),
            Self::Long(hash) => hash.update(bytes),
        }
    }

    fn oid(self) -> String {
        match self {
            Self::Short(hash) => hex(&hash.finalize()),
            Self::Long(hash) => hex(&hash.finalize()),
        }
    }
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
        let (mut preview, _, _) = inspect(run, &root, Inspect::Preview).await?;
        if !extras.is_empty() {
            let repository = run.common_dir(&root).await?;
            for cwd in extras {
                let Some((extra, common)) = super::pack::child_checkout(run, cwd).await? else {
                    continue;
                };
                if extra != root && common == repository {
                    let (files, _, _) = inspect(run, &extra, Inspect::Preview).await?;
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
            // Repeat Git's second read if a filter was involved or if it
            // gave a different blob from the original bytes.
            let (_, current, _) = if checkout.converted.is_some() {
                record(run, &checkout.root).await?
            } else {
                inspect(run, &checkout.root, Inspect::Recheck).await?
            };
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
    Recheck,
}

pub(super) async fn record(
    run: Run<'_>,
    root: &Path,
) -> Result<(Preview, Checkout, Working), MoveError> {
    let (preview, mut checkout, mut working) = inspect(run, root, Inspect::Capture).await?;
    checkout.converted = working.clean_blobs(run, root).await?;
    for (name, (mode, staged)) in std::mem::take(&mut working.hidden) {
        if !working.raw.contains_key(&name) && !working.objects.contains_key(&name) {
            working.changed.insert(name, "000000".to_owned());
        } else if !working.matches(&name, &staged) {
            working.changed.insert(name, mode);
        }
    }
    Ok((preview, checkout, working))
}

async fn inspect(
    run: Run<'_>,
    root: &Path,
    mode: Inspect,
) -> Result<(Preview, Checkout, Working), MoveError> {
    let mut stamp = Sha256::new();
    let mut working = Working::default();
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
            if mode == Inspect::Capture {
                if let Some(head) = row.strip_prefix("# branch.oid ") {
                    head.clone_into(&mut working.tip);
                }
                if let Some(name) = row.strip_prefix("# branch.head ") {
                    name.clone_into(&mut working.branch);
                }
            }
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
            let mut fields = row.split(' ');
            let (Some(sub), Some(head), Some(index), Some(work)) =
                (fields.nth(2), fields.next(), fields.next(), fields.next())
            else {
                invalid = true;
                return;
            };
            if mode == Inspect::Capture && row.as_bytes().get(3) != Some(&b'.') {
                // Where Git ignores file permissions, reset to HEAD can change the
                // executable bit of a regular file whose mode was staged separately.
                let expected = if head != index && index == work && work.starts_with("100") {
                    "100"
                } else {
                    work
                };
                working.changed.insert(path.to_owned(), expected.to_owned());
            }
            // The status row has the committed and staged submodule ids but only a
            // "changed" bit for the checked-out one.
            if sub.starts_with("SC") {
                submodules.push(path.to_owned());
            }
            if work == "000000" {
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
    if mode != Inspect::Preview {
        for path in submodules {
            let head = run
                .answer(&root.join(&path), ["rev-parse", "--verify", "HEAD"])
                .await?
                .unwrap_or_default();
            stamp.update(head.as_bytes());
            working.objects.insert(path, head);
        }
        working.index = run
            .index_entries(root, &[], |entry| {
                if !entry.starts_with('H')
                    && let Some((header, name)) = entry.split_once('\t')
                {
                    changed.insert(name.to_owned());
                    if mode == Inspect::Capture
                        && let Some(fields) = header.strip_prefix("h ")
                        && let Some((kind, rest)) = fields.split_once(' ')
                        && kind != super::submodules::GITLINK_MODE
                        && let Some((oid, _)) = rest.split_once(' ')
                    {
                        working
                            .hidden
                            .insert(name.to_owned(), (kind.to_owned(), oid.to_owned()));
                    }
                }
            })
            .await?;
        stamp.update(working.index);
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
                    Inspect::Capture | Inspect::Recheck => MoveError::Changed,
                });
            }
            preview.estimated_bytes = preview.estimated_bytes.saturating_add(info.len());
            if mode != Inspect::Preview {
                stamp.update(path.as_bytes());
                stamp.update([0]);
                stamp.update(info.len().to_be_bytes());
                if info.is_symlink() {
                    let target =
                        fs::read_link(&file).map_err(|error| MoveError::failed("status", error))?;
                    let bytes = target.as_os_str().as_encoded_bytes();
                    stamp.update(bytes);
                    if mode == Inspect::Capture {
                        let mut blob = Blob::new(&working.tip, bytes.len() as u64);
                        blob.update(bytes);
                        working.objects.insert(path, blob.oid());
                    }
                } else if info.is_file() {
                    let mut raw = (mode == Inspect::Capture).then(|| Blob::new(&working.tip, info.len()));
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
                        if let Some(raw) = &mut raw {
                            raw.update(&buffer[..n]);
                        }
                        left -= n as u64;
                    }
                    let after = reader
                        .metadata()
                        .map_err(|error| MoveError::failed("status", error))?;
                    if after.len() != info.len() || after.modified().ok() != info.modified().ok() {
                        return Err(MoveError::Changed);
                    }
                    if let Some(raw) = raw {
                        working.raw.insert(path, raw.oid());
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
                converted: None,
                fingerprint: stamp.finalize().into(),
            },
            working,
        ))
    })
    .await
    .map_err(|error| MoveError::failed("status", io::Error::from(error)))?
}
