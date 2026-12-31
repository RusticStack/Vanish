//! Chats that move between two servers of one person: what the one reads and the other writes.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use vanish_contracts::{
    ChatAttachment, DateTimeUtc, EventId, MessageId, OrchestrationV2Actor,
    OrchestrationV2AppThread, OrchestrationV2CommandThreadCreate,
    OrchestrationV2ConversationMessage, OrchestrationV2CreationSource,
    OrchestrationV2DomainEventThreadArchivedType as ThreadEvent, OrchestrationV2ImportedTurn,
    OrchestrationV2LatestVisibleMessageSummaryRole as Role,
    OrchestrationV2PendingBackgroundTask as PendingTask, OrchestrationV2Run,
    OrchestrationV2RunStatus as RunStatus, OrchestrationV2Subagent,
    OrchestrationV2ThreadHandoffPending as Pending, OrchestrationV2ThreadHistoryOrigin,
    OrchestrationV2TurnItem, OrchestrationV2TurnItemAssistantMessage,
    OrchestrationV2TurnItemHandoffRequest, OrchestrationV2TurnItemStatus,
    OrchestrationV2TurnItemUserMessage, OrchestrationV2UserMessageInputIntent,
    ThreadHandoffBoundary as Boundary, ThreadId, TurnItemId,
};
use vanish_db::rusqlite::{Connection, params};

use super::{Tx, commit, load, reads, rows};
use crate::decide::metadata::new_thread;
use crate::decide::{
    View,
    thread_state::{context_boundary_ordinal, is_active_run},
};
use crate::ids::run_signal_turn_item;
use crate::model::{Error, EventBody, EventMeta, Records};

/// One message of the conversation a moved chat brings along.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MovedMessage {
    /// Said by the user, or else by the agent.
    pub from_user: bool,
    pub text: String,
    pub created_at: DateTimeUtc,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<ChatAttachment>,
}

/// A chat as it is to stand here.
#[derive(Debug, Clone, PartialEq)]
pub struct MovedChat {
    pub create: OrchestrationV2CommandThreadCreate,
    pub continuation: OrchestrationV2ImportedTurn,
    /// The branches with the work of its subagents.
    pub subagent_branches: Vec<String>,
    /// Oldest first.
    pub messages: Vec<MovedMessage>,
}

/// How much of a conversation goes along.
#[derive(Debug, Clone, Copy)]
pub struct ConversationLimits {
    pub messages: usize,
    /// Of one message's text, in UTF-16 units.
    pub text: usize,
}

fn invalid(error: impl std::fmt::Display) -> Error {
    Error::StoredRecord {
        table: "moved chat",
        cause: error.to_string(),
    }
}

/// The start of a text, cut at a character so that it has at most `max` UTF-16 units.
#[must_use]
pub fn cut(text: &str, max: usize) -> &str {
    let mut units = 0;
    for (at, c) in text.char_indices() {
        units += c.len_utf16();
        if units > max {
            return &text[..at];
        }
    }
    text
}

fn is_said(message: &OrchestrationV2ConversationMessage) -> bool {
    !message.streaming
        && message.notification.is_none()
        && message.delegated_completion.is_none()
        && !(message.text.trim().is_empty() && message.attachments.is_empty())
}

fn boundary(conn: &Connection, thread_id: &ThreadId) -> Result<i64, Error> {
    let (runs, prompts) = View::new(conn).context_lineage(thread_id, &[])?;
    Ok(rows::int(context_boundary_ordinal(&runs, &prompts)))
}

// The same runs as thread_state::is_handoff_source_run. Runless imports predate
// the first local turn. The source keeps the archive, including earlier contexts.
fn in_context(from: &str) -> String {
    format!(
        "((s.run_id IS NULL AND {from} = 0) OR EXISTS (
           SELECT 1 FROM runs AS r WHERE r.id = s.run_id AND r.thread_id = s.thread_id
           AND r.ordinal >= {from} AND (r.status IN ('completed', 'failed', 'interrupted')
             OR (r.status = 'cancelled' AND json_extract(r.body, '$.startedAt') IS NOT NULL))
         ))"
    )
}

/// What user and agent said to each other, newest first, until `take` has enough.
pub fn conversation(
    conn: &Connection,
    thread_id: &ThreadId,
    limits: ConversationLimits,
    mut take: impl FnMut(MovedMessage) -> bool,
) -> Result<(), Error> {
    if limits.messages == 0 {
        return Ok(());
    }
    let mut statement = conn.prepare_cached(&format!(
        "SELECT body FROM messages AS s
         WHERE thread_id = ?1 AND {} AND json_extract(body, '$.role') IN ('user', 'assistant')
         ORDER BY created_at DESC, id DESC",
        in_context("?2")
    ))?;
    let mut found = statement.query(params![thread_id.as_str(), boundary(conn, thread_id)?])?;
    let mut left = limits.messages;
    while left > 0
        && let Some(row) = found.next()?
    {
        let body: String = row.get(0)?;
        let message: OrchestrationV2ConversationMessage = rows::decode("message", &body)?;
        if !is_said(&message) {
            continue;
        }
        let going_along = MovedMessage {
            from_user: message.role == Role::User,
            text: cut(&message.text, limits.text).to_owned(),
            created_at: message.created_at,
            attachments: message.attachments,
        };
        if !take(going_along) {
            break;
        }
        left -= 1;
    }
    Ok(())
}

const CHANGED: &str = "The turn or instructions changed. The thread stays here.";
const UNCONFIRMED: &str = "The agent did not confirm the requested stop. The thread stays here.";

#[derive(Debug, Clone, PartialEq, Eq)]
enum Stop {
    None,
    Requested,
    Confirmed(String),
    Unanswered,
}

/// Read again inside the command that makes the source read-only.
#[derive(Debug, Clone, PartialEq)]
pub struct Readiness {
    pub running: bool,
    pub instruction_revision: i64,
    pub boundary: Option<Boundary>,
    status: Option<RunStatus>,
    stop: Stop,
    blocked: Option<&'static str>,
}

impl Readiness {
    /// A stop must target the very turn the user confirmed, before it ends or changes.
    pub fn schedule(&self, pending: &Pending) -> Result<(), &'static str> {
        self.check(pending)?;
        if !self.running || self.stop != Stop::None {
            return Err("That turn has ended or is already stopping. Check the thread first.");
        }
        if pending.stop_first && self.status != Some(RunStatus::Running) {
            return Err("Wait for the agent to start before asking it to stop and move.");
        }
        Ok(())
    }

    fn check(&self, pending: &Pending) -> Result<(), &'static str> {
        if let Some(reason) = self.blocked {
            return Err(reason);
        }
        if pending.boundary.is_none() || pending.boundary.as_deref() != self.boundary.as_ref() {
            return Err(CHANGED);
        }
        if self.stop == Stop::Unanswered {
            return Err(UNCONFIRMED);
        }
        Ok(())
    }

    /// False while the accepted turn is still running. Any other impediment cancels the move.
    pub fn depart(&self, pending: Option<&Pending>) -> Result<bool, &'static str> {
        let Some(pending) = pending else {
            return self.blocked.map_or(Ok(!self.running), Err);
        };
        self.check(pending)?;
        if self.running {
            return Ok(false);
        }
        if pending.stop_first {
            if self.status != Some(RunStatus::Interrupted)
                || !matches!(&self.stop, Stop::Confirmed(id) if *id == pending.handoff_id)
            {
                return Err(UNCONFIRMED);
            }
        } else if self.status != Some(RunStatus::Completed) || self.stop != Stop::None {
            return Err("The turn did not finish normally. Check the thread before moving it.");
        }
        Ok(true)
    }
}

fn stop(conn: &Connection, run: &vanish_contracts::RunId) -> Result<Stop, Error> {
    let signal = |kind| reads::turn_item(conn, &run_signal_turn_item(run, kind));
    let Some(OrchestrationV2TurnItem::RunInterruptRequest(request)) = signal("interrupt-request")?
    else {
        return Ok(Stop::None);
    };
    if request.unresponsive_at.is_some() {
        return Ok(Stop::Unanswered);
    }
    Ok(match signal("interrupt-result")? {
        Some(OrchestrationV2TurnItem::RunInterruptResult(result))
            if result.status == OrchestrationV2TurnItemStatus::Interrupted =>
        {
            result
                .move_confirmation
                .map_or(Stop::Requested, Stop::Confirmed)
        }
        _ => Stop::Requested,
    })
}

pub fn readiness(conn: &Connection, thread_id: &ThreadId) -> Result<Readiness, Error> {
    let id = [thread_id.as_str()];
    let view = View::new(conn);
    let live = view.live_runs(thread_id)?;
    let running = live.iter().any(is_active_run);
    let queued = live.iter().any(|run| run.status == RunStatus::Queued);
    let newest = view.latest_unqueued_run(thread_id)?;
    // A turn may be steered twice in the same millisecond. Message rows keep their insertion
    // order even when delivery later changes an item's position or the clock goes backwards.
    let instruction_revision = conn
        .prepare_cached(
            "SELECT COALESCE(MAX(row), 0) FROM messages INDEXED BY messages_user
         WHERE thread_id = ?1 AND json_extract(body, '$.role') = 'user'",
        )?
        .query_row(id, |row| row.get::<_, i64>(0))?;
    let boundary = newest.as_ref().map(|run| Boundary {
        run_id: run.id.clone(),
        instruction_revision,
    });
    let shell = crate::read::thread_shell(conn, thread_id)?;
    let blocked = if newest.as_ref().is_some_and(|run| run.status == RunStatus::Failed
        && run.import_destination.is_some()) {
        Some("Resume or replace the imported instruction before moving this chat again.")
    } else if queued {
        Some("A queued message keeps this thread here. Let the queue finish before moving.")
    } else if running && (live.len() != 1 || newest.as_ref().is_none_or(|run| !is_active_run(run))) {
        Some(CHANGED)
    } else if conn.prepare_cached(
        "SELECT 1 FROM records WHERE thread_id = ?1 AND kind = 'request' AND status = 'pending'",
    )?.exists(id)? || shell.as_ref().is_some_and(|s| s.pending_runtime_request.is_some()) {
        Some("Answer the pending approval or question before moving this thread.")
    } else if conn.prepare_cached(
        "SELECT 1 FROM subagents WHERE thread_id = ?1 AND status IN ('pending', 'running', 'waiting')",
    )?.exists(id)? || shell.as_ref().is_some_and(|s| s.running_subagent_count.unwrap_or(0) > 0) {
        Some("Subagents are still working. Finish or stop them before moving this thread.")
    } else if conn.prepare_cached(
        "SELECT 1 FROM records WHERE thread_id = ?1 AND pending = 1 AND kind = 'provider_thread'",
    )?.exists(id)? || shell.is_some_and(|s| s.pending_background_tasks.iter().any(|task| {
        !matches!(task, PendingTask::Monitor(watch) if watch.task_id.starts_with("pull-request-watch:"))
    })) {
        Some("Background work is still running. Finish or stop it before moving this thread.")
    } else {
        None
    };
    Ok(Readiness {
        running,
        instruction_revision,
        boundary,
        stop: match &newest {
            Some(run) => stop(conn, &run.id)?,
            None => Stop::None,
        },
        status: newest.map(|run| run.status),
        blocked,
    })
}

/// The cards with which its agent asked to move the chat, oldest first.
pub fn move_requests(
    conn: &Connection,
    thread_id: &ThreadId,
) -> Result<Vec<OrchestrationV2TurnItemHandoffRequest>, Error> {
    let items: Vec<OrchestrationV2TurnItem> = rows::many(
        conn,
        "turn_item",
        "SELECT body FROM items WHERE thread_id = ?1 AND type = 'handoff_request'
         ORDER BY ordinal",
        [thread_id.as_str()],
    )?;
    Ok(items
        .into_iter()
        .filter_map(|item| match item {
            OrchestrationV2TurnItem::HandoffRequest(card) => Some(*card),
            _ => None,
        })
        .collect())
}

/// The move picker needs the child folders, without opening their conversations.
pub fn subagent_folders(
    conn: &Connection,
    thread_id: &ThreadId,
    limit: usize,
) -> Result<Vec<String>, Error> {
    let mut statement = conn.prepare_cached(&format!(
        "SELECT DISTINCT threads.worktree FROM (
            SELECT child_thread_id FROM subagents AS s WHERE thread_id = ?1 AND {}
            ORDER BY json_extract(body, '$.startedAt') DESC, id DESC LIMIT ?3
         ) children JOIN threads ON threads.id = children.child_thread_id
         WHERE threads.worktree IS NOT NULL",
        in_context("?2")
    ))?;
    let limit = i64::try_from(limit).unwrap_or(i64::MAX);
    let folders = statement.query_map(
        params![thread_id.as_str(), boundary(conn, thread_id)?, limit],
        |row| row.get(0),
    )?;
    Ok(folders.collect::<Result<Vec<_>, _>>()?)
}

/// A subagent of a chat, with what a chat that goes on elsewhere has to know of it.
#[derive(Debug, Clone, PartialEq)]
pub struct SubagentWork {
    pub task: OrchestrationV2Subagent,
    /// The chat it ran in, when it had one here.
    pub chat: Option<OrchestrationV2AppThread>,
    /// What it said last there, looked up only when its task has no result.
    pub last: Option<String>,
}

/// Fetch fresh contexts together. Hundreds of tasks can share a few child chats.
fn children_with_boundaries(
    conn: &Connection,
    children: &[(&Option<ThreadId>, bool)],
) -> Result<String, Error> {
    let wanted: Vec<_> = children
        .iter()
        .filter(|(_, needs_last)| *needs_last)
        .filter_map(|(id, _)| id.as_ref())
        .collect();
    let mut boundaries = HashMap::new();
    if !wanted.is_empty() {
        let fresh: Vec<OrchestrationV2Run> = rows::many(
            conn,
            "run",
            "SELECT body FROM runs WHERE thread_id IN (SELECT value FROM json_each(?1))
             AND json_extract(body, '$.freshContext') = 1 ORDER BY thread_id, ordinal",
            [rows::encode("subagent children", &wanted)?],
        )?;
        let prompts = View::new(conn).context_prompts(&fresh)?;
        for runs in fresh.chunk_by(|a, b| a.thread_id == b.thread_id) {
            let id = &runs[0].thread_id;
            let own = prompts.iter().filter(|item| {
                matches!(item,
                OrchestrationV2TurnItem::UserMessage(user) if user.thread_id == *id)
            });
            boundaries.insert(id.clone(), context_boundary_ordinal(runs, own));
        }
    }
    let children: Vec<_> = children
        .iter()
        .map(|(id, needs_last)| {
            let from = id
                .as_ref()
                .and_then(|id| boundaries.get(id))
                .copied()
                .unwrap_or(0);
            (id, needs_last, from)
        })
        .collect();
    rows::encode("subagent children", &children)
}

/// The newest `limit` subagents, newest first, and how many there are besides.
pub fn subagent_work(
    conn: &Connection,
    thread_id: &ThreadId,
    limit: usize,
) -> Result<(Vec<SubagentWork>, usize), Error> {
    let from = boundary(conn, thread_id)?;
    let source = format!(
        "FROM subagents AS s WHERE thread_id = ?1 AND {}",
        in_context("?2")
    );
    let total: i64 = conn
        .prepare_cached(&format!("SELECT COUNT(*) {source}"))?
        .query_row(params![thread_id.as_str(), from], |row| row.get(0))?;
    let total = usize::try_from(total).map_err(invalid)?;
    if total == 0 || limit == 0 {
        return Ok((Vec::new(), total));
    }
    let limit = i64::try_from(limit).unwrap_or(i64::MAX);
    let tasks: Vec<OrchestrationV2Subagent> = rows::many(
        conn,
        "subagent",
        &format!(
            "SELECT body {source}
         ORDER BY json_extract(body, '$.startedAt') DESC, id DESC LIMIT ?3"
        ),
        params![thread_id.as_str(), from, limit],
    )?;
    let mut listed: Vec<_> = tasks
        .into_iter()
        .map(|task| SubagentWork {
            task,
            chat: None,
            last: None,
        })
        .collect();
    let left_out = total.saturating_sub(listed.len());
    // Keep the task position even if several tasks share a chat. Rust's trim also
    // recognizes whitespace a SQL trim would mistake for a result.
    let children: Vec<_> = listed
        .iter()
        .map(|work| {
            let needs_last = work
                .task
                .result
                .as_deref()
                .is_none_or(|text| text.trim().is_empty());
            (&work.task.child_thread_id, needs_last)
        })
        .collect();
    if children.iter().all(|(id, _)| id.is_none()) {
        return Ok((listed, left_out));
    }
    let children = children_with_boundaries(conn, &children)?;
    let mut statement = conn.prepare_cached(&format!(
        "SELECT child.key, t.body, CASE WHEN json_extract(child.value, '$[1]') THEN (
           SELECT body FROM messages AS s
           WHERE thread_id = t.id AND {} AND json_extract(body, '$.role') = 'assistant'
             AND json_extract(body, '$.streaming') = 0
             AND json_extract(body, '$.notification') IS NULL
             AND json_extract(body, '$.delegatedCompletion') IS NULL
           ORDER BY created_at DESC, id DESC LIMIT 1
         ) END
         FROM json_each(?1) child JOIN threads t ON t.id = json_extract(child.value, '$[0]')",
        in_context("json_extract(child.value, '$[2]')")
    ))?;
    let mut found = statement.query([children])?;
    while let Some(row) = found.next()? {
        let index = usize::try_from(row.get::<_, i64>(0)?).map_err(invalid)?;
        let work = listed
            .get_mut(index)
            .ok_or_else(|| invalid("invalid child task index"))?;
        work.chat = Some(rows::decode("thread", &row.get::<_, String>(1)?)?);
        if let Some(body) = row.get::<_, Option<String>>(2)? {
            let message: OrchestrationV2ConversationMessage = rows::decode("message", &body)?;
            work.last = Some(message.text);
        }
    }
    Ok((listed, left_out))
}

/// Check the sparse index before reading anything from an ordinary chat on a new message.
pub fn moving_handoff(
    conn: &Connection,
    thread_id: &ThreadId,
) -> Result<Option<vanish_contracts::OrchestrationV2ThreadHandoff>, Error> {
    rows::one(
        conn,
        "moving thread",
        "SELECT json_extract(body, '$.handoff') FROM threads INDEXED BY threads_moving
         WHERE id = ?1 AND json_extract(body, '$.handoff.state') IN ('pending', 'departing')
           AND archived_at IS NULL AND deleted_at IS NULL",
        [thread_id.as_str()],
    )
}

/// The chats whose move waits for a turn or is under way.
pub fn moving_threads(conn: &Connection) -> Result<Vec<ThreadId>, Error> {
    let mut statement = conn.prepare_cached(
        "SELECT id FROM threads INDEXED BY threads_moving
         WHERE json_extract(body, '$.handoff.state') IN ('pending', 'departing')
           AND archived_at IS NULL AND deleted_at IS NULL",
    )?;
    let ids = statement
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    ids.into_iter()
        .map(|id| ThreadId::new(id).map_err(invalid))
        .collect()
}

fn records(thread_id: &ThreadId, messages: Vec<MovedMessage>) -> Result<Records, Error> {
    let mut records = Records::default();
    for (index, said) in messages.into_iter().enumerate() {
        let message_id =
            MessageId::new(format!("{}:{index:06}", thread_id.as_str())).map_err(invalid)?;
        let id = TurnItemId::new(format!(
            "thread-import:v1:turn-item:{}:{index:06}",
            thread_id.as_str()
        ))
        .map_err(invalid)?;
        let at = said.created_at;
        let ordinal = index as u64 + 1;
        records.turn_items.push(if said.from_user {
            OrchestrationV2TurnItem::UserMessage(Box::new(OrchestrationV2TurnItemUserMessage {
                tool_non_execution_kind: None,
                tool_surface: None,
                tool_icon: None,
                tool_source: None,
                id,
                thread_id: thread_id.clone(),
                run_id: None,
                node_id: None,
                provider_thread_id: None,
                provider_turn_id: None,
                native_item_ref: None,
                parent_item_id: None,
                ordinal,
                status: OrchestrationV2TurnItemStatus::Completed,
                title: None,
                started_at: Some(at),
                completed_at: Some(at),
                updated_at: at,
                created_by: OrchestrationV2Actor::User,
                creation_source: OrchestrationV2CreationSource::Server,
                r#type: Default::default(),
                message_id: message_id.clone(),
                scheduled_task_id: None,
                sender_thread_id: None,
                linked_sender: None,
                idle_compaction: None,
                workflow_script: None,
                fresh_context: None,
                input_intent: OrchestrationV2UserMessageInputIntent::TurnStart,
                text: said.text.clone(),
                text_omitted: None,
                context: None,
                attachments: said.attachments.clone(),
                model_switch: None,
            }))
        } else {
            OrchestrationV2TurnItem::AssistantMessage(Box::new(
                OrchestrationV2TurnItemAssistantMessage {
                    tool_non_execution_kind: None,
                    tool_surface: None,
                    tool_icon: None,
                    tool_source: None,
                    id,
                    thread_id: thread_id.clone(),
                    run_id: None,
                    node_id: None,
                    provider_thread_id: None,
                    provider_turn_id: None,
                    native_item_ref: None,
                    parent_item_id: None,
                    ordinal,
                    status: OrchestrationV2TurnItemStatus::Completed,
                    title: None,
                    started_at: Some(at),
                    completed_at: Some(at),
                    updated_at: at,
                    r#type: Default::default(),
                    phase: None,
                    delivery: None,
                    message_id: message_id.clone(),
                    text: said.text.clone(),
                    text_omitted: None,
                    attachments: (!said.attachments.is_empty()).then(|| said.attachments.clone()),
                    media_sizes: None,
                    streaming: false,
                },
            ))
        });
        records.messages.push(OrchestrationV2ConversationMessage {
            notification: None,
            created_by: if said.from_user {
                OrchestrationV2Actor::User
            } else {
                OrchestrationV2Actor::Agent
            },
            creation_source: OrchestrationV2CreationSource::Server,
            scheduled_task_id: None,
            follows_thread_selection: None,
            sender_thread_id: None,
            linked_sender: None,
            idle_compaction: None,
            workflow_script: None,
            id: message_id,
            thread_id: thread_id.clone(),
            run_id: None,
            node_id: None,
            role: if said.from_user {
                Role::User
            } else {
                Role::Assistant
            },
            text: said.text,
            context: None,
            attachments: said.attachments,
            media_sizes: None,
            streaming: false,
            created_at: at,
            updated_at: at,
            delegated_completion: None,
        });
    }
    Ok(records)
}

impl Tx<'_> {
    /// Writes a chat that comes from another server, with its conversation as history its first
    /// run is told. False when it is here already.
    pub fn import_moved(&mut self, chat: MovedChat, now: DateTimeUtc) -> Result<bool, Error> {
        let thread_id = chat.create.thread_id.clone();
        if reads::thread(self.conn, &thread_id)?.is_some() {
            return Ok(false);
        }
        let mut thread = new_thread(&chat.create, now, true);
        thread.history_origin = Some(OrchestrationV2ThreadHistoryOrigin::V1Import);
        thread.imported_turn = Some(Some(Box::new(chat.continuation)));
        thread.moved_subagent_branches =
            (!chat.subagent_branches.is_empty()).then_some(chat.subagent_branches);
        rows::thread(self.conn, &thread)?;
        load::records(self.conn, &records(&thread_id, chat.messages)?)?;

        // The event tells open clients; the rows are already written.
        let event_id = EventId::new(format!(
            "thread-import:v1:thread:{}:created",
            thread_id.as_str()
        ))
        .map_err(invalid)?;
        let mut meta = EventMeta::new(event_id, thread_id.clone(), now);
        meta.provider_instance_id = Some(thread.provider_instance_id.clone());
        let event = meta.event(EventBody::ThreadCreated(Box::new(thread)));
        let stored = commit::append(self.conn, None, vec![event])?;
        self.record(stored, now)?;
        crate::read::rebuild_derived(self.conn, std::slice::from_ref(&thread_id))?;
        Ok(true)
    }

    /// The chat already belongs here. Keep a failed instruction available for a manual retry.
    /// A concurrent send or Stop consumes the instruction and must win over the error.
    pub fn import_problem(
        &mut self,
        thread_id: &ThreadId,
        problem: String,
        now: DateTimeUtc,
    ) -> Result<(), Error> {
        let Some(mut thread) = reads::thread(self.conn, thread_id)? else {
            return Ok(());
        };
        let Some(Some(pending)) = &mut thread.imported_turn else {
            return Ok(());
        };
        if pending.problem.is_some() {
            return Ok(());
        }
        pending.problem = Some(problem);
        self.import_changed(thread, "problem", now)
    }

    /// Older servers stored the instruction only in the upload folder. Do not revive it if
    /// the user has since acted on the thread.
    pub fn recover_import(
        &mut self,
        thread_id: &ThreadId,
        pending: OrchestrationV2ImportedTurn,
        now: DateTimeUtc,
    ) -> Result<(), Error> {
        let Some(mut thread) = reads::thread(self.conn, thread_id)? else {
            return Ok(());
        };
        if thread.imported_turn.is_some()
            || thread.created_at != thread.updated_at
            || thread.deleted_at.is_some()
            || thread.archived_at.is_some()
            || thread.handoff.is_some()
            || self.conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM runs WHERE thread_id = ?1)",
                [thread_id.as_str()],
                |row| row.get::<_, bool>(0),
            )?
        {
            return Ok(());
        }
        thread.imported_turn = Some(Some(Box::new(pending)));
        self.import_changed(thread, "recovered", now)
    }

    fn import_changed(
        &mut self,
        thread: OrchestrationV2AppThread,
        change: &str,
        now: DateTimeUtc,
    ) -> Result<(), Error> {
        let id = EventId::new(format!("thread-import:v1:thread:{}:{change}", thread.id))
            .map_err(invalid)?;
        let mut meta = EventMeta::new(id, thread.id.clone(), now);
        meta.provider_instance_id = Some(thread.provider_instance_id.clone());
        let event = meta.event(EventBody::Thread(
            ThreadEvent::ThreadMetadataUpdated,
            Box::new(thread),
        ));
        let stored = commit::append(self.conn, None, vec![event])?;
        self.record(stored, now)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::DomainEvent;
    use crate::testing::{Fixture, decide_case, empty_store};
    use serde_json::json;
    use vanish_contracts::{ChatFileAttachment, ScheduledTaskId};

    fn memory() -> Result<Connection, Error> {
        let conn = Connection::open_in_memory()?;
        for step in crate::store::SCHEMA.steps {
            conn.execute_batch(step)?;
        }
        Ok(conn)
    }

    fn prompt(
        thread: &ThreadId,
        ordinal: u64,
        status: RunStatus,
        started: bool,
        fresh: bool,
    ) -> Result<OrchestrationV2Run, serde_json::Error> {
        let now = DateTimeUtc::default();
        serde_json::from_value(json!({
            "id": format!("{thread}-run-{ordinal}"), "threadId": thread, "ordinal": ordinal,
            "providerInstanceId": "replay", "providerThreadId": null,
            "modelSelection": { "instanceId": "replay", "model": "default" },
            "userMessageId": format!("{thread}:{:06}", ordinal - 1),
            "rootNodeId": null, "activeAttemptId": null, "status": status,
            "requestedAt": now, "startedAt": started.then_some(now), "completedAt": now,
            "checkpointId": null, "contextHandoffId": null, "freshContext": fresh,
        }))
    }

    fn said(from_user: bool, text: &str) -> MovedMessage {
        MovedMessage {
            from_user,
            text: text.to_owned(),
            created_at: DateTimeUtc::default(),
            attachments: Vec::new(),
        }
    }

    fn exported(
        conn: &Connection,
        id: &ThreadId,
        limit: usize,
    ) -> Result<Vec<MovedMessage>, Error> {
        let mut messages = Vec::new();
        conversation(
            conn,
            id,
            ConversationLimits {
                messages: limit,
                text: 100,
            },
            |message| {
                messages.push(message);
                true
            },
        )?;
        messages.reverse();
        Ok(messages)
    }

    #[tokio::test]
    async fn moving_twice_keeps_the_same_context_and_leaves_hidden_files_behind()
    -> Result<(), Box<dyn std::error::Error>> {
        let conn = memory()?;
        let source = ThreadId::new("source")?;
        let values = [
            ("before-clear", RunStatus::Completed, true, false),
            ("after-clear", RunStatus::Completed, true, true),
            ("schedule", RunStatus::Completed, true, true),
            ("interrupted", RunStatus::Interrupted, true, false),
            ("started", RunStatus::Cancelled, true, false),
            ("cancelled-queue", RunStatus::Cancelled, false, true),
            ("rewound", RunStatus::RolledBack, true, true),
            ("queued", RunStatus::Queued, false, false),
        ];
        let mut state = records(
            &source,
            values.iter().map(|(text, ..)| said(true, text)).collect(),
        )?;
        for (i, (text, status, started, fresh)) in values.into_iter().enumerate() {
            let run = prompt(&source, i as u64 + 1, status, started, fresh)?;
            let message = &mut state.messages[i];
            message.run_id = Some(run.id.clone());
            message
                .attachments
                .push(ChatAttachment::File(ChatFileAttachment {
                    id: text.to_owned(),
                    name: format!("{text}.txt"),
                    mime_type: "text/plain".to_owned(),
                    size_bytes: 8,
                    source: None,
                }));
            let OrchestrationV2TurnItem::UserMessage(item) = &mut state.turn_items[i] else {
                return Err("missing user item".into());
            };
            item.run_id = Some(run.id.clone());
            item.fresh_context = run.fresh_context;
            if text == "schedule" {
                item.run_id = None;
                item.scheduled_task_id = Some(ScheduledTaskId::new("task")?);
            }
            if !started {
                item.input_intent = OrchestrationV2UserMessageInputIntent::QueuedTurn;
            }
            state.runs.push(run);
        }
        load::records(&conn, &state)?;
        let first = exported(&conn, &source, 4)?;
        let expected = ["after-clear", "schedule", "interrupted", "started"];
        assert_eq!(
            first.iter().map(|m| m.text.as_str()).collect::<Vec<_>>(),
            expected
        );
        assert_eq!(first, exported(&conn, &source, 20)?);
        assert_eq!(
            first
                .iter()
                .flat_map(|m| &m.attachments)
                .filter_map(|a| match a {
                    ChatAttachment::File(file) => Some(file.id.as_str()),
                    _ => None,
                })
                .collect::<Vec<_>>(),
            expected
        );
        assert_eq!(reads::messages(&conn, &source)?.len(), values.len());
        let middle = ThreadId::new("middle")?;
        load::records(&conn, &records(&middle, first.clone())?)?;
        let second = exported(&conn, &middle, 20)?;
        assert_eq!(second, first);
        // A fresh run can reset the context even when it contributed no exportable message.
        rows::run(&conn, &prompt(&middle, 1, RunStatus::Failed, false, true)?)?;
        assert!(exported(&conn, &middle, 20)?.is_empty());

        let fixture = Fixture::load("decisions")?;
        let case = fixture
            .cases
            .iter()
            .find(|case| {
                case["test"] == "src/peer/handoff/ThreadHandoff.test.ts"
                    && case["out"]["events"][2]["type"] == "context-handoff.updated"
            })
            .ok_or("missing recorded import")?;
        let mut decision = fixture.decision(case)?;
        let imported = records(&decision.state.threads[0].id, second)?;
        decision.state.messages = imported.messages;
        decision.state.turn_items = imported.turn_items;
        let dir = tempfile::tempdir()?;
        let store = empty_store(dir.path(), "moved").await?;
        let plan = decide_case(&store, decision).await??;
        let handoff = plan
            .events
            .iter()
            .find_map(|event| match event {
                DomainEvent::ContextHandoffUpdated(event) => Some(&event.payload),
                _ => None,
            })
            .ok_or("missing handoff")?;
        let history = handoff.history.as_ref().ok_or("missing history")?;
        assert_eq!(
            history
                .messages
                .iter()
                .map(|m| m.text.as_str())
                .collect::<Vec<_>>(),
            expected
        );
        let rendered =
            crate::decide::handoff::history::render_history(&history.messages, &history.coverage);
        for marker in expected {
            assert!(handoff.summary_text.contains(marker));
            assert!(rendered.contains(marker));
        }
        for hidden in ["before-clear", "cancelled-queue", "rewound", "queued"] {
            assert!(!handoff.summary_text.contains(hidden));
            assert!(!rendered.contains(hidden));
        }
        store.close().await?;
        Ok(())
    }

    #[test]
    fn cuts_between_characters() {
        assert_eq!(cut("abc", 5), "abc");
        assert_eq!(cut("abc", 2), "ab");
        assert_eq!(cut("a😀b", 2), "a");
        assert_eq!(cut("a😀b", 3), "a😀");
    }

    #[test]
    fn newest_tasks_keep_their_own_reports_even_when_they_share_a_chat()
    -> Result<(), Box<dyn std::error::Error>> {
        let conn = memory()?;
        let now = DateTimeUtc::default();
        let parent = ThreadId::new("parent")?;
        let create = serde_json::from_value(json!({
            "type": "thread.create", "createdBy": "user", "creationSource": "server",
            "commandId": "create-child", "threadId": "child", "projectId": "project",
            "title": "Child", "worktreePath": "child checkout", "branch": null,
            "modelSelection": { "instanceId": "replay", "model": "default" },
            "runtimeMode": "full-access", "interactionMode": "default"
        }))?;
        let chat = new_thread(&create, now, true);
        rows::thread(&conn, &chat)?;
        let messages = vec![
            said(false, "first"),
            said(false, "last"),
            said(true, "question"),
        ];
        for message in records(&chat.id, messages)?.messages {
            rows::message(&conn, &message)?;
        }
        let rolled = prompt(&chat.id, 4, RunStatus::RolledBack, true, false)?;
        rows::run(&conn, &rolled)?;
        let mut hidden = records(&chat.id, vec![said(false, "discarded")])?
            .messages
            .remove(0);
        hidden.id = MessageId::new("discarded")?;
        hidden.run_id = Some(rolled.id);
        rows::message(&conn, &hidden)?;
        for (id, child, result, started) in [
            ("z", None, None, None),
            ("a", Some("gone"), None, Some(now)),
            ("b", Some("child"), Some("\t\u{a0}"), Some(now)),
            ("c", Some("child"), Some("task report"), Some(now)),
        ] {
            let task = serde_json::from_value(json!({
                "id": id, "threadId": parent, "runId": null, "parentNodeId": "root",
                "origin": "app_owned", "createdBy": "agent", "driver": "codex",
                "providerInstanceId": "replay", "providerThreadId": null,
                "childThreadId": child, "nativeTaskRef": null, "prompt": "Describe it",
                "title": null, "model": null, "status": "completed", "result": result,
                "startedAt": started, "completedAt": now, "updatedAt": now
            }))?;
            rows::subagent(&conn, &task)?;
        }
        assert_eq!(subagent_work(&conn, &parent, 0)?, (Vec::new(), 4));
        let (listed, omitted) = subagent_work(&conn, &parent, 3)?;
        assert_eq!(omitted, 1);
        assert_eq!(listed.len(), 3);
        assert_eq!(listed[0].task.id.as_str(), "c");
        assert_eq!(listed[0].last, None);
        assert_eq!(listed[1].task.id.as_str(), "b");
        assert_eq!(listed[1].last.as_deref(), Some("last"));
        assert_eq!(listed[0].chat, listed[1].chat);
        assert!(listed[2].chat.is_none() && listed[2].last.is_none());
        assert_eq!(subagent_folders(&conn, &parent, 3)?, ["child checkout"]);
        rows::run(
            &conn,
            &prompt(&chat.id, 5, RunStatus::Completed, true, true)?,
        )?;
        assert_eq!(subagent_work(&conn, &parent, 3)?.0[1].last, None);
        rows::run(
            &conn,
            &prompt(&parent, 1, RunStatus::Completed, true, true)?,
        )?;
        assert_eq!(subagent_work(&conn, &parent, 3)?, (Vec::new(), 0));
        assert!(subagent_folders(&conn, &parent, 3)?.is_empty());
        Ok(())
    }
}
