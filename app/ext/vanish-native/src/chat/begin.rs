//! What stands between a message and its answer: the provider that starts, and the model a chat is
//! handed over to.

use nsh_core::prelude::*;
use vanish_client::ServerSnapshot;
use vanish_client::chat::{ChatData, HandoffSide, TurnItemExt};
use vanish_client::contracts::{
    OrchestrationV2ProviderSessionStatus as SessionStatus, OrchestrationV2RunStatus as RunStatus,
    OrchestrationV2TurnItem as Item,
};

use super::rows::shared;
use crate::sidebar::driver;
use crate::threads::Provider;

/// A provider that has not answered yet.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ChatStarting {
    /// `Starting Claude`, `Loading Codex plugins`.
    pub label: SharedString,
    pub provider: Option<Provider>,
}

/// An account and its model, as one side of a handoff.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ChatModel {
    pub provider: Option<Provider>,
    pub name: SharedString,
    /// The account and the model's id.
    pub hint: SharedString,
}

/// Models that hand a chat over to another one.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ChatHandoff {
    pub from: Vec<ChatModel>,
    pub to: ChatModel,
}

impl From<HandoffSide> for ChatModel {
    fn from(side: HandoffSide) -> Self {
        Self {
            provider: driver(&side.driver),
            name: shared(&side.name),
            hint: shared(&side.hint),
        }
    }
}

impl From<(Vec<HandoffSide>, HandoffSide)> for ChatHandoff {
    fn from((from, to): (Vec<HandoffSide>, HandoffSide)) -> Self {
        Self {
            from: from.into_iter().map(Into::into).collect(),
            to: to.into(),
        }
    }
}

/// The provider the newest turn waits for: a turn counts as running before its provider is there,
/// which can take minutes, and some go on with a slow step until the first output.
pub fn starting(data: &ChatData, server: Option<&ServerSnapshot>) -> Option<ChatStarting> {
    let active = data.runs.values().filter(|run| {
        matches!(
            run.status,
            RunStatus::Preparing | RunStatus::Starting | RunStatus::Running | RunStatus::Waiting
        )
    });
    let run = active.max_by_key(|run| run.ordinal)?;
    let instance = &run.provider_instance_id;
    let sessions = data.provider_sessions.values().rev();
    let session = sessions
        .into_iter()
        .find(|session| session.provider_instance_id == *instance);
    // A session of several chats says which one its step is about.
    let phase = session
        .filter(|session| {
            let about = session.startup_phase_thread_id.as_ref();
            about.is_none_or(|about| *about == data.thread.id)
        })
        .and_then(|session| session.startup_phase.as_deref());
    let turn = data.provider_turns.values().filter(|turn| {
        turn.run_attempt_id.is_some() && turn.run_attempt_id == run.active_attempt_id
    });
    let waits = match turn.max_by_key(|turn| turn.ordinal) {
        None => {
            // While its workspace is prepared, the setup says so.
            let begun = matches!(run.status, RunStatus::Starting | RunStatus::Running);
            let is_live = session.is_some_and(|session| {
                matches!(
                    session.status,
                    SessionStatus::Ready | SessionStatus::Running | SessionStatus::Waiting
                )
            });
            begun && (phase.is_some() || !is_live)
        }
        Some(turn) => {
            let goes_on = matches!(turn.status.as_str(), "pending" | "running");
            goes_on && phase.is_some() && !answered(data, run.id.as_str())
        }
    };
    if !waits {
        return None;
    }
    let config = server.and_then(|server| server.config.as_ref());
    let account = config.and_then(|config| {
        let mut accounts = config.providers.iter();
        accounts.find(|account| account.instance_id == *instance)
    });
    let provider = session
        .map(|session| session.driver.as_str())
        .or(account.map(|account| account.driver.as_str()))
        .and_then(driver);
    let named = account
        .and_then(|account| account.display_name.as_deref())
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .or(provider.map(|provider| match provider {
            Provider::Claude => "Claude",
            Provider::Codex => "Codex",
            Provider::Antigravity => "Antigravity",
            Provider::Devin => "Devin",
            Provider::Grok => "Grok Build",
        }));
    let label = match (named, phase) {
        (None, _) => "Starting".to_owned(),
        (Some(name), Some("plugins")) => format!("Loading {name} plugins"),
        (Some(name), Some("mcp")) => format!("Starting {name} MCP servers"),
        (Some(name), Some("hooks")) => format!("Loading {name} hooks"),
        (Some(name), Some("skills")) => format!("Loading {name} rules and skills"),
        (Some(name), Some("resume")) => format!("Resuming {name} session"),
        (Some(name), Some("connecting")) => format!("Connecting to {name}"),
        (Some(name), _) => format!("Starting {name}"),
    };
    Some(ChatStarting {
        label: shared(label),
        provider,
    })
}

/// Whether the provider has made anything in a run. What Vanish writes itself has no turn of it.
fn answered(data: &ChatData, run: &str) -> bool {
    let mut items = data.turn_items.values().rev();
    items.any(|item| {
        item.run_id() == Some(run)
            && item.provider_turn_id().is_some()
            && !matches!(**item, Item::UserMessage(_))
    })
}
