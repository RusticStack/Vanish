//! What a thread command does to the thread's row before the server answers.

use std::sync::Arc;

use vanish_contracts as contracts;
use vanish_contracts::{
    DateTimeUtc, ModelSelection, OrchestrationV2AppThreadSettledOverride as SettledOverride,
    OrchestrationV2ShellThreadStatus as Status, ThreadGroup,
};

use crate::Id;
use crate::shell::ThreadShell;

#[derive(Debug, Clone)]
pub(crate) enum ShellEdit {
    Settle,
    Unsettle {
        by_user: bool,
        restore_unsettled_at: Option<Option<DateTimeUtc>>,
    },
    Snooze(DateTimeUtc),
    Unsnooze,
    AutoSettle(bool),
    Pin(Option<String>),
    Unpin,
    ReorderPin(String),
    ReorderActive(String),
    ModelSelection(ModelSelection),
    Rename(String),
    Workspace {
        branch: Option<String>,
        worktree_path: Option<String>,
    },
    MarkUnread,
    Group(Option<ThreadGroup>),
    Archive,
    Delete {
        only_if_unused: bool,
    },
}

impl ShellEdit {
    /// Whether the list may show it before the server answers.
    pub fn changes(&self, row: &ThreadShell, now: DateTimeUtc) -> bool {
        edited(self, row, now, false).is_some()
    }
}

#[derive(Debug, Clone)]
pub(crate) struct PendingUpdate {
    pub token: u64,
    pub thread: Id,
    edit: ShellEdit,
    /// The command's sequence, once the server took it.
    pub sequence: Option<u64>,
    at: DateTimeUtc,
}

impl PendingUpdate {
    pub const fn new(token: u64, thread: Id, edit: ShellEdit, at: DateTimeUtc) -> Self {
        Self {
            token,
            thread,
            edit,
            sequence: None,
            at,
        }
    }

    /// Whether rows at `sequence` still lack this change.
    pub fn shown_over(&self, sequence: u64) -> bool {
        self.sequence.is_none_or(|mine| mine > sequence)
    }

    pub fn apply(&self, row: &mut Arc<ThreadShell>) {
        if let Some(next) = edited(&self.edit, row, self.at, self.sequence.is_some()) {
            *row = Arc::new(next);
        }
    }
}

/// The row after `edit`, or `None` when the edit leaves it alone. Until the server accepts, a
/// thread with work or a question in progress is not moved: the server may refuse.
fn edited(
    edit: &ShellEdit,
    row: &ThreadShell,
    now: DateTimeUtc,
    accepted: bool,
) -> Option<ThreadShell> {
    let mut next = row.clone();
    match edit {
        ShellEdit::Settle => {
            if !accepted
                && (row.pending_runtime_request.is_some()
                    || matches!(
                        row.status,
                        Status::Preparing
                            | Status::Queued
                            | Status::Starting
                            | Status::Running
                            | Status::Waiting
                    ))
            {
                return None;
            }
            next.pending_runtime_request = None;
            next.settled_at = match (row.settled_override, row.settled_at) {
                (Some(SettledOverride::Settled), Some(at)) => Some(at),
                _ => Some(now),
            };
            next.settled_override = Some(SettledOverride::Settled);
            if row.active_order_key.clone().flatten().is_some() {
                next.unsettled_at = Some(None);
            }
            next.active_order_key = Some(None);
            next.active_order_at = Some(None);
            next.pinned_at = Some(None);
            next.pin_order_key = Some(None);
            next.snoozed_at = Some(None);
            next.snoozed_until = Some(None);
        }
        ShellEdit::Unsettle {
            by_user,
            restore_unsettled_at,
        } => {
            next.settled_override = by_user.then_some(SettledOverride::Active);
            next.settled_at = None;
            next.unsettled_at = Some(if row.settled_override == Some(SettledOverride::Active) {
                row.unsettled_at.flatten()
            } else {
                restore_unsettled_at.unwrap_or(Some(now))
            });
        }
        ShellEdit::Snooze(until) => {
            let asks = row.pending_runtime_request.as_ref().is_some_and(|request| {
                request.kind
                    != contracts::OrchestrationV2PendingRuntimeRequestSummaryKind::UserInput
            });
            if (!accepted
                && (asks
                    || matches!(
                        row.status,
                        Status::Preparing | Status::Queued | Status::Starting
                    )))
                || *until <= now
            {
                return None;
            }
            next.snoozed_until = Some(Some(*until));
            next.snoozed_at = Some(Some(now));
        }
        ShellEdit::Unsnooze => {
            next.snoozed_until = Some(None);
            next.snoozed_at = Some(None);
        }
        ShellEdit::AutoSettle(enabled) => {
            next.auto_settle_disabled_at = Some(if *enabled {
                None
            } else {
                Some(row.auto_settle_disabled_at.flatten().unwrap_or(now))
            });
        }
        ShellEdit::Pin(order_key) => {
            let pinned = row.pinned_at.flatten();
            next.pinned_at = Some(Some(pinned.unwrap_or(now)));
            if pinned.is_none() {
                next.pin_order_key = Some(order_key.clone());
            }
            if row.settled_override == Some(SettledOverride::Settled) {
                next.settled_override = Some(SettledOverride::Active);
                next.settled_at = None;
                next.unsettled_at = Some(Some(now));
            }
            next.snoozed_until = Some(None);
            next.snoozed_at = Some(None);
        }
        ShellEdit::Unpin => {
            next.pinned_at = Some(None);
            next.pin_order_key = Some(None);
        }
        ShellEdit::ReorderPin(key) => next.pin_order_key = Some(Some(key.clone())),
        ShellEdit::ReorderActive(key) => {
            next.active_order_key = Some(Some(key.clone()));
            next.active_order_at = Some(Some(now));
        }
        ShellEdit::ModelSelection(selection) => next.model_selection = selection.clone(),
        ShellEdit::Rename(title) => next.title.clone_from(title),
        ShellEdit::Workspace {
            branch,
            worktree_path,
        } => {
            next.branch.clone_from(branch);
            next.worktree_path.clone_from(worktree_path);
        }
        ShellEdit::MarkUnread => {
            row.last_visited_at?;
            let completed = row.latest_run_completed_at.flatten()?;
            next.last_visited_at =
                Some(DateTimeUtc::from_epoch_millis(completed.epoch_millis() - 1).ok());
            if row
                .snoozed_until
                .flatten()
                .is_some_and(|until| until <= now)
            {
                next.snoozed_until = Some(None);
                next.snoozed_at = Some(None);
            }
        }
        ShellEdit::Group(group) => next.group = Some(group.clone()),
        ShellEdit::Archive => {
            if !accepted && row.running_subagent_count.unwrap_or(0) > 0 {
                return None;
            }
            next.archived_at = Some(now);
        }
        ShellEdit::Delete { only_if_unused } => {
            // The list hides archived rows; `deleted_at` would also close an open chat before the
            // server had a chance to refuse.
            if *only_if_unused {
                return None;
            }
            next.archived_at = Some(now);
        }
    }
    Some(next)
}
