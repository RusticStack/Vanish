//! Every row a thread shows, as far as paging needs to know them: which item, of which thread, and
//! whether it starts a turn. Bodies are read for the rows of a page only.

#[cfg(test)]
mod tests;

use std::collections::HashSet;

use vanish_contracts::{
    OrchestrationV2AppThread, OrchestrationV2ProjectedTurnItem,
    OrchestrationV2ProjectedTurnItemVisibility as Shown, OrchestrationV2Run,
    OrchestrationV2Subagent, OrchestrationV2ThreadHistoryPage, OrchestrationV2TurnItem as TurnItem,
    ThreadId, TurnItemId, lit,
};
use vanish_db::rusqlite::{Connection, Row, params};

use super::bounded::json_length;
use super::cursor::Cursor;
use super::projection::{Visibility, fork_marker, inherited_fork};
use super::shell::fork_runs;
use super::window::visibility;
use super::wire;
use crate::model::Error;
use crate::store::{many, one, reads};

/// An older page.
const MAX_USER_TURNS: usize = 40;
const MAX_ITEMS: usize = 150;
const MAX_TURN_ITEMS: usize = 1000;
const MAX_RAW_TURNS: usize = 300;
const MAX_BYTES: usize = 2 * 1_048_576;

pub(crate) struct Entry {
    /// The thread the item belongs to.
    pub thread: ThreadId,
    pub id: String,
    pub shown: Shown,
    pub kind: String,
    run: Option<String>,
    ordinal: u64,
    turn_start: bool,
    by_user: bool,
    /// The line a fork adds, which is not stored.
    pub marker: Option<Box<TurnItem>>,
}

impl Entry {
    fn user_turn(&self) -> bool {
        self.turn_start && self.by_user
    }

    fn human(&self) -> bool {
        self.kind == "user_message" && self.by_user
    }

    pub(crate) fn run(&self) -> Option<&str> {
        self.run.as_deref()
    }

    fn input(&self) -> bool {
        matches!(self.kind.as_str(), "user_message" | "notification")
    }
}

const LOCAL: &str = "SELECT id, type, run_id, node_id, ordinal,
    CASE WHEN type = 'user_message' THEN json_extract(body, '$.inputIntent') END,
    CASE WHEN type = 'user_message' THEN json_extract(body, '$.createdBy') END
    FROM items WHERE thread_id = ?1";

fn local_entry(
    row: &Row<'_>,
    thread_id: &ThreadId,
    visible: &Visibility,
    shown: Shown,
) -> Result<Option<Entry>, Error> {
    let kind: String = row.get(1)?;
    let run: Option<String> = row.get(2)?;
    let node: Option<String> = row.get(3)?;
    let intent: Option<String> = row.get(5)?;
    if !visible.shows_item(
        run.as_deref(),
        node.as_deref(),
        intent.as_deref(),
        kind == "run_interrupt_result",
    ) {
        return Ok(None);
    }
    let by: Option<String> = row.get(6)?;
    Ok(Some(Entry {
        thread: thread_id.clone(),
        id: row.get(0)?,
        shown,
        run,
        ordinal: u64::try_from(row.get::<_, i64>(4)?).unwrap_or(0),
        turn_start: matches!(intent.as_deref(), Some("turn_start" | "queued_turn")),
        by_user: by.as_deref() == Some("user"),
        marker: None,
        kind,
    }))
}

/// The thread's own items that it shows, in order.
fn local(
    conn: &Connection,
    thread_id: &ThreadId,
    inherited: bool,
    shown: &Shown,
    keep: impl Fn(Option<&str>) -> bool,
    into: &mut Vec<Entry>,
) -> Result<(), Error> {
    let visible = visibility(conn, thread_id, inherited)?;
    let mut statement = conn.prepare_cached(&format!("{LOCAL} ORDER BY ordinal, id"))?;
    let mut rows = statement.query([thread_id.as_str()])?;
    while let Some(row) = rows.next()? {
        if let Some(entry) = local_entry(row, thread_id, &visible, *shown)?
            && keep(entry.run())
        {
            into.push(entry);
        }
    }
    Ok(())
}

/// The rows the thread shows, oldest first: those of the thread a fork came from in front.
pub(crate) fn entries(
    conn: &Connection,
    thread: &OrchestrationV2AppThread,
    seen: &mut HashSet<ThreadId>,
) -> Result<Vec<Entry>, Error> {
    seen.insert(thread.id.clone());
    let mut found = Vec::new();
    if let Some(fork) = inherited_fork(thread)
        && !seen.contains(&fork.thread_id)
        && let Some(source) = reads::thread(conn, &fork.thread_id)?
    {
        let cut: Option<OrchestrationV2Run> = one(
            conn,
            "run",
            "SELECT body FROM runs WHERE id = ?1 AND thread_id = ?2",
            [fork.run_id.as_str(), source.id.as_str()],
        )?;
        if let Some(cut) = cut {
            // What the source itself inherited comes first.
            found = entries(conn, &source, seen)?;
            found.retain(|entry| entry.thread != source.id || entry.kind == "fork");
            for entry in &mut found {
                entry.shown = Shown::Inherited;
            }
            let members = fork_runs(conn, &thread.id)?;
            let runs = reads::runs(conn, &source.id)?;
            let allowed: HashSet<&str> = runs
                .iter()
                .filter(|run| run.ordinal <= cut.ordinal)
                .filter(|run| match &members {
                    Some(members) => members.iter().any(|id| id == run.id.as_str()),
                    None => {
                        !(run.status.as_str() == "rolled_back"
                            && run.completed_at.is_some_and(|at| at < thread.created_at))
                    }
                })
                .map(|run| run.id.as_str())
                .collect();
            // Items without a run are history only in a thread imported from before runs.
            let runless = source
                .history_origin
                .as_ref()
                .is_some_and(|origin| origin.as_str() == "v1_import");
            local(
                conn,
                &source.id,
                true,
                &Shown::Inherited,
                |run| run.map_or(runless, |run| allowed.contains(run)),
                &mut found,
            )?;
        }
        let marker = fork_marker(thread, fork)?;
        found.push(Entry {
            thread: marker.source_thread_id,
            id: marker.source_item_id.as_str().to_owned(),
            shown: Shown::Synthetic,
            kind: "fork".to_owned(),
            run: None,
            ordinal: 0,
            turn_start: false,
            by_user: false,
            marker: Some(Box::new(marker.item)),
        });
    }
    local(conn, &thread.id, false, &Shown::Local, |_| true, &mut found)?;
    Ok(found)
}

/// Loads the row of an entry, at the position it has among all rows.
fn load(
    conn: &Connection,
    entry: &Entry,
    position: usize,
) -> Result<OrchestrationV2ProjectedTurnItem, Error> {
    let item = match &entry.marker {
        Some(marker) => (**marker).clone(),
        None => one::<TurnItem>(
            conn,
            "turn item",
            "SELECT body FROM items WHERE id = ?1",
            [entry.id.as_str()],
        )?
        .ok_or_else(|| Error::StoredRecord {
            table: "items",
            cause: format!("row {} disappeared during a read", entry.id),
        })?,
    };
    let source_item_id =
        TurnItemId::new(entry.id.clone()).map_err(|error| Error::StoredRecord {
            table: "items",
            cause: error.to_string(),
        })?;
    Ok(OrchestrationV2ProjectedTurnItem {
        position: position as u64,
        visibility: entry.shown,
        source_thread_id: entry.thread.clone(),
        source_item_id,
        item,
    })
}

/// How far back from `rows.end` a page reaches.
struct Policy {
    /// Some turn is in reach, so whole turns are taken, up to more rows.
    with_turns: bool,
    max_bytes: usize,
}

fn turn_limit(items: usize, user_turns: usize, raw_turns: usize) -> bool {
    items >= MAX_TURN_ITEMS || user_turns >= MAX_USER_TURNS || raw_turns >= MAX_RAW_TURNS
}

/// Takes rows from the newest of `len` backwards. Returns how many; always one if there is one.
/// `row` says what one costs and whether it is a user turn or any turn's start.
fn select(
    len: usize,
    policy: &Policy,
    mut row: impl FnMut(usize) -> Result<(usize, bool, bool), Error>,
) -> Result<usize, Error> {
    let (mut taken, mut bytes, mut user_turns, mut raw_turns) = (0, 0, 0, 0);
    for index in (0..len).rev() {
        let full = if policy.with_turns {
            turn_limit(taken, user_turns, raw_turns)
        } else {
            taken >= MAX_ITEMS
        };
        if full {
            break;
        }
        let (cost, user_turn, start) = row(index)?;
        if taken > 0 && bytes + cost > policy.max_bytes {
            break;
        }
        taken += 1;
        bytes += cost;
        user_turns += usize::from(user_turn);
        raw_turns += usize::from(start);
    }
    Ok(taken)
}

/// Which rows start a turn of any kind: a turn-starting message, or the notification that woke a
/// run.
fn turn_starts(entries: &[Entry]) -> Vec<bool> {
    let mut started: HashSet<&str> = HashSet::new();
    entries
        .iter()
        .map(|entry| {
            if !entry.input() {
                return false;
            }
            let first = entry.run.as_deref().is_some_and(|run| started.insert(run));
            if entry.kind == "notification" {
                first
            } else {
                entry.turn_start
            }
        })
        .collect()
}

/// Where the cursor's row stands: the page ends before it.
fn cursor_end(entries: &[Entry], cursor: &Cursor) -> usize {
    if let Some(at) = entries
        .iter()
        .position(|e| e.thread.as_str() == cursor.st && e.id == cursor.si)
    {
        return at;
    }
    // A rewind can hide the row and shift every newer one.
    if let Some(ordinal) = cursor.o {
        return entries
            .iter()
            .position(|e| {
                e.shown == Shown::Local
                    && e.thread.as_str() == cursor.st
                    && (e.ordinal > ordinal || (e.ordinal == ordinal && e.id >= cursor.si))
            })
            .unwrap_or(entries.len());
    }
    let position = usize::try_from(cursor.p).unwrap_or(usize::MAX);
    position.min(entries.len())
}

/// Whether a page that starts at `oldest` should say there is an earlier message of the user.
fn earlier_message(entries: &[Entry], oldest: usize, taken: &[usize]) -> bool {
    if oldest == 0 || taken.iter().any(|&at| entries[at].user_turn()) {
        return false;
    }
    let steered = taken.iter().any(|&at| entries[at].human());
    entries[..oldest]
        .iter()
        .any(|e| if steered { e.user_turn() } else { e.human() })
}

/// Seek to the anchor and keep one extra visible row for has-more. Only local rows carry
/// ordinals, so their cursor position can be relative to this window, as for a first snapshot.
/// An inherited page, a moved anchor or a dependency outside the page needs the full view.
fn local_history(
    conn: &Connection,
    thread_id: &ThreadId,
    cursor: &Cursor,
) -> Result<Option<Vec<Entry>>, Error> {
    let Some(ordinal) = cursor.o.and_then(|value| i64::try_from(value).ok()) else {
        return Ok(None);
    };
    if cursor.st != thread_id.as_str() {
        return Ok(None);
    }
    let visible = visibility(conn, thread_id, false)?;
    let mut statement = conn.prepare_cached(&format!(
        "{LOCAL} AND ordinal <= ?2 AND (ordinal < ?2 OR id <= ?3)
         ORDER BY ordinal DESC, id DESC"
    ))?;
    let mut rows = statement.query(params![thread_id.as_str(), ordinal, cursor.si])?;
    let mut found = Vec::new();
    let (mut users, mut starts) = (0, 0);
    while let Some(row) = rows.next()? {
        let Some(entry) = local_entry(row, thread_id, &visible, Shown::Local)? else {
            continue;
        };
        if found.is_empty() {
            if entry.id != cursor.si || Some(entry.ordinal) != cursor.o {
                return Ok(None);
            }
        } else if turn_limit(found.len() - 1, users, starts) {
            // Without a user turn in view, an older one could still change the page limit.
            if users == 0 {
                return Ok(None);
            }
            found.push(entry);
            break;
        } else {
            // A notification can depend on the first input in a run. A stop result can
            // bring along an older request.
            if matches!(entry.kind.as_str(), "notification" | "run_interrupt_result") {
                return Ok(None);
            }
            users += usize::from(entry.user_turn());
            starts += usize::from(entry.turn_start);
        }
        found.push(entry);
    }
    found.reverse();
    Ok((!found.is_empty()).then_some(found))
}

/// The rows before the cursor's, as one older page.
pub(crate) fn history_page(
    conn: &Connection,
    thread_id: &ThreadId,
    cursor: &str,
) -> Result<OrchestrationV2ThreadHistoryPage, Error> {
    let not_found = || Error::ThreadNotFound {
        thread_id: thread_id.clone(),
    };
    let cursor = Cursor::decode(cursor)?;
    let thread = reads::thread(conn, thread_id)?.ok_or_else(not_found)?;
    if thread.deleted_at.is_some() {
        return Err(not_found());
    }
    let entries = if inherited_fork(&thread).is_none()
        && let Some(local) = local_history(conn, thread_id, &cursor)?
    {
        local
    } else {
        entries(conn, &thread, &mut HashSet::new())?
    };
    let sequence = reads::latest_sequence(conn, Some(thread_id))?;
    let end = cursor_end(&entries, &cursor);
    let starts = turn_starts(&entries);
    let policy = Policy {
        with_turns: entries[..end].iter().any(Entry::user_turn),
        max_bytes: MAX_BYTES,
    };
    let chosen = select(end, &policy, |at| {
        Ok((0, entries[at].user_turn(), starts[at]))
    })?;

    // The rows are read newest first until they fill the page's bytes.
    let mut loaded: Vec<(usize, OrchestrationV2ProjectedTurnItem, usize)> = Vec::new();
    let mut counted = HashSet::new();
    let mut bytes = 0;
    for at in (end - chosen..end).rev() {
        let mut row = load(conn, &entries[at], at)?;
        row.item = wire::turn_item(row.item);
        // A task shown by its row brings its record along.
        let task = match &row.item {
            TurnItem::Subagent(item) if entries[at].thread == *thread_id => conn
                .prepare_cached(
                    "SELECT octet_length(body) FROM subagents WHERE id = ?1 AND thread_id = ?2",
                )?
                .query_map([item.subagent_id.as_str(), thread_id.as_str()], |row| {
                    row.get::<_, i64>(0)
                })?
                .next()
                .transpose()?
                .filter(|_| counted.insert(item.subagent_id.as_str().to_owned()))
                .and_then(|length| usize::try_from(length).ok()),
            _ => None,
        };
        let position = std::mem::replace(&mut row.position, loaded.len() as u64);
        let cost = json_length(&row) + task.unwrap_or(0);
        row.position = position;
        bytes += cost;
        let full = !loaded.is_empty() && bytes > MAX_BYTES;
        loaded.push((at, row, cost));
        if full {
            break;
        }
    }
    let first_loaded = loaded.last().map_or(end, |row| row.0);
    let taken = select(loaded.len(), &policy, |index| {
        let (at, _, cost) = &loaded[loaded.len() - 1 - index];
        Ok((*cost, entries[*at].user_turn(), starts[*at]))
    })?;
    // `loaded` is newest first: the page is its first `taken`.
    loaded.truncate(taken);
    loaded.reverse();
    let start = loaded.first().map_or(end, |row| row.0);

    let token = |at: usize| {
        let entry = &entries[at];
        Cursor {
            v: 1,
            seq: sequence,
            st: entry.thread.as_str().to_owned(),
            si: entry.id.clone(),
            p: at as u64,
            o: (entry.shown == Shown::Local).then_some(entry.ordinal),
        }
        .encode()
    };
    // The bytes can cut the page short of what the turn and row limits chose.
    let cut_by_bytes = start > first_loaded;
    let older = end - chosen > 0;
    let has_more = cut_by_bytes || older;
    let next_cursor = if cut_by_bytes {
        Some(token(start)?)
    } else if older {
        Some(token(end - chosen)?)
    } else {
        None
    };
    let has_earlier = has_more && {
        let (oldest, range): (usize, Vec<usize>) = if cut_by_bytes {
            (start, loaded.iter().map(|row| row.0).collect())
        } else {
            (end - chosen, (end - chosen..end).collect())
        };
        earlier_message(&entries, oldest, &range)
    };

    // A stop's result is read as a steer without the request it answers.
    let mut runs: HashSet<&str> = loaded
        .iter()
        .filter(|(at, _, _)| entries[*at].kind == "run_interrupt_result")
        .filter_map(|(at, _, _)| entries[*at].run.as_deref())
        .collect();
    for (at, _, _) in &loaded {
        if entries[*at].kind == "run_interrupt_request"
            && let Some(run) = entries[*at].run.as_deref()
        {
            runs.remove(run);
        }
    }
    let mut rows = Vec::new();
    for (at, entry) in entries.iter().enumerate() {
        if entry.kind == "run_interrupt_request"
            && entry.run.as_deref().is_some_and(|run| runs.contains(run))
        {
            let mut row = load(conn, entry, at)?;
            row.item = wire::turn_item(row.item);
            rows.push(row);
        }
    }
    rows.extend(loaded.into_iter().map(|(_, row, _)| row));
    super::projection::number(&mut rows, 0);

    let task_ids: Vec<&str> = rows
        .iter()
        .filter_map(|row| match &row.item {
            TurnItem::Subagent(item) if row.source_thread_id == *thread_id => {
                Some(item.subagent_id.as_str())
            }
            _ => None,
        })
        .collect();
    let mut subagents: Vec<OrchestrationV2Subagent> = many(
        conn,
        "subagent",
        "SELECT body FROM subagents WHERE thread_id = ?1
           AND id IN (SELECT value FROM json_each(?2))",
        [
            thread_id.as_str(),
            serde_json::Value::from(task_ids).to_string().as_str(),
        ],
    )?;
    subagents.sort_by(|a, b| {
        (a.started_at.map(|at| at.epoch_millis()), a.id.as_str())
            .cmp(&(b.started_at.map(|at| at.epoch_millis()), b.id.as_str()))
    });
    Ok(OrchestrationV2ThreadHistoryPage {
        snapshot_sequence: sequence,
        items: rows,
        next_cursor,
        has_more_history: has_more,
        subagents: (!subagents.is_empty()).then_some(subagents),
        has_earlier_user_message: has_earlier.then_some(lit::True),
        id_table: None,
    })
}

/// Which rows of the timeline a reader asks for.
#[derive(Debug, Clone, Default)]
pub struct TimelineQuery {
    pub limit: usize,
    /// Rows after this position; positions count every row the thread shows.
    pub after_position: Option<u64>,
    /// The newest rows before this position instead.
    pub before_position: Option<u64>,
    /// Every row, not only what was said.
    pub activity: bool,
    /// One row, by its item.
    pub item_id: Option<TurnItemId>,
}

/// One page of the timeline.
#[derive(Debug, Clone)]
pub struct TimelinePage {
    pub items: Vec<OrchestrationV2ProjectedTurnItem>,
    /// How many rows the thread shows.
    pub total_items: u64,
    pub has_more: bool,
    pub has_earlier: bool,
}

pub(crate) fn timeline_page(
    conn: &Connection,
    thread_id: &ThreadId,
    query: &TimelineQuery,
) -> Result<TimelinePage, Error> {
    let not_found = || Error::ThreadNotFound {
        thread_id: thread_id.clone(),
    };
    let thread = reads::thread(conn, thread_id)?.ok_or_else(not_found)?;
    let entries = entries(conn, &thread, &mut HashSet::new())?;
    let in_view: Vec<usize> = (0..entries.len())
        .filter(|&at| match &query.item_id {
            Some(id) => entries[at].id == id.as_str(),
            None => {
                query.activity
                    || matches!(
                        entries[at].kind.as_str(),
                        "user_message" | "assistant_message" | "proposed_plan"
                    )
            }
        })
        .collect();
    let after = query.after_position;
    let before = query.before_position;
    let matching: Vec<usize> = match query.item_id {
        Some(_) => in_view.clone(),
        None => in_view
            .iter()
            .copied()
            .filter(|&at| {
                after.is_none_or(|after| at as u64 > after)
                    && before.is_none_or(|before| (at as u64) < before)
            })
            .collect(),
    };
    let page = if before.is_none() {
        &matching[..matching.len().min(query.limit)]
    } else {
        &matching[matching.len().saturating_sub(query.limit)..]
    };
    let first = page
        .first()
        .map_or(after.map_or(0, |after| after + 1), |&at| at as u64);
    let has_more = match before {
        None => matching.len() > page.len(),
        Some(before) => in_view.last().is_some_and(|&at| at as u64 >= before),
    };
    let has_earlier = in_view.first().is_some_and(|&at| (at as u64) < first);
    Ok(TimelinePage {
        items: page
            .iter()
            .map(|&at| load(conn, &entries[at], at))
            .collect::<Result<_, _>>()?,
        total_items: entries.len() as u64,
        has_more,
        has_earlier,
    })
}
