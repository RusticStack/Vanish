//! The task table. A task is one JSON record; the columns beside it are only for finding it.

use serde::{Deserialize, Serialize};
use vanish_contracts as wire;
use vanish_db::Schema;
use vanish_db::rusqlite::{Connection, OptionalExtension as _, Transaction, params};

use super::TaskError;
use crate::hook::encode_component;
use crate::time;

pub const SCHEMA: Schema = Schema {
    owner: "scheduled-tasks",
    steps: &["
        CREATE TABLE scheduled_tasks (
            id TEXT PRIMARY KEY,
            created_at TEXT NOT NULL,
            record TEXT NOT NULL
        );
        CREATE TABLE scheduled_task_deliveries (
            id TEXT PRIMARY KEY,
            task_id TEXT NOT NULL,
            received_at TEXT NOT NULL,
            bucket INTEGER NOT NULL,
            record TEXT NOT NULL
        );
        CREATE INDEX scheduled_task_deliveries_task
            ON scheduled_task_deliveries (task_id, bucket, received_at);
        CREATE TABLE scheduled_task_queue (
            delivery_id TEXT PRIMARY KEY,
            task_id TEXT NOT NULL,
            task_created_at TEXT NOT NULL,
            coalesce_key TEXT,
            due_at INTEGER NOT NULL,
            state TEXT NOT NULL,
            prompt TEXT,
            request TEXT NOT NULL
        );
        CREATE INDEX scheduled_task_queue_task ON scheduled_task_queue (task_id, state, due_at);
        CREATE TABLE scheduled_task_webhook_replay_keys (
            task_id TEXT NOT NULL,
            replay_key TEXT NOT NULL,
            delivery_id TEXT NOT NULL,
            expires_at INTEGER NOT NULL,
            PRIMARY KEY (task_id, replay_key)
        );
    "],
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Record {
    pub task: wire::ScheduledTask,
    /// The secret part of the webhook URL.
    pub token: Option<String>,
    /// The sender's signing secret.
    pub secret: Option<String>,
    /// The thread and message of a turn whose end is still to be recorded.
    pub pending_outcome: Option<(wire::ThreadId, String)>,
    /// The delivery the last run was for.
    pub delivery_id: Option<String>,
    /// Which command key to look up if a timed or manual send loses its reply.
    /// Older rows have to try both keys.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub command: Option<RunKey>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct RunKey {
    pub millis: i64,
    pub scheduled: bool,
}

impl Record {
    pub fn present(self) -> wire::ScheduledTask {
        let mut task = self.task;
        task.webhook = match (&task.schedule, self.token) {
            (wire::ScheduledTaskSchedule::Webhook(_), Some(token)) => {
                Some(wire::ScheduledTaskWebhookEndpoint {
                    path: format!("/api/hooks/{}/{token}", encode_component(task.id.as_str())),
                    has_secret: self.secret.is_some(),
                })
            }
            _ => None,
        };
        task.last_run_queued = task.last_run_queued.filter(|queued| *queued);
        task.last_run_in_progress = self.pending_outcome.map(|_| true);
        task
    }
}

fn decode(text: &str) -> Result<Record, TaskError> {
    let mut record: Record = serde_json::from_str(text).map_err(|error| TaskError {
        message: format!("A stored schedule task cannot be read: {error}"),
        task_id: None,
    })?;
    // Older versions could reattach the thread of a launch that finished after an edit.
    if record.task.thread_mode == Some(wire::ScheduledTaskThreadMode::NewThread) {
        record.task.thread_id = None;
    }
    Ok(record)
}

pub fn load(c: &Connection, id: &str) -> Result<Option<Record>, TaskError> {
    let text: Option<String> = c
        .prepare_cached("SELECT record FROM scheduled_tasks WHERE id = ?1")?
        .query_row([id], |row| row.get(0))
        .optional()?;
    text.as_deref().map(decode).transpose()
}

/// Newest first. A record that cannot be read is left out, so one bad row hides only itself.
pub fn all(c: &Connection) -> Result<Vec<Record>, TaskError> {
    let mut statement =
        c.prepare_cached("SELECT record FROM scheduled_tasks ORDER BY created_at DESC, id ASC")?;
    let rows = statement.query_map([], |row| row.get::<_, String>(0))?;
    let mut records = Vec::new();
    for text in rows {
        match decode(&text?) {
            Ok(record) => records.push(record),
            Err(error) => tracing::warn!(%error, "skipping a schedule task"),
        }
    }
    Ok(records)
}

/// Only current starts and due tasks need their full record. Deadlines are written
/// with `time::iso`, so SQLite can pick the next one without loading future prompts.
pub fn due(
    c: &Connection,
    now: jiff::Timestamp,
) -> Result<(Vec<Record>, Option<jiff::Timestamp>), TaskError> {
    let mut statement = c.prepare_cached(
        "WITH times AS (
             SELECT id, CASE WHEN record ->> '$.task.lastRunStatus' = 'running' THEN ''
                        WHEN record ->> '$.task.enabled' THEN record ->> '$.task.nextRunAt' END AS at
             FROM scheduled_tasks WHERE json_valid(record)
         )
         SELECT record, NULL, created_at, id FROM times JOIN scheduled_tasks USING (id)
         WHERE at <= ?1
         UNION ALL
         SELECT NULL, MIN(at), NULL, NULL FROM times WHERE at > ?1
         ORDER BY created_at DESC, id ASC",
    )?;
    let mut rows = statement.query([time::iso(now)])?;
    let mut records = Vec::new();
    let mut next = None;
    while let Some(row) = rows.next()? {
        if let Some(text) = row.get::<_, Option<String>>(0)? {
            match decode(&text) {
                Ok(record) => records.push(record),
                Err(error) => tracing::warn!(%error, "skipping a schedule task"),
            }
        } else {
            let value = row.get::<_, Option<String>>(1)?;
            next = value.as_deref().and_then(time::parse);
            if value.is_some() && next.is_none() {
                // A damaged deadline cannot hide the next valid one.
                return Ok((all(c)?, None));
            }
        }
    }
    Ok((records, next))
}

pub fn save(tx: &Transaction<'_>, record: &Record) -> Result<(), TaskError> {
    let text = serde_json::to_string(record).map_err(|error| TaskError {
        message: format!("Could not save schedule task: {error}"),
        task_id: None,
    })?;
    tx.prepare_cached(
        "INSERT INTO scheduled_tasks (id, created_at, record) VALUES (?1, ?2, ?3)
         ON CONFLICT (id) DO UPDATE SET record = excluded.record",
    )?
    .execute(params![
        record.task.id.as_str(),
        record.task.created_at,
        text
    ])?;
    Ok(())
}

pub fn delete(tx: &Transaction<'_>, id: &str) -> Result<(), TaskError> {
    for sql in [
        "DELETE FROM scheduled_tasks WHERE id = ?1",
        "DELETE FROM scheduled_task_deliveries WHERE task_id = ?1",
        "DELETE FROM scheduled_task_queue WHERE task_id = ?1",
        "DELETE FROM scheduled_task_webhook_replay_keys WHERE task_id = ?1",
    ] {
        tx.prepare_cached(sql)?.execute([id])?;
    }
    Ok(())
}
