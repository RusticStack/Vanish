//! How far a chat or an agent got, and what the server's words for that read as.

use std::collections::HashSet;

use indexmap::IndexMap;
use indexmap::map::Entry;
use vanish_contracts::{
    DateTimeUtc, OrchestrationV2AppThreadLineageRelationshipToParent as Relationship,
    OrchestrationV2RunStatus as RunStatus, OrchestrationV2ShellThreadStatus as ChatStatus,
    OrchestrationV2ThreadShellActivityRunStatus as Activity,
    OrchestrationV2TurnItemStatus as Status,
};

use super::{Timing, Tone};
use crate::ThreadShell;
use crate::chat::{ChatData, Run, Subagent};
use crate::composer::active_run;

fn millis(at: Option<Option<DateTimeUtc>>) -> Option<i64> {
    at.flatten().map(DateTimeUtc::epoch_millis)
}

pub(super) fn is_active(status: Status) -> bool {
    matches!(status, Status::Pending | Status::Running | Status::Waiting)
}

pub(super) fn is_settled(status: Status) -> bool {
    matches!(
        status,
        Status::Completed | Status::Failed | Status::Cancelled | Status::Interrupted
    )
}

/// What a status reads as, for a chat, an agent or a transfer.
pub(super) fn label(word: &str) -> &'static str {
    match word {
        "preparing" | "starting" => "Starting",
        "running" => "Running",
        "pending" | "queued" => "Queued",
        "waiting" => "Waiting",
        "completed" => "Done",
        "failed" => "Failed",
        "cancelled" | "interrupted" => "Stopped",
        "rolled_back" => "Reverted",
        "resolved_native" => "Resolved (native)",
        "resolved_portable" => "Resolved (portable)",
        "consumed" => "Consumed",
        "superseded" => "Superseded",
        "idle" => "Idle",
        _ => "Unknown",
    }
}

pub(super) fn tone(word: &str) -> Tone {
    match word {
        "pending" | "running" | "waiting" => Tone::Busy,
        "failed" => Tone::Failed,
        "completed" => Tone::Done,
        _ => Tone::Quiet,
    }
}

pub(super) fn activity(chat: &ThreadShell) -> Option<Activity> {
    chat.activity_run_status.flatten()
}

/// What a chat does, in the server's word.
pub(super) fn chat_word(chat: &ThreadShell) -> &'static str {
    activity(chat).map_or(chat.status.as_str(), Activity::as_str)
}

/// What a chat does, as an agent's status.
pub(super) fn chat_status(chat: &ThreadShell) -> Status {
    status(chat_word(chat))
}

/// The status of an agent whose turn or chat has the status `word`.
fn status(word: &str) -> Status {
    match word {
        "preparing" | "starting" | "queued" => Status::Pending,
        "running" => Status::Running,
        "waiting" => Status::Waiting,
        "completed" => Status::Completed,
        "failed" => Status::Failed,
        "cancelled" => Status::Cancelled,
        "interrupted" | "rolled_back" => Status::Interrupted,
        _ => Status::Idle,
    }
}

/// Whether a turn of a chat runs, so that text can stream into it.
pub(super) fn is_streaming(chat: &ThreadShell) -> bool {
    match chat.activity_run_status {
        Some(run) => run.is_some(),
        None => matches!(
            chat.status,
            ChatStatus::Preparing
                | ChatStatus::Starting
                | ChatStatus::Running
                | ChatStatus::Waiting
        ),
    }
}

/// When a chat last changed. The changes of a running turn do not count: every bit of text is one,
/// and rows that sort by it would trade places all the time.
pub(super) fn touched(chat: &ThreadShell) -> i64 {
    let at = if is_streaming(chat) {
        chat.created_at
    } else {
        chat.updated_at
    };
    at.epoch_millis()
}

/// Whether a chat is an agent's own: not a side chat, which the user has with an agent.
pub(super) fn is_agent_chat(chat: &ThreadShell) -> bool {
    chat.lineage.relationship_to_parent == Some(Relationship::Subagent)
        && chat.lineage.side_chat != Some(true)
}

/// How long an agent worked, or since when it does.
pub(super) fn timing(status: Status, started: Option<i64>, ended: Option<i64>) -> Option<Timing> {
    let started = started?;
    let ended = if is_active(status) {
        None
    } else {
        Some(ended?)
    };
    Some(Timing { started, ended })
}

/// What the turns of an agent's own chat say about it.
#[derive(Debug, Clone, Copy)]
pub(super) struct Turns {
    pub status: Status,
    /// A turn runs or waits in the queue.
    is_live: bool,
    live_since: Option<i64>,
    /// When the latest turn was asked for or began.
    latest: Option<i64>,
    started: Option<i64>,
    ended: Option<i64>,
    touched: i64,
}

impl Turns {
    pub fn listed(chat: &ThreadShell) -> Self {
        let started = millis(chat.latest_run_started_at);
        Self {
            status: chat_status(chat),
            is_live: activity(chat).is_some() || chat.status == ChatStatus::Queued,
            live_since: millis(chat.activity_run_started_at),
            latest: millis(chat.latest_run_requested_at).max(started),
            started,
            ended: millis(chat.latest_run_completed_at),
            touched: touched(chat),
        }
    }

    /// For a chat that is open but not in the list.
    pub fn opened(chat: &ChatData) -> Self {
        let live = active_run(chat);
        let latest = chat.runs.values().max_by_key(|run| run.ordinal);
        let latest = latest.map(|run| &**run);
        let since = |run: Option<&Run>| Some(run?.started_at?.epoch_millis());
        let requested = latest.map(|run| run.requested_at.epoch_millis());
        Self {
            status: live
                .or(latest)
                .map_or(Status::Idle, |run| status(run.status.as_str())),
            is_live: live.is_some() || latest.is_some_and(|run| run.status == RunStatus::Queued),
            live_since: since(live),
            latest: requested.max(since(latest)),
            started: since(latest),
            ended: latest.and_then(|run| Some(run.completed_at?.epoch_millis())),
            touched: requested.unwrap_or(0),
        }
    }
}

/// How far an agent is.
#[derive(Debug, Clone, Copy)]
pub(super) struct Progress<'a> {
    pub status: Status,
    pub started: Option<i64>,
    pub ended: Option<i64>,
    pub updated: i64,
    /// What it does right now.
    pub doing: Option<&'a str>,
    pub result: Option<&'a str>,
}

impl<'a> Progress<'a> {
    /// An agent nothing is known of.
    pub const IDLE: Self = Self {
        status: Status::Idle,
        started: None,
        ended: None,
        updated: 0,
        doing: None,
        result: None,
    };

    fn recorded(agent: &'a Subagent) -> Self {
        Self {
            status: agent.status,
            started: agent.started_at.map(DateTimeUtc::epoch_millis),
            ended: agent.completed_at.map(DateTimeUtc::epoch_millis),
            updated: agent.updated_at.epoch_millis(),
            doing: agent.progress.as_deref(),
            result: agent.result.as_deref(),
        }
    }

    /// What the chat above recorded, or the agent's own chat when that went on afterwards.
    pub fn new(agent: &'a Subagent, chat: Option<&ThreadShell>) -> Self {
        Self::after(agent, chat.map(Turns::listed))
    }

    /// The same with the `turns` of its own chat.
    pub fn after(agent: &'a Subagent, turns: Option<Turns>) -> Self {
        let recorded = Self::recorded(agent);
        let goes_on = agent.workflow.is_none() && !is_active(agent.status);
        let known = recorded.ended.unwrap_or(recorded.updated);
        let is_newer = |turns: &Turns| {
            goes_on && (turns.is_live || turns.latest.is_some_and(|latest| latest > known))
        };
        let Some(turns) = turns.filter(is_newer) else {
            return recorded;
        };
        let (started, ended) = if turns.is_live {
            (turns.live_since, None)
        } else {
            (turns.started, turns.ended)
        };
        Self {
            status: turns.status,
            started,
            ended,
            updated: ended.or(started).unwrap_or(turns.touched),
            doing: None,
            result: None,
        }
    }

    /// An agent without a record, by the `turns` of its chat alone.
    pub fn of_turns(turns: Turns) -> Self {
        let is_active = is_active(turns.status);
        Self {
            status: turns.status,
            started: turns.live_since.or(turns.started),
            ended: turns.ended.filter(|_| !is_active),
            ..Self::IDLE
        }
    }

    /// An agent known by its chat alone.
    pub fn of_chat(chat: &ThreadShell) -> Self {
        let status = chat_status(chat);
        let (started, ended) = if is_active(status) {
            (millis(chat.activity_run_started_at), None)
        } else {
            let created = chat.created_at.epoch_millis();
            (
                millis(chat.latest_run_started_at).or(Some(created)),
                millis(chat.latest_run_completed_at),
            )
        };
        Self {
            status,
            started,
            ended,
            updated: touched(chat),
            doing: None,
            result: None,
        }
    }

    pub fn timing(&self) -> Option<Timing> {
        timing(self.status, self.started, self.ended)
    }
}

/// The task that stands for each chat agents work in, by that chat: the running one, or the newest.
pub(super) fn latest_by_chat<'a>(
    agents: impl Iterator<Item = &'a Subagent>,
) -> IndexMap<&'a str, &'a Subagent> {
    // A task that waits in the queue has a start as well; only its status says that it waits.
    let runs = |agent: &Subagent| matches!(agent.status, Status::Running | Status::Waiting);
    let order = |agent: &Subagent| agent.started_at.unwrap_or(agent.updated_at).epoch_millis();
    let mut latest: IndexMap<&str, &Subagent> = IndexMap::new();
    for agent in agents {
        let Some(chat) = &agent.child_thread_id else {
            continue;
        };
        match latest.entry(chat.as_str()) {
            Entry::Vacant(entry) => {
                entry.insert(agent);
            }
            Entry::Occupied(mut entry) => {
                let before = *entry.get();
                let replaces = match (runs(before), runs(agent)) {
                    (true, false) => false,
                    (false, true) => true,
                    _ => order(agent) >= order(before),
                };
                if replaces {
                    entry.insert(agent);
                }
            }
        }
    }
    latest
}

/// The agents a chat started here, without those of turns that were taken back.
#[derive(Debug, Default)]
pub(super) struct Kept<'a> {
    pub agents: Vec<&'a Subagent>,
    /// Chats that only turns taken back name.
    pub undone: HashSet<&'a str>,
}

impl<'a> Kept<'a> {
    pub fn new(chat: Option<&'a ChatData>) -> Self {
        let mut kept = Self::default();
        let Some(chat) = chat else {
            return kept;
        };
        let is_undone = |agent: &Subagent| {
            let run = agent.run_id.as_ref();
            run.and_then(|run| chat.runs.get(run.as_str()))
                .is_some_and(|run| run.status == RunStatus::RolledBack)
        };
        let here = chat.subagents.values().map(|agent| &**agent);
        for agent in here.filter(|agent| agent.remote_child.is_none()) {
            if is_undone(agent) {
                kept.undone.extend(chats(agent));
            } else {
                kept.agents.push(agent);
            }
        }
        for agent in &kept.agents {
            for chat in chats(agent) {
                kept.undone.remove(chat);
            }
        }
        kept
    }
}

/// The chats an agent and the members of its workflow work in.
fn chats(agent: &Subagent) -> impl Iterator<Item = &str> {
    let members = agent.workflow.iter().flat_map(|workflow| &workflow.agents);
    agent
        .child_thread_id
        .iter()
        .chain(members.filter_map(|member| member.child_thread_id.as_ref()))
        .map(|chat| chat.as_str())
}
