//! Which project a chat's folder belongs to.

use std::path::{Path, PathBuf};

/// A folder's identity: forward slashes, no trailing slash, and on Windows no case.
pub(crate) fn key(path: &Path) -> String {
    let text = path.to_string_lossy().replace('\\', "/");
    let trimmed = text.trim_end_matches('/');
    if cfg!(windows) {
        trimmed.to_lowercase()
    } else {
        trimmed.to_owned()
    }
}

/// A short key that is the same on every scan, so a path is not sent twice.
pub(crate) fn project_key(path: &Path) -> String {
    // FNV-1a.
    let hash = key(path)
        .bytes()
        .fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
            (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
        });
    format!("project:{hash:016x}")
}

pub(crate) fn name(path: &Path) -> String {
    path.file_name()
        .map_or_else(|| path.to_string_lossy(), |name| name.to_string_lossy())
        .into_owned()
}

pub(crate) fn within(folder: &str, root: &str) -> bool {
    folder
        .strip_prefix(root)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

/// The main checkout of a linked git worktree, read from its `.git` file.
pub(crate) fn main_checkout(folder: &Path) -> Option<PathBuf> {
    let dot_git = folder
        .ancestors()
        .map(|a| a.join(".git"))
        .find(|p| p.exists())?;
    if !dot_git.is_file() || std::fs::metadata(&dot_git).ok()?.len() > 4096 {
        return None;
    }
    let text = std::fs::read_to_string(&dot_git).ok()?;
    let git_dir = Path::new(text.strip_prefix("gitdir:")?.trim());
    // `<main>/.git/worktrees/<name>`
    let worktrees = git_dir.parent()?;
    let common = worktrees.parent()?;
    (worktrees.file_name()? == "worktrees" && common.file_name()? == ".git")
        .then(|| common.parent().map(Path::to_path_buf))
        .flatten()
}
