//! What the sender checks before it moves submodules: each pinned commit must be one its remote
//! has, and nothing in the submodule's checkout may stay behind unnoticed.

use std::io;
use std::path::Path;

use super::declared::{Declarations, read_gitmodules};
use super::{Gitlinks, MAX_DEPTH, display_path, refused, short, tree_gitlinks};
use crate::moves::error::MoveError;
use crate::moves::lfs;
use crate::moves::run::Run;
use crate::paths;

/// The submodules directly inside one checkout.
struct Level<'a> {
    dir: &'a Path,
    gitlinks: &'a Gitlinks,
    declared: &'a Declarations,
    /// What the moved branch's tip pins; `None` inside a submodule.
    tip: Option<&'a Gitlinks>,
    prefix: &'a str,
    depth: usize,
}

/// Refuses submodules of the working tree `tree` that another computer could not check out, or
/// that have work of their own.
pub(in crate::moves) async fn verify(
    run: Run<'_>,
    top_level: &Path,
    tree: &str,
    gitlinks: &Gitlinks,
    tip: &Gitlinks,
) -> Result<(), MoveError> {
    let declared = read_gitmodules(run, top_level, tree).await?;
    let level = Level {
        dir: top_level,
        gitlinks,
        declared: &declared,
        tip: Some(tip),
        prefix: "",
        depth: 0,
    };
    verify_level(run, level).await
}

async fn verify_level(run: Run<'_>, level: Level<'_>) -> Result<(), MoveError> {
    for (path, commit) in level.gitlinks {
        let dir = paths::join(level.dir, path);
        let display = display_path(level.prefix, path);
        let has_git = tokio::fs::try_exists(dir.join(".git"))
            .await
            .unwrap_or(true);
        if let Some(declaration) = level.declared.get(path) {
            declaration.url()?;
            if has_git {
                let expected = level.tip.map(|_| commit.as_str());
                verify_clean(run, &dir, &display, expected, level.depth).await?;
                continue;
            }
        } else if has_git || level.tip.is_some_and(|tip| tip.get(path) != Some(commit)) {
            return Err(refused(format!(
                "{display} is an embedded git repository without a .gitmodules entry. Remove it or add it as a submodule, then move again."
            )));
        }
        if has_entries(&dir).await {
            return Err(MoveError::refused(
                "status",
                format!(
                    "Submodule {display} is not initialized but contains files that would be left behind. Remove or move them, then move again."
                ),
            ));
        }
    }
    Ok(())
}

/// Whether something is in `dir`; a folder that cannot be read counts as having entries.
async fn has_entries(dir: &Path) -> bool {
    match tokio::fs::read_dir(dir).await {
        Ok(mut entries) => !matches!(entries.next_entry().await, Ok(None)),
        Err(error) => error.kind() != io::ErrorKind::NotFound,
    }
}

async fn verify_clean(
    run: Run<'_>,
    dir: &Path,
    display: &str,
    expected: Option<&str>,
    depth: usize,
) -> Result<(), MoveError> {
    if depth > MAX_DEPTH {
        return Err(refused(format!(
            "Submodule nesting at {display} is too deep to move."
        )));
    }
    let head = ["rev-parse", "--verify", "HEAD"];
    if let Some(expected) = expected
        && run.answer(dir, head).await?.as_deref() != Some(expected)
    {
        return Err(MoveError::refused(
            "status",
            format!("Submodule {display} changed while preparing the move. Try moving again."),
        ));
    }
    lfs::require_none(run, dir, "HEAD").await?;
    let nested = tree_gitlinks(run, dir, "HEAD").await?;
    if !nested.is_empty() {
        let declared = read_gitmodules(run, dir, "HEAD").await?;
        let level = Level {
            dir,
            gitlinks: &nested,
            declared: &declared,
            tip: None,
            prefix: display,
            depth: depth + 1,
        };
        Box::pin(verify_level(run, level)).await?;
    }
    if run.has_changes(dir).await? {
        return Err(MoveError::refused(
            "status",
            format!(
                "Submodule {display} has uncommitted changes. Commit and push them in the submodule, then move again."
            ),
        ));
    }
    // Only a remote-tracking branch proves that a remote has the commit, in a shallow clone too;
    // a local tag does not.
    let unpushed = ["rev-list", "-n", "1", "HEAD", "--not", "--remotes"];
    if run.answer(dir, unpushed).await?.as_deref() == Some("") {
        return Ok(());
    }
    let commit = match expected {
        Some(commit) => commit.to_owned(),
        None => run.text(dir, head).await?,
    };
    Err(refused(format!(
        "Submodule {display} is at commit {}, which is not on any remote tracking branch. Push the submodule commits (or fetch/unshallow its remote branches), then move again.",
        short(&commit)
    )))
}
