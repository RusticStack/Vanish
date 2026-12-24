//! The changed files of a working tree byte for byte, as a commit of their own beside the snapshot.
//!
//! The snapshot has them as git keeps them: the settings and attributes of either computer turn
//! line ends and encodings on the way in and out. What was not committed yet must not change by
//! moving, so these files are written over the snapshot's.

use std::path::Path;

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
    /// Commits the files that differ between `tip_tree` and `tree`, the snapshot's. One with a
    /// filter is left out: what the filter makes of it is what may leave this computer. The
    /// private index holds only these files afterwards.
    pub(super) async fn commit_exact(
        &self,
        tip_tree: &str,
        tree: &str,
        tip: &str,
    ) -> Result<Option<String>, MoveError> {
        let changed = self.changed_files(tip_tree, tree).await?;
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
        let paths: String = changed
            .iter()
            .map(|file| format!("{}\0", file.path))
            .collect();
        let args = ["update-index", "-z", "--stdin"];
        let read = untouched(self.run, self.top_level, &self.env, &args).await?;
        self.run.run(read.stdin(paths)).await?;
        let files = self.text(&["write-tree"]).await?;
        let commit = self.commit(&files, tip, "Vanish handoff files").await?;
        Ok(Some(commit))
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
        if changed.is_empty() {
            return Ok(changed);
        }

        let paths: String = changed
            .iter()
            .map(|file| format!("{}\0", file.path))
            .collect();
        let check = command(self.top_level, ["check-attr", "-z", "--stdin", "filter"])
            .envs(&self.env)
            .stdin(paths);
        // For each path in order: the path, the attribute's name, its value.
        let mut filters = Vec::with_capacity(changed.len());
        let mut at = 0;
        self.run
            .records(check, 0, |field| {
                if at % 3 == 2 {
                    filters.push(!matches!(field, "unspecified" | "unset"));
                }
                at += 1;
            })
            .await?;
        let mut filters = filters.into_iter();
        changed.retain(|_| filters.next() == Some(false));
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
