//! `orchestration.subscribeAttention` (DESIGN.md): what a client in the background is told, and
//! nothing else.

use std::collections::{HashMap, HashSet};

use tokio::sync::broadcast::error::RecvError;
use unicode_segmentation::UnicodeSegmentation as _;
use vanish_contracts::{
    DateTimeUtc, OrchestrationV2PendingBackgroundTask as BackgroundTask, OrchestrationV2Run as Run,
    OrchestrationV2RuntimeRequest as RuntimeRequest, OrchestrationV2ThreadShell as ThreadShell,
    OrchestrationV2TurnItem as TurnItem, ThreadId,
};
use vanish_db::rusqlite::{Connection, OptionalExtension as _, params};
use vanish_rpc::Json;

use super::feed::{Outlet, Stop, json};
use crate::decide::background::{holds_completion_tasks, task_id};
use crate::model::{
    ATTENTION_KEEP_DAYS, ATTENTION_KEEP_ROWS, ATTENTION_QUEUE, ATTENTION_TEXT_LIMIT,
    AttentionInput, AttentionItem, AttentionKind, DomainEvent, Error, EventExt as _, StoredEvent,
};
use crate::read::thread_shell;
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
    /// Withdraw everything said about a thread up to a time.
    Opened { thread_id: ThreadId, at: i64 },
    /// Withdraw everything said about a thread.
    Gone { thread_id: ThreadId },
}

fn is_subagent(conn: &Connection, thread_id: &ThreadId) -> Result<bool, Error> {
    Ok(reads::thread(conn, thread_id)?.is_some_and(|thread| {
        thread
            .lineage
            .relationship_to_parent
            .as_ref()
            .is_some_and(|relation| relation.as_str() == "subagent")
    }))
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
            let is_limit = item.failure.class.as_str() == "usage_limit";
            let kind = if is_limit { AttentionKind::Limited } else { AttentionKind::Failed };
            (kind, item.failure.message)
        }
        _ => (AttentionKind::Failed, "The run failed.".to_owned()),
    })
}

/// Whether the end of a run is worth a word: the chat is at rest with it, nobody put the chat
/// away, and the run had something to say.
fn is_news(shell: &ThreadShell, run: &Run, now: i64) -> bool {
    let tasks = &shell.pending_background_tasks;
    let is_snoozed = shell
        .snoozed_until
        .flatten()
        .is_some_and(|until| until.epoch_millis() > now);
    // A monitor wakes the agent once per line; the word is said when it ends.
    let still_watching = shell.latest_run_background_wake == Some(true)
        && tasks.iter().any(|task| {
            matches!(task, BackgroundTask::Monitor(_))
                && !task_id(task).starts_with("pull-request-watch:")
        });
    // The next message is on its way already, or this one was the server's own.
    let is_last = shell.active_run_id.is_none() && shell.latest_run_id.as_ref() == Some(&run.id);
    is_last
        && !is_snoozed
        && !still_watching
        && shell.latest_run_quiet != Some(true)
        && shell.latest_run_stop_requested != Some(true)
        // Background agents still work for it and wake it when they are done.
        && !holds_completion_tasks(tasks)
}

fn run_note(conn: &Connection, run: &Run, now: i64) -> Result<Option<Note>, Error> {
    let finished = match run.status.as_str() {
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
    let shell = thread_shell(conn, &run.thread_id)?.filter(|shell| shell.archived_at.is_none());
    let Some(shell) = shell else {
        return Ok(None);
    };
    if finished && !is_news(&shell, run, now) {
        return Ok(None);
    }
    let (kind, text) = if finished {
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
    let text = match item {
        Some(TurnItem::ApprovalRequest(item)) => item.prompt.or(item.reason),
        Some(TurnItem::UserInputRequest(item)) => {
            item.questions.first().map(|first| first.question.clone())
        }
        _ => None,
    };
    let fallback = if kind == AttentionKind::Question {
        "A question is waiting."
    } else {
        "An approval is waiting."
    };
    Ok(Some(Note::Say {
        kind,
        thread_id: thread_id.clone(),
        ref_id,
        text: text.unwrap_or_else(|| fallback.to_owned()),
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
        TurnItem::LinkRequest(item) => {
            (&item.thread_id, &item.id, &item.status, item.reason.clone())
        }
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
            "thread.deleted" => Some(Note::Gone {
                thread_id: thread_id.clone(),
            }),
            _ => None,
        },
        _ => None,
    })
}

struct Writer<'a> {
    conn: &'a Connection,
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
                "INSERT OR IGNORE INTO attention (seq, thread_id, kind, ref_id, title, text, at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            )?
            .execute(params![
                seq,
                thread_id,
                kind_text(kind),
                ref_id,
                title,
                text,
                self.now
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
                "a.thread_id = ?1 AND a.at <= ?2",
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

struct Row {
    seq: u64,
    thread_id: String,
    kind: String,
    ref_id: String,
    title: String,
    text: String,
}

impl Row {
    fn item(self) -> Option<AttentionItem> {
        let attention = kind_of(&self.kind)?;
        Some(AttentionItem::Attention {
            sequence: self.seq,
            thread_id: ThreadId::new(self.thread_id).ok()?,
            title: self.title,
            attention,
            text: self.text,
            origin: None,
            clears: (attention == AttentionKind::Cleared)
                .then(|| self.ref_id.parse().ok())
                .flatten(),
        })
    }
}

fn rows(conn: &Connection, filter: &str, after: i64, limit: usize) -> Result<Vec<Row>, Error> {
    let sql = format!(
        "SELECT a.seq, a.thread_id, a.kind, a.ref_id, a.title, a.text FROM attention a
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
}

impl Told {
    fn items(&mut self, rows: Vec<Row>) -> Vec<AttentionItem> {
        let mut items: Vec<AttentionItem> = Vec::new();
        // Withdrawn in the same batch: never mentioned at all.
        let mut unsaid: HashMap<u64, usize> = HashMap::new();
        let mut gone = HashSet::new();
        for row in rows {
            self.read = i64::try_from(row.seq).unwrap_or(i64::MAX);
            let Some(item) = row.item() else { continue };
            let AttentionItem::Attention {
                sequence, clears, ..
            } = &item
            else {
                continue;
            };
            let sequence = *sequence;
            match *clears {
                None => {
                    unsaid.insert(sequence, items.len());
                    self.open.insert(sequence);
                    items.push(item);
                }
                Some(cleared) => {
                    if let Some(at) = unsaid.remove(&cleared) {
                        self.open.remove(&cleared);
                        gone.insert(at);
                    } else if self.open.remove(&cleared) || cleared <= self.held {
                        items.push(item);
                    }
                }
            }
        }
        items
            .into_iter()
            .enumerate()
            .filter(|(at, _)| !gone.contains(at))
            .map(|(_, item)| item)
            .collect()
    }
}

/// Everything sent before the replay is over.
fn open(conn: &Connection, after: Option<u64>) -> Result<(Vec<AttentionItem>, Told), Error> {
    let head = i64::try_from(reads::latest_sequence(conn, None)?)
        .unwrap_or(i64::MAX)
        .max(newest(conn)?);
    let mut told = Told::default();
    let mut items = Vec::new();
    let found = match after {
        // The requests still open, and nothing that already happened.
        None => rows(
            conn,
            "AND a.kind IN ('approval', 'question') AND NOT EXISTS (SELECT 1 FROM attention c
               WHERE c.kind = 'cleared' AND c.ref_id = CAST(a.seq AS TEXT))",
            0,
            ATTENTION_KEEP_ROWS as usize,
        )?,
        Some(after) => {
            told.held = after;
            let after = i64::try_from(after).unwrap_or(i64::MAX);
            let dropped = dropped_through(conn)?;
            if after < dropped {
                items.push(AttentionItem::Gap {
                    sequence: u64::try_from(dropped).unwrap_or(0),
                });
            }
            rows(conn, "", after, ATTENTION_KEEP_ROWS as usize * 2)?
        }
    };
    items.extend(told.items(found));
    told.read = head;
    items.push(AttentionItem::Synchronized {
        sequence: u64::try_from(head).unwrap_or(0),
    });
    Ok((items, told))
}

fn encode(items: &[AttentionItem]) -> Result<Vec<Json>, Stop> {
    items.iter().map(json).collect()
}

pub(super) async fn subscribe<O: Outlet>(
    store: &Store,
    input: AttentionInput,
    out: &mut O,
) -> Result<(), Stop> {
    // Subscribed before reading, so that no row falls between.
    let mut commits = store.subscribe();
    let after = input.after_sequence;
    let (items, mut told) = store.read(move |conn| open(conn, after)).await?;
    out.send(&encode(&items)?).await?;
    loop {
        match commits.recv().await {
            Ok(commit) if !commit.attention => continue,
            // A lagging receiver only means that the table has more to tell.
            Ok(_) | Err(RecvError::Lagged(_)) => {}
            Err(RecvError::Closed) => return Ok(()),
        }
        loop {
            let from = told.read;
            let (items, kept, more) = store
                .read(move |conn| {
                    let found = rows(conn, "", from, ATTENTION_QUEUE)?;
                    let more = found.len() == ATTENTION_QUEUE;
                    Ok((told.items(found), told, more))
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
