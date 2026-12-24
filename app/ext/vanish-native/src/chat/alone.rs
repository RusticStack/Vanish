//! A chat nobody can write to: a subagent that its provider runs by itself.

use nsh_core::prelude::*;
use vanish_client::chat::{effort_name, model_name};
use vanish_client::contracts::{
    DateTimeUtc, OrchestrationV2AppThreadLineageRelationshipToParent as Relationship,
    OrchestrationV2CreationSource as CreationSource, OrchestrationV2GetNativeChildWorkInput,
    OrchestrationV2NativeChildStep, OrchestrationV2ShellThreadStatus as Status, ThreadId, methods,
};
use vanish_client::{ChatKey, Client, ServerKey, ThreadCommand};

use super::rows::{ChatAgentState, number, shared, wire};
use crate::live::{self, LiveValue};
use crate::threads::{Provider, provider};

/// How such a chat stands.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ChatLone {
    /// The chat that started it.
    pub parent: Option<SharedString>,
    pub provider: Option<Provider>,
    pub model: SharedString,
    pub effort: Option<SharedString>,
    /// The provider keeps what the agents of this agent did.
    pub has_work: bool,
    pub state: ChatAgentState,
    /// "Needs approval", "Needs input".
    pub needs: Option<SharedString>,
    /// Epoch milliseconds.
    pub started_at: Option<f64>,
    pub ended_at: Option<f64>,
}

/// One step of an agent that only its provider knows.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ChatChildStep {
    /// `Run command`, with ` · Failed` unless it is done.
    pub label: SharedString,
    /// Its tool calls, one per line.
    pub calls: Option<SharedString>,
    pub text: Option<SharedString>,
}

/// What an agent did that only its provider knows.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ChatChild {
    pub id: SharedString,
    pub role: SharedString,
    pub prompt: SharedString,
    /// Earlier steps are left out.
    pub cut: bool,
    /// Null while the provider has no record.
    pub steps: Option<Vec<ChatChildStep>>,
}

/// `TOOL_CALL` as `Tool call`.
fn spoken(word: &str) -> String {
    let words = word.to_lowercase().replace('_', " ");
    let mut letters = words.chars();
    let first = letters.next().map(|first| first.to_uppercase().to_string());
    first.unwrap_or_default() + letters.as_str()
}

fn child_step(step: OrchestrationV2NativeChildStep) -> ChatChildStep {
    let mut label = spoken(&step.r#type);
    if let Some(status) = step.status.filter(|status| status != "DONE") {
        label = format!("{label} · {}", spoken(&status));
    }
    let calls = step.tool_calls.iter();
    let calls: Vec<String> = calls
        .map(|call| format!("{} {}", call.name, call.input))
        .collect();
    ChatChildStep {
        label: shared(label),
        calls: (!calls.is_empty()).then(|| shared(calls.join("\n"))),
        text: step.text.map(shared),
    }
}

/// Follows a chat for as long as nobody can write to it.
#[class]
pub struct ChatAlone(LiveValue<Option<ChatLone>>);

#[class]
impl ChatAlone {
    /// Follows one chat of a server.
    pub fn new(server: String, thread: String) -> ChatAlone {
        let server = ServerKey::new(server);
        let key = server.clone();
        let id = thread.clone();
        ChatAlone(LiveValue::new(
            move |changes| {
                let changed = changes.servers.get(&key);
                changed.is_some_and(|server| {
                    server.chats_reset
                        || server.config
                        || server.chats.iter().any(|chat| **chat == *id)
                })
            },
            move |client| alone(client, &server, &thread),
        ))
    }

    /// Null when it takes messages.
    pub fn now(&self) -> Option<ChatLone> {
        self.0.now()
    }

    /// Hears every later state.
    pub fn on_change(&self, #[args(chat)] listener: Callback<Option<ChatLone>>) -> Stop {
        self.0.on_change(listener)
    }

    /// Throws a side chat away whose tab was closed. The server keeps one that somebody wrote in.
    pub async fn close(server: String, thread: String) -> Result<(), String> {
        let chat = ChatKey::new(ServerKey::new(server), thread);
        let is_side = live::client()
            .and_then(|client| client.server(&chat.server))
            .is_some_and(|server| {
                let shell = server.chats.threads.get(&chat.thread);
                shell.is_some_and(|shell| shell.lineage.side_chat == Some(true))
            });
        if !is_side {
            return Ok(());
        }
        let command = ThreadCommand::Delete {
            only_if_unused: true,
        };
        // Its tab is gone already.
        let work = live::keep_running(async move {
            live::command(|client| client.thread_command(chat, command)).await
        });
        work.await.map(|_| ())
    }

    /// What the agents of such a chat did, which its provider keeps.
    pub async fn work(server: String, thread: String) -> Result<Vec<ChatChild>, String> {
        let input = OrchestrationV2GetNativeChildWorkInput {
            thread_id: ThreadId::new(thread).map_err(|error| error.to_string())?,
        };
        let done = live::command(|client| {
            client.call::<methods::GetNativeChildWork>(ServerKey::new(server), &input)
        });
        let children = done.await?.children.into_iter().map(|child| ChatChild {
            id: shared(&child.conversation_id),
            role: shared(if child.role.is_empty() {
                "Subagent"
            } else {
                &child.role
            }),
            prompt: shared(&child.prompt),
            cut: child.truncated,
            steps: child
                .steps
                .map(|steps| steps.into_iter().map(child_step).collect()),
        });
        Ok(children.collect())
    }
}

const fn state(status: &Status) -> ChatAgentState {
    match status {
        Status::Idle => ChatAgentState::Idle,
        Status::Preparing | Status::Queued | Status::Starting => ChatAgentState::Queued,
        Status::Running => ChatAgentState::Running,
        Status::Waiting => ChatAgentState::Waiting,
        Status::Completed => ChatAgentState::Completed,
        Status::Failed => ChatAgentState::Failed,
        Status::Interrupted | Status::Cancelled | Status::RolledBack => ChatAgentState::Stopped,
    }
}

fn alone(client: &Client, server: &ServerKey, thread: &str) -> Option<ChatLone> {
    let server = client.server(server)?;
    let shell = server.chats.threads.get(thread)?;
    let subagent = shell.lineage.relationship_to_parent == Some(Relationship::Subagent);
    if !subagent || shell.creation_source != CreationSource::Provider {
        return None;
    }
    let at = |time: &Option<Option<DateTimeUtc>>| {
        let time = time.as_ref().and_then(Option::as_ref);
        time.map(|time| number(time.epoch_millis()))
    };
    let state = state(&shell.status);
    let works = matches!(
        state,
        ChatAgentState::Queued | ChatAgentState::Running | ChatAgentState::Waiting
    );
    let needs =
        shell
            .pending_runtime_request
            .as_ref()
            .map(|request| match wire(&request.kind).as_str() {
                "user_input" | "mcp_elicitation" => "Needs input",
                _ => "Needs approval",
            });
    let account = provider(server.config.as_deref(), shell);
    let effort = server.config.as_deref();
    let effort = effort.and_then(|config| effort_name(&config.providers, &shell.model_selection));
    Some(ChatLone {
        effort: effort.map(shared),
        has_work: account == Some(Provider::Antigravity),
        parent: shell
            .lineage
            .parent_thread_id
            .as_ref()
            .map(|parent| shared(parent.as_str())),
        provider: account,
        model: shared(server.config.as_deref().map_or_else(
            || shell.model_selection.model.to_string(),
            |config| {
                let instance = shell.model_selection.instance_id.as_str();
                model_name(&config.providers, instance, &shell.model_selection.model)
            },
        )),
        state,
        needs: needs.map(Into::into),
        started_at: at(&shell.latest_run_started_at),
        ended_at: (!works)
            .then(|| at(&shell.latest_run_completed_at))
            .flatten(),
    })
}
