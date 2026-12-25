//! The single-answer reads of the `orchestration.*` methods.

use indexmap::IndexMap;
use vanish_contracts::{
    OrchestrationV2ArchivedShellSnapshot as Archived, OrchestrationV2GetTurnItemInput,
    OrchestrationV2GetTurnItemResult, OrchestrationV2ThreadFamily as Family, ThreadId,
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

/// The titles of the threads among `ids` that exist.
pub(super) fn titles(
    conn: &Connection,
    ids: &[ThreadId],
) -> Result<IndexMap<ThreadId, String>, Error> {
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
        found.insert(id.clone(), row.title);
    }
    Ok(found)
}
