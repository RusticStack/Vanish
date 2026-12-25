//! The outbox's writes. Its reads are in [`super::reads`].

use vanish_contracts::{CommandId, DateTimeUtc, ThreadId};
use vanish_db::rusqlite::{Connection, Row, ToSql, params, params_from_iter};

use super::{Tx, rows};
use crate::model::{
    ClaimOptions, DelegateFilter, Effect, EffectCancellation, EffectLane, EffectStatus, EffectType,
    Error, PendingEffect,
};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Reconciled {
    pub requeued: usize,
    pub cancelled: usize,
}

/// Settled rows are kept this long.
const SETTLED_KEEP_MILLIS: i64 = 7 * 24 * 60 * 60 * 1000;
const PRUNE_BATCH: i64 = 500;

pub(super) const COLUMNS: &str = "id, command_id, thread_id, type, status, attempts, available_at,
   created_at, updated_at, completed_at, last_error, body";

pub(super) const fn lane_name(lane: EffectLane) -> &'static str {
    match lane {
        EffectLane::Control => "control",
        EffectLane::Turns => "turns",
        EffectLane::Titles => "titles",
        EffectLane::Housekeeping => "housekeeping",
    }
}

const fn status_name(status: EffectStatus) -> &'static str {
    match status {
        EffectStatus::Pending => "pending",
        EffectStatus::Running => "running",
        EffectStatus::Succeeded => "succeeded",
        EffectStatus::Failed => "failed",
        EffectStatus::Cancelled => "cancelled",
    }
}

fn status_named(name: &str) -> Result<EffectStatus, Error> {
    Ok(match name {
        "pending" => EffectStatus::Pending,
        "running" => EffectStatus::Running,
        "succeeded" => EffectStatus::Succeeded,
        "failed" => EffectStatus::Failed,
        "cancelled" => EffectStatus::Cancelled,
        other => {
            return Err(Error::StoredRecord {
                table: "outbox",
                cause: format!("unknown status {other}"),
            });
        }
    })
}

fn invalid(table: &'static str, error: impl std::fmt::Display) -> Error {
    Error::StoredRecord {
        table,
        cause: error.to_string(),
    }
}

/// One row selected as [`COLUMNS`].
pub(super) fn effect_from_row(row: &Row<'_>) -> Result<Effect, Error> {
    Ok(Effect {
        id: row.get(0)?,
        command_id: CommandId::new(row.get::<_, String>(1)?).map_err(|e| invalid("outbox", e))?,
        thread_id: ThreadId::new(row.get::<_, String>(2)?).map_err(|e| invalid("outbox", e))?,
        request: rows::decode("outbox", &row.get::<_, String>(11)?)?,
        status: status_named(&row.get::<_, String>(4)?)?,
        attempt_count: row.get(5)?,
        available_at: rows::time(row.get(6)?)?,
        created_at: rows::time(row.get(7)?)?,
        updated_at: rows::time(row.get(8)?)?,
        completed_at: row.get::<_, Option<i64>>(9)?.map(rows::time).transpose()?,
        last_error: row.get(10)?,
    })
}

/// Writes a row as it is: recorded state.
pub(super) fn insert(conn: &Connection, effect: &Effect) -> Result<(), Error> {
    let kind = effect.request.effect_type();
    rows::execute(
        conn,
        "INSERT OR REPLACE INTO outbox (id, command_id, thread_id, type, lane, status, attempts,
           available_at, created_at, updated_at, completed_at, last_error, body)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
        params![
            effect.id,
            effect.command_id.as_str(),
            effect.thread_id.as_str(),
            kind.as_str(),
            lane_name(kind.lane()),
            status_name(effect.status),
            effect.attempt_count,
            effect.available_at.epoch_millis(),
            effect.created_at.epoch_millis(),
            effect.updated_at.epoch_millis(),
            effect.completed_at.map(DateTimeUtc::epoch_millis),
            effect.last_error,
            rows::encode("outbox", &effect.request)?,
        ],
    )?;
    Ok(())
}

/// The pending rows a worker with these options may take, as `FROM ... WHERE ...` with the
/// values to bind. A row waits behind the thread's running effect and behind earlier pending
/// ones, so that retry backoff cannot let a turn race a pending rollback.
fn claimable(options: &ClaimOptions, now: Option<DateTimeUtc>) -> (String, Vec<Box<dyn ToSql>>) {
    let mut values: Vec<Box<dyn ToSql>> = Vec::new();
    let mut sql = String::from("FROM outbox AS candidate WHERE candidate.status = 'pending'");
    if let Some(lane) = options.lane {
        values.push(Box::new(lane_name(lane)));
        sql.push_str(&format!(" AND candidate.lane = ?{}", values.len()));
    }
    if let Some(now) = now {
        values.push(Box::new(now.epoch_millis()));
        sql.push_str(&format!(" AND candidate.available_at <= ?{}", values.len()));
    }
    let earlier = if options.exclude_restart_continuations {
        sql.push_str(" AND candidate.type <> 'provider-runtime.continue'");
        " AND active.type <> 'provider-runtime.continue'"
    } else {
        ""
    };
    // Title generation runs beside the thread's other work. A conversation-only rewind need not
    // wait for a capture, and Stop need not wait for a steer the provider is holding.
    sql.push_str(&format!(
        " AND NOT EXISTS (SELECT 1 FROM outbox AS active
           WHERE active.thread_id = candidate.thread_id
             AND active.status IN ('pending', 'running')
             AND (active.status = 'running' OR (active.rowid < candidate.rowid{earlier}))
             AND (active.type = 'thread-title.generate') = (candidate.type = 'thread-title.generate')
             AND NOT (candidate.type = 'provider-thread.rollback'
               AND COALESCE(json_extract(candidate.body, '$.restoreFiles'), 1) = 0
               AND active.type = 'checkpoint.capture')
             AND NOT (candidate.type = 'provider-turn.interrupt'
               AND active.type = 'provider-turn.steer'))"
    ));
    if let Some(filter) = &options.delegate_filter {
        let blocked = match filter {
            DelegateFilter::Foreground => "1".to_owned(),
            DelegateFilter::Blocked(blocked) => {
                values.push(Box::new(
                    serde_json::Value::from(
                        blocked
                            .iter()
                            .map(|(instance, model)| serde_json::json!([instance, model]))
                            .collect::<Vec<_>>(),
                    )
                    .to_string(),
                ));
                let list = values.len();
                format!(
                    "(EXISTS (SELECT 1 FROM json_each(?{list}) AS block
                        WHERE block.value ->> 0 = json_extract(r.body, '$.providerInstanceId')
                          AND (block.value ->> 1 IS NULL
                            OR block.value ->> 1 = json_extract(r.body, '$.modelSelection.model')))
                      OR (json_extract(r.body, '$.providerInstanceId'),
                          json_extract(r.body, '$.modelSelection.model')) IN (
                        SELECT json_extract(busy.body, '$.providerInstanceId'),
                               json_extract(busy.body, '$.modelSelection.model')
                        FROM outbox AS running
                        JOIN runs AS busy ON busy.id = json_extract(running.body, '$.runId')
                        WHERE running.status IN ('pending', 'running')
                          AND running.status = 'running'
                          AND running.type IN ('provider-turn.start', 'provider-turn.restart')
                          AND busy.status = 'starting'))"
                )
            }
        };
        sql.push_str(&format!(
            " AND NOT (candidate.type IN ('provider-turn.start', 'provider-turn.restart')
               AND EXISTS (SELECT 1 FROM runs AS r
                 JOIN threads AS t ON t.id = r.thread_id
                 JOIN messages AS m ON m.id = json_extract(r.body, '$.userMessageId')
                 WHERE r.id = json_extract(candidate.body, '$.runId')
                   AND {blocked}
                   AND json_extract(m.body, '$.createdBy') = 'agent'
                   AND (json_extract(t.body, '$.lineage.relationshipToParent') = 'subagent'
                     OR json_extract(t.body, '$.delegatedFrom') IS NOT NULL)))"
        ));
    }
    (sql, values)
}

const OLDEST: &str = "ORDER BY candidate.available_at, candidate.created_at, candidate.id LIMIT 1";

/// Cleanup of a thread whose content still waits to be purged gives way to other housekeeping.
const DELETED_THREAD_CLEANUP: &str = "(candidate.type IN ('scheduled-tasks.cleanup',
    'terminal.cleanup', 'preview.cleanup', 'attachment.cleanup', 'thread-content.purge')
  AND EXISTS (SELECT 1 FROM outbox AS purge
    WHERE purge.thread_id = candidate.thread_id AND purge.status IN ('pending', 'running')
      AND purge.type = 'thread-content.purge'))";

/// The row the next claim takes.
pub(super) fn next_row(
    conn: &Connection,
    options: &ClaimOptions,
    now: DateTimeUtc,
) -> Result<Option<i64>, Error> {
    let (eligible, values) = claimable(options, Some(now));
    let first = |sql: String| -> Result<Option<(i64, bool)>, Error> {
        let mut statement = conn.prepare_cached(&sql)?;
        let mut found = statement.query(params_from_iter(values.iter()))?;
        match found.next()? {
            Some(row) => Ok(Some((row.get(0)?, row.get(1)?))),
            None => Ok(None),
        }
    };
    let may_hold_cleanup = matches!(options.lane, None | Some(EffectLane::Housekeeping));
    let cleanup = if may_hold_cleanup {
        DELETED_THREAD_CLEANUP
    } else {
        "0"
    };
    let Some((oldest, is_cleanup)) = first(format!(
        "SELECT candidate.rowid, {cleanup} {eligible} {OLDEST}"
    ))?
    else {
        return Ok(None);
    };
    if !is_cleanup {
        return Ok(Some(oldest));
    }
    // Only now look past the first: ordering by this would scan the backlog on every claim.
    let other = first(format!(
        "SELECT candidate.rowid, 0 {eligible} AND NOT {DELETED_THREAD_CLEANUP} {OLDEST}"
    ))?;
    Ok(Some(other.map_or(oldest, |(row, _)| row)))
}

/// When the first effect these options could take becomes available.
pub(super) fn next_available_at(
    conn: &Connection,
    options: &ClaimOptions,
) -> Result<Option<DateTimeUtc>, Error> {
    let (eligible, values) = claimable(options, None);
    let sql = format!("SELECT candidate.available_at {eligible} {OLDEST}");
    let mut statement = conn.prepare_cached(&sql)?;
    let mut found = statement.query(params_from_iter(values.iter()))?;
    match found.next()? {
        Some(row) => rows::time(row.get(0)?).map(Some),
        None => Ok(None),
    }
}

impl Tx<'_> {
    /// Inserts pending rows; an id that exists is left alone.
    pub fn enqueue(&mut self, effects: &[PendingEffect], now: DateTimeUtc) -> Result<(), Error> {
        for effect in effects {
            let kind = effect.request.effect_type();
            let inserted = rows::execute(
                self.conn,
                "INSERT INTO outbox (id, command_id, thread_id, type, lane, status, attempts,
                   available_at, created_at, updated_at, body)
                 VALUES (?1, ?2, ?3, ?4, ?5, 'pending', 0, ?6, ?7, ?7, ?8)
                 ON CONFLICT (id) DO NOTHING",
                params![
                    effect.id,
                    effect.command_id.as_str(),
                    effect.thread_id.as_str(),
                    kind.as_str(),
                    lane_name(kind.lane()),
                    effect.available_at.unwrap_or(now).epoch_millis(),
                    now.epoch_millis(),
                    rows::encode("outbox", &effect.request)?,
                ],
            )?;
            if inserted > 0 {
                self.wake(kind.lane());
            }
        }
        Ok(())
    }

    /// Marks the oldest claimable effect running and returns it. A row whose request this
    /// build cannot read is failed with `This server build cannot decode the <type> effect.`
    pub fn claim_next(
        &mut self,
        options: &ClaimOptions,
        now: DateTimeUtc,
    ) -> Result<Option<Effect>, Error> {
        loop {
            let Some(rowid) = next_row(self.conn, options, now)? else {
                return Ok(None);
            };
            rows::execute(
                self.conn,
                "UPDATE outbox SET status = 'running', attempts = attempts + 1, updated_at = ?2,
                   last_error = NULL WHERE rowid = ?1",
                params![rowid, now.epoch_millis()],
            )?;
            let (id, kind, effect) = {
                let mut statement = self
                    .conn
                    .prepare_cached(&format!("SELECT {COLUMNS} FROM outbox WHERE rowid = ?1"))?;
                let mut found = statement.query([rowid])?;
                let Some(row) = found.next()? else {
                    return Ok(None);
                };
                let id: String = row.get(0)?;
                let kind: String = row.get(3)?;
                (id, kind, effect_from_row(row))
            };
            match effect {
                Ok(effect) => return Ok(Some(effect)),
                // Left running it would hold back every later effect of its thread.
                Err(error) => {
                    tracing::warn!(effect_id = %id, %error, "Failing an effect this build cannot decode");
                    let message = format!("This server build cannot decode the {kind} effect.");
                    self.fail(&id, &message, now)?;
                }
            }
        }
    }

    /// False when the effect is not running.
    pub fn succeed(&mut self, effect_id: &str, now: DateTimeUtc) -> Result<bool, Error> {
        self.settle(
            "UPDATE outbox SET status = 'succeeded', completed_at = ?2, updated_at = ?2,
               last_error = NULL WHERE id = ?1 AND status = 'running' RETURNING lane",
            params![effect_id, now.epoch_millis()],
            effect_id,
        )
    }

    /// Back to pending, available at `available_at`. False when the effect is not running.
    pub fn retry(
        &mut self,
        effect_id: &str,
        error: &str,
        available_at: DateTimeUtc,
        now: DateTimeUtc,
    ) -> Result<bool, Error> {
        let lane = rows::text(
            self.conn,
            "UPDATE outbox SET status = 'pending', available_at = ?2, updated_at = ?3,
               last_error = ?4 WHERE id = ?1 AND status = 'running' RETURNING lane",
            params![
                effect_id,
                available_at.epoch_millis(),
                now.epoch_millis(),
                error
            ],
        )?;
        Ok(match lane {
            Some(lane) => {
                self.wake_named(&lane);
                true
            }
            None => false,
        })
    }

    /// False when the effect is not running.
    pub fn fail(&mut self, effect_id: &str, error: &str, now: DateTimeUtc) -> Result<bool, Error> {
        self.settle(
            "UPDATE outbox SET status = 'failed', completed_at = ?2, updated_at = ?2,
               last_error = ?3 WHERE id = ?1 AND status = 'running' RETURNING lane",
            params![effect_id, now.epoch_millis(), error],
            effect_id,
        )
    }

    fn settle(&mut self, sql: &str, values: &[&dyn ToSql], effect_id: &str) -> Result<bool, Error> {
        let settled = rows::text(self.conn, sql, values)?.is_some();
        if settled {
            // The thread's next effect is claimable now, in any lane.
            self.wake_all();
            self.settled([effect_id.to_owned()]);
        }
        Ok(settled)
    }

    /// Returns the ids cancelled.
    pub fn cancel_unsettled(
        &mut self,
        thread_id: &ThreadId,
        cancellation: &EffectCancellation,
        now: DateTimeUtc,
    ) -> Result<Vec<String>, Error> {
        let threads = cancellation
            .thread_ids
            .as_deref()
            .unwrap_or(std::slice::from_ref(thread_id));
        let mut cancelled = Vec::new();
        let mut statement = self.conn.prepare_cached(
            "UPDATE outbox SET status = 'cancelled', completed_at = ?3, updated_at = ?3,
               last_error = ?4
             WHERE thread_id = ?1 AND status IN ('pending', 'running')
               AND type IN (SELECT value FROM json_each(?2))
             RETURNING id",
        )?;
        let types = serde_json::Value::from(
            cancellation
                .effect_types
                .iter()
                .map(|kind| kind.as_str())
                .collect::<Vec<_>>(),
        )
        .to_string();
        for thread in threads {
            let mut found = statement.query(params![
                thread.as_str(),
                types,
                now.epoch_millis(),
                cancellation.reason
            ])?;
            while let Some(row) = found.next()? {
                cancelled.push(row.get::<_, String>(0)?);
            }
        }
        drop(statement);
        if !cancelled.is_empty() {
            self.wake_all();
            self.settled(cancelled.iter().cloned());
        }
        Ok(cancelled)
    }

    /// Marks a running effect that waits to send again, so that a restart does not count its
    /// attempt.
    pub fn set_resend_waiting(
        &mut self,
        effect_id: &str,
        waiting: bool,
        now: DateTimeUtc,
    ) -> Result<(), Error> {
        let (from, to) = if waiting { (1, 0) } else { (0, 1) };
        rows::execute(
            self.conn,
            "UPDATE outbox SET attempts = ?3, updated_at = ?4
             WHERE id = ?1 AND status = 'running' AND attempts = ?2",
            params![effect_id, from, to, now.epoch_millis()],
        )?;
        Ok(())
    }

    /// At start: running replay-safe effects run again, process-bound ones are cancelled.
    pub fn reconcile_after_process_loss(&mut self, now: DateTimeUtc) -> Result<Reconciled, Error> {
        let bound = serde_json::Value::from(
            EffectType::ALL
                .iter()
                .filter(|kind| kind.is_process_bound())
                .map(|kind| kind.as_str())
                .collect::<Vec<_>>(),
        )
        .to_string();
        let mut cancelled = Vec::new();
        {
            let mut statement = self.conn.prepare_cached(
                "UPDATE outbox SET status = 'cancelled', completed_at = ?2, updated_at = ?2,
                   last_error = 'Cancelled because the server process ended before the effect completed.'
                 WHERE status IN ('pending', 'running') AND type IN (SELECT value FROM json_each(?1))
                 RETURNING id",
            )?;
            let mut found = statement.query(params![bound, now.epoch_millis()])?;
            while let Some(row) = found.next()? {
                cancelled.push(row.get::<_, String>(0)?);
            }
        }
        let requeued = rows::execute(
            self.conn,
            "UPDATE outbox SET status = 'pending', available_at = ?1, updated_at = ?1,
               last_error = 'Requeued after the previous server process ended.'
             WHERE status IN ('pending', 'running') AND status = 'running'",
            [now.epoch_millis()],
        )?;
        let reconciled = Reconciled {
            requeued,
            cancelled: cancelled.len(),
        };
        if reconciled != Reconciled::default() {
            self.wake_all();
            self.settled(cancelled);
        }
        Ok(reconciled)
    }

    /// Deletes settled rows older than a week, 500 at most. Returns how many.
    pub fn prune_settled(&mut self, now: DateTimeUtc) -> Result<usize, Error> {
        // A continuation row stays while the run that continues from it is live: the row is what
        // says that run was already resumed.
        rows::execute(
            self.conn,
            "DELETE FROM outbox WHERE rowid IN (
               SELECT settled.rowid FROM outbox AS settled
               WHERE settled.status IN ('succeeded', 'cancelled') AND settled.completed_at < ?1
                 AND NOT (settled.type = 'provider-runtime.continue' AND EXISTS (
                   SELECT 1 FROM runs AS run
                   WHERE run.thread_id = settled.thread_id
                     AND run.status IN ('queued', 'preparing', 'starting', 'running', 'waiting')
                     AND json_extract(run.body, '$.restartContinuationOfRunId')
                       = json_extract(settled.body, '$.sourceRunId')))
               LIMIT ?2)",
            params![now.epoch_millis() - SETTLED_KEEP_MILLIS, PRUNE_BATCH],
        )
    }
}
