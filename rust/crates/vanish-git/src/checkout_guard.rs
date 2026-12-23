//! Switching a shared checkout's ref moves every thread working in it, mid-turn included. These
//! are the rules; the caller knows its threads and which folders are this checkout.

use std::collections::{HashMap, HashSet};
use std::hash::BuildHasher;
use std::path::Path;

use crate::error::GitCommandError;

/// What the guard needs to know about a thread.
#[derive(Debug, Clone, Copy)]
pub struct CheckoutThread<'a> {
    pub id: &'a str,
    pub title: &'a str,
    pub project_id: &'a str,
    /// `None` for a thread working in its project's own folder.
    pub worktree_path: Option<&'a str>,
    /// Whether a run is active.
    pub running: bool,
}

/// `C:`, or a `\\` share.
fn is_windows_absolute(path: &str) -> bool {
    if path.starts_with(r"\\") {
        return true;
    }
    matches!(path.as_bytes(), [drive, b':', rest @ ..]
        if drive.is_ascii_alphabetic() && matches!(rest.first(), None | Some(b'/' | b'\\')))
}

/// `/C:/repo` to `C:/repo`.
fn strip_slash_before_drive(path: &str) -> &str {
    match path.as_bytes() {
        [b'/', drive, b':', b'/' | b'\\', ..] if drive.is_ascii_alphabetic() => &path[1..],
        _ => path,
    }
}

/// Whether two spellings name one folder, without touching the disk.
#[must_use]
pub fn same_checkout_path(path: &str, checkout: &str) -> bool {
    if checkout.is_empty() {
        return false;
    }
    let network = matches!(checkout.as_bytes(), [b'/' | b'\\', b'/' | b'\\', ..]);
    let ignore_case = is_windows_absolute(strip_slash_before_drive(checkout))
        || (network && path.starts_with(r"\\"));
    let normalized = |value: &str| {
        if ignore_case {
            let forward = value.replace('\\', "/");
            strip_slash_before_drive(&forward)
                .trim_end_matches('/')
                .to_lowercase()
        } else {
            value.trim_end_matches('/').to_owned()
        }
    };
    normalized(path) == normalized(checkout)
}

/// Threads with an active run whose working directory is one of `checkout_paths`.
/// `project_ids` are the projects whose own folder is this checkout.
#[must_use]
pub fn busy_threads_in_checkout<'t, 'a, S: BuildHasher>(
    checkout_paths: &[&str],
    project_ids: &HashSet<&str, S>,
    threads: &'t [CheckoutThread<'a>],
) -> Vec<&'t CheckoutThread<'a>> {
    threads
        .iter()
        .filter(|thread| {
            thread.running
                && match thread.worktree_path {
                    None => project_ids.contains(thread.project_id),
                    Some(worktree) => checkout_paths
                        .iter()
                        .any(|checkout| same_checkout_path(worktree, checkout)),
                }
        })
        .collect()
}

/// The refusal to show when `busy` is not empty.
#[must_use]
pub fn busy_checkout_error(
    operation: &str,
    cwd: &Path,
    busy: &[&CheckoutThread<'_>],
) -> Option<GitCommandError> {
    // One entry per thread, in first-seen order, with its latest title.
    let titles_by_id: HashMap<&str, &str> = busy.iter().map(|t| (t.id, t.title)).collect();
    let mut seen = HashSet::new();
    let quoted: Vec<String> = busy
        .iter()
        .filter(|thread| seen.insert(thread.id))
        .map(|thread| format!("'{}'", titles_by_id[thread.id]))
        .collect();
    let names = match quoted.as_slice() {
        [] => return None,
        [one] => one.clone(),
        [first, second] => format!("{first} and {second}"),
        [first, second, rest @ ..] => format!("{first}, {second} and {} more", rest.len()),
    };
    let (verb, them) = if quoted.len() == 1 {
        ("is", "it")
    } else {
        ("are", "them")
    };
    let detail = format!(
        "{names} {verb} still working in this checkout. Wait for {them} to finish, or use a worktree for a separate branch."
    );
    Some(GitCommandError {
        command: "git checkout".to_owned(),
        ..GitCommandError::new(operation, cwd, detail)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn thread<'a>(
        title: &'a str,
        project: &'a str,
        worktree: Option<&'a str>,
    ) -> CheckoutThread<'a> {
        CheckoutThread {
            id: title,
            title,
            project_id: project,
            worktree_path: worktree,
            running: true,
        }
    }

    #[test]
    fn finds_running_local_threads_in_the_project_checkout() {
        let threads = [
            thread("local running", "a", None),
            CheckoutThread {
                running: false,
                ..thread("local idle", "a", None)
            },
            thread("worktree running", "a", Some("/worktrees/a")),
            thread("other project", "b", None),
        ];
        let busy = busy_threads_in_checkout(&["/repo"], &HashSet::from(["a"]), &threads);
        assert_eq!(
            busy.iter().map(|t| t.title).collect::<Vec<_>>(),
            ["local running"]
        );
    }

    #[test]
    fn finds_running_threads_that_share_a_worktree() {
        let threads = [
            thread("same", "a", Some("/worktrees/a/")),
            thread("other", "a", Some("/worktrees/b")),
            thread("local", "a", None),
        ];
        let busy = busy_threads_in_checkout(&["/worktrees/a"], &HashSet::new(), &threads);
        assert_eq!(busy.iter().map(|t| t.title).collect::<Vec<_>>(), ["same"]);
    }

    #[test]
    fn compares_windows_paths_without_case() {
        assert!(same_checkout_path("c:/Repo/", r"C:\repo"));
        assert!(same_checkout_path("/C:/repo", r"C:\Repo"));
        assert!(same_checkout_path(r"\\Host\share\a", "//host/share/a"));
        assert!(!same_checkout_path("/Repo", "/repo"));
        assert!(!same_checkout_path("/repo", ""));
    }

    #[test]
    fn names_at_most_two_threads() {
        let threads = ["one", "two", "three", "four"].map(|t| thread(t, "a", None));
        let busy: Vec<_> = threads.iter().collect();
        let detail = |count: usize| {
            busy_checkout_error("op", Path::new("/r"), &busy[..count]).map(|error| error.detail)
        };
        assert_eq!(detail(0), None);
        assert_eq!(
            detail(1).as_deref(),
            Some(
                "'one' is still working in this checkout. Wait for it to finish, or use a worktree for a separate branch."
            )
        );
        assert!(detail(2).is_some_and(|d| d.starts_with("'one' and 'two' are still")));
        assert!(detail(4).is_some_and(|d| d.starts_with("'one', 'two' and 2 more are still")));
    }
}
