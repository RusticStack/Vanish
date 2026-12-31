//! Changed files of a working tree byte for byte, as a commit of their own beside the snapshot.
//!
//! The snapshot has every file as git keeps it, and the settings of the other computer decide about
//! line ends there. That is right for a file whose line ends git had turned into CRLF: as LF or
//! CRLF, it shows the same changes. Any other file could not be made again from what git keeps, so
//! it is written over the snapshot's.

use std::collections::{BTreeMap, HashSet};
use std::path::Path;

use super::capture::Working;
use super::error::MoveError;
use super::no_hooks::hookless;
use super::run::{Run, command};
use super::snapshot::{Scratch, ScratchIndex};
use crate::git::{EnvChanges, GitCommand};

/// A git command that reads and writes files as they are.
async fn untouched(
    run: Run<'_>,
    cwd: &Path,
    env: &EnvChanges,
    args: &[&str],
) -> Result<GitCommand, MoveError> {
    let no_attributes = hookless(cwd, ["hash-object", "-t", "tree", "--stdin"]).stdin("");
    let no_attributes = run.run(no_attributes).await?;
    Ok(hookless(
        cwd,
        ["-c", "core.autocrlf=false", "-c", "core.attributesFile="],
    )
    .args(args)
    .envs(env)
    .env("GIT_ATTR_SOURCE", no_attributes.stdout.trim())
    .env("GIT_ATTR_NOSYSTEM", "1"))
}

struct Changed {
    mode: String,
    blob: String,
    path: String,
}

impl Scratch<'_> {
    /// Commits the files that differ between `tip_tree` and `tree`, the snapshot's, and that git
    /// could not make again there. One with a filter is left out as well: what the filter makes of
    /// it is what may leave this computer. The private index holds only these files afterwards.
    pub(super) async fn commit_exact(
        &self,
        tip_tree: &str,
        tree: &str,
        tip: &str,
        reviewed: &Working,
    ) -> Result<Option<String>, MoveError> {
        let mut changed = self.changed_files(tip_tree, tree).await?;
        changed.retain(|file| !reviewed.filtered.contains(&file.path));
        if changed.is_empty() {
            return Ok(None);
        }
        // From the snapshot first, since Windows does not know which files can be run.
        let entries: String = changed
            .iter()
            .map(|file| format!("{} {}\t{}\0", file.mode, file.blob, file.path))
            .collect();
        self.text(&["read-tree", "--empty"]).await?;
        let fill = self.hookless(&["update-index", "-z", "--index-info"]);
        self.run.run(fill.stdin(entries)).await?;
        let converted = self.converted().await?;
        changed.retain(|file| !converted.contains(&file.path));
        if changed.is_empty() {
            return Ok(None);
        }
        let remove = self.hookless(&["update-index", "-z", "--force-remove", "--stdin"]);
        let paths: String = converted.iter().map(|path| format!("{path}\0")).collect();
        self.run.run(remove.stdin(paths)).await?;
        let paths: String = changed
            .iter()
            .map(|file| format!("{}\0", file.path))
            .collect();
        let args = ["update-index", "-z", "--stdin"];
        let read = untouched(self.run, self.top_level, &self.env, &args).await?;
        self.run.run(read.stdin(paths)).await?;
        let files = self.text(&["write-tree"]).await?;
        // update-index reads the files again. Only the exact bytes originally seen
        // may accompany the filtered working tree.
        let list = command(self.top_level, ["ls-tree", "-r", "-z", &files]);
        let mut expected: BTreeMap<_, _> = changed
            .iter()
            .map(|file| (file.path.as_str(), file.mode.as_str()))
            .collect();
        let mut unexpected = false;
        self.run
            .records(list, 0, |entry| {
                if let Some((header, path)) = entry.split_once('\t')
                    && let Some(mode) = expected.remove(path)
                    && header.starts_with(mode)
                    && let Some(oid) = reviewed.raw.get(path)
                    && header.split(' ').nth(2) == Some(oid.as_str())
                {
                    return;
                }
                unexpected = true;
            })
            .await?;
        if unexpected || !expected.is_empty() {
            return Err(MoveError::Changed);
        }
        let commit = self.commit(&files, tip, "Vanish handoff files").await?;
        Ok(Some(commit))
    }

    /// The files of the private index with CRLF at every line end, where git keeps LF.
    async fn converted(&self) -> Result<HashSet<String>, MoveError> {
        let mut converted = HashSet::new();
        let listing = self.hookless(&["ls-files", "--eol", "-z", "--full-name"]);
        self.run
            .records(listing, 0, |record| {
                // `i/<kept> w/<in the working tree> attr/<attributes>\t<path>`, padded.
                let Some((ends, path)) = record.split_once('\t') else {
                    return;
                };
                let mut ends = ends.split_whitespace();
                if ends.next() == Some("i/lf") && ends.next() == Some("w/crlf") {
                    converted.insert(path.to_owned());
                }
            })
            .await?;
        Ok(converted)
    }

    async fn changed_files(&self, tip_tree: &str, tree: &str) -> Result<Vec<Changed>, MoveError> {
        let diff = command(
            self.top_level,
            [
                "diff-tree",
                "-r",
                "--raw",
                "--no-abbrev",
                "--no-renames",
                "-z",
                tip_tree,
                tree,
            ],
        );
        let mut changed = Vec::new();
        let mut header = None;
        self.run
            .records(diff, 0, |record| {
                // `:<mode before> <mode after> <blob before> <blob after> <status>`, then the path.
                let Some(fields) = header.take() else {
                    header = Some(record.to_owned());
                    return;
                };
                let mut fields = fields.split(' ').skip(1);
                let (Some(mode), Some(blob)) = (fields.next(), fields.nth(1)) else {
                    return;
                };
                // A name that is no text cannot be given back to git.
                if mode.starts_with("100") && !record.contains(char::REPLACEMENT_CHARACTER) {
                    changed.push(Changed {
                        mode: mode.to_owned(),
                        blob: blob.to_owned(),
                        path: record.to_owned(),
                    });
                }
            })
            .await?;
        Ok(changed)
    }
}

/// Writes the files of `commit` into the worktree as they were sent. Its index stays as it is.
pub(super) async fn write_exact(
    run: Run<'_>,
    worktree: &Path,
    commit: &str,
    env: &EnvChanges,
) -> Result<(), MoveError> {
    let index = ScratchIndex(run.git_dir(worktree).await?.join("vanish-move-files"));
    let mut env = env.clone();
    env.push(("GIT_INDEX_FILE".into(), Some(index.0.clone().into())));
    run.run(hookless(worktree, ["read-tree", commit]).envs(&env))
        .await?;
    let args = ["checkout-index", "--all", "--force", "--quiet"];
    let write = untouched(run, worktree, &env, &args).await?;
    run.run(write).await.map(drop)
}
