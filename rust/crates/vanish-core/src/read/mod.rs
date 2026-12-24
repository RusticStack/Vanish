//! Reading what the store holds as contract values: thread shells, thread histories and search.
//! Nothing here writes, except [`apply_derived`] and [`rebuild_derived`], which the writer runs
//! inside the commit that changed the records.

pub(crate) mod bounded;
mod cursor;
mod find;
pub(crate) mod items;
mod lists;
mod message_search;
pub(crate) mod projection;
mod rows;
pub(crate) mod search;
pub(crate) mod shell;
pub(crate) mod snapshot;
pub(crate) mod text;
pub(crate) mod timeline;
pub(crate) mod tool;
pub(crate) mod window;
pub(crate) mod wire;

use indexmap::IndexSet;
use vanish_contracts::{
    ApplicationProjectEvent, DateTimeUtc, OrchestrationV2SearchThreadInput,
    OrchestrationV2SearchThreadResult, OrchestrationV2SearchThreadsResult,
    OrchestrationV2ThreadHistoryPage, OrchestrationV2ThreadProjection, OrchestrationV2ThreadShell,
    OrchestrationV2ThreadShellSnapshot, OrchestrationV2ThreadStreamItemSnapshot, ProjectId,
    ThreadId, lit,
};
use vanish_db::rusqlite::Connection;

use crate::model::{DomainEvent, Error, EventExt as _, StoredEvent};
pub use rows::ItemCounts;
pub(crate) use shell::is_unattended;
pub use snapshot::{OlderSettled, RepositoryIdentities};
pub use text::without_webhook_token;
pub use timeline::{TimelinePage, TimelineQuery};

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
) -> Result<OlderSettled, Error> {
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
    Ok(
        projection::full(conn, thread_id)?.map(|(mut value, items)| {
            value.turn_items = items.into_iter().map(items::into_projection).collect();
            value
        }),
    )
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

/// The newest part of a thread as a subscriber that takes a bounded snapshot gets it: a
/// `snapshot` stream item, or `None` if there is no such thread.
///
/// # Errors
///
/// A stored record that cannot be read.
pub fn bounded_snapshot(
    conn: &Connection,
    thread_id: &ThreadId,
    prune_messages: bool,
) -> Result<Option<OrchestrationV2ThreadStreamItemSnapshot>, Error> {
    bounded_snapshot_of(
        conn,
        thread_id,
        window::PAGE_ROWS,
        window::DEFAULT_USER_TURNS,
        prune_messages,
    )
}

/// [`bounded_snapshot`] with the window's size chosen, as the recordings are.
///
/// # Errors
///
/// A stored record that cannot be read.
#[doc(hidden)]
pub fn bounded_snapshot_of(
    conn: &Connection,
    thread_id: &ThreadId,
    row_limit: usize,
    user_turns: usize,
    prune_messages: bool,
) -> Result<Option<OrchestrationV2ThreadStreamItemSnapshot>, Error> {
    let limits = window::Limits {
        row_limit,
        user_turns: Some(user_turns),
        prune_messages,
    };
    let Some((value, items)) = window::read(conn, thread_id, limits)? else {
        return Ok(None);
    };
    let sequence = reads::latest_sequence(conn, Some(thread_id))?;
    let bounded = bounded::bound(wire::projection(value, items), sequence, prune_messages)?;
    Ok(Some(OrchestrationV2ThreadStreamItemSnapshot {
        kind: lit::Snapshot,
        snapshot_sequence: sequence,
        projection: bounded.projection,
        history_cursor: Some(bounded.history_cursor),
        has_more_history: Some(bounded.has_more_history),
        latest_local_turn_ordinal: Some(bounded.latest_local_turn_ordinal),
        history_gap_cursor: None,
        turn_items_omit_local_visible: None,
        snapshot_hash: None,
        id_table: None,
    }))
}

/// The rows older than a cursor's, as `GET /api/orchestration/threads/{id}/history` answers.
///
/// # Errors
///
/// A cursor that is not one, a thread that is not there, or a stored record that cannot be read.
pub fn history_page(
    conn: &Connection,
    thread_id: &ThreadId,
    cursor: &str,
) -> Result<OrchestrationV2ThreadHistoryPage, Error> {
    timeline::history_page(conn, thread_id, cursor)
}

/// A page of a thread's rows by position, for tools that read a thread.
///
/// # Errors
///
/// A thread that is not there, or a stored record that cannot be read.
pub fn timeline_page(
    conn: &Connection,
    thread_id: &ThreadId,
    query: &TimelineQuery,
) -> Result<TimelinePage, Error> {
    timeline::timeline_page(conn, thread_id, query)
}

/// Find in one thread: `orchestration.searchThread`.
///
/// # Errors
///
/// A thread that is not there, or a stored record that cannot be read.
pub fn search_thread(
    conn: &Connection,
    input: &OrchestrationV2SearchThreadInput,
) -> Result<OrchestrationV2SearchThreadResult, Error> {
    find::search_thread(conn, input)
}

pub use lists::{active_threads, list_threads};

/// The best message of each chat that matches, best chats first (`ThreadSearch.search`).
///
/// # Errors
///
/// A stored record that cannot be read.
pub fn search_threads(
    conn: &Connection,
    query: &str,
    limit: usize,
    projects: Option<&[ProjectId]>,
) -> Result<OrchestrationV2SearchThreadsResult, Error> {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| {
            i64::try_from(since.as_millis()).unwrap_or(i64::MAX)
        });
    message_search::search(conn, query, limit, projects, now)
}

/// [`RepositoryIdentities`] as a subscription holds it.
pub(crate) type Identities =
    dyn Fn(&str) -> Option<vanish_contracts::RepositoryIdentity> + Send + Sync;

pub(crate) use snapshot::ShellText;

pub(crate) fn parse_row(text: &str) -> Result<serde_json::Value, Error> {
    snapshot::parse(text)
}

/// A project's shell row, or `None` once it is gone.
pub(crate) fn project_row(
    conn: &Connection,
    project_id: &ProjectId,
    identities: &Identities,
) -> Result<Option<serde_json::Value>, Error> {
    let Some(project) = reads::project(conn, project_id)? else {
        return Ok(None);
    };
    if project.deleted_at.is_some() {
        return Ok(None);
    }
    let row = snapshot::project_shell(&project, &|root| identities(root))?;
    serde_json::to_value(row)
        .map(Some)
        .map_err(|error| Error::StoredRecord {
            table: "projects",
            cause: error.to_string(),
        })
}

/// For a resume: the project rows again, as a snapshot item, when some have a repository to name.
pub(crate) fn resolved_projects(
    conn: &Connection,
    sequence: u64,
    identities: &Identities,
) -> Result<Option<serde_json::Value>, Error> {
    let mut rows = Vec::new();
    let mut roots = Vec::new();
    for project in reads::projects(conn)? {
        if project.deleted_at.is_some() {
            continue;
        }
        if identities(&project.workspace_root).is_some() {
            roots.push(project.workspace_root.clone());
        }
        rows.extend(project_row(conn, &project.project_id, identities)?);
    }
    Ok((!roots.is_empty()).then(|| {
        serde_json::json!({
            "kind": "snapshot",
            "snapshot": {
                "schemaVersion": 2,
                "snapshotSequence": sequence,
                "projects": rows,
                "threads": [],
                "archivedThreads": [],
            },
            "resolvedRepositoryIdentityRoots": roots,
        })
    }))
}

pub(crate) fn project_event_sequence(event: &ApplicationProjectEvent) -> u64 {
    use ApplicationProjectEvent as Event;
    match event {
        Event::ProjectCreated(event) => event.sequence,
        Event::ProjectMetaUpdated(event) => event.sequence,
        Event::ProjectDeleted(event) => event.sequence,
    }
}

pub(crate) fn project_event_project(event: &ApplicationProjectEvent) -> ProjectId {
    use ApplicationProjectEvent as Event;
    match event {
        Event::ProjectCreated(event) => event.aggregate_id.clone(),
        Event::ProjectMetaUpdated(event) => event.aggregate_id.clone(),
        Event::ProjectDeleted(event) => event.aggregate_id.clone(),
    }
}

/// The full form of one item, as a row that was opened shows it.
pub(crate) fn turn_item_detail(
    item: vanish_contracts::OrchestrationV2TurnItem,
) -> Option<vanish_contracts::OrchestrationV2TurnItem> {
    wire::turn_item_detail(item)
}

/// The rows of the archived threads.
pub(crate) fn archived_rows(conn: &Connection) -> Result<Vec<OrchestrationV2ThreadShell>, Error> {
    snapshot::threads(conn, true)
}

/// A thread stream's snapshot item that holds the whole projection.
pub(crate) fn whole_snapshot(
    projection: OrchestrationV2ThreadProjection,
    snapshot_sequence: u64,
) -> OrchestrationV2ThreadStreamItemSnapshot {
    OrchestrationV2ThreadStreamItemSnapshot {
        kind: lit::Snapshot,
        snapshot_sequence,
        projection,
        history_cursor: None,
        has_more_history: None,
        latest_local_turn_ordinal: None,
        history_gap_cursor: None,
        turn_items_omit_local_visible: None,
        snapshot_hash: None,
        id_table: None,
    }
}

/// An event as it goes to subscribers: bulky tool output cut.
pub(crate) fn wire_event(event: DomainEvent) -> DomainEvent {
    wire::event(event)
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
    counts: &ItemCounts,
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
    rows::refresh(conn, threads, Some(counts))
}

/// Brings the item counts of a thread, and of the forks that show it, up to date after items went.
pub(crate) fn count_items_again(conn: &Connection, thread_id: &ThreadId) -> Result<(), Error> {
    rows::refresh(conn, IndexSet::from([thread_id.clone()]), None)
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
    rows::refresh(conn, thread_ids.iter().cloned().collect(), None)
}
