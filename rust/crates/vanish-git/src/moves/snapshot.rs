//! A checkout's working tree and index as commits, made in a private index so that the user's own
//! staging stays as it is.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use super::capture::Working;
use super::error::MoveError;
use super::no_hooks::hookless;
use super::run::{Run, command};
use super::submodules::{self, GITLINK_MODE, Gitlinks, tree_gitlinks};
use crate::checkpoint::IDENTITY;
use crate::git::{EnvChanges, GitCommand};

/// How the staged version travels when it is not what the tip has.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Shape {
    /// As a commit of its own beside the snapshot, to be put back into the index there.
    Checkout,
    /// As the commit before the working tree's on a branch. A clean checkout adds no commit.
    Branch,
}

#[derive(Debug)]
pub(super) struct SnapshotInput<'a> {
    pub(super) top_level: &'a Path,
    pub(super) tip: &'a str,
    pub(super) working: Working,
    pub(super) untracked: &'a [String],
    /// The private index, beside the user's own: a split index names its shared part from there.
    pub(super) index: PathBuf,
    pub(super) message: &'a str,
    pub(super) shape: Shape,
    /// From [`super::no_hooks::HookSwitches::env`].
    pub(super) env: EnvChanges,
}

/// The commits and trees of one checkout.
#[derive(Debug)]
pub(super) struct Snapshot {
    /// The working tree, untracked files included, on top of the tip.
    pub(super) commit: String,
    /// The index on top of the tip, when it is not the tip's own tree.
    pub(super) staged: Option<String>,
    /// Changed files that git could not make again from the snapshot, byte for byte. Only a
    /// checkout has them.
    pub(super) exact: Option<String>,
    pub(super) uncommitted: bool,
    pub(super) tip_tree: String,
    pub(super) index_tree: String,
    pub(super) tree: String,
}

/// The private index, gone with this value.
pub(super) struct ScratchIndex(pub(super) PathBuf);

impl Drop for ScratchIndex {
    fn drop(&mut self) {
        let mut lock = self.0.clone().into_os_string();
        lock.push(".lock");
        for file in [self.0.as_path(), lock.as_ref()] {
            let _ = std::fs::remove_file(file);
        }
    }
}

/// What the user's index holds besides plain entries.
#[derive(Default)]
struct IndexEntries {
    gitlinks: Gitlinks,
    unmerged_gitlinks: BTreeSet<String>,
    unmerged_files: BTreeSet<String>,
    /// Whether an entry is assume-unchanged or skip-worktree, which would hide its edits.
    has_flags: bool,
}

/// The user's index; `None` when the checkout has none.
struct UserIndex {
    modified: Option<SystemTime>,
}

/// Runs git on the private index.
pub(super) struct Scratch<'a> {
    pub(super) run: Run<'a>,
    pub(super) top_level: &'a Path,
    index: ScratchIndex,
    pub(super) env: EnvChanges,
}

/// Commits the working tree and the index of a checkout. Ignored files stay behind unless the
/// index tracks them.
pub(super) async fn take(run: Run<'_>, input: SnapshotInput<'_>) -> Result<Snapshot, MoveError> {
    let SnapshotInput {
        top_level,
        tip,
        mut working,
        untracked,
        index,
        message,
        shape,
        mut env,
    } = input;
    env.push(("GIT_INDEX_FILE".into(), Some(index.clone().into())));
    env.extend(IDENTITY.map(|(name, value)| (name.into(), Some(value.into()))));
    let scratch = Scratch {
        run,
        top_level,
        index: ScratchIndex(index),
        env,
    };
    let tip_tree = run
        .text(top_level, ["rev-parse", &format!("{tip}^{{tree}}")])
        .await?;
    let user_index = scratch.copy_user_index().await?;
    if user_index.is_none() {
        scratch.text(&["read-tree", "--empty"]).await?;
    }
    let entries = scratch.entries(working.index).await?;
    refuse_conflicts(&entries)?;
    let force_added = scratch.force_added().await?;
    let index_tree = scratch.text(&["write-tree"]).await?;
    let modified = user_index
        .and_then(|index| index.modified)
        .filter(|_| !entries.has_flags);
    scratch.reset_to(tip, modified).await?;
    let tree = scratch.add_working_tree(&force_added).await?;

    let pinned = tree_gitlinks(run, top_level, &tree).await?;
    let committed = if pinned.is_empty() && entries.gitlinks.is_empty() {
        Gitlinks::new()
    } else {
        tree_gitlinks(run, top_level, tip).await?
    };
    refuse_lost_pins(&committed, &entries.gitlinks, &pinned)?;
    if !pinned.is_empty() {
        submodules::verify(run, top_level, &tree, &pinned, &committed).await?;
    }
    scratch
        .check_changes(&index_tree, &tree, untracked, &mut working)
        .await?;

    let staged = if index_tree == tip_tree || (shape == Shape::Branch && index_tree == tree) {
        None
    } else {
        let message = "Vanish handoff index";
        Some(scratch.commit(&index_tree, tip, message).await?)
    };
    let uncommitted = tree != tip_tree || staged.is_some();
    let commit = match shape {
        Shape::Checkout => scratch.commit(&tree, tip, message).await?,
        Shape::Branch if uncommitted => {
            let parent = staged.as_deref().unwrap_or(tip);
            scratch.commit(&tree, parent, message).await?
        }
        Shape::Branch => tip.to_owned(),
    };
    let exact = match shape {
        Shape::Checkout => {
            scratch
                .commit_exact(&tip_tree, &tree, tip, &working)
                .await?
        }
        Shape::Branch => None,
    };
    Ok(Snapshot {
        commit,
        staged,
        exact,
        uncommitted,
        tip_tree,
        index_tree,
        tree,
    })
}

impl Scratch<'_> {
    pub(super) fn hookless(&self, args: &[&str]) -> GitCommand {
        hookless(self.top_level, args).envs(&self.env)
    }

    pub(super) async fn text(&self, args: &[&str]) -> Result<String, MoveError> {
        let output = self.run.run(self.hookless(args)).await?;
        Ok(output.stdout.trim().to_owned())
    }

    /// Compare the actual trees, even if an edit was undone before the next status.
    async fn check_changes(
        &self,
        index: &str,
        working: &str,
        untracked: &[String],
        reviewed: &mut Working,
    ) -> Result<(), MoveError> {
        if index == working && untracked.is_empty() && reviewed.changed.is_empty() {
            return Ok(());
        }
        let mut disclosed: HashSet<_> = untracked.iter().map(String::as_str).collect();
        let changes = command(
            self.top_level,
            [
                "diff-tree",
                "-r",
                "--no-renames",
                "--ignore-submodules=none",
                "--raw",
                "--no-abbrev",
                "-z",
                index,
                working,
            ],
        );
        let mut unexpected = false;
        let mut header = None;
        self.run
            .records(changes, 0, |record| {
                let Some(fields) = header.take() else {
                    header = Some(record.to_owned());
                    return;
                };
                let mut fields = fields.split(' ');
                let (Some(mode), Some(object), Some(change)) =
                    (fields.nth(1), fields.nth(1), fields.next())
                else {
                    unexpected = true;
                    return;
                };
                let expected = reviewed.changed.remove(record);
                unexpected |= expected
                    .as_ref()
                    .is_some_and(|prefix| !mode.starts_with(prefix));
                unexpected |= (change == "A") != disclosed.remove(record);
                if change == "A" {
                    unexpected |= mode.starts_with("100") != reviewed.raw.contains_key(record);
                }
                unexpected |= if change == "D" {
                    expected.is_none()
                } else {
                    !reviewed.matches(record, object)
                };
            })
            .await?;
        if unexpected || header.is_some() || !disclosed.is_empty() || !reviewed.changed.is_empty() {
            return Err(MoveError::Changed);
        }
        Ok(())
    }

    async fn copy_user_index(&self) -> Result<Option<UserIndex>, MoveError> {
        let failed = |error: io::Error| MoveError::failed("index", error);
        let index = self
            .run
            .path(
                self.top_level,
                &["--path-format=absolute", "--git-path", "index"],
            )
            .await?;
        let modified = match tokio::fs::metadata(&index).await {
            Ok(info) => info.modified().ok(),
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(failed(error)),
        };
        tokio::fs::copy(&index, &self.index.0)
            .await
            .map_err(failed)?;
        Ok(Some(UserIndex { modified }))
    }

    async fn entries(&self, expected: [u8; 32]) -> Result<IndexEntries, MoveError> {
        let mut entries = IndexEntries::default();
        let copied = self
            .run
            .index_entries(self.top_level, &self.env, |record| {
                // `<tag> <mode> <object> <stage>\t<path>`, tag H for a plain entry.
                entries.has_flags |= !record.starts_with('H');
                let Some((header, path)) = record.split_once('\t') else {
                    return;
                };
                let mut fields = header.split(' ').skip(1);
                let (Some(mode), Some(object), Some(stage)) =
                    (fields.next(), fields.next(), fields.next())
                else {
                    return;
                };
                match (mode == GITLINK_MODE, stage == "0") {
                    (true, true) => {
                        entries.gitlinks.insert(path.to_owned(), object.to_owned());
                    }
                    (true, false) => {
                        entries.unmerged_gitlinks.insert(path.to_owned());
                    }
                    (false, true) => {}
                    (false, false) => {
                        entries.unmerged_files.insert(path.to_owned());
                    }
                }
            })
            .await?;
        if copied != expected {
            return Err(MoveError::Changed);
        }
        Ok(entries)
    }

    /// The ignored files that the index tracks.
    async fn force_added(&self) -> Result<Vec<String>, MoveError> {
        let mut paths = Vec::new();
        let listing = command(
            self.top_level,
            [
                "ls-files",
                "-z",
                "--cached",
                "--ignored",
                "--exclude-standard",
                "--full-name",
            ],
        )
        .envs(&self.env);
        self.run
            .records(listing, 0, |path| paths.push(path.to_owned()))
            .await?;
        Ok(paths)
    }

    /// Fills the index with `tip`. With the time of the user's index it keeps what git knows of
    /// unchanged files, so that `add` need not read every large one again.
    async fn reset_to(&self, tip: &str, modified: Option<SystemTime>) -> Result<(), MoveError> {
        let Some(modified) = modified else {
            return self.text(&["read-tree", tip]).await.map(drop);
        };
        self.text(&["read-tree", "--reset", tip]).await?;
        // Git reads a file again that is as new as the index. Just below the user's index time,
        // however it was rounded, no file edited since passes for unchanged.
        let time = modified
            .checked_sub(Duration::from_millis(1))
            .unwrap_or(modified);
        let index = self.index.0.clone();
        tokio::task::spawn_blocking(move || {
            let times = std::fs::FileTimes::new()
                .set_accessed(time)
                .set_modified(time);
            std::fs::File::options()
                .write(true)
                .open(index)?
                .set_times(times)
        })
        .await
        .map_err(io::Error::from)
        .and_then(|set| set)
        .map_err(|error| MoveError::failed("index", error))
    }

    /// Adds every change of the working tree and writes it as a tree.
    async fn add_working_tree(&self, force_added: &[String]) -> Result<String, MoveError> {
        // `:/` is the whole working tree.
        self.text(&["add", "--all", "--", ":/"]).await?;
        // `add --all` skips ignored paths that the tip lacks, although the user added them. A
        // folder now at such a path would bring every ignored file in it along.
        let mut pathspecs = Vec::new();
        for path in force_added {
            let info = tokio::fs::metadata(self.top_level.join(path)).await;
            if info.is_ok_and(|info| !info.is_dir()) {
                pathspecs.extend_from_slice(path.as_bytes());
                pathspecs.push(0);
            }
        }
        if !pathspecs.is_empty() {
            let add = self
                .hookless(&[
                    "add",
                    "--force",
                    "--pathspec-from-file=-",
                    "--pathspec-file-nul",
                ])
                .env("GIT_LITERAL_PATHSPECS", "1")
                .stdin(pathspecs);
            self.run.run(add).await?;
        }
        self.text(&["write-tree"]).await
    }

    pub(super) async fn commit(
        &self,
        tree: &str,
        parent: &str,
        message: &str,
    ) -> Result<String, MoveError> {
        self.text(&["commit-tree", tree, "-p", parent, "-m", message])
            .await
    }
}

fn joined(paths: &BTreeSet<String>) -> String {
    paths
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .join(", ")
}

fn refuse_conflicts(entries: &IndexEntries) -> Result<(), MoveError> {
    let detail = if !entries.unmerged_gitlinks.is_empty() {
        format!(
            "Submodule {} has merge conflicts. Resolve them, then move again.",
            joined(&entries.unmerged_gitlinks)
        )
    } else if !entries.unmerged_files.is_empty() {
        format!(
            "Resolve the merge conflicts in {}, then move again.",
            joined(&entries.unmerged_files)
        )
    } else {
        return Ok(());
    };
    Err(MoveError::refused("status", detail))
}

/// Refuses a staged submodule change, removals included, that the working tree does not show and
/// so would not arrive. Unstaged updates and deletions are fine.
fn refuse_lost_pins(
    committed: &Gitlinks,
    staged: &Gitlinks,
    working: &Gitlinks,
) -> Result<(), MoveError> {
    let all: BTreeMap<_, _> = committed.iter().chain(staged).chain(working).collect();
    for path in all.into_keys() {
        let pin = staged.get(path);
        if pin == committed.get(path) || pin == working.get(path) {
            continue;
        }
        let detail = if pin.is_none() {
            format!(
                "Submodule {path} is staged for removal while its directory remains. Remove the directory or commit the removal, then move again."
            )
        } else {
            format!(
                "Submodule {path} has a staged commit change that differs from its working tree. Commit it or update the submodule checkout, then move again."
            )
        };
        return Err(MoveError::refused("status", detail));
    }
    Ok(())
}

#[tokio::test]
async fn a_transient_staged_ignored_file_in_the_copied_index_stops_the_move() {
    use crate::{Git, GitOptions};

    let temp = tempfile::tempdir().unwrap();
    let root = dunce::canonicalize(temp.path()).unwrap();
    let empty = root.join("empty");
    std::fs::write(&empty, "").unwrap();
    let git = Git::new(GitOptions {
        ceiling_directory: Some(root.clone()),
        env: ["GIT_CONFIG_GLOBAL", "GIT_CONFIG_SYSTEM"]
            .map(|name| (name.into(), Some(empty.clone().into())))
            .into(),
    });
    let cancel = tokio_util::sync::CancellationToken::new();
    let run = Run::new(&git, &cancel);
    run.text(&root, ["init", "-q"]).await.unwrap();
    std::fs::write(root.join(".gitignore"), "*.secret\n").unwrap();
    std::fs::write(root.join("local.secret"), "stay here").unwrap();
    run.text(&root, ["add", ".gitignore"]).await.unwrap();
    let reviewed = run.index_entries(&root, &[], |_| {}).await.unwrap();
    let index = root.join(".git/vanish-move-index-test");
    let scratch = Scratch {
        run,
        top_level: &root,
        env: vec![("GIT_INDEX_FILE".into(), Some(index.clone().into()))],
        index: ScratchIndex(index),
    };
    run.text(&root, ["add", "-f", "local.secret"])
        .await
        .unwrap();
    scratch.copy_user_index().await.unwrap();
    run.text(&root, ["rm", "--cached", "local.secret"])
        .await
        .unwrap();
    assert_eq!(
        run.index_entries(&root, &[], |_| {}).await.unwrap(),
        reviewed
    );
    assert!(matches!(
        scratch.entries(reviewed).await,
        Err(MoveError::Changed)
    ));
    assert_eq!(
        std::fs::read(root.join("local.secret")).unwrap(),
        b"stay here"
    );
}
