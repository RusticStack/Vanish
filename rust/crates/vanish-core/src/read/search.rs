//! The message search index (`messageSearchIndex.ts`).

use vanish_contracts::{OrchestrationV2AppThread, OrchestrationV2ConversationMessage, ThreadId};
use vanish_db::rusqlite::{Connection, params};

use super::text::{cjk_pairs, fold_apostrophes, is_placeholder, readable_text};
use crate::model::Error;
use crate::store::{many, reads};

/// Whether thread search reads the messages of `thread`: not one that is archived, deleted, run for
/// another thread, or moved away.
pub(super) fn searchable(thread: &OrchestrationV2AppThread) -> bool {
    let subagent = thread
        .lineage
        .relationship_to_parent
        .is_some_and(|relation| relation.as_str() == "subagent");
    thread.deleted_at.is_none()
        && thread.archived_at.is_none()
        && !subagent
        && thread.lineage.side_chat != Some(true)
        && thread.lineage.workflow_step != Some(true)
        && thread.delegated_from.is_none()
        && thread
            .handoff
            .as_ref()
            .is_none_or(|handoff| !is_departed(handoff))
}

fn is_departed(handoff: &vanish_contracts::OrchestrationV2ThreadHandoff) -> bool {
    serde_json::to_value(handoff).is_ok_and(|handoff| {
        handoff.get("state").and_then(|state| state.as_str()) == Some("departed")
    })
}

pub(super) fn is_searchable(conn: &Connection, thread_id: &ThreadId) -> Result<bool, Error> {
    Ok(reads::thread(conn, thread_id)?.is_some_and(|thread| searchable(&thread)))
}

fn row_of(conn: &Connection, message: &str) -> Result<Option<i64>, Error> {
    let mut statement = conn.prepare_cached("SELECT row FROM messages WHERE id = ?1")?;
    let mut rows = statement.query([message])?;
    Ok(rows.next()?.map(|row| row.get(0)).transpose()?)
}

fn remove(conn: &Connection, row: i64) -> Result<(), Error> {
    conn.prepare_cached("DELETE FROM search WHERE rowid = ?1")?
        .execute([row])?;
    conn.prepare_cached("DELETE FROM search_cjk WHERE rowid = ?1")?
        .execute([row])?;
    Ok(())
}

fn add(
    conn: &Connection,
    row: i64,
    message: &OrchestrationV2ConversationMessage,
) -> Result<(), Error> {
    let role = message.role.as_str();
    let written = role == "assistant"
        || (role == "user" && message.created_by == vanish_contracts::OrchestrationV2Actor::User);
    if message.streaming || !written || is_placeholder(&message.text) {
        return Ok(());
    }
    let readable = readable_text(&message.text);
    let text = fold_apostrophes(&readable);
    conn.prepare_cached("INSERT INTO search (rowid, text) VALUES (?1, ?2)")?
        .execute(params![row, text])?;
    if let Some(pairs) = cjk_pairs(&text) {
        conn.prepare_cached("INSERT INTO search_cjk (rowid, text) VALUES (?1, ?2)")?
            .execute(params![row, pairs])?;
    }
    Ok(())
}

/// Indexes one message as it was just written.
pub(super) fn index_message(
    conn: &Connection,
    message: &OrchestrationV2ConversationMessage,
) -> Result<(), Error> {
    let Some(row) = row_of(conn, message.id.as_str())? else {
        return Ok(());
    };
    remove(conn, row)?;
    if message.streaming || !is_searchable(conn, &message.thread_id)? {
        return Ok(());
    }
    add(conn, row, message)
}

/// Indexes every message of a thread again, or takes them all out.
pub(super) fn index_thread(
    conn: &Connection,
    thread_id: &ThreadId,
    searched: bool,
) -> Result<(), Error> {
    let mut statement = conn.prepare_cached("SELECT row FROM messages WHERE thread_id = ?1")?;
    let rows = statement
        .query_map([thread_id.as_str()], |row| row.get::<_, i64>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    for row in &rows {
        remove(conn, *row)?;
    }
    if !searched {
        return Ok(());
    }
    let messages: Vec<OrchestrationV2ConversationMessage> = many(
        conn,
        "message",
        "SELECT body FROM messages WHERE thread_id = ?1",
        [thread_id.as_str()],
    )?;
    for message in messages {
        if let Some(row) = row_of(conn, message.id.as_str())? {
            add(conn, row, &message)?;
        }
    }
    Ok(())
}
