//! Small commands around a chat: stopping hard, waiting for a limit, moving, goals, favorites.

use serde_json::json;
use vanish_contracts::{
    ProjectEntry, ProviderRuntimeModeLimitReason as LimitReason, RuntimeMode,
    ThreadHandoffOptionsInput, ThreadHandoffOptionsOutput, ThreadHandoffTarget, ThreadId, methods,
};

use super::context::{ContextPart, shown_part};
use super::notices::{Action, MOVE_NOTICE};
use super::requests::{HandoffReview, handoff_places, scheduled_places};
use super::send::{base, resume};
use super::wire::{Reply, call, dispatch, run, send_command};
use crate::{ChatKey, Client, CommandError, Feed, FeedEvent, Id, ServerKey};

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
        Action::SetUp | Action::CheckAgain { .. } | Action::OpenMoved | Action::MoveAgain => {
            return Reply::ready(Ok(()));
        }
        Action::Resume => return resume(client, chat, None),
        Action::RetryImport => {
            return run(client, move |core| async move {
                let pending = core.with(|state| {
                    let entry = state.servers.get(&chat.server)?.chats.get(&thread)?;
                    let turn = entry
                        .data
                        .as_ref()?
                        .thread
                        .imported_turn
                        .as_ref()?
                        .as_ref()?;
                    turn.problem.as_ref().map(|_| turn.text.clone())
                });
                let Some(text) = pending else {
                    return Ok(());
                };
                // A refusal belongs to the old command. Reuse the message id so a stale click
                // can never start a second turn.
                let mut message = base(&core, &thread);
                message["messageId"] = json!(format!("{thread}:continue"));
                message["text"] = json!(text);
                dispatch(&core, &chat.server, &message).await
            });
        }
        Action::CancelHandoff { handoff } => {
            let input = json!({ "threadId": &*thread, "handoffId": handoff });
            return Reply(
                client
                    .interrupt(move |core| async move {
                        call::<methods::ThreadHandoffCancel>(&core, &chat.server, &input, false)
                            .await
                            .map(drop)
                    })
                    .0,
            );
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

/// Puts a notice away. A move that failed is forgotten by the server, and so on every device.
pub fn dismiss(
    client: &Client,
    server: &ServerKey,
    chat: Option<ChatKey>,
    notice: &str,
) -> Reply<()> {
    let Some(handoff) = notice.strip_prefix(MOVE_NOTICE) else {
        return Reply::ready(Ok(()));
    };
    let handoff = handoff.to_owned();
    act(client, server, chat, Action::CancelHandoff { handoff })
}

/// Older servers provide just the complete list.
pub enum HandoffOptions {
    List(Reply<ThreadHandoffOptionsOutput>),
    Progress(Feed<ThreadHandoffOptionsOutput>),
}

/// A single, cancellable check of the destination machines.
pub fn handoff_options(client: &Client, chat: ChatKey) -> HandoffOptions {
    if client
        .server(&chat.server)
        .and_then(|server| server.config.clone())
        .is_some_and(|config| config.environment.capabilities.handoff_progress)
        && let Ok(thread_id) = ThreadId::new(chat.thread.to_string())
    {
        return HandoffOptions::Progress(client.perform::<methods::ThreadHandoffWatch>(
            chat.server,
            &ThreadHandoffOptionsInput { thread_id },
        ));
    }
    HandoffOptions::List(run(client, move |core| async move {
        let input = json!({ "threadId": &*chat.thread });
        call::<methods::ThreadHandoffOptions>(&core, &chat.server, &input, true).await
    }))
}

impl HandoffOptions {
    /// Each answer replaces the last. Dropping this future closes the discovery stream.
    pub async fn show(self, turn: Option<&str>, mut display: impl FnMut(HandoffReview)) {
        let review = |options: ThreadHandoffOptionsOutput| {
            let places = match turn {
                Some(run) => scheduled_places(&options, run)?,
                None => handoff_places(&options),
            };
            Ok::<_, String>(HandoffReview::new(&options, places))
        };
        let result = match self {
            Self::List(reply) => reply
                .await
                .map_err(|error| error.to_string())
                .and_then(review),
            Self::Progress(mut feed) => loop {
                match feed.next().await {
                    Some(FeedEvent::Value(options)) if options.checking => match review(options) {
                        Ok(next) => display(next),
                        Err(error) => break Err(error),
                    },
                    Some(FeedEvent::Value(options)) => break review(options),
                    Some(FeedEvent::Failed(error)) => break Err(error.to_string()),
                    Some(FeedEvent::Restarted) | None => {
                        break Err(
                            "The connection changed. Refresh the list of machines.".to_owned()
                        );
                    }
                }
            },
        };
        display(result.unwrap_or_else(|problem| HandoffReview {
            problem: Some(problem),
            ..Default::default()
        }));
    }
}

/// Answers the agent's wish to move: with a place, or with no.
pub fn answer_handoff(
    client: &Client,
    chat: ChatKey,
    item: &Id,
    place: Option<ThreadHandoffTarget>,
    prompt: Option<String>,
    revision: Option<String>,
) -> Reply<()> {
    let mut input = json!({ "threadId": &*chat.thread, "turnItemId": &**item });
    if let Some(target) = &place {
        input["environmentId"] = json!(target.environment_id);
        if let Some(project) = &target.project {
            input["projectId"] = json!(project.id);
        }
        input["target"] = json!(target);
        if let Some(prompt) = prompt {
            input["continuationPrompt"] = json!(prompt);
        }
        if let Some(revision) = revision {
            input["previewRevision"] = json!(revision);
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

/// The permission modes that the user's own settings of the agent turn off in a folder, and why.
pub fn mode_limits(
    client: &Client,
    server: ServerKey,
    instance: &str,
    folder: &str,
) -> Reply<Vec<(RuntimeMode, &'static str)>> {
    let input = json!({ "instanceId": instance, "cwd": folder });
    run(client, move |core| async move {
        let found =
            call::<methods::ServerGetProviderRuntimeModeLimits>(&core, &server, &input, true)
                .await?;
        let limits = found.limits.into_iter().map(|limit| {
            let why = match limit.reason {
                LimitReason::ManagedSettings => "Your organization's Claude settings turn it off.",
                LimitReason::UserSettings => "Your Claude settings turn it off.",
                LimitReason::ProjectSettings => "This project's Claude settings turn it off.",
                LimitReason::Settings => "Claude's settings turn it off.",
            };
            (limit.mode, why)
        });
        Ok(limits.collect())
    })
}

/// What fills the context of a chat's agent, the largest first; `None` while none runs.
pub fn context_parts(client: &Client, chat: ChatKey) -> Reply<Option<Vec<ContextPart>>> {
    let input = json!({ "threadId": &*chat.thread });
    run(client, move |core| async move {
        let found = call::<methods::GetContextParts>(&core, &chat.server, &input, true).await?;
        Ok(found
            .parts
            .map(|parts| parts.into_iter().map(shown_part).collect()))
    })
}

/// What the file of a skill tells the agent.
pub fn skill_text(client: &Client, server: ServerKey, folder: &str, path: &str) -> Reply<String> {
    let input = json!({ "cwd": folder, "relativePath": path });
    run(client, move |core| async move {
        let file = call::<methods::ProjectsReadFile>(&core, &server, &input, true).await?;
        let text = without_head(&file.contents).trim();
        if file.exists == Some(false) || file.truncated || text.is_empty() {
            return Err(CommandError::Refused {
                tag: None,
                message: "The skill's file could not be read in full.".to_owned(),
            });
        }
        Ok(text.to_owned())
    })
}

/// A Markdown file without the block between two lines of dashes at its start.
fn without_head(text: &str) -> &str {
    let text = text.trim_start_matches('\u{feff}');
    let mut lines = text.split_inclusive('\n');
    if lines.next().is_none_or(|first| first.trim_end() != "---") {
        return text;
    }
    let mut end = 0;
    for line in text.split_inclusive('\n') {
        end += line.len();
        if end > line.len() && line.trim_end() == "---" {
            return &text[end..];
        }
    }
    text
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

#[cfg(test)]
mod tests {
    use super::without_head;

    #[test]
    fn a_skill_is_inserted_without_the_head_of_its_file() {
        assert_eq!(without_head("---\nname: a\n---\nDo it.\n"), "Do it.\n");
        assert_eq!(without_head("---\r\nname: a\r\n---\r\nDo it."), "Do it.");
        assert_eq!(without_head("Do it.\n---\n"), "Do it.\n---\n");
        assert_eq!(without_head("---\nnever closed"), "---\nnever closed");
    }
}
