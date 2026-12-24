//! What the user asks a server to do.

use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};
use vanish_contracts::{
    ChatAttachment, DateTimeUtc, ModelSelection, OrchestrationV2RunStatus as RunStatus,
    ProviderApprovalDecision, ProviderInteractionMode, Rpc, RuntimeMode, ThreadGroup, methods,
};
use vanish_rpc::{CallError, Json};

use crate::core::{Core, Session};
use crate::errors::CommandError;
use crate::later;
use crate::optimistic::ShellEdit;
use crate::pull_requests::PullRequestPlace;
use crate::shell_sync::session_after;
use crate::snapshot::PendingMessage;
use crate::{ChatKey, Id, ServerKey};

/// How long a message waits for a connection before it goes back to its sender.
const UNSENT_WAIT: Duration = Duration::from_secs(15);
const CONFIRM_WAIT: Duration = Duration::from_secs(60);
/// The server answers an accepted command id from its receipt, so a lost answer is safe to ask
/// for again; the cap stops a frame that kills the socket from looping.
const MAX_RESENDS: u32 = 2;

/// The server took the command; `sequence` is its place in the server's event log.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Receipt {
    pub sequence: u64,
    /// The server was away and never heard of what this takes back: nothing is left to put back.
    pub cancelled: bool,
}

/// A command on one thread.
#[derive(Debug, Clone, PartialEq)]
pub enum ThreadCommand {
    Archive,
    Unarchive,
    Delete {
        only_if_unused: bool,
    },
    Settle,
    Unsettle {
        /// `None` lets the server choose; `Some` puts back an earlier value.
        restore_unsettled_at: Option<Option<DateTimeUtc>>,
    },
    Snooze {
        until: DateTimeUtc,
    },
    Unsnooze,
    SetAutoSettle {
        enabled: bool,
    },
    Pin {
        order_key: Option<String>,
    },
    Unpin,
    ReorderPinned {
        order_key: String,
    },
    ReorderActive {
        order_key: String,
    },
    Visit {
        visited_at: DateTimeUtc,
        opened: bool,
    },
    MarkUnread,
    Rename {
        title: String,
    },
    /// Moves the thread to another branch, and with a path to another worktree. `None` is the
    /// project's own folder.
    SetWorkspace {
        branch: Option<String>,
        worktree_path: Option<String>,
    },
    /// Asks the server to write a new title.
    RegenerateTitle,
    SetModelSelection(ModelSelection),
    SetRuntimeMode(RuntimeMode),
    SetInteractionMode(ProviderInteractionMode),
    SetGroup(Option<ThreadGroup>),
    /// Stops the work in progress. Without a run the whole thread stops.
    Interrupt {
        run: Option<Id>,
    },
    Approve {
        request: Id,
        decision: ProviderApprovalDecision,
        feedback: Option<String>,
    },
    /// Answers by question id, as the request's questions ask.
    Answer {
        request: Id,
        answers: Value,
    },
    DismissQuestion {
        request: Id,
    },
    Rollback {
        scope: Id,
        checkpoint: Id,
        restore_files: Option<bool>,
    },
    /// Resumes the held queue, or starts one queued run.
    ResumeQueue {
        run: Option<Id>,
    },
    PromoteQueued {
        queued_run: Id,
        target_run: Id,
    },
    CancelQueued {
        run: Id,
    },
    ReorderQueued {
        run: Id,
        before: Option<Id>,
    },
    RetryWorkspace {
        run: Id,
    },
    LinkPullRequest(PullRequestPlace),
    UnlinkPullRequest(PullRequestPlace),
    /// Lets the chat's agent hear what happens to a linked pull request, or not any more.
    WatchPullRequest {
        place: PullRequestPlace,
        watching: bool,
    },
}

impl ThreadCommand {
    pub(crate) fn optimistic(&self) -> Option<ShellEdit> {
        Some(match self {
            Self::Archive => ShellEdit::Archive,
            Self::Delete { only_if_unused } => ShellEdit::Delete {
                only_if_unused: *only_if_unused,
            },
            Self::Settle => ShellEdit::Settle,
            Self::Unsettle {
                restore_unsettled_at,
            } => ShellEdit::Unsettle {
                by_user: true,
                restore_unsettled_at: *restore_unsettled_at,
            },
            Self::Snooze { until } => ShellEdit::Snooze(*until),
            Self::Unsnooze => ShellEdit::Unsnooze,
            Self::SetAutoSettle { enabled } => ShellEdit::AutoSettle(*enabled),
            Self::Pin { order_key } => ShellEdit::Pin(order_key.clone()),
            Self::Unpin => ShellEdit::Unpin,
            Self::ReorderPinned { order_key } => ShellEdit::ReorderPin(order_key.clone()),
            Self::ReorderActive { order_key } => ShellEdit::ReorderActive(order_key.clone()),
            Self::MarkUnread => ShellEdit::MarkUnread,
            Self::Rename { title } => ShellEdit::Rename(title.clone()),
            Self::SetWorkspace {
                branch,
                worktree_path,
            } => ShellEdit::Workspace {
                branch: branch.clone(),
                worktree_path: worktree_path.clone(),
            },
            Self::SetModelSelection(selection) => ShellEdit::ModelSelection(selection.clone()),
            Self::SetGroup(group) => ShellEdit::Group(group.clone()),
            _ => return None,
        })
    }

    /// Whether a lost connection should send the command again.
    fn resends(&self) -> bool {
        matches!(self, Self::ResumeQueue { .. } | Self::PromoteQueued { .. })
    }

    /// The command as the server reads it.
    pub(crate) fn wire(&self, thread: &str, command_id: &str) -> Value {
        let (kind, mut command) = match self {
            Self::Archive => ("thread.archive", json!({})),
            Self::Unarchive => ("thread.unarchive", json!({})),
            Self::Delete { only_if_unused } => (
                "thread.delete",
                if *only_if_unused {
                    json!({ "onlyIfUnused": true })
                } else {
                    json!({})
                },
            ),
            Self::Settle => ("thread.settle", json!({})),
            Self::Unsettle {
                restore_unsettled_at,
            } => {
                let mut fields = json!({ "reason": "user" });
                if let Some(at) = restore_unsettled_at {
                    fields["restoreUnsettledAt"] = json!(at);
                }
                ("thread.unsettle", fields)
            }
            Self::Snooze { until } => ("thread.snooze", json!({ "snoozedUntil": until })),
            Self::Unsnooze => ("thread.unsnooze", json!({ "reason": "user" })),
            Self::SetAutoSettle { enabled } => {
                ("thread.auto-settle.set", json!({ "enabled": enabled }))
            }
            Self::Pin { order_key: None } => ("thread.pin", json!({})),
            Self::Pin {
                order_key: Some(key),
            } => ("thread.pin", json!({ "orderKey": key })),
            Self::Unpin => ("thread.unpin", json!({})),
            Self::ReorderPinned { order_key } => {
                ("thread.pin.reorder", json!({ "orderKey": order_key }))
            }
            Self::ReorderActive { order_key } => {
                ("thread.active.reorder", json!({ "orderKey": order_key }))
            }
            Self::Visit { visited_at, opened } => {
                let mut fields = json!({ "visitedAt": visited_at });
                if *opened {
                    fields["opened"] = true.into();
                }
                ("thread.visit", fields)
            }
            Self::MarkUnread => ("thread.mark-unread", json!({})),
            Self::Rename { title } => ("thread.metadata.update", json!({ "title": title })),
            Self::SetWorkspace {
                branch,
                worktree_path,
            } => (
                "thread.metadata.update",
                json!({ "branch": branch, "worktreePath": worktree_path }),
            ),
            Self::RegenerateTitle => ("thread.metadata.update", json!({ "regenerateTitle": true })),
            Self::SetModelSelection(selection) => (
                "thread.model-selection.set",
                json!({ "modelSelection": selection }),
            ),
            Self::SetRuntimeMode(mode) => {
                ("thread.runtime-mode.set", json!({ "runtimeMode": mode }))
            }
            Self::SetInteractionMode(mode) => (
                "thread.interaction-mode.set",
                json!({ "interactionMode": mode }),
            ),
            Self::SetGroup(group) => ("thread.group.set", json!({ "group": group })),
            Self::Interrupt { run: None } => ("thread.stop", json!({})),
            Self::Interrupt { run: Some(run) } => (
                "run.interrupt",
                json!({ "runId": &**run, "holdQueue": true }),
            ),
            Self::Approve {
                request,
                decision,
                feedback,
            } => {
                let mut fields = json!({ "requestId": &**request, "decision": decision });
                if let Some(feedback) = feedback {
                    fields["feedback"] = json!(feedback);
                }
                ("runtime-request.respond", fields)
            }
            Self::Answer { request, answers } => (
                "runtime-request.respond",
                json!({ "requestId": &**request, "answers": answers }),
            ),
            Self::DismissQuestion { request } => (
                "thread.user-input.dismiss",
                json!({ "requestId": &**request }),
            ),
            Self::Rollback {
                scope,
                checkpoint,
                restore_files,
            } => {
                let mut fields = json!({ "scopeId": &**scope, "checkpointId": &**checkpoint });
                if let Some(restore) = restore_files {
                    fields["restoreFiles"] = json!(restore);
                }
                ("checkpoint.rollback", fields)
            }
            Self::ResumeQueue { run: None } => ("queue.resume", json!({})),
            Self::ResumeQueue { run: Some(run) } => {
                ("queued-run.start", json!({ "runId": &**run }))
            }
            Self::PromoteQueued {
                queued_run,
                target_run,
            } => (
                "queued-message.promote-to-steer",
                json!({ "queuedRunId": &**queued_run, "targetRunId": &**target_run }),
            ),
            Self::CancelQueued { run } => ("queued-run.cancel", json!({ "runId": &**run })),
            Self::ReorderQueued { run, before } => (
                "queued-run.reorder",
                json!({ "runId": &**run, "beforeRunId": before.as_deref() }),
            ),
            Self::RetryWorkspace { run } => ("prepared-run.retry", json!({ "runId": &**run })),
            Self::LinkPullRequest(place) => {
                let mut fields = place_fields(place);
                fields["url"] = place.address().into();
                fields["source"] = "manual".into();
                ("thread.pull-request.link", fields)
            }
            Self::UnlinkPullRequest(place) => ("thread.pull-request.unlink", place_fields(place)),
            Self::WatchPullRequest { place, watching } => {
                let mut fields = place_fields(place);
                fields["watching"] = (*watching).into();
                ("thread.pull-request.watch", fields)
            }
        };
        command["type"] = kind.into();
        command["commandId"] = command_id.into();
        command["threadId"] = thread.into();
        command
    }
}

fn place_fields(place: &PullRequestPlace) -> Value {
    json!({ "host": place.host, "repository": place.repository, "number": place.number })
}

/// Where a new chat works.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Workspace {
    /// The project's own folder.
    Root { branch: Option<String> },
    ExistingWorktree {
        path: String,
        branch: Option<String>,
    },
    NewWorktree {
        base_ref: Option<String>,
        branch: Option<String>,
        start_from_origin: Option<bool>,
        /// Of a project with several: the folders that get a worktree. None leaves it to the
        /// server.
        repositories: Option<Vec<String>>,
        /// Without a base: where a repository of the project starts if it has this branch.
        repositories_branch: Option<String>,
    },
}

/// A chat that the first message creates.
#[derive(Debug, Clone)]
pub struct NewChat {
    pub project: Id,
    pub title: String,
    /// Ask the server to replace the title with one made from the message.
    pub generate_title: bool,
    pub model_selection: ModelSelection,
    pub runtime_mode: RuntimeMode,
    pub interaction_mode: ProviderInteractionMode,
    pub workspace: Workspace,
    /// The thread group it starts in.
    pub group: Option<ThreadGroup>,
}

/// What happens to a message while the chat is working.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Delivery {
    #[default]
    Auto,
    Queue,
    Steer,
    Restart,
    Start,
}

#[derive(Debug, Clone)]
pub enum Attachment {
    /// Already on the server.
    Stored(ChatAttachment),
    /// An image to upload: `{"type":"image","name","mimeType","sizeBytes","dataUrl"}`.
    Upload(Value),
}

#[derive(Debug, Clone, Default)]
pub struct SendMessage {
    /// The chat's thread id; [`crate::new_id`] for a new one.
    pub thread: Id,
    /// Made here when `None`.
    pub message_id: Option<Id>,
    pub text: String,
    pub attachments: Vec<Attachment>,
    /// The composer's context block, passed through.
    pub context: Option<Value>,
    pub title_seed: Option<String>,
    pub model_selection: Option<ModelSelection>,
    pub delivery: Delivery,
    pub fresh_context: bool,
    pub new_chat: Option<NewChat>,
}

/// The session if there is one now.
pub(crate) fn current_session(core: &Core, key: &ServerKey) -> Result<Rc<Session>, CommandError> {
    core.with(|state| {
        let server = state.servers.get(key).ok_or(CommandError::Stopped)?;
        server
            .session
            .borrow()
            .clone()
            .ok_or_else(|| CommandError::NotConnected(server.target.label.clone()))
    })
}

/// The next session after `ended`, unless waiting cannot bring one.
async fn replacement(core: &Core, key: &ServerKey, ended: u64) -> Option<Rc<Session>> {
    let mut sessions = core.with(|state| Some(state.servers.get(key)?.session.subscribe()))?;
    loop {
        let waiting = session_after(&mut sessions, ended);
        match tokio::time::timeout(Duration::from_secs(1), waiting).await {
            Ok(found) => return found,
            Err(_) => {
                let hopeless = core.with(|state| {
                    state.servers.get(key).is_none_or(|server| {
                        matches!(
                            server.connection.phase,
                            crate::Phase::Error
                                | crate::Phase::Unsupported
                                | crate::Phase::Available
                        )
                    })
                });
                if hopeless {
                    return None;
                }
            }
        }
    }
}

/// One request, sent again if the socket dies before the answer and `resend` allows it.
pub(crate) async fn request<M: Rpc>(
    core: &Core,
    key: &ServerKey,
    mut session: Rc<Session>,
    input: &Value,
    resend: bool,
) -> Result<Json, CommandError> {
    let mut resends = 0;
    loop {
        match session.client.call(M::METHOD.name(), input).await {
            Ok(answer) => return Ok(answer),
            Err(CallError::Disconnected(_)) if resend && resends < MAX_RESENDS => {
                resends += 1;
                session = replacement(core, key, session.generation)
                    .await
                    .ok_or(CommandError::ConnectionLost)?;
            }
            Err(error) => return Err(CommandError::from_call::<M>(&error)),
        }
    }
}

pub(crate) fn receipt(answer: &Json) -> Result<Receipt, CommandError> {
    vanish_contracts::json::from_str::<vanish_contracts::OrchestrationV2DispatchCommandResult>(
        answer.get(),
    )
    .map(|result| Receipt {
        sequence: result.sequence,
        cancelled: false,
    })
    .map_err(|error| CommandError::Unreadable(error.to_string()))
}

pub(crate) fn new_command_id() -> Result<String, CommandError> {
    crate::time::uuid().map_err(|error| CommandError::Unreadable(error.to_string()))
}

/// The lock that keeps one thread's commands in order.
pub(crate) fn lane(core: &Core, chat: &ChatKey) -> Option<Rc<tokio::sync::Mutex<()>>> {
    core.with(|state| {
        let server = state.servers.get_mut(&chat.server)?;
        server
            .lanes
            .retain(|thread, lane| *thread == chat.thread || Rc::strong_count(lane) > 1);
        Some(server.lanes.entry(chat.thread.clone()).or_default().clone())
    })
}

/// The run to interrupt, when the server cannot stop a whole thread.
fn running_run(core: &Core, chat: &ChatKey) -> Option<Id> {
    core.with(|state| {
        let server = state.servers.get(&chat.server)?;
        if server
            .config
            .as_deref()?
            .environment
            .capabilities
            .thread_stop
            == Some(true)
        {
            return None;
        }
        let data = server.chats.get(&chat.thread)?.data.as_ref()?;
        data.runs
            .iter()
            .rev()
            .find(|(_, run)| {
                matches!(
                    run.status,
                    RunStatus::Preparing
                        | RunStatus::Starting
                        | RunStatus::Running
                        | RunStatus::Waiting
                )
            })
            .map(|(id, _)| id.clone())
    })
}

pub(crate) async fn thread_command(
    core: Rc<Core>,
    chat: ChatKey,
    command: ThreadCommand,
) -> Result<Receipt, CommandError> {
    let id = new_command_id()?;
    thread_command_as(core, chat, command, &id).await
}

/// `id` is what the server's later word on the command names.
pub(crate) async fn thread_command_as(
    core: Rc<Core>,
    chat: ChatKey,
    mut command: ThreadCommand,
    id: &str,
) -> Result<Receipt, CommandError> {
    if let ThreadCommand::Interrupt { run: run @ None } = &mut command {
        *run = running_run(&core, &chat);
    }
    let shown = command.optimistic().and_then(|edit| {
        core.with(|state| {
            let (server, changes) = state.server(&chat.server)?;
            Some(server.shell.show(&chat.thread, edit, changes))
        })
    });
    let result = async {
        let lane = lane(&core, &chat).ok_or(CommandError::Stopped)?;
        let _turn = lane.lock().await;
        let taken_back = later::take_back(&core, &chat, &command);
        let sent = async {
            let session = current_session(&core, &chat.server)?;
            let wire = command.wire(&chat.thread, id);
            let answer = request::<methods::DispatchCommand>(
                &core,
                &chat.server,
                session,
                &wire,
                command.resends(),
            )
            .await?;
            receipt(&answer)
        }
        .await;
        later::outcome(&core, &chat, &command, id, taken_back, sent)
    }
    .await;
    if let Some(token) = shown {
        core.with(|state| {
            if let Some((server, changes)) = state.server(&chat.server) {
                match &result {
                    Ok(receipt) => server.shell.accept(token, receipt.sequence, changes),
                    Err(_) => server.shell.revert(token, changes),
                }
            }
        });
    }
    result
}

fn add_pending(core: &Core, chat: &ChatKey, message: PendingMessage, launching: bool) {
    core.with(|state| {
        if let Some(server) = state.servers.get_mut(&chat.server) {
            Arc::make_mut(server.pending.entry(chat.thread.clone()).or_default()).push(message);
            if launching {
                server.launching.insert(chat.thread.clone());
            }
            state.changes.chat(chat).status = true;
        }
    });
}

/// Ends the send: a failed message leaves the list, and so does one no open chat will show.
fn settle_pending(core: &Core, chat: &ChatKey, message_id: &str, failed: bool) {
    core.with(|state| {
        let Some(server) = state.servers.get_mut(&chat.server) else {
            return;
        };
        if server.launching.remove(&chat.thread)
            && let Some(entry) = server.chats.get(&chat.thread)
        {
            entry.wake.notify_one();
        }
        let shown = server
            .chats
            .get(&chat.thread)
            .is_some_and(|entry| entry.readers > 0);
        if (failed || !shown)
            && let Some(pending) = server.pending.get_mut(&chat.thread)
        {
            Arc::make_mut(pending).retain(|message| *message.message_id != *message_id);
            if pending.is_empty() {
                server.pending.remove(&chat.thread);
            }
        }
        state.changes.chat(chat).status = true;
        crate::chat_sync::prune_pending(state, chat);
    });
}

/// Uploads the images and returns every attachment in its stored form, in the order given.
async fn stored_attachments(
    core: &Core,
    chat: &ChatKey,
    session: &Rc<Session>,
    message_id: &str,
    attachments: &[Attachment],
) -> Result<Vec<Value>, CommandError> {
    let uploads: Vec<&Value> = attachments
        .iter()
        .filter_map(|attachment| match attachment {
            Attachment::Upload(upload) => Some(upload),
            Attachment::Stored(_) => None,
        })
        .collect();
    let mut uploaded = Vec::new();
    if !uploads.is_empty() {
        let input = json!({
            "threadId": &*chat.thread,
            "messageId": message_id,
            "attachments": uploads,
        });
        let answer = request::<methods::AssetsPersistChatAttachments>(
            core,
            &chat.server,
            session.clone(),
            &input,
            false,
        )
        .await?;
        let mut answer: Value = vanish_contracts::json::from_str(answer.get())
            .map_err(|error| CommandError::Unreadable(error.to_string()))?;
        uploaded = match answer["attachments"].take() {
            Value::Array(stored) => stored,
            _ => Vec::new(),
        };
    }
    let mut uploaded = uploaded.into_iter();
    Ok(attachments
        .iter()
        .filter_map(|attachment| match attachment {
            Attachment::Stored(stored) => serde_json::to_value(stored).ok(),
            Attachment::Upload(_) => uploaded.next(),
        })
        .collect())
}

fn dispatch_wire(
    message: &SendMessage,
    command_id: &str,
    message_id: &str,
    attachments: Vec<Value>,
    creation_source: &str,
) -> Value {
    let mode = if message.delivery == Delivery::Queue {
        "queue_after_active"
    } else {
        "start_immediately"
    };
    let mut command = json!({
        "type": "message.dispatch",
        "commandId": command_id,
        "createdBy": "user",
        "creationSource": creation_source,
        "threadId": &*message.thread,
        "messageId": message_id,
        "text": message.text,
        "attachments": attachments,
        "dispatchMode": { "type": mode },
    });
    let intent = match message.delivery {
        Delivery::Auto => Some("auto"),
        Delivery::Steer => Some("steer"),
        Delivery::Restart => Some("restart"),
        Delivery::Queue | Delivery::Start => None,
    };
    if let Some(intent) = intent {
        command["deliveryIntent"] = intent.into();
    }
    if let Some(context) = &message.context {
        command["context"] = context.clone();
    }
    if let Some(seed) = &message.title_seed {
        command["titleSeed"] = json!(seed);
    }
    if let Some(selection) = &message.model_selection {
        command["modelSelection"] = json!(selection);
    }
    if message.fresh_context {
        command["freshContext"] = true.into();
    }
    command
}

fn launch_wire(
    message: &SendMessage,
    chat: &NewChat,
    command_id: &str,
    message_id: &str,
    attachments: Vec<Value>,
    creation_source: &str,
) -> Value {
    let workspace = match &chat.workspace {
        Workspace::Root { branch } => {
            let mut fields = json!({ "type": "root" });
            if let Some(branch) = branch {
                fields["branch"] = json!(branch);
            }
            fields
        }
        Workspace::ExistingWorktree { path, branch } => {
            let mut fields = json!({ "type": "existing_worktree", "worktreePath": path });
            if let Some(branch) = branch {
                fields["branch"] = json!(branch);
            }
            fields
        }
        Workspace::NewWorktree {
            base_ref,
            branch,
            start_from_origin,
            repositories,
            repositories_branch,
        } => {
            let mut fields = json!({ "type": "worktree" });
            if let Some(base) = base_ref {
                fields["baseRef"] = json!(base);
            } else if let Some(base) = repositories_branch {
                fields["plainProjectBaseRef"] = json!(base);
            }
            if let Some(branch) = branch {
                fields["branch"] = json!(branch);
            }
            if let Some(start) = start_from_origin {
                fields["startFromOrigin"] = json!(start);
            }
            if let Some(repositories) = repositories {
                let folders = repositories.iter().map(|path| json!({ "path": path }));
                fields["repositories"] = folders.collect();
            }
            fields
        }
    };
    let mut initial = json!({
        "messageId": message_id,
        "text": message.text,
        "attachments": attachments,
    });
    if let Some(context) = &message.context {
        initial["context"] = context.clone();
    }
    let mut launch = json!({
        "commandId": command_id,
        "creationSource": creation_source,
        "threadId": &*message.thread,
        "projectId": &*chat.project,
        "title": message.title_seed.as_ref().unwrap_or(&chat.title),
        "generateTitle": chat.generate_title,
        "modelSelection": message.model_selection.as_ref().unwrap_or(&chat.model_selection),
        "runtimeMode": chat.runtime_mode,
        "interactionMode": chat.interaction_mode,
        "workspaceStrategy": workspace,
        "initialMessage": initial,
    });
    if let Some(group) = &chat.group {
        launch["group"] = json!(group);
    }
    launch
}

pub(crate) async fn send_message(
    core: Rc<Core>,
    server: ServerKey,
    message: SendMessage,
    message_id: Id,
) -> Result<(), CommandError> {
    let chat = ChatKey {
        server,
        thread: message.thread.clone(),
    };
    let shown: Vec<Value> = message
        .attachments
        .iter()
        .filter_map(|attachment| match attachment {
            Attachment::Stored(stored) => serde_json::to_value(stored).ok(),
            Attachment::Upload(upload) => Some(upload.clone()),
        })
        .collect();
    let pending = PendingMessage {
        message_id: message_id.clone(),
        text: message.text.clone(),
        attachments: Arc::new(shown),
        context: message.context.clone().map(Arc::new),
        created_at: crate::time::now(),
    };
    add_pending(&core, &chat, pending, message.new_chat.is_some());
    let result = deliver(&core, &chat, &message, &message_id).await;
    settle_pending(&core, &chat, &message_id, result.is_err());
    result
}

async fn deliver(
    core: &Core,
    chat: &ChatKey,
    message: &SendMessage,
    message_id: &str,
) -> Result<(), CommandError> {
    let lane = lane(core, chat).ok_or(CommandError::Stopped)?;
    let _turn = lane.lock().await;
    let (label, mut sessions) = core.with(|state| {
        let server = state
            .servers
            .get(&chat.server)
            .ok_or(CommandError::Stopped)?;
        Ok::<_, CommandError>((server.target.label.clone(), server.session.subscribe()))
    })?;
    let session = tokio::time::timeout(UNSENT_WAIT, session_after(&mut sessions, 0))
        .await
        .map_err(|_| CommandError::NotConnected(label.clone()))?
        .ok_or(CommandError::Stopped)?;
    let attachments =
        stored_attachments(core, chat, &session, message_id, &message.attachments).await?;
    // The server takes a command once: a message that is sent again after a lost answer is one message.
    let command_id = format!("message:{message_id}");
    let source = core.settings.creation_source;
    match &message.new_chat {
        Some(new_chat) => {
            let input = launch_wire(
                message,
                new_chat,
                &command_id,
                message_id,
                attachments,
                source,
            );
            request::<methods::LaunchThread>(core, &chat.server, session, &input, true)
                .await
                .map(drop)
        }
        None => {
            let input = dispatch_wire(message, &command_id, message_id, attachments, source);
            let sent =
                request::<methods::DispatchCommand>(core, &chat.server, session, &input, true);
            tokio::time::timeout(CONFIRM_WAIT, sent)
                .await
                .map_err(|_| CommandError::Unconfirmed(label))?
                .map(drop)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vanish_contracts::OrchestrationV2Command as Command;
    use vanish_contracts::OrchestrationV2ThreadLaunchInput as Launch;

    fn decodes(value: Value) {
        if let Err(error) = serde_json::from_value::<Command>(value.clone()) {
            panic!("{value}: {error}");
        }
    }

    #[test]
    fn every_command_is_one_the_server_reads() {
        let at = DateTimeUtc::from_epoch_millis(1_800_000_000_000).unwrap();
        let id: Id = "x".into();
        let selection: ModelSelection =
            serde_json::from_value(json!({ "instanceId": "devReplay", "model": "showcase" }))
                .unwrap();
        let place = PullRequestPlace::at("https://github.com/acme/harbor/pull/42").unwrap();
        let commands = [
            ThreadCommand::Archive,
            ThreadCommand::Unarchive,
            ThreadCommand::Delete {
                only_if_unused: true,
            },
            ThreadCommand::Settle,
            ThreadCommand::Unsettle {
                restore_unsettled_at: Some(None),
            },
            ThreadCommand::Snooze { until: at },
            ThreadCommand::Unsnooze,
            ThreadCommand::SetAutoSettle { enabled: true },
            ThreadCommand::Pin {
                order_key: Some("a0".to_owned()),
            },
            ThreadCommand::Unpin,
            ThreadCommand::ReorderPinned {
                order_key: "a0".to_owned(),
            },
            ThreadCommand::ReorderActive {
                order_key: "a0".to_owned(),
            },
            ThreadCommand::Visit {
                visited_at: at,
                opened: true,
            },
            ThreadCommand::MarkUnread,
            ThreadCommand::Rename {
                title: "t".to_owned(),
            },
            ThreadCommand::RegenerateTitle,
            ThreadCommand::SetModelSelection(selection.clone()),
            ThreadCommand::SetRuntimeMode(RuntimeMode::FullAccess),
            ThreadCommand::SetInteractionMode(ProviderInteractionMode::Plan),
            ThreadCommand::SetGroup(None),
            ThreadCommand::Interrupt { run: None },
            ThreadCommand::Interrupt {
                run: Some(id.clone()),
            },
            ThreadCommand::Approve {
                request: id.clone(),
                decision: ProviderApprovalDecision::Accept,
                feedback: None,
            },
            ThreadCommand::Answer {
                request: id.clone(),
                answers: json!({ "q": "a" }),
            },
            ThreadCommand::DismissQuestion {
                request: id.clone(),
            },
            ThreadCommand::Rollback {
                scope: id.clone(),
                checkpoint: id.clone(),
                restore_files: Some(false),
            },
            ThreadCommand::ResumeQueue { run: None },
            ThreadCommand::ResumeQueue {
                run: Some(id.clone()),
            },
            ThreadCommand::PromoteQueued {
                queued_run: id.clone(),
                target_run: id.clone(),
            },
            ThreadCommand::CancelQueued { run: id.clone() },
            ThreadCommand::ReorderQueued {
                run: id.clone(),
                before: None,
            },
            ThreadCommand::RetryWorkspace { run: id.clone() },
            ThreadCommand::LinkPullRequest(place.clone()),
            ThreadCommand::UnlinkPullRequest(place.clone()),
            ThreadCommand::WatchPullRequest {
                place,
                watching: false,
            },
        ];
        for command in commands {
            decodes(command.wire("thread", "command"));
        }
        let mut message = SendMessage {
            thread: "thread".into(),
            text: "hi".to_owned(),
            model_selection: Some(selection.clone()),
            ..SendMessage::default()
        };
        for delivery in [
            Delivery::Auto,
            Delivery::Queue,
            Delivery::Steer,
            Delivery::Restart,
            Delivery::Start,
        ] {
            message.delivery = delivery;
            decodes(dispatch_wire(&message, "c", "m", Vec::new(), "web"));
        }
        let mut chat = NewChat {
            project: "p".into(),
            title: "t".to_owned(),
            generate_title: true,
            model_selection: selection,
            runtime_mode: RuntimeMode::ApprovalRequired,
            interaction_mode: ProviderInteractionMode::Default,
            workspace: Workspace::NewWorktree {
                base_ref: Some("main".to_owned()),
                branch: None,
                start_from_origin: Some(true),
                repositories: Some(vec!["/work/api".to_owned()]),
                repositories_branch: Some("release".to_owned()),
            },
            group: Some(ThreadGroup {
                id: "g".to_owned(),
                name: "Release".to_owned(),
                icon: None,
            }),
        };
        let launch = launch_wire(&message, &chat, "c", "m", Vec::new(), "web");
        assert!(launch["workspaceStrategy"]["plainProjectBaseRef"].is_null());
        if let Err(error) = serde_json::from_value::<Launch>(launch) {
            panic!("{error}");
        }
        if let Workspace::NewWorktree { base_ref, .. } = &mut chat.workspace {
            *base_ref = None;
        }
        let launch = launch_wire(&message, &chat, "c", "m", Vec::new(), "web");
        assert_eq!(
            launch["workspaceStrategy"]["plainProjectBaseRef"],
            "release"
        );
        if let Err(error) = serde_json::from_value::<Launch>(launch) {
            panic!("{error}");
        }
    }
}
