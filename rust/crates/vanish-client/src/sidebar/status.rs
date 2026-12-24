//! What rows, group headings and folders say about their threads (`threadStatus.ts`,
//! `SidebarThreadRow.tsx`, `SidebarThreadGroup.tsx`).

use super::model::{Dot, Millis, RowStatus};
use super::thread::{Standing, Thread};

/// The status part of a row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Display {
    pub status: RowStatus,
    /// Since when it works or waits.
    pub since: Option<Millis>,
    pub unread: bool,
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
            (false, false) => RowStatus::None,
        }),
        since: match standing {
            Standing::Preparing | Standing::Working => thread.working_since(),
            Standing::Waiting => thread.run.and_then(|run| run.completed),
            _ => None,
        },
        unread,
        recedes: !open
            && match standing {
                Standing::Preparing | Standing::Working | Standing::Waiting => true,
                Standing::Ready | Standing::Approval => !unread && !woke,
                _ => false,
            },
    }
}

/// The most urgent status among the threads of a closed group. A connection problem leaves the
/// heading its count.
pub(crate) fn of_group<'t, 'a: 't>(threads: impl Iterator<Item = &'t Thread<'a>>) -> RowStatus {
    let mut best: Option<(u8, RowStatus)> = None;
    for thread in threads {
        let standing = thread.standing();
        let rank = match standing {
            Standing::Input => 0,
            Standing::Approval => 1,
            Standing::Limited => 2,
            Standing::Failed => 3,
            Standing::Preparing | Standing::Working => 4,
            Standing::Waiting => 5,
            Standing::Ready if thread.is_unread() => 6,
            _ => continue,
        };
        if best.is_none_or(|(least, _)| rank < least) {
            best = Some((rank, shown(standing, thread).unwrap_or(RowStatus::Done)));
        }
    }
    best.map_or(RowStatus::None, |(_, status)| status)
}

/// The dot of a folder for the threads it hides.
pub(crate) fn dot<'t, 'a: 't>(threads: impl Iterator<Item = &'t Thread<'a>>) -> Option<Dot> {
    let mut dot = None;
    for thread in threads {
        let next = match thread.standing() {
            Standing::Input | Standing::Action | Standing::Approval | Standing::Limited => {
                return Some(Dot::Attention);
            }
            Standing::Failed => Dot::Failed,
            Standing::Preparing | Standing::Working | Standing::Waiting => Dot::Working,
            Standing::Ready if thread.is_unread() => Dot::Unread,
            _ => continue,
        };
        let rank = |dot: Dot| match dot {
            Dot::Attention => 0,
            Dot::Failed => 1,
            Dot::Working => 2,
            Dot::Unread => 3,
        };
        if dot.is_none_or(|dot| rank(next) < rank(dot)) {
            dot = Some(next);
        }
    }
    dot
}
