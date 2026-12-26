//! What leaves the database: old events, which only serve resumes, and the content of deleted
//! threads.

use vanish_contracts::{DateTimeUtc, ThreadId};
use vanish_db::rusqlite::{Connection, params};

use super::{Store, Tx, rows};
use crate::model::Error;

/// The most one transaction deletes, so that it does not hold the writer long.
const BATCH: i64 = 10_000;
/// The same for steps, whose rows can be large.
pub const STEPS_AT_ONCE: usize = 200;

const DAY_MILLIS: i64 = 24 * 60 * 60 * 1000;
/// The steps of a chat go when nobody used it for so long.
const STEPS_KEEP_DAYS: i64 = 30;
/// An agent's own chat gave its answer to the chat that asked, so its steps go first.
const AGENT_STEPS_KEEP_DAYS: i64 = 2;

const DELETED_TITLE: &str = "Deleted thread";

/// Where the content of a deleted thread is. Each deletes a batch of `?2` rows of thread `?1`.
const CONTENT: [&str; 7] = [
    "DELETE FROM items WHERE row IN (SELECT row FROM items WHERE thread_id = ?1 LIMIT ?2)",
    "DELETE FROM positions WHERE thread_id = ?1 AND item_id IN
       (SELECT item_id FROM positions WHERE thread_id = ?1 LIMIT ?2)",
    "DELETE FROM messages WHERE row IN (SELECT row FROM messages WHERE thread_id = ?1 LIMIT ?2)",
    "DELETE FROM runs WHERE rowid IN (SELECT rowid FROM runs WHERE thread_id = ?1 LIMIT ?2)",
    "DELETE FROM subagents WHERE rowid IN
       (SELECT rowid FROM subagents WHERE thread_id = ?1 LIMIT ?2)",
    "DELETE FROM records WHERE rowid IN (SELECT rowid FROM records WHERE thread_id = ?1
       AND kind IN ('node', 'plan', 'request', 'handoff') LIMIT ?2)",
    // Only the newest event stays, for the stream's position, and the two that name the thread.
    "DELETE FROM events WHERE seq IN (SELECT seq FROM events WHERE thread_id = ?1
       AND type NOT IN ('thread.created', 'thread.deleted')
       AND NOT (type = 'run.updated' AND json_extract(body, '$.payload.status') = 'running')
       AND seq < (SELECT MAX(seq) FROM events WHERE thread_id = ?1) LIMIT ?2)",
];

/// The threads other threads read. A run fork shows its source's history without copying it,
/// through any chain of forks, and a pending merge-back still reads its source.
macro_rules! shown {
    () => {
        "WITH RECURSIVE shown (thread_id) AS (
    SELECT json_extract(body, '$.forkedFrom.threadId') FROM threads
    WHERE deleted_at IS NULL AND json_extract(body, '$.forkedFrom.type') = 'run'
    UNION
    SELECT t.source_thread_id FROM transfers AS t
    JOIN threads AS target ON target.id = t.target_thread_id
    WHERE t.type = 'merge_back' AND t.status = 'pending' AND target.deleted_at IS NULL
    UNION
    SELECT json_extract(fork.body, '$.forkedFrom.threadId')
    FROM shown JOIN threads AS fork ON fork.id = shown.thread_id
    WHERE json_extract(fork.body, '$.forkedFrom.type') = 'run')
  "
    };
}

/// Threads at rest whose steps nobody reads anymore: agents' own chats last used before `?1`,
/// others before `?2`. Restoring files looks through the steps of a side chat, so those stay.
macro_rules! idle_threads {
    ($which:literal) => {
        concat!(
            shown!(),
            "SELECT thread.id FROM threads AS thread WHERE ",
            $which,
            " AND thread.deleted_at IS NULL
    AND thread.updated_at <= CASE
      WHEN json_extract(thread.body, '$.lineage.relationshipToParent') = 'subagent'
        OR json_type(thread.body, '$.delegatedFrom') = 'object' THEN ?1 ELSE ?2 END
    AND json_extract(thread.body, '$.lineage.sideChat') IS NOT 1
    AND NOT EXISTS (SELECT 1 FROM shown WHERE thread_id = thread.id)
    AND NOT EXISTS (SELECT 1 FROM runs WHERE thread_id = thread.id
      AND status IN ('queued', 'preparing', 'starting', 'running', 'waiting'))
    -- A provider's own subagent works in turns without a run.
    AND NOT EXISTS (SELECT 1 FROM records WHERE thread_id = thread.id AND kind = 'node'
      AND status IN ('pending', 'starting', 'running', 'waiting', 'active') AND run_id IS NULL
      AND json_extract(body, '$.kind') = 'root_turn')"
        )
    };
}
const IDLE: &str = idle_threads!("true");
const STILL_IDLE: &str = idle_threads!("thread.id = ?3");

/// What the timeline folds away: tool calls and reasoning that ended without an error and show
/// nothing in place. Deleting a chat frees the recording that a stopped one names, so that stays.
const DELETE_STEPS: &str = "DELETE FROM items WHERE row IN (
    SELECT row FROM items WHERE thread_id = ?1
      AND type IN ('command_execution', 'reasoning', 'file_change', 'file_search', 'web_search',
        'dynamic_tool')
      AND status IN ('completed', 'interrupted', 'cancelled') AND inline_output = 0
      AND NOT (type = 'dynamic_tool'
        AND coalesce(json_extract(body, '$.toolName'), '') LIKE '%preview_recording_stop')
    LIMIT ?2)
  RETURNING node_id";

/// Last used before these times: agents' own chats, and others.
fn steps_kept_since(now: DateTimeUtc) -> (i64, i64) {
    let days = |days| now.epoch_millis() - days * DAY_MILLIS;
    (days(AGENT_STEPS_KEEP_DAYS), days(STEPS_KEEP_DAYS))
}

/// The threads whose old steps may go ([`Tx::prune_steps`]).
///
/// # Errors
///
/// The database refused.
pub fn threads_with_old_steps(conn: &Connection, now: DateTimeUtc) -> Result<Vec<ThreadId>, Error> {
    let ids = conn
        .prepare_cached(IDLE)?
        .query_map(steps_kept_since(now), |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(ids
        .into_iter()
        .filter_map(|id| ThreadId::new(id).ok())
        .collect())
}

/// Whether thread `?1` is deleted and nobody reads it anymore: no other thread, no earlier
/// effect, and no live parent that settles its delegated task from this child's runs.
const PURGEABLE: &str = concat!(
    shown!(),
    "SELECT EXISTS (SELECT 1 FROM threads WHERE id = ?1 AND deleted_at IS NOT NULL)
    AND NOT EXISTS (SELECT 1 FROM shown WHERE thread_id = ?1)
    AND NOT EXISTS (SELECT 1 FROM outbox WHERE thread_id = ?1
      AND status IN ('pending', 'running')
      AND type NOT IN ('thread-content.purge', 'thread-title.generate'))
    AND NOT EXISTS (SELECT 1 FROM subagents AS task
      JOIN threads AS parent ON parent.id = task.thread_id
      WHERE task.child_thread_id = ?1
        AND task.status IN ('idle', 'pending', 'running', 'waiting')
        AND parent.deleted_at IS NULL)"
);

/// The thread, and the sources whose history it shows: deleting a fork can release them.
const WITH_SOURCES: &str = "WITH RECURSIVE chain (thread_id) AS (
    VALUES (?1)
    UNION
    SELECT json_extract(thread.body, '$.forkedFrom.threadId')
    FROM chain JOIN threads AS thread ON thread.id = chain.thread_id
    WHERE json_extract(thread.body, '$.forkedFrom.type') = 'run')
  SELECT thread_id FROM chain WHERE thread_id IS NOT NULL";

impl Store {
    /// Removes the contents of a deleted thread and any deleted sources only it still showed.
    /// Keeps the deletion records. Each batch commits separately, so a purge can safely resume.
    ///
    /// Skips live threads and threads still in use. At startup the server uses
    /// [`unpurged_thread_ids`](crate::store::reads::unpurged_thread_ids) to retry deferred purges.
    /// Returns the number of rows removed.
    pub async fn purge_deleted_thread(&self, thread_id: &ThreadId) -> Result<usize, Error> {
        let start = thread_id.clone();
        let chain = self
            .read(move |conn| {
                let mut statement = conn.prepare_cached(WITH_SOURCES)?;
                let ids = statement
                    .query_map([start.as_str()], |row| row.get(0))?
                    .collect::<Result<Vec<String>, _>>()?;
                Ok(ids)
            })
            .await?;
        let mut total = 0;
        for id in chain {
            let id = ThreadId::new(id).map_err(|error| Error::StoredRecord {
                table: "thread",
                cause: error.to_string(),
            })?;
            loop {
                let batch = id.clone();
                let (removed, done) = self.transact(move |tx| tx.purge_batch(&batch)).await?;
                total += removed;
                if done {
                    break;
                }
            }
        }
        Ok(total)
    }
}

impl Tx<'_> {
    /// One batch of [`Store::purge_deleted_thread`]: the rows removed, and whether that was all.
    fn purge_batch(&mut self, thread_id: &ThreadId) -> Result<(usize, bool), Error> {
        let id = thread_id.as_str();
        // Each batch commits on its own, so each checks again: a later import can restore it.
        let purgeable: bool = self
            .conn
            .prepare_cached(PURGEABLE)?
            .query_row([id], |row| row.get(0))?;
        if !purgeable {
            return Ok((0, true));
        }
        for sql in rows::UNINDEX {
            rows::execute(self.conn, sql, [id])?;
        }
        let (mut total, mut left) = (0, BATCH);
        for sql in CONTENT {
            let removed = rows::execute(self.conn, sql, params![id, left])?;
            total += removed;
            left -= i64::try_from(removed).unwrap_or(left);
            if left <= 0 {
                return Ok((total, false));
            }
        }
        // The newest event holds only the position now, so any other becomes the deletion.
        rows::execute(
            self.conn,
            "UPDATE events SET type = 'thread.deleted', body = json_set(body,
               '$.type', 'thread.deleted',
               '$.payload', json((SELECT body FROM threads WHERE id = ?1)))
             WHERE seq = (SELECT MAX(seq) FROM events WHERE thread_id = ?1)
               AND type NOT IN ('thread.created', 'thread.deleted')
               AND NOT (type = 'run.updated' AND json_extract(body, '$.payload.status') = 'running')",
            [id],
        )?;
        rows::execute(
            self.conn,
            "UPDATE events SET body = json_set(body, '$.payload.title', ?2)
             WHERE thread_id = ?1 AND type IN ('thread.created', 'thread.deleted')",
            params![id, DELETED_TITLE],
        )?;
        // Settled requests can hold answers and titles. A failed one stays as the marker that
        // keeps the thread's worktree, so only its text goes.
        rows::execute(
            self.conn,
            "DELETE FROM outbox WHERE thread_id = ?1 AND status IN ('succeeded', 'cancelled')",
            [id],
        )?;
        rows::execute(
            self.conn,
            "UPDATE outbox SET last_error = NULL, body = CASE
               WHEN json_type(body, '$.title') = 'text' THEN json_set(body, '$.title', ?2)
               ELSE json_remove(body, '$.feedback', '$.answers') END
             WHERE thread_id = ?1 AND status = 'failed'",
            params![id, DELETED_TITLE],
        )?;
        rows::execute(
            self.conn,
            "DELETE FROM attention WHERE thread_id = ?1",
            [id],
        )?;
        rows::execute(
            self.conn,
            "UPDATE threads SET body = json_set(body, '$.title', ?2), origin_import = NULL
             WHERE id = ?1",
            params![id, DELETED_TITLE],
        )?;
        Ok((total, true))
    }

    /// Deletes tool calls and reasoning of a thread nobody used for long, at most
    /// [`STEPS_AT_ONCE`] a call. Messages, answers and failed steps stay. Returns how many went;
    /// none when the thread was used, forked or merged since it was found.
    pub fn prune_steps(&mut self, thread_id: &ThreadId, now: DateTimeUtc) -> Result<usize, Error> {
        let id = thread_id.as_str();
        let (agents, others) = steps_kept_since(now);
        let mut still_idle = self.conn.prepare_cached(STILL_IDLE)?;
        if !still_idle.exists(params![agents, others, id])? {
            return Ok(0);
        }
        let limit = i64::try_from(STEPS_AT_ONCE).unwrap_or(i64::MAX);
        let nodes = self
            .conn
            .prepare_cached(DELETE_STEPS)?
            .query_map(params![id, limit], |row| row.get::<_, Option<String>>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        for node in nodes.iter().flatten() {
            rows::execute(
                self.conn,
                "DELETE FROM records WHERE id = ?1 AND kind = 'node'
                   AND json_extract(body, '$.kind') IN ('tool_call', 'reasoning')",
                [node],
            )?;
        }
        if !nodes.is_empty() {
            crate::read::count_items_again(self.conn, thread_id)?;
        }
        Ok(nodes.len())
    }

    /// Deletes events older than `before`, at most 10,000 a call; each thread and project keeps
    /// its newest one, which says where it stands. Returns how many went.
    pub fn prune_events(&mut self, before: DateTimeUtc) -> Result<usize, Error> {
        let mut statement = self.conn.prepare_cached(
            "DELETE FROM events WHERE seq IN (
               SELECT old.seq FROM events AS old
               WHERE old.at < ?1 AND old.seq < CASE
                 WHEN old.thread_id IS NOT NULL THEN
                   (SELECT MAX(seq) FROM events WHERE thread_id = old.thread_id)
                 ELSE (SELECT MAX(seq) FROM events WHERE project_id = old.project_id)
               END
               ORDER BY old.seq LIMIT ?2)
             RETURNING seq",
        )?;
        let gone = statement
            .query_map(params![before.epoch_millis(), BATCH], |row| {
                row.get::<_, i64>(0)
            })?
            .collect::<Result<Vec<_>, _>>()?;
        // A resume behind the newest event that went cannot be answered from the log.
        if let Some(through) = gone.iter().max() {
            rows::execute(
                self.conn,
                "INSERT INTO meta (key, value) VALUES ('events_pruned_through', ?1)
                 ON CONFLICT (key) DO UPDATE SET value = max(value, excluded.value)",
                [through],
            )?;
        }
        Ok(gone.len())
    }
}
