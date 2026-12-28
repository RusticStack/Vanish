//! What leaves the composer: messages, answers, and going on with work that stopped.

use std::collections::BTreeMap;
use std::rc::Rc;

use serde_json::{Value, json};
use vanish_contracts::{
    ChatAttachment, ModelSelection, OrchestrationV2RunModes as RunModes,
    OrchestrationV2RuntimeRequestStatus as RequestStatus, ProviderApprovalDecision,
    ProviderInteractionMode, RuntimeMode, SecretStorePastedResult, ThreadGroup, methods,
};

use super::queue::{self, SendNow};
use super::requests::ProposedPlan;
use super::secrets::{PastedKey, secret_reference, without_keys};
use super::turn::{active_run, resumable_run};
use super::wire::{Reply, call, dispatch, run, send_command};
use crate::chat::ChatData;
use crate::commands;
use crate::core::Core;
use crate::{
    ChatKey, Client, CommandError, Delivery, Id, NewChat, SendMessage, ServerKey, ThreadCommand,
    Workspace,
};

const CONTINUE: &str = "Continue where you left off.";
const IMPLEMENT: &str = "PLEASE IMPLEMENT THIS PLAN:\n";
const SIDE_CHAT: &str = "Side chat";
/// For a failure whose own words could hold what the user typed.
const SECRET_FAILED: &str = "Could not answer the request. Try again.";
const KEYS_FAILED: &str = "Could not secure all keys. Try again.";

/// A message as the user wrote it, ready for the server.
#[derive(Debug, Clone)]
pub struct Outgoing {
    /// Of the message. Sent again with the same one, it is no second message.
    pub id: Id,
    pub target: OutgoingTarget,
    pub text: String,
    pub context: Option<Value>,
    pub attachments: Vec<ChatAttachment>,
    pub selection: Option<ModelSelection>,
    pub runtime_mode: RuntimeMode,
    pub interaction_mode: ProviderInteractionMode,
    pub delivery: Delivery,
    pub fresh_context: bool,
    /// The conversation is summarized before this message is read.
    pub compact_first: bool,
    /// It was sent while the server could not be reached. What the chat may do can have been
    /// changed since, on another device, and stays so.
    pub was_away: bool,
}

/// Where a message goes.
#[expect(
    clippy::large_enum_variant,
    reason = "there is one at a time, for the message being sent"
)]
#[derive(Debug, Clone)]
pub enum OutgoingTarget {
    Chat(Id),
    New {
        /// The id it gets.
        thread: Id,
        /// `None`: the server keeps a project for chats that have none.
        project: Option<Id>,
        workspace: Workspace,
        group: Option<ThreadGroup>,
        /// What the chat is called at first.
        title: String,
    },
}

fn wrong(message: &str) -> CommandError {
    CommandError::Refused {
        tag: None,
        message: message.to_owned(),
    }
}

pub(super) fn base(core: &Core, thread: &str) -> Value {
    json!({
        "type": "message.dispatch",
        "commandId": &*crate::new_id(),
        "createdBy": "user",
        "creationSource": core.settings.creation_source,
        "threadId": thread,
        "messageId": &*crate::new_id(),
        "attachments": [],
        "dispatchMode": { "type": "start_immediately" },
    })
}

/// Reads the chat as the client holds it now.
fn read_chat<T>(core: &Core, chat: &ChatKey, read: impl FnOnce(&ChatData) -> T) -> Option<T> {
    core.with(|state| {
        let entry = state.servers.get(&chat.server)?.chats.get(&chat.thread)?;
        entry.data.as_deref().map(read)
    })
}

async fn thread_command(
    core: &Rc<Core>,
    chat: &ChatKey,
    command: ThreadCommand,
) -> Result<(), CommandError> {
    commands::thread_command(core.clone(), chat.clone(), command)
        .await
        .map(drop)
}

/// Whether the server runs each message with the modes it was sent with.
fn keeps_modes(core: &Core, server: &ServerKey) -> bool {
    core.with(|state| {
        let config = state.servers.get(server)?.config.as_ref()?;
        Some(config.environment.capabilities.message_modes)
    }) == Some(true)
}

/// Sets what a chat may do, where it differs from what it is.
async fn set_modes(
    core: &Rc<Core>,
    chat: &ChatKey,
    runtime: RuntimeMode,
    interaction: ProviderInteractionMode,
) -> Result<(), CommandError> {
    let current = read_chat(core, chat, |data| {
        (data.thread.runtime_mode, data.thread.interaction_mode)
    });
    if current.map(|modes| modes.0) != Some(runtime) {
        thread_command(core, chat, ThreadCommand::SetRuntimeMode(runtime)).await?;
    }
    if current.map(|modes| modes.1) != Some(interaction) {
        thread_command(core, chat, ThreadCommand::SetInteractionMode(interaction)).await?;
    }
    Ok(())
}

/// A message on its way.
pub struct Sending {
    pub chat: Id,
    pub message: Id,
    pub reply: Reply<()>,
}

/// Sends a message, making its chat first when it is a new one.
pub fn send(client: &Client, server: &ServerKey, message: Outgoing) -> Sending {
    let thread = match &message.target {
        OutgoingTarget::Chat(thread) => thread.clone(),
        OutgoingTarget::New { thread, .. } => thread.clone(),
    };
    let chat = ChatKey {
        server: server.clone(),
        thread: thread.clone(),
    };
    let id = message.id.clone();
    let reply = run(client, move |core| async move {
        deliver(&core, chat, message).await
    });
    Sending {
        chat: thread,
        message: id,
        reply,
    }
}

async fn deliver(core: &Rc<Core>, chat: ChatKey, message: Outgoing) -> Result<(), CommandError> {
    let mut delivery = message.delivery;
    let mut new_chat = None;
    let mut modes = None;
    match message.target {
        OutgoingTarget::New {
            thread: _,
            project,
            workspace,
            group,
            title,
        } => {
            new_chat = Some(NewChat {
                project: match project {
                    Some(project) => project,
                    None => project_of_none(core, &chat.server).await?,
                },
                title,
                generate_title: true,
                model_selection: message
                    .selection
                    .clone()
                    .ok_or_else(|| wrong("Choose a model first."))?,
                runtime_mode: message.runtime_mode,
                interaction_mode: message.interaction_mode,
                workspace,
                group,
            });
        }
        OutgoingTarget::Chat(_) => {
            if !message.was_away || !keeps_modes(core, &chat.server) {
                set_modes(core, &chat, message.runtime_mode, message.interaction_mode).await?;
            }
            modes = Some(RunModes {
                runtime_mode: message.runtime_mode,
                interaction_mode: message.interaction_mode,
            });
            if message.fresh_context && delivery == Delivery::Steer {
                delivery = Delivery::Queue;
            }
            if message.compact_first {
                let mut compact = base(core, &chat.thread);
                compact["commandId"] = json!(format!("compact:{}", message.id));
                compact["messageId"] = json!(format!("compact-{}", message.id));
                compact["text"] = json!("/compact");
                compact["idleCompaction"] = json!("onReturn");
                compact["modes"] = json!(modes);
                if let Some(selection) = &message.selection {
                    compact["modelSelection"] = json!(selection);
                }
                dispatch(core, &chat.server, &compact).await?;
                delivery = Delivery::Queue;
            }
        }
    }
    let send = SendMessage {
        thread: chat.thread,
        text: message.text,
        attachments: message.attachments,
        context: message.context,
        title_seed: None,
        model_selection: message.selection,
        modes,
        delivery,
        fresh_context: message.fresh_context,
        new_chat,
    };
    commands::send_message(core.clone(), chat.server, send, message.id).await
}

/// The project of chats without a project. The server makes it with the first of them.
async fn project_of_none(core: &Core, server: &ServerKey) -> Result<Id, CommandError> {
    let made = call::<methods::ProjectsEnsureScratch>(core, server, &json!({}), true).await?;
    Ok(made.project_id.as_str().into())
}

/// Goes on with the turn that was cut off, or with the messages that wait behind it.
pub fn resume(client: &Client, chat: ChatKey, selection: Option<ModelSelection>) -> Reply<()> {
    run(client, move |core| async move {
        let state = read_chat(&core, &chat, |data| {
            let run = active_run(data).is_none().then(|| resumable_run(data));
            (run.flatten(), queue::held(data))
        });
        let Some((run, held)) = state else {
            return Err(wrong("The chat is still loading."));
        };
        if let Some(run) = run {
            let mut go_on = base(&core, &chat.thread);
            go_on["text"] = json!(CONTINUE);
            go_on["manualContinuationOfRunId"] = json!(&*run);
            if let Some(selection) = selection {
                go_on["modelSelection"] = json!(selection);
            }
            dispatch(&core, &chat.server, &go_on).await?;
        } else if !held {
            return Err(wrong("There is nothing to go on with."));
        }
        if held {
            thread_command(&core, &chat, ThreadCommand::ResumeQueue { run: None }).await?;
        }
        Ok(())
    })
}

/// Sends a waiting message before its time.
pub fn send_queued(client: &Client, chat: ChatKey, run_id: Id) -> Reply<()> {
    run(client, move |core| async move {
        let way = read_chat(&core, &chat, |data| queue::send_now(data, &run_id))
            .ok_or_else(|| wrong("The chat is still loading."))?
            .map_err(|why| wrong(&why))?;
        let command = match way {
            SendNow::Start => ThreadCommand::ResumeQueue { run: Some(run_id) },
            SendNow::Steer { target } => ThreadCommand::PromoteQueued {
                queued_run: run_id,
                target_run: target,
            },
        };
        thread_command(&core, &chat, command).await
    })
}

/// What a waiting message is to be.
#[derive(Debug, Clone)]
pub struct QueuedEdit {
    pub text: String,
    pub context: Option<Value>,
    pub attachments: Vec<ChatAttachment>,
    /// Another model than it waits with.
    pub selection: Option<ModelSelection>,
    /// Other modes than it waits with.
    pub modes: Option<RunModes>,
}

/// Changes a waiting message.
pub fn edit_queued(client: &Client, chat: &ChatKey, run: &str, edit: QueuedEdit) -> Reply<()> {
    // Without a context the server keeps the old one.
    let none = || json!({ "version": 1, "records": [] });
    let mut command = json!({
        "type": "queued-run.edit",
        "commandId": &*crate::new_id(),
        "threadId": &*chat.thread,
        "runId": run,
        "text": edit.text,
        "context": edit.context.unwrap_or_else(none),
        "attachments": edit.attachments,
    });
    if let Some(selection) = edit.selection {
        command["modelSelection"] = json!(selection);
    }
    if let Some(modes) = edit.modes {
        command["modes"] = json!(modes);
    }
    send_command(client, chat, command)
}

/// Another model for the next turn. Another account hands the conversation over.
pub fn set_selection(client: &Client, chat: ChatKey, selection: ModelSelection) -> Reply<()> {
    run(client, move |core| async move {
        let same_account = read_chat(&core, &chat, |data| {
            data.thread.model_selection.instance_id == selection.instance_id
        });
        if same_account == Some(false) {
            let switch = json!({
                "type": "provider.switch",
                "commandId": &*crate::new_id(),
                "threadId": &*chat.thread,
                "modelSelection": selection,
            });
            return dispatch(&core, &chat.server, &switch).await;
        }
        thread_command(&core, &chat, ThreadCommand::SetModelSelection(selection)).await
    })
}

/// An answer to a request of the agent.
#[derive(Debug, Clone)]
pub enum RequestAnswer {
    Decision {
        decision: ProviderApprovalDecision,
        feedback: Option<String>,
    },
    Answers {
        answers: Value,
        /// By question.
        files: BTreeMap<String, Vec<ChatAttachment>>,
    },
    Dismissed,
}

impl RequestAnswer {
    /// The answer as a value, to tell equal answers from different ones.
    #[must_use]
    pub fn value(&self) -> Value {
        match self {
            Self::Decision { decision, feedback } => json!([decision, feedback]),
            Self::Answers { answers, files } => json!([answers, files]),
            Self::Dismissed => Value::Null,
        }
    }
}

/// Answers a request with a command id of the caller, so that a repeated answer counts once.
pub fn answer_request(
    client: &Client,
    chat: &ChatKey,
    request: &Id,
    answer: RequestAnswer,
    command_id: &str,
) -> Reply<()> {
    let request = request.clone();
    let mut attached = BTreeMap::new();
    let command = match answer {
        RequestAnswer::Decision { decision, feedback } => ThreadCommand::Approve {
            request,
            decision,
            feedback,
        },
        RequestAnswer::Answers { answers, files } => {
            attached = files;
            ThreadCommand::Answer { request, answers }
        }
        RequestAnswer::Dismissed => ThreadCommand::DismissQuestion { request },
    };
    let mut command = command.wire(&chat.thread, command_id);
    if !attached.is_empty() {
        command["attachmentsByQuestionId"] = json!(attached);
    }
    send_command(client, chat, command)
}

/// Gives the agent a secret, or declines. `values` are by the names of the request's fields; one
/// without a name is the only one. Never sent twice: after a lost connection the user decides.
pub fn answer_secret(
    client: &Client,
    chat: &ChatKey,
    item: &Id,
    values: Option<Vec<(String, String)>>,
) -> Reply<()> {
    let answer = match values {
        None => json!({ "type": "decline" }),
        Some(mut values) => {
            for (_, value) in &mut values {
                *value = value.trim().to_owned();
            }
            values.retain(|(_, value)| !value.is_empty());
            match values.as_slice() {
                [] => return Reply::ready(Err(wrong("Type a value first."))),
                [(name, value)] if name.is_empty() => json!({ "type": "save", "secret": value }),
                _ => {
                    let fields: serde_json::Map<String, Value> = values
                        .into_iter()
                        .map(|(name, value)| (name, Value::String(value)))
                        .collect();
                    json!({ "type": "save", "values": fields })
                }
            }
        }
    };
    let input = json!({ "threadId": &*chat.thread, "turnItemId": &**item, "answer": answer });
    let server = chat.server.clone();
    run(client, move |core| async move {
        let result = call::<methods::SecretsAnswerRequest>(&core, &server, &input, false).await;
        result
            .map(drop)
            .map_err(|error| without_value(error, SECRET_FAILED))
    })
}

/// A failure that cannot repeat what was typed: only the server's own refusals and the
/// connection's words pass.
fn without_value(error: CommandError, instead: &str) -> CommandError {
    match error {
        CommandError::Refused {
            tag: Some(tag),
            message,
        } if matches!(
            tag.as_str(),
            "SecretRequestError" | "EnvironmentAuthorizationError"
        ) =>
        {
            CommandError::Refused {
                tag: Some(tag),
                message,
            }
        }
        CommandError::NotConnected(_) | CommandError::ConnectionLost | CommandError::Stopped => {
            error
        }
        _ => wrong(instead),
    }
}

async fn store_secret(
    core: &Core,
    server: &ServerKey,
    thread: &str,
    value: &str,
) -> Result<SecretStorePastedResult, CommandError> {
    let input = json!({ "threadId": thread, "value": value });
    call::<methods::SecretsStorePasted>(core, server, &input, false)
        .await
        .map_err(|error| without_value(error, KEYS_FAILED))
}

/// Keeps the keys of a pasted text in private files. Gives the text with the files' names.
pub fn secure_text(
    client: &Client,
    chat: ChatKey,
    text: String,
    keys: Vec<PastedKey>,
) -> Reply<String> {
    run(client, move |core| async move {
        let mut files = Vec::with_capacity(keys.len());
        for key in &keys {
            files.push(
                store_secret(&core, &chat.server, &chat.thread, &key.value)
                    .await?
                    .file,
            );
        }
        Ok(without_keys(&text, &keys, &files))
    })
}

/// Keeps one typed value. Gives the text for the message.
pub fn keep_secret(client: &Client, chat: ChatKey, name: String, value: String) -> Reply<String> {
    run(client, move |core| async move {
        let stored = store_secret(&core, &chat.server, &chat.thread, value.trim()).await?;
        Ok(secret_reference(&name, &stored.file))
    })
}

/// Starts the work of a plan in its chat, out of plan mode.
pub fn implement_plan(
    client: &Client,
    chat: ChatKey,
    plan_id: Id,
    plan: ProposedPlan,
    selection: Option<ModelSelection>,
) -> Reply<()> {
    run(client, move |core| async move {
        let before = read_chat(&core, &chat, |data| {
            (data.thread.runtime_mode, data.thread.interaction_mode)
        });
        thread_command(
            &core,
            &chat,
            ThreadCommand::SetInteractionMode(ProviderInteractionMode::Default),
        )
        .await?;
        let mut message = plan_message(
            &core,
            &chat.thread,
            &chat.thread,
            &plan_id,
            &plan,
            selection,
        );
        if let Some((runtime_mode, _)) = before {
            message["modes"] = json!(RunModes {
                runtime_mode,
                interaction_mode: ProviderInteractionMode::Default,
            });
        }
        let sent = dispatch(&core, &chat.server, &message).await;
        let planned = before.is_some_and(|modes| modes.1 == ProviderInteractionMode::Plan);
        if sent.is_err() && planned {
            // The plan is offered again only in plan mode.
            let back = ThreadCommand::SetInteractionMode(ProviderInteractionMode::Plan);
            let _ = thread_command(&core, &chat, back).await;
        }
        sent
    })
}

fn plan_message(
    core: &Core,
    thread: &str,
    source: &str,
    plan_id: &str,
    plan: &ProposedPlan,
    selection: Option<ModelSelection>,
) -> Value {
    let mut message = base(core, thread);
    message["text"] = json!(format!("{IMPLEMENT}{}", plan.markdown.trim()));
    message["sourcePlanRef"] = json!({ "threadId": source, "planId": plan_id });
    if let Some(selection) = selection {
        message["modelSelection"] = json!(selection);
    }
    message
}

/// Starts the work of a plan in a new chat beside its own, in the same folder.
pub fn implement_plan_in_new_chat(
    client: &Client,
    chat: ChatKey,
    plan_id: Id,
    plan: ProposedPlan,
) -> (Id, Reply<()>) {
    let thread = crate::new_id();
    let made = ChatKey {
        server: chat.server.clone(),
        thread: thread.clone(),
    };
    let reply = run(client, move |core| async move {
        let launch = read_chat(&core, &chat, |data| {
            let from = &data.thread;
            let mut workspace = match &from.worktree_path {
                Some(path) => json!({ "type": "existing_worktree", "worktreePath": path }),
                None => json!({ "type": "root" }),
            };
            if let Some(branch) = &from.branch {
                workspace["branch"] = json!(branch);
            }
            json!({
                "commandId": &*crate::new_id(),
                "creationSource": core.settings.creation_source,
                "threadId": &*made.thread,
                "projectId": from.project_id,
                "title": format!("Implement {}", plan.title),
                "generateTitle": false,
                "modelSelection": from.model_selection,
                "runtimeMode": from.runtime_mode,
                "interactionMode": "default",
                "workspaceStrategy": workspace,
            })
        });
        let launch = launch.ok_or_else(|| wrong("The chat is still loading."))?;
        call::<methods::LaunchThread>(&core, &made.server, &launch, true).await?;
        let message = plan_message(&core, &made.thread, &chat.thread, &plan_id, &plan, None);
        sent_or_removed(&core, &made, dispatch(&core, &made.server, &message).await).await
    });
    (thread, reply)
}

/// A chat whose first message failed is of no use: it goes away again when nothing is in it.
async fn sent_or_removed(
    core: &Rc<Core>,
    made: &ChatKey,
    sent: Result<(), CommandError>,
) -> Result<(), CommandError> {
    if sent.is_err() {
        let remove = ThreadCommand::Delete {
            only_if_unused: true,
        };
        let _ = thread_command(core, made, remove).await;
    }
    sent
}

fn fork_command(core: &Core, source: &str, target: &str, side_chat: bool) -> Value {
    let mut fork = json!({
        "type": "thread.fork",
        "commandId": &*crate::new_id(),
        "createdBy": "user",
        "creationSource": core.settings.creation_source,
        "sourceThreadId": source,
        "targetThreadId": target,
        "sourcePoint": { "type": "latest_stable" },
    });
    if side_chat {
        fork["title"] = json!(SIDE_CHAT);
        fork["sideChat"] = json!(true);
    }
    fork
}

/// Makes a new chat that goes on after the last answer.
pub fn fork(client: &Client, chat: ChatKey) -> (Id, Reply<()>) {
    let thread = crate::new_id();
    let target = thread.clone();
    let reply = run(client, move |core| async move {
        let fork = fork_command(&core, &chat.thread, &target, false);
        dispatch(&core, &chat.server, &fork).await
    });
    (thread, reply)
}

/// Opens a chat beside this one that knows what was said, and asks its first question.
pub fn start_side_chat(
    client: &Client,
    chat: ChatKey,
    text: String,
    selection: Option<ModelSelection>,
    runtime_mode: RuntimeMode,
) -> (Id, Reply<()>) {
    let thread = crate::new_id();
    let made = ChatKey {
        server: chat.server.clone(),
        thread: thread.clone(),
    };
    let reply = run(client, move |core| async move {
        let fork = fork_command(&core, &chat.thread, &made.thread, true);
        dispatch(&core, &made.server, &fork).await?;
        if text.is_empty() {
            return Ok(());
        }
        let mode = ThreadCommand::SetRuntimeMode(runtime_mode);
        let sent = match thread_command(&core, &made, mode).await {
            Ok(()) => {
                let mut message = base(&core, &made.thread);
                message["text"] = json!(text);
                if let Some(selection) = selection {
                    message["modelSelection"] = json!(selection);
                }
                dispatch(&core, &made.server, &message).await
            }
            failed => failed,
        };
        sent_or_removed(&core, &made, sent).await
    });
    (thread, reply)
}

/// Whether the chat waits for this request still.
#[must_use]
pub fn waits_for(data: &ChatData, request: &str) -> bool {
    data.runtime_requests
        .get(request)
        .is_some_and(|request| request.status == RequestStatus::Pending)
}

#[cfg(test)]
mod tests {
    use vanish_contracts::{OrchestrationV2Command as Command, OrchestrationV2ThreadLaunchInput};

    use super::*;

    fn core() -> Core {
        Core::new(
            std::sync::Arc::new(crate::core::Shared::new(Box::new(|| {}))),
            crate::core::Settings {
                cache_dir: None,
                state_dir: None,
                frame: std::time::Duration::ZERO,
                creation_source: "web",
                saves_power: || None,
            },
        )
    }

    fn decodes(command: Value) {
        if let Err(error) = serde_json::from_value::<Command>(command.clone()) {
            panic!("{command}: {error}");
        }
    }

    #[test]
    fn what_the_composer_sends_is_what_the_server_reads() {
        let core = core();
        let plan = ProposedPlan {
            title: "Limits".to_owned(),
            markdown: "# Limits\n".to_owned(),
        };
        decodes(plan_message(&core, "t", "s", "p", &plan, None));
        decodes(fork_command(&core, "s", "t", true));
        let mut go_on = base(&core, "t");
        go_on["text"] = json!(CONTINUE);
        go_on["manualContinuationOfRunId"] = json!("r");
        decodes(go_on);
        let mut compact = base(&core, "t");
        compact["text"] = json!("/compact");
        compact["idleCompaction"] = json!("onReturn");
        decodes(compact);
        let launch = json!({
            "commandId": "c", "creationSource": "web", "threadId": "t", "projectId": "p",
            "title": "Implement Limits", "generateTitle": false,
            "modelSelection": { "instanceId": "codex", "model": "m" },
            "runtimeMode": "full-access", "interactionMode": "default",
            "workspaceStrategy": { "type": "existing_worktree", "worktreePath": "/w" },
        });
        serde_json::from_value::<OrchestrationV2ThreadLaunchInput>(launch).unwrap();
    }

    #[test]
    fn a_failure_never_repeats_a_secret() {
        let typed = "hunter2";
        for error in [
            CommandError::Unreadable(format!("bad value {typed}")),
            CommandError::Refused {
                tag: Some("ParseError".to_owned()),
                message: typed.to_owned(),
            },
        ] {
            assert!(
                !without_value(error, SECRET_FAILED)
                    .to_string()
                    .contains(typed)
            );
        }
    }
}
