//! The shell row of a thread (`ProjectionStore.ts`, `threadShellFromProjection`), derived from
//! narrow indexed reads so that a long chat costs what a short one does.

use serde_json::{Map, Value, json};
use vanish_contracts::{
    DateTimeUtc, OrchestrationV2Actor, OrchestrationV2AppThread,
    OrchestrationV2ConversationMessage, OrchestrationV2CreationSource,
    OrchestrationV2ExecutionNode, OrchestrationV2NotificationSource,
    OrchestrationV2PendingBackgroundTask, OrchestrationV2ProviderSession,
    OrchestrationV2ProviderThread, OrchestrationV2Run, OrchestrationV2RuntimeRequest,
    OrchestrationV2Subagent, OrchestrationV2ThreadShell, OrchestrationV2TurnItem as TurnItem,
    ThreadId,
};
use vanish_db::rusqlite::{Connection, Params, params};

use super::tool;
use crate::model::Error;
use crate::store::{decode, many, one};

/// The first row `keep` accepts, decoding no further than that.
pub(crate) fn first<T: serde::de::DeserializeOwned>(
    conn: &Connection,
    table: &'static str,
    sql: &str,
    params: impl Params,
    mut keep: impl FnMut(&T) -> Result<bool, Error>,
) -> Result<Option<T>, Error> {
    let mut statement = conn.prepare_cached(sql)?;
    let mut rows = statement.query(params)?;
    while let Some(row) = rows.next()? {
        let body = row
            .get_ref(0)?
            .as_str()
            .map_err(vanish_db::rusqlite::Error::from)?;
        let value: T = decode(table, body)?;
        if keep(&value)? {
            return Ok(Some(value));
        }
    }
    Ok(None)
}

fn count(conn: &Connection, sql: &str, params: impl Params) -> Result<u64, Error> {
    let found: i64 = conn
        .prepare_cached(sql)?
        .query_row(params, |row| row.get(0))?;
    Ok(u64::try_from(found).unwrap_or(0))
}

/// `/compact` sent by the server itself while the thread was idle.
pub(crate) fn is_idle_compaction(message: &OrchestrationV2ConversationMessage) -> bool {
    message.role.as_str() == "user"
        && message.text.trim().eq_ignore_ascii_case("/compact")
        && message.attachments.is_empty()
        && (message.idle_compaction.is_some()
            || (message.created_by == OrchestrationV2Actor::Agent
                && message.creation_source == OrchestrationV2CreationSource::Server))
}

fn user_message(
    conn: &Connection,
    run: &OrchestrationV2Run,
) -> Result<Option<OrchestrationV2ConversationMessage>, Error> {
    one(
        conn,
        "message",
        "SELECT body FROM messages WHERE id = ?1",
        [run.user_message_id.as_str()],
    )
}

fn items_of_run(conn: &Connection, run: &str, kind: &str) -> Result<Vec<TurnItem>, Error> {
    many(
        conn,
        "item",
        "SELECT body FROM items WHERE run_id = ?1 AND type = ?2 ORDER BY ordinal",
        [run, kind],
    )
}

/// A compaction the server ran by itself, which never shows as the thread's latest run.
fn is_silent(conn: &Connection, run: &OrchestrationV2Run) -> Result<bool, Error> {
    if run.status.as_str() == "failed" {
        return Ok(false);
    }
    if !user_message(conn, run)?.is_some_and(|message| is_idle_compaction(&message)) {
        return Ok(false);
    }
    Ok(!items_of_run(conn, run.id.as_str(), "compaction")?
        .iter()
        .any(|item| matches!(item, TurnItem::Compaction(c) if c.status.as_str() == "failed")))
}

fn never_started_cancelled(run: &OrchestrationV2Run) -> bool {
    run.status.as_str() == "cancelled" && run.started_at.is_none()
}

/// A queued message cancelled after the run before it had already moved on.
fn outlived_before_start(conn: &Connection, run: &OrchestrationV2Run) -> Result<bool, Error> {
    let Some(completed) = run.completed_at.filter(|_| never_started_cancelled(run)) else {
        return Ok(false);
    };
    let found = first::<OrchestrationV2Run>(
        conn,
        "run",
        "SELECT body FROM runs WHERE thread_id = ?1 AND ordinal < ?2 AND status <> 'queued'
           AND (completed_at IS NULL OR completed_at >= ?3)
         ORDER BY ordinal DESC",
        params![
            run.thread_id.as_str(),
            i64::try_from(run.ordinal).unwrap_or(i64::MAX),
            completed.epoch_millis()
        ],
        |earlier| Ok(!is_silent(conn, earlier)?),
    )?;
    Ok(found.is_some())
}

/// The run the thread is shown by.
pub(crate) fn presented_run(
    conn: &Connection,
    thread_id: &ThreadId,
) -> Result<Option<OrchestrationV2Run>, Error> {
    first(
        conn,
        "run",
        "SELECT body FROM runs WHERE thread_id = ?1 ORDER BY ordinal DESC",
        [thread_id.as_str()],
        |run: &OrchestrationV2Run| {
            Ok(
                !(run.status.as_str() == "queued" && run.queue_held == Some(true))
                    && !outlived_before_start(conn, run)?
                    && !is_silent(conn, run)?,
            )
        },
    )
}

/// The latest run that got as far as executing, by when it ended.
fn latest_executed_run(
    conn: &Connection,
    thread_id: &ThreadId,
) -> Result<Option<OrchestrationV2Run>, Error> {
    let executed = |run: &OrchestrationV2Run| Ok(!never_started_cancelled(run));
    let open = first(
        conn,
        "run",
        "SELECT body FROM runs WHERE thread_id = ?1 AND completed_at IS NULL AND status <> 'queued'
         ORDER BY ordinal DESC",
        [thread_id.as_str()],
        executed,
    )?;
    if open.is_some() {
        return Ok(open);
    }
    first(
        conn,
        "run",
        "SELECT body FROM runs
         WHERE thread_id = ?1 AND completed_at IS NOT NULL AND status <> 'queued'
         ORDER BY completed_at DESC, ordinal DESC",
        [thread_id.as_str()],
        executed,
    )
}

struct Failure {
    last_error: Option<String>,
    class: Option<vanish_contracts::OrchestrationV2ProviderFailureClass>,
    code: Option<String>,
    reset_at: Option<String>,
}

fn failure_summary(
    conn: &Connection,
    run: Option<&OrchestrationV2Run>,
    session_error: Option<&str>,
) -> Result<Failure, Error> {
    let item = match run.filter(|run| run.status.as_str() == "failed") {
        Some(run) => items_of_run(conn, run.id.as_str(), "error")?
            .into_iter()
            .filter_map(|item| match item {
                TurnItem::Error(error)
                    if error.status.as_str() == "failed" && error.node_id == run.root_node_id =>
                {
                    Some(error)
                }
                _ => None,
            })
            .max_by(|a, b| {
                (a.updated_at, a.ordinal, a.id.as_str()).cmp(&(
                    b.updated_at,
                    b.ordinal,
                    b.id.as_str(),
                ))
            }),
        None => None,
    };
    let failure = item.map(|item| item.failure);
    // A session error that says something else is newer than the failure.
    let current = failure
        .as_ref()
        .filter(|failure| session_error.is_none_or(|error| error == failure.message));
    Ok(Failure {
        last_error: session_error
            .map(str::to_owned)
            .or_else(|| failure.as_ref().map(|failure| failure.message.clone())),
        class: current.map(|failure| failure.class),
        code: current.and_then(|failure| failure.code.clone()),
        reset_at: current
            .filter(|failure| failure.class.as_str() == "usage_limit")
            .and_then(|failure| failure.reset_at.clone().flatten()),
    })
}

/// The newest session of the thread's own provider instance.
fn session_error(
    conn: &Connection,
    thread: &OrchestrationV2AppThread,
) -> Result<Option<String>, Error> {
    let session = first(
        conn,
        "provider session",
        "SELECT s.body FROM session_threads t JOIN provider_sessions s ON s.id = t.session_id
         WHERE t.thread_id = ?1 ORDER BY s.updated_at DESC, s.id DESC",
        [thread.id.as_str()],
        |session: &OrchestrationV2ProviderSession| {
            Ok(session.provider_instance_id == thread.provider_instance_id)
        },
    )?;
    Ok(session.and_then(|session| session.last_error))
}

/// Updated times of the latest message of the user's side and of the latest one they wrote.
fn latest_user_messages(
    conn: &Connection,
    thread_id: &ThreadId,
) -> Result<(Option<DateTimeUtc>, Option<DateTimeUtc>), Error> {
    let mut latest = None;
    let authored = first(
        conn,
        "message",
        "SELECT body FROM messages
         WHERE thread_id = ?1 AND json_extract(body, '$.role') = 'user'
         ORDER BY json_extract(body, '$.updatedAt') DESC, id DESC",
        [thread_id.as_str()],
        |message: &OrchestrationV2ConversationMessage| {
            if is_idle_compaction(message) {
                return Ok(false);
            }
            latest.get_or_insert(message.updated_at);
            Ok(message.created_by == OrchestrationV2Actor::User
                && message.scheduled_task_id.is_none())
        },
    )?;
    Ok((latest, authored.map(|message| message.updated_at)))
}

fn is_background_wake(conn: &Connection, run: &OrchestrationV2Run) -> Result<bool, Error> {
    let Some(message) = user_message(conn, run)? else {
        return Ok(false);
    };
    let woken = message.delegated_completion.is_none()
        && message.notification.as_ref().is_some_and(|notification| {
            notification.outcome.as_str() == "updated"
                && matches!(
                    notification.source,
                    OrchestrationV2NotificationSource::BackgroundTask
                        | OrchestrationV2NotificationSource::Command(_)
                        | OrchestrationV2NotificationSource::Monitor(_)
                )
        });
    if !woken {
        return Ok(false);
    }
    let written = first(
        conn,
        "message",
        "SELECT body FROM messages WHERE run_id = ?1",
        [run.id.as_str()],
        |message: &OrchestrationV2ConversationMessage| {
            Ok(message.created_by == OrchestrationV2Actor::User)
        },
    )?;
    Ok(written.is_none())
}

/// A scheduled run that ended without saying anything.
fn is_quiet(conn: &Connection, run: &OrchestrationV2Run) -> Result<bool, Error> {
    if run.status.as_str() != "completed" || run.output.is_some() {
        return Ok(false);
    }
    if user_message(conn, run)?.is_none_or(|message| message.scheduled_task_id.is_none()) {
        return Ok(false);
    }
    let said = first(
        conn,
        "message",
        "SELECT body FROM messages WHERE run_id = ?1",
        [run.id.as_str()],
        |message: &OrchestrationV2ConversationMessage| {
            Ok(message.id != run.user_message_id
                && (!message.text.trim().is_empty() || !message.attachments.is_empty()))
        },
    )?;
    if said.is_some() {
        return Ok(false);
    }
    Ok(!items_of_run(conn, run.id.as_str(), "dynamic_tool")?
        .iter()
        .any(|item| match item {
            TurnItem::DynamicTool(call) => {
                call.status.as_str() == "completed"
                    && tool::is_tool_reply(call.tool_name.as_deref(), call.output.as_ref())
            }
            _ => false,
        }))
}

fn is_stopped(conn: &Connection, run: &OrchestrationV2Run) -> Result<bool, Error> {
    Ok(
        items_of_run(conn, run.id.as_str(), "run_interrupt_request")?
            .iter()
            .any(|item| super::items::any_item!(item, i => i.status.as_str() != "cancelled")),
    )
}

/// Whether a completed run is no news: the user stopped it, a scheduled run had nothing to say,
/// or a monitor woke the agent and will wake it again.
pub(crate) fn is_unattended(
    conn: &Connection,
    run: &OrchestrationV2Run,
    shell: &OrchestrationV2ThreadShell,
) -> Result<bool, Error> {
    let watches = shell.pending_background_tasks.iter().any(|task| {
        matches!(task, OrchestrationV2PendingBackgroundTask::Monitor(task)
            if !task.task_id.starts_with("pull-request-watch:"))
    });
    Ok((watches && is_background_wake(conn, run)?)
        || is_quiet(conn, run)?
        || is_stopped(conn, run)?)
}

fn live_runs(conn: &Connection, thread_id: &ThreadId) -> Result<Vec<OrchestrationV2Run>, Error> {
    many(
        conn,
        "run",
        "SELECT body FROM runs WHERE thread_id = ?1
           AND status IN ('queued', 'preparing', 'starting', 'running', 'waiting')
         ORDER BY ordinal",
        [thread_id.as_str()],
    )
}

fn run_is(conn: &Connection, run: Option<&str>, status: &str) -> Result<bool, Error> {
    let Some(run) = run else {
        return Ok(false);
    };
    Ok(count(
        conn,
        "SELECT COUNT(*) FROM runs WHERE id = ?1 AND status = ?2",
        [run, status],
    )? > 0)
}

/// Work a provider does in a subagent thread without a run of its own.
fn runless_work(
    conn: &Connection,
    thread: &OrchestrationV2AppThread,
) -> Result<Option<OrchestrationV2ExecutionNode>, Error> {
    let subagent = thread
        .lineage
        .relationship_to_parent
        .is_some_and(|relation| relation.as_str() == "subagent");
    if thread.creation_source != OrchestrationV2CreationSource::Provider || !subagent {
        return Ok(None);
    }
    let nodes: Vec<OrchestrationV2ExecutionNode> = many(
        conn,
        "node",
        "SELECT body FROM records WHERE thread_id = ?1 AND kind = 'node'
           AND status IN ('pending', 'starting', 'running', 'waiting', 'active')
           AND run_id IS NULL",
        [thread.id.as_str()],
    )?;
    Ok(nodes
        .into_iter()
        .filter(|node| {
            node.kind.as_str() == "root_turn"
                && matches!(
                    node.status.as_str(),
                    "pending" | "starting" | "running" | "waiting"
                )
        })
        .max_by(|a, b| (a.started_at, a.id.as_str()).cmp(&(b.started_at, b.id.as_str()))))
}

/// A card only the user can answer that still waits: a secret, or a link.
fn waiting_card(
    conn: &Connection,
    thread_id: &ThreadId,
    open: &[TurnItem],
    authored: Option<DateTimeUtc>,
) -> Result<Option<Value>, Error> {
    // The last changed; a secret before a link, then the higher id.
    let mut best: Option<((DateTimeUtc, bool, &str), Value)> = None;
    for item in open {
        let (id, node, run, status, started, updated) = match item {
            TurnItem::SecretRequest(i) => (
                &i.id,
                &i.node_id,
                &i.run_id,
                i.status,
                i.started_at,
                i.updated_at,
            ),
            TurnItem::LinkRequest(i) => (
                &i.id,
                &i.node_id,
                &i.run_id,
                i.status,
                i.started_at,
                i.updated_at,
            ),
            _ => continue,
        };
        if status.as_str() != "waiting" || node.is_none() {
            continue;
        }
        let asked = started.unwrap_or(updated);
        let asks = match item {
            TurnItem::SecretRequest(_) => match run {
                Some(run) => {
                    count(
                        conn,
                        "SELECT COUNT(*) FROM runs WHERE id = ?1
                           AND status IN ('preparing', 'starting', 'running', 'waiting')",
                        [run.as_str()],
                    )? > 0
                }
                None => false,
            },
            _ => {
                let moved_on = first(
                    conn,
                    "run",
                    "SELECT body FROM runs WHERE thread_id = ?1 AND status = 'completed'
                     ORDER BY ordinal DESC",
                    [thread_id.as_str()],
                    |later: &OrchestrationV2Run| {
                        Ok(later.requested_at > asked && !is_silent(conn, later)?)
                    },
                )?;
                moved_on.is_none() && authored.is_none_or(|authored| authored <= asked)
            }
        };
        let order = (
            updated,
            matches!(item, TurnItem::SecretRequest(_)),
            id.as_str(),
        );
        if asks && best.as_ref().is_none_or(|(newest, _)| order > *newest) {
            let summary = json!({
                "id": id,
                "kind": "user_input",
                "createdAt": asked,
                "blocking": true,
                "userOnly": true,
            });
            best = Some((order, summary));
        }
    }
    Ok(best.map(|(_, summary)| summary))
}

fn pending_request(
    conn: &Connection,
    thread_id: &ThreadId,
    open: &[TurnItem],
    authored: Option<DateTimeUtc>,
) -> Result<Option<Value>, Error> {
    let requests: Vec<OrchestrationV2RuntimeRequest> = many(
        conn,
        "runtime request",
        "SELECT body FROM records WHERE thread_id = ?1 AND kind = 'request' AND status = 'pending'",
        [thread_id.as_str()],
    )?;
    // Approvals before questions, then the newest.
    let pending = requests.into_iter().min_by(|a, b| {
        let key = |request: &OrchestrationV2RuntimeRequest| request.kind.as_str() == "user_input";
        key(a)
            .cmp(&key(b))
            .then_with(|| (b.created_at, b.id.as_str()).cmp(&(a.created_at, a.id.as_str())))
    });
    let user_input = pending
        .as_ref()
        .is_none_or(|request| request.kind.as_str() == "user_input");
    let summary = pending.as_ref().map(|request| {
        let message = matches!(
            request.response_capability,
            vanish_contracts::OrchestrationV2RuntimeRequestResponseCapability::Message(_)
        );
        json!({
            "id": request.id,
            "kind": request.kind,
            "createdAt": request.created_at,
            "blocking": !message,
        })
    });
    if !user_input {
        return Ok(summary);
    }
    let Some(card) = waiting_card(conn, thread_id, open, authored)? else {
        return Ok(summary);
    };
    let created = |summary: &Value| {
        summary
            .get("createdAt")
            .and_then(|at| serde_json::from_value::<DateTimeUtc>(at.clone()).ok())
    };
    Ok(match &summary {
        Some(summary_value) if created(&card) < created(summary_value) => summary,
        _ => Some(card),
    })
}

struct Work {
    pending: Vec<Value>,
    running_subagents: u64,
}

/// A turn item as far as pending background work reads it.
struct PendingItem {
    item: TurnItem,
    /// A delegated result the parent has not been given yet.
    owed: bool,
}

fn text_of(value: &Value) -> Option<&str> {
    value.as_str()
}

fn item_json(item: &TurnItem) -> Result<Value, Error> {
    serde_json::to_value(item).map_err(|error| Error::StoredRecord {
        table: "item",
        cause: error.to_string(),
    })
}

/// Items still working after their run, and delegated results the parent is still owed.
fn pending_items(
    conn: &Connection,
    thread_id: &ThreadId,
    open: &[TurnItem],
) -> Result<Vec<PendingItem>, Error> {
    let items = open
        .iter()
        .filter(|item| {
            matches!(
                item,
                TurnItem::CommandExecution(_) | TurnItem::DynamicTool(_) | TurnItem::Subagent(_)
            )
        })
        .cloned();
    let mut found = Vec::new();
    for item in items {
        let run = super::items::any_item!(&item, i => i.run_id.clone());
        if !run_is(conn, run.as_ref().map(|run| run.as_str()), "rolled_back")? {
            found.push(PendingItem { item, owed: false });
        }
    }
    let delivered: Vec<OrchestrationV2Subagent> = many(
        conn,
        "subagent",
        "SELECT body FROM subagents WHERE thread_id = ?1 AND delivery IN ('claimed', 'pending')
           AND status NOT IN ('pending', 'starting', 'running', 'waiting', 'idle')",
        [thread_id.as_str()],
    )?;
    for task in delivered {
        if task.origin.as_str() != "app_owned" {
            continue;
        }
        let Some(run_id) = &task.run_id else { continue };
        let run: Option<OrchestrationV2Run> = one(
            conn,
            "run",
            "SELECT body FROM runs WHERE id = ?1",
            [run_id.as_str()],
        )?;
        let owed = run.is_some_and(|run| {
            run.status.as_str() != "rolled_back"
                && run.delegated_completion.is_some_and(|cohort| {
                    cohort.disposition.as_str() == "open" && cohort.delivery.is_some()
                })
        });
        if !owed {
            continue;
        }
        let row: Option<TurnItem> = first(
            conn,
            "item",
            "SELECT body FROM items WHERE run_id = ?1 AND type = 'subagent' ORDER BY ordinal",
            [run_id.as_str()],
            |item: &TurnItem| {
                Ok(matches!(item, TurnItem::Subagent(row)
                    if row.node_id.as_ref() == Some(&task.id)
                        && !matches!(row.status.as_str(), "pending" | "running" | "waiting" | "idle")))
            },
        )?;
        if let Some(mut item) = row {
            if let TurnItem::Subagent(row) = &mut item {
                row.status = vanish_contracts::OrchestrationV2TurnItemStatus::Waiting;
            }
            found.push(PendingItem { item, owed: true });
        }
    }
    found.sort_by_key(|pending| super::items::any_item!(&pending.item, i => i.ordinal));
    Ok(found)
}

struct Candidate {
    value: Map<String, Value>,
    subagent: bool,
    /// The child a task without a thread here runs in, on another environment.
    remote: Option<String>,
}

fn owning_instance(conn: &Connection, item: &TurnItem) -> Result<Option<Value>, Error> {
    let thread = super::items::any_item!(item, i => i.provider_thread_id.clone());
    let Some(thread) = thread else {
        return Ok(None);
    };
    let thread: Option<OrchestrationV2ProviderThread> = one(
        conn,
        "provider thread",
        "SELECT body FROM records WHERE id = ?1 AND kind = 'provider_thread'",
        [thread.as_str()],
    )?;
    Ok(thread.map(|thread| json!(thread.provider_instance_id)))
}

fn remote_key(item: &Value) -> Option<String> {
    let remote = item.get("remoteChild")?;
    Some(format!(
        "{}:{}",
        text_of(remote.get("environmentId")?)?,
        text_of(remote.get("threadId")?)?
    ))
}

fn description_of(item: &Value) -> Option<String> {
    let kind = item.get("type").and_then(Value::as_str)?;
    let trimmed = |key: &str| {
        item.get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .map(str::to_owned)
    };
    trimmed("title").or_else(|| match kind {
        "command_execution" => trimmed("input"),
        "dynamic_tool" => trimmed("toolName"),
        "subagent" => trimmed("prompt"),
        _ => None,
    })
}

fn native_task_id(item: &Value) -> Option<String> {
    let field = |key: &str| item.get(key).and_then(Value::as_str);
    if field("type") == Some("subagent")
        && field("origin") == Some("app_owned")
        && let Some(id) = field("subagentId").filter(|id| !id.is_empty())
    {
        return Some(id.to_owned());
    }
    item.get("nativeItemRef")
        .and_then(|reference| reference.get("nativeId"))
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty())
        .or_else(|| field("id"))
        .map(str::to_owned)
}

fn watch_tasks(pull_requests: &[Value]) -> Vec<Map<String, Value>> {
    pull_requests
        .iter()
        .filter_map(|link| {
            let watch = link.get("watch")?;
            if link.get("source").and_then(Value::as_str) == Some("stack-dismissed") {
                return None;
            }
            let number = link.get("number").and_then(Value::as_u64)?;
            let host = link.get("host").and_then(Value::as_str)?.to_lowercase();
            let repository = link
                .get("repository")
                .and_then(Value::as_str)?
                .to_lowercase();
            let quiet = watch.get("checksPending") == Some(&Value::Bool(false))
                && watch.get("until").and_then(Value::as_str) != Some("merged")
                && link
                    .get("snapshot")
                    .and_then(|snapshot| snapshot.get("state"))
                    .and_then(Value::as_str)
                    != Some("merged");
            let mut task = Map::new();
            task.insert(
                "taskId".to_owned(),
                format!("pull-request-watch:{host}/{repository}#{number}").into(),
            );
            task.insert(
                "description".to_owned(),
                format!("Watching pull request #{number}").into(),
            );
            task.insert("kind".to_owned(), "monitor".into());
            if !quiet {
                task.insert("awaited".to_owned(), true.into());
            }
            Some(task)
        })
        .collect()
}

/// What a thread's background work looks like once its run has ended
/// (`orchestrationV2PendingBackgroundWork.ts`).
#[expect(
    clippy::too_many_lines,
    reason = "one derivation, in the order of the original"
)]
fn background_work(
    conn: &Connection,
    thread: &OrchestrationV2AppThread,
    latest_run: Option<&OrchestrationV2Run>,
    has_active_run: bool,
    open: &[TurnItem],
    pull_requests: &[Value],
) -> Result<Work, Error> {
    let status = latest_run.map(|run| run.status.as_str());
    if status == Some("rolled_back") {
        return Ok(Work {
            pending: watch_tasks(pull_requests)
                .into_iter()
                .map(Value::Object)
                .collect(),
            running_subagents: 0,
        });
    }

    let threads: Vec<OrchestrationV2ProviderThread> = match &thread.active_provider_thread_id {
        Some(active) => many(
            conn,
            "provider thread",
            "SELECT body FROM records
             WHERE id = ?1 AND kind = 'provider_thread' AND thread_id = ?2 AND pending = 1",
            [active.as_str(), thread.id.as_str()],
        )?,
        None => many(
            conn,
            "provider thread",
            "SELECT body FROM records
             WHERE thread_id = ?1 AND pending = 1 AND kind = 'provider_thread' ORDER BY rowid",
            [thread.id.as_str()],
        )?,
    };
    let items = pending_items(conn, &thread.id, open)?
        .into_iter()
        .filter(|pending| {
            !matches!(&pending.item, TurnItem::DynamicTool(call)
                if call.input.get("persistent") == Some(&Value::Bool(true)))
        })
        .collect::<Vec<_>>();

    let mut order: Vec<String> = Vec::new();
    let mut tasks: std::collections::HashMap<String, Candidate> = std::collections::HashMap::new();
    // Subagents by task, with the child each one runs in.
    let mut agents: indexmap::IndexMap<String, Option<String>> = indexmap::IndexMap::new();
    for provider in &threads {
        for task in &provider.pending_background_tasks {
            let Ok(Value::Object(mut value)) = serde_json::to_value(task) else {
                continue;
            };
            let Some(id) = value
                .get("taskId")
                .and_then(Value::as_str)
                .map(str::to_owned)
            else {
                continue;
            };
            if id.is_empty() {
                continue;
            }
            let subagent = value.get("kind").and_then(Value::as_str) == Some("subagent");
            let child = value
                .get("childThreadId")
                .and_then(Value::as_str)
                .map(str::to_owned);
            if subagent {
                let entry = agents.entry(id.clone()).or_insert_with(|| child.clone());
                if entry.is_none() {
                    entry.clone_from(&child);
                }
            }
            if let Some(existing) = tasks.get_mut(&id) {
                if existing.subagent
                    && subagent
                    && !existing.value.contains_key("childThreadId")
                    && let Some(child) = child
                {
                    existing
                        .value
                        .insert("childThreadId".to_owned(), child.into());
                }
                continue;
            }
            let description = value
                .get("description")
                .and_then(Value::as_str)
                .map(|text| text.trim().to_owned());
            value.remove("description");
            if let Some(description) = description.filter(|text| !text.is_empty()) {
                value.insert("description".to_owned(), description.into());
            }
            if subagent {
                value.insert(
                    "providerInstanceId".to_owned(),
                    json!(provider.provider_instance_id),
                );
            }
            order.push(id.clone());
            tasks.insert(
                id,
                Candidate {
                    value,
                    subagent,
                    remote: None,
                },
            );
        }
    }

    for pending in &items {
        let item = item_json(&pending.item)?;
        let Some(id) = native_task_id(&item) else {
            continue;
        };
        let subagent = matches!(pending.item, TurnItem::Subagent(_));
        let child = item
            .get("childThreadId")
            .and_then(Value::as_str)
            .map(str::to_owned);
        let remote = remote_key(&item);
        if subagent && !pending.owed {
            let key = child.clone().or_else(|| remote.clone());
            let entry = agents.entry(id.clone()).or_insert_with(|| key.clone());
            if entry.is_none() {
                entry.clone_from(&key);
            }
        }
        if let Some(existing) = tasks.get_mut(&id) {
            if existing.subagent
                && subagent
                && !existing.value.contains_key("childThreadId")
                && existing.remote.is_none()
            {
                match child {
                    Some(child) => {
                        existing
                            .value
                            .insert("childThreadId".to_owned(), child.into());
                    }
                    None => existing.remote = remote,
                }
            }
            continue;
        }
        let mut value = Map::new();
        value.insert("taskId".to_owned(), id.clone().into());
        if let Some(run) = item.get("runId").filter(|run| !run.is_null()) {
            value.insert("runId".to_owned(), run.clone());
        }
        if let Some(description) = description_of(&item) {
            value.insert("description".to_owned(), description.into());
        }
        let item_id = item.get("id").and_then(Value::as_str).unwrap_or_default();
        let native = item
            .get("nativeItemRef")
            .and_then(|reference| reference.get("nativeId"))
            .and_then(Value::as_str)
            .filter(|native| !native.is_empty())
            .unwrap_or(item_id);
        if id != native {
            value.insert("nativeItemId".to_owned(), item_id.into());
        }
        let kind = match &pending.item {
            TurnItem::Subagent(_) => "subagent",
            TurnItem::CommandExecution(command) if command.monitor == Some(true) => "monitor",
            TurnItem::CommandExecution(_) => "command",
            _ => "background_task",
        };
        value.insert("kind".to_owned(), kind.into());
        if subagent {
            // An owed delivery holds completion, not the provider instance's access.
            if !pending.owed
                && let Some(instance) = owning_instance(conn, &pending.item)?
            {
                value.insert("providerInstanceId".to_owned(), instance);
            }
            if let Some(child) = &child {
                value.insert("childThreadId".to_owned(), child.clone().into());
            }
        }
        order.push(id.clone());
        tasks.insert(
            id,
            Candidate {
                value,
                subagent,
                remote: remote.filter(|_| child.is_none()),
            },
        );
    }

    let mut running_subagents = 0;
    let mut seen = std::collections::HashSet::new();
    for child in agents.values() {
        if child
            .as_ref()
            .is_none_or(|child| seen.insert(child.clone()))
        {
            running_subagents += 1;
        }
    }

    // The list only shows once no run is active and the last one is over.
    let listed = !has_active_run
        && matches!(
            status,
            None | Some("cancelled" | "completed" | "failed" | "interrupted" | "waiting")
        );
    if !listed {
        return Ok(Work {
            pending: Vec::new(),
            running_subagents,
        });
    }
    if status.is_none() {
        return Ok(Work {
            pending: watch_tasks(pull_requests)
                .into_iter()
                .map(Value::Object)
                .collect(),
            running_subagents,
        });
    }
    for task in watch_tasks(pull_requests) {
        let Some(id) = task
            .get("taskId")
            .and_then(Value::as_str)
            .map(str::to_owned)
        else {
            continue;
        };
        if !tasks.contains_key(&id) {
            order.push(id.clone());
        }
        tasks.insert(
            id,
            Candidate {
                value: task,
                subagent: false,
                remote: None,
            },
        );
    }
    let mut children = std::collections::HashSet::new();
    let pending = order
        .iter()
        .filter_map(|id| tasks.remove(id))
        .filter(|task| {
            if !task.subagent {
                return true;
            }
            let child = task
                .value
                .get("childThreadId")
                .and_then(Value::as_str)
                .map(str::to_owned)
                .or_else(|| task.remote.clone());
            child.is_none_or(|child| children.insert(child))
        })
        .map(|task| Value::Object(task.value))
        .collect();
    Ok(Work {
        pending,
        running_subagents,
    })
}

/// Whether the running turn does nothing but wait for another thread.
fn blocked_on_thread_wait(active: Option<&OrchestrationV2Run>, open: &[TurnItem]) -> bool {
    let Some(active) = active.filter(|run| run.status.as_str() == "running") else {
        return false;
    };
    let mut waits = false;
    for item in open {
        let (run, status) = super::items::any_item!(item, i => (i.run_id.as_ref(), i.status));
        let executes = matches!(
            item,
            TurnItem::CommandExecution(_)
                | TurnItem::DynamicTool(_)
                | TurnItem::Subagent(_)
                | TurnItem::FileChange(_)
                | TurnItem::FileSearch(_)
                | TurnItem::WebSearch(_)
                | TurnItem::Compaction(_)
        );
        if run != Some(&active.id) || !executes || !matches!(status.as_str(), "running" | "waiting")
        {
            continue;
        }
        match item {
            // App owned rows track the child, including the one a blocking delegate waits for.
            TurnItem::Subagent(task) if task.origin.as_str() == "app_owned" => {}
            TurnItem::DynamicTool(call) => {
                let waiting = match tool::vanish_tool(call.tool_name.as_deref()) {
                    Some("vanish_thread_wait") => true,
                    Some("delegate_task") => {
                        call.input.get("mode").and_then(Value::as_str) == Some("wait")
                    }
                    _ => false,
                };
                if !waiting {
                    return false;
                }
                waits = true;
            }
            _ => return false,
        }
    }
    waits
}

/// How many items the thread itself shows: not the rewound ones, nor queued input still held.
fn own_item_count(conn: &Connection, thread_id: &ThreadId) -> Result<u64, Error> {
    // An item counts once its run exists. Grouped, so that the run is looked up once per turn.
    let all = count(
        conn,
        "SELECT COALESCE(SUM(n), 0) FROM
           (SELECT run_id, COUNT(*) AS n FROM items WHERE thread_id = ?1 GROUP BY run_id) g
         WHERE g.run_id IS NULL OR EXISTS (SELECT 1 FROM runs WHERE id = g.run_id)",
        [thread_id.as_str()],
    )?;
    let rolled_back = count(
        conn,
        // Runs outermost: few were rewound, and a long thread has thousands of items.
        "SELECT COUNT(*) FROM runs r CROSS JOIN items i ON i.run_id = r.id
         WHERE r.thread_id = ?1 AND r.status = 'rolled_back' AND i.thread_id = ?1",
        [thread_id.as_str()],
    )?;
    let mut held = 0;
    let waiting: Vec<OrchestrationV2Run> = many(
        conn,
        "run",
        "SELECT body FROM runs WHERE thread_id = ?1 AND status IN ('queued', 'cancelled')",
        [thread_id.as_str()],
    )?;
    for run in waiting {
        if run.status.as_str() != "queued" && run.started_at.is_some() {
            continue;
        }
        held += items_of_run(conn, run.id.as_str(), "user_message")?
            .iter()
            .filter(|item| {
                matches!(item, TurnItem::UserMessage(message)
                    if message.input_intent.as_str() == "queued_turn")
            })
            .count() as u64;
    }
    Ok(all.saturating_sub(rolled_back + held))
}

/// The items a fork of a run shows from the threads before it, with its marker.
fn inherited_count(
    conn: &Connection,
    thread: &OrchestrationV2AppThread,
    seen: &mut Vec<ThreadId>,
) -> Result<u64, Error> {
    let Some(vanish_contracts::OrchestrationV2AppThreadForkedFrom::Run(fork)) = &thread.forked_from
    else {
        return Ok(0);
    };
    if thread.lineage.side_chat == Some(true) || seen.contains(&thread.id) {
        return Ok(0);
    }
    seen.push(thread.id.clone());
    let Some(source) = crate::store::reads::thread(conn, &fork.thread_id)? else {
        return Ok(0);
    };
    let marker = 1;
    let cut: Option<OrchestrationV2Run> = one(
        conn,
        "run",
        "SELECT body FROM runs WHERE id = ?1 AND thread_id = ?2",
        [fork.run_id.as_str(), source.id.as_str()],
    )?;
    // The marker stands even if the run it was cut from is not there.
    let Some(cut) = cut else {
        return Ok(marker + inherited_count(conn, &source, seen)?);
    };
    // Runless history exists only in a thread imported from before runs.
    let mut inherited = if source
        .history_origin
        .is_some_and(|o| o.as_str() == "v1_import")
    {
        count(
            conn,
            "SELECT COUNT(*) FROM items WHERE thread_id = ?1 AND run_id IS NULL",
            [source.id.as_str()],
        )?
    } else {
        0
    };
    let membership = fork_runs(conn, &thread.id)?;
    let runs: Vec<OrchestrationV2Run> = many(
        conn,
        "run",
        "SELECT body FROM runs WHERE thread_id = ?1 AND ordinal <= ?2 ORDER BY ordinal",
        params![
            source.id.as_str(),
            i64::try_from(cut.ordinal).unwrap_or(i64::MAX)
        ],
    )?;
    for run in runs {
        let member = match &membership {
            Some(members) => members.iter().any(|id| id == run.id.as_str()),
            None => {
                !(run.status.as_str() == "rolled_back"
                    && run.completed_at.is_some_and(|at| at < thread.created_at))
            }
        };
        if !member {
            continue;
        }
        let mut items = count(
            conn,
            "SELECT COUNT(*) FROM items WHERE run_id = ?1",
            [run.id.as_str()],
        )?;
        let held = match run.status.as_str() {
            "queued" => true,
            "cancelled" => run.started_at.is_none(),
            "rolled_back" => {
                run.started_at.is_none()
                    && count(
                        conn,
                        "SELECT COUNT(*) FROM records WHERE run_id = ?1 AND kind = 'attempt'
                           AND status = 'cancelled'",
                        [run.id.as_str()],
                    )? > 0
            }
            _ => false,
        };
        if held {
            let inputs = items_of_run(conn, run.id.as_str(), "user_message")?
                .iter()
                .filter(|item| {
                    matches!(item, TurnItem::UserMessage(message)
                        if message.input_intent.as_str() == "queued_turn")
                })
                .count() as u64;
            items = items.saturating_sub(inputs);
        }
        inherited += items;
    }
    Ok(marker + inherited + inherited_count(conn, &source, seen)?)
}

/// The source runs a fork was made with.
pub(crate) fn fork_runs(conn: &Connection, fork: &ThreadId) -> Result<Option<Vec<String>>, Error> {
    let stored = conn
        .prepare_cached("SELECT fork_runs FROM threads WHERE id = ?1")?
        .query_map([fork.as_str()], |row| row.get::<_, Option<String>>(0))?
        .next()
        .transpose()?
        .flatten();
    stored.map(|text| decode("thread", &text)).transpose()
}

/// The thread's pull request links, standing in for one stored before there was a list.
pub(crate) fn pull_requests(thread: &OrchestrationV2AppThread) -> Result<Vec<Value>, Error> {
    let encode = |error: serde_json::Error| Error::StoredRecord {
        table: "thread",
        cause: error.to_string(),
    };
    if let Some(links) = &thread.pull_requests {
        return links
            .iter()
            .map(|link| serde_json::to_value(link).map_err(encode))
            .collect();
    }
    let Some(Some(linked)) = &thread.linked_pull_request else {
        return Ok(Vec::new());
    };
    let linked = serde_json::to_value(linked).map_err(encode)?;
    let url = linked
        .get("url")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let host = url.split_once("://").map_or("unknown", |(_, rest)| {
        rest.split(['/', '?', '#']).next().unwrap_or("unknown")
    });
    let repository = linked
        .get("repository")
        .and_then(Value::as_str)
        .unwrap_or_default();
    Ok(vec![json!({
        "host": host.to_lowercase(),
        "repository": repository.trim().to_lowercase(),
        "number": linked.get("number"),
        "url": url,
        "source": "manual",
        "linkedAt": "1970-01-01T00:00:00.000Z",
        "snapshot": null,
        "stack": null,
    })])
}

fn put<T: serde::Serialize>(
    row: &mut Map<String, Value>,
    key: &str,
    value: &T,
) -> Result<(), Error> {
    let value = serde_json::to_value(value).map_err(|error| Error::StoredRecord {
        table: "shell",
        cause: error.to_string(),
    })?;
    row.insert(key.to_owned(), value);
    Ok(())
}

/// How many items a thread has itself, and shows with those before a fork.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Items {
    pub(crate) own: u64,
    pub(crate) visible: u64,
}

/// The shell row of `thread`. The items are counted when they are not `known`.
#[expect(
    clippy::too_many_lines,
    reason = "one field after another, in contract order"
)]
pub(crate) fn derive(
    conn: &Connection,
    thread: &OrchestrationV2AppThread,
    known: Option<Items>,
) -> Result<OrchestrationV2ThreadShell, Error> {
    let presented = presented_run(conn, &thread.id)?;
    let executed = latest_executed_run(conn, &thread.id)?;
    let session = session_error(conn, thread)?;
    // A run stopped by a usage limit keeps the thread on it, whatever was queued after.
    let blocked = match executed.filter(|run| run.status.as_str() == "failed") {
        Some(run) => failure_summary(conn, Some(&run), session.as_deref())?
            .class
            .is_some_and(|class| class.as_str() == "usage_limit")
            .then_some(run),
        None => None,
    };
    let is_blocked = blocked.is_some();
    let latest = blocked.or(presented);
    let failure = failure_summary(conn, latest.as_ref(), session.as_deref())?;

    let live = live_runs(conn, &thread.id)?;
    let mut active = None;
    let mut activity = None;
    for run in live.iter().rev() {
        let status = run.status.as_str();
        if status == "queued" || is_silent(conn, run)? {
            continue;
        }
        if status != "waiting" && active.is_none() {
            active = Some(run);
        }
        if activity.is_none() {
            activity = Some(run);
        }
    }
    let handoff_blocked = !live.is_empty();

    let (activity_status, activity_started) = match activity {
        Some(run) => (
            Some(run.status.as_str()),
            Some(
                run.work_started_at
                    .or(run.started_at)
                    .unwrap_or(run.requested_at),
            ),
        ),
        None => match runless_work(conn, thread)? {
            Some(node) => (
                Some(match node.status.as_str() {
                    "pending" | "starting" => "starting",
                    "running" => "running",
                    _ => "waiting",
                }),
                node.started_at,
            ),
            None => (None, None),
        },
    };

    let open: Vec<TurnItem> = many(
        conn,
        "item",
        "SELECT body FROM items WHERE thread_id = ?1 AND status IN ('pending', 'running', 'waiting')
         ORDER BY ordinal",
        [thread.id.as_str()],
    )?;
    let (latest_user, authored) = latest_user_messages(conn, &thread.id)?;
    let links = pull_requests(thread)?;
    let work = background_work(
        conn,
        thread,
        latest.as_ref(),
        active.is_some(),
        &open,
        &links,
    )?;
    let subagent_pending = work
        .pending
        .iter()
        .any(|task| task.get("kind").and_then(Value::as_str) == Some("subagent"));

    let plans = count(
        conn,
        "SELECT COUNT(*) FROM records WHERE thread_id = ?1 AND kind = 'plan' AND status = 'active'
           AND json_extract(body, '$.kind') = 'proposed_plan'",
        [thread.id.as_str()],
    )?;

    let mut history = Vec::new();
    let mut providers: Vec<OrchestrationV2ProviderThread> = many(
        conn,
        "provider thread",
        "SELECT body FROM records WHERE thread_id = ?1 AND kind = 'provider_thread'",
        [thread.id.as_str()],
    )?;
    providers.sort_by(|a, b| (a.created_at, a.id.as_str()).cmp(&(b.created_at, b.id.as_str())));
    for provider in &providers {
        if provider.app_thread_id.as_ref() == Some(&thread.id)
            && provider.owner_node_id.is_none()
            && !history.contains(&provider.provider_instance_id)
        {
            history.push(provider.provider_instance_id.clone());
        }
    }
    let goal = thread
        .active_provider_thread_id
        .as_ref()
        .and_then(|active| {
            providers
                .iter()
                .find(|provider| &provider.id == active)
                .and_then(|provider| provider.goal.clone())
        });

    let items = match known {
        Some(items) => items,
        None => {
            let own = own_item_count(conn, &thread.id)?;
            Items {
                own,
                visible: own + inherited_count(conn, thread, &mut Vec::new())?,
            }
        }
    };

    let mut row = Map::new();
    let stored = serde_json::to_value(thread).map_err(|error| Error::StoredRecord {
        table: "thread",
        cause: error.to_string(),
    })?;
    let copy = |row: &mut Map<String, Value>, keys: &[&str]| {
        for &key in keys {
            if let Some(value) = stored.get(key) {
                row.insert(key.to_owned(), value.clone());
            }
        }
    };
    let or_null = |row: &mut Map<String, Value>, keys: &[&str]| {
        for &key in keys {
            row.insert(
                key.to_owned(),
                stored.get(key).cloned().unwrap_or(Value::Null),
            );
        }
    };
    copy(
        &mut row,
        &[
            "createdBy",
            "creationSource",
            "id",
            "projectId",
            "title",
            "providerInstanceId",
            "modelSelection",
            "runtimeMode",
            "interactionMode",
            "branch",
            "worktreePath",
            "linkedPullRequest",
            "branchPullRequest",
            "issues",
            "activeOrderKey",
            "lineage",
            "forkedFrom",
            "activeProviderThreadId",
            "historyOrigin",
            "linkOrigin",
            "delegatedFrom",
            "workflowRun",
            "handoff",
            "createdAt",
            "updatedAt",
            "archivedAt",
            "settledOverride",
            "settledAt",
            "toolOverrides",
            "lastVisitedAt",
            "deletedAt",
        ],
    );
    or_null(
        &mut row,
        &[
            "unsettledAt",
            "snoozedUntil",
            "snoozedAt",
            "pinnedAt",
            "autoSettleDisabledAt",
            "pinOrderKey",
            "opens",
            "titleRegeneration",
            "lastTitleRegeneration",
            "limitRecovery",
        ],
    );
    put(&mut row, "pullRequests", &links)?;
    if stored
        .get("activeOrderKey")
        .is_some_and(|key| !key.is_null())
    {
        or_null(&mut row, &["activeOrderAt"]);
    }
    if stored.get("group").is_some_and(|group| !group.is_null()) {
        copy(&mut row, &["group"]);
    }
    if stored
        .get("tags")
        .and_then(Value::as_array)
        .is_some_and(|tags| !tags.is_empty())
    {
        copy(&mut row, &["tags"]);
    }
    put(&mut row, "latestRunId", &latest.as_ref().map(|run| &run.id))?;
    put(
        &mut row,
        "latestRunRequestedAt",
        &latest.as_ref().map(|run| run.requested_at),
    )?;
    put(
        &mut row,
        "latestRunStartedAt",
        &latest.as_ref().and_then(|run| run.started_at),
    )?;
    put(
        &mut row,
        "latestRunCompletedAt",
        &latest.as_ref().and_then(|run| run.completed_at),
    )?;
    let stopped = match &latest {
        Some(run) => is_stopped(conn, run)?,
        None => false,
    };
    put(&mut row, "latestRunStopRequested", &stopped)?;
    let woken = match &latest {
        Some(run) => is_background_wake(conn, run)?,
        None => false,
    };
    put(&mut row, "latestRunBackgroundWake", &woken)?;
    let quiet = match &latest {
        Some(run) if !is_blocked => is_quiet(conn, run)?,
        _ => false,
    };
    put(&mut row, "latestRunQuiet", &quiet)?;
    put(&mut row, "activeRunId", &active.map(|run| &run.id))?;
    put(
        &mut row,
        "blockedOnThreadWait",
        &blocked_on_thread_wait(active, &open),
    )?;
    if handoff_blocked {
        row.insert("handoffBlocked".to_owned(), true.into());
    }
    put(&mut row, "activityRunStatus", &activity_status)?;
    put(&mut row, "activityRunStartedAt", &activity_started)?;
    let status = latest.as_ref().map_or("idle", |run| run.status.as_str());
    row.insert("status".to_owned(), status.into());
    put(&mut row, "lastError", &failure.last_error)?;
    put(&mut row, "lastErrorClass", &failure.class)?;
    put(&mut row, "lastErrorCode", &failure.code)?;
    put(&mut row, "usageLimitResetAt", &failure.reset_at)?;
    put(
        &mut row,
        "pendingRuntimeRequest",
        &pending_request(conn, &thread.id, &open, authored)?,
    )?;
    row.insert("latestVisibleMessage".to_owned(), Value::Null);
    put(&mut row, "latestUserMessageAt", &latest_user)?;
    put(&mut row, "latestUserAuthoredMessageAt", &authored)?;
    put(&mut row, "hasActionableProposedPlan", &(plans > 0))?;
    if work.running_subagents > 0 || subagent_pending {
        put(&mut row, "runningSubagentCount", &work.running_subagents)?;
    }
    put(&mut row, "pendingBackgroundTasks", &work.pending)?;
    put(&mut row, "providerInstanceHistory", &history)?;
    put(&mut row, "goal", &goal)?;
    put(&mut row, "itemCount", &items.own)?;
    put(&mut row, "visibleItemCount", &items.visible)?;
    serde_json::from_value(Value::Object(row)).map_err(|error| Error::StoredRecord {
        table: "shell",
        cause: error.to_string(),
    })
}
