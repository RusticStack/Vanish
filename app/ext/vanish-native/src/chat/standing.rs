//! What the end of a chat says about it: who waits for the user, a stop that takes long, work that
//! goes on in the background, and that the chat is snoozed or settled.

use nsh_core::prelude::*;
use vanish_client::chat::ChatData;
use vanish_client::contracts::{
    OrchestrationV2RunStatus as RunStatus, OrchestrationV2TurnItem as Item,
    OrchestrationV2TurnItemStatus,
};
use vanish_client::{ServerSnapshot, ThreadShell};
use vanish_timeline::{BackgroundKind, BackgroundTask, Timeline};

use super::detail::{ChatCommand, ChatOutputText};
use super::rows::{number, shared, wire};

/// A chat the user can open from here.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ChatOther {
    pub thread: SharedString,
    pub title: SharedString,
    /// It asks something; otherwise it waits for an approval.
    pub question: bool,
}

/// Chats started from this one that wait for the user.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ChatNeeds {
    /// "Subagent needs approval", "2 side chats need input".
    pub title: SharedString,
    pub chats: Vec<ChatOther>,
}

/// A stop the agent has not finished yet.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ChatStop {
    pub run: SharedString,
    /// Epoch milliseconds.
    pub since: f64,
    /// It did not answer in time.
    pub unresponsive: bool,
    /// The server can end its processes.
    pub can_force: bool,
}

/// What a background task is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PropEnum)]
pub enum ChatTaskKind {
    Subagent,
    Command,
    Monitor,
    Task,
    PullRequest,
}

/// One thing that goes on in the background.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ChatTask {
    pub id: SharedString,
    pub kind: ChatTaskKind,
    pub title: SharedString,
    /// The turn cannot end before it.
    pub awaited: bool,
    /// Epoch milliseconds.
    pub started_at: Option<f64>,
    /// The subagent's chat.
    pub thread: Option<SharedString>,
    /// "approval", "question": what the subagent waits for.
    pub needs: Option<SharedString>,
    pub command: Option<ChatCommand>,
    /// The pull request on GitHub.
    pub link: Option<SharedString>,
}

/// Work that goes on after the turn ended.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ChatWaiting {
    pub title: SharedString,
    pub detail: Option<SharedString>,
    /// Only commands and monitors.
    pub commands: bool,
    /// Epoch milliseconds, when it is one task.
    pub started_at: Option<f64>,
    pub tasks: Vec<ChatTask>,
}

/// Why nothing goes on in a chat.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PropEnum)]
pub enum ChatRestKind {
    Snoozed,
    Settled,
    /// Its snooze ended and nobody has looked since.
    Woke,
}

#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ChatRest {
    pub kind: ChatRestKind,
    /// When a snooze ends, or since when the chat is settled. Epoch milliseconds.
    pub at: Option<f64>,
}

const fn word(kind: BackgroundKind) -> &'static str {
    match kind {
        BackgroundKind::Subagent => "subagent",
        BackgroundKind::Command => "command",
        BackgroundKind::Monitor => "monitor",
        BackgroundKind::BackgroundTask => "background task",
    }
}

/// "2 subagents, 1 command and 1 monitor".
fn counted(tasks: &[BackgroundTask]) -> String {
    use BackgroundKind::{BackgroundTask, Command, Monitor, Subagent};
    let parts: Vec<String> = [Subagent, Command, Monitor, BackgroundTask]
        .into_iter()
        .filter_map(|kind| {
            let count = tasks.iter().filter(|task| task.kind == kind).count();
            let plural = if count == 1 { "" } else { "s" };
            (count > 0).then(|| format!("{count} {}{plural}", word(kind)))
        })
        .collect();
    match parts.split_last() {
        Some((last, [])) => last.clone(),
        Some((last, before)) => format!("{} and {last}", before.join(", ")),
        None => String::new(),
    }
}

/// How a request of an agent is called: a question, or something to approve.
fn asks(thread: &ThreadShell) -> Option<bool> {
    let request = thread.pending_runtime_request.as_ref()?;
    Some(matches!(
        wire(&request.kind).as_str(),
        "user_input" | "mcp_elicitation"
    ))
}

fn task(timeline: &Timeline, server: Option<&ServerSnapshot>, task: &BackgroundTask) -> ChatTask {
    let id = task.native_item_id.as_deref().unwrap_or(&task.task_id);
    let source = timeline.item(id);
    let started = source.and_then(|source| serde_json::to_value(&source.item).ok());
    let started = started
        .as_ref()
        .and_then(|item| item.get("startedAt")?.as_str());
    let command = source.and_then(|source| match &source.item {
        Item::CommandExecution(command) => Some(ChatCommand {
            item: shared(command.id.as_str()),
            command: shared(&command.input),
            output: ChatOutputText::default(),
            exit_code: None,
            running: true,
        }),
        _ => None,
    });
    let child = task.child_thread_id.as_deref();
    let shell = child.and_then(|child| server?.chats.threads.get(child));
    let needs = shell
        .and_then(|shell| asks(shell))
        .map(|question| if question { "question" } else { "approval" });
    let name = task
        .description
        .clone()
        .or_else(|| shell.map(|shell| shell.title.clone()));
    ChatTask {
        id: shared(&task.task_id),
        kind: match task.kind {
            _ if task.link.is_some() => ChatTaskKind::PullRequest,
            BackgroundKind::Subagent => ChatTaskKind::Subagent,
            BackgroundKind::Command => ChatTaskKind::Command,
            BackgroundKind::Monitor => ChatTaskKind::Monitor,
            BackgroundKind::BackgroundTask => ChatTaskKind::Task,
        },
        title: name.map_or_else(
            || {
                let mut name = word(task.kind).to_owned();
                name[..1].make_ascii_uppercase();
                shared(name)
            },
            shared,
        ),
        awaited: task.awaited,
        started_at: super::rows::millis(started),
        thread: child.map(shared),
        needs: needs.map(Into::into),
        command,
        link: task.link.as_deref().map(shared),
    }
}

pub fn waiting(timeline: &Timeline, server: Option<&ServerSnapshot>) -> Option<ChatWaiting> {
    let work = timeline.background_work();
    let held = work.iter().any(|task| task.awaited);
    let commands = work
        .iter()
        .all(|task| matches!(task.kind, BackgroundKind::Command | BackgroundKind::Monitor));
    let mut tasks: Vec<ChatTask> = work.iter().map(|one| task(timeline, server, one)).collect();
    let (title, detail) = match work.as_slice() {
        [] => return None,
        [one] => {
            let doing = if held { "Waiting" } else { "Running" };
            let title = match &one.description {
                Some(name) => format!("{doing} · {name}"),
                None if held => format!("Waiting on a {}", word(one.kind)),
                None => format!("Running a {}", word(one.kind)),
            };
            (title, None)
        }
        many => {
            let doing = if held { "Waiting on" } else { "Running" };
            let names: Vec<&str> = many
                .iter()
                .filter_map(|task| task.description.as_deref())
                .collect();
            let detail = (!names.is_empty()).then(|| shared(names.join(", ")));
            (format!("{doing} {}", counted(many)), detail)
        }
    };
    // Those that wait for the user come first, then the other subagents.
    tasks.sort_by_key(|task| (task.kind != ChatTaskKind::Subagent, task.needs.is_none()));
    Some(ChatWaiting {
        title: shared(title),
        detail,
        commands,
        started_at: match tasks.as_slice() {
            [task] => task.started_at,
            _ => None,
        },
        tasks,
    })
}

/// The chats below this one that wait for the user, unless it waits itself: then that comes first.
pub fn needs(server: &ServerSnapshot, thread: &str) -> Option<ChatNeeds> {
    // Deeper nests than this do not happen; it ends a circle.
    const DEEPEST: usize = 32;
    let threads = &server.chats.threads;
    if threads
        .get(thread)
        .is_some_and(|own| own.pending_runtime_request.is_some())
    {
        return None;
    }
    let below = |shell: &ThreadShell| {
        let mut parent = shell.lineage.parent_thread_id.as_ref();
        for _ in 0..DEEPEST {
            let Some(id) = parent else { return false };
            if id.as_str() == thread {
                return true;
            }
            parent = threads
                .get(id.as_str())
                .and_then(|above| above.lineage.parent_thread_id.as_ref());
        }
        false
    };
    let mut chats = Vec::new();
    let (mut agents, mut sides) = (0_usize, 0_usize);
    for shell in threads.values() {
        let Some(question) = asks(shell) else {
            continue;
        };
        let agent = shell
            .lineage
            .relationship_to_parent
            .as_ref()
            .map(wire)
            .as_deref()
            == Some("subagent");
        let side = shell.lineage.side_chat == Some(true);
        if shell.archived_at.is_some() || !(agent || side) || !below(shell) {
            continue;
        }
        if side {
            sides += 1
        } else {
            agents += 1
        }
        chats.push(ChatOther {
            thread: shared(shell.id.as_str()),
            title: shared(if shell.title.trim().is_empty() {
                "Subagent"
            } else {
                &shell.title
            }),
            question,
        });
    }
    let questions = chats.iter().filter(|chat| chat.question).count();
    let what = match questions {
        0 => "approval",
        count if count == chats.len() => "input",
        _ => "you",
    };
    let title = match (agents, sides) {
        (0, 0) => return None,
        (1, 0) => format!("Subagent needs {what}"),
        (0, 1) => format!("Side chat needs {what}"),
        (count, 0) => format!("{count} subagents need {what}"),
        (0, count) => format!("{count} side chats need {what}"),
        _ => format!("{} threads need {what}", chats.len()),
    };
    Some(ChatNeeds {
        title: shared(title),
        chats,
    })
}

/// The last stop, until the run ends. Of a run that is over, only one its background work ignores.
pub fn stop(data: &ChatData, server: Option<&ServerSnapshot>) -> Option<ChatStop> {
    let started = data
        .runs
        .values()
        .filter(|run| run.status != RunStatus::Queued);
    let run = started.max_by_key(|run| run.ordinal)?;
    let over = matches!(
        wire(&run.status).as_str(),
        "completed" | "interrupted" | "failed" | "cancelled" | "rolled_back"
    );
    let mut found = None;
    for item in data.turn_items.values().rev() {
        match &**item {
            Item::RunInterruptResult(result) if result.run_id.as_ref() == Some(&run.id) => {
                return None;
            }
            Item::RunInterruptRequest(request)
                if found.is_none()
                    && request.run_id.as_ref() == Some(&run.id)
                    && request.status != OrchestrationV2TurnItemStatus::Cancelled =>
            {
                found = Some(request);
            }
            _ => {}
        }
    }
    let request = found?;
    let unresponsive = request.unresponsive_at.is_some();
    if over && !unresponsive {
        return None;
    }
    let at = request.started_at.as_ref().unwrap_or(&request.updated_at);
    let config = server.and_then(|server| server.config.as_ref());
    Some(ChatStop {
        run: shared(run.id.as_str()),
        since: number(at.epoch_millis()),
        unresponsive,
        can_force: config
            .is_some_and(|config| config.environment.capabilities.thread_force_stop == Some(true)),
    })
}

pub fn rest(server: &ServerSnapshot, thread: &str, now: i64) -> Option<ChatRest> {
    let shell = server.chats.threads.get(thread)?;
    let time = |at: &Option<Option<vanish_client::contracts::DateTimeUtc>>| {
        at.as_ref()
            .and_then(Option::as_ref)
            .map(|at| at.epoch_millis())
    };
    let until = time(&shell.snoozed_until);
    if let Some(until) = until.filter(|until| *until > now) {
        return Some(ChatRest {
            kind: ChatRestKind::Snoozed,
            at: Some(number(until)),
        });
    }
    let settled = shell.settled_override.as_ref().map(wire).as_deref() == Some("settled");
    if settled {
        return Some(ChatRest {
            kind: ChatRestKind::Settled,
            at: shell
                .settled_at
                .as_ref()
                .map(|at| number(at.epoch_millis())),
        });
    }
    let unseen =
        until.is_some_and(|until| time(&shell.last_visited_at).is_none_or(|seen| seen < until));
    unseen.then_some(ChatRest {
        kind: ChatRestKind::Woke,
        at: None,
    })
}
