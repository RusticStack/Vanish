//! `orchestration.subscribeAttention`: what a client in the background is told, and nothing else.

use std::collections::HashSet;

use tokio::sync::broadcast::error::RecvError;
use tokio::sync::watch;
use unicode_segmentation::UnicodeSegmentation as _;
use vanish_contracts::{
    DateTimeUtc, EnvironmentId, OrchestrationV2Run as Run,
    OrchestrationV2RuntimeRequest as RuntimeRequest, OrchestrationV2TurnItem as TurnItem,
    PeersPassOnInput, ThreadId,
};
use vanish_db::rusqlite::{Connection, OptionalExtension as _, params};
use vanish_rpc::Json;

use super::feed::{Outlet, Stop, json};
use crate::decide::thread_state::is_delegated_app_thread;
use crate::model::{
    ATTENTION_KEEP_DAYS, ATTENTION_KEEP_ROWS, ATTENTION_QUEUE, ATTENTION_TEXT_LIMIT, AtComputer,
    AttentionInput, AttentionItem, AttentionKind, DomainEvent, Error, EventExt as _, StoredEvent,
};
use crate::read::{asked, is_unattended, thread_shell};
use crate::store::{Store, decode, reads};

/// A run that ended longer ago than this and is written again is not news.
const STALE_MILLIS: i64 = 60 * 60 * 1000;
const DAY_MILLIS: i64 = 24 * 60 * 60 * 1000;

fn kind_text(kind: AttentionKind) -> &'static str {
    match kind {
        AttentionKind::Finished => "finished",
        AttentionKind::Failed => "failed",
        AttentionKind::Limited => "limited",
        AttentionKind::Approval => "approval",
        AttentionKind::Question => "question",
        AttentionKind::Cleared => "cleared",
    }
}

fn kind_of(text: &str) -> Option<AttentionKind> {
    Some(match text {
        "finished" => AttentionKind::Finished,
        "failed" => AttentionKind::Failed,
        "limited" => AttentionKind::Limited,
        "approval" => AttentionKind::Approval,
        "question" => AttentionKind::Question,
        "cleared" => AttentionKind::Cleared,
        _ => return None,
    })
}

/// Markdown marks and line breaks removed, at most [`ATTENTION_TEXT_LIMIT`] characters.
fn plain(text: &str) -> String {
    let mut plain = String::new();
    let mut length = 0;
    let words = text
        .lines()
        .flat_map(|line| {
            line.trim_start_matches(['#', '>', ' ', '\t'])
                .split_whitespace()
        })
        .filter(|word| !word.chars().all(|c| matches!(c, '-' | '*' | '`')));
    for word in words {
        let word = word.replace("**", "").replace('`', "");
        let pieces = (length > 0).then_some(" ").into_iter();
        for grapheme in pieces.chain(word.graphemes(true)) {
            let count = grapheme.chars().count();
            if length + count > ATTENTION_TEXT_LIMIT {
                // Make room for the mark that says there is more.
                while length >= ATTENTION_TEXT_LIMIT {
                    length -= usize::from(plain.pop().is_some());
                }
                plain.push('…');
                return plain;
            }
            plain.push_str(grapheme);
            length += count;
        }
    }
    plain
}

/// What a commit's events ask to be said.
enum Note {
    Say {
        kind: AttentionKind,
        thread_id: ThreadId,
        /// The run or request id.
        ref_id: String,
        text: String,
    },
    /// Withdraw what was said about a request.
    Answered { ref_id: String },
    /// Withdraw what was said about the ends of a thread's runs up to a time. A request that was
    /// seen and not answered still needs the user.
    Opened { thread_id: ThreadId, at: i64 },
    /// Withdraw everything said about a thread.
    Gone { thread_id: ThreadId },
}

/// Also for a chat on another computer.
fn is_subagent(conn: &Connection, thread_id: &ThreadId) -> Result<bool, Error> {
    Ok(reads::thread(conn, thread_id)?.is_some_and(|thread| is_delegated_app_thread(&thread)))
}

/// The last thing the assistant said in a run.
fn last_answer(conn: &Connection, run: &Run) -> Result<String, Error> {
    let mut statement =
        conn.prepare_cached("SELECT body FROM messages WHERE run_id = ?1 ORDER BY row DESC")?;
    let mut rows = statement.query([run.id.as_str()])?;
    while let Some(row) = rows.next()? {
        let body: String = row.get(0)?;
        let message: vanish_contracts::OrchestrationV2ConversationMessage =
            decode("message", &body)?;
        if message.role.as_str() == "assistant" && !message.text.trim().is_empty() {
            return Ok(message.text);
        }
    }
    Ok(String::new())
}

fn item_of(conn: &Connection, sql: &str, key: &str) -> Result<Option<TurnItem>, Error> {
    let body: Option<String> = conn
        .prepare_cached(sql)?
        .query_row([key], |row| row.get(0))
        .optional()?;
    body.map(|body| decode("turn item", &body)).transpose()
}

fn failure(conn: &Connection, run: &Run) -> Result<(AttentionKind, String), Error> {
    let found = item_of(
        conn,
        "SELECT body FROM items WHERE run_id = ?1 AND type = 'error' ORDER BY ordinal DESC LIMIT 1",
        run.id.as_str(),
    )?;
    Ok(match found {
        Some(TurnItem::Error(item)) => {
            let limited = item.failure.class.as_str() == "usage_limit";
            let kind = if limited {
                AttentionKind::Limited
            } else {
                AttentionKind::Failed
            };
            (kind, item.failure.message)
        }
        _ => (AttentionKind::Failed, "The run failed.".to_owned()),
    })
}

/// Whether nobody waits for the end of this run.
fn is_unasked(conn: &Connection, run: &Run) -> Result<bool, Error> {
    let Some(shell) = thread_shell(conn, &run.thread_id)? else {
        return Ok(true);
    };
    let time = |at: Option<Option<DateTimeUtc>>| at.flatten().map(DateTimeUtc::epoch_millis);
    let ended = run.completed_at.map(DateTimeUtc::epoch_millis);
    let snoozed = time(shell.snoozed_until).is_some_and(|until| Some(until) > ended)
        && time(shell.snoozed_at).is_none_or(|since| ended.is_none_or(|ended| since <= ended));
    if snoozed || shell.archived_at.is_some() || shell.active_run_id.is_some() {
        return Ok(true);
    }
    is_unattended(conn, run, &shell)
}

fn run_note(conn: &Connection, run: &Run, now: i64) -> Result<Option<Note>, Error> {
    let completed = match run.status.as_str() {
        "completed" => true,
        "failed" => false,
        _ => return Ok(None),
    };
    let stale = run
        .completed_at
        .is_some_and(|ended| now - ended.epoch_millis() > STALE_MILLIS);
    // A delegated task's result goes to the thread that asked for it.
    if stale || run.delegated_task_id.is_some() || is_subagent(conn, &run.thread_id)? {
        return Ok(None);
    }
    // An end that asks for the user is news like a failure.
    let blocked = run.permission_denied.is_some();
    if completed && !blocked && is_unasked(conn, run)? {
        return Ok(None);
    }
    let (kind, text) = if blocked {
        (AttentionKind::Question, last_answer(conn, run)?)
    } else if completed {
        (AttentionKind::Finished, last_answer(conn, run)?)
    } else {
        failure(conn, run)?
    };
    Ok(Some(Note::Say {
        kind,
        thread_id: run.thread_id.clone(),
        ref_id: run.id.to_string(),
        text,
    }))
}

fn request_note(
    conn: &Connection,
    thread_id: &ThreadId,
    request: &RuntimeRequest,
) -> Result<Option<Note>, Error> {
    let ref_id = request.id.to_string();
    if request.status.as_str() != "pending" {
        return Ok(Some(Note::Answered { ref_id }));
    }
    let kind = match request.kind.as_str() {
        "user_input" => AttentionKind::Question,
        // The server answers these itself; no client shows them as waiting.
        "auth_refresh" | "dynamic_tool_call" => return Ok(None),
        _ => AttentionKind::Approval,
    };
    let item = item_of(
        conn,
        "SELECT body FROM items WHERE node_id = ?1
           AND type IN ('approval_request', 'user_input_request') ORDER BY ordinal DESC LIMIT 1",
        request.node_id.as_str(),
    )?;
    let text = item.as_ref().and_then(asked);
    let fallback = if kind == AttentionKind::Question {
        "A question is waiting."
    } else {
        "An approval is waiting."
    };
    Ok(Some(Note::Say {
        kind,
        thread_id: thread_id.clone(),
        ref_id,
        text: text.unwrap_or(fallback).to_owned(),
    }))
}

/// A turn item that waits for the user by itself, without a runtime request.
fn waiting_note(item: &TurnItem) -> Option<Note> {
    let (thread_id, id, status, text) = match item {
        TurnItem::SecretRequest(item) => (
            &item.thread_id,
            &item.id,
            &item.status,
            format!("{}: {}", item.label, item.reason),
        ),
        TurnItem::HandoffRequest(item) => (
            &item.thread_id,
            &item.id,
            &item.status,
            item.continuation_prompt
                .clone()
                .unwrap_or_else(|| "A handoff is waiting.".to_owned()),
        ),
        _ => return None,
    };
    let ref_id = id.to_string();
    Some(if status.as_str() == "waiting" {
        Note::Say {
            kind: AttentionKind::Question,
            thread_id: thread_id.clone(),
            ref_id,
            text,
        }
    } else {
        Note::Answered { ref_id }
    })
}

fn note(conn: &Connection, event: &DomainEvent, now: i64) -> Result<Option<Note>, Error> {
    let thread_id = event.event_thread_id();
    let opened = |at: Option<DateTimeUtc>| {
        at.map(|at| Note::Opened {
            thread_id: thread_id.clone(),
            at: at.epoch_millis(),
        })
    };
    Ok(match event {
        DomainEvent::RunCreated(update) => run_note(conn, &update.payload, now)?,
        DomainEvent::RunUpdated(update) => run_note(conn, &update.payload, now)?,
        DomainEvent::RuntimeRequestUpdated(update) => {
            request_note(conn, thread_id, &update.payload)?
        }
        DomainEvent::TurnItemUpdated(update) => waiting_note(&update.payload),
        DomainEvent::ThreadVisitRecorded(update) => opened(update.payload.last_visited_at),
        DomainEvent::ThreadArchived(update) => match event.event_type() {
            "thread.visited" => opened(update.payload.last_visited_at),
            "thread.deleted" | "thread.archived" => Some(Note::Gone {
                thread_id: thread_id.clone(),
            }),
            _ => None,
        },
        _ => None,
    })
}

/// The server whose items are passed on.
struct From<'a> {
    id: &'a str,
    label: &'a str,
}

struct Writer<'a> {
    conn: &'a Connection,
    /// `None` for what happened on this one.
    from: Option<From<'a>>,
    /// The sequence of the newest row.
    last: i64,
    now: i64,
    wrote: bool,
}

impl Writer<'_> {
    fn insert(
        &mut self,
        event_seq: i64,
        thread_id: &str,
        kind: AttentionKind,
        ref_id: &str,
        title: &str,
        text: &str,
    ) -> Result<(), Error> {
        // Cursors only move forward, also when one event says several things.
        let seq = event_seq.max(self.last + 1);
        let written = self
            .conn
            .prepare_cached(
                "INSERT OR IGNORE INTO attention
                   (seq, thread_id, kind, ref_id, title, text, at, origin, origin_id)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            )?
            .execute(params![
                seq,
                thread_id,
                kind_text(kind),
                ref_id,
                title,
                text,
                self.now,
                self.from.as_ref().map(|from| from.label),
                self.from.as_ref().map(|from| from.id),
            ])?;
        if written > 0 {
            self.last = seq;
            self.wrote = true;
        }
        Ok(())
    }

    /// Withdraws the rows `filter` picks that are not yet withdrawn.
    fn clear(
        &mut self,
        event_seq: i64,
        filter: &str,
        values: impl vanish_db::rusqlite::Params,
    ) -> Result<(), Error> {
        let sql = format!(
            "SELECT a.seq, a.thread_id, a.title FROM attention a WHERE {filter}
               AND a.kind <> 'cleared' AND NOT EXISTS (SELECT 1 FROM attention c
                 WHERE c.kind = 'cleared' AND c.ref_id = CAST(a.seq AS TEXT))
             ORDER BY a.seq"
        );
        let found = self
            .conn
            .prepare_cached(&sql)?
            .query_map(values, |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        for (seq, thread_id, title) in found {
            self.insert(
                event_seq,
                &thread_id,
                AttentionKind::Cleared,
                &seq.to_string(),
                &title,
                "",
            )?;
        }
        Ok(())
    }

    fn apply(&mut self, event_seq: i64, note: Note) -> Result<(), Error> {
        match note {
            Note::Say {
                kind,
                thread_id,
                ref_id,
                text,
            } => {
                let title = reads::thread(self.conn, &thread_id)?
                    .map_or_else(String::new, |thread| thread.title);
                self.insert(
                    event_seq,
                    thread_id.as_str(),
                    kind,
                    &ref_id,
                    &title,
                    &plain(&text),
                )
            }
            Note::Answered { ref_id } => self.clear(
                event_seq,
                "a.kind IN ('approval', 'question') AND a.ref_id = ?1",
                [ref_id],
            ),
            // Few rows are kept, so reading them all for a thread costs little.
            Note::Opened { thread_id, at } => self.clear(
                event_seq,
                "a.thread_id = ?1 AND a.at <= ?2 AND (a.kind NOT IN ('approval', 'question')
                   OR EXISTS (SELECT 1 FROM runs r WHERE r.id = a.ref_id))",
                params![thread_id.as_str(), at],
            ),
            Note::Gone { thread_id } => {
                self.clear(event_seq, "a.thread_id = ?1", [thread_id.as_str()])
            }
        }
    }
}

fn newest(conn: &Connection) -> Result<i64, Error> {
    Ok(conn
        .prepare_cached("SELECT coalesce(max(seq), 0) FROM attention")?
        .query_row([], |row| row.get(0))?)
}

/// The sequence up to which rows were dropped.
fn dropped_through(conn: &Connection) -> Result<i64, Error> {
    let found: Option<i64> = conn
        .prepare_cached("SELECT value FROM meta WHERE key = 'attention_pruned_through'")?
        .query_row([], |row| row.get(0))
        .optional()?;
    Ok(found.unwrap_or(0))
}

/// Keeps the newest rows up to the limits of number and age.
fn drop_old(conn: &Connection, now: i64) -> Result<(), Error> {
    let by_count: Option<i64> = conn
        .prepare_cached("SELECT seq FROM attention ORDER BY seq DESC LIMIT 1 OFFSET ?1")?
        .query_row([ATTENTION_KEEP_ROWS], |row| row.get(0))
        .optional()?;
    // Rows are in the order of time, so the oldest are at the front.
    let oldest_kept = now - i64::from(ATTENTION_KEEP_DAYS) * DAY_MILLIS;
    let mut through = by_count.unwrap_or(0);
    let mut statement = conn.prepare_cached("SELECT seq, at FROM attention ORDER BY seq")?;
    let mut rows = statement.query([])?;
    while let Some(row) = rows.next()? {
        if row.get::<_, i64>(1)? >= oldest_kept {
            break;
        }
        through = through.max(row.get(0)?);
    }
    if through > 0 {
        conn.prepare_cached("DELETE FROM attention WHERE seq <= ?1")?
            .execute([through])?;
        conn.prepare_cached(
            "INSERT INTO meta (key, value) VALUES ('attention_pruned_through', ?1)
             ON CONFLICT (key) DO UPDATE SET value = max(value, excluded.value)",
        )?
        .execute([through])?;
    }
    Ok(())
}

/// Writes the `attention` rows these events call for, in their transaction, and drops rows
/// past the limits. True when a row was written ([`crate::model::Publication::attention`]).
///
/// # Errors
///
/// The database refused, or a record cannot be read.
pub fn record(conn: &Connection, events: &[StoredEvent], now: DateTimeUtc) -> Result<bool, Error> {
    let now = now.epoch_millis();
    let mut writer: Option<Writer<'_>> = None;
    for stored in events {
        let Some(note) = note(conn, &stored.event, now)? else {
            continue;
        };
        let writer = match &mut writer {
            Some(writer) => writer,
            none => none.insert(Writer {
                conn,
                from: None,
                last: newest(conn)?,
                now,
                wrote: false,
            }),
        };
        writer.apply(i64::try_from(stored.sequence).unwrap_or(i64::MAX), note)?;
    }
    let wrote = writer.is_some_and(|writer| writer.wrote);
    if wrote {
        drop_old(conn, now)?;
    }
    Ok(wrote)
}

/// Keeps what another server says for the clients that do not reach it. What it said before is
/// kept once. Returns whether a row was written.
fn pass(conn: &Connection, input: &PeersPassOnInput, now: i64) -> Result<bool, Error> {
    let id = input.environment_id.as_str();
    // One past what every cursor has seen.
    let next = i64::try_from(reads::latest_sequence(conn, None)?).unwrap_or(i64::MAX);
    let next = next.saturating_add(1);
    let mut writer = Writer {
        conn,
        from: Some(From {
            id,
            label: &input.label,
        }),
        last: newest(conn)?,
        now,
        wrote: false,
    };
    if input.is_whole {
        let open = input
            .items
            .iter()
            .map(|item| format!("{id}:{}", item.sequence));
        let open = serde_json::Value::from(open.collect::<Vec<_>>()).to_string();
        writer.clear(
            next,
            "a.origin_id = ?1 AND a.kind IN ('approval', 'question')
               AND a.ref_id NOT IN (SELECT value FROM json_each(?2))",
            [id, &open],
        )?;
    }
    for item in &input.items {
        match (kind_of(&item.attention), item.clears) {
            (Some(AttentionKind::Cleared), Some(cleared)) => {
                writer.clear(
                    next,
                    "a.origin_id = ?1 AND a.ref_id = ?2",
                    [id, &format!("{id}:{cleared}")],
                )?;
            }
            (Some(kind), None) => writer.insert(
                next,
                item.thread_id.as_str(),
                kind,
                &format!("{id}:{}", item.sequence),
                &plain(&item.title),
                &plain(&item.text),
            )?,
            _ => {}
        }
    }
    if writer.wrote {
        drop_old(conn, now)?;
    }
    Ok(writer.wrote)
}

impl Store {
    /// Tells what needs the user on another server to this one's clients, under its name.
    ///
    /// # Errors
    ///
    /// When the database refuses.
    pub async fn pass_attention(
        &self,
        input: PeersPassOnInput,
        now: DateTimeUtc,
    ) -> Result<(), Error> {
        self.transact(move |tx| {
            if pass(tx.conn(), &input, now.epoch_millis())? {
                tx.publish_attention();
            }
            Ok(())
        })
        .await
    }
}

struct Row {
    seq: u64,
    thread_id: String,
    kind: String,
    ref_id: String,
    title: String,
    text: String,
    at: i64,
    origin: Option<String>,
    origin_id: Option<String>,
}

impl Row {
    /// The sequence of the row this one withdraws.
    fn clears(&self) -> Option<u64> {
        (self.kind == "cleared").then(|| self.ref_id.parse().ok())?
    }

    fn item(self) -> Option<AttentionItem> {
        let attention = kind_of(&self.kind)?;
        let clears = self.clears();
        Some(AttentionItem::Attention {
            sequence: self.seq,
            thread_id: ThreadId::new(self.thread_id).ok()?,
            title: self.title,
            attention,
            text: self.text,
            origin: self.origin,
            origin_id: self.origin_id.and_then(|id| EnvironmentId::new(id).ok()),
            clears,
        })
    }
}

fn rows(conn: &Connection, filter: &str, after: i64, limit: usize) -> Result<Vec<Row>, Error> {
    let sql = format!(
        "SELECT a.seq, a.thread_id, a.kind, a.ref_id, a.title, a.text, a.at, a.origin,
           a.origin_id
         FROM attention a
         WHERE a.seq > ?1 {filter} ORDER BY a.seq LIMIT ?2"
    );
    let found = conn
        .prepare_cached(&sql)?
        .query_map(
            params![after, i64::try_from(limit).unwrap_or(i64::MAX)],
            |row| {
                Ok(Row {
                    seq: u64::try_from(row.get::<_, i64>(0)?).unwrap_or(0),
                    thread_id: row.get(1)?,
                    kind: row.get(2)?,
                    ref_id: row.get(3)?,
                    title: row.get(4)?,
                    text: row.get(5)?,
                    at: row.get(6)?,
                    origin: row.get(7)?,
                    origin_id: row.get(8)?,
                })
            },
        )?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(found)
}

/// What one subscriber holds, so that only what it was told is withdrawn.
#[derive(Default)]
struct Told {
    /// Sequences of the items it has and that are not withdrawn.
    open: HashSet<u64>,
    /// The sequence up to which the table was read.
    read: i64,
    /// Its cursor when it subscribed: it holds what is older.
    held: u64,
    /// The row after `read` waits until the user left the computer, and with it all later ones,
    /// so that the subscriber's cursor never passes something it was not told.
    waits: bool,
}

impl Told {
    /// `rows` are all there is after `read`, or many of them.
    fn items(&mut self, mut rows: Vec<Row>, here: AtComputer) -> Vec<AttentionItem> {
        let mut read = rows.last().map(|row| row.seq);
        // Withdrawn already: never mentioned at all.
        let withdrawn: HashSet<u64> = rows.iter().filter_map(Row::clears).collect();
        // Whoever still used the window after a run ended has seen it end.
        let is_seen = |row: &Row| row.kind == "finished" && row.at <= here.used;
        rows.retain(|row| !withdrawn.contains(&row.seq) && !is_seen(row));
        let waiting = |row: &Row| row.kind != "cleared";
        let stop = rows.iter().position(waiting).filter(|_| here.is_there());
        self.waits = stop.is_some();
        if let Some(stop) = stop {
            read = Some(rows[stop].seq - 1);
            rows.truncate(stop);
        }
        if let Some(read) = read {
            self.read = i64::try_from(read).unwrap_or(i64::MAX);
        }
        rows.retain(|row| match row.clears() {
            None => self.open.insert(row.seq),
            Some(cleared) => self.open.remove(&cleared) || cleared <= self.held,
        });
        rows.into_iter().filter_map(Row::item).collect()
    }
}

/// Everything sent before the replay is over.
fn open(
    conn: &Connection,
    after: Option<u64>,
    here: AtComputer,
) -> Result<(Vec<AttentionItem>, Told), Error> {
    let head = i64::try_from(reads::latest_sequence(conn, None)?)
        .unwrap_or(i64::MAX)
        .max(newest(conn)?);
    let mut told = Told::default();
    let mut items = Vec::new();
    match after {
        // The requests still open, and nothing that already happened. They do not wait: without a
        // cursor the subscriber could not ask for them again.
        None => {
            let found = rows(
                conn,
                "AND a.kind IN ('approval', 'question') AND NOT EXISTS (SELECT 1 FROM attention c
               WHERE c.kind = 'cleared' AND c.ref_id = CAST(a.seq AS TEXT))",
                0,
                ATTENTION_KEEP_ROWS as usize,
            )?;
            items.extend(told.items(found, AtComputer::default()));
        }
        Some(after) => {
            told.held = after;
            let after = i64::try_from(after).unwrap_or(i64::MAX);
            let dropped = dropped_through(conn)?;
            if after < dropped {
                items.push(AttentionItem::Gap {
                    sequence: u64::try_from(dropped).unwrap_or(0),
                });
            }
            told.read = after;
            let found = rows(conn, "", after, ATTENTION_KEEP_ROWS as usize * 2)?;
            items.extend(told.items(found, here));
        }
    }
    if !told.waits {
        told.read = head;
    }
    items.push(AttentionItem::Synchronized {
        sequence: u64::try_from(told.read).unwrap_or(0),
    });
    Ok((items, told))
}

fn encode(items: &[AttentionItem]) -> Result<Vec<Json>, Stop> {
    items.iter().map(json).collect()
}

/// Where the user is, as far as this subscriber goes by it.
fn look(at_computer: &mut watch::Receiver<AtComputer>, input: &AttentionInput) -> AtComputer {
    let here = *at_computer.borrow_and_update();
    if input.while_away {
        here
    } else {
        AtComputer::default()
    }
}

/// Ends when it is time to look at the rows that wait again.
async fn moved(here: &mut watch::Receiver<AtComputer>) {
    let until = here.borrow().until;
    let left = async {
        match until {
            Some(until) => tokio::time::sleep_until(until).await,
            None => std::future::pending().await,
        }
    };
    tokio::select! {
        Ok(()) = here.changed() => {}
        () = left => {}
    }
}

pub(super) async fn subscribe<O: Outlet>(
    store: &Store,
    input: AttentionInput,
    mut at_computer: watch::Receiver<AtComputer>,
    out: &mut O,
) -> Result<(), Stop> {
    // Subscribed before reading, so that no row falls between.
    let mut commits = store.subscribe();
    let after = input.after_sequence;
    let here = look(&mut at_computer, &input);
    let (items, mut told) = store.read(move |conn| open(conn, after, here)).await?;
    out.send(&encode(&items)?).await?;
    // What withdraws a row that waits must be in the same batch.
    let batch = if input.while_away {
        ATTENTION_KEEP_ROWS as usize * 2
    } else {
        ATTENTION_QUEUE
    };
    loop {
        tokio::select! {
            commit = commits.recv() => match commit {
                Ok(commit) if !commit.attention => continue,
                // A lagging receiver only means that the table has more to tell.
                Ok(_) | Err(RecvError::Lagged(_)) => {}
                Err(RecvError::Closed) => return Ok(()),
            },
            () = moved(&mut at_computer), if told.waits => {}
        }
        loop {
            let from = told.read;
            let here = look(&mut at_computer, &input);
            let (items, kept, more) = store
                .read(move |conn| {
                    let found = rows(conn, "", from, batch)?;
                    let more = found.len() == batch;
                    let items = told.items(found, here);
                    let more = more && !told.waits;
                    Ok((items, told, more))
                })
                .await?;
            told = kept;
            if !items.is_empty() {
                out.send(&encode(&items)?).await?;
            }
            if !more {
                break;
            }
        }
    }
}
