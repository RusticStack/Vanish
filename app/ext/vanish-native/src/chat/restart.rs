//! Starting a new chat again in the project's own folder, when its worktree fails or takes long.

use vanish_client::chat::ChatData;
use vanish_client::composer::{self, Outgoing, OutgoingTarget};
use vanish_client::contracts::{
    OrchestrationV2Run as Run, OrchestrationV2ThreadLaunchWorkspaceStrategy as Strategy,
    OrchestrationV2TurnItem as Item,
};
use vanish_client::{ChatKey, Delivery, ThreadCommand, Workspace};

use crate::live;

/// The first turn of a chat that has only this one, while no agent began it in the new worktree.
fn unstarted(data: &ChatData) -> Option<&Run> {
    let mut runs = data.runs.values();
    let (Some(run), None) = (runs.next(), runs.next()) else {
        return None;
    };
    let in_worktree = matches!(run.workspace_preparation, Some(Strategy::Worktree(_)));
    (in_worktree && run.started_at.is_none()).then_some(run)
}

pub fn possible(data: &ChatData) -> bool {
    unstarted(data).is_some()
}

/// The first message once more, for a chat in the project's folder.
fn again(data: &ChatData) -> Option<Outgoing> {
    let run = unstarted(data)?;
    let message = data.turn_items.values().find_map(|item| match &**item {
        Item::UserMessage(message) if message.run_id.as_ref() == Some(&run.id) => Some(message),
        _ => None,
    })?;
    let thread = &data.thread;
    Some(Outgoing {
        id: vanish_client::new_id(),
        target: OutgoingTarget::New {
            thread: vanish_client::new_id(),
            project: Some(thread.project_id.as_str().into()),
            workspace: Workspace::Root { branch: None },
            group: thread.group.clone().flatten(),
            title: thread.title.clone(),
        },
        text: message.text.clone(),
        context: message
            .context
            .as_ref()
            .and_then(|context| serde_json::to_value(context).ok()),
        attachments: message.attachments.clone(),
        selection: Some(run.model_selection.clone()),
        runtime_mode: thread.runtime_mode,
        interaction_mode: thread.interaction_mode,
        delivery: Delivery::Auto,
        fresh_context: false,
        compact_first: false,
        was_away: false,
    })
}

/// Sends the first message in a new chat without a worktree and removes the old chat. Gives the
/// id of the new one.
pub async fn in_project_folder(chat: ChatKey, data: &ChatData) -> Result<String, String> {
    let client = live::client().ok_or_else(|| "Not connected to a server.".to_owned())?;
    let message = again(data).ok_or_else(|| "The agent has started already.".to_owned())?;
    let sending = composer::send(&client, &chat.server, message);
    let made = sending.chat.to_string();
    sending
        .reply
        .await
        .map_err(|error| composer::error_text(&error))?;
    // The message is on its way: a chat that stays behind is no reason to say it failed.
    let remove = ThreadCommand::Delete {
        only_if_unused: false,
    };
    if let Err(error) = client.thread_command(chat, remove).await {
        eprintln!("vanish: the chat whose worktree was given up stays: {error}");
    }
    Ok(made)
}
