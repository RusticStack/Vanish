//! Keeps the database small: old events and work that is long done go, and free pages return to
//! the disk.

use std::time::Duration;

use tokio_util::sync::CancellationToken;
use vanish_contracts::DateTimeUtc;
use vanish_core::model::Error;

use crate::host::records::{Records, now};

/// The start is for people, not for housekeeping.
const FIRST_AFTER: Duration = Duration::from_secs(10 * 60);
const EVERY: Duration = Duration::from_secs(6 * 60 * 60);
/// Events are read again only to catch a window up; everything older is in the records.
const KEEP_EVENTS_MS: i64 = 24 * 60 * 60 * 1000;
/// Of one write, so that the user's own never wait long.
const PAGES_AT_ONCE: u32 = 256;
const BETWEEN_WRITES: Duration = Duration::from_millis(20);

pub(crate) struct DatabaseCare {
    records: Records,
}

impl DatabaseCare {
    pub(crate) fn new(records: Records) -> Self {
        Self { records }
    }

    /// Gives the free pages back to the disk.
    async fn reclaim(&self, stop: &CancellationToken) -> Result<(), Error> {
        while !stop.is_cancelled() {
            let freed = self.records.store.transact(|tx| {
                let mut statement = tx
                    .conn()
                    .prepare(&format!("PRAGMA incremental_vacuum({PAGES_AT_ONCE})"))?;
                let mut rows = statement.query([])?;
                let mut freed = 0_u32;
                while rows.next()?.is_some() {
                    freed += 1;
                }
                Ok::<_, Error>(freed)
            });
            if freed.await? < PAGES_AT_ONCE {
                break;
            }
            tokio::time::sleep(BETWEEN_WRITES).await;
        }
        Ok(())
    }

    /// Work that commands asked for and that was done more than a week ago.
    async fn forget_done_work(&self, stop: &CancellationToken) -> Result<(), Error> {
        while !stop.is_cancelled() {
            if self
                .records
                .store
                .transact(|tx| tx.prune_settled(now()))
                .await?
                == 0
            {
                break;
            }
            tokio::time::sleep(BETWEEN_WRITES).await;
        }
        Ok(())
    }

    async fn forget_old_events(&self, stop: &CancellationToken) -> Result<(), Error> {
        let Ok(before) = DateTimeUtc::from_epoch_millis(now().epoch_millis() - KEEP_EVENTS_MS)
        else {
            return Ok(());
        };
        let mut removed = 0;
        while !stop.is_cancelled() {
            let gone = self
                .records
                .store
                .transact(move |tx| tx.prune_events(before))
                .await?;
            if gone == 0 {
                break;
            }
            removed += gone;
            tokio::time::sleep(BETWEEN_WRITES).await;
        }
        if removed > 0 {
            tracing::info!(removed, "removed old events");
        }
        Ok(())
    }

    pub(crate) async fn run(&self, stop: CancellationToken) {
        tokio::time::sleep(FIRST_AFTER).await;
        loop {
            let cared = async {
                self.forget_old_events(&stop).await?;
                self.forget_done_work(&stop).await?;
                self.reclaim(&stop).await
            };
            if let Err(error) = cared.await {
                tracing::warn!(%error, "could not tidy the database");
            }
            tokio::time::sleep(EVERY).await;
        }
    }
}
