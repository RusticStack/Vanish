//! What the end of a chat says about it: who waits for the user, a stop that takes long, work that
//! goes on in the background, and that the chat is snoozed or settled.

use nsh_core::prelude::*;
use vanish_client::chat::ChatData;
use vanish_client::contracts::{
    OrchestrationV2RunStatus as RunStatus, OrchestrationV2TurnItem as Item,
    OrchestrationV2TurnItemStatus, PullRequestMergeability, PullRequestState,
    ThreadPullRequestLink, UNTIL_PULL_REQUEST_CHANGES,
};
use vanish_client::pull_requests::PullRequestPlace;
use vanish_client::sidebar::snooze::{INDEFINITE, snooze_news};
use vanish_client::{ServerSnapshot, ThreadShell};
use vanish_timeline::{BackgroundKind, BackgroundTask, Timeline, command_text};

use super::contexts::ChatPullState;
use super::detail::{ChatCommand, ChatOutputText};
use super::rows::{ChatAgent, agent_title, number, one_line, shared, started_at, subagent};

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
    /// The first of them is a subagent, not a side chat.
    pub agents: bool,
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
    /// What the subagent does now.
    pub activity: Option<SharedString>,
    /// Epoch milliseconds.
    pub started_at: Option<f64>,
    /// The subagent's chat.
    pub thread: Option<SharedString>,
    /// "approval", "question": what the subagent waits for.
    pub needs: Option<SharedString>,
    pub command: Option<ChatCommand>,
    /// The pull request on GitHub.
    pub link: Option<SharedString>,
    pub agent: Option<ChatAgent>,
    pub pull: Option<ChatWatched>,
}

/// A pull request the agent waits for, as far as it is known.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ChatWatched {
    pub number: f64,
    pub title: SharedString,
    pub state: ChatPullState,
    pub head: SharedString,
    pub base: SharedString,
    pub author: Option<SharedString>,
    pub additions: Option<f64>,
    pub deletions: Option<f64>,
    /// `passing`, `failing` or `pending`, while it is open.
    pub checks: Option<SharedString>,
    /// It is open and does not fit onto its base.
    pub conflict: bool,
    /// `approved`, `changes-requested` or `review-required`, while it is open.
    pub review: Option<SharedString>,
}

/// Work that goes on after the turn ended.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ChatWaiting {
    pub title: SharedString,
    pub detail: Option<SharedString>,
    /// Only the user can finish it.
    pub yours: bool,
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
    /// The snooze ends when a pull request of the chat changes.
    pub until_pull_request: bool,
    /// The change of a pull request that ended the snooze.
    pub news: Option<String>,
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
        request.kind.as_str(),
        "user_input" | "mcp_elicitation"
    ))
}

/// How a task is called, if it has a name.
fn named(task: &BackgroundTask) -> Option<String> {
    let name = task.description.as_deref()?;
    let name = match task.kind {
        BackgroundKind::Subagent => agent_title(name),
        BackgroundKind::Command | BackgroundKind::Monitor => command_text(name),
        BackgroundKind::BackgroundTask => name.trim().to_owned(),
    };
    (!name.is_empty()).then_some(name)
}

/// A linked pull request, once the server has asked GitHub.
pub(super) fn watched(link: &ThreadPullRequestLink) -> Option<ChatWatched> {
    let now = link.snapshot.as_ref()?;
    let is_open = now.state == PullRequestState::Open;
    #[expect(clippy::cast_precision_loss, reason = "counts of lines")]
    let number = |value: u64| value as f64;
    let flat = |value: Option<String>| value.filter(|_| is_open).map(shared);
    Some(ChatWatched {
        number: number(link.number),
        title: shared(&now.title),
        state: match now.state {
            PullRequestState::Open if now.is_draft => ChatPullState::Draft,
            PullRequestState::Open => ChatPullState::Open,
            PullRequestState::Merged => ChatPullState::Merged,
            PullRequestState::Closed => ChatPullState::Closed,
        },
        head: shared(&now.head_branch),
        base: shared(&now.base_branch),
        author: (now.author.as_ref().and_then(Option::as_ref)).map(|author| shared(&author.login)),
        additions: now.additions.map(number),
        deletions: now.deletions.map(number),
        checks: flat(
            now.checks_state
                .flatten()
                .map(|state| state.as_str().to_owned()),
        ),
        conflict: is_open && now.mergeability == Some(PullRequestMergeability::Conflicting),
        review: flat(
            now.review_decision
                .flatten()
                .map(|state| state.as_str().to_owned()),
        ),
    })
}

/// Where a chat stands.
#[derive(Clone, Copy)]
pub struct Around<'a> {
    pub server: Option<&'a ServerSnapshot>,
    pub thread: &'a str,
    pub server_of: &'a dyn Fn(&str) -> Option<SharedString>,
}

fn task(timeline: &Timeline, around: Around, task: &BackgroundTask) -> ChatTask {
    let server = around.server;
    let item = timeline.task_item(task).map(|source| &source.item);
    let started = item
        .and_then(started_at)
        .map(|at| number(at.epoch_millis()));
    let ran = match item {
        Some(Item::CommandExecution(command)) => Some(command),
        _ => None,
    };
    let command = task
        .command
        .as_deref()
        .or(ran.map(|command| command.input.as_str()));
    let command = command.map(|command| ChatCommand {
        item: ran.map_or_else(SharedString::default, |command| shared(command.id.as_str())),
        thread: task.source_thread_id.as_ref().map(shared),
        command: shared(command_text(command)),
        output: ChatOutputText::default(),
        exit_code: None,
        running: true,
        loading: false,
        missing: None,
    });
    let agent = match item {
        Some(Item::Subagent(agent)) => Some(agent),
        _ => None,
    };
    let threads = server.map(|server| &server.chats.threads);
    let watcher = task.source_thread_id.as_deref().unwrap_or(around.thread);
    let pull = task.link.as_deref().and_then(|address| {
        let own = threads?.get(watcher)?;
        watched(PullRequestPlace::at(address)?.linked(own)?)
    });
    let of_item = agent.and_then(|agent| agent.child_thread_id.as_ref());
    let child = task
        .child_thread_id
        .as_deref()
        .or(of_item.map(|id| id.as_str()))
        .filter(|_| task.kind == BackgroundKind::Subagent);
    let shell = child.and_then(|child| server?.chats.threads.get(child));
    let needs = shell
        .and_then(|shell| asks(shell))
        .map(|question| if question { "question" } else { "approval" });
    let name = named(task).or_else(|| shell.map(|shell| agent_title(&shell.title)));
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
        activity: agent
            .and_then(|agent| agent.progress.as_deref())
            .map(one_line)
            .filter(|line| !line.is_empty())
            .map(shared),
        started_at: started,
        thread: child.map(shared),
        needs: needs.map(Into::into),
        command,
        link: task.link.as_deref().map(shared),
        agent: item.and_then(|item| {
            let needs = needs.map(|needs| match needs {
                "question" => "Needs input",
                _ => "Needs approval",
            });
            let mut agent = subagent(item, needs, around.server_of)?;
            agent.thread = child.map(shared).or(agent.thread);
            Some(agent)
        }),
        pull,
    }
}

/// Work in the background: what only the user can finish, and the rest.
pub fn waiting(timeline: &Timeline, around: Around) -> (Option<ChatWaiting>, Option<ChatWaiting>) {
    let work = timeline.background_work();
    let (yours, others): (Vec<_>, Vec<_>) = work.into_iter().partition(|task| task.needs_user);
    (
        waiting_on(timeline, around, &yours, true),
        waiting_on(timeline, around, &others, false),
    )
}

fn waiting_on(
    timeline: &Timeline,
    around: Around,
    work: &[BackgroundTask],
    yours: bool,
) -> Option<ChatWaiting> {
    // An awaited pull request or command, and every subagent, keep the chat from being done.
    let held = work.iter().any(|task| {
        task.awaited
            || matches!(
                task.kind,
                BackgroundKind::Subagent | BackgroundKind::BackgroundTask
            )
    });
    let commands = work
        .iter()
        .all(|task| !matches!(task.kind, BackgroundKind::Subagent));
    let tasks = work.iter().map(|one| task(timeline, around, one));
    let mut tasks: Vec<ChatTask> = tasks.collect();
    let names = || {
        let names: Vec<&str> = tasks.iter().map(|task| task.title.as_str()).collect();
        shared(names.join(", "))
    };
    let (title, detail) = match work {
        [] => return None,
        _ if yours => ("Waiting on you".to_owned(), Some(names())),
        [one] => {
            let doing = if held { "Waiting" } else { "Running" };
            let title = match named(one) {
                Some(name) => format!("{doing} · {name}"),
                None if held => format!("Waiting on a {}", word(one.kind)),
                None => format!("Running a {}", word(one.kind)),
            };
            (title, tasks[0].activity.clone())
        }
        many => {
            let doing = if held { "Waiting on" } else { "Running" };
            let active = tasks.iter().find_map(|task| {
                let activity = task.activity.as_ref()?;
                Some(shared(format!("{}: {activity}", task.title)))
            });
            (
                format!("{doing} {}", counted(many)),
                Some(active.unwrap_or_else(names)),
            )
        }
    };
    // Those that wait for the user come first, then the other subagents, pull requests last.
    tasks.sort_by_key(|task| {
        (
            task.kind != ChatTaskKind::Subagent,
            task.needs.is_none(),
            task.kind == ChatTaskKind::PullRequest,
        )
    });
    Some(ChatWaiting {
        title: shared(title),
        detail,
        yours,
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
            .is_some_and(|rel| rel.as_str() == "subagent");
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
        agents: agents > 0,
        chats,
    })
}

/// The last stop, until the run ends. Of a run that is over, only one that its background work
/// ignores, while there still `is_background` work.
pub fn stop(data: &ChatData, is_background: bool) -> Option<ChatStop> {
    let started = data
        .runs
        .values()
        .filter(|run| run.status != RunStatus::Queued);
    let run = started.max_by_key(|run| run.ordinal)?;
    let over = matches!(
        run.status,
        RunStatus::Completed
            | RunStatus::Interrupted
            | RunStatus::Failed
            | RunStatus::Cancelled
            | RunStatus::RolledBack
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
    if over && !(unresponsive && is_background) {
        return None;
    }
    let at = request.started_at.as_ref().unwrap_or(&request.updated_at);
    Some(ChatStop {
        run: shared(run.id.as_str()),
        since: number(at.epoch_millis()),
        unresponsive,
    })
}

/// How many messages wait for the turn to end.
pub fn queued(data: &ChatData) -> f64 {
    let runs = data.runs.values();
    let waits = runs.filter(|run| run.status == RunStatus::Queued);
    number(i64::try_from(waits.count()).unwrap_or_default())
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
        // The message field says it when the snooze lasts as long as a limit of the account.
        let limit = shell.limit_recovery.iter().flatten().any(|recovery| {
            let reset = vanish_client::contracts::DateTimeUtc::parse(&recovery.reset_at);
            recovery.snooze == Some(true) && reset.is_some_and(|at| at.epoch_millis() == until)
        });
        return (!limit).then(|| ChatRest {
            kind: ChatRestKind::Snoozed,
            at: (until < INDEFINITE).then(|| number(until)),
            until_pull_request: until == UNTIL_PULL_REQUEST_CHANGES,
            // Known here before the clock of this computer gets there.
            news: snooze_news(shell).map(str::to_owned),
        });
    }
    let settled = shell
        .settled_override
        .is_some_and(|settled| settled.as_str() == "settled");
    if settled {
        return Some(ChatRest {
            kind: ChatRestKind::Settled,
            at: shell
                .settled_at
                .as_ref()
                .map(|at| number(at.epoch_millis())),
            until_pull_request: false,
            news: None,
        });
    }
    let unseen =
        until.is_some_and(|until| time(&shell.last_visited_at).is_none_or(|seen| seen < until));
    unseen.then_some(ChatRest {
        kind: ChatRestKind::Woke,
        at: None,
        until_pull_request: false,
        news: snooze_news(shell).map(str::to_owned),
    })
}
