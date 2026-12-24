//! Record reads on an open connection, for decisions, reactions, recovery and effects. Client
//! queries have their own SQL in [`crate::read`].

use std::borrow::Borrow;

pub use super::attachments::thread_attachment_ids;
use vanish_contracts::{
    CheckpointId, CommandId, ContextHandoffId, DateTimeUtc, MessageId, NodeId,
    OrchestrationV2AppThread, OrchestrationV2Checkpoint, OrchestrationV2CheckpointScope,
    OrchestrationV2ContextHandoff, OrchestrationV2ContextTransfer,
    OrchestrationV2ConversationMessage, OrchestrationV2ExecutionNode, OrchestrationV2PlanArtifact,
    OrchestrationV2ProviderSession, OrchestrationV2ProviderThread, OrchestrationV2ProviderTurn,
    OrchestrationV2Run, OrchestrationV2RunAttempt, OrchestrationV2RuntimeRequest,
    OrchestrationV2Subagent, OrchestrationV2TurnItem, PlanId, ProjectId, ProviderSessionId,
    ProviderThreadId, ProviderTurnId, RunId, RuntimeRequestId, ThreadId, TurnItemId,
};
use vanish_db::rusqlite::{Connection, OptionalExtension as _, Row, params};

use super::outbox;
use super::rows::{self, many, one};
use crate::model::{
    ClaimOptions, CommandReceipt, Effect, EffectLane, Error, ImportOrigin, ImportedChat,
    ProjectRecord, ReceiptStatus, SessionBinding, StoredEvent,
};

pub fn thread(
    conn: &Connection,
    thread_id: &ThreadId,
) -> Result<Option<OrchestrationV2AppThread>, Error> {
    one(
        conn,
        "thread",
        "SELECT body FROM threads WHERE id = ?1",
        [thread_id.as_str()],
    )
}

/// By ordinal.
pub fn runs(conn: &Connection, thread_id: &ThreadId) -> Result<Vec<OrchestrationV2Run>, Error> {
    many(
        conn,
        "run",
        "SELECT body FROM runs WHERE thread_id = ?1 ORDER BY ordinal",
        [thread_id.as_str()],
    )
}

pub fn run(conn: &Connection, run_id: &RunId) -> Result<Option<OrchestrationV2Run>, Error> {
    one(
        conn,
        "run",
        "SELECT body FROM runs WHERE id = ?1",
        [run_id.as_str()],
    )
}

/// The thread's records of one kind, in the order they were first written.
fn records_of<T: serde::de::DeserializeOwned>(
    conn: &Connection,
    thread_id: &ThreadId,
    kind: &'static str,
) -> Result<Vec<T>, Error> {
    many(
        conn,
        kind,
        "SELECT body FROM records WHERE thread_id = ?1 AND kind = ?2 ORDER BY rowid",
        [thread_id.as_str(), kind],
    )
}

fn record_of<T: serde::de::DeserializeOwned>(
    conn: &Connection,
    id: &str,
    kind: &'static str,
) -> Result<Option<T>, Error> {
    one(
        conn,
        kind,
        "SELECT body FROM records WHERE id = ?1 AND kind = ?2",
        [id, kind],
    )
}

fn text_of(id: &impl Borrow<str>) -> &str {
    id.borrow()
}

/// By run, then attempt.
pub fn run_attempts(
    conn: &Connection,
    thread_id: &ThreadId,
) -> Result<Vec<OrchestrationV2RunAttempt>, Error> {
    let mut attempts: Vec<OrchestrationV2RunAttempt> = records_of(conn, thread_id, rows::ATTEMPT)?;
    attempts.sort_by(|a, b| {
        (text_of(&a.run_id), a.attempt_ordinal).cmp(&(text_of(&b.run_id), b.attempt_ordinal))
    });
    Ok(attempts)
}

fn millis(at: Option<DateTimeUtc>) -> Option<i64> {
    at.map(DateTimeUtc::epoch_millis)
}

/// By start time, then id.
pub fn nodes(
    conn: &Connection,
    thread_id: &ThreadId,
) -> Result<Vec<OrchestrationV2ExecutionNode>, Error> {
    let mut nodes: Vec<OrchestrationV2ExecutionNode> = records_of(conn, thread_id, rows::NODE)?;
    nodes.sort_by(|a, b| {
        (millis(a.started_at), text_of(&a.id)).cmp(&(millis(b.started_at), text_of(&b.id)))
    });
    Ok(nodes)
}

pub fn node(
    conn: &Connection,
    node_id: &NodeId,
) -> Result<Option<OrchestrationV2ExecutionNode>, Error> {
    record_of(conn, node_id.as_str(), rows::NODE)
}

/// By start time, then id.
pub fn subagents(
    conn: &Connection,
    thread_id: &ThreadId,
) -> Result<Vec<OrchestrationV2Subagent>, Error> {
    let mut tasks: Vec<OrchestrationV2Subagent> = many(
        conn,
        "subagent",
        "SELECT body FROM subagents WHERE thread_id = ?1",
        [thread_id.as_str()],
    )?;
    tasks.sort_by(|a, b| {
        (millis(a.started_at), text_of(&a.id)).cmp(&(millis(b.started_at), text_of(&b.id)))
    });
    Ok(tasks)
}

pub fn subagent(
    conn: &Connection,
    task_id: &NodeId,
) -> Result<Option<OrchestrationV2Subagent>, Error> {
    one(
        conn,
        "subagent",
        "SELECT body FROM subagents WHERE id = ?1",
        [task_id.as_str()],
    )
}

/// The task that runs in this thread.
pub fn subagent_of_child(
    conn: &Connection,
    child_thread_id: &ThreadId,
) -> Result<Option<OrchestrationV2Subagent>, Error> {
    one(
        conn,
        "subagent",
        "SELECT body FROM subagents WHERE child_thread_id = ?1 ORDER BY rowid LIMIT 1",
        [child_thread_id.as_str()],
    )
}

/// Those bound to the thread.
pub fn provider_sessions(
    conn: &Connection,
    thread_id: &ThreadId,
) -> Result<Vec<OrchestrationV2ProviderSession>, Error> {
    many(
        conn,
        "provider session",
        "SELECT s.body FROM session_threads AS b JOIN provider_sessions AS s ON s.id = b.session_id
         WHERE b.thread_id = ?1 ORDER BY s.updated_at, s.id",
        [thread_id.as_str()],
    )
}

pub fn session_bindings(
    conn: &Connection,
    session_id: &ProviderSessionId,
) -> Result<Vec<SessionBinding>, Error> {
    let mut statement = conn.prepare_cached(
        "SELECT thread_id FROM session_threads WHERE session_id = ?1 ORDER BY thread_id",
    )?;
    let mut found = statement.query([session_id.as_str()])?;
    let mut bindings = Vec::new();
    while let Some(row) = found.next()? {
        bindings.push(SessionBinding {
            provider_session_id: session_id.clone(),
            thread_id: thread_id_at(row, 0)?,
        });
    }
    Ok(bindings)
}

/// The thread's own, and those its nodes and subagents run.
pub fn provider_threads(
    conn: &Connection,
    thread_id: &ThreadId,
) -> Result<Vec<OrchestrationV2ProviderThread>, Error> {
    let mut provider_threads: Vec<OrchestrationV2ProviderThread> = many(
        conn,
        rows::PROVIDER_THREAD,
        "SELECT body FROM records WHERE rowid IN (
           SELECT rowid FROM records WHERE thread_id = ?1 AND kind = 'provider_thread'
           UNION SELECT rowid FROM records WHERE owner_thread = ?1
           UNION SELECT p.rowid FROM subagents AS s
             JOIN records AS p ON p.id = s.provider_thread_id AND p.kind = 'provider_thread'
             WHERE s.thread_id = ?1)",
        [thread_id.as_str()],
    )?;
    provider_threads.sort_by(|a, b| {
        (a.first_run_ordinal.unwrap_or(0), text_of(&a.id))
            .cmp(&(b.first_run_ordinal.unwrap_or(0), text_of(&b.id)))
    });
    Ok(provider_threads)
}

pub fn provider_thread(
    conn: &Connection,
    provider_thread_id: &ProviderThreadId,
) -> Result<Option<OrchestrationV2ProviderThread>, Error> {
    record_of(conn, provider_thread_id.as_str(), rows::PROVIDER_THREAD)
}

/// By provider thread, then turn.
pub fn provider_turns(
    conn: &Connection,
    thread_id: &ThreadId,
) -> Result<Vec<OrchestrationV2ProviderTurn>, Error> {
    let mut turns: Vec<OrchestrationV2ProviderTurn> =
        records_of(conn, thread_id, rows::PROVIDER_TURN)?;
    turns.sort_by(|a, b| {
        (text_of(&a.provider_thread_id), a.ordinal)
            .cmp(&(text_of(&b.provider_thread_id), b.ordinal))
    });
    Ok(turns)
}

pub fn provider_turn(
    conn: &Connection,
    turn_id: &ProviderTurnId,
) -> Result<Option<OrchestrationV2ProviderTurn>, Error> {
    record_of(conn, turn_id.as_str(), rows::PROVIDER_TURN)
}

fn by_creation(requests: &mut [OrchestrationV2RuntimeRequest]) {
    requests.sort_by(|a, b| {
        (a.created_at.epoch_millis(), text_of(&a.id))
            .cmp(&(b.created_at.epoch_millis(), text_of(&b.id)))
    });
}

/// By creation time, then id.
pub fn runtime_requests(
    conn: &Connection,
    thread_id: &ThreadId,
) -> Result<Vec<OrchestrationV2RuntimeRequest>, Error> {
    let mut requests = records_of(conn, thread_id, rows::REQUEST)?;
    by_creation(&mut requests);
    Ok(requests)
}

pub fn pending_runtime_requests(
    conn: &Connection,
    thread_id: &ThreadId,
) -> Result<Vec<OrchestrationV2RuntimeRequest>, Error> {
    let mut requests = many(
        conn,
        rows::REQUEST,
        "SELECT body FROM records
         WHERE thread_id = ?1 AND kind = 'request' AND status = 'pending'",
        [thread_id.as_str()],
    )?;
    by_creation(&mut requests);
    Ok(requests)
}

/// By creation time, then id.
pub fn messages(
    conn: &Connection,
    thread_id: &ThreadId,
) -> Result<Vec<OrchestrationV2ConversationMessage>, Error> {
    many(
        conn,
        "message",
        "SELECT body FROM messages WHERE thread_id = ?1 ORDER BY created_at, id",
        [thread_id.as_str()],
    )
}

pub fn message(
    conn: &Connection,
    message_id: &MessageId,
) -> Result<Option<OrchestrationV2ConversationMessage>, Error> {
    one(
        conn,
        "message",
        "SELECT body FROM messages WHERE id = ?1",
        [message_id.as_str()],
    )
}

/// By id.
pub fn plans(
    conn: &Connection,
    thread_id: &ThreadId,
) -> Result<Vec<OrchestrationV2PlanArtifact>, Error> {
    many(
        conn,
        rows::PLAN,
        "SELECT body FROM records WHERE thread_id = ?1 AND kind = 'plan' ORDER BY id",
        [thread_id.as_str()],
    )
}

pub fn plan(
    conn: &Connection,
    plan_id: &PlanId,
) -> Result<Option<OrchestrationV2PlanArtifact>, Error> {
    record_of(conn, plan_id.as_str(), rows::PLAN)
}

/// By position.
pub fn turn_items(
    conn: &Connection,
    thread_id: &ThreadId,
) -> Result<Vec<OrchestrationV2TurnItem>, Error> {
    many(
        conn,
        "turn item",
        "SELECT body FROM items WHERE thread_id = ?1 ORDER BY ordinal, id",
        [thread_id.as_str()],
    )
}

/// Those pending, running or waiting, by position.
pub fn open_turn_items(
    conn: &Connection,
    thread_id: &ThreadId,
) -> Result<Vec<OrchestrationV2TurnItem>, Error> {
    many(
        conn,
        "turn item",
        "SELECT body FROM items
         WHERE thread_id = ?1 AND status IN ('pending', 'running', 'waiting')
         ORDER BY ordinal, id",
        [thread_id.as_str()],
    )
}

pub fn turn_item(
    conn: &Connection,
    item_id: &TurnItemId,
) -> Result<Option<OrchestrationV2TurnItem>, Error> {
    one(
        conn,
        "turn item",
        "SELECT body FROM items WHERE id = ?1",
        [item_id.as_str()],
    )
}

/// A thread that is not deleted, as a file restore's isolation check sees it.
#[derive(Debug, Clone)]
pub struct ThreadPlace {
    pub id: ThreadId,
    pub project_id: ProjectId,
    pub worktree: Option<String>,
    pub parent_id: Option<ThreadId>,
    pub subagent: bool,
}

/// Every thread that is not deleted, live ones first. Only a file restore reads them all.
pub fn thread_places(conn: &Connection) -> Result<Vec<ThreadPlace>, Error> {
    let mut statement = conn.prepare_cached(
        "SELECT id, project_id, worktree, parent_id,
                json_extract(body, '$.lineage.relationshipToParent') IS 'subagent'
         FROM threads WHERE deleted_at IS NULL
         ORDER BY archived_at IS NOT NULL, updated_at, id",
    )?;
    let mut rows = statement.query([])?;
    let mut places = Vec::new();
    while let Some(row) = rows.next()? {
        places.push(ThreadPlace {
            id: thread_id_at(row, 0)?,
            project_id: record_of_text(row.get(1)?)?,
            worktree: row.get(2)?,
            parent_id: row
                .get::<_, Option<String>>(3)?
                .map(record_of_text)
                .transpose()?,
            subagent: row.get(4)?,
        });
    }
    Ok(places)
}

fn record_of_text<T: serde::de::DeserializeOwned>(text: String) -> Result<T, Error> {
    serde_json::from_value(serde_json::Value::String(text)).map_err(|error| Error::StoredRecord {
        table: "threads",
        cause: error.to_string(),
    })
}

fn folders_by_thread(conn: &Connection, sql: &str) -> Result<Vec<(ThreadId, String)>, Error> {
    let mut statement = conn.prepare_cached(sql)?;
    let mut rows = statement.query([])?;
    let mut folders = Vec::new();
    while let Some(row) = rows.next()? {
        if let Some(cwd) = row.get::<_, Option<String>>(1)? {
            folders.push((thread_id_at(row, 0)?, cwd));
        }
    }
    Ok(folders)
}

/// The folder of every thread's checkpoint scopes, for a file restore's isolation check.
pub fn checkpoint_scope_cwds(conn: &Connection) -> Result<Vec<(ThreadId, String)>, Error> {
    folders_by_thread(
        conn,
        "SELECT thread_id, json_extract(body, '$.cwd') FROM records WHERE kind = 'scope'",
    )
}

/// The opening folder of every session that is not stopped and runs one thread at a time.
pub fn live_session_cwds(conn: &Connection) -> Result<Vec<(ThreadId, String)>, Error> {
    folders_by_thread(
        conn,
        "SELECT binding.thread_id, json_extract(session.body, '$.cwd')
         FROM provider_sessions AS session
         JOIN session_threads AS binding ON binding.session_id = session.id
         WHERE session.status <> 'stopped'
           AND json_extract(session.body,
                 '$.capabilities.sessions.supportsMultipleProviderThreadsPerSession') = 0",
    )
}

/// By position under the parent scope.
pub fn checkpoint_scopes(
    conn: &Connection,
    thread_id: &ThreadId,
) -> Result<Vec<OrchestrationV2CheckpointScope>, Error> {
    let mut scopes: Vec<OrchestrationV2CheckpointScope> = records_of(conn, thread_id, rows::SCOPE)?;
    scopes.sort_by(|a, b| {
        (a.ordinal_within_parent, text_of(&a.id)).cmp(&(b.ordinal_within_parent, text_of(&b.id)))
    });
    Ok(scopes)
}

/// By scope, then position in it.
pub fn checkpoints(
    conn: &Connection,
    thread_id: &ThreadId,
) -> Result<Vec<OrchestrationV2Checkpoint>, Error> {
    let mut checkpoints: Vec<OrchestrationV2Checkpoint> =
        records_of(conn, thread_id, rows::CHECKPOINT)?;
    checkpoints.sort_by(|a, b| {
        (text_of(&a.scope_id), a.ordinal_within_scope)
            .cmp(&(text_of(&b.scope_id), b.ordinal_within_scope))
    });
    Ok(checkpoints)
}

pub fn checkpoint(
    conn: &Connection,
    checkpoint_id: &CheckpointId,
) -> Result<Option<OrchestrationV2Checkpoint>, Error> {
    record_of(conn, checkpoint_id.as_str(), rows::CHECKPOINT)
}

pub fn runtime_request(
    conn: &Connection,
    request_id: &RuntimeRequestId,
) -> Result<Option<OrchestrationV2RuntimeRequest>, Error> {
    record_of(conn, request_id.as_str(), rows::REQUEST)
}

pub fn context_handoff(
    conn: &Connection,
    handoff_id: &ContextHandoffId,
) -> Result<Option<OrchestrationV2ContextHandoff>, Error> {
    record_of(conn, handoff_id.as_str(), rows::HANDOFF)
}

/// Whether a fork that is not deleted, directly or through further forks, shows this run.
pub fn run_shown_by_live_fork(
    conn: &Connection,
    thread_id: &ThreadId,
    run_id: &RunId,
) -> Result<bool, Error> {
    Ok(conn
        .prepare_cached(
            "WITH RECURSIVE showing (thread_id, deleted_at, through) AS (
               SELECT fork.id, fork.deleted_at, fork_run.ordinal
               FROM transfers AS t
               JOIN threads AS fork ON fork.id = t.target_thread_id
               JOIN runs AS fork_run ON fork_run.id = json_extract(fork.body, '$.forkedFrom.runId')
               WHERE t.source_thread_id = ?1 AND t.type = 'fork' AND fork_run.thread_id = ?1
                 AND json_extract(fork.body, '$.forkedFrom.type') = 'run'
                 AND json_extract(fork.body, '$.forkedFrom.threadId') = ?1
                 AND json_extract(fork.body, '$.lineage.sideChat') IS NOT 1
               UNION
               SELECT child.id, child.deleted_at, showing.through
               FROM showing
               JOIN transfers AS t ON t.source_thread_id = showing.thread_id AND t.type = 'fork'
               JOIN threads AS child ON child.id = t.target_thread_id
               WHERE json_extract(child.body, '$.forkedFrom.type') = 'run'
                 AND json_extract(child.body, '$.forkedFrom.threadId') = showing.thread_id
                 AND json_extract(child.body, '$.lineage.sideChat') IS NOT 1)
             SELECT EXISTS (
               SELECT 1 FROM runs WHERE id = ?2 AND thread_id = ?1 AND ordinal <=
                 (SELECT MAX(through) FROM showing WHERE deleted_at IS NULL))",
        )?
        .query_row([thread_id.as_str(), run_id.as_str()], |row| row.get(0))?)
}

/// In the order they were made.
pub fn context_handoffs(
    conn: &Connection,
    thread_id: &ThreadId,
) -> Result<Vec<OrchestrationV2ContextHandoff>, Error> {
    records_of(conn, thread_id, rows::HANDOFF)
}

/// With the thread as source or target.
pub fn context_transfers(
    conn: &Connection,
    thread_id: &ThreadId,
) -> Result<Vec<OrchestrationV2ContextTransfer>, Error> {
    many(
        conn,
        "context transfer",
        "SELECT body FROM transfers WHERE rowid IN (
           SELECT rowid FROM transfers WHERE source_thread_id = ?1
           UNION SELECT rowid FROM transfers WHERE target_thread_id = ?1)
         ORDER BY rowid",
        [thread_id.as_str()],
    )
}

/// Side chats and subagent threads.
pub fn child_threads(
    conn: &Connection,
    parent_id: &ThreadId,
) -> Result<Vec<OrchestrationV2AppThread>, Error> {
    many(
        conn,
        "thread",
        "SELECT body FROM threads WHERE parent_id = ?1 ORDER BY rowid",
        [parent_id.as_str()],
    )
}

/// Threads with unfinished work (`getRecoveryThreadIds`), the longest untouched first.
pub fn recovery_thread_ids(conn: &Connection) -> Result<Vec<ThreadId>, Error> {
    let mut statement = conn.prepare_cached(
        "SELECT id FROM threads WHERE deleted_at IS NULL AND id IN (
           SELECT thread_id FROM runs
             WHERE status IN ('queued', 'preparing', 'starting', 'running', 'waiting')
           UNION ALL SELECT thread_id FROM runs WHERE owes = 1
           UNION ALL SELECT thread_id FROM items
             WHERE status IN ('pending', 'running', 'waiting')
               AND type IN ('user_message', 'notification', 'command_execution', 'dynamic_tool',
                            'subagent')
           UNION ALL SELECT thread_id FROM records WHERE kind = 'request' AND status = 'pending'
           UNION ALL SELECT thread_id FROM records
             WHERE status IN ('pending', 'starting', 'running', 'waiting', 'active')
               AND kind IN ('provider_thread', 'node')
           UNION ALL SELECT thread_id FROM records WHERE pending = 1
           UNION ALL SELECT owner_thread FROM records
             WHERE owner_thread IS NOT NULL AND (status = 'active' OR pending = 1)
           UNION ALL SELECT b.thread_id FROM provider_sessions AS s
             JOIN session_threads AS b ON b.session_id = s.id
             WHERE s.status NOT IN ('stopped', 'error')
           UNION ALL SELECT thread_id FROM subagents
             WHERE status IN ('pending', 'running', 'waiting')
           UNION ALL SELECT child_thread_id FROM subagents WHERE owes = 1
           UNION ALL SELECT s.child_thread_id FROM subagents AS s
             WHERE s.child_thread_id IS NOT NULL AND NOT EXISTS (
               SELECT 1 FROM transfers AS t
               WHERE t.source_thread_id = s.child_thread_id AND t.type = 'subagent_result')
           UNION ALL SELECT thread_id FROM outbox WHERE status IN ('pending', 'running'))
         ORDER BY updated_at, id",
    )?;
    let mut found = statement.query([])?;
    let mut thread_ids = Vec::new();
    while let Some(row) = found.next()? {
        thread_ids.push(thread_id_at(row, 0)?);
    }
    Ok(thread_ids)
}

fn thread_id_at(row: &Row<'_>, column: usize) -> Result<ThreadId, Error> {
    ThreadId::new(row.get::<_, String>(column)?).map_err(|error| Error::StoredRecord {
        table: "thread",
        cause: error.to_string(),
    })
}

pub fn project(conn: &Connection, project_id: &ProjectId) -> Result<Option<ProjectRecord>, Error> {
    one(
        conn,
        "project",
        "SELECT body FROM projects WHERE id = ?1 AND deleted_at IS NULL",
        [project_id.as_str()],
    )
}

/// Those not deleted, oldest first.
pub fn projects(conn: &Connection) -> Result<Vec<ProjectRecord>, Error> {
    many(
        conn,
        "project",
        "SELECT body FROM projects WHERE deleted_at IS NULL ORDER BY created_at, id",
        [],
    )
}

pub fn receipt(conn: &Connection, command_id: &CommandId) -> Result<Option<CommandReceipt>, Error> {
    let invalid = |cause: String| Error::StoredRecord {
        table: "receipt",
        cause,
    };
    let found = conn
        .prepare_cached(
            "SELECT thread_id, project_id, type, accepted_at, result_seq, status, error
             FROM receipts WHERE command_id = ?1",
        )?
        .query_row([command_id.as_str()], |row| {
            Ok((
                row.get::<_, Option<String>>(0)?,
                row.get::<_, Option<String>>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, i64>(3)?,
                row.get::<_, i64>(4)?,
                row.get::<_, String>(5)?,
                row.get::<_, Option<String>>(6)?,
            ))
        })
        .optional()?;
    let Some((thread_id, project_id, command_type, accepted_at, result_sequence, status, error)) =
        found
    else {
        return Ok(None);
    };
    Ok(Some(CommandReceipt {
        command_id: command_id.clone(),
        thread_id: thread_id
            .map(ThreadId::new)
            .transpose()
            .map_err(|e| invalid(e.to_string()))?,
        project_id: project_id
            .map(ProjectId::new)
            .transpose()
            .map_err(|e| invalid(e.to_string()))?,
        command_type,
        accepted_at: rows::time(accepted_at)?,
        result_sequence: rows::unsigned(result_sequence),
        status: if status == "rejected" {
            ReceiptStatus::Rejected
        } else {
            ReceiptStatus::Accepted
        },
        error,
    }))
}

/// One row selected as `seq, command_id, body`.
fn stored_event(row: &Row<'_>) -> Result<StoredEvent, Error> {
    let command_id = row
        .get::<_, Option<String>>(1)?
        .map(CommandId::new)
        .transpose()
        .map_err(|error| Error::StoredRecord {
            table: "event",
            cause: error.to_string(),
        })?;
    Ok(StoredEvent {
        sequence: rows::unsigned(row.get(0)?),
        command_id,
        event: rows::decode("event", &row.get::<_, String>(2)?)?,
    })
}

fn stored_events(
    conn: &Connection,
    sql: &str,
    params: impl vanish_db::rusqlite::Params,
) -> Result<Vec<StoredEvent>, Error> {
    let mut statement = conn.prepare_cached(sql)?;
    let mut found = statement.query(params)?;
    let mut events = Vec::new();
    while let Some(row) = found.next()? {
        events.push(stored_event(row)?);
    }
    Ok(events)
}

pub fn events_by_command(
    conn: &Connection,
    command_id: &CommandId,
) -> Result<Vec<StoredEvent>, Error> {
    stored_events(
        conn,
        "SELECT seq, command_id, body FROM events
         WHERE command_id = ?1 AND thread_id IS NOT NULL ORDER BY seq",
        [command_id.as_str()],
    )
}

/// Zero when there is none.
pub fn latest_sequence(conn: &Connection, thread_id: Option<&ThreadId>) -> Result<u64, Error> {
    let found: Option<i64> = match thread_id {
        Some(thread_id) => conn
            .prepare_cached("SELECT MAX(seq) FROM events WHERE thread_id = ?1")?
            .query_row([thread_id.as_str()], |row| row.get(0))?,
        // The highest ever given out, so that pruning cannot take it back.
        None => conn
            .prepare_cached("SELECT seq FROM sqlite_sequence WHERE name = 'events'")?
            .query_row([], |row| row.get(0))
            .optional()?,
    };
    Ok(found.map_or(0, rows::unsigned))
}

/// In order.
pub fn events_after(
    conn: &Connection,
    thread_id: Option<&ThreadId>,
    after: u64,
    through: Option<u64>,
    limit: usize,
) -> Result<Vec<StoredEvent>, Error> {
    let through = through.map_or(i64::MAX, rows::int);
    let after = rows::int(after);
    let limit = i64::try_from(limit).unwrap_or(i64::MAX);
    match thread_id {
        Some(thread_id) => stored_events(
            conn,
            "SELECT seq, command_id, body FROM events
             WHERE thread_id = ?1 AND seq > ?2 AND seq <= ?3 ORDER BY seq LIMIT ?4",
            params![thread_id.as_str(), after, through, limit],
        ),
        None => stored_events(
            conn,
            "SELECT seq, command_id, body FROM events
             WHERE thread_id IS NOT NULL AND seq > ?1 AND seq <= ?2 ORDER BY seq LIMIT ?3",
            params![after, through, limit],
        ),
    }
}

/// Outbox rows of a query whose columns are [`outbox::COLUMNS`].
fn effects(
    conn: &Connection,
    clause: &str,
    params: impl vanish_db::rusqlite::Params,
) -> Result<Vec<Effect>, Error> {
    let mut statement =
        conn.prepare_cached(&format!("SELECT {} FROM outbox {clause}", outbox::COLUMNS))?;
    let mut found = statement.query(params)?;
    let mut effects = Vec::new();
    while let Some(row) = found.next()? {
        effects.push(outbox::effect_from_row(row)?);
    }
    Ok(effects)
}

pub fn effect(conn: &Connection, effect_id: &str) -> Result<Option<Effect>, Error> {
    Ok(effects(conn, "WHERE id = ?1", [effect_id])?.pop())
}

/// By creation time, then id.
pub fn effects_by_command(conn: &Connection, command_id: &CommandId) -> Result<Vec<Effect>, Error> {
    effects(
        conn,
        "WHERE command_id = ?1 ORDER BY created_at, id",
        [command_id.as_str()],
    )
}

/// Each message's first steer effect.
pub fn first_steers(
    conn: &Connection,
    thread_id: &ThreadId,
    message_ids: &[MessageId],
) -> Result<Vec<Effect>, Error> {
    let mut steers = Vec::new();
    for message_id in message_ids {
        steers.extend(effects(
            conn,
            "WHERE thread_id = ?1 AND type = 'provider-turn.steer'
               AND json_extract(body, '$.messageId') = ?2 ORDER BY rowid LIMIT 1",
            [thread_id.as_str(), message_id.as_str()],
        )?);
    }
    Ok(steers)
}

fn ids(
    conn: &Connection,
    sql: &str,
    params: impl vanish_db::rusqlite::Params,
) -> Result<Vec<String>, Error> {
    let mut statement = conn.prepare_cached(sql)?;
    let found = statement.query_map(params, |row| row.get(0))?;
    Ok(found.collect::<Result<_, _>>()?)
}

pub fn unsettled_steer_ids(
    conn: &Connection,
    thread_id: &ThreadId,
    message_id: Option<&MessageId>,
) -> Result<Vec<String>, Error> {
    ids(
        conn,
        "SELECT id FROM outbox
         WHERE thread_id = ?1 AND type = 'provider-turn.steer' AND status IN ('pending', 'running')
           AND (?2 IS NULL OR json_extract(body, '$.messageId') = ?2)
         ORDER BY rowid",
        params![thread_id.as_str(), message_id.map(|id| id.as_str())],
    )
}

/// The work of a thread that still waits or runs.
pub(super) fn open_effect_ids(
    conn: &Connection,
    thread_id: &ThreadId,
) -> Result<Vec<String>, Error> {
    ids(
        conn,
        "SELECT id FROM outbox WHERE thread_id = ?1 AND status IN ('pending', 'running')",
        [thread_id.as_str()],
    )
}

pub(super) fn unsettled_continuation_ids(
    conn: &Connection,
    thread_id: &ThreadId,
) -> Result<Vec<String>, Error> {
    ids(
        conn,
        "SELECT id FROM outbox
         WHERE thread_id = ?1 AND status IN ('pending', 'running')
           AND type = 'provider-runtime.continue'",
        [thread_id.as_str()],
    )
}

pub fn has_unsettled_checkpoint_capture(
    conn: &Connection,
    thread_id: &ThreadId,
) -> Result<bool, Error> {
    Ok(conn
        .prepare_cached(
            "SELECT EXISTS (SELECT 1 FROM outbox
               WHERE thread_id = ?1 AND status IN ('pending', 'running')
                 AND type = 'checkpoint.capture')",
        )?
        .query_row([thread_id.as_str()], |row| row.get(0))?)
}

pub fn next_claimable_at(
    conn: &Connection,
    options: &ClaimOptions,
    _now: DateTimeUtc,
) -> Result<Option<DateTimeUtc>, Error> {
    outbox::next_available_at(conn, options)
}

/// The effects of a lane that are marked running, except those this build cannot decode.
pub fn running_effects(conn: &Connection, lane: EffectLane) -> Result<Vec<Effect>, Error> {
    let mut statement = conn.prepare_cached(&format!(
        "SELECT {} FROM outbox INDEXED BY outbox_open WHERE status IN ('pending', 'running')
           AND status = 'running' AND lane = ?1 ORDER BY rowid",
        outbox::COLUMNS
    ))?;
    let mut found = statement.query([outbox::lane_name(lane)])?;
    let mut effects = Vec::new();
    while let Some(row) = found.next()? {
        effects.extend(outbox::effect_from_row(row).ok());
    }
    Ok(effects)
}

/// The key an imported thread is stored under.
pub(super) fn origin_key(origin: &ImportOrigin) -> String {
    format!("{}:{}", origin.driver.as_str(), origin.native_session_id)
}

/// The thread that holds this native session, imported or started here.
pub fn thread_by_native_session(
    conn: &Connection,
    origin: &ImportOrigin,
) -> Result<Option<ThreadId>, Error> {
    let imported = rows::text(
        conn,
        "SELECT id FROM threads WHERE origin = ?1 AND deleted_at IS NULL ORDER BY rowid LIMIT 1",
        [origin_key(origin)],
    )?;
    let found = match imported {
        Some(id) => Some(id),
        None => rows::text(
            conn,
            "SELECT t.id FROM records AS r JOIN threads AS t ON t.id = r.thread_id
             WHERE r.native_id = ?1 AND r.kind = 'provider_thread'
               AND json_extract(r.body, '$.driver') = ?2 AND t.deleted_at IS NULL
             ORDER BY r.rowid LIMIT 1",
            [origin.native_session_id.as_str(), origin.driver.as_str()],
        )?,
    };
    found
        .map(ThreadId::new)
        .transpose()
        .map_err(|error| Error::StoredRecord {
            table: "thread",
            cause: error.to_string(),
        })
}

/// What an import needs to know about a session it may hold already.
pub fn imported_chat(
    conn: &Connection,
    origin: &ImportOrigin,
) -> Result<Option<ImportedChat>, Error> {
    let Some(thread_id) = thread_by_native_session(conn, origin)? else {
        return Ok(None);
    };
    let (project_id, imported, ran_here): (String, Option<String>, bool) = conn
        .prepare_cached("SELECT project_id, origin_import, ran_here FROM threads WHERE id = ?1")?
        .query_row([thread_id.as_str()], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?))
        })?;
    let updated_at = imported
        .map(|body| rows::decode::<OrchestrationV2AppThread>("thread", &body))
        .transpose()?
        .map(|thread| thread.updated_at);
    Ok(Some(ImportedChat {
        thread_id,
        project_id: ProjectId::new(project_id).map_err(|error| Error::StoredRecord {
            table: "thread",
            cause: error.to_string(),
        })?,
        // One that was not imported was started here.
        ran_here: ran_here || updated_at.is_none(),
        updated_at,
    }))
}

/// Deleted threads that still have content, for a purge that had to wait.
pub fn unpurged_thread_ids(conn: &Connection) -> Result<Vec<ThreadId>, Error> {
    let mut statement = conn.prepare_cached(
        "SELECT id FROM threads WHERE deleted_at IS NOT NULL
           AND json_extract(body, '$.title') <> 'Deleted thread'",
    )?;
    let ids = statement
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    ids.into_iter()
        .map(|id| {
            ThreadId::new(id).map_err(|error| Error::StoredRecord {
                table: "thread",
                cause: error.to_string(),
            })
        })
        .collect()
}

/// True when the thread has to continue this session in a copy
/// ([`crate::model::ImportedThread::fork`]). A session of another program it is moved to is not
/// the imported one.
pub fn import_fork_pending(
    conn: &Connection,
    thread_id: &ThreadId,
    origin: &ImportOrigin,
) -> Result<bool, Error> {
    Ok(conn
        .prepare_cached("SELECT origin_fork AND origin IS ?2 FROM threads WHERE id = ?1")?
        .query_row([thread_id.as_str(), &origin_key(origin)], |row| row.get(0))
        .optional()?
        .unwrap_or(false))
}

/// The runs of a thread that have not ended, oldest first.
pub fn live_runs(
    conn: &Connection,
    thread_id: &ThreadId,
) -> Result<Vec<OrchestrationV2Run>, Error> {
    many(
        conn,
        "run",
        "SELECT body FROM runs WHERE thread_id = ?1
           AND status IN ('queued', 'preparing', 'starting', 'running', 'waiting')
         ORDER BY ordinal",
        [thread_id.as_str()],
    )
}

/// The tasks on other servers that are still followed: without a result, or with a stop to send.
pub fn open_remote_tasks(conn: &Connection) -> Result<Vec<(ThreadId, NodeId)>, Error> {
    let tasks: Vec<OrchestrationV2Subagent> = many(
        conn,
        "subagent",
        "SELECT body FROM subagents INDEXED BY subagents_remote
         WHERE remote = 1 AND (json_extract(body, '$.result') IS NULL
           OR json_extract(body, '$.remoteChild.stoppedThere') = 0
           OR (status IN ('cancelled', 'interrupted')
             AND json_extract(body, '$.remoteChild.stoppedThere') IS NULL))",
        [],
    )?;
    Ok(tasks
        .into_iter()
        .map(|task| (task.thread_id, task.id))
        .collect())
}

/// Whether a thread that held this native session was deleted, imported or started here. What
/// a purge leaves of it still says so.
pub fn session_was_deleted(conn: &Connection, origin: &ImportOrigin) -> Result<bool, Error> {
    Ok(conn
        .prepare_cached(
            "SELECT EXISTS (SELECT 1 FROM threads
               WHERE origin = ?1 AND deleted_at IS NOT NULL)
             OR EXISTS (SELECT 1 FROM records AS r JOIN threads AS t ON t.id = r.thread_id
               WHERE r.native_id = ?2 AND r.kind = 'provider_thread'
                 AND json_extract(r.body, '$.driver') = ?3 AND t.deleted_at IS NOT NULL)",
        )?
        .query_row(
            [
                &origin_key(origin),
                origin.native_session_id.as_str(),
                origin.driver.as_str(),
            ],
            |row| row.get(0),
        )?)
}
