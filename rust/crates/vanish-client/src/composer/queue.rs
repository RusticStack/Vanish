//! The messages that wait for the turn to end.

use vanish_contracts::{
    ChatAttachment, OrchestrationV2Actor as Actor, OrchestrationV2ProviderTurnStatus as TurnStatus,
    OrchestrationV2RunModes as RunModes, OrchestrationV2RunStatus as RunStatus,
    ProviderInteractionMode, RuntimeMode,
};

use serde_json::Value;

use super::models::Selection;
use super::records::draft_of;
use super::turn::{active_run, compacts, session, steers, stop_request};
use crate::chat::{ChatData, Message, Run};
use crate::{ChatSnapshot, Id, Threads};

#[derive(Debug, Clone, PartialEq)]
pub struct QueuedMessage {
    pub run: Id,
    pub text: String,
    pub attachments: Vec<ChatAttachment>,
    /// Who wrote it, when not the user.
    pub from: Option<String>,
    /// The automation that wrote it.
    pub automation: Option<Id>,
    /// Its permissions, where the chat has others by now.
    pub runtime_mode: Option<RuntimeMode>,
    /// Whether it plans or builds, where the chat does the other by now.
    pub interaction_mode: Option<ProviderInteractionMode>,
    /// Why it cannot be sent now.
    pub held: Option<String>,
    /// Still on its way to the server.
    pub saving: bool,
}

/// How a waiting message is sent before its time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SendNow {
    /// Nothing runs: it starts a turn.
    Start,
    /// It goes into the running turn.
    Steer { target: Id },
}

/// Whether a stop left the queue waiting for the user.
pub(crate) fn held(data: &ChatData) -> bool {
    data.runs
        .values()
        .any(|run| run.status == RunStatus::Queued && run.queue_held == Some(true))
}

fn message<'a>(data: &'a ChatData, run: &Run) -> Option<&'a Message> {
    data.messages
        .get(run.user_message_id.as_str())
        .map(AsRef::as_ref)
}

/// The waiting runs in the order they start. Reports of helpers are not the user's to handle.
fn queued(data: &ChatData) -> Vec<&Run> {
    let mut runs: Vec<&Run> = data
        .runs
        .values()
        .map(AsRef::as_ref)
        .filter(|run| run.status == RunStatus::Queued)
        .filter(|run| {
            message(data, run).is_none_or(|message| {
                message.delegated_completion.is_none() && message.notification.is_none()
            })
        })
        .collect();
    runs.sort_by_key(|run| {
        (
            run.queue_position.flatten().unwrap_or(run.ordinal),
            run.ordinal,
        )
    });
    runs
}

/// A provider's command such as `/review`: the server puts it in front although a stop runs.
fn is_command(message: &Message) -> bool {
    let Some(rest) = message.text.strip_prefix('/') else {
        return false;
    };
    let word = rest.split(char::is_whitespace).next().unwrap_or_default();
    message.attachments.is_empty()
        && !word.is_empty()
        && word
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | ':' | '-'))
}

/// The modes the chat has now.
fn chat_modes(data: &ChatData) -> RunModes {
    RunModes {
        runtime_mode: data.thread.runtime_mode,
        interaction_mode: data.thread.interaction_mode,
    }
}

/// The modes a waiting run is to have.
fn modes(data: &ChatData, run: &Run) -> RunModes {
    let chat = chat_modes(data);
    run.modes.map_or(chat, |own| own.within(chat))
}

/// Whether a message with modes of its own may join the turn of `active`, which keeps the ones it
/// began with.
pub(super) fn suits(data: &ChatData, active: &Run, own: RunModes) -> bool {
    let attempt = active.active_attempt_id.as_ref();
    let turn = attempt
        .and_then(|id| data.attempts.get(id.as_str())?.started_modes)
        .unwrap_or_else(|| modes(data, active));
    turn.takes(own.within(chat_modes(data)))
}

/// How `run` can be sent now, or why it cannot.
fn way(data: &ChatData, run: &Run) -> Result<SendNow, &'static str> {
    let Some(active) = active_run(data) else {
        if data.thread.archived_at.is_some() || data.thread.deleted_at.is_some() {
            return Err("The chat is archived");
        }
        return Ok(SendNow::Start);
    };
    let skips_compaction = compacts(data, active);
    let able = session(data).map(steers);
    let provider_turn = active.status == RunStatus::Running
        && active.active_attempt_id.is_some()
        && data.provider_turns.values().any(|turn| {
            turn.run_attempt_id == active.active_attempt_id && turn.status == TurnStatus::Running
        });
    let starting = matches!(active.status, RunStatus::Preparing | RunStatus::Starting);
    let reaches = skips_compaction
        || (starting && able.unwrap_or(true))
        || (provider_turn && able == Some(true));
    if !reaches {
        return Err("It is sent when this turn ends");
    }
    let stopping = !skips_compaction && stop_request(data, active.id.as_str()).is_some();
    if stopping && !message(data, run).is_some_and(is_command) {
        return Err("The turn is being stopped");
    }
    let own_turn = run.fresh_context == Some(true) || run.output_schema.is_some();
    if own_turn && !skips_compaction {
        return Err("It needs a turn of its own");
    }
    let by_user = message(data, run).is_some_and(|message| message.created_by == Actor::User);
    if by_user && !skips_compaction && run.modes.is_some_and(|own| !suits(data, active, own)) {
        return Err("The running turn has other permissions or another mode");
    }
    Ok(SendNow::Steer {
        target: active.id.as_str().into(),
    })
}

/// A waiting message as it was written.
pub struct Written {
    pub text: String,
    /// What stands beside the text, as a draft keeps it.
    pub contexts: Vec<Value>,
    pub attachments: Vec<ChatAttachment>,
    /// The model it waits with.
    pub selection: Selection,
    pub modes: RunModes,
}

/// A waiting message to edit; none when it no longer waits.
#[must_use]
pub fn waiting(data: &ChatData, run: &str) -> Option<Written> {
    let run = queued(data)
        .into_iter()
        .find(|queued| queued.id.as_str() == run)?;
    let message = message(data, run)?;
    let records = message.context.as_ref();
    let records = records.map_or(&[][..], |context| &context.records);
    let (text, contexts) = draft_of(&message.text, records);
    Some(Written {
        text,
        contexts,
        attachments: message.attachments.clone(),
        selection: Selection::read(&run.model_selection),
        modes: modes(data, run),
    })
}

/// How a waiting message is sent now.
///
/// # Errors
/// Why it cannot be, in words for the user.
pub fn send_now(data: &ChatData, run: &str) -> Result<SendNow, String> {
    let queued = queued(data);
    let run = queued
        .iter()
        .find(|queued| queued.id.as_str() == run)
        .ok_or("The message is no longer waiting.")?;
    way(data, run).map_err(|why| format!("{why}."))
}

/// Who wrote a message, when not the user.
fn author(message: &Message, threads: Option<&Threads>) -> Option<String> {
    if message.scheduled_task_id.is_some() {
        return Some("Automation".to_owned());
    }
    if let Some(sender) = &message.sender_thread_id {
        let title = threads
            .and_then(|threads| threads.get(sender.as_str()))
            .map(|thread| thread.title.clone());
        return Some(title.unwrap_or_else(|| "Another chat".to_owned()));
    }
    match message.created_by {
        Actor::User => None,
        Actor::Agent => Some("Another agent".to_owned()),
        Actor::System => Some("Vanish".to_owned()),
    }
}

/// The waiting messages, the next one first. `sent` are ids of messages that this device sent to
/// the queue and the server has not taken over yet.
#[must_use]
pub fn queue(
    snapshot: &ChatSnapshot,
    threads: Option<&Threads>,
    sent: &[Id],
) -> Vec<QueuedMessage> {
    let Some(data) = snapshot.data.as_deref() else {
        return Vec::new();
    };
    let mut waiting: Vec<QueuedMessage> = queued(data)
        .into_iter()
        .map(|run| {
            let message = message(data, run);
            let (own, chat) = (modes(data, run), chat_modes(data));
            QueuedMessage {
                run: run.id.as_str().into(),
                text: message.map_or_else(
                    || "Waiting message".to_owned(),
                    |message| message.text.clone(),
                ),
                attachments: message.map_or_else(Vec::new, |message| message.attachments.clone()),
                from: message.and_then(|message| author(message, threads)),
                automation: message
                    .and_then(|message| message.scheduled_task_id.as_ref())
                    .map(|task| task.as_str().into()),
                runtime_mode: (own.runtime_mode != chat.runtime_mode).then_some(own.runtime_mode),
                interaction_mode: (own.interaction_mode != chat.interaction_mode)
                    .then_some(own.interaction_mode),
                held: way(data, run).err().map(str::to_owned),
                saving: false,
            }
        })
        .collect();
    let saving = snapshot
        .pending
        .iter()
        .filter(|message| sent.contains(&message.message_id));
    waiting.extend(saving.map(|message| QueuedMessage {
        run: message.message_id.clone(),
        text: message.text.clone(),
        attachments: Vec::new(),
        from: None,
        automation: None,
        runtime_mode: None,
        interaction_mode: None,
        held: Some("It is still being saved".to_owned()),
        saving: true,
    }));
    waiting
}
