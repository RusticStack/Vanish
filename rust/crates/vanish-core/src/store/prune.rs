//! Old events only serve resumes (`ProjectionMaintenance`).

use vanish_contracts::DateTimeUtc;
use vanish_db::rusqlite::params;

use super::{Tx, rows};
use crate::model::Error;

/// The most one transaction deletes, so that it does not hold the writer long.
const BATCH: i64 = 10_000;

impl Tx<'_> {
    /// Deletes events older than `before`, at most 10,000 a call; each thread and project keeps
    /// its newest one, which says where it stands. Returns how many went.
    pub fn prune_events(&mut self, before: DateTimeUtc) -> Result<usize, Error> {
        rows::execute(
            self.conn,
            "DELETE FROM events WHERE seq IN (
               SELECT old.seq FROM events AS old
               WHERE old.at < ?1 AND old.seq < CASE
                 WHEN old.thread_id IS NOT NULL THEN
                   (SELECT MAX(seq) FROM events WHERE thread_id = old.thread_id)
                 ELSE (SELECT MAX(seq) FROM events WHERE project_id = old.project_id)
               END
               ORDER BY old.seq LIMIT ?2)",
            params![before.epoch_millis(), BATCH],
        )
    }
}
