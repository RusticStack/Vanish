//! The few columns these operations read, instead of whole threads.

use serde::de::DeserializeOwned;
use serde_json::Value;
use vanish_contracts::{OrchestrationV2AppThreadLineage, ProjectId, ThreadId};
use vanish_core::model::{Error, ProjectRecord};
use vanish_db::rusqlite::{Connection, OptionalExtension as _, Params, Row};
use vanish_workspace::paths;

fn decoded<T>(table: &'static str, result: serde_json::Result<T>) -> Result<T, Error> {
    result.map_err(|error| Error::StoredRecord {
        table,
        cause: error.to_string(),
    })
}

fn id<T: DeserializeOwned>(text: String) -> Result<T, Error> {
    decoded("thread", serde_json::from_value(Value::String(text)))
}

fn one_project(
    conn: &Connection,
    sql: &str,
    params: impl Params,
) -> Result<Option<ProjectRecord>, Error> {
    let body: Option<String> = conn
        .prepare_cached(sql)?
        .query_row(params, |row| row.get(0))
        .optional()?;
    body.map(|body| decoded("project", serde_json::from_str(&body)))
        .transpose()
}

/// Deleted ones too, unlike `reads::project`.
pub(crate) fn project(conn: &Connection, id: &ProjectId) -> Result<Option<ProjectRecord>, Error> {
    one_project(
        conn,
        "SELECT body FROM projects WHERE id = ?1",
        [id.as_str()],
    )
}

/// The project whose folder is `root`, an active one before a deleted one.
pub(crate) fn project_at(
    conn: &Connection,
    root: &str,
    include_deleted: bool,
) -> Result<Option<ProjectRecord>, Error> {
    let exact = one_project(
        conn,
        "SELECT body FROM projects WHERE workspace_root = ?1 AND (?2 OR deleted_at IS NULL)
         ORDER BY deleted_at IS NOT NULL, created_at, id LIMIT 1",
        (root, include_deleted),
    )?;
    if exact.is_some() {
        return Ok(exact);
    }
    // Windows ignores case: another spelling of a folder is the same project.
    let mut statement = conn.prepare_cached(
        "SELECT id, workspace_root FROM projects WHERE ?1 OR deleted_at IS NULL
         ORDER BY deleted_at IS NOT NULL, created_at, id",
    )?;
    let mut rows = statement.query([include_deleted])?;
    while let Some(row) = rows.next()? {
        if paths::relative_within(root, &row.get::<_, String>(1)?).as_deref() == Some("") {
            return one_project(
                conn,
                "SELECT body FROM projects WHERE id = ?1",
                [row.get::<_, String>(0)?],
            );
        }
    }
    Ok(None)
}

/// A thread that is not deleted.
pub(crate) struct ThreadRow {
    pub(crate) id: ThreadId,
    pub(crate) project_id: ProjectId,
    pub(crate) title: String,
    pub(crate) worktree: Option<String>,
    pub(crate) archived: bool,
    pub(crate) lineage: OrchestrationV2AppThreadLineage,
}

macro_rules! thread_rows {
    ($condition:literal) => {
        concat!(
            "SELECT id, project_id, json_extract(body, '$.title'), worktree,
                    archived_at IS NOT NULL, json_extract(body, '$.lineage')
             FROM threads WHERE deleted_at IS NULL AND ",
            $condition,
            " ORDER BY json_extract(body, '$.createdAt') DESC, id"
        )
    };
}

fn threads(conn: &Connection, sql: &str, params: impl Params) -> Result<Vec<ThreadRow>, Error> {
    let read = |row: &Row<'_>| -> Result<ThreadRow, Error> {
        Ok(ThreadRow {
            id: id(row.get(0)?)?,
            project_id: id(row.get(1)?)?,
            title: row.get(2)?,
            worktree: row.get(3)?,
            archived: row.get(4)?,
            lineage: decoded("thread", serde_json::from_str(&row.get::<_, String>(5)?))?,
        })
    };
    let mut statement = conn.prepare_cached(sql)?;
    let mut rows = statement.query(params)?;
    let mut found = Vec::new();
    while let Some(row) = rows.next()? {
        found.push(read(row)?);
    }
    Ok(found)
}

/// Newest first, archived ones too.
pub(crate) fn threads_of(conn: &Connection, project: &ProjectId) -> Result<Vec<ThreadRow>, Error> {
    threads(conn, thread_rows!("project_id = ?1"), [project.as_str()])
}

/// The threads that work in `folder`. No index: only a promotion asks.
pub(crate) fn threads_in(conn: &Connection, folder: &str) -> Result<Vec<ThreadRow>, Error> {
    threads(conn, thread_rows!("worktree = ?1"), [folder])
}

pub(crate) fn is_live_in(
    conn: &Connection,
    thread: &ThreadId,
    project: &ProjectId,
) -> Result<bool, Error> {
    Ok(conn
        .prepare_cached(
            "SELECT EXISTS (SELECT 1 FROM threads
               WHERE id = ?1 AND project_id = ?2 AND deleted_at IS NULL)",
        )?
        .query_row([thread.as_str(), project.as_str()], |row| row.get(0))?)
}

/// The project folder of the thread that had the removed worktree `cwd`. No index: only a folder
/// that is gone is looked up.
pub(crate) fn root_of_worktree(conn: &Connection, cwd: &str) -> Result<Option<String>, Error> {
    Ok(conn
        .prepare_cached(
            "SELECT project.workspace_root FROM threads AS thread
             JOIN projects AS project
               ON project.id = thread.project_id AND project.deleted_at IS NULL
             WHERE thread.worktree = ?1 AND thread.deleted_at IS NULL
               AND json_extract(thread.body, '$.branch') IS NOT NULL
             ORDER BY thread.archived_at IS NOT NULL LIMIT 1",
        )?
        .query_row([cwd], |row| row.get(0))
        .optional()?)
}

/// A run that has not ended, or a question that waits for an answer.
pub(crate) fn has_unfinished_work(conn: &Connection, thread: &ThreadId) -> Result<bool, Error> {
    Ok(conn
        .prepare_cached(
            "SELECT EXISTS (SELECT 1 FROM runs WHERE thread_id = ?1
                 AND status IN ('queued', 'preparing', 'starting', 'running', 'waiting'))
               OR EXISTS (SELECT 1 FROM records WHERE thread_id = ?1
                 AND kind = 'request' AND status = 'pending')",
        )?
        .query_row([thread.as_str()], |row| row.get(0))?)
}
