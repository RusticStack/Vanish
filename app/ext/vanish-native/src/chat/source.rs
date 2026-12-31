//! A chat of the client in the shape the timeline takes.

use std::sync::{Arc, Weak};

use indexmap::IndexMap;
use serde::Deserialize as _;
use serde_json::Value;
use vanish_client::chat::{
    ChatData, Checkpoint, CheckpointScope, ContextHandoff, ExecutionNode, ProviderSession,
    ProviderThread, ProviderTurn, Records, Row, Run, RunAttempt, RuntimeRequest, Thread,
};
use vanish_client::contracts::{
    self as contracts, OrchestrationV2ProjectedTurnItem as ProjectedItem,
    OrchestrationV2TurnItem as Item, WorktreeSetupSnapshot,
};
use vanish_client::{ChatKey, ChatSnapshot, Client, Id, PendingMessage};
use vanish_timeline::{ChatContext, ClientState, SubagentRequest};

fn values<T: Clone>(records: &Records<T>) -> Vec<T> {
    records.values().map(|record| T::clone(record)).collect()
}

fn projected(row: &Row, item: &Item, position: usize) -> Option<ProjectedItem> {
    Some(ProjectedItem {
        position: position as u64,
        visibility: row.visibility,
        source_thread_id: contracts::ThreadId::new(&*row.source_thread).ok()?,
        source_item_id: contracts::TurnItemId::new(&*row.item_id).ok()?,
        item: item.clone(),
    })
}

/// Everything the chat shows, oldest first.
pub fn items(data: &ChatData) -> Vec<ProjectedItem> {
    let rows = data.timeline().enumerate();
    rows.filter_map(|(position, (row, item))| projected(row, item, position))
        .collect()
}

/// One item of the chat. The newest are looked at first: they change.
pub fn item(data: &ChatData, id: &str) -> Option<ProjectedItem> {
    let position = data.rows.iter().rposition(|row| *row.item_id == *id)?;
    let row = &data.rows[position];
    projected(row, data.row_item(row)?, position)
}

/// The text of an item that streams.
pub fn text(item: &Item) -> Option<&str> {
    match item {
        Item::AssistantMessage(answer) => Some(&answer.text),
        Item::Reasoning(thought) => Some(&thought.text),
        Item::ProposedPlan(plan) => Some(&plan.markdown),
        _ => None,
    }
}

macro_rules! seen {
    ($($table:ident: $record:ty,)+) => {
        /// Which tables of a chat the timeline has. The client changes a table in place, or in a new
        /// one while a reader holds it; a `Weak` makes it always a new one, without a copy.
        #[derive(Default)]
        pub struct Seen {
            thread: Weak<Thread>,
            $($table: Weak<IndexMap<Id, Arc<$record>>>,)+
            has_more_history: bool,
        }

        impl Seen {
            /// Whether the timeline has to hear of the context again.
            pub fn differs(&self, data: &ChatData, has_more_history: bool) -> bool {
                self.has_more_history != has_more_history
                    || self.thread.as_ptr() != Arc::as_ptr(&data.thread)
                    $(|| self.$table.as_ptr() != Arc::as_ptr(&data.$table))+
            }

            /// Copies the tables that differ into the context.
            pub fn update(&mut self, context: &mut ChatContext, data: &ChatData, has_more_history: bool) {
                context.has_more_history = has_more_history;
                self.has_more_history = has_more_history;
                if self.thread.as_ptr() != Arc::as_ptr(&data.thread) {
                    context.thread = Some(Thread::clone(&data.thread));
                    self.thread = Arc::downgrade(&data.thread);
                }
                $(if self.$table.as_ptr() != Arc::as_ptr(&data.$table) {
                    context.$table = values(&data.$table);
                    self.$table = Arc::downgrade(&data.$table);
                })+
            }
        }
    };
}

seen! {
    runs: Run,
    attempts: RunAttempt,
    nodes: ExecutionNode,
    checkpoints: Checkpoint,
    runtime_requests: RuntimeRequest,
    provider_threads: ProviderThread,
    provider_sessions: ProviderSession,
    provider_turns: ProviderTurn,
    context_handoffs: ContextHandoff,
    checkpoint_scopes: CheckpointScope,
}

/// What this client knows and the server's record of the chat does not say.
pub fn client_state(
    client: &Client,
    chat: &ChatSnapshot,
    setup: Option<Arc<WorktreeSetupSnapshot>>,
) -> ClientState {
    let server = client.server(&chat.key.server);
    let data = chat.data.as_deref();
    let provider = data.and_then(|data| {
        let config = server.as_ref()?.config.as_ref()?;
        let instance = &data.thread.model_selection.instance_id;
        config
            .providers
            .iter()
            .find(|provider| provider.instance_id == *instance)
    });
    let children = data.into_iter().flat_map(|data| data.subagents.values());
    let subagent_requests = children.filter_map(|agent| {
        let child = agent.child_thread_id.as_ref()?.as_str();
        let thread = server.as_ref()?.chats.threads.get(child)?;
        let request = thread.pending_runtime_request.as_ref()?;
        let kind = match request.kind.as_str() {
            "user_input" | "mcp_elicitation" => SubagentRequest::UserInput,
            _ => SubagentRequest::Approval,
        };
        Some((child.to_owned(), kind))
    });
    let oldest = chat.pending.first();
    ClientState {
        sending: oldest.is_some(),
        send_started_at: oldest.map(|message| message.created_at.epoch_millis()),
        can_rollback: provider.and_then(|provider| provider.supports_conversation_rollback)
            != Some(false)
            && !matches!(
                data.and_then(|data| data.thread.handoff.as_ref()),
                Some(
                    contracts::OrchestrationV2ThreadHandoff::Departing(_)
                        | contracts::OrchestrationV2ThreadHandoff::Departed(_)
                )
            ),
        subagent_requests: subagent_requests.collect(),
        worktree_setup: setup,
        optimistic_messages: chat
            .pending
            .iter()
            .filter_map(|message| pending(&chat.key, message))
            .map(Arc::new)
            .collect(),
    }
}

/// A message on its way, as the item it will become.
fn pending(chat: &ChatKey, message: &PendingMessage) -> Option<ProjectedItem> {
    // Files are shown once the server has them; until then only their names are known.
    let attachments = message.attachments.iter().filter(|file| {
        serde_json::from_value::<contracts::ChatAttachment>((*file).clone()).is_ok()
    });
    // One that cannot be read must not hide the message.
    let context = message
        .context
        .as_ref()
        .filter(|context| contracts::OrchestrationMessageContext::deserialize(&***context).is_ok());
    let mut item = serde_json::json!({
        "type": "user_message",
        "id": &*message.message_id,
        "threadId": &*chat.thread,
        "runId": null,
        "nodeId": null,
        "providerThreadId": null,
        "providerTurnId": null,
        "nativeItemRef": null,
        "parentItemId": null,
        "ordinal": 0,
        "status": "pending",
        "title": null,
        "startedAt": message.created_at,
        "completedAt": null,
        "updatedAt": message.created_at,
        "createdBy": "user",
        "creationSource": "web",
        "messageId": &*message.message_id,
        "inputIntent": "turn_start",
        "text": message.text,
        "attachments": attachments.collect::<Vec<_>>(),
    });
    if let Some(context) = context {
        item["context"] = Value::clone(context);
    }
    serde_json::from_value(serde_json::json!({
        "position": 0,
        "visibility": "local",
        "sourceThreadId": &*chat.thread,
        "sourceItemId": &*message.message_id,
        "item": item,
    }))
    .ok()
}

/// The folder the chat works in, and whether its server runs on Windows.
pub fn workspace(client: &Client, chat: &ChatKey, thread: &Thread) -> (Option<String>, bool) {
    let Some(server) = client.server(&chat.server) else {
        return (None, cfg!(windows));
    };
    let project = server.chats.projects.get(thread.project_id.as_str());
    let root = thread
        .worktree_path
        .clone()
        .or_else(|| Some(project?.workspace_root.clone()));
    let windows = server
        .config
        .as_ref()
        .map(|config| config.environment.platform.os.as_str() == "windows");
    (root, windows.unwrap_or(cfg!(windows)))
}
