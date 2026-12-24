//! Keeps the database small: old events and work that is long done go, and free pages return to
//! the disk.

use std::time::Duration;

use tokio::sync::watch;
use tokio_util::sync::CancellationToken;
use vanish_contracts::{DatabaseStorageStatus, DateTimeUtc};
use vanish_core::model::{Error, SettingsSource as _};
use vanish_core::store::{STEPS_AT_ONCE, threads_with_old_steps};
use vanish_db::rusqlite::Connection;

use crate::host::records::{Records, now};

/// The start is for people, not for housekeeping.
const FIRST_AFTER: Duration = Duration::from_secs(10 * 60);
const EVERY: Duration = Duration::from_secs(6 * 60 * 60);
/// Events are read again only to catch a window up; everything older is in the records.
const KEEP_EVENTS_MS: i64 = 24 * 60 * 60 * 1000;
/// Of one write, so that the user's own never wait long.
const PAGES_AT_ONCE: u32 = 256;
const BETWEEN_WRITES: Duration = Duration::from_millis(20);
/// Below this, old steps cost too little to delete.
const STEPS_FROM_BYTES: f64 = 1024.0 * 1024.0 * 1024.0;

pub(crate) struct DatabaseCare {
    records: Records,
    status: watch::Sender<Option<DatabaseStorageStatus>>,
}

/// The bytes of the database, and those of them that are free.
pub(crate) fn sizes(conn: &Connection) -> Result<(f64, f64), Error> {
    let number = |name: &str| conn.query_row(&format!("PRAGMA {name}"), [], |row| row.get(0));
    let (page, pages, free): (f64, f64, f64) = (
        number("page_size")?,
        number("page_count")?,
        number("freelist_count")?,
    );
    Ok((pages * page, free * page))
}

/// Gives some free pages back to the disk. `false` when none are left.
pub(crate) fn shrink(conn: &Connection) -> Result<bool, Error> {
    let mut statement = conn.prepare(&format!("PRAGMA incremental_vacuum({PAGES_AT_ONCE})"))?;
    let mut rows = statement.query([])?;
    let mut freed = 0_u32;
    while rows.next()?.is_some() {
        freed += 1;
    }
    Ok(freed == PAGES_AT_ONCE)
}

impl DatabaseCare {
    pub(crate) fn new(records: Records) -> Self {
        Self {
            records,
            status: watch::Sender::new(None),
        }
    }

    pub(crate) fn subscribe(&self) -> watch::Receiver<Option<DatabaseStorageStatus>> {
        self.status.subscribe()
    }

    pub(crate) async fn measure(&self) {
        match self.records.store.read(sizes).await {
            Ok((database_bytes, reclaimable_bytes)) => {
                let next = Some(DatabaseStorageStatus {
                    database_bytes,
                    reclaimable_bytes,
                    incremental_vacuum_enabled: true,
                    compact_command: String::new(),
                    can_reclaim: Some(reclaimable_bytes > 0.0),
                    reclaim_failure: None,
                });
                self.status.send_if_modified(|status| {
                    let changed = *status != next;
                    *status = next;
                    changed
                });
            }
            Err(error) => tracing::warn!(%error, "could not measure the database"),
        }
    }

    /// Gives the free pages back to the disk.
    pub(crate) async fn reclaim(&self, stop: &CancellationToken) -> Result<(), Error> {
        while !stop.is_cancelled() && self.records.store.transact(|tx| shrink(tx.conn())).await? {
            tokio::time::sleep(BETWEEN_WRITES).await;
        }
        self.measure().await;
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

    /// Tool calls and reasoning of chats nobody used for long, when the user wants that and the
    /// database is large. Turning the setting off ends it.
    async fn forget_old_steps(&self, stop: &CancellationToken) -> Result<(), Error> {
        let store = &self.records.store;
        let wanted = || self.records.settings.settings().delete_old_tool_calls;
        if !wanted() {
            return Ok(());
        }
        let (bytes, free) = store.read(sizes).await?;
        if bytes - free < STEPS_FROM_BYTES {
            return Ok(());
        }
        let now = now();
        let mut removed = 0;
        for thread_id in store
            .read(move |conn| threads_with_old_steps(conn, now))
            .await?
        {
            loop {
                if stop.is_cancelled() || !wanted() {
                    return Ok(());
                }
                let thread = thread_id.clone();
                let gone = store
                    .transact(move |tx| tx.prune_steps(&thread, now))
                    .await?;
                removed += gone;
                if gone < STEPS_AT_ONCE {
                    break;
                }
                tokio::time::sleep(BETWEEN_WRITES).await;
            }
        }
        if removed > 0 {
            tracing::info!(removed, "removed old tool calls and reasoning");
        }
        Ok(())
    }

    pub(crate) async fn run(&self, stop: CancellationToken) {
        tokio::time::sleep(FIRST_AFTER).await;
        loop {
            let cared = async {
                self.forget_old_events(&stop).await?;
                self.forget_done_work(&stop).await?;
                self.forget_old_steps(&stop).await?;
                self.reclaim(&stop).await
            };
            if let Err(error) = cared.await {
                tracing::warn!(%error, "could not tidy the database");
            }
            tokio::time::sleep(EVERY).await;
        }
    }
}
