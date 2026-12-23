//! Reading what the store holds as contract values: thread shells, thread histories and search.
//! Nothing here writes, except [`apply_derived`] and [`rebuild_derived`], which the writer runs
//! inside the commit that changed the records.

mod items;
pub(crate) mod projection;
mod rows;
pub(crate) mod search;
pub(crate) mod shell;
pub(crate) mod snapshot;
pub(crate) mod text;
pub(crate) mod tool;
pub(crate) mod wire;

use indexmap::IndexSet;
use vanish_contracts::{
    DateTimeUtc, OrchestrationV2ThreadProjection, OrchestrationV2ThreadShell,
    OrchestrationV2ThreadShellSnapshot, ProjectId, ThreadId,
};
use vanish_db::rusqlite::Connection;

use crate::model::{DomainEvent, Error, EventExt as _, StoredEvent};
pub use snapshot::RepositoryIdentities;

use crate::store::{one, reads};

/// Every thread not deleted, oldest change first: the active ones, then the archived ones.
///
/// # Errors
///
/// A stored row that cannot be read.
pub fn shell_snapshot(conn: &Connection) -> Result<OrchestrationV2ThreadShellSnapshot, Error> {
    Ok(OrchestrationV2ThreadShellSnapshot {
        schema_version: 2,
        snapshot_sequence: reads::latest_sequence(conn, None)?,
        threads: snapshot::threads(conn, false)?,
        archived_threads: snapshot::threads(conn, true)?,
    })
}

/// The settled threads older than `before` (and after `before_id` among those of that moment),
/// newest first: `limit` of them, or with `limit` 0 their number per project.
///
/// # Errors
///
/// A failed read.
pub fn older_settled(
    conn: &Connection,
    before: DateTimeUtc,
    before_id: Option<&ThreadId>,
    projects: Option<&[ProjectId]>,
    limit: usize,
) -> Result<(Vec<ThreadId>, Vec<(ProjectId, u64)>), Error> {
    snapshot::older_settled(conn, (before, before_id), projects, limit)
}

/// The whole of one thread, as `orchestration.getThreadProjection` answers, or `None` if there is
/// no such thread.
///
/// # Errors
///
/// A stored record that cannot be read.
pub fn thread_projection(
    conn: &Connection,
    thread_id: &ThreadId,
) -> Result<Option<OrchestrationV2ThreadProjection>, Error> {
    Ok(projection::full(conn, thread_id)?.map(|(mut value, items)| {
        value.turn_items = items.into_iter().map(items::into_projection).collect();
        value
    }))
}

/// The same with each item cut down to what travels to a client.
///
/// # Errors
///
/// A stored record that cannot be read.
pub fn wire_thread_projection(
    conn: &Connection,
    thread_id: &ThreadId,
) -> Result<Option<OrchestrationV2ThreadProjection>, Error> {
    Ok(projection::full(conn, thread_id)?.map(|(value, items)| wire::projection(value, items)))
}

/// The shell row of one thread.
///
/// # Errors
///
/// A stored row that cannot be read.
pub fn thread_shell(
    conn: &Connection,
    thread_id: &ThreadId,
) -> Result<Option<OrchestrationV2ThreadShell>, Error> {
    one(
        conn,
        "shell",
        "SELECT s.body FROM shell s JOIN threads t ON t.id = s.thread_id
         WHERE s.thread_id = ?1 AND t.deleted_at IS NULL",
        [thread_id.as_str()],
    )
}

/// Brings the shell rows and the search index up to date with events already applied.
///
/// # Errors
///
/// A stored record that cannot be read, or a failed write.
pub fn apply_derived(
    conn: &Connection,
    events: &[StoredEvent],
    _now: DateTimeUtc,
) -> Result<(), Error> {
    let mut threads = IndexSet::new();
    for stored in events {
        let event = &stored.event;
        threads.insert(event.event_thread_id().clone());
        // A record can belong to another thread than the one its event names.
        match event {
            DomainEvent::MessageUpdated(update) => {
                threads.insert(update.payload.thread_id.clone());
                search::index_message(conn, &update.payload)?;
            }
            DomainEvent::RunCreated(update) => {
                threads.insert(update.payload.thread_id.clone());
            }
            DomainEvent::RunUpdated(update) => {
                threads.insert(update.payload.thread_id.clone());
            }
            DomainEvent::TurnItemUpdated(update) => {
                threads.insert(items::thread_id(&update.payload).clone());
            }
            DomainEvent::ProviderThreadUpdated(update) => {
                threads.extend(update.payload.app_thread_id.clone());
            }
            // A session's error shows on every thread it serves.
            DomainEvent::ProviderSessionAttached(update) => {
                threads.extend(rows::threads_of_session(conn, update.payload.id.as_str())?);
            }
            _ => {}
        }
    }
    rows::refresh(conn, threads)
}

/// Derives again what [`apply_derived`] keeps, for threads whose records were written directly.
///
/// # Errors
///
/// A stored record that cannot be read, or a failed write.
pub fn rebuild_derived(
    conn: &Connection,
    thread_ids: &[ThreadId],
    _now: DateTimeUtc,
) -> Result<(), Error> {
    for thread_id in thread_ids {
        search::index_thread(conn, thread_id, search::is_searchable(conn, thread_id)?)?;
    }
    rows::refresh(conn, thread_ids.iter().cloned().collect())
}
