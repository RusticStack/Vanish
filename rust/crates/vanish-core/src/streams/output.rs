//! `orchestration.subscribeCommandOutput` and `orchestration.subscribePromptSuggestion`.

use std::time::Duration;

use tokio::time::Instant;
use vanish_ansi::TERMINAL_OUTPUT_TAIL_CHARS;
use vanish_contracts::{OrchestrationV2TurnItem as TurnItem, ThreadId, TurnItemId};
use vanish_db::rusqlite::{Connection, OptionalExtension as _};

use super::feed::{Feed, Outlet, Stop, json, raw};
use super::live::{Due, Live};
use crate::model::{Error, EventExt as _, Publication};
use crate::store::{Store, decode};

/// The fastest frames a subscriber receives, and after it fell behind.
const FRAME_INTERVAL: Duration = Duration::from_millis(100);
const REPLACE_INTERVAL: Duration = Duration::from_millis(500);
/// How much of a stored output is read to make its tail.
const MAX_STORED_BYTES: usize = TERMINAL_OUTPUT_TAIL_CHARS * 4;

/// The command's state as stored: whether it still runs, and its output.
struct Stored {
    running: bool,
    output: Option<String>,
}

fn stored_of(item: TurnItem) -> Option<Stored> {
    let TurnItem::CommandExecution(item) = item else {
        return None;
    };
    Some(Stored {
        running: matches!(item.status.as_str(), "pending" | "running" | "waiting"),
        output: item.output,
    })
}

fn load(
    conn: &Connection,
    thread_id: &ThreadId,
    item_id: &TurnItemId,
) -> Result<Option<Stored>, Error> {
    let body: Option<String> = conn
        .prepare_cached("SELECT body FROM items WHERE id = ?1 AND thread_id = ?2")?
        .query_row((item_id.as_str(), thread_id.as_str()), |row| row.get(0))
        .optional()?;
    Ok(match body {
        Some(body) => stored_of(decode("turn item", &body)?),
        None => None,
    })
}

/// The tail of a stored output.
fn stored_tail(output: Option<&str>) -> (String, bool) {
    let Some(output) = output else {
        return (String::new(), false);
    };
    let mut source = output;
    if output.len() > MAX_STORED_BYTES {
        let mut from = output.len() - MAX_STORED_BYTES;
        while !output.is_char_boundary(from) {
            from += 1;
        }
        source = &output[from..];
        // Cut at a line, so that no escape sequence is split.
        if let Some(line) = source.find('\n')
            && source.len() - (line + 1) >= TERMINAL_OUTPUT_TAIL_CHARS
        {
            source = &source[line + 1..];
        }
    }
    let normalized = vanish_ansi::normalize(source);
    let cut = source.len() != output.len();
    (normalized.text, normalized.truncated || cut)
}

fn frame(kind: &str, text: &str, truncated: bool, running: bool) -> Result<vanish_rpc::Json, Stop> {
    let text = serde_json::Value::from(text);
    raw(format!(
        r#"{{"kind":"{kind}","text":{text},"truncated":{truncated},"running":{running}}}"#
    ))
}

/// The command does not exist, or is not a command.
pub(super) struct NoSuchCommand;

pub(super) async fn command<O: Outlet>(
    store: &Store,
    live: &Live,
    thread_id: ThreadId,
    item_id: TurnItemId,
    out: &mut O,
) -> Result<Result<(), NoSuchCommand>, Stop> {
    let command = (thread_id.clone(), item_id.clone());
    // Follow before reading, so that nothing written meanwhile is lost.
    let watcher = live.watch(&command);
    let wanted = command.clone();
    let mut feed = Feed::new(
        store.subscribe(),
        |_: &Stored| 1,
        move |commit: &Publication, pending| {
            for stored in &commit.events {
                if let crate::model::DomainEvent::TurnItemUpdated(update) = &stored.event
                    && *stored.event.event_thread_id() == wanted.0
                    && let TurnItem::CommandExecution(item) = &update.payload
                    && item.id == wanted.1
                    && let Some(state) = stored_of(update.payload.clone())
                {
                    // Only the newest state counts.
                    pending.clear();
                    pending.push_back(state);
                }
            }
        },
    );
    let found = store
        .read(move |conn| load(conn, &thread_id, &item_id))
        .await?;
    let Some(mut state) = found else {
        return Ok(Err(NoSuchCommand));
    };

    let mut last: Option<Instant> = None;
    let mut throttle = FRAME_INTERVAL;
    let mut first = true;
    loop {
        if let Some(last) = last {
            let next = last + throttle;
            // Output that keeps coming gathers until the pause is over.
            tokio::time::sleep_until(next).await;
        }
        last = Some(Instant::now());
        throttle = FRAME_INTERVAL;
        if !state.running {
            // The tail held live stands in for a settlement that carries no output.
            let (text, truncated) = match (&state.output, live.tail(&command)) {
                (None, Some(tail)) => (tail.text, tail.truncated),
                (output, _) => stored_tail(output.as_deref()),
            };
            let values = [frame("replace", &text, truncated, false)?];
            feed.send(out, &values).await?;
            return Ok(Ok(()));
        }
        let value = match live.due(&command, &watcher) {
            Due::Replace {
                text,
                truncated,
                overflowed,
            } => {
                if overflowed {
                    throttle = REPLACE_INTERVAL;
                }
                Some(frame("replace", &text, truncated, true)?)
            }
            Due::Append { text, truncated } if !text.is_empty() => {
                Some(frame("append", &text, truncated, true)?)
            }
            Due::Append { .. } => None,
            // Providers that only report snapshots of the output stream through the item.
            Due::Nothing => {
                if first {
                    let (text, truncated) = stored_tail(state.output.as_deref());
                    Some(frame("replace", &text, truncated, true)?)
                } else {
                    None
                }
            }
        };
        first = false;
        match value {
            Some(value) => feed.send(out, &[value]).await?,
            None => last = None,
        }
        tokio::select! {
            () = watcher.wake.notified() => {}
            ready = feed.ready() => {
                ready?;
                for next in feed.drain() {
                    // Output that only the item carries replaces what was sent.
                    if next.output != state.output {
                        Live::resend(&watcher);
                        first = true;
                    }
                    state = next;
                }
            }
        }
    }
}

pub(super) async fn suggestion<O: Outlet>(
    live: &Live,
    thread_id: ThreadId,
    out: &mut O,
) -> Result<(), Stop> {
    let mut changes = live.suggestion_changes();
    let mut sent = None;
    let mut first = true;
    loop {
        let now = live.suggestion(&thread_id);
        if first || now != sent {
            let value = match &now {
                Some((run_id, text)) => {
                    json(&serde_json::json!({ "runId": run_id, "text": text }))?
                }
                None => raw("null".to_owned())?,
            };
            out.send(&[value]).await?;
            sent = now;
            first = false;
        }
        if changes.changed().await.is_err() {
            return Err(Stop::Gone);
        }
    }
}
