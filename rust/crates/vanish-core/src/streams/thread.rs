//! `orchestration.subscribeThread`: a snapshot or what was missed, then the thread's events.

use std::collections::HashMap;
use std::time::Duration;

use tokio::time::Instant;
use vanish_contracts::{
    OrchestrationV2DomainEvent as DomainEvent, OrchestrationV2SubscribeThreadInput as Input,
    OrchestrationV2ThreadStreamItem as Item, OrchestrationV2ThreadStreamItemEvent as EventItem,
    OrchestrationV2ThreadStreamItemSynchronized as Synchronized,
    OrchestrationV2TurnItem as TurnItem, ThreadId, lit,
};
use vanish_db::rusqlite::{Connection, OptionalExtension as _};
use vanish_rpc::Json;

use super::delta::Deltas;
use super::feed::{Feed, Outlet, Stop, json};
use crate::model::{Error, EventExt as _, StoredEvent};
use crate::read::bounded::json_length;
use crate::read::items::any_item;
use crate::store::{Store, growing, reads};

/// How long an update waits for a newer one of the same record.
const WINDOW: Duration = Duration::from_millis(50);
const MAX_PENDING_UPDATES: usize = 512;
/// A resume that would replay more than this gets a snapshot instead.
const MAX_REPLAY_EVENTS: usize = 128;
const MAX_REPLAY_BYTES: u64 = 1_048_576;

fn item_of(stored: StoredEvent) -> Item {
    Item::Event(EventItem {
        kind: lit::Event,
        sequence: stored.sequence,
        event: crate::read::wire_event(stored.event),
    })
}

/// Records that a later update replaces whole, while they are still changing.
fn coalescing_key(event: &DomainEvent) -> Option<(u8, String)> {
    let (kind, run, id) = match event {
        DomainEvent::MessageUpdated(update) => {
            let message = &update.payload;
            (message.role.as_str() == "assistant" && message.streaming).then_some(())?;
            (0, &update.run_id, message.id.as_str())
        }
        DomainEvent::TurnItemUpdated(update) => {
            let item = &update.payload;
            (any_item!(item, i => i.status.as_str()) == "running").then_some(())?;
            match item {
                TurnItem::AssistantMessage(item) => item.streaming.then_some(())?,
                TurnItem::Reasoning(item) => item.streaming.then_some(())?,
                TurnItem::CommandExecution(_)
                | TurnItem::FileChange(_)
                | TurnItem::FileSearch(_)
                | TurnItem::WebSearch(_)
                | TurnItem::DynamicTool(_) => {}
                _ => return None,
            }
            (1, &update.run_id, any_item!(item, i => i.id.as_str()))
        }
        _ => return None,
    };
    let run = run.as_ref().map_or("", |run| run.as_str());
    // The item's type cannot change, so the id names it.
    Some((kind, format!("{run}\u{0}{id}")))
}

/// The events waiting out the window, each record only in its newest state.
#[derive(Default)]
struct Pending {
    events: Vec<Option<StoredEvent>>,
    latest: HashMap<(u8, String), usize>,
    /// The record last updated of each kind: a client adds records in the order it hears of them.
    kinds: [Option<String>; 2],
    held: usize,
}

impl Pending {
    /// True when `stored` may not wait.
    fn push(&mut self, stored: StoredEvent) -> bool {
        let Some(key) = coalescing_key(&stored.event) else {
            if matches!(
                stored.event.event_type(),
                "thread.deleted" | "thread.created"
            ) {
                self.latest.clear();
                self.kinds = [None, None];
            }
            self.events.push(Some(stored));
            self.held += 1;
            return true;
        };
        let kind = &mut self.kinds[usize::from(key.0)];
        if kind.as_ref().is_some_and(|id| *id != key.1) {
            self.latest.clear();
        }
        *kind = Some(key.1.clone());
        if let Some(previous) = self.latest.insert(key, self.events.len())
            && self.events[previous].take().is_some()
        {
            self.held -= 1;
        }
        self.events.push(Some(stored));
        self.held += 1;
        false
    }

    fn take(&mut self) -> Vec<StoredEvent> {
        self.latest.clear();
        self.kinds = [None, None];
        self.held = 0;
        std::mem::take(&mut self.events)
            .into_iter()
            .flatten()
            .collect()
    }
}

/// What is sent first, and the event the live part starts after.
struct Opening {
    items: Vec<Item>,
    after: u64,
}

fn snapshot(conn: &Connection, input: &Input) -> Result<Opening, Error> {
    let thread_id = &input.thread_id;
    let not_found = || Error::ThreadNotFound {
        thread_id: thread_id.clone(),
    };
    let bounded = input.accept_bounded_snapshot == Some(true);
    let item = if bounded {
        let prune = input.accept_pruned_off_window_messages == Some(true);
        let mut item =
            crate::read::bounded_snapshot(conn, thread_id, prune)?.ok_or_else(not_found)?;
        item.id_table = (input.accept_compact_ids == Some(true)).then_some(lit::True);
        item
    } else {
        let projection =
            crate::read::wire_thread_projection(conn, thread_id)?.ok_or_else(not_found)?;
        crate::read::whole_snapshot(projection, reads::latest_sequence(conn, Some(thread_id))?)
    };
    let after = item.snapshot_sequence;
    Ok(Opening {
        items: vec![Item::Snapshot(Box::new(item))],
        after,
    })
}

/// The sequence up to which events were thrown away.
pub(super) fn pruned_through(conn: &Connection) -> Result<u64, Error> {
    let found: Option<i64> = conn
        .prepare_cached("SELECT value FROM meta WHERE key = 'events_pruned_through'")?
        .query_row([], |row| row.get(0))
        .optional()?;
    Ok(found.and_then(|n| u64::try_from(n).ok()).unwrap_or(0))
}

/// What a client that holds the thread as of `after` missed, or `None` if a snapshot is cheaper.
fn replay(conn: &Connection, thread_id: &ThreadId, after: u64) -> Result<Option<Opening>, Error> {
    let head = reads::latest_sequence(conn, Some(thread_id))?;
    if after > head || (after < head && after < pruned_through(conn)?) {
        return Ok(None);
    }
    let (count, bytes, created): (i64, i64, bool) = conn
        .prepare_cached(
            "SELECT count(*), coalesce(sum(octet_length(body)), 0),
               coalesce(max(type = 'thread.created'), 0)
             FROM (SELECT body, type FROM events
                   WHERE thread_id = ?1 AND seq > ?2 ORDER BY seq LIMIT 129)",
        )?
        .query_row(
            (thread_id.as_str(), i64::try_from(after).unwrap_or(i64::MAX)),
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )?;
    if count > MAX_REPLAY_EVENTS as i64
        || u64::try_from(bytes).unwrap_or(0) > MAX_REPLAY_BYTES
        // A thread made again under its old id is only right as a snapshot.
        || (created && reads::thread(conn, thread_id)?.is_some_and(|t| t.deleted_at.is_none()))
    {
        return Ok(None);
    }
    let mut pending = Pending::default();
    reads::for_replay(conn, thread_id, after, head, MAX_REPLAY_EVENTS, |stored| {
        // A deleted thread reads as gone: its replay starts at the last deletion.
        if stored.event.event_type() == "thread.deleted" {
            pending = Pending::default();
        }
        pending.push(stored);
    })?;
    let mut items = Vec::with_capacity(pending.held);
    let mut bytes = 0;
    for mut stored in pending.take() {
        growing::fill(conn, &mut stored.event)?;
        let item = item_of(stored);
        bytes += json_length(&item) as u64;
        if bytes > MAX_REPLAY_BYTES {
            return Ok(None);
        }
        items.push(item);
    }
    Ok(Some(Opening { items, after: head }))
}

fn open(conn: &Connection, input: &Input) -> Result<Opening, Error> {
    if let Some(after) = input.after_sequence
        && let Some(opening) = replay(conn, &input.thread_id, after)?
    {
        return Ok(opening);
    }
    snapshot(conn, input)
}

fn encode(items: Vec<Item>, deltas: Option<&mut Deltas>) -> Result<Vec<Json>, Stop> {
    let items = match deltas {
        Some(deltas) => deltas.encode(items),
        None => items,
    };
    items.iter().map(json).collect()
}

pub(super) async fn subscribe<O: Outlet>(
    store: &Store,
    input: Input,
    out: &mut O,
) -> Result<(), Stop> {
    let thread_id = input.thread_id.clone();
    let mut feed = Feed::new(
        store.subscribe(),
        |stored: &StoredEvent| json_length(&stored.event),
        move |commit, pending| {
            pending.extend(
                commit
                    .events
                    .iter()
                    .filter(|stored| *stored.event.event_thread_id() == thread_id)
                    .cloned(),
            );
        },
    );
    let marker = input.request_completion_marker == Some(true);
    let mut deltas = (input.accept_text_deltas == Some(true)).then(Deltas::default);
    let opening = store.read(move |conn| open(conn, &input)).await?;
    let after = opening.after;
    let mut items = opening.items;
    if marker {
        items.push(Item::Synchronized(Synchronized {
            kind: lit::Synchronized,
        }));
    }
    let values = encode(items, deltas.as_mut())?;
    feed.send(out, &values).await?;
    drop(values);

    let mut pending = Pending::default();
    let mut due: Option<Instant> = None;
    loop {
        let mut flush = false;
        tokio::select! {
            ready = feed.ready() => {
                ready?;
                for stored in feed.drain() {
                    if stored.sequence > after {
                        flush |= pending.push(stored);
                    }
                }
                flush |= pending.held >= MAX_PENDING_UPDATES;
                if pending.held > 0 && due.is_none() {
                    due = Some(Instant::now() + WINDOW);
                }
            }
            () = tokio::time::sleep_until(due.unwrap_or_else(Instant::now)), if due.is_some() => {
                flush = true;
            }
        }
        if flush {
            due = None;
            let items = pending.take().into_iter().map(item_of).collect();
            let values = encode(items, deltas.as_mut())?;
            feed.send(out, &values).await?;
        }
    }
}
