//! Submodules move as the commits they are pinned to, and are cloned there from their own remotes.
//! The sender therefore refuses what those remotes lack, and the receiver checks each clone.

mod checkout;
mod declared;
mod plan;
mod verify;

use std::collections::BTreeMap;
use std::path::Path;

use super::error::MoveError;
use super::run::{Run, command};

pub(super) use checkout::check_out;
pub(super) use plan::{Plan, plan};
pub(super) use verify::verify;

/// Submodules nested deeper than this are refused.
const MAX_DEPTH: usize = 16;

/// The pinned commit of every submodule path in a tree or an index.
pub(super) type Gitlinks = BTreeMap<String, String>;

pub(super) const GITLINK_MODE: &str = "160000";

pub(super) async fn tree_gitlinks(
    run: Run<'_>,
    repository: &Path,
    tree: &str,
) -> Result<Gitlinks, MoveError> {
    let mut gitlinks = Gitlinks::new();
    let listing = command(repository, ["ls-tree", "-r", "-z", "--full-tree", tree]);
    run.records(listing, 0, |entry| {
        let Some((header, path)) = entry.split_once('\t') else {
            return;
        };
        let mut fields = header.split(' ');
        if fields.next() == Some(GITLINK_MODE)
            && let Some(commit) = fields.nth(1)
        {
            gitlinks.insert(path.to_owned(), commit.to_owned());
        }
    })
    .await?;
    Ok(gitlinks)
}

fn refused(detail: impl Into<String>) -> MoveError {
    MoveError::refused("submodule", detail)
}

/// A nested submodule's path as the user knows it, from the top of the checkout.
fn display_path(prefix: &str, path: &str) -> String {
    if prefix.is_empty() {
        path.to_owned()
    } else {
        format!("{prefix}/{path}")
    }
}

/// A commit id as messages show it.
fn short(commit: &str) -> &str {
    commit.get(..12).unwrap_or(commit)
}
