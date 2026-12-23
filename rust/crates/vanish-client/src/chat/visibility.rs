//! Which turn items the timeline shows, and where each goes.

use std::collections::HashSet;
use std::sync::Arc;

use vanish_contracts::{
    OrchestrationV2ProjectedTurnItemVisibility as Visibility,
    OrchestrationV2RunAttemptStatus as AttemptStatus, OrchestrationV2RunStatus as RunStatus,
    OrchestrationV2TurnItemStatus as ItemStatus,
    OrchestrationV2UserMessageInputIntent as InputIntent,
};

use super::data::{ChatData, Run};
use super::items::{TurnItem, TurnItemExt};
use crate::Id;

/// What of the loaded timeline is known to be missing.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Window {
    /// Older history is not loaded.
    pub partial: bool,
    pub latest_local_turn_ordinal: Option<u64>,
}

pub(crate) fn is_unfinished(status: RunStatus) -> bool {
    matches!(
        status,
        RunStatus::Preparing
            | RunStatus::Queued
            | RunStatus::Starting
            | RunStatus::Running
            | RunStatus::Waiting
    )
}

// A run that started received its queued input, even if recovery cancelled it later.
fn is_held(run: &Run) -> bool {
    run.status == RunStatus::Queued
        || run.status == RunStatus::Cancelled && run.started_at.is_none()
}

fn is_queued_input(item: &TurnItem) -> bool {
    matches!(item, TurnItem::UserMessage(message)
        if message.input_intent == InputIntent::QueuedTurn)
}

pub(crate) fn is_visible(data: &ChatData, item: &TurnItem) -> bool {
    let run = item.run_id().and_then(|id| data.runs.get(id));
    if run.is_some_and(|run| run.status == RunStatus::RolledBack) {
        return false;
    }
    // A steer can return to the queue before delivery; its item stays out of the history until
    // its run starts, and a cancelled undelivered input stays hidden.
    if is_queued_input(item) && run.is_some_and(|run| is_held(run)) {
        return false;
    }
    !is_superseded_interrupt(data, item)
}

fn is_superseded_interrupt(data: &ChatData, item: &TurnItem) -> bool {
    if !matches!(item, TurnItem::RunInterruptResult(_)) {
        return false;
    }
    let (Some(run), Some(node)) = (item.run_id(), item.node_id()) else {
        return false;
    };
    let superseded = data.attempts.values().any(|attempt| {
        attempt.status == AttemptStatus::Superseded
            && attempt.run_id.as_str() == run
            && attempt.root_node_id.as_str() == node
    });
    // Paired stop-then-steer results show; a plain steer's result without a request does not.
    superseded
        && !data.turn_items.values().any(|other| {
            matches!(**other, TurnItem::RunInterruptRequest(_))
                && other.status() != ItemStatus::Cancelled
                && other.run_id() == Some(run)
        })
}

/// Drops local rows that stopped being visible, and restores delivered queued input
/// (of one run, or of any with `Some(None)`). Returns whether rows changed.
pub(crate) fn recompute(data: &mut ChatData, restore_queued: Option<Option<&str>>) -> bool {
    let may_hide = data
        .attempts
        .values()
        .any(|attempt| attempt.status == AttemptStatus::Superseded)
        || data
            .runs
            .values()
            .any(|run| run.status == RunStatus::RolledBack || is_held(run));
    let mut changed = false;
    if may_hide {
        let hidden: HashSet<usize> = data
            .rows
            .iter()
            .enumerate()
            .filter(|(_, row)| row.visibility == Visibility::Local)
            .filter(|(_, row)| {
                data.row_item(row)
                    .is_some_and(|item| !is_visible(data, item))
            })
            .map(|(index, _)| index)
            .collect();
        if !hidden.is_empty() {
            let mut index = 0;
            Arc::make_mut(&mut data.rows).retain(|_| {
                let keep = !hidden.contains(&index);
                index += 1;
                keep
            });
            changed = true;
        }
    }
    let Some(run) = restore_queued else {
        return changed;
    };
    let shown: HashSet<&str> = data.rows.iter().map(|row| &*row.item_id).collect();
    let missing: Vec<Id> = data
        .turn_items
        .iter()
        .filter(|(id, item)| {
            is_queued_input(item)
                && run.is_none_or(|run| item.run_id() == Some(run))
                && !shown.contains(&***id)
                && is_visible(data, item)
        })
        .map(|(id, _)| id.clone())
        .collect();
    for id in missing {
        changed |= upsert_row(data, &id, None, Window::default());
    }
    changed
}

fn should_drop_from_partial(data: &ChatData, item: &TurnItem, window: Window) -> bool {
    // A queued run keeps the ordinal it got when queued, so items of an unfinished run are new,
    // not unloaded history.
    let run = item.run_id().and_then(|id| data.runs.get(id));
    if run.is_some_and(|run| is_unfinished(run.status)) {
        return false;
    }
    if data.rows.iter().any(|row| *row.item_id == *item.id()) {
        return false;
    }
    if item.run_id().is_some()
        && data.timeline().any(|(row, other)| {
            row.visibility == Visibility::Local
                && other.run_id() == item.run_id()
                && other.ordinal() <= item.ordinal()
        })
    {
        return false;
    }
    if window
        .latest_local_turn_ordinal
        .is_some_and(|latest| item.ordinal() <= latest)
    {
        return true;
    }
    data.timeline()
        .filter(|(row, _)| row.visibility == Visibility::Local)
        .map(|(_, other)| other.ordinal())
        .min()
        .is_some_and(|oldest| item.ordinal() < oldest)
}

/// Whether an item not held yet belongs to history that was never loaded.
pub(crate) fn below_window(data: &ChatData, item: &TurnItem, window: Window) -> bool {
    window.partial
        && !data.turn_items.contains_key(item.id())
        && should_drop_from_partial(data, item, window)
}

/// Places the row of a local item. `previous_ordinal` is the ordinal the item had before this
/// change, if it was held. Returns whether rows changed.
pub(crate) fn upsert_row(
    data: &mut ChatData,
    item_id: &str,
    previous_ordinal: Option<u64>,
    window: Window,
) -> bool {
    let Some(item) = data.turn_items.get(item_id) else {
        return false;
    };
    // Streamed updates land on the newest rows, so search from the end.
    let index = data.rows.iter().rposition(|row| *row.item_id == *item_id);
    if let Some(index) = index {
        let row = &data.rows[index];
        if row.visibility == Visibility::Local
            && *row.source_thread == *item.thread_id()
            && previous_ordinal == Some(item.ordinal())
        {
            return false;
        }
    } else if window.partial && should_drop_from_partial(data, item, window) {
        return false;
    }
    let row = data.local_row(item);
    let ordinal = item.ordinal();
    // The item goes before the first later local row, as if its old row were removed first.
    let after_every_local = data
        .rows
        .iter()
        .rev()
        .filter(|row| row.visibility == Visibility::Local && *row.item_id != *item_id)
        .find_map(|row| data.row_item(row))
        .is_none_or(|last| (last.ordinal(), last.id()) <= (ordinal, item_id));
    let mut insertion = if after_every_local {
        data.rows.len()
    } else {
        data.rows
            .iter()
            .position(|row| {
                row.visibility == Visibility::Local
                    && *row.item_id != *item_id
                    && data
                        .row_item(row)
                        .is_some_and(|other| (other.ordinal(), other.id()) > (ordinal, item_id))
            })
            .unwrap_or(data.rows.len())
    };
    let rows = Arc::make_mut(&mut data.rows);
    if let Some(index) = index {
        rows.remove(index);
        if index < insertion {
            insertion -= 1;
        }
    }
    rows.insert(insertion, row);
    true
}

pub(crate) fn remove_row(data: &mut ChatData, item_id: &str) -> bool {
    let Some(index) = data.rows.iter().rposition(|row| *row.item_id == *item_id) else {
        return false;
    };
    Arc::make_mut(&mut data.rows).remove(index);
    true
}
