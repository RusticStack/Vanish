//! Which action a folder offers, why one is off, and what is asked before it runs. The rules of
//! `GitActionsControl.logic.ts` for an app that makes no pull requests and publishes no
//! repository.

use super::status::Status;
use crate::files::kind::{self, Kind};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ActionKind {
    Commit,
    CommitPush,
    Push,
    Pull,
    /// Shown for a branch that went its own way. It cannot be pressed.
    Sync,
}

/// A button or a menu line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Action {
    pub kind: ActionKind,
    pub label: &'static str,
    /// Why it cannot be pressed.
    pub reason: Option<&'static str>,
}

const BUSY: &str = "Git action in progress.";
const AWAY: &str = "Not connected.";
const UNKNOWN: &str = "Git status is unavailable.";
const NO_ORIGIN: &str = "Add an \"origin\" remote before pushing.";
const NOTHING_TO_PUSH: &str = "No local commits to push.";

/// What the buttons depend on.
#[derive(Debug, Clone, Copy)]
pub struct Situation<'a> {
    /// None until it was read, or when it cannot be.
    pub status: Option<&'a Status>,
    /// A Git command runs in the folder.
    pub busy: bool,
    pub connected: bool,
}

impl<'a> Situation<'a> {
    fn ready(self) -> Result<&'a Status, &'static str> {
        if self.busy {
            return Err(BUSY);
        }
        if !self.connected {
            return Err(AWAY);
        }
        self.status.ok_or(UNKNOWN)
    }

    /// The action the button offers: the next sensible step.
    #[must_use]
    pub fn quick(self) -> Action {
        use ActionKind::{Commit, CommitPush, Pull, Push, Sync};
        let say = |kind, label, reason| Action {
            kind,
            label,
            reason,
        };
        let status = match self.ready() {
            Ok(status) => status,
            Err(reason) => return say(Commit, "Commit", Some(reason)),
        };
        let (local, remote) = (&status.local, &status.remote);
        if local.branch.is_none() {
            let reason = "Create and checkout a ref before pushing.";
            return say(Commit, "Commit", Some(reason));
        }
        if local.changed {
            return if remote.behind > 0 || !local.origin {
                say(Commit, "Commit", None)
            } else {
                say(CommitPush, "Commit & push", None)
            };
        }
        if remote.upstream && remote.behind > 0 {
            return if remote.ahead > 0 {
                let reason = "Branch has diverged from upstream. Rebase/merge first.";
                say(Sync, "Sync ref", Some(reason))
            } else {
                say(Pull, "Pull", None)
            };
        }
        if remote.upstream && remote.ahead == 0 {
            let reason = "Branch is up to date. No action needed.";
            return say(Commit, "Commit", Some(reason));
        }
        let reason = if !local.origin {
            Some(NO_ORIGIN)
        } else if remote.ahead == 0 {
            Some(NOTHING_TO_PUSH)
        } else {
            None
        };
        say(Push, "Push", reason)
    }

    /// The menu beside the button.
    #[must_use]
    pub fn menu(self) -> [Action; 2] {
        let (commit, push) = match self.ready() {
            Err(reason) => (Some(reason), Some(reason)),
            Ok(status) => {
                let (local, remote) = (&status.local, &status.remote);
                let commit = (!local.changed)
                    .then_some("Worktree is clean. Make changes before committing.");
                let push = if local.branch.is_none() {
                    Some("Detached HEAD: check out a branch before pushing.")
                } else if remote.behind > 0 {
                    Some("Branch is behind upstream. Pull/rebase before pushing.")
                } else if !local.origin {
                    Some(NO_ORIGIN)
                } else if remote.ahead == 0 {
                    Some(NOTHING_TO_PUSH)
                } else {
                    None
                };
                (commit, push)
            }
        };
        [
            Action {
                kind: ActionKind::Commit,
                label: "Commit",
                reason: commit,
            },
            Action {
                kind: ActionKind::Push,
                label: "Push",
                reason: push,
            },
        ]
    }
}

/// What the menu says under its lines.
#[must_use]
pub fn warnings(status: &Status) -> Vec<&'static str> {
    let (local, remote) = (&status.local, &status.remote);
    if status.detached() {
        return vec!["Detached HEAD: create and check out a branch to enable push."];
    }
    if local.repository && !local.changed && remote.behind > 0 && remote.ahead == 0 {
        return vec!["Behind upstream. Pull/rebase first."];
    }
    Vec::new()
}

/// Asked before the default branch is pushed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Question {
    pub title: &'static str,
    pub text: String,
    pub go: String,
    /// Why no new branch can be made for it instead.
    pub no_branch: Option<String>,
}

#[must_use]
pub fn question(status: &Status, kind: ActionKind) -> Option<Question> {
    let branch = status.local.branch.as_deref()?;
    if !status.local.is_default || !matches!(kind, ActionKind::Push | ActionKind::CommitPush) {
        return None;
    }
    let commits = kind == ActionKind::CommitPush && status.local.changed;
    let why = if !status.local.changed {
        Some("There are no changes to commit, so a feature branch can't be named.")
    } else if commits {
        None
    } else {
        Some("This action doesn't commit your changes, so a feature branch can't be named.")
    };
    let (title, does, verb) = if commits {
        (
            "Commit & push to default ref?",
            "commit and push changes",
            "Commit & push",
        )
    } else {
        ("Push to default ref?", "push local commits", "Push")
    };
    Some(Question {
        title,
        text: format!(
            "This action will {does} on \"{branch}\". You can continue on this ref or create a feature ref and run the same action there."
        ),
        go: format!("{verb} to {branch}"),
        no_branch: why
            .map(|why| format!("{why} Create a branch yourself or continue on {branch}.")),
    })
}

/// Added and deleted lines under a name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lines {
    pub label: String,
    pub insertions: u64,
    pub deletions: u64,
}

/// How much changed: against the branch this one will be merged into when it differs from it,
/// else what is not committed.
#[must_use]
pub fn changes(status: &Status) -> Lines {
    let local = &status.local;
    let uncommitted = local.insertions + local.deletions > 0;
    match &local.against {
        Some(against) if against.insertions + against.deletions > 0 || !uncommitted => Lines {
            label: against
                .base
                .as_ref()
                .map_or_else(|| "Uncommitted".to_owned(), |base| format!("vs {base}")),
            insertions: against.insertions,
            deletions: against.deletions,
        },
        _ => Lines {
            label: "Uncommitted".into(),
            insertions: local.insertions,
            deletions: local.deletions,
        },
    }
}

/// The lines by what the files are. Kinds without a changed line are left out.
#[must_use]
pub fn breakdown<'a>(files: impl IntoIterator<Item = (&'a str, u64, u64)>) -> Vec<Lines> {
    let mut sums = Kind::ALL.map(|kind| (kind, 0, 0));
    for (path, insertions, deletions) in files {
        let of = kind::of(path);
        for sum in &mut sums {
            if sum.0 == of {
                sum.1 += insertions;
                sum.2 += deletions;
            }
        }
    }
    sums.into_iter()
        .filter(|(_, insertions, deletions)| insertions + deletions > 0)
        .map(|(kind, insertions, deletions)| Lines {
            label: kind.label().into(),
            insertions,
            deletions,
        })
        .collect()
}

/// A chat that never ran in a folder with nothing to do shows no Git actions yet.
#[must_use]
pub fn quiet(
    ran: bool,
    action: &Action,
    changes: Option<&Lines>,
    report: bool,
    error: bool,
) -> bool {
    !ran && !report
        && !error
        && action.reason.is_some()
        && changes.is_none_or(|sum| sum.insertions + sum.deletions == 0)
}

/// Whether the changes are counted for it all the same: a repository that is only here has them
/// from the start.
#[must_use]
pub fn counts(quiet: bool, action: &Action) -> bool {
    !quiet || action.reason == Some(NO_ORIGIN)
}

#[cfg(test)]
mod tests {
    use super::super::status::{Against, Local, Remote};
    use super::*;

    fn status(changed: bool, upstream: bool, ahead: u64, behind: u64) -> Status {
        Status {
            local: Local {
                repository: true,
                origin: true,
                is_default: true,
                branch: Some("main".into()),
                changed,
                ..Local::default()
            },
            remote: Remote {
                upstream,
                ahead,
                behind,
                refs_revision: None,
            },
        }
    }

    fn at(status: &Status) -> Situation<'_> {
        Situation {
            status: Some(status),
            busy: false,
            connected: true,
        }
    }

    fn said(status: &Status) -> (&'static str, Option<&'static str>) {
        let action = at(status).quick();
        (action.label, action.reason)
    }

    #[test]
    fn the_button_offers_the_next_step() {
        assert_eq!(said(&status(true, true, 0, 0)), ("Commit & push", None));
        assert_eq!(said(&status(true, true, 0, 1)), ("Commit", None));
        assert_eq!(said(&status(false, true, 1, 0)), ("Push", None));
        assert_eq!(said(&status(false, false, 1, 0)), ("Push", None));
        assert_eq!(said(&status(false, true, 0, 3)), ("Pull", None));
        assert_eq!(
            said(&status(false, false, 0, 0)),
            ("Push", Some("No local commits to push."))
        );
        assert_eq!(
            said(&status(false, true, 2, 3)),
            (
                "Sync ref",
                Some("Branch has diverged from upstream. Rebase/merge first.")
            )
        );
        assert_eq!(
            said(&status(false, true, 0, 0)),
            ("Commit", Some("Branch is up to date. No action needed."))
        );
    }

    #[test]
    fn a_repository_without_a_remote_commits_and_cannot_push() {
        let mut alone = status(true, false, 1, 0);
        alone.local.origin = false;
        assert_eq!(said(&alone), ("Commit", None));
        assert_eq!(at(&alone).menu()[1].reason, Some(NO_ORIGIN));
        alone.local.changed = false;
        assert_eq!(said(&alone), ("Push", Some(NO_ORIGIN)));
        // An upstream that is left over from a remote that is gone.
        alone.remote.upstream = true;
        assert_eq!(said(&alone), ("Push", Some(NO_ORIGIN)));
    }

    #[test]
    fn nothing_runs_twice_offline_or_unread() {
        let changed = status(true, true, 0, 0);
        let busy = Situation {
            busy: true,
            ..at(&changed)
        };
        assert_eq!(busy.quick().reason, Some(BUSY));
        assert!(busy.menu().iter().all(|line| line.reason == Some(BUSY)));
        let away = Situation {
            connected: false,
            ..at(&changed)
        };
        assert_eq!(away.quick().reason, Some(AWAY));
        let unread = Situation {
            status: None,
            ..at(&changed)
        };
        assert_eq!(unread.quick().reason, Some(UNKNOWN));
    }

    #[test]
    fn a_detached_head_explains_itself() {
        let mut detached = status(true, false, 0, 0);
        detached.local.branch = None;
        assert_eq!(
            said(&detached),
            ("Commit", Some("Create and checkout a ref before pushing."))
        );
        assert_eq!(at(&detached).menu()[0].reason, None);
        assert_eq!(warnings(&detached).len(), 1);
        assert_eq!(question(&detached, ActionKind::Push), None);
    }

    #[test]
    fn the_default_branch_is_asked_about() {
        let changed = status(true, true, 0, 0);
        let ask = question(&changed, ActionKind::CommitPush).unwrap();
        assert_eq!(ask.title, "Commit & push to default ref?");
        assert_eq!(ask.go, "Commit & push to main");
        assert_eq!(ask.no_branch, None);
        let push = question(&changed, ActionKind::Push).unwrap();
        assert!(push.no_branch.unwrap().starts_with("This action doesn't"));
        let clean = question(&status(false, true, 1, 0), ActionKind::Push).unwrap();
        assert!(clean.no_branch.unwrap().starts_with("There are no changes"));
        assert_eq!(question(&changed, ActionKind::Commit), None);
        let mut feature = changed;
        feature.local.is_default = false;
        assert_eq!(question(&feature, ActionKind::CommitPush), None);
    }

    #[test]
    fn changes_are_measured_against_the_base_once_they_differ() {
        let mut state = status(true, true, 0, 0);
        state.local.insertions = 4;
        assert_eq!(changes(&state).label, "Uncommitted");
        state.local.against = Some(Against {
            base: Some("main".into()),
            ..Against::default()
        });
        assert_eq!(changes(&state).label, "Uncommitted");
        state.local.against = Some(Against {
            base: Some("main".into()),
            insertions: 9,
            deletions: 1,
        });
        assert_eq!(changes(&state).label, "vs main");
        assert_eq!(changes(&state).insertions, 9);
        // A new repository compares with nothing, and its new files count.
        state.local.against = Some(Against {
            base: None,
            insertions: 9,
            deletions: 0,
        });
        assert_eq!(changes(&state).label, "Uncommitted");
        assert_eq!(changes(&state).insertions, 9);
    }

    #[test]
    fn lines_are_counted_by_kind() {
        let parts = breakdown([
            ("src/queue.rs", 5, 1),
            ("src/queue.test.ts", 3, 0),
            ("docs/queue.md", 2, 2),
            ("src/empty.rs", 0, 0),
        ]);
        let names: Vec<_> = parts.iter().map(|part| part.label.as_str()).collect();
        assert_eq!(names, ["Code", "Tests", "Docs"]);
    }

    #[test]
    fn a_new_chat_stays_quiet_until_there_is_work() {
        let clean = status(false, true, 0, 0);
        let action = at(&clean).quick();
        assert!(quiet(false, &action, Some(&changes(&clean)), false, false));
        assert!(!quiet(true, &action, Some(&changes(&clean)), false, false));
        assert!(!quiet(false, &action, Some(&changes(&clean)), true, false));
        // Not read yet, and one that cannot be read.
        assert!(quiet(false, &action, None, false, false));
        assert!(!quiet(true, &action, None, false, false));
        assert!(!quiet(false, &action, None, false, true));
        assert!(!counts(true, &action));
        let mut alone = status(false, false, 0, 0);
        alone.local.origin = false;
        let action = at(&alone).quick();
        assert!(quiet(false, &action, Some(&changes(&alone)), false, false));
        assert!(counts(true, &action));
        let ahead = status(false, true, 1, 0);
        assert!(!quiet(
            false,
            &at(&ahead).quick(),
            Some(&changes(&ahead)),
            false,
            false
        ));
    }
}
