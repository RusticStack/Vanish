//! What leaves the database: old events, which only serve resumes, and the content of deleted
//! threads (`ProjectionMaintenance`).

use vanish_contracts::{DateTimeUtc, ThreadId};
use vanish_db::rusqlite::params;

use super::{Store, Tx, rows};
use crate::model::Error;

/// The most one transaction deletes, so that it does not hold the writer long.
const BATCH: i64 = 10_000;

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

/// Whether thread `?1` is deleted and nobody reads it anymore. A run fork shows its source's
/// history without copying it, through any chain of forks, and a pending merge-back still reads
/// its source; earlier effects read the thread too, and a live parent settles its delegated task
/// from this child's runs.
const PURGEABLE: &str = "WITH RECURSIVE shown (thread_id) AS (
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
  SELECT EXISTS (SELECT 1 FROM threads WHERE id = ?1 AND deleted_at IS NOT NULL)
    AND NOT EXISTS (SELECT 1 FROM shown WHERE thread_id = ?1)
    AND NOT EXISTS (SELECT 1 FROM outbox WHERE thread_id = ?1
      AND status IN ('pending', 'running')
      AND type NOT IN ('thread-content.purge', 'thread-title.generate'))
    AND NOT EXISTS (SELECT 1 FROM subagents AS task
      JOIN threads AS parent ON parent.id = task.thread_id
      WHERE task.child_thread_id = ?1
        AND task.status IN ('idle', 'pending', 'running', 'waiting')
        AND parent.deleted_at IS NULL)";

/// The thread, and the sources whose history it shows: deleting a fork can release them.
const WITH_SOURCES: &str = "WITH RECURSIVE chain (thread_id) AS (
    VALUES (?1)
    UNION
    SELECT json_extract(thread.body, '$.forkedFrom.threadId')
    FROM chain JOIN threads AS thread ON thread.id = chain.thread_id
    WHERE json_extract(thread.body, '$.forkedFrom.type') = 'run')
  SELECT thread_id FROM chain WHERE thread_id IS NOT NULL";

impl Store {
    /// Removes what a deleted thread said, keeping what says that it was deleted, and does the
    /// same for deleted sources only it still showed. Works in batches that commit one by one;
    /// safe to run again. Nothing happens to a thread that is not deleted or that something
    /// still reads ([`reads::unpurged_thread_ids`] finds those later). Returns how many rows
    /// went.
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
