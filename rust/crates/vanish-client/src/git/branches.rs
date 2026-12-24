//! What a branch picker lists, and where a branch is checked out when it is chosen.

use std::collections::HashSet;

use super::worktree::same;

/// A branch as the server lists it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Ref {
    pub name: String,
    pub remote: bool,
    pub remote_name: Option<String>,
    pub current: bool,
    pub is_default: bool,
    /// Where it is checked out.
    pub worktree: Option<String>,
}

/// The name a remote branch gets when it is checked out.
#[must_use]
pub fn local_name<'a>(name: &'a str, remote: Option<&str>) -> &'a str {
    if let Some(rest) = remote
        .and_then(|remote| name.strip_prefix(remote))
        .and_then(|rest| rest.strip_prefix('/'))
    {
        return rest;
    }
    match name.split_once('/') {
        Some((before, rest)) if !before.is_empty() && !rest.is_empty() => rest,
        _ => name,
    }
}

/// Leaves out the branches of "origin" that exist here as well.
#[must_use]
pub fn paired(refs: Vec<Ref>) -> Vec<Ref> {
    let here: HashSet<String> = refs
        .iter()
        .filter(|item| !item.remote)
        .map(|item| item.name.clone())
        .collect();
    refs.into_iter()
        .filter(|item| {
            !item.remote
                || item.remote_name.as_deref() != Some("origin")
                || !here.contains(local_name(&item.name, None))
        })
        .collect()
}

/// The name a new branch gets from what was typed: Git allows no plain white space in one.
#[must_use]
pub fn new_name(typed: &str) -> String {
    typed
        .split(|c: char| c.is_ascii_whitespace() || c == '\u{b}')
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("-")
}

/// What a new worktree starts from unless another branch is chosen.
#[must_use]
pub fn default_base(refs: &[Ref]) -> Option<&str> {
    refs.iter()
        .find(|item| item.is_default)
        .or_else(|| refs.iter().find(|item| item.current))
        .map(|item| item.name.as_str())
}

/// The folders a choice is made from.
#[derive(Debug, Clone, Copy)]
pub struct Place<'a> {
    /// The project's folder.
    pub project: &'a str,
    /// The top of the repository the project's folder lies in, once it is known.
    pub root: Option<&'a str>,
    /// The worktree the chat works in, if any.
    pub worktree: Option<&'a str>,
}

/// What choosing a branch does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    /// Where it is, or gets, checked out.
    pub folder: String,
    /// The worktree the chat works in afterwards. None: the project's folder.
    pub worktree: Option<String>,
    /// It is checked out there already.
    pub reuses: bool,
    /// The chat stays where it is.
    pub stays: bool,
}

#[must_use]
pub fn target(place: Place<'_>, chosen: &Ref) -> Target {
    let is_current = |next: Option<&str>| match (next, place.worktree) {
        (Some(a), Some(b)) => same(a, b),
        (None, None) => true,
        _ => false,
    };
    if let Some(held) = chosen.worktree.as_deref() {
        let of_project = match place.root {
            Some(root) => same(root, held),
            None => super::worktree::within(held, place.project),
        };
        let next = (!of_project).then_some(held);
        return Target {
            folder: held.into(),
            worktree: next.map(Into::into),
            reuses: true,
            stays: is_current(next),
        };
    }
    let next = place.worktree.filter(|_| !chosen.is_default);
    Target {
        folder: next.unwrap_or(place.project).into(),
        worktree: next.map(Into::into),
        reuses: false,
        stays: is_current(next),
    }
}

/// A list can be older than a checkout an agent made: the claim that a branch is checked out
/// elsewhere counts only while a fresh look at that folder finds it there.
#[must_use]
pub fn confirmed(chosen: Ref, fresh: Option<&[Ref]>) -> Ref {
    let there = fresh.is_some_and(|refs| {
        refs.iter().any(|item| {
            item.name == chosen.name
                && !item.remote
                && (item.current || item.worktree == chosen.worktree)
        })
    });
    Ref {
        worktree: chosen.worktree.filter(|_| there),
        ..chosen
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Badge {
    Current,
    Worktree,
    Remote,
    Default,
}

/// What stands behind a name. `folder` is where the picker looks from.
#[must_use]
pub fn badge(item: &Ref, folder: &str) -> Option<Badge> {
    if item.current {
        Some(Badge::Current)
    } else if item
        .worktree
        .as_deref()
        .is_some_and(|held| !same(held, folder))
    {
        Some(Badge::Worktree)
    } else if item.remote {
        Some(Badge::Remote)
    } else {
        item.is_default.then_some(Badge::Default)
    }
}

/// The state of a list that comes in pages.
#[derive(Debug, Clone, Copy, Default)]
pub struct Paging {
    pub loading: bool,
    pub loading_more: bool,
    pub shown: usize,
    pub total: usize,
}

/// The line under the list.
#[must_use]
pub fn line(paging: Paging) -> Option<String> {
    if paging.loading && paging.shown == 0 {
        Some("Loading refs...".into())
    } else if paging.loading_more {
        Some("Loading more refs...".into())
    } else if paging.shown == 0 {
        Some("No refs found.".into())
    } else {
        (paging.shown < paging.total)
            .then(|| format!("Showing {} of {} refs", paging.shown, paging.total))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn branch(name: &str) -> Ref {
        Ref {
            name: name.into(),
            ..Ref::default()
        }
    }
    fn remote(name: &str, of: &str) -> Ref {
        Ref {
            name: format!("{of}/{name}"),
            remote: true,
            remote_name: Some(of.into()),
            ..Ref::default()
        }
    }
    const PLACE: Place<'_> = Place {
        project: "C:/work/harbor",
        root: Some("C:/work/harbor"),
        worktree: None,
    };

    #[test]
    fn a_branch_that_exists_on_both_sides_is_listed_once() {
        let listed = paired(vec![
            branch("main"),
            remote("main", "origin"),
            remote("main", "fork"),
            remote("next", "origin"),
        ]);
        let names: Vec<_> = listed.iter().map(|item| item.name.as_str()).collect();
        assert_eq!(names, ["main", "fork/main", "origin/next"]);
    }

    #[test]
    fn a_remote_branch_is_checked_out_under_its_own_name() {
        assert_eq!(local_name("origin/fix/login", Some("origin")), "fix/login");
        assert_eq!(local_name("my/fork/fix", Some("my/fork")), "fix");
        assert_eq!(local_name("origin/fix", None), "fix");
        assert_eq!(local_name("fix", None), "fix");
        assert_eq!(local_name("fix/", None), "fix/");
    }

    #[test]
    fn a_new_name_has_no_white_space() {
        assert_eq!(new_name("  fix the  login\n"), "fix-the-login");
        assert_eq!(new_name("a\u{a0}b"), "a\u{a0}b");
        assert_eq!(new_name("  "), "");
    }

    #[test]
    fn a_branch_of_another_worktree_moves_the_chat() {
        let elsewhere = Ref {
            worktree: Some("C:/w/queue".into()),
            ..branch("queue")
        };
        let moved = target(PLACE, &elsewhere);
        assert_eq!(moved.worktree.as_deref(), Some("C:/w/queue"));
        assert!(moved.reuses && !moved.stays);
        let there = Place {
            worktree: Some("c:\\w\\queue"),
            ..PLACE
        };
        assert!(target(there, &elsewhere).stays);
        let home = Ref {
            worktree: Some("C:/work/harbor".into()),
            ..branch("main")
        };
        assert_eq!(target(there, &home).worktree, None);
        assert!(!target(there, &home).stays);
        // The root is not known yet: a folder around the project counts as its own.
        let inner = Place {
            project: "C:/work/harbor/app",
            root: None,
            worktree: None,
        };
        assert!(target(inner, &home).stays);
    }

    #[test]
    fn other_branches_are_checked_out_in_place() {
        let there = Place {
            worktree: Some("C:/w/queue"),
            ..PLACE
        };
        assert_eq!(target(there, &branch("fix")).folder, "C:/w/queue");
        let main = Ref {
            is_default: true,
            ..branch("main")
        };
        let back = target(there, &main);
        assert_eq!(
            (back.folder.as_str(), back.worktree),
            ("C:/work/harbor", None)
        );
        assert!(!back.stays);
        assert!(target(PLACE, &main).stays);
    }

    #[test]
    fn a_claim_needs_a_fresh_look() {
        let claimed = Ref {
            worktree: Some("C:/w/queue".into()),
            ..branch("queue")
        };
        let now = Ref {
            current: true,
            ..branch("queue")
        };
        assert!(confirmed(claimed.clone(), Some(&[now])).worktree.is_some());
        assert!(
            confirmed(claimed.clone(), Some(&[branch("queue")]))
                .worktree
                .is_none()
        );
        assert!(confirmed(claimed, None).worktree.is_none());
    }

    #[test]
    fn badges_and_lines() {
        let main = Ref {
            is_default: true,
            ..branch("main")
        };
        assert_eq!(badge(&main, "/p"), Some(Badge::Default));
        let current = Ref {
            current: true,
            ..main.clone()
        };
        assert_eq!(badge(&current, "/p"), Some(Badge::Current));
        assert_eq!(badge(&branch("fix"), "/p"), None);
        assert_eq!(default_base(&[branch("a"), main]), Some("main"));
        let paging = Paging {
            shown: 100,
            total: 140,
            ..Paging::default()
        };
        assert_eq!(line(paging).as_deref(), Some("Showing 100 of 140 refs"));
        let more = Paging {
            loading_more: true,
            ..paging
        };
        assert_eq!(line(more).as_deref(), Some("Loading more refs..."));
        assert_eq!(line(Paging::default()).as_deref(), Some("No refs found."));
        let all = Paging {
            shown: 3,
            total: 3,
            loading: true,
            loading_more: false,
        };
        assert_eq!(line(all), None);
    }
}
