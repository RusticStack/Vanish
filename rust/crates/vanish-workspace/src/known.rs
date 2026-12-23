//! Which folders on disk belong to something the server knows. Writes and workspace
//! asset links are refused anywhere else.

use std::collections::HashMap;

use crate::git::{Git, worktree_paths};
use crate::paths;

/// The server's records, taken when the question is asked.
#[derive(Debug, Clone, Default)]
pub struct KnownRoots {
    pub managed_worktree_directories: Vec<String>,
    pub project_roots: Vec<String>,
    pub tracked_folders: Vec<String>,
    pub thread_worktrees: Vec<ThreadWorktree>,
}

#[derive(Debug, Clone)]
pub struct ThreadWorktree {
    pub path: String,
    pub project_root: String,
}

#[derive(Debug, thiserror::Error)]
#[error(
    "'{cwd}' is not a registered project, a tracked folder, a managed worktree, or a thread's worktree."
)]
pub struct UnknownWorkspace {
    pub cwd: String,
}

fn resolve_root(value: &str, allow_missing: bool) -> Option<String> {
    let resolved = paths::absolute(value).ok()?;
    let root = match paths::real_path(&resolved) {
        Ok(real) => real,
        Err(error) if allow_missing && error.kind() == std::io::ErrorKind::NotFound => resolved,
        Err(_) => return None,
    };
    (!paths::is_root(&root)).then_some(root)
}

/// Takes a real path.
#[must_use]
pub fn contains(roots: &KnownRoots, git: &dyn Git, real: &str) -> bool {
    let within = |root: &str| paths::is_within_real(root, real);
    let registered = roots
        .managed_worktree_directories
        .iter()
        .chain(&roots.project_roots)
        .chain(&roots.tracked_folders);
    for root in registered {
        if resolve_root(root, true).is_some_and(|root| within(&root)) {
            return true;
        }
    }
    let mut listed: HashMap<&str, Vec<String>> = HashMap::new();
    for thread in &roots.thread_worktrees {
        if !paths::is_absolute(&thread.path) {
            continue;
        }
        let Some(worktree) = resolve_root(&thread.path, false).filter(|root| within(root)) else {
            continue;
        };
        let lexical = paths::resolve("/", &thread.path);
        if roots
            .managed_worktree_directories
            .iter()
            .filter_map(|dir| paths::absolute(dir).ok())
            .any(|dir| paths::is_within(&dir, &lexical))
        {
            return true;
        }
        let project = listed.entry(&thread.project_root).or_insert_with(|| {
            worktree_paths(git, &thread.project_root)
                .iter()
                .filter_map(|path| resolve_root(path, false))
                .collect()
        });
        if project.contains(&worktree) {
            return true;
        }
    }
    false
}

/// Fails unless `cwd` exists and resolves inside a known workspace.
pub fn assert_contains(
    roots: &KnownRoots,
    git: &dyn Git,
    cwd: &str,
) -> Result<(), UnknownWorkspace> {
    // `..` collapses on the path as named before symlinks resolve, as the write does.
    paths::absolute(cwd)
        .and_then(|path| paths::real_path(&path))
        .ok()
        .filter(|real| contains(roots, git, real))
        .map(|_| ())
        .ok_or_else(|| UnknownWorkspace {
            cwd: cwd.to_owned(),
        })
}
