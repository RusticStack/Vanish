//! A text the agent still writes. It is stored again with every piece that arrives, so each time
//! must cost a few pages however long the text already is:
//!
//! - its events are stored without the text, which is in the row of the item or message;
//! - that row is as long as the next power of two, so that SQLite writes only the pages in which
//!   it differs;
//! - the thread's time moves every few seconds.
//!
//! The last event of a text, no longer `streaming`, is stored like any other.

use vanish_contracts::{OrchestrationV2TurnItem, ThreadId};
use vanish_db::rusqlite::{Connection, OptionalExtension as _};

use super::{reads, rows};
use crate::model::{DomainEvent, Error, EventExt as _};

/// The list of chats hears of a change that is only a time no sooner either.
const THREAD_TIME_STEP_MS: i64 = 5_000;

pub(super) fn item_grows(item: &OrchestrationV2TurnItem) -> bool {
    match item {
        OrchestrationV2TurnItem::AssistantMessage(item) => item.streaming,
        OrchestrationV2TurnItem::Reasoning(item) => item.streaming,
        _ => false,
    }
}

fn grows(event: &DomainEvent) -> bool {
    match event {
        DomainEvent::MessageUpdated(event) => event.payload.streaming,
        DomainEvent::TurnItemUpdated(event) => item_grows(&event.payload),
        _ => false,
    }
}

fn item_text(item: &mut OrchestrationV2TurnItem) -> Option<&mut String> {
    match item {
        OrchestrationV2TurnItem::AssistantMessage(item) => Some(&mut item.text),
        OrchestrationV2TurnItem::Reasoning(item) => Some(&mut item.text),
        _ => None,
    }
}

/// The text of an event, while it grows.
fn text(event: &mut DomainEvent) -> Option<&mut String> {
    if !grows(event) {
        return None;
    }
    match event {
        DomainEvent::MessageUpdated(event) => Some(&mut event.payload.text),
        DomainEvent::TurnItemUpdated(event) => item_text(&mut event.payload),
        _ => None,
    }
}

/// The body of an event's row. The event is as before afterwards.
pub(super) fn encode(event: &mut DomainEvent) -> Result<String, Error> {
    let Some(held) = text(event).map(std::mem::take) else {
        return rows::encode("event", event);
    };
    let body = rows::encode("event", event);
    if let Some(text) = text(event) {
        *text = held;
    }
    body
}

/// Gives an event that was read the text it was stored without: all there is of it by now.
pub(crate) fn fill(conn: &Connection, event: &mut DomainEvent) -> Result<(), Error> {
    if text(event).is_none_or(|text| !text.is_empty()) {
        return Ok(());
    }
    let found = match &*event {
        DomainEvent::MessageUpdated(event) => {
            reads::message(conn, &event.payload.id)?.map(|message| message.text)
        }
        DomainEvent::TurnItemUpdated(event) => {
            let id = rows::item_columns(&event.payload).id;
            let mut item = rows::one(
                conn,
                "turn item",
                "SELECT body FROM items WHERE id = ?1",
                [id],
            )?;
            item.as_mut().and_then(item_text).map(std::mem::take)
        }
        _ => None,
    };
    if let (Some(text), Some(found)) = (text(event), found) {
        *text = found;
    }
    Ok(())
}

/// JSON may end in spaces.
pub(super) fn pad(body: &mut String) {
    let length = body.len().next_power_of_two();
    body.extend(std::iter::repeat_n(' ', length - body.len()));
}

/// Whether the thread's time can stay as it is for now.
pub(super) fn keeps_time(
    conn: &Connection,
    thread_id: &ThreadId,
    event: &DomainEvent,
) -> Result<bool, Error> {
    if !grows(event) {
        return Ok(false);
    }
    let stored: Option<i64> = conn
        .prepare_cached("SELECT updated_at FROM threads WHERE id = ?1")?
        .query_row([thread_id.as_str()], |row| row.get(0))
        .optional()?;
    Ok(stored.is_some_and(|stored| {
        (0..THREAD_TIME_STEP_MS).contains(&(event.occurred_at().epoch_millis() - stored))
    }))
}
