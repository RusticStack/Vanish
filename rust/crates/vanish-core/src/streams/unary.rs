//! The single-answer reads of the `orchestration.*` methods.

use indexmap::IndexMap;
use serde_json::Value;
use vanish_contracts::{
    OrchestrationV2ArchivedShellSnapshot as Archived, OrchestrationV2GetThreadProjectionInput,
    OrchestrationV2GetTurnItemInput, OrchestrationV2GetTurnItemResult,
    OrchestrationV2OlderSettledCount as Count, OrchestrationV2OlderSettledThreadsPage as Page,
    OrchestrationV2ThreadFamily as Family, OrchestrationV2ThreadLinkMetadata as LinkMetadata,
    ProjectId, ThreadId, lit,
};
use vanish_db::rusqlite::{Connection, OptionalExtension as _};

use super::live::Live;
use crate::model::Error;
use crate::read::Identities;
use crate::store::{decode, reads};

fn stored(error: serde_json::Error) -> Error {
    Error::StoredRecord {
        table: "projection",
        cause: error.to_string(),
    }
}

/// The projection, with only the lists asked for when `fields` names some.
pub(super) fn projection(
    conn: &Connection,
    input: &OrchestrationV2GetThreadProjectionInput,
) -> Result<Value, Error> {
    let mut projection =
        crate::read::wire_thread_projection(conn, &input.thread_id)?.ok_or_else(|| {
            Error::ThreadNotFound {
                thread_id: input.thread_id.clone(),
            }
        })?;
    if input.omit_checkpoint_files == Some(true) {
        for checkpoint in &mut projection.checkpoints {
            checkpoint.files.clear();
        }
    }
    let mut value = serde_json::to_value(&projection).map_err(stored)?;
    if let Some(fields) = &input.fields {
        let wanted = fields
            .iter()
            .map(serde_json::to_value)
            .collect::<Result<Vec<_>, _>>()
            .map_err(stored)?;
        for (name, list) in value.as_object_mut().into_iter().flatten() {
            if let Value::Array(list) = list
                && !wanted.iter().any(|w| w.as_str() == Some(name))
            {
                list.clear();
            }
        }
    }
    Ok(value)
}

/// One item in full, with the live tail of a command that still runs.
pub(super) fn turn_item(
    conn: &Connection,
    live: &Live,
    input: &OrchestrationV2GetTurnItemInput,
) -> Result<OrchestrationV2GetTurnItemResult, Error> {
    let body: Option<String> = conn
        .prepare_cached("SELECT body FROM items WHERE id = ?1 AND thread_id = ?2")?
        .query_row((input.item_id.as_str(), input.thread_id.as_str()), |row| {
            row.get(0)
        })
        .optional()?;
    let item = match body {
        Some(body) => {
            let mut item = decode("turn item", &body)?;
            if let vanish_contracts::OrchestrationV2TurnItem::CommandExecution(command) = &mut item
                && matches!(command.status.as_str(), "pending" | "running" | "waiting")
                && let Some(tail) = live.tail(&(input.thread_id.clone(), input.item_id.clone()))
            {
                command.output = Some(tail.text);
            }
            crate::read::turn_item_detail(item)
        }
        None => None,
    };
    Ok(OrchestrationV2GetTurnItemResult { item })
}

/// The shell rows of `ids`, in that order.
fn rows(
    conn: &Connection,
    ids: &[ThreadId],
) -> Result<Vec<vanish_contracts::OrchestrationV2ThreadShell>, Error> {
    let mut found = Vec::with_capacity(ids.len());
    let mut statement = conn.prepare_cached("SELECT body FROM shell WHERE thread_id = ?1")?;
    for id in ids {
        let body: Option<String> = statement
            .query_row([id.as_str()], |row| row.get(0))
            .optional()?;
        if let Some(body) = body {
            found.push(decode("shell", &body)?);
        }
    }
    Ok(found)
}

pub(super) fn older_settled(
    conn: &Connection,
    before: vanish_contracts::DateTimeUtc,
    before_id: Option<&ThreadId>,
    projects: Option<&[ProjectId]>,
    limit: usize,
) -> Result<Page, Error> {
    let (ids, counts) = crate::read::older_settled(conn, before, before_id, projects, limit)?;
    Ok(Page {
        snapshot_sequence: reads::latest_sequence(conn, None)?,
        threads: rows(conn, &ids)?,
        counts: counts
            .into_iter()
            .map(|(project_id, count)| Count { project_id, count })
            .collect(),
        compact_shell: None,
        id_table: None,
    })
}

pub(super) fn archived(conn: &Connection, identities: &Identities) -> Result<Archived, Error> {
    let mut projects = Vec::new();
    for project in reads::projects(conn)? {
        if let Some(row) = crate::read::project_row(conn, &project.project_id, identities)? {
            projects.push(serde_json::from_value(row).map_err(stored)?);
        }
    }
    Ok(Archived {
        schema_version: 2,
        snapshot_sequence: reads::latest_sequence(conn, None)?,
        projects,
        threads: crate::read::archived_rows(conn)?,
        compact_shell: None,
        id_table: None,
    })
}

/// The active threads that share the thread's root.
pub(super) fn family(conn: &Connection, thread_id: &ThreadId) -> Result<Family, Error> {
    let mut statement = conn.prepare_cached(
        "SELECT s.body FROM threads t JOIN shell s ON s.thread_id = t.id
         WHERE t.deleted_at IS NULL AND t.archived_at IS NULL
           AND json_extract(t.body, '$.lineage.rootThreadId') =
             (SELECT json_extract(body, '$.lineage.rootThreadId') FROM threads WHERE id = ?1)
         ORDER BY t.updated_at, t.id",
    )?;
    let bodies = statement
        .query_map([thread_id.as_str()], |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(Family {
        snapshot_sequence: reads::latest_sequence(conn, None)?,
        threads: bodies
            .iter()
            .map(|body| decode("shell", body))
            .collect::<Result<_, _>>()?,
        compact_shell: None,
        id_table: None,
    })
}

/// Title and project of the threads among `ids` that exist.
pub(super) fn link_metadata(
    conn: &Connection,
    ids: &[ThreadId],
) -> Result<IndexMap<ThreadId, LinkMetadata>, Error> {
    let mut statement = conn.prepare_cached(
        "SELECT s.body FROM threads t JOIN shell s ON s.thread_id = t.id
         WHERE t.id = ?1 AND t.deleted_at IS NULL",
    )?;
    let mut found = IndexMap::new();
    for id in ids {
        let body: Option<String> = statement
            .query_row([id.as_str()], |row| row.get(0))
            .optional()?;
        let Some(body) = body else { continue };
        let row: vanish_contracts::OrchestrationV2ThreadShell = decode("shell", &body)?;
        found.insert(
            id.clone(),
            LinkMetadata {
                title: row.title,
                project_id: Some(row.project_id),
            },
        );
    }
    Ok(found)
}

pub(super) fn older_settled_flags(mut page: Page, compact: bool, intern: bool) -> Page {
    page.compact_shell = compact.then_some(lit::True);
    page.id_table = intern.then_some(lit::True);
    page
}
