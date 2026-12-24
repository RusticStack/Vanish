//! The subagents a chat started, with theirs, as a tree in reading order.

use std::cmp::Reverse;
use std::collections::HashMap;

use nsh_core::prelude::*;
use vanish_client::contracts::{
    OrchestrationV2AppThreadLineageRelationshipToParent as Relationship,
    OrchestrationV2CreationSource as CreationSource, OrchestrationV2ShellThreadStatus as Status,
};
use vanish_client::{Client, ServerConfig, ServerKey, ThreadShell};

use super::rows::{ChatAgentState, number, shared, wire};
use crate::live::LiveValue;
use crate::threads::{Provider, provider};

/// One subagent.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ChatMember {
    pub thread: SharedString,
    /// The chat that started it.
    pub parent: Option<SharedString>,
    pub title: SharedString,
    pub provider: Option<Provider>,
    pub model: SharedString,
    pub state: ChatAgentState,
    /// "Needs approval", "Needs input".
    pub needs: Option<SharedString>,
    /// How many subagents are between it and the chat.
    pub level: f64,
    /// How many it started itself.
    pub children: f64,
    /// Its branch, when it is not the chat's.
    pub branch: Option<SharedString>,
    /// The error, or the start of what it said last.
    pub detail: Option<SharedString>,
    /// Epoch milliseconds.
    pub started_at: Option<f64>,
    pub ended_at: Option<f64>,
    pub changed_at: f64,
}

/// Follows the subagents of one chat.
#[class]
pub struct ChatFamily(LiveValue<Vec<ChatMember>>);

#[class]
impl ChatFamily {
    pub fn new(server: String, thread: String) -> ChatFamily {
        let server = ServerKey::new(server);
        let key = server.clone();
        ChatFamily(LiveValue::new(
            move |changes| {
                let changed = changes.servers.get(&key);
                changed.is_some_and(|server| {
                    server.chats_reset || server.config || !server.chats.is_empty()
                })
            },
            move |client| members(client, &server, &thread),
        ))
    }

    pub fn now(&self) -> Vec<ChatMember> {
        self.0.now()
    }

    /// Hears every later state.
    pub fn on_change(&self, #[args(members)] listener: Callback<Vec<ChatMember>>) -> Stop {
        self.0.on_change(listener)
    }
}

/// Follows a chat for as long as nobody can write to it: a subagent its provider runs by itself.
#[class]
pub struct ChatAlone(LiveValue<Option<ChatMember>>);

#[class]
impl ChatAlone {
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
    pub fn now(&self) -> Option<ChatMember> {
        self.0.now()
    }

    /// Hears every later state.
    pub fn on_change(&self, #[args(member)] listener: Callback<Option<ChatMember>>) -> Stop {
        self.0.on_change(listener)
    }
}

fn alone(client: &Client, server: &ServerKey, thread: &str) -> Option<ChatMember> {
    let server = client.server(server)?;
    let shell = server.chats.threads.get(thread)?;
    let subagent = shell.lineage.relationship_to_parent == Some(Relationship::Subagent);
    if !subagent || shell.creation_source != CreationSource::Provider {
        return None;
    }
    let context = Context {
        children: &Children::new(),
        branch: shell.branch.as_deref(),
        config: server.config.as_deref(),
    };
    Some(context.member(shell, 0))
}

fn runs(thread: &ThreadShell) -> bool {
    matches!(
        thread.status,
        Status::Preparing | Status::Queued | Status::Starting | Status::Running | Status::Waiting
    ) || thread.pending_runtime_request.is_some()
}

fn state(thread: &ThreadShell) -> ChatAgentState {
    match thread.status {
        Status::Idle => ChatAgentState::Idle,
        Status::Preparing | Status::Queued | Status::Starting => ChatAgentState::Queued,
        Status::Running => ChatAgentState::Running,
        Status::Waiting => ChatAgentState::Waiting,
        Status::Completed => ChatAgentState::Completed,
        Status::Failed => ChatAgentState::Failed,
        Status::Interrupted | Status::Cancelled | Status::RolledBack => ChatAgentState::Stopped,
    }
}

type Children<'a> = HashMap<&'a str, Vec<&'a ThreadShell>>;

/// Whether it or one it started works, and when anything below it last changed.
fn weight(children: &Children<'_>, thread: &ThreadShell) -> (bool, i64) {
    let below = children.get(thread.id.as_str()).into_iter().flatten();
    below.map(|child| weight(children, child)).fold(
        (runs(thread), thread.updated_at.epoch_millis()),
        |all, one| (all.0 || one.0, all.1.max(one.1)),
    )
}

fn members(client: &Client, server: &ServerKey, thread: &str) -> Vec<ChatMember> {
    let Some(server) = client.server(server) else {
        return Vec::new();
    };
    let mut children = Children::new();
    for shell in server.chats.threads.values() {
        let lineage = &shell.lineage;
        let started = lineage.relationship_to_parent == Some(Relationship::Subagent);
        if let (true, Some(parent), None) = (started, &lineage.parent_thread_id, &shell.archived_at)
        {
            children.entry(parent.as_str()).or_default().push(shell);
        }
    }
    let branch = server
        .chats
        .threads
        .get(thread)
        .and_then(|thread| thread.branch.clone());
    let mut found = Vec::new();
    let context = Context {
        children: &children,
        branch: branch.as_deref(),
        config: server.config.as_deref(),
    };
    context.add(thread, 0, &mut found);
    found
}

struct Context<'a> {
    children: &'a Children<'a>,
    /// The chat's own branch.
    branch: Option<&'a str>,
    config: Option<&'a ServerConfig>,
}

impl Context<'_> {
    fn add(&self, parent: &str, level: i64, found: &mut Vec<ChatMember>) {
        let mut here: Vec<&ThreadShell> = self
            .children
            .get(parent)
            .into_iter()
            .flatten()
            .copied()
            .collect();
        here.sort_by_cached_key(|thread| Reverse(weight(self.children, thread)));
        for thread in here {
            found.push(self.member(thread, level));
            self.add(thread.id.as_str(), level + 1, found);
        }
    }

    fn member(&self, thread: &ThreadShell, level: i64) -> ChatMember {
        const LONGEST: usize = 200;
        let error = thread.last_error.as_ref().and_then(Option::as_ref);
        let said = thread
            .latest_visible_message
            .as_ref()
            .map(|message| &message.text);
        let failed = thread.status == Status::Failed;
        let detail = if failed { error.or(said) } else { said };
        let at = |time: &Option<Option<vanish_client::contracts::DateTimeUtc>>| {
            time.as_ref()
                .and_then(Option::as_ref)
                .map(|time| number(time.epoch_millis()))
        };
        let needs = thread.pending_runtime_request.as_ref().map(|request| {
            match wire(&request.kind).as_str() {
                "user_input" | "mcp_elicitation" => "Needs input",
                _ => "Needs approval",
            }
        });
        ChatMember {
            thread: shared(thread.id.as_str()),
            parent: thread
                .lineage
                .parent_thread_id
                .as_ref()
                .map(|parent| shared(parent.as_str())),
            title: shared(if thread.title.trim().is_empty() {
                "Subagent"
            } else {
                &thread.title
            }),
            provider: provider(self.config, thread),
            model: shared(&*thread.model_selection.model),
            state: state(thread),
            needs: needs.map(Into::into),
            level: number(level),
            children: number(self.children.get(thread.id.as_str()).map_or(0, Vec::len) as i64),
            branch: thread
                .branch
                .as_deref()
                .filter(|branch| Some(*branch) != self.branch)
                .map(shared),
            detail: detail.map(|text| {
                let words: Vec<&str> = text.split_whitespace().collect();
                shared(words.join(" ").chars().take(LONGEST).collect::<String>())
            }),
            started_at: at(&thread.latest_run_started_at),
            ended_at: (!runs(thread))
                .then(|| at(&thread.latest_run_completed_at))
                .flatten(),
            changed_at: number(thread.updated_at.epoch_millis()),
        }
    }
}
