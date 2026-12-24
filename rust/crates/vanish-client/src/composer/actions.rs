//! Small commands around a chat: stopping hard, waiting for a limit, moving, goals, favorites.

use serde_json::json;
use vanish_contracts::{ProjectEntry, ThreadHandoffOptionsOutput, methods};

use super::notices::Action;
use super::send::{base, resume};
use super::wire::{Reply, call, dispatch, run, send_command};
use crate::{ChatKey, Client, Id, ServerKey};

/// Does what a notice offers.
pub fn act(
    client: &Client,
    server: &ServerKey,
    chat: Option<ChatKey>,
    action: Action,
) -> Reply<()> {
    if let Action::CheckAgain { instance } = &action {
        let input = json!({ "instanceId": instance, "fresh": true, "refreshModels": true });
        let server = server.clone();
        return run(client, move |core| async move {
            call::<methods::ServerRefreshProviders>(&core, &server, &input, true)
                .await
                .map(drop)
        });
    }
    let Some(chat) = chat else {
        return Reply::ready(Ok(()));
    };
    let thread = chat.thread.clone();
    let (run_id, reset_at, field, on) = match action {
        Action::SetUp | Action::CheckAgain { .. } => return Reply::ready(Ok(())),
        Action::Resume => return resume(client, chat, None),
        Action::CancelHandoff { handoff } => {
            let input = json!({ "threadId": &*thread, "handoffId": handoff });
            return run(client, move |core| async move {
                call::<methods::ThreadHandoffCancel>(&core, &chat.server, &input, false)
                    .await
                    .map(drop)
            });
        }
        Action::AutoResume { run, reset_at, on } => (run, reset_at, "autoResume", on),
        Action::Snooze { run, reset_at, on } => (run, reset_at, "snooze", on),
    };
    let mut recovery = json!({ "runId": &*run_id, "resetAt": reset_at });
    recovery[field] = json!(on);
    let command = json!({
        "type": "thread.metadata.update",
        "commandId": &*crate::new_id(),
        "threadId": &*thread,
        "limitRecovery": recovery,
    });
    send_command(client, &chat, command)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GoalStep {
    Resume,
    Clear,
}

/// Goes on with a paused goal, or drops it.
pub fn change_goal(client: &Client, chat: ChatKey, step: GoalStep) -> Reply<()> {
    run(client, move |core| async move {
        let mut message = base(&core, &chat.thread);
        message["text"] = json!(match step {
            GoalStep::Resume => "/goal resume",
            GoalStep::Clear => "/goal clear",
        });
        dispatch(&core, &chat.server, &message).await
    })
}

/// Where the chat can go on when the agent asks to move.
pub fn handoff_options(client: &Client, chat: ChatKey) -> Reply<ThreadHandoffOptionsOutput> {
    run(client, move |core| async move {
        let input = json!({ "threadId": &*chat.thread });
        call::<methods::ThreadHandoffOptions>(&core, &chat.server, &input, true).await
    })
}

/// Answers the agent's wish to move: with a place, or with no.
pub fn answer_handoff(
    client: &Client,
    chat: ChatKey,
    item: &Id,
    place: Option<(String, Option<Id>)>,
) -> Reply<()> {
    let mut input = json!({ "threadId": &*chat.thread, "turnItemId": &**item });
    if let Some((environment, project)) = &place {
        input["environmentId"] = json!(environment);
        if let Some(project) = project {
            input["projectId"] = json!(&**project);
        }
    }
    run(client, move |core| async move {
        if place.is_some() {
            call::<methods::ThreadHandoffStart>(&core, &chat.server, &input, false)
                .await
                .map(drop)
        } else {
            call::<methods::ThreadHandoffCancel>(&core, &chat.server, &input, false)
                .await
                .map(drop)
        }
    })
}

/// Marks a model as a favorite, or no longer.
pub fn set_favorite(
    client: &Client,
    server: ServerKey,
    instance: &str,
    model: &str,
    on: bool,
) -> Reply<()> {
    let switch = json!({ "provider": instance, "model": model, "favorite": on });
    let input = json!({ "patch": { "setModelFavorites": [switch] } });
    run(client, move |core| async move {
        call::<methods::ServerUpdateSettings>(&core, &server, &input, true)
            .await
            .map(drop)
    })
}

/// Files and folders of a project folder that match. Without a query only its files.
pub fn find_files(
    client: &Client,
    server: ServerKey,
    folder: &str,
    query: &str,
) -> Reply<Vec<ProjectEntry>> {
    let query = query.trim();
    let mut input = json!({ "cwd": folder, "query": query, "limit": super::MAX_FILES });
    if query.is_empty() {
        input["kind"] = json!("file");
    }
    run(client, move |core| async move {
        call::<methods::ProjectsSearchEntries>(&core, &server, &input, true)
            .await
            .map(|found| found.entries)
    })
}
