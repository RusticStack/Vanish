//! The threads of every server: the list the shell looks things up in, and the commands it has.

use std::fmt::Write as _;
use std::sync::Arc;

use nsh_core::prelude::*;
use vanish_client::contracts::{
    OrchestrationV2AppThreadLineageRelationshipToParent as Relationship,
    OrchestrationV2AppThreadSettledOverride as Settled,
    OrchestrationV2PendingRuntimeRequestSummaryKind as RequestKind,
    OrchestrationV2ShellThreadStatus as Status, OrchestrationV2ThreadHandoff as Handoff,
};
use vanish_client::{
    Changes, ChatKey, Client, ServerConfig, ServerKey, ServerSnapshot, ThreadCommand, ThreadShell,
    sidebar,
};

use crate::live::{self, ListChange, LiveList, LiveValue, Rows, Same};
use crate::server::local_key;

/// Whose agent a thread runs.
#[derive(Debug, Clone, Copy, PartialEq, PropEnum)]
pub enum Provider {
    Claude,
    Codex,
    Antigravity,
    Devin,
    Grok,
}

/// What a thread is doing.
#[derive(Debug, Clone, Copy, PartialEq, PropEnum)]
pub enum ThreadStatus {
    Idle,
    Running,
    Failed,
    Done,
}

/// What a thread waits for from the user.
#[derive(Debug, Clone, Copy, PartialEq, PropEnum)]
pub enum Attention {
    Approval,
    Question,
}

/// Where a pull request stands.
#[derive(Debug, Clone, Copy, PartialEq, PropEnum)]
pub enum PullRequestStatus {
    Draft,
    Open,
    Merged,
    Closed,
}

/// The outcome of a pull request's checks.
#[derive(Debug, Clone, Copy, PartialEq, PropEnum)]
pub enum Checks {
    Passing,
    Failing,
    Pending,
}

impl From<sidebar::PullRequestChecks> for Checks {
    fn from(checks: sidebar::PullRequestChecks) -> Self {
        match checks {
            sidebar::PullRequestChecks::Passing => Self::Passing,
            sidebar::PullRequestChecks::Failing => Self::Failing,
            sidebar::PullRequestChecks::Pending => Self::Pending,
        }
    }
}

/// A pull request linked to a thread.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct PullRequestState {
    /// Its number on GitHub.
    pub number: u32,
    /// Where it stands.
    pub state: PullRequestStatus,
    /// Null when nobody watches them, or the repository has none.
    pub checks: Option<Checks>,
    /// Its address on GitHub.
    pub url: String,
}

impl From<sidebar::ThreadPullRequest> for PullRequestState {
    fn from(linked: sidebar::ThreadPullRequest) -> Self {
        Self {
            number: u32::try_from(linked.shown.number).unwrap_or(u32::MAX),
            state: match linked.state {
                sidebar::PullRequestState::Open => PullRequestStatus::Open,
                sidebar::PullRequestState::Draft => PullRequestStatus::Draft,
                sidebar::PullRequestState::Merged => PullRequestStatus::Merged,
                sidebar::PullRequestState::Closed => PullRequestStatus::Closed,
            },
            checks: linked.checks.map(Into::into),
            url: linked.shown.url,
        }
    }
}

/// A thread as lists and titles show it.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct Thread {
    /// The server it is on.
    pub server: String,
    /// Its id on that server.
    pub id: String,
    /// Null for a chat that belongs to no project.
    pub project_id: Option<String>,
    /// Its name.
    pub title: String,
    /// Whose agent it runs; null while the server has not said.
    pub provider: Option<Provider>,
    /// What it is doing.
    pub status: ThreadStatus,
    /// The git branch it works on.
    pub branch: Option<String>,
    /// Epoch milliseconds.
    pub updated_at: f64,
    /// Kept at the top.
    pub pinned: bool,
    /// Finished and put away.
    pub settled: bool,
    /// Finished since it was last looked at.
    pub unread: bool,
    /// What it waits for from the user.
    pub attention: Option<Attention>,
    /// The pull request linked to it.
    pub pull_request: Option<PullRequestState>,
    /// The key of the thread in which it goes on on another computer, once that one is here.
    pub moved_to: Option<String>,
}

/// What a row is made from, cheap to hold for thousands of threads.
#[derive(Debug, Clone, PartialEq)]
struct Row {
    server: ServerKey,
    thread: Same<ThreadShell>,
    config: Option<Same<ServerConfig>>,
    moved_to: Option<String>,
}

thread_local! {
    static ALL: LiveList<Row> = LiveList::new_with_patch(
        |changes| any_thread(changes) || changes.servers.values().any(|server| server.config),
        read,
        patch_all,
    );
    static WAITING: LiveValue<u32> = LiveValue::new(any_thread, count_waiting);
    static WORKING: LiveValue<u32> = LiveValue::new(any_thread, count_working);
}

fn any_thread(changes: &Changes) -> bool {
    changes.server_list
        || changes.servers.values().any(|server| {
            server.chats_reset || !server.chats.is_empty() || !server.chats_removed.is_empty()
        })
}

/// Whether a thread is one of its own, not the inside of another one.
fn listed(thread: &ThreadShell) -> bool {
    thread.archived_at.is_none()
        && thread.lineage.relationship_to_parent != Some(Relationship::Subagent)
}

fn moved_to(servers: &[Arc<ServerSnapshot>], thread: &ThreadShell) -> Option<String> {
    let Some(Handoff::Departed(moved)) = &thread.handoff else {
        return None;
    };
    let server = servers.iter().find(|server| {
        let config = server.config.as_ref();
        config.is_some_and(|config| config.environment.environment_id == moved.environment_id)
    })?;
    let id = moved.thread_id.as_str();
    let there = server.chats.threads.get(id)?;
    listed(there).then(|| format!("{}/{id}", server.key))
}

fn patch_all(rows: &mut Rows<Row>, client: &Client, changes: &Changes) -> Option<ListChange> {
    if changes.server_list
        || changes
            .servers
            .values()
            .any(|server| server.chats_reset || server.config || !server.chats_removed.is_empty())
    {
        return None;
    }
    // Validate first so returning `None` never leaves `rows` partially mutated.
    let mut key_buf = String::new();
    for (server_key, server_changes) in &changes.servers {
        if server_changes.chats.is_empty() {
            continue;
        }
        let server = client.server(server_key)?;
        for id in &server_changes.chats {
            let thread = server.chats.threads.get(id)?;
            if !listed(thread) || matches!(thread.handoff, Some(Handoff::Departed(_))) {
                return None;
            }
            key_buf.clear();
            let _ = write!(key_buf, "{server_key}/{id}");
            if !rows.contains_key(key_buf.as_str()) {
                return None;
            }
        }
    }
    let mut changed = Vec::new();
    for (server_key, server_changes) in &changes.servers {
        if server_changes.chats.is_empty() {
            continue;
        }
        let server = client.server(server_key)?;
        let config = server.config.clone().map(Same);
        for id in &server_changes.chats {
            let thread = server.chats.threads.get(id)?;
            key_buf.clear();
            let _ = write!(key_buf, "{server_key}/{id}");
            if let Some(idx) = rows.get_index_of(key_buf.as_str())
                && let Some((key, row)) = rows.get_index_mut(idx)
            {
                let next = Row {
                    server: server.key.clone(),
                    thread: Same(thread.clone()),
                    config: config.clone(),
                    moved_to: None,
                };
                if *row != next {
                    let key = key.clone();
                    *row = next;
                    changed.push(key);
                }
            }
        }
    }
    Some(ListChange {
        splices: Vec::new(),
        changed,
    })
}

fn read(client: &Client) -> Rows<Row> {
    let mut rows = Rows::new();
    let servers = client.servers();
    let mut key_buf = String::new();
    for server in &servers {
        rows.reserve(server.chats.threads.len());
        let config = server.config.clone().map(Same);
        for (id, thread) in server.chats.threads.iter() {
            if listed(thread) {
                key_buf.clear();
                let _ = write!(key_buf, "{}/{id}", server.key);
                let key: Arc<str> = Arc::from(key_buf.as_str());
                rows.insert(
                    key.into(),
                    Row {
                        server: server.key.clone(),
                        thread: Same(thread.clone()),
                        config: config.clone(),
                        moved_to: moved_to(&servers, thread),
                    },
                );
            }
        }
    }
    rows
}

fn count_waiting(client: &Client) -> u32 {
    let waiting = |thread: &Arc<ThreadShell>| {
        listed(thread) && (attention(thread).is_some() || unread(thread))
    };
    let count: usize = client
        .servers()
        .iter()
        .map(|server| server.chats.threads.values().filter(|t| waiting(t)).count())
        .sum();
    u32::try_from(count).unwrap_or(u32::MAX)
}

/// Threads on this computer whose agent a stop of the server would interrupt.
fn count_working(client: &Client) -> u32 {
    let works = |thread: &&Arc<ThreadShell>| {
        thread.active_run_id.is_some() || !thread.pending_background_tasks.is_empty()
    };
    let count = client
        .server(&ServerKey::new(local_key()))
        .map_or(0, |server| {
            server.chats.threads.values().filter(works).count()
        });
    u32::try_from(count).unwrap_or(u32::MAX)
}

fn attention(thread: &ThreadShell) -> Option<Attention> {
    let request = thread.pending_runtime_request.as_ref()?;
    Some(match request.kind {
        RequestKind::UserInput | RequestKind::McpElicitation => Attention::Question,
        _ => Attention::Approval,
    })
}

fn unread(thread: &ThreadShell) -> bool {
    if matches!(thread.status, Status::Interrupted | Status::Cancelled)
        || thread.latest_run_quiet == Some(true)
    {
        return false;
    }
    match (
        thread.latest_run_completed_at.flatten(),
        thread.last_visited_at.flatten(),
    ) {
        (Some(completed), Some(visited)) => completed.epoch_millis() > visited.epoch_millis(),
        _ => false,
    }
}

pub fn provider(config: Option<&ServerConfig>, thread: &ThreadShell) -> Option<Provider> {
    let instance = config?
        .providers
        .iter()
        .find(|provider| provider.instance_id == thread.provider_instance_id)?;
    match instance.driver.as_str() {
        "claudeAgent" => Some(Provider::Claude),
        "codex" => Some(Provider::Codex),
        "antigravity" => Some(Provider::Antigravity),
        "devin" => Some(Provider::Devin),
        "grok" => Some(Provider::Grok),
        _ => None,
    }
}

impl From<&Row> for Thread {
    fn from(row: &Row) -> Self {
        let thread = &*row.thread.0;
        let config = row.config.as_ref().map(|config| &*config.0);
        Self {
            server: row.server.to_string(),
            id: thread.id.as_str().to_owned(),
            project_id: Some(thread.project_id.as_str().to_owned()),
            title: thread.title.clone(),
            provider: provider(config, thread),
            status: match thread.status {
                Status::Idle => ThreadStatus::Idle,
                Status::Preparing
                | Status::Queued
                | Status::Starting
                | Status::Running
                | Status::Waiting => ThreadStatus::Running,
                Status::Failed => ThreadStatus::Failed,
                Status::Completed
                | Status::Interrupted
                | Status::Cancelled
                | Status::RolledBack => ThreadStatus::Done,
            },
            branch: thread.branch.clone(),
            #[allow(clippy::cast_precision_loss)]
            updated_at: thread.updated_at.epoch_millis() as f64,
            pinned: thread.pinned_at.flatten().is_some(),
            settled: thread.settled_override == Some(Settled::Settled),
            unread: unread(thread),
            attention: attention(thread),
            pull_request: sidebar::pull_request(thread).map(PullRequestState::from),
            moved_to: row.moved_to.clone(),
        }
    }
}

fn chat(server: &str, thread: &str) -> ChatKey {
    ChatKey::new(ServerKey::new(server), thread)
}

async fn send(server: String, thread: String, command: ThreadCommand) -> Result<(), String> {
    live::command(|client| client.thread_command(chat(&server, &thread), command)).await?;
    Ok(())
}

/// The threads of every server. A key is `server/thread`.
#[module]
pub struct Threads;

#[module]
impl Threads {
    /// The key of every thread that is not archived and not a subagent's.
    pub fn keys() -> Vec<SharedString> {
        ALL.with(LiveList::keys)
    }

    /// One thread, or null when it is not in the list.
    pub fn row(key: String) -> Option<Thread> {
        ALL.with(|all| all.row(&key)).as_ref().map(Thread::from)
    }

    /// Hears how the list changes.
    pub fn on_change(#[args(change)] listener: Callback<ListChange>) -> Stop {
        ALL.with(|all| all.on_change(listener))
    }

    /// How many threads wait for the user or have something unread.
    pub fn waiting() -> u32 {
        WAITING.with(LiveValue::now)
    }

    /// Hears when that number changes.
    pub fn on_waiting(#[args(count)] listener: Callback<u32>) -> Stop {
        WAITING.with(|waiting| waiting.on_change(listener))
    }

    /// How many threads on this computer have an agent at work.
    pub fn working() -> u32 {
        WORKING.with(LiveValue::now)
    }

    /// Hears when that number changes.
    pub fn on_working(#[args(count)] listener: Callback<u32>) -> Stop {
        WORKING.with(|working| working.on_change(listener))
    }

    /// Renames a thread. The list shows the name at once and takes it back when this fails.
    pub async fn rename(server: String, thread: String, title: String) -> Result<(), String> {
        send(server, thread, ThreadCommand::Rename { title }).await
    }

    /// Notes that the user has seen what the thread did.
    pub fn mark_read(server: String, thread: String) {
        let key = format!("{server}/{thread}");
        // Also what still waits for an answer: it is on the screen now.
        #[cfg(target_os = "android")]
        crate::android::cancel(&key);
        let Some(row) = ALL.with(|all| all.row(&key)) else {
            return;
        };
        if !unread(&row.thread.0) {
            return;
        }
        if let Some(client) = live::client() {
            let command = ThreadCommand::Visit {
                visited_at: row.thread.0.updated_at,
                opened: false,
            };
            // It is only a mark: when it fails the thread stays unread.
            drop(client.thread_command(chat(&server, &thread), command));
        }
    }

    /// Deletes a thread and its history.
    pub async fn delete(server: String, thread: String) -> Result<(), String> {
        let command = ThreadCommand::Delete {
            only_if_unused: false,
        };
        send(server, thread, command).await
    }
}
