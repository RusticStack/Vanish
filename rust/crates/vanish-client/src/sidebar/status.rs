//! What rows, group headings and folders say about their threads.

use super::model::{Activity, ListFilter, Millis, RowStatus};
use super::thread::{Standing, Thread};
use crate::contracts::OrchestrationV2ShellThreadStatus as Status;

/// Count a listed conversation once, including requests brought up from its children.
/// Only failures still in the working list need attention after they have been read.
impl Activity {
    pub(super) fn include(
        &mut self,
        thread: &Thread,
        now: Millis,
        filter: Option<ListFilter>,
    ) -> bool {
        self.total += 1;
        let unread = thread.is_unread();
        self.unread += u32::from(unread);
        let bucket = match thread.standing() {
            Standing::Input | Standing::Approval | Standing::Action => {
                self.waiting += 1;
                Some(ListFilter::Waiting)
            }
            Standing::Working | Standing::Preparing | Standing::Waiting => {
                self.running += 1;
                Some(ListFilter::Running)
            }
            Standing::Failed | Standing::Limited => {
                self.failed += 1;
                Some(ListFilter::Failed)
            }
            Standing::Ready if unresolved(thread, now) => {
                self.failed += 1;
                Some(ListFilter::Failed)
            }
            _ => None,
        };
        match filter {
            None => false,
            Some(ListFilter::History) => true,
            Some(ListFilter::Unread) => unread,
            _ => filter == bucket,
        }
    }
}

fn unresolved(thread: &Thread, now: Millis) -> bool {
    thread.runtime == Some(Status::Failed) && !thread.is_settled() && !thread.is_snoozed(now)
}

pub(super) fn finished(thread: &Thread) -> bool {
    thread.runtime == Some(Status::Completed)
        && thread.shell.active_run_id.is_none()
        && !super::agent::background(thread.shell)
        && !thread.remote_working
}

/// The status part of a row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Display {
    pub status: RowStatus,
    /// Since when it works or waits.
    pub since: Option<Millis>,
    pub recedes: bool,
}

/// How a busy or asking thread shows; None for one at rest.
fn shown(standing: Standing, thread: &Thread) -> Option<RowStatus> {
    Some(match standing {
        Standing::Connecting => RowStatus::Connecting,
        Standing::Reconnecting => RowStatus::Reconnecting,
        Standing::Offline => RowStatus::Offline,
        Standing::Approval => RowStatus::Approval,
        Standing::Input => RowStatus::Input,
        Standing::Action => RowStatus::Action,
        Standing::Preparing => RowStatus::Preparing,
        Standing::Working if thread.has_goal() => RowStatus::Goal,
        Standing::Working => RowStatus::Working,
        Standing::Waiting => RowStatus::Waiting,
        Standing::Failed => RowStatus::Failed,
        Standing::Limited => RowStatus::Limited,
        Standing::Ready => return None,
    })
}

pub(crate) fn display(thread: &Thread, now: Millis, open: bool) -> Display {
    let standing = thread.standing();
    let unread = thread.is_unread();
    let woke = thread.is_woke(now);
    Display {
        status: shown(standing, thread).unwrap_or(match (woke, unread) {
            (true, _) => RowStatus::Woke,
            (false, true) => RowStatus::Done,
            (false, false) if unresolved(thread, now) => RowStatus::Failed,
            (false, false) => RowStatus::None,
        }),
        since: match standing {
            Standing::Preparing | Standing::Working => thread.working_since(),
            Standing::Waiting => thread.run.and_then(|run| run.completed),
            _ => None,
        },
        recedes: !open
            && match standing {
                Standing::Preparing | Standing::Working | Standing::Waiting => true,
                Standing::Ready | Standing::Approval => !unread && !woke,
                _ => false,
            },
    }
}

/// How soon a thread wants the user's eye, 0 first, and what it says about that. At rest and with
/// a connection problem it says nothing.
pub(crate) fn urgency(thread: &Thread, now: Millis) -> (u8, RowStatus) {
    let standing = thread.standing();
    let rank = match standing {
        Standing::Input => 0,
        Standing::Approval => 1,
        Standing::Action => 2,
        Standing::Limited => 3,
        Standing::Failed => LAST_NEED,
        Standing::Ready if unresolved(thread, now) => return (LAST_NEED, RowStatus::Failed),
        Standing::Preparing | Standing::Working => 5,
        Standing::Waiting => 6,
        Standing::Ready if thread.is_woke(now) => return (7, RowStatus::Woke),
        Standing::Ready if thread.is_unread() => return (8, RowStatus::Done),
        _ => return (9, RowStatus::None),
    };
    (rank, shown(standing, thread).unwrap_or(RowStatus::None))
}

/// The last rank of a thread that does not go on without the user.
const LAST_NEED: u8 = 4;

pub(crate) fn needs_user(thread: &Thread) -> bool {
    // Whether it woke has a later rank than any need.
    urgency(thread, Millis::MIN).0 <= LAST_NEED
}

/// The most urgent status among the threads that a closed group or folder hides, or that work in
/// one folder.
pub(crate) fn of_group<'t, 'a: 't>(
    threads: impl Iterator<Item = &'t Thread<'a>>,
    now: Millis,
) -> RowStatus {
    let most_urgent = threads
        .map(|thread| urgency(thread, now))
        .min_by_key(|(rank, _)| *rank);
    most_urgent.map_or(RowStatus::None, |(_, status)| status)
}
