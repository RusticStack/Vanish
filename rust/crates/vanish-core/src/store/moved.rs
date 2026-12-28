//! Chats that move between two servers of one person: what the one reads and the other writes.

use serde::{Deserialize, Serialize};
use vanish_contracts::{
    ChatAttachment, DateTimeUtc, EventId, MessageId, OrchestrationV2Actor,
    OrchestrationV2AppThread, OrchestrationV2CommandThreadCreate,
    OrchestrationV2ConversationMessage, OrchestrationV2CreationSource,
    OrchestrationV2DomainEventThreadArchivedType as ThreadEvent, OrchestrationV2ImportedTurn,
    OrchestrationV2LatestVisibleMessageSummaryRole as Role,
    OrchestrationV2PendingBackgroundTask as PendingTask, OrchestrationV2Run,
    OrchestrationV2Subagent, OrchestrationV2ThreadHistoryOrigin, OrchestrationV2TurnItem,
    OrchestrationV2TurnItemAssistantMessage, OrchestrationV2TurnItemHandoffRequest,
    OrchestrationV2TurnItemStatus, OrchestrationV2TurnItemUserMessage,
    OrchestrationV2UserMessageInputIntent, ThreadId, TurnItemId,
};
use vanish_db::rusqlite::Connection;

use super::{Tx, commit, load, reads, rows};
use crate::decide::metadata::new_thread;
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

/// What user and agent said to each other, newest first, until `take` has enough.
pub fn conversation(
    conn: &Connection,
    thread_id: &ThreadId,
    limits: ConversationLimits,
    mut take: impl FnMut(MovedMessage) -> bool,
) -> Result<(), Error> {
    let mut statement = conn.prepare_cached(
        "SELECT body FROM messages
         WHERE thread_id = ?1 AND json_extract(body, '$.role') IN ('user', 'assistant')
         ORDER BY created_at DESC, id DESC LIMIT ?2",
    )?;
    let limit = i64::try_from(limits.messages).unwrap_or(i64::MAX);
    let mut found = statement.query(vanish_db::rusqlite::params![thread_id.as_str(), limit])?;
    while let Some(row) = found.next()? {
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
    }
    Ok(())
}

/// What decides whether a chat may go now.
#[derive(Debug, Clone, PartialEq)]
pub struct Readiness {
    /// A turn runs, or is about to.
    pub running: bool,
    pub queued: bool,
    /// Its subagents outlive their turn and still change its files.
    pub subagents_work: bool,
    /// When the newest run was asked for.
    pub asked_at: Option<DateTimeUtc>,
    /// When the newest message to its agent was written.
    pub written_at: Option<DateTimeUtc>,
}

pub fn readiness(conn: &Connection, thread_id: &ThreadId) -> Result<Readiness, Error> {
    let id = [thread_id.as_str()];
    let mut statement = conn.prepare_cached(
        "SELECT status FROM runs WHERE thread_id = ?1
           AND status IN ('queued', 'preparing', 'starting', 'running', 'waiting')",
    )?;
    let live = statement
        .query_map(id, |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    let newest: Option<OrchestrationV2Run> = rows::one(
        conn,
        "run",
        "SELECT body FROM runs WHERE thread_id = ?1 ORDER BY ordinal DESC LIMIT 1",
        id,
    )?;
    let written: Option<OrchestrationV2ConversationMessage> = rows::one(
        conn,
        "message",
        "SELECT body FROM messages
         WHERE thread_id = ?1 AND json_extract(body, '$.role') = 'user'
         ORDER BY created_at DESC, id DESC LIMIT 1",
        id,
    )?;
    let shell = crate::read::thread_shell(conn, thread_id)?;
    Ok(Readiness {
        running: live.iter().any(|status| status != "queued"),
        queued: live.iter().any(|status| status == "queued"),
        subagents_work: shell.is_some_and(|shell| {
            let mut tasks = shell.pending_background_tasks.iter();
            tasks.any(|task| matches!(task, PendingTask::Subagent(_)))
        }),
        asked_at: newest.map(|run| run.requested_at),
        written_at: written.map(|message| message.created_at),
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

/// A subagent of a chat, with what a chat that goes on elsewhere has to know of it.
#[derive(Debug, Clone, PartialEq)]
pub struct SubagentWork {
    pub task: OrchestrationV2Subagent,
    /// The chat it ran in, when it had one here.
    pub chat: Option<OrchestrationV2AppThread>,
    /// What it said last there, looked up only when its task has no result.
    pub last: Option<String>,
}

/// The newest `limit` subagents, newest first, and how many there are besides.
pub fn subagent_work(
    conn: &Connection,
    thread_id: &ThreadId,
    limit: usize,
) -> Result<(Vec<SubagentWork>, usize), Error> {
    let tasks = reads::subagents(conn, thread_id)?;
    let left_out = tasks.len().saturating_sub(limit);
    let mut listed = Vec::new();
    for task in tasks.into_iter().rev().take(limit) {
        let chat = match &task.child_thread_id {
            Some(id) => reads::thread(conn, id)?,
            None => None,
        };
        let has_result = task
            .result
            .as_deref()
            .is_some_and(|text| !text.trim().is_empty());
        let said: Option<OrchestrationV2ConversationMessage> = match &chat {
            Some(chat) if !has_result => rows::one(
                conn,
                "message",
                "SELECT body FROM messages
                 WHERE thread_id = ?1 AND json_extract(body, '$.role') = 'assistant'
                 ORDER BY created_at DESC, id DESC LIMIT 1",
                [chat.id.as_str()],
            )?,
            _ => None,
        };
        listed.push(SubagentWork {
            task,
            chat,
            last: said.map(|message| message.text),
        });
    }
    Ok((listed, left_out))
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
    use super::cut;

    #[test]
    fn cuts_between_characters() {
        assert_eq!(cut("abc", 5), "abc");
        assert_eq!(cut("abc", 2), "ab");
        assert_eq!(cut("a😀b", 2), "a");
        assert_eq!(cut("a😀b", 3), "a😀");
    }
}
