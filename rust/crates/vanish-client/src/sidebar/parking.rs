//! Where the screen goes when the open chat leaves the list (`planForwardNavigation`).

use crate::ChatKey;

use super::model::{List, RowBody, Section, ThreadRow};

fn threads(list: &List) -> impl Iterator<Item = &ThreadRow> {
    list.rows.iter().filter_map(|row| match &row.body {
        RowBody::Thread(row) => Some(row.as_ref()),
        _ => None,
    })
}

/// The chat to show when the open one is settled or snoozed: the next one down that is neither,
/// from the top again after the last. None asks for a new chat.
///
/// Take `list` from before the command: afterwards the open chat has another place. When the open
/// chat is not among `parked`, there is nothing to leave and nothing to call this for.
#[must_use]
pub fn after_parking(list: &List, parked: &[ChatKey], open: &ChatKey) -> Option<ChatKey> {
    let at = place(list, open)?;
    let after = threads(list).skip(at + 1);
    after
        .chain(threads(list).take(at))
        .find(|row| can_follow(row, parked))
        .map(|row| row.chat.clone())
}

/// The chat below the open one, for "send and go on". It stops at the end: None asks for a new
/// chat.
#[must_use]
pub fn after_sending(list: &List, open: &ChatKey) -> Option<ChatKey> {
    let at = place(list, open)?;
    threads(list)
        .skip(at + 1)
        .find(|row| can_follow(row, &[]))
        .map(|row| row.chat.clone())
}

/// The row that stands for the open chat, which can be that of a thread above it.
fn place(list: &List, open: &ChatKey) -> Option<usize> {
    threads(list)
        .position(|row| row.open)
        .or_else(|| threads(list).position(|row| row.chat == *open))
}

fn can_follow(row: &ThreadRow, parked: &[ChatKey]) -> bool {
    !matches!(row.section, Section::Snoozed | Section::Settled) && !parked.contains(&row.chat)
}
