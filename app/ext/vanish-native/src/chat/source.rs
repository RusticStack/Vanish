//! A chat of the client in the shape the timeline takes.

use std::sync::Arc;

use vanish_client::chat::{ChatData, Records, Row, Thread};
use vanish_client::contracts::{
    self as contracts, OrchestrationV2ProjectedTurnItem as ProjectedItem,
    OrchestrationV2TurnItem as Item, WorktreeSetupSnapshot,
};
use vanish_client::{ChatKey, ChatSnapshot, Client, PendingMessage};
use vanish_timeline::{ChatContext, ClientState, SubagentRequest};

use super::rows::wire;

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

pub fn context(data: &ChatData, has_more_history: bool) -> ChatContext {
    ChatContext {
        thread: Some(Thread::clone(&data.thread)),
        runs: values(&data.runs),
        attempts: values(&data.attempts),
        nodes: values(&data.nodes),
        plans: values(&data.plans),
        checkpoints: values(&data.checkpoints),
        runtime_requests: values(&data.runtime_requests),
        provider_threads: values(&data.provider_threads),
        provider_sessions: values(&data.provider_sessions),
        provider_turns: values(&data.provider_turns),
        context_handoffs: values(&data.context_handoffs),
        checkpoint_scopes: values(&data.checkpoint_scopes),
        has_more_history,
    }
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
        let kind = match wire(&request.kind).as_str() {
            "user_input" | "mcp_elicitation" => SubagentRequest::UserInput,
            _ => SubagentRequest::Approval,
        };
        Some((child.to_owned(), kind))
    });
    let oldest = chat.pending.first();
    ClientState {
        sending: oldest.is_some(),
        compacting: false,
        send_started_at: oldest.map(|message| message.created_at.epoch_millis()),
        can_rollback: provider.and_then(|provider| provider.supports_conversation_rollback)
            != Some(false),
        subagent_requests: subagent_requests.collect(),
        history_gaps: Vec::new(),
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
    let item = serde_json::json!({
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
        .map(|config| wire(&config.environment.platform.os) == "windows");
    (root, windows.unwrap_or(cfg!(windows)))
}
