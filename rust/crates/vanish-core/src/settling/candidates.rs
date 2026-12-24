//! What the store knows about a chat that may settle (`getSettlementCandidates`).

use vanish_contracts::{
    OrchestrationV2Actor, OrchestrationV2AppThread, OrchestrationV2AppThreadSettledOverride,
    OrchestrationV2ConversationMessage, OrchestrationV2CreationSource,
    OrchestrationV2DelegatedCompletionTaskDeliveryState as DeliveryState,
    OrchestrationV2ShellThreadStatus as Status, OrchestrationV2Subagent,
    OrchestrationV2SubagentOrigin, OrchestrationV2ThreadShell,
    OrchestrationV2TurnItemStatus as TaskStatus, ThreadId,
};
use vanish_db::rusqlite::Connection;

use super::rules;
use crate::decide::pull_requests::links_of;
use crate::decide::thread_state::is_subagent_lineage;
use crate::model::Error;
use crate::read;
use crate::store::reads;

/// Every chat somebody still works in.
pub(super) const OPEN: &str = "SELECT id FROM threads
  WHERE deleted_at IS NULL AND archived_at IS NULL AND settled_at IS NULL ORDER BY updated_at";
/// The subagents of a chat that may settle now that it did.
pub(super) const OPEN_CHILDREN: &str = "SELECT id FROM threads
  WHERE parent_id = ?1 AND deleted_at IS NULL AND archived_at IS NULL AND settled_at IS NULL";
const TASKS: &str = "SELECT body FROM subagents WHERE child_thread_id = ?1";
const USER_MESSAGES: &str = "SELECT body FROM messages
  WHERE thread_id = ?1 AND json_extract(body, '$.role') = 'user'
  ORDER BY json_extract(body, '$.updatedAt') DESC, id DESC";

pub(super) struct Candidate {
    pub thread: OrchestrationV2AppThread,
    pub shell: OrchestrationV2ThreadShell,
    pub resumed_at: Option<i64>,
}

pub(super) fn is_settled(thread: &OrchestrationV2AppThread) -> bool {
    thread.settled_override == Some(OrchestrationV2AppThreadSettledOverride::Settled)
}

fn invalid(table: &'static str) -> impl Fn(serde_json::Error) -> Error {
    move |error| Error::StoredRecord {
        table,
        cause: error.to_string(),
    }
}

pub(super) fn ids(
    conn: &Connection,
    sql: &str,
    params: impl vanish_db::rusqlite::Params,
) -> Result<Vec<ThreadId>, Error> {
    let mut statement = conn.prepare_cached(sql)?;
    let ids = statement
        .query_map(params, |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    ids.into_iter()
        .map(|id| {
            ThreadId::new(id).map_err(|error| Error::StoredRecord {
                table: "threads",
                cause: error.to_string(),
            })
        })
        .collect()
}

/// Whether a task still runs or its result still has to reach the parent.
fn is_owed(task: &OrchestrationV2Subagent) -> bool {
    let has_ended = matches!(
        task.status,
        TaskStatus::Completed
            | TaskStatus::Failed
            | TaskStatus::Cancelled
            | TaskStatus::Interrupted
    );
    // A provider's own task that went idle with a completion time has reported back.
    let has_reported = task.origin == OrchestrationV2SubagentOrigin::ProviderNative
        && task.status == TaskStatus::Idle
        && task.completed_at.is_some();
    !(has_ended || has_reported)
        || task.completion_delivery.as_ref().is_some_and(|delivery| {
            matches!(
                delivery.state,
                DeliveryState::Pending | DeliveryState::Claimed
            )
        })
}

/// A subagent's chat settles once its parent is done, or once its own work is and the parent has
/// every result: a pinned parent may never settle.
fn is_released(
    conn: &Connection,
    thread: &OrchestrationV2AppThread,
    shell: &OrchestrationV2ThreadShell,
) -> Result<bool, Error> {
    if !is_subagent_lineage(&thread.lineage) {
        return Ok(true);
    }
    let parent = match &thread.lineage.parent_thread_id {
        Some(parent) => reads::thread(conn, parent)?,
        None => None,
    };
    if parent.is_none_or(|parent| {
        parent.deleted_at.is_some() || parent.archived_at.is_some() || is_settled(&parent)
    }) {
        return Ok(true);
    }
    let mut statement = conn.prepare_cached(TASKS)?;
    let tasks = statement
        .query_map([thread.id.as_str()], |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    let tasks: Vec<OrchestrationV2Subagent> = tasks
        .iter()
        .map(|body| vanish_contracts::json::from_str(body).map_err(invalid("subagents")))
        .collect::<Result<_, _>>()?;
    let has_ended = match &shell.latest_run_id {
        Some(_) => matches!(
            shell.status,
            Status::Completed
                | Status::Interrupted
                | Status::Failed
                | Status::Cancelled
                | Status::RolledBack
        ),
        // A provider's own subagent has no run here; its task says how it is.
        None => !tasks.is_empty(),
    };
    Ok(has_ended && !tasks.iter().any(is_owed))
}

/// The last message by which the user, or an agent for them, went on with the chat.
fn resumed_at(conn: &Connection, thread_id: &ThreadId) -> Result<Option<i64>, Error> {
    let mut statement = conn.prepare_cached(USER_MESSAGES)?;
    let mut rows = statement.query([thread_id.as_str()])?;
    while let Some(row) = rows.next()? {
        let body: String = row.get(0)?;
        let message: OrchestrationV2ConversationMessage =
            vanish_contracts::json::from_str(&body).map_err(invalid("messages"))?;
        let resumes = message.created_by == OrchestrationV2Actor::User
            || (message.created_by == OrchestrationV2Actor::Agent
                && message.creation_source == OrchestrationV2CreationSource::Mcp);
        if resumes && !read::shell::is_idle_compaction(&message) {
            return Ok(Some(message.updated_at.epoch_millis()));
        }
    }
    Ok(None)
}

/// The chat, unless it is settled, gone, or a subagent whose work is still wanted.
pub(super) fn read(conn: &Connection, thread_id: &ThreadId) -> Result<Option<Candidate>, Error> {
    let Some(thread) = reads::thread(conn, thread_id)? else {
        return Ok(None);
    };
    if thread.deleted_at.is_some() || thread.archived_at.is_some() || is_settled(&thread) {
        return Ok(None);
    }
    let Some(shell) = read::thread_shell(conn, thread_id)? else {
        return Ok(None);
    };
    if !is_released(conn, &thread, &shell)? {
        return Ok(None);
    }
    let links = links_of(&thread);
    let branch = thread.branch_pull_request.as_ref().and_then(Option::as_ref);
    let has_ended = links
        .iter()
        .filter_map(|link| link.snapshot.as_ref())
        .chain(branch.and_then(|branch| branch.snapshot.as_ref()))
        .any(|snapshot| !rules::is_open(snapshot));
    let resumed_at = match has_ended {
        true => resumed_at(conn, thread_id)?,
        false => None,
    };
    drop(links);
    Ok(Some(Candidate {
        thread,
        shell,
        resumed_at,
    }))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;
    use crate::store::Store;
    use vanish_db::Database;

    #[tokio::test]
    async fn every_read_uses_its_index() {
        let dir = tempfile::tempdir().unwrap();
        let db = Database::open(dir.path().join("store.sqlite")).unwrap();
        let store = Store::open(db).await.unwrap();
        for (sql, index) in [
            (OPEN, "threads_unsettled"),
            (OPEN_CHILDREN, "threads_parent"),
            (TASKS, "subagents_child"),
            (USER_MESSAGES, "messages_user"),
            (crate::settling::scripts::IN_WORKTREE, "threads_worktree"),
        ] {
            let plan: Vec<String> = store
                .read(move |conn| {
                    let mut statement = conn.prepare(&format!("EXPLAIN QUERY PLAN {sql}"))?;
                    let steps = statement.query_map([], |row| row.get(3))?;
                    Ok(steps.collect::<Result<_, _>>()?)
                })
                .await
                .unwrap();
            assert!(plan[0].contains(index), "{sql}\n{plan:#?}");
            assert!(
                !plan.iter().any(|step| step.contains("TEMP B-TREE")),
                "{plan:#?}"
            );
        }
    }
}
