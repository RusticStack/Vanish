//! The thread lists that agents ask for (`listActiveThreadPage`, `listProjectThreads`).

use vanish_contracts::{OrchestrationV2ThreadShell as ThreadShell, ProjectId, ThreadId};
use vanish_db::rusqlite::{Connection, params};

use crate::model::Error;
use crate::store::decode;

/// One page of the threads that are not archived, the last changed first, and how many there are.
/// Side chats are left out.
///
/// # Errors
///
/// A stored record that cannot be read.
pub fn active_threads(
    conn: &Connection,
    project: Option<&ProjectId>,
    cursor: usize,
    limit: usize,
) -> Result<(Vec<ThreadShell>, usize), Error> {
    const ACTIVE: &str = "FROM threads t JOIN shell s ON s.thread_id = t.id
        WHERE t.deleted_at IS NULL AND t.archived_at IS NULL
          AND json_extract(t.body, '$.lineage.sideChat') IS NOT 1
          AND (?1 IS NULL OR t.project_id = ?1)";
    let project = project.map(ProjectId::as_str);
    let total: i64 = conn
        .prepare_cached(&format!("SELECT count(*) {ACTIVE}"))?
        .query_row([project], |row| row.get(0))?;
    let count = |n: usize| i64::try_from(n).unwrap_or(i64::MAX);
    let mut statement = conn.prepare_cached(&format!(
        "SELECT s.body {ACTIVE} ORDER BY t.updated_at DESC, t.id DESC LIMIT ?2 OFFSET ?3"
    ))?;
    let bodies = statement
        .query_map(params![project, count(limit), count(cursor)], |row| {
            row.get::<_, String>(0)
        })?
        .collect::<Result<Vec<_>, _>>()?;
    let threads = bodies
        .iter()
        .map(|body| decode("shell", body))
        .collect::<Result<_, _>>()?;
    Ok((threads, usize::try_from(total).unwrap_or(0)))
}

/// The threads of one project or all, active or archived, the last changed first. Without
/// `include_subagents` only those a thread list shows: not delegated, not run for another thread.
///
/// # Errors
///
/// A stored record that cannot be read.
pub fn list_threads(
    conn: &Connection,
    project: Option<&ProjectId>,
    thread_id: Option<&ThreadId>,
    include_subagents: bool,
    archived: bool,
) -> Result<Vec<ThreadShell>, Error> {
    let mut statement = conn.prepare_cached(
        "SELECT s.body FROM threads t JOIN shell s ON s.thread_id = t.id
         WHERE t.deleted_at IS NULL AND (t.archived_at IS NOT NULL) = ?3
           AND (?1 IS NULL OR t.project_id = ?1) AND (?2 IS NULL OR t.id = ?2)
           AND json_extract(t.body, '$.lineage.sideChat') IS NOT 1
           AND (?4 OR (json_extract(t.body, '$.lineage.relationshipToParent') IS NOT 'subagent'
             AND json_extract(t.body, '$.lineage.workflowStep') IS NOT 1
             AND json_extract(t.body, '$.delegatedFrom') IS NULL))
         ORDER BY t.updated_at DESC, t.id DESC",
    )?;
    let bodies = statement
        .query_map(
            params![
                project.map(ProjectId::as_str),
                thread_id.map(ThreadId::as_str),
                archived,
                include_subagents
            ],
            |row| row.get::<_, String>(0),
        )?
        .collect::<Result<Vec<_>, _>>()?;
    bodies.iter().map(|body| decode("shell", body)).collect()
}
