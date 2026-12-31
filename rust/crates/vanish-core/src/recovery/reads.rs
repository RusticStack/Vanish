//! What recovery reads: which threads hold unfinished work, and of such a thread only that work.

use std::collections::{BTreeSet, HashMap, HashSet};

use serde::de::DeserializeOwned;
use vanish_contracts::{
    MessageId, NodeId, OrchestrationV2AppThread, OrchestrationV2ConversationMessage,
    OrchestrationV2ExecutionNode, OrchestrationV2ExecutionNodeKind as NodeKind,
    OrchestrationV2ProviderSession, OrchestrationV2ProviderThread, OrchestrationV2ProviderTurn,
    OrchestrationV2Run, OrchestrationV2RunAttempt, OrchestrationV2RunStatus as RunStatus,
    OrchestrationV2RuntimeRequest, OrchestrationV2Subagent,
    OrchestrationV2SubagentOrigin as Origin, OrchestrationV2TurnItem, RunId, RuntimeRequestId,
    ThreadId,
};
use vanish_db::rusqlite::{Connection, Params, params};

use crate::decide::items::TurnItemExt as _;
use crate::model::Error;
use crate::store::reads;

// SQLite uses a partial index only for a query that repeats the index's own condition.
macro_rules! live_run {
    () => {
        "status IN ('queued', 'preparing', 'starting', 'running', 'waiting')"
    };
}
macro_rules! open_item {
    () => {
        "status IN ('pending', 'running', 'waiting')"
    };
}
macro_rules! open_record {
    () => {
        "status IN ('pending', 'starting', 'running', 'waiting', 'active')"
    };
}
macro_rules! live_session {
    () => {
        "status NOT IN ('stopped', 'error')"
    };
}
macro_rules! background_type {
    () => {
        "type IN ('command_execution', 'dynamic_tool', 'subagent')"
    };
}
/// Provider threads that are active or have background tasks.
macro_rules! busy {
    () => {
        concat!(
            "SELECT id, thread_id, owner_thread FROM records WHERE rowid IN (
               SELECT rowid FROM records WHERE kind = 'provider_thread' AND ",
            open_record!(),
            " AND status = 'active'
               UNION ALL SELECT rowid FROM records WHERE pending = 1)"
        )
    };
}
/// Sessions a detach left without a thread keep their status; their row names the thread.
macro_rules! detached_sessions {
    () => {
        concat!(
            "SELECT s.thread_id FROM (SELECT id, thread_id FROM provider_sessions WHERE ",
            live_session!(),
            ") AS s WHERE s.thread_id IS NOT NULL
               AND NOT EXISTS (SELECT 1 FROM session_threads AS b WHERE b.session_id = s.id)"
        )
    };
}

/// Threads with anything a lost process left unfinished, oldest change first. A queue that is
/// already held has been through recovery.
pub(super) const UNFINISHED: &str = concat!(
    "WITH busy AS MATERIALIZED (",
    busy!(),
    ")
     SELECT id FROM threads WHERE deleted_at IS NULL AND id IN (
       SELECT thread_id FROM runs WHERE ",
    live_run!(),
    " AND (status <> 'queued' OR json_extract(body, '$.queueHeld') IS NOT 1)
       UNION ALL
       SELECT thread_id FROM records INDEXED BY records_asking
        WHERE kind = 'request' AND status = 'pending'
       UNION ALL
       -- One bound thread stops the session; its idle siblings are left alone.
       SELECT (SELECT b.thread_id FROM session_threads AS b JOIN threads AS t ON t.id = b.thread_id
               WHERE b.session_id = s.id AND t.deleted_at IS NULL ORDER BY b.thread_id LIMIT 1)
         FROM (SELECT id FROM provider_sessions WHERE ",
    live_session!(),
    ") AS s
       UNION ALL ",
    detached_sessions!(),
    "  UNION ALL SELECT thread_id FROM busy
       UNION ALL SELECT owner_thread FROM busy WHERE owner_thread IS NOT NULL
       UNION ALL
       -- A delegated task's provider thread belongs to its child thread.
       SELECT thread_id FROM subagents WHERE provider_thread_id IN (SELECT id FROM busy)
         AND json_extract(body, '$.origin') = 'provider_native'
       UNION ALL
       -- A native child thread has no run that would end its turn.
       SELECT thread_id FROM records INDEXED BY records_open WHERE kind = 'node' AND ",
    open_record!(),
    " AND run_id IS NULL AND json_extract(body, '$.kind') = 'root_turn'
         AND EXISTS (SELECT 1 FROM subagents AS task WHERE task.child_thread_id = records.thread_id)
       UNION ALL
       SELECT thread_id FROM subagents WHERE ",
    open_item!(),
    " AND json_extract(body, '$.origin') = 'provider_native'
       UNION ALL
       SELECT thread_id FROM items WHERE ",
    open_item!(),
    " AND ",
    background_type!(),
    " AND NOT EXISTS (SELECT 1 FROM runs WHERE runs.id = items.run_id
                         AND runs.status = 'rolled_back')
       UNION ALL
       SELECT thread_id FROM outbox WHERE status IN ('pending', 'running'))
     ORDER BY updated_at, id"
);

const SHARED: &str = concat!(
    "SELECT s.id, b.thread_id FROM provider_sessions AS s INDEXED BY provider_sessions_live
       CROSS JOIN session_threads AS b ON b.session_id = s.id
       WHERE s.",
    live_session!(),
    " AND EXISTS (SELECT 1 FROM session_threads WHERE session_id = s.id LIMIT 1 OFFSET 1)"
);

/// A session must not be stopped on disk until every sibling has decided whether to continue.
/// A thread can bind several sessions, so join their groups transitively.
pub(super) fn groups(conn: &Connection, size: usize) -> Result<Vec<Vec<ThreadId>>, Error> {
    let ids = thread_ids(conn, UNFINISHED)?;
    if ids.len() <= size {
        return Ok(if ids.is_empty() {
            Vec::new()
        } else {
            vec![ids]
        });
    }
    let mut groups: Vec<_> = (0..ids.len().div_ceil(size)).collect();
    let mut statement = conn.prepare_cached(SHARED)?;
    let mut rows = statement.query([])?;
    let mut first = HashMap::new();
    let positions: HashMap<_, _> = ids
        .iter()
        .enumerate()
        .map(|(i, id)| (id.as_str(), i / size))
        .collect();
    while let Some(row) = rows.next()? {
        let Some(&group) = positions.get(row.get::<_, String>(1)?.as_str()) else {
            continue;
        };
        let previous = *first.entry(row.get::<_, String>(0)?).or_insert(group);
        let a = root(&mut groups, previous);
        let b = root(&mut groups, group);
        groups[a.max(b)] = a.min(b);
    }
    let mut result = vec![Vec::new(); groups.len()];
    for (i, id) in ids.into_iter().enumerate() {
        result[root(&mut groups, i / size)].push(id);
    }
    result.retain(|group| !group.is_empty());
    Ok(result)
}

fn root(groups: &mut [usize], mut at: usize) -> usize {
    while groups[at] != at {
        groups[at] = groups[groups[at]];
        at = groups[at];
    }
    at
}

/// Threads whose session is live and has work of its own, and those whose continuation is still
/// starting.
pub(super) const CONTINUABLE: &str = concat!(
    "WITH working AS MATERIALIZED (
       SELECT thread_id FROM (",
    busy!(),
    ") UNION ALL SELECT thread_id FROM items WHERE ",
    open_item!(),
    " AND ",
    background_type!(),
    ")
     SELECT id FROM threads WHERE deleted_at IS NULL AND id IN (
       SELECT thread_id FROM (
         SELECT b.thread_id FROM (SELECT id FROM provider_sessions WHERE ",
    live_session!(),
    ") AS s JOIN session_threads AS b ON b.session_id = s.id
         UNION ALL ",
    detached_sessions!(),
    "  ) WHERE thread_id IN (SELECT thread_id FROM working)
       UNION ALL
       SELECT thread_id FROM runs WHERE ",
    live_run!(),
    " AND status = 'starting' AND json_extract(body, '$.restartContinuationOfRunId') IS NOT NULL)
     ORDER BY updated_at, id"
);

/// The threads one of the queries above names.
pub(super) fn thread_ids(conn: &Connection, sql: &str) -> Result<Vec<ThreadId>, Error> {
    let mut statement = conn.prepare_cached(sql)?;
    let mut rows = statement.query([])?;
    let mut ids = Vec::new();
    while let Some(row) = rows.next()? {
        ids.push(
            ThreadId::new(row.get::<_, String>(0)?).map_err(|error| Error::StoredRecord {
                table: "thread",
                cause: error.to_string(),
            })?,
        );
    }
    Ok(ids)
}

fn bodies<T: DeserializeOwned>(
    conn: &Connection,
    table: &'static str,
    sql: &str,
    params: impl Params,
) -> Result<Vec<T>, Error> {
    let mut statement = conn.prepare_cached(sql)?;
    let mut rows = statement.query(params)?;
    let mut found = Vec::new();
    while let Some(row) = rows.next()? {
        let body = row
            .get_ref(0)?
            .as_str()
            .map_err(vanish_db::rusqlite::Error::from)?;
        found.push(
            serde_json::from_str(body).map_err(|error| Error::StoredRecord {
                table,
                cause: error.to_string(),
            })?,
        );
    }
    Ok(found)
}

/// The unfinished work of one thread.
#[derive(Debug, Clone)]
pub(super) struct State {
    pub thread: OrchestrationV2AppThread,
    /// Live runs, the newest run, and the ended runs that lost work belongs to.
    pub runs: Vec<OrchestrationV2Run>,
    /// Of live runs.
    pub attempts: Vec<OrchestrationV2RunAttempt>,
    pub nodes: Vec<OrchestrationV2ExecutionNode>,
    pub subagents: Vec<OrchestrationV2Subagent>,
    pub sessions: Vec<OrchestrationV2ProviderSession>,
    pub provider_threads: Vec<OrchestrationV2ProviderThread>,
    pub provider_turns: Vec<OrchestrationV2ProviderTurn>,
    /// Pending ones.
    pub requests: Vec<OrchestrationV2RuntimeRequest>,
    /// Still streaming.
    pub messages: Vec<OrchestrationV2ConversationMessage>,
    pub items: Vec<OrchestrationV2TurnItem>,
}

const RUNS: &str = concat!(
    "SELECT body FROM runs WHERE rowid IN (
       SELECT rowid FROM runs WHERE thread_id = ?1 AND ",
    live_run!(),
    "  UNION SELECT rowid FROM (
         SELECT rowid FROM runs WHERE thread_id = ?1 ORDER BY ordinal DESC LIMIT 1)
       UNION SELECT (
           SELECT ended.rowid FROM runs AS ended
           WHERE ended.thread_id = ?1
             AND json_extract(ended.body, '$.providerThreadId') = roster.id
             AND ended.status NOT IN
               ('queued', 'preparing', 'starting', 'running', 'waiting', 'rolled_back')
             AND NOT (json_extract(ended.body, '$.startedAt') IS NULL
               AND json_extract(ended.body, '$.restartContinuationOfRunId') IS NULL)
           ORDER BY ended.completed_at IS NULL DESC, ended.completed_at DESC, ended.ordinal DESC
           LIMIT 1)
         FROM (SELECT id FROM records
               WHERE thread_id = ?1 AND pending = 1 AND kind = 'provider_thread') AS roster
       UNION SELECT runs.rowid
         FROM (SELECT DISTINCT run_id FROM items WHERE thread_id = ?1 AND ",
    open_item!(),
    " AND ",
    background_type!(),
    ") AS item JOIN runs ON runs.id = item.run_id WHERE runs.thread_id = ?1)
     ORDER BY ordinal"
);

const SESSIONS: &str = concat!(
    "SELECT body FROM provider_sessions WHERE id IN (
       SELECT session_id FROM session_threads WHERE thread_id = ?1
       UNION SELECT id FROM provider_sessions WHERE ",
    live_session!(),
    " AND thread_id = ?1
           AND NOT EXISTS (SELECT 1 FROM session_threads AS b
                           WHERE b.session_id = provider_sessions.id))
       AND (",
    live_session!(),
    "    OR id IN (
           SELECT json_extract(p.body, '$.providerSessionId')
           FROM (SELECT json_extract(body, '$.providerThreadId') AS id FROM runs
                 WHERE thread_id = ?1 AND ",
    live_run!(),
    "           ) AS used
           JOIN records AS p ON p.id = used.id AND p.kind = 'provider_thread'))
     ORDER BY updated_at, id"
);

const PROVIDER_THREADS: &str = concat!(
    "SELECT body FROM records WHERE rowid IN (
       SELECT rowid FROM records WHERE thread_id = ?1 AND kind = 'provider_thread'
       UNION SELECT rowid FROM records WHERE owner_thread = ?1
       UNION SELECT p.rowid FROM subagents AS s
         JOIN records AS p ON p.id = s.provider_thread_id AND p.kind = 'provider_thread'
         WHERE s.thread_id = ?1 AND json_extract(s.body, '$.origin') = 'provider_native')
       AND (status = 'active' OR pending = 1 OR id IN (
         SELECT json_extract(body, '$.providerThreadId') FROM runs WHERE thread_id = ?1 AND ",
    live_run!(),
    "    UNION ALL
         SELECT json_extract(body, '$.providerThreadId') FROM items WHERE thread_id = ?1 AND ",
    open_item!(),
    "    UNION ALL
         -- The run that waits for a native subagent runs on another provider thread than it.
         SELECT json_extract(runs.body, '$.providerThreadId')
         FROM (SELECT DISTINCT run_id FROM items WHERE thread_id = ?1 AND ",
    open_item!(),
    "         ) AS item JOIN runs ON runs.id = item.run_id))"
);

/// The conditions every query here uses, for the query plan test.
#[cfg(test)]
pub(super) const OF_THREAD: [(&str, &str); 4] = [
    ("shared sessions", SHARED),
    ("runs", RUNS),
    ("sessions", SESSIONS),
    ("provider threads", PROVIDER_THREADS),
];

pub(super) fn is_live(run: &OrchestrationV2Run) -> bool {
    run.status == RunStatus::Queued || crate::decide::thread_state::is_active_run(run)
}

/// An item that can outlive the turn that started it.
pub(super) fn is_background(item: &OrchestrationV2TurnItem) -> bool {
    matches!(
        item,
        OrchestrationV2TurnItem::CommandExecution(_)
            | OrchestrationV2TurnItem::DynamicTool(_)
            | OrchestrationV2TurnItem::Subagent(_)
    )
}

impl State {
    /// `None` when the thread is gone.
    pub fn read(conn: &Connection, thread_id: &ThreadId) -> Result<Option<Self>, Error> {
        let Some(thread) = reads::thread(conn, thread_id)? else {
            return Ok(None);
        };
        let of_thread = [thread_id.as_str()];
        let runs: Vec<OrchestrationV2Run> = bodies(conn, "run", RUNS, of_thread)?;
        let live: HashSet<&RunId> = runs
            .iter()
            .filter(|run| is_live(run))
            .map(|run| &run.id)
            .collect();
        let lives = |run_id: Option<&RunId>| run_id.is_some_and(|id| live.contains(id));

        let mut attempts: Vec<OrchestrationV2RunAttempt> = Vec::new();
        let mut messages: Vec<OrchestrationV2ConversationMessage> = Vec::new();
        if !live.is_empty() {
            attempts = bodies(
                conn,
                "attempt",
                concat!(
                    "SELECT body FROM records WHERE thread_id = ?1 AND kind = 'attempt'
                       AND run_id IN (SELECT id FROM runs WHERE thread_id = ?1 AND ",
                    live_run!(),
                    ")"
                ),
                of_thread,
            )?;
            attempts.sort_by(|a, b| {
                (&a.run_id, a.attempt_ordinal).cmp(&(&b.run_id, b.attempt_ordinal))
            });
            messages = bodies(
                conn,
                "message",
                concat!(
                    "SELECT body FROM messages WHERE thread_id = ?1
                       AND run_id IN (SELECT id FROM runs WHERE thread_id = ?1 AND ",
                    live_run!(),
                    ") AND json_extract(body, '$.streaming') = 1 ORDER BY created_at, id"
                ),
                of_thread,
            )?;
        }

        let requests = reads::pending_runtime_requests(conn, thread_id)?;
        let asked: HashSet<&NodeId> = requests.iter().map(|request| &request.node_id).collect();
        let open_items = reads::open_turn_items(conn, thread_id)?;
        let mut background_nodes: HashSet<&NodeId> = HashSet::new();
        let mut shown_subagents: HashSet<&NodeId> = HashSet::new();
        for item in open_items.iter().filter(|item| is_background(item)) {
            background_nodes.extend(item.item_node_id());
            if let OrchestrationV2TurnItem::Subagent(item) = item {
                shown_subagents.insert(&item.subagent_id);
            }
        }

        let mut subagents: Vec<OrchestrationV2Subagent> = bodies(
            conn,
            "subagent",
            concat!(
                "SELECT body FROM subagents WHERE thread_id = ?1 AND ",
                open_item!(),
                " UNION ALL SELECT body FROM subagents WHERE thread_id = ?1 AND status = 'idle'
                    AND json_extract(body, '$.parked') = 1"
            ),
            of_thread,
        )?;
        subagents.retain(|task| {
            task.origin == Origin::ProviderNative
                || lives(task.run_id.as_ref())
                || shown_subagents.contains(&task.id)
        });
        subagents.sort_by(|a, b| (a.started_at, &a.id).cmp(&(b.started_at, &b.id)));
        let native: HashSet<&NodeId> = subagents
            .iter()
            .filter(|task| task.origin == Origin::ProviderNative)
            .map(|task| &task.id)
            .collect();

        let mut nodes: Vec<OrchestrationV2ExecutionNode> = bodies(
            conn,
            "node",
            concat!(
                "SELECT body FROM records WHERE thread_id = ?1 AND kind = 'node' AND ",
                open_record!()
            ),
            of_thread,
        )?;
        nodes.retain(|node| {
            is_runless_root(node)
                || lives(node.run_id.as_ref())
                || asked.contains(&node.id)
                || background_nodes.contains(&node.id)
                || shown_subagents.contains(&node.id)
                || native.contains(&node.id)
        });
        nodes.sort_by(|a, b| (a.started_at, &a.id).cmp(&(b.started_at, &b.id)));
        let runless: HashSet<&NodeId> = nodes
            .iter()
            .filter(|node| is_runless_root(node))
            .map(|node| &node.id)
            .collect();

        let attempt_ids: HashSet<_> = attempts.iter().map(|attempt| &attempt.id).collect();
        let mut provider_turns: Vec<OrchestrationV2ProviderTurn> = bodies(
            conn,
            "provider turn",
            concat!(
                "SELECT body FROM records WHERE thread_id = ?1 AND kind = 'provider_turn' AND ",
                open_record!()
            ),
            of_thread,
        )?;
        provider_turns.retain(|turn| match &turn.run_attempt_id {
            Some(attempt) => attempt_ids.contains(attempt),
            None => runless.contains(&turn.node_id),
        });
        provider_turns.sort_by(|a, b| {
            (&a.provider_thread_id, a.ordinal).cmp(&(&b.provider_thread_id, b.ordinal))
        });

        let mut provider_threads: Vec<OrchestrationV2ProviderThread> =
            bodies(conn, "provider thread", PROVIDER_THREADS, of_thread)?;
        provider_threads.sort_by(|a, b| {
            (a.first_run_ordinal.unwrap_or(0), &a.id)
                .cmp(&(b.first_run_ordinal.unwrap_or(0), &b.id))
        });
        let sessions = bodies(conn, "provider session", SESSIONS, of_thread)?;

        let kept: Vec<bool> = open_items
            .iter()
            .map(|item| {
                let asks = |id: &RuntimeRequestId| requests.iter().any(|request| request.id == *id);
                lives(item.item_run_id())
                    || is_background(item)
                    || match item {
                        OrchestrationV2TurnItem::ApprovalRequest(item) => asks(&item.request_id),
                        OrchestrationV2TurnItem::UserInputRequest(item) => asks(&item.request_id),
                        _ => false,
                    }
                    || (item.item_run_id().is_none()
                        && item.item_node_id().is_some_and(|id| runless.contains(id)))
            })
            .collect();
        let items = open_items
            .iter()
            .zip(kept)
            .filter(|(_, kept)| *kept)
            .map(|(item, _)| item.clone())
            .collect();
        Ok(Some(Self {
            thread,
            attempts,
            nodes,
            subagents,
            sessions,
            provider_threads,
            provider_turns,
            requests,
            messages,
            items,
            runs,
        }))
    }
}

/// The turn of a native child thread.
fn is_runless_root(node: &OrchestrationV2ExecutionNode) -> bool {
    node.run_id.is_none() && node.kind == NodeKind::RootTurn
}

/// The runs of `run_ids` that any provider turn, open or ended, was started for.
pub(super) fn accepted_runs(
    conn: &Connection,
    run_ids: impl Iterator<Item = RunId>,
) -> Result<BTreeSet<RunId>, Error> {
    let mut statement = conn.prepare_cached(
        "SELECT EXISTS (SELECT 1 FROM records WHERE run_id = ?1 AND kind = 'provider_turn')",
    )?;
    let mut accepted = BTreeSet::new();
    for run_id in run_ids {
        if statement.query_row([run_id.as_str()], |row| row.get(0))? {
            accepted.insert(run_id);
        }
    }
    Ok(accepted)
}

/// The prompts of these runs, as shown in the transcript.
pub(super) fn prompts(
    conn: &Connection,
    run_ids: &[&RunId],
) -> Result<Vec<OrchestrationV2TurnItem>, Error> {
    let mut found = Vec::new();
    for run_id in run_ids {
        found.extend(bodies::<OrchestrationV2TurnItem>(
            conn,
            "turn item",
            "SELECT body FROM items WHERE run_id = ?1 AND type = 'user_message' ORDER BY ordinal",
            [run_id.as_str()],
        )?);
    }
    found.sort_by_key(|item| item.item_ordinal());
    Ok(found)
}

pub(super) fn messages(
    conn: &Connection,
    ids: impl Iterator<Item = MessageId>,
) -> Result<Vec<OrchestrationV2ConversationMessage>, Error> {
    let mut found = Vec::new();
    for id in ids {
        found.extend(reads::message(conn, &id)?);
    }
    Ok(found)
}

/// Whether a Stop of this run was recorded.
pub(super) fn stop_requested(conn: &Connection, run_id: &RunId) -> Result<bool, Error> {
    Ok(conn
        .prepare_cached(
            "SELECT EXISTS (SELECT 1 FROM items WHERE run_id = ?1
               AND type = 'run_interrupt_request' AND status = 'completed')",
        )?
        .query_row(params![run_id.as_str()], |row| row.get(0))?)
}
