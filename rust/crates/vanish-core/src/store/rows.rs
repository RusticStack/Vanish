//! Writing one record to its table: the columns SQL needs, and the contract JSON beside them.

use serde::Serialize;
use serde::de::DeserializeOwned;
use vanish_contracts::{
    DateTimeUtc, OrchestrationV2AppThread, OrchestrationV2Checkpoint,
    OrchestrationV2CheckpointScope, OrchestrationV2ContextHandoff, OrchestrationV2ContextTransfer,
    OrchestrationV2ConversationMessage, OrchestrationV2ExecutionNode, OrchestrationV2PlanArtifact,
    OrchestrationV2ProviderSession, OrchestrationV2ProviderThread, OrchestrationV2ProviderTurn,
    OrchestrationV2Run, OrchestrationV2RunAttempt, OrchestrationV2RuntimeRequest,
    OrchestrationV2Subagent, OrchestrationV2SubagentOrigin, OrchestrationV2TurnItem,
};
use vanish_db::rusqlite::{Connection, OptionalExtension as _, Params, params};

use super::growing;
use crate::model::{Error, ProjectRecord};

pub(super) const ATTEMPT: &str = "attempt";
pub(super) const NODE: &str = "node";
pub(super) const PROVIDER_THREAD: &str = "provider_thread";
pub(super) const PROVIDER_TURN: &str = "provider_turn";
pub(super) const REQUEST: &str = "request";
pub(super) const PLAN: &str = "plan";
pub(super) const SCOPE: &str = "scope";
pub(super) const CHECKPOINT: &str = "checkpoint";
pub(super) const HANDOFF: &str = "handoff";

pub(super) fn encode<T: Serialize + ?Sized>(
    table: &'static str,
    value: &T,
) -> Result<String, Error> {
    serde_json::to_string(value).map_err(|error| Error::StoredRecord {
        table,
        cause: error.to_string(),
    })
}

pub(crate) fn decode<T: DeserializeOwned>(table: &'static str, body: &str) -> Result<T, Error> {
    serde_json::from_str(body).map_err(|error| Error::StoredRecord {
        table,
        cause: error.to_string(),
    })
}

/// The first column of the first row, decoded.
pub(crate) fn one<T: DeserializeOwned>(
    conn: &Connection,
    table: &'static str,
    sql: &str,
    params: impl Params,
) -> Result<Option<T>, Error> {
    let mut statement = conn.prepare_cached(sql)?;
    let mut rows = statement.query(params)?;
    match rows.next()? {
        Some(row) => decode(
            table,
            row.get_ref(0)?
                .as_str()
                .map_err(vanish_db::rusqlite::Error::from)?,
        )
        .map(Some),
        None => Ok(None),
    }
}

/// The first column of every row, decoded.
pub(crate) fn many<T: DeserializeOwned>(
    conn: &Connection,
    table: &'static str,
    sql: &str,
    params: impl Params,
) -> Result<Vec<T>, Error> {
    let mut statement = conn.prepare_cached(sql)?;
    let mut rows = statement.query(params)?;
    let mut values = Vec::new();
    while let Some(row) = rows.next()? {
        let body = row
            .get_ref(0)?
            .as_str()
            .map_err(vanish_db::rusqlite::Error::from)?;
        values.push(decode(table, body)?);
    }
    Ok(values)
}

pub(super) fn text(
    conn: &Connection,
    sql: &str,
    params: impl Params,
) -> Result<Option<String>, Error> {
    Ok(conn
        .prepare_cached(sql)?
        .query_row(params, |row| row.get::<_, Option<String>>(0))
        .optional()?
        .flatten())
}

pub(super) fn execute(conn: &Connection, sql: &str, params: impl Params) -> Result<usize, Error> {
    Ok(conn.prepare_cached(sql)?.execute(params)?)
}

/// SQLite's integers are signed. No count here comes near their end.
pub(super) fn int(value: u64) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}

pub(super) fn unsigned(value: i64) -> u64 {
    u64::try_from(value).unwrap_or(0)
}

/// A time column.
pub(super) fn time(millis: i64) -> Result<DateTimeUtc, Error> {
    DateTimeUtc::from_epoch_millis(millis).map_err(|error| Error::StoredRecord {
        table: "time",
        cause: error.to_string(),
    })
}

fn millis(at: Option<DateTimeUtc>) -> Option<i64> {
    at.map(DateTimeUtc::epoch_millis)
}

pub(super) fn thread(conn: &Connection, thread: &OrchestrationV2AppThread) -> Result<(), Error> {
    execute(
        conn,
        "INSERT INTO threads (id, project_id, parent_id, root_id, archived_at, deleted_at,
           settled_at, worktree, updated_at, body)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
         ON CONFLICT (id) DO UPDATE SET project_id = ?2, parent_id = ?3, root_id = ?4,
           archived_at = ?5, deleted_at = ?6, settled_at = ?7, worktree = ?8, updated_at = ?9,
           body = ?10",
        params![
            thread.id.as_str(),
            thread.project_id.as_str(),
            thread
                .lineage
                .parent_thread_id
                .as_ref()
                .map(|id| id.as_str()),
            thread.lineage.root_thread_id.as_str(),
            millis(thread.archived_at),
            millis(thread.deleted_at),
            millis(thread.settled_at),
            thread.worktree_path,
            thread.updated_at.epoch_millis(),
            encode("thread", thread)?,
        ],
    )?;
    Ok(())
}

pub(super) fn run(conn: &Connection, run: &OrchestrationV2Run) -> Result<(), Error> {
    let owes = run
        .delegated_completion
        .as_ref()
        .is_some_and(|cohort| cohort.delivery.is_some());
    execute(
        conn,
        "INSERT INTO runs (id, thread_id, ordinal, status, completed_at, owes, body)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
         ON CONFLICT (id) DO UPDATE SET thread_id = ?2, ordinal = ?3, status = ?4,
           completed_at = ?5, owes = ?6, body = ?7",
        params![
            run.id.as_str(),
            run.thread_id.as_str(),
            int(run.ordinal),
            run.status.as_str(),
            millis(run.completed_at),
            owes,
            encode("run", run)?,
        ],
    )?;
    Ok(())
}

/// The columns every turn item has.
pub(super) struct ItemColumns<'a> {
    pub id: &'a str,
    pub thread_id: &'a str,
    pub ordinal: u64,
    pub run_id: Option<&'a str>,
    pub node_id: Option<&'a str>,
    pub kind: &'static str,
    pub status: &'static str,
}

macro_rules! any_item {
    ($item:expr, $inner:ident => $body:expr) => {
        match $item {
            OrchestrationV2TurnItem::Notification($inner) => $body,
            OrchestrationV2TurnItem::UserMessage($inner) => $body,
            OrchestrationV2TurnItem::AssistantMessage($inner) => $body,
            OrchestrationV2TurnItem::Reasoning($inner) => $body,
            OrchestrationV2TurnItem::ProposedPlan($inner) => $body,
            OrchestrationV2TurnItem::TodoList($inner) => $body,
            OrchestrationV2TurnItem::UserInputRequest($inner) => $body,
            OrchestrationV2TurnItem::FileChange($inner) => $body,
            OrchestrationV2TurnItem::CommandExecution($inner) => $body,
            OrchestrationV2TurnItem::FileSearch($inner) => $body,
            OrchestrationV2TurnItem::WebSearch($inner) => $body,
            OrchestrationV2TurnItem::ApprovalRequest($inner) => $body,
            OrchestrationV2TurnItem::Checkpoint($inner) => $body,
            OrchestrationV2TurnItem::RunInterruptRequest($inner) => $body,
            OrchestrationV2TurnItem::RunInterruptResult($inner) => $body,
            OrchestrationV2TurnItem::SystemNotice($inner) => $body,
            OrchestrationV2TurnItem::Error($inner) => $body,
            OrchestrationV2TurnItem::Compaction($inner) => $body,
            OrchestrationV2TurnItem::Handoff($inner) => $body,
            OrchestrationV2TurnItem::Fork($inner) => $body,
            OrchestrationV2TurnItem::ThreadCreated($inner) => $body,
            OrchestrationV2TurnItem::SecretRequest($inner) => $body,
            OrchestrationV2TurnItem::LinkRequest($inner) => $body,
            OrchestrationV2TurnItem::HandoffRequest($inner) => $body,
            OrchestrationV2TurnItem::Subagent($inner) => $body,
            OrchestrationV2TurnItem::DynamicTool($inner) => $body,
        }
    };
}

pub(super) fn item_columns(item: &OrchestrationV2TurnItem) -> ItemColumns<'_> {
    let kind = match item {
        OrchestrationV2TurnItem::Notification(_) => "notification",
        OrchestrationV2TurnItem::UserMessage(_) => "user_message",
        OrchestrationV2TurnItem::AssistantMessage(_) => "assistant_message",
        OrchestrationV2TurnItem::Reasoning(_) => "reasoning",
        OrchestrationV2TurnItem::ProposedPlan(_) => "proposed_plan",
        OrchestrationV2TurnItem::TodoList(_) => "todo_list",
        OrchestrationV2TurnItem::UserInputRequest(_) => "user_input_request",
        OrchestrationV2TurnItem::FileChange(_) => "file_change",
        OrchestrationV2TurnItem::CommandExecution(_) => "command_execution",
        OrchestrationV2TurnItem::FileSearch(_) => "file_search",
        OrchestrationV2TurnItem::WebSearch(_) => "web_search",
        OrchestrationV2TurnItem::ApprovalRequest(_) => "approval_request",
        OrchestrationV2TurnItem::Checkpoint(_) => "checkpoint",
        OrchestrationV2TurnItem::RunInterruptRequest(_) => "run_interrupt_request",
        OrchestrationV2TurnItem::RunInterruptResult(_) => "run_interrupt_result",
        OrchestrationV2TurnItem::SystemNotice(_) => "system_notice",
        OrchestrationV2TurnItem::Error(_) => "error",
        OrchestrationV2TurnItem::Compaction(_) => "compaction",
        OrchestrationV2TurnItem::Handoff(_) => "handoff",
        OrchestrationV2TurnItem::Fork(_) => "fork",
        OrchestrationV2TurnItem::ThreadCreated(_) => "thread_created",
        OrchestrationV2TurnItem::SecretRequest(_) => "secret_request",
        OrchestrationV2TurnItem::LinkRequest(_) => "link_request",
        OrchestrationV2TurnItem::HandoffRequest(_) => "handoff_request",
        OrchestrationV2TurnItem::Subagent(_) => "subagent",
        OrchestrationV2TurnItem::DynamicTool(_) => "dynamic_tool",
    };
    any_item!(item, i => ItemColumns {
        id: i.id.as_str(),
        thread_id: i.thread_id.as_str(),
        ordinal: i.ordinal,
        run_id: i.run_id.as_ref().map(|id| id.as_str()),
        node_id: i.node_id.as_ref().map(|id| id.as_str()),
        kind,
        status: i.status.as_str(),
    })
}

/// Takes the messages of thread `?1` out of the search index, before their rows go.
pub(super) const UNINDEX: [&str; 2] = [
    "DELETE FROM search WHERE rowid IN (SELECT row FROM messages WHERE thread_id = ?1)",
    "DELETE FROM search_cjk WHERE rowid IN (SELECT row FROM messages WHERE thread_id = ?1)",
];

pub(super) fn set_item_ordinal(item: &mut OrchestrationV2TurnItem, ordinal: u64) {
    any_item!(item, i => i.ordinal = ordinal);
}

/// Dynamic tool output the client renders in place (HTML, viewed images, delegated tasks, messages
/// to the user), so the work group around it never loads later.
fn is_inline_output(body: &str) -> bool {
    let body = body.to_ascii_lowercase();
    if ["htmlrender", "\"viewedimagepath\"", "sentmessage"]
        .iter()
        .any(|marker| body.contains(marker))
    {
        return true;
    }
    let Some(start) = body.find("\"toolname\":\"") else {
        return false;
    };
    // The names count with any one character between their words.
    let rest = &body.as_bytes()[start + "\"toolname\":\"".len()..];
    [["delegate", "task\""].as_slice(), &["send", "to", "user\""]]
        .iter()
        .any(|words| (0..rest.len()).any(|at| matches_words(&rest[at..], words)))
}

fn matches_words(mut text: &[u8], words: &[&str]) -> bool {
    for (index, word) in words.iter().enumerate() {
        if index > 0 {
            let Some((_, rest)) = text.split_first() else {
                return false;
            };
            text = rest;
        }
        let Some(rest) = text.strip_prefix(word.as_bytes()) else {
            return false;
        };
        text = rest;
    }
    true
}

pub(super) fn turn_item(conn: &Connection, item: &OrchestrationV2TurnItem) -> Result<(), Error> {
    let mut body = encode("turn item", item)?;
    let columns = item_columns(item);
    let inline = columns.kind == "dynamic_tool" && is_inline_output(&body);
    if growing::item_grows(item) {
        growing::pad(&mut body);
    }
    let params = params![
        columns.id,
        columns.thread_id,
        int(columns.ordinal),
        columns.run_id,
        columns.node_id,
        columns.kind,
        columns.status,
        inline,
        body,
    ];
    // SQLite writes the index of every column that is set, also of one that stays the same.
    let same_columns = execute(
        conn,
        "UPDATE items SET body = ?9
         WHERE id = ?1 AND thread_id = ?2 AND ordinal = ?3 AND run_id IS ?4 AND node_id IS ?5
           AND type = ?6 AND status = ?7 AND inline_output = ?8",
        params,
    )?;
    if same_columns == 0 {
        execute(
            conn,
            "INSERT INTO items (id, thread_id, ordinal, run_id, node_id, type, status,
               inline_output, body)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
             ON CONFLICT (id) DO UPDATE SET thread_id = ?2, ordinal = ?3, run_id = ?4,
               node_id = ?5, type = ?6, status = ?7, inline_output = ?8, body = ?9",
            params,
        )?;
    }
    execute(
        conn,
        "DELETE FROM positions WHERE thread_id = ?1 AND item_id = ?2",
        params![columns.thread_id, columns.id],
    )?;
    Ok(())
}

pub(super) fn message(
    conn: &Connection,
    message: &OrchestrationV2ConversationMessage,
) -> Result<(), Error> {
    let mut body = encode("message", message)?;
    if message.streaming {
        growing::pad(&mut body);
    }
    let params = params![
        message.id.as_str(),
        message.thread_id.as_str(),
        message.run_id.as_ref().map(|id| id.as_str()),
        message.created_at.epoch_millis(),
        body,
    ];
    let same_columns = execute(
        conn,
        "UPDATE messages SET body = ?5
         WHERE id = ?1 AND thread_id = ?2 AND run_id IS ?3 AND created_at = ?4",
        params,
    )?;
    if same_columns == 0 {
        execute(
            conn,
            "INSERT INTO messages (id, thread_id, run_id, created_at, body)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT (id) DO UPDATE SET thread_id = ?2, run_id = ?3, created_at = ?4,
               body = ?5",
            params,
        )?;
    }
    Ok(())
}

/// The columns of one row of `records`.
#[derive(Default)]
struct Record<'a> {
    thread_id: &'a str,
    id: &'a str,
    run_id: Option<&'a str>,
    status: Option<&'a str>,
    owner_id: Option<&'a str>,
    native_id: Option<&'a str>,
    pending: bool,
}

fn record<T: Serialize>(
    conn: &Connection,
    kind: &'static str,
    columns: &Record<'_>,
    value: &T,
) -> Result<(), Error> {
    execute(
        conn,
        "INSERT INTO records (thread_id, kind, id, run_id, status, owner_id, native_id, pending,
           body)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
         ON CONFLICT (id, kind) DO UPDATE SET thread_id = ?1, run_id = ?4, status = ?5,
           owner_id = ?6, native_id = ?7, pending = ?8, body = ?9",
        params![
            columns.thread_id,
            kind,
            columns.id,
            columns.run_id,
            columns.status,
            columns.owner_id,
            columns.native_id,
            columns.pending,
            encode(kind, value)?,
        ],
    )?;
    Ok(())
}

pub(super) fn attempt(
    conn: &Connection,
    thread_id: &str,
    attempt: &OrchestrationV2RunAttempt,
) -> Result<(), Error> {
    let columns = Record {
        thread_id,
        id: attempt.id.as_str(),
        run_id: Some(attempt.run_id.as_str()),
        status: Some(attempt.status.as_str()),
        ..Record::default()
    };
    record(conn, ATTEMPT, &columns, attempt)
}

pub(super) fn node(conn: &Connection, node: &OrchestrationV2ExecutionNode) -> Result<(), Error> {
    let columns = Record {
        thread_id: node.thread_id.as_str(),
        id: node.id.as_str(),
        run_id: node.run_id.as_ref().map(|id| id.as_str()),
        status: Some(node.status.as_str()),
        ..Record::default()
    };
    record(conn, NODE, &columns, node)?;
    // A provider thread may be written before the node that owns it.
    execute(
        conn,
        "UPDATE records SET owner_thread = ?2
         WHERE owner_id = ?1 AND kind = 'provider_thread' AND owner_thread IS NOT ?2",
        [node.id.as_str(), node.thread_id.as_str()],
    )?;
    Ok(())
}

pub(super) fn provider_thread(
    conn: &Connection,
    provider_thread: &OrchestrationV2ProviderThread,
) -> Result<(), Error> {
    let columns = Record {
        thread_id: provider_thread
            .app_thread_id
            .as_ref()
            .map_or("", |id| id.as_str()),
        id: provider_thread.id.as_str(),
        status: Some(provider_thread.status.as_str()),
        owner_id: provider_thread.owner_node_id.as_ref().map(|id| id.as_str()),
        native_id: provider_thread
            .native_thread_ref
            .as_ref()
            .and_then(|native| native.native_id.as_deref()),
        pending: !provider_thread.pending_background_tasks.is_empty(),
        run_id: None,
    };
    record(conn, PROVIDER_THREAD, &columns, provider_thread)?;
    if let Some(owner) = &provider_thread.owner_node_id {
        execute(
            conn,
            "UPDATE records SET owner_thread =
               (SELECT thread_id FROM records WHERE id = ?2 AND kind = 'node')
             WHERE id = ?1 AND kind = 'provider_thread'",
            [provider_thread.id.as_str(), owner.as_str()],
        )?;
    }
    Ok(())
}

pub(super) fn provider_turn(
    conn: &Connection,
    thread_id: &str,
    turn: &OrchestrationV2ProviderTurn,
) -> Result<(), Error> {
    let run_id = match &turn.run_attempt_id {
        Some(attempt_id) => text(
            conn,
            "SELECT run_id FROM records WHERE id = ?1 AND kind = 'attempt'",
            [attempt_id.as_str()],
        )?,
        None => None,
    };
    let columns = Record {
        thread_id,
        id: turn.id.as_str(),
        run_id: run_id.as_deref(),
        status: Some(turn.status.as_str()),
        owner_id: Some(turn.provider_thread_id.as_str()),
        ..Record::default()
    };
    record(conn, PROVIDER_TURN, &columns, turn)
}

pub(super) fn runtime_request(
    conn: &Connection,
    thread_id: &str,
    request: &OrchestrationV2RuntimeRequest,
) -> Result<(), Error> {
    let columns = Record {
        thread_id,
        id: request.id.as_str(),
        status: Some(request.status.as_str()),
        owner_id: Some(request.node_id.as_str()),
        ..Record::default()
    };
    record(conn, REQUEST, &columns, request)
}

pub(super) fn plan(conn: &Connection, plan: &OrchestrationV2PlanArtifact) -> Result<(), Error> {
    let (thread_id, id, run_id, status) = match plan {
        OrchestrationV2PlanArtifact::ProposedPlan(plan) => (
            &plan.thread_id,
            &plan.id,
            &plan.run_id,
            plan.status.as_str(),
        ),
        OrchestrationV2PlanArtifact::TodoList(plan) => (
            &plan.thread_id,
            &plan.id,
            &plan.run_id,
            plan.status.as_str(),
        ),
    };
    let columns = Record {
        thread_id: thread_id.as_str(),
        id: id.as_str(),
        run_id: run_id.as_ref().map(|id| id.as_str()),
        status: Some(status),
        ..Record::default()
    };
    record(conn, PLAN, &columns, plan)
}

pub(super) fn checkpoint_scope(
    conn: &Connection,
    scope: &OrchestrationV2CheckpointScope,
) -> Result<(), Error> {
    let columns = Record {
        thread_id: scope.thread_id.as_str(),
        id: scope.id.as_str(),
        run_id: scope.run_id.as_ref().map(|id| id.as_str()),
        ..Record::default()
    };
    record(conn, SCOPE, &columns, scope)
}

pub(super) fn checkpoint(
    conn: &Connection,
    checkpoint: &OrchestrationV2Checkpoint,
) -> Result<(), Error> {
    let columns = Record {
        thread_id: checkpoint.thread_id.as_str(),
        id: checkpoint.id.as_str(),
        run_id: checkpoint.run_id.as_ref().map(|id| id.as_str()),
        status: Some(checkpoint.status.as_str()),
        owner_id: Some(checkpoint.scope_id.as_str()),
        ..Record::default()
    };
    record(conn, CHECKPOINT, &columns, checkpoint)
}

pub(super) fn context_handoff(
    conn: &Connection,
    handoff: &OrchestrationV2ContextHandoff,
) -> Result<(), Error> {
    let columns = Record {
        thread_id: handoff.thread_id.as_str(),
        id: handoff.id.as_str(),
        run_id: Some(handoff.target_run_id.as_str()),
        status: Some(handoff.status.as_str()),
        ..Record::default()
    };
    record(conn, HANDOFF, &columns, handoff)
}

pub(super) fn subagent(conn: &Connection, task: &OrchestrationV2Subagent) -> Result<(), Error> {
    let delivery = task
        .completion_delivery
        .as_ref()
        .map(|delivery| delivery.state.as_str());
    let owes = task.origin == OrchestrationV2SubagentOrigin::AppOwned
        && task.child_thread_id.is_some()
        && task.result.is_none();
    execute(
        conn,
        "INSERT INTO subagents (id, thread_id, child_thread_id, run_id, status, delivery,
           provider_thread_id, remote, owes, body)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
         ON CONFLICT (id) DO UPDATE SET thread_id = ?2, child_thread_id = ?3, run_id = ?4,
           status = ?5, delivery = ?6, provider_thread_id = ?7, remote = ?8, owes = ?9,
           body = ?10",
        params![
            task.id.as_str(),
            task.thread_id.as_str(),
            task.child_thread_id.as_ref().map(|id| id.as_str()),
            task.run_id.as_ref().map(|id| id.as_str()),
            task.status.as_str(),
            delivery,
            task.provider_thread_id.as_ref().map(|id| id.as_str()),
            task.remote_child.is_some(),
            owes,
            encode("subagent", task)?,
        ],
    )?;
    Ok(())
}

pub(super) fn context_transfer(
    conn: &Connection,
    transfer: &OrchestrationV2ContextTransfer,
) -> Result<(), Error> {
    execute(
        conn,
        "INSERT INTO transfers (id, source_thread_id, target_thread_id, target_run_id, type,
           status, body)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
         ON CONFLICT (id) DO UPDATE SET source_thread_id = ?2, target_thread_id = ?3,
           target_run_id = ?4, type = ?5, status = ?6, body = ?7",
        params![
            transfer.id.as_str(),
            transfer.source_thread_id.as_str(),
            transfer.target_thread_id.as_str(),
            transfer.target_run_id.as_ref().map(|id| id.as_str()),
            transfer.r#type.as_str(),
            transfer.status.as_str(),
            encode("context transfer", transfer)?,
        ],
    )?;
    Ok(())
}

pub(super) fn provider_session(
    conn: &Connection,
    thread_id: Option<&str>,
    session: &OrchestrationV2ProviderSession,
) -> Result<(), Error> {
    execute(
        conn,
        "INSERT INTO provider_sessions (id, status, updated_at, body, thread_id)
         VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT (id) DO UPDATE SET status = ?2, updated_at = ?3, body = ?4,
           thread_id = COALESCE(?5, thread_id)",
        params![
            session.id.as_str(),
            session.status.as_str(),
            session.updated_at.epoch_millis(),
            encode("provider session", session)?,
            thread_id,
        ],
    )?;
    Ok(())
}

pub(super) fn bind_session(
    conn: &Connection,
    session_id: &str,
    thread_id: &str,
) -> Result<(), Error> {
    execute(
        conn,
        "INSERT OR IGNORE INTO session_threads (session_id, thread_id) VALUES (?1, ?2)",
        [session_id, thread_id],
    )?;
    Ok(())
}

pub(super) fn project(conn: &Connection, project: &ProjectRecord) -> Result<(), Error> {
    execute(
        conn,
        "INSERT INTO projects (id, workspace_root, created_at, deleted_at, body)
         VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT (id) DO UPDATE SET workspace_root = ?2, created_at = ?3, deleted_at = ?4,
           body = ?5",
        params![
            project.project_id.as_str(),
            project.workspace_root,
            project.created_at.epoch_millis(),
            millis(project.deleted_at),
            encode("project", project)?,
        ],
    )?;
    Ok(())
}
