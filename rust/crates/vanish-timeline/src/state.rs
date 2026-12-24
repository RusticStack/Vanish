//! What the thread as a whole says: whether it is working, which runs can be
//! rewound to, background work, the task list and each turn's changed files.

use std::collections::{HashMap, HashSet};

use serde_json::Value;
use vanish_contracts::{
    OrchestrationV2Checkpoint, OrchestrationV2CheckpointFileSummary,
    OrchestrationV2CheckpointFileTotals, OrchestrationV2CheckpointScope,
    OrchestrationV2CheckpointStatus as CheckpointStatus, OrchestrationV2PlanArtifact,
    OrchestrationV2PlanStep, OrchestrationV2Run, OrchestrationV2TurnItem as TurnItem,
    ThreadPullRequestLink,
};

use crate::entry::{Entry, Kind};
use crate::folds::LatestRun;
use crate::input::{ChatContext, ClientState};
use crate::item::{each, head, is_active};
use crate::row::{Role, Source};
use crate::text::wire;
use crate::timeline::RewindFiles;

const ACTIVITY: [&str; 4] = ["preparing", "starting", "running", "waiting"];

/// Whether the chat is busy, and since when.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Working {
    pub is_working: bool,
    pub started_at: Option<i64>,
    /// The run that can be interrupted.
    pub running_run_id: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct RunState {
    pub latest: Option<LatestRun>,
    pub working: Working,
    pub runless_active: bool,
}

fn latest_by_ordinal(
    runs: &[OrchestrationV2Run],
    keep: impl Fn(&OrchestrationV2Run) -> bool,
) -> Option<&OrchestrationV2Run> {
    runs.iter()
        .filter(|run| keep(run))
        .max_by_key(|run| run.ordinal)
}

fn is_activity(run: &OrchestrationV2Run) -> bool {
    ACTIVITY.contains(&wire(&run.status).as_str())
}

/// A queued message steered into an earlier run cancels its own run before it
/// starts; the earlier run then still presents as latest.
fn outlived_before_start(run: &OrchestrationV2Run, runs: &[OrchestrationV2Run]) -> bool {
    let Some(cancelled) = run.completed_at else {
        return false;
    };
    wire(&run.status) == "cancelled"
        && run.started_at.is_none()
        && runs.iter().any(|earlier| {
            earlier.ordinal < run.ordinal
                && wire(&earlier.status) != "queued"
                && earlier
                    .completed_at
                    .is_none_or(|at| at.epoch_millis() >= cancelled.epoch_millis())
        })
}

fn latest_unheld(runs: &[OrchestrationV2Run]) -> Option<&OrchestrationV2Run> {
    latest_by_ordinal(runs, |run| {
        !(wire(&run.status) == "queued" && run.queue_held == Some(true))
            && !outlived_before_start(run, runs)
    })
}

/// A run stopped by a usage limit stays the latest while later runs never ran.
fn usage_limited<'a>(context: &'a ChatContext, items: &[Source]) -> Option<&'a OrchestrationV2Run> {
    let end = |run: &OrchestrationV2Run| run.completed_at.map_or(i64::MAX, |at| at.epoch_millis());
    let executed = context
        .runs
        .iter()
        .filter(|run| {
            let status = wire(&run.status);
            status != "queued" && !(status == "cancelled" && run.started_at.is_none())
        })
        .max_by_key(|run| (end(run), run.ordinal))?;
    if wire(&executed.status) != "failed" {
        return None;
    }
    let failure = items
        .iter()
        .filter_map(|source| match &source.item {
            TurnItem::Error(v)
                if wire(&v.status) == "failed"
                    && v.run_id.as_ref() == Some(&executed.id)
                    && v.node_id == executed.root_node_id =>
            {
                Some(v)
            }
            _ => None,
        })
        .max_by_key(|v| (v.updated_at.epoch_millis(), v.ordinal, v.id.as_str()))?;
    if wire(&failure.failure.class) != "usage_limit" {
        return None;
    }
    let thread = context.thread.as_ref()?;
    let session_error = context
        .provider_sessions
        .iter()
        .rev()
        .find(|session| session.provider_instance_id == thread.provider_instance_id)
        .and_then(|session| session.last_error.as_deref());
    if session_error.is_some_and(|error| error != failure.failure.message) {
        return None;
    }
    context
        .runs
        .iter()
        .any(|run| run.ordinal > executed.ordinal)
        .then_some(executed)
}

fn turn_ended(context: &ChatContext, run: &OrchestrationV2Run) -> bool {
    let Some(attempt) = &run.active_attempt_id else {
        return false;
    };
    context
        .provider_turns
        .iter()
        .filter(|turn| turn.run_attempt_id.as_ref() == Some(attempt))
        .max_by_key(|turn| turn.ordinal)
        .is_some_and(|turn| !matches!(wire(&turn.status).as_str(), "pending" | "running"))
}

fn runless_started_at(context: &ChatContext) -> Option<i64> {
    let thread = context.thread.as_ref()?;
    let native_subagent = thread
        .lineage
        .relationship_to_parent
        .as_ref()
        .is_some_and(|relation| wire(relation) == "subagent")
        && wire(&thread.creation_source) == "provider";
    if !native_subagent {
        return None;
    }
    let node = context
        .nodes
        .iter()
        .rev()
        .find(|node| wire(&node.kind) == "root_turn" && node.run_id.is_none())?;
    matches!(
        wire(&node.status).as_str(),
        "pending" | "running" | "waiting"
    )
    .then(|| node.started_at.map(|at| at.epoch_millis()))
    .flatten()
}

pub(crate) fn run_state(context: &ChatContext, client: &ClientState, items: &[Source]) -> RunState {
    let presented = usage_limited(context, items).or_else(|| latest_unheld(&context.runs));
    let live = latest_by_ordinal(&context.runs, is_activity);
    let holds = holds_completion(&background_of(context, items, presented));
    let has_runtime = presented.is_some() || holds;
    let latest = live.or(presented);
    let phase = if !has_runtime {
        String::new()
    } else if usage_limited(context, items).is_some() {
        "failed".to_owned()
    } else if holds && presented.is_none_or(|run| wire(&run.status) != "failed") {
        "idle".to_owned()
    } else {
        live.or(presented)
            .map_or_else(|| "idle".to_owned(), |run| wire(&run.status).into())
    };
    let busy = matches!(
        phase.as_str(),
        "preparing" | "starting" | "queued" | "running" | "waiting"
    );
    let runless = runless_started_at(context);
    let started = live.filter(|_| has_runtime).map(|run| {
        run.work_started_at
            .or(run.started_at)
            .unwrap_or(run.requested_at)
            .epoch_millis()
    });
    let running = has_runtime
        .then(|| {
            latest_by_ordinal(&context.runs, |run| {
                matches!(
                    wire(&run.status).as_str(),
                    "preparing" | "starting" | "running"
                )
            })
        })
        .flatten()
        .map(|run| run.id.as_str().to_owned());
    RunState {
        latest: latest.map(|run| LatestRun {
            id: run.id.as_str().to_owned(),
            status: wire(&run.status).into(),
            started_at: run.started_at.map(|at| at.epoch_millis()),
            completed_at: run.completed_at.map(|at| at.epoch_millis()),
            turn_ended: is_activity(run) && turn_ended(context, run),
        }),
        working: Working {
            is_working: busy || client.sending || client.compacting || runless.is_some(),
            started_at: started.or(client.send_started_at).or(runless),
            running_run_id: running,
        },
        runless_active: runless.is_some(),
    }
}

/// Approvals that wait for an answer.
pub(crate) fn pending_approvals(context: &ChatContext) -> HashSet<String> {
    context
        .runtime_requests
        .iter()
        .filter(|request| {
            wire(&request.status) == "pending"
                && !matches!(
                    wire(&request.kind).as_str(),
                    "user_input" | "auth_refresh" | "dynamic_tool_call"
                )
        })
        .map(|request| request.id.as_str().to_owned())
        .collect()
}

fn repository_scopes(context: &ChatContext) -> HashSet<&str> {
    context
        .checkpoint_scopes
        .iter()
        .filter(|scope| scope.repository_path.is_some())
        .map(|scope| scope.id.as_str())
        .collect()
}

/// The thread's own checkpoint a rewind to `turn` would restore.
pub(crate) fn revert_checkpoint(
    context: &ChatContext,
    turn: u64,
) -> Option<&OrchestrationV2Checkpoint> {
    let repositories = repository_scopes(context);
    context.checkpoints.iter().rev().find(|checkpoint| {
        !repositories.contains(checkpoint.scope_id.as_str())
            && wire(&checkpoint.status) != "stale"
            && (checkpoint.app_run_ordinal == Some(turn)
                || checkpoint.app_run_ordinal.is_none()
                    && checkpoint.ordinal_within_scope == turn
                    && (turn == 0 || checkpoint.conversation_only.is_some()))
    })
}

/// What the server brings back on disk with `checkpoint`, the target of a rewind. In the
/// project's own folder it brings back nothing: others work there too.
pub(crate) fn rewind_files(
    context: &ChatContext,
    checkpoint: &OrchestrationV2Checkpoint,
) -> Option<RewindFiles> {
    context.thread.as_ref()?.worktree_path.as_ref()?;
    if checkpoint.conversation_only.is_some() {
        return None;
    }
    match checkpoint.status {
        CheckpointStatus::Ready => Some(RewindFiles::All),
        // A folder that is no repository.
        CheckpointStatus::Missing => {
            let target = checkpoint.app_run_ordinal.unwrap_or(0);
            repository_scopes(context)
                .into_iter()
                .any(|scope| restores(context, scope, target))
                .then_some(RewindFiles::Repositories)
        }
        _ => None,
    }
}

/// Whether the repository of `scope` has a snapshot from before the runs after `target`.
fn restores(context: &ChatContext, scope: &str, target: u64) -> bool {
    let own = || {
        let of = |checkpoint: &&OrchestrationV2Checkpoint| checkpoint.scope_id.as_str() == scope;
        context.checkpoints.iter().filter(of)
    };
    // Its snapshots are sparse: the first one at or after the target is the target's own, or was
    // taken before the first later run that changed the repository.
    let first = own()
        .filter(|one| one.status == CheckpointStatus::Ready && one.ordinal_within_scope >= target)
        .min_by_key(|one| one.ordinal_within_scope);
    first.is_some_and(|first| {
        let lost = |one: &OrchestrationV2Checkpoint| {
            let missing = matches!(
                one.status,
                CheckpointStatus::Error | CheckpointStatus::Missing
            );
            let between = target + 1..first.ordinal_within_scope;
            missing && one.run_id.is_some() && between.contains(&one.ordinal_within_scope)
        };
        (first.ordinal_within_scope == target || first.run_id.is_none()) && !own().any(lost)
    })
}

/// Which turn count a rewind after each run goes back to, for the runs the
/// active provider thread can rewind to; `None` is the start of the thread.
fn revert_turns(context: &ChatContext) -> HashMap<Option<&str>, u64> {
    let mut available = HashMap::new();
    let Some(thread) = &context.thread else {
        return available;
    };
    let Some(provider) = context
        .provider_threads
        .iter()
        .find(|p| Some(&p.id) == thread.active_provider_thread_id.as_ref())
        .filter(|p| {
            p.provider_session_id.is_some()
                && p.provider_instance_id == thread.model_selection.instance_id
        })
    else {
        return available;
    };
    available.insert(None, 0);
    let captured: HashSet<&str> = context
        .checkpoints
        .iter()
        .filter(|c| c.app_run_ordinal.is_some() && wire(&c.status) != "stale")
        .filter_map(|c| c.run_id.as_ref().map(|id| id.as_str()))
        .collect();
    let mut turns = HashMap::new();
    for turn in &context.provider_turns {
        let Some(attempt) = &turn.run_attempt_id else {
            continue;
        };
        let latest = turns.entry(attempt.as_str()).or_insert(turn);
        if turn.ordinal > latest.ordinal {
            *latest = turn;
        }
    }
    for run in &context.runs {
        let handed_off = provider.first_run_ordinal == Some(run.ordinal + 1)
            && wire(&run.status) == "failed"
            && run.checkpoint_id.is_none()
            && run.provider_thread_id.as_ref().is_some_and(|source| {
                *source != provider.id
                    && context
                        .context_handoffs
                        .iter()
                        .find(|h| {
                            h.to_provider_thread_id == provider.id
                                && h.from_provider_thread_ids.contains(source)
                                && h.covered_run_ordinals.to == run.ordinal
                                && wire(&h.strategy) == "full_thread_summary"
                                && wire(&h.status) == "ready"
                        })
                        .and_then(|h| h.delivery.as_ref())
                        .is_some_and(|delivery| wire(&delivery.status) == "inline")
            });
        if handed_off
            && revert_checkpoint(context, run.ordinal)
                .is_some_and(|c| c.conversation_only.is_some())
        {
            available.insert(Some(run.id.as_str()), run.ordinal);
        }
        let Some(attempt_id) = &run.active_attempt_id else {
            continue;
        };
        if !captured.contains(run.id.as_str()) {
            continue;
        }
        let turn = turns.get(attempt_id.as_str()).copied().or_else(|| {
            let id = context
                .attempts
                .iter()
                .find(|a| a.id == *attempt_id)?
                .provider_turn_id
                .as_ref()?;
            context.provider_turns.iter().find(|t| t.id == *id)
        });
        if turn.is_some_and(|turn| turn.provider_thread_id == provider.id) {
            available.insert(Some(run.id.as_str()), run.ordinal);
        }
    }
    available
}

/// The turn count a rewind to before each user message goes back to.
pub(crate) fn revert_counts<'a>(
    entries: &'a [Entry],
    context: &ChatContext,
    client: &ClientState,
    unsettled: Option<&str>,
) -> HashMap<&'a str, u32> {
    let mut counts = HashMap::new();
    if !client.can_rollback {
        return counts;
    }
    let available = revert_turns(context);
    if available.is_empty() {
        return counts;
    }
    let repositories_free_start = revert_checkpoint(context, 0).is_some()
        && (!context.has_more_history
            || context.thread.as_ref().is_some_and(|thread| {
                entries.iter().any(|entry| {
                wire(&entry.source.visibility) == "synthetic"
                    && matches!(entry.item(), TurnItem::Fork(v) if v.target_thread_id == thread.id)
            })
            }));
    let mut targets: HashMap<&str, Option<u64>> = HashMap::new();
    let mut gap = 0;
    let mut previous: Option<&str> = None;
    for entry in entries {
        if !matches!(entry.kind, Kind::Message(_) | Kind::Work(_))
            || wire(&entry.source.visibility) == "inherited"
        {
            continue;
        }
        if let Some(ordinal) = entry.ordinal()
            && client
                .history_gaps
                .get(gap)
                .is_some_and(|&at| ordinal >= at)
        {
            while client
                .history_gaps
                .get(gap)
                .is_some_and(|&at| ordinal >= at)
            {
                gap += 1;
            }
            previous = None;
            targets.clear();
        }
        let run = match entry.kind {
            Kind::Message(_) => entry.run_id(),
            _ if entry.is_notification() => entry.run_id(),
            _ => None,
        };
        let Some(run) = run else {
            continue;
        };
        let target = *targets.entry(run).or_insert_with(|| {
            let target = match previous {
                None => (gap == 0 && repositories_free_start).then_some(0),
                Some(previous) => available.get(&Some(previous)).copied(),
            };
            previous = Some(run);
            target
        });
        if !matches!(entry.kind, Kind::Message(Role::User)) || Some(run) == unsettled {
            continue;
        }
        let TurnItem::UserMessage(item) = entry.item() else {
            continue;
        };
        if !matches!(
            wire(&item.input_intent).as_str(),
            "turn_start" | "queued_turn"
        ) {
            continue;
        }
        if let Some(target) = target.and_then(|t| u32::try_from(t).ok()) {
            counts.insert(&*entry.id, target);
        }
    }
    counts
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackgroundKind {
    Subagent,
    Command,
    Monitor,
    BackgroundTask,
}

/// Work still going on after the latest run settled.
#[derive(Debug, Clone, PartialEq)]
pub struct BackgroundTask {
    /// The watched pull request on GitHub.
    pub link: Option<String>,
    pub task_id: String,
    pub kind: BackgroundKind,
    pub description: Option<String>,
    pub run_id: Option<String>,
    /// The turn item, when the task id does not name it.
    pub native_item_id: Option<String>,
    pub child_thread_id: Option<String>,
    pub provider_instance_id: Option<String>,
    /// The thread waits for it before it counts as done.
    pub awaited: bool,
    /// Only the user can finish it, such as unlocking a phone.
    pub needs_user: bool,
    /// The turn item it runs as, when the server names it.
    pub item_id: Option<String>,
    pub command: Option<String>,
    /// The chat that started it, when that is another one.
    pub source_thread_id: Option<String>,
}

fn holds_completion(tasks: &[BackgroundTask]) -> bool {
    tasks.iter().any(|task| {
        task.awaited
            || matches!(
                task.kind,
                BackgroundKind::Subagent | BackgroundKind::BackgroundTask
            )
    })
}

fn pull_request_watches(links: &[ThreadPullRequestLink]) -> Vec<BackgroundTask> {
    links
        .iter()
        .filter_map(|link| {
            let watch = link.watch.as_ref()?;
            if wire(&link.source) == "stack-dismissed" {
                return None;
            }
            let watch = serde_json::to_value(watch).ok()?;
            let passive = watch.get("checksPending") == Some(&Value::Bool(false))
                && watch.get("until").and_then(Value::as_str) != Some("merged")
                && link
                    .snapshot
                    .as_ref()
                    .is_none_or(|snapshot| wire(&snapshot.state) != "merged");
            Some(BackgroundTask {
                task_id: format!(
                    "pull-request-watch:{}/{}#{}",
                    link.host.to_lowercase(),
                    link.repository.to_lowercase(),
                    link.number
                ),
                kind: BackgroundKind::Monitor,
                description: Some(format!("Watching pull request #{}", link.number)),
                link: Some(link.url.as_str().to_owned()),
                run_id: None,
                native_item_id: None,
                child_thread_id: None,
                provider_instance_id: None,
                awaited: !passive,
                needs_user: false,
                item_id: None,
                command: None,
                source_thread_id: None,
            })
        })
        .collect()
}

fn text_field(value: &Value, key: &str) -> Option<String> {
    value.get(key).and_then(Value::as_str).map(str::to_owned)
}

fn reported_task(value: &Value) -> Option<BackgroundTask> {
    let task_id = text_field(value, "taskId").filter(|id| !id.is_empty())?;
    let kind = match value.get("kind").and_then(Value::as_str) {
        Some("subagent") => BackgroundKind::Subagent,
        Some("command") => BackgroundKind::Command,
        Some("monitor") => BackgroundKind::Monitor,
        _ => BackgroundKind::BackgroundTask,
    };
    Some(BackgroundTask {
        link: None,
        task_id,
        kind,
        description: text_field(value, "description")
            .map(|d| d.trim().to_owned())
            .filter(|d| !d.is_empty()),
        run_id: text_field(value, "runId"),
        native_item_id: text_field(value, "nativeItemId"),
        child_thread_id: text_field(value, "childThreadId"),
        provider_instance_id: text_field(value, "providerInstanceId"),
        awaited: value.get("awaited") == Some(&Value::Bool(true)),
        needs_user: value.get("needsUserAction") == Some(&Value::Bool(true)),
        item_id: text_field(value, "itemId"),
        command: text_field(value, "command"),
        source_thread_id: text_field(value, "sourceThreadId"),
    })
}

/// The key that makes two subagent tasks one child.
fn child_key(item: &TurnItem) -> Option<String> {
    let TurnItem::Subagent(v) = item else {
        return None;
    };
    v.child_thread_id
        .as_ref()
        .map(|id| id.as_str().to_owned())
        .or_else(|| {
            v.remote_child.as_ref().map(|remote| {
                format!(
                    "{}:{}",
                    remote.environment_id.as_str(),
                    remote.thread_id.as_str()
                )
            })
        })
}

fn pending_item_task(item: &TurnItem) -> Option<BackgroundTask> {
    let head = head(item);
    let (kind, fallback) = match item {
        TurnItem::Subagent(v) => (BackgroundKind::Subagent, Some(v.prompt.as_str())),
        TurnItem::CommandExecution(v) => (BackgroundKind::Command, Some(v.input.as_str())),
        TurnItem::DynamicTool(v) => (BackgroundKind::BackgroundTask, v.tool_name.as_deref()),
        _ => return None,
    };
    let value = serde_json::to_value(item).ok()?;
    let native = value
        .get("nativeItemRef")
        .and_then(|r| r.get("nativeId"))
        .and_then(Value::as_str)
        .filter(|id| !id.is_empty());
    let task_id = match item {
        TurnItem::Subagent(v) if wire(&v.origin) == "app_owned" => {
            v.subagent_id.as_str().to_owned()
        }
        _ => native.unwrap_or(head.id).to_owned(),
    };
    let description = head
        .title
        .map(str::trim)
        .filter(|t| !t.is_empty())
        .or_else(|| fallback.map(str::trim).filter(|t| !t.is_empty()))
        .map(str::to_owned);
    Some(BackgroundTask {
        link: None,
        native_item_id: (task_id != native.unwrap_or(head.id)).then(|| head.id.to_owned()),
        task_id,
        kind: if value.get("monitor") == Some(&Value::Bool(true)) && kind == BackgroundKind::Command
        {
            BackgroundKind::Monitor
        } else {
            kind
        },
        description,
        run_id: head.run_id.map(str::to_owned),
        child_thread_id: match item {
            TurnItem::Subagent(v) => v.child_thread_id.as_ref().map(|id| id.as_str().to_owned()),
            _ => None,
        },
        provider_instance_id: None,
        awaited: false,
        needs_user: false,
        item_id: Some(head.id.to_owned()),
        command: None,
        source_thread_id: None,
    })
}

/// Whether a background task runs as this item. The agent's own id names it when the server does
/// not name the item.
pub(crate) fn runs_as(task: &BackgroundTask, item: &TurnItem) -> bool {
    let head = head(item);
    if let Some(id) = &task.item_id {
        return head.id == id;
    }
    let key = task.native_item_id.as_deref().unwrap_or(&task.task_id);
    head.id == key
        || each!(item, v => v.native_item_ref.as_ref())
            .is_some_and(|native| native.native_id.as_deref() == Some(key))
        || matches!(item, TurnItem::Subagent(v)
            if task.kind == BackgroundKind::Subagent && v.subagent_id.as_str() == task.task_id)
}

fn background_of(
    context: &ChatContext,
    items: &[Source],
    latest: Option<&OrchestrationV2Run>,
) -> Vec<BackgroundTask> {
    let active = context.runs.iter().any(|run| {
        matches!(
            wire(&run.status).as_str(),
            "preparing" | "starting" | "running"
        )
    });
    if active {
        return Vec::new();
    }
    let watches = context
        .thread
        .as_ref()
        .and_then(|thread| thread.pull_requests.as_deref())
        .map(pull_request_watches)
        .unwrap_or_default();
    let status = latest.map(|run| wire(&run.status));
    match status.as_deref() {
        None | Some("rolled_back") => return watches,
        Some("cancelled" | "completed" | "failed" | "interrupted" | "waiting") => {}
        Some(_) => return Vec::new(),
    }
    let mut tasks: Vec<BackgroundTask> = Vec::new();
    let mut by_id: HashMap<String, usize> = HashMap::new();
    let current = context
        .thread
        .as_ref()
        .and_then(|thread| thread.active_provider_thread_id.as_ref());
    for provider in &context.provider_threads {
        if current.is_some_and(|id| *id != provider.id) {
            continue;
        }
        for reported in &provider.pending_background_tasks {
            let Some(mut task) = serde_json::to_value(reported)
                .ok()
                .as_ref()
                .and_then(reported_task)
            else {
                continue;
            };
            if task.kind == BackgroundKind::Subagent {
                task.provider_instance_id = Some(provider.provider_instance_id.as_str().to_owned());
            }
            match by_id.get(&task.task_id) {
                Some(&at) => {
                    let existing = &mut tasks[at];
                    if existing.kind == BackgroundKind::Subagent
                        && task.kind == BackgroundKind::Subagent
                        && existing.child_thread_id.is_none()
                    {
                        existing.child_thread_id = task.child_thread_id;
                    }
                }
                None => {
                    by_id.insert(task.task_id.clone(), tasks.len());
                    tasks.push(task);
                }
            }
        }
    }
    let rolled_back: HashSet<&str> = context
        .runs
        .iter()
        .filter(|run| wire(&run.status) == "rolled_back")
        .map(|run| run.id.as_str())
        .collect();
    // Remote children have no thread id of their own to dedupe by.
    let mut remote_keys: HashMap<String, String> = HashMap::new();
    for source in items {
        let item = &source.item;
        let head = head(item);
        let persistent = matches!(item, TurnItem::DynamicTool(v)
            if v.input.get("persistent") == Some(&Value::Bool(true)));
        if !is_active(head.status)
            || persistent
            || head.run_id.is_some_and(|run| rolled_back.contains(run))
        {
            continue;
        }
        let Some(task) = pending_item_task(item) else {
            continue;
        };
        let child = child_key(item);
        let own_thread = task.child_thread_id.is_some();
        match by_id.get(&task.task_id) {
            Some(&at) => {
                let existing = &mut tasks[at];
                if existing.kind == BackgroundKind::Subagent
                    && matches!(item, TurnItem::Subagent(_))
                    && existing.child_thread_id.is_none()
                    && !remote_keys.contains_key(&task.task_id)
                {
                    if own_thread {
                        existing.child_thread_id = task.child_thread_id;
                    } else if let Some(child) = child {
                        remote_keys.insert(task.task_id, child);
                    }
                }
            }
            None => {
                if let Some(child) = child.filter(|_| !own_thread) {
                    remote_keys.insert(task.task_id.clone(), child);
                }
                by_id.insert(task.task_id.clone(), tasks.len());
                tasks.push(task);
            }
        }
    }
    for watch in watches {
        match by_id.get(&watch.task_id) {
            Some(&at) => tasks[at] = watch,
            None => {
                by_id.insert(watch.task_id.clone(), tasks.len());
                tasks.push(watch);
            }
        }
    }
    let mut children = HashSet::new();
    tasks.retain(|task| {
        if task.kind != BackgroundKind::Subagent {
            return true;
        }
        task.child_thread_id
            .as_ref()
            .or_else(|| remote_keys.get(&task.task_id))
            .is_none_or(|child| children.insert(child.clone()))
    });
    tasks
}

pub(crate) fn background_work(context: &ChatContext, items: &[Source]) -> Vec<BackgroundTask> {
    let latest = usage_limited(context, items).or_else(|| latest_unheld(&context.runs));
    background_of(context, items, latest)
}

/// The agent's current task list.
#[derive(Debug, Clone, PartialEq)]
pub struct TaskList {
    pub plan_id: String,
    pub run_id: Option<String>,
    pub steps: Vec<OrchestrationV2PlanStep>,
    pub explanation: Option<String>,
}

pub(crate) fn latest_task_list(context: &ChatContext) -> Option<TaskList> {
    let ordinals: HashMap<&str, u64> = context
        .runs
        .iter()
        .map(|run| (run.id.as_str(), run.ordinal))
        .collect();
    let ordinal = |run: Option<&str>| run.and_then(|run| ordinals.get(run).copied());
    let mut latest = None;
    for plan in &context.plans {
        let OrchestrationV2PlanArtifact::TodoList(plan) = plan else {
            continue;
        };
        if wire(&plan.status) == "superseded" {
            continue;
        }
        let run = plan.run_id.as_ref().map(|id| id.as_str());
        if latest.is_none_or(|(at, _)| ordinal(run) >= at) {
            latest = Some((ordinal(run), plan));
        }
    }
    let (_, plan) = latest?;
    if plan.steps.is_empty() {
        return None;
    }
    let live = |run: &OrchestrationV2Run| is_activity(run) || wire(&run.status) == "queued";
    let reporter = plan.reported_by_run_id.as_ref().or(plan.run_id.as_ref());
    let reporter = context.runs.iter().find(|run| Some(&run.id) == reporter);
    let as_reported = reporter.is_none_or(live)
        || plan.reported_by_run_id.is_none() && context.runs.iter().any(live);
    let mut steps = plan.steps.clone();
    if !as_reported {
        for step in &mut steps {
            if wire(&step.status) == "running"
                && let Ok(pending) = serde_json::from_value(Value::from("pending"))
            {
                step.status = pending;
            }
        }
    }
    Some(TaskList {
        plan_id: plan.id.as_str().to_owned(),
        run_id: plan.run_id.as_ref().map(|id| id.as_str().to_owned()),
        steps,
        explanation: plan.explanation.clone(),
    })
}

/// Another repository's changes in the same turn.
#[derive(Debug, Clone, PartialEq)]
pub struct RepositoryChanges {
    pub scope_id: String,
    pub name: String,
    pub repository_path: String,
    pub cwd: String,
    /// Where the repository is from the thread's folder.
    pub relative_path: Option<String>,
    pub files: Vec<OrchestrationV2CheckpointFileSummary>,
    pub files_total: Option<OrchestrationV2CheckpointFileTotals>,
    pub baseline_missing: bool,
}

/// The files one turn changed.
#[derive(Debug, Clone, PartialEq)]
pub struct TurnDiff {
    pub checkpoint_id: String,
    pub scope_id: String,
    pub run_id: String,
    pub turn_count: u64,
    pub checkpoint_ref: String,
    pub status: String,
    pub files: Vec<OrchestrationV2CheckpointFileSummary>,
    pub files_total: Option<OrchestrationV2CheckpointFileTotals>,
    pub repositories: Vec<RepositoryChanges>,
    pub assistant_message_id: Option<String>,
    pub completed_at: i64,
}

fn path_segments(path: &str) -> Option<(String, Vec<String>)> {
    let split = |path: &str| -> Vec<String> {
        path.split('/')
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .collect()
    };
    if path.starts_with('/') {
        return Some(("/".to_owned(), split(path)));
    }
    let mut segments = split(&path.replace('\\', "/"));
    if path.starts_with('\\') {
        return Some(("\\".to_owned(), segments));
    }
    let drive = segments.first()?;
    let bytes = drive.as_bytes();
    if !(bytes.len() == 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':') {
        return None;
    }
    let root = segments.remove(0).to_lowercase();
    Some((root, segments))
}

fn relative_folder_path(from: &str, to: &str) -> Option<String> {
    let (from_root, from) = path_segments(from)?;
    let (to_root, to) = path_segments(to)?;
    if from_root != to_root {
        return None;
    }
    let shared = from
        .iter()
        .zip(&to)
        .take_while(|(a, b)| {
            if from_root == "/" {
                a == b
            } else {
                a.to_lowercase() == b.to_lowercase()
            }
        })
        .count();
    let parts: Vec<&str> = from[shared..]
        .iter()
        .map(|_| "..")
        .chain(to[shared..].iter().map(String::as_str))
        .collect();
    Some(parts.join("/"))
}

fn repository_changes(context: &ChatContext) -> HashMap<&str, Vec<RepositoryChanges>> {
    let mut by_run: HashMap<&str, Vec<RepositoryChanges>> = HashMap::new();
    let scopes: HashMap<&str, &OrchestrationV2CheckpointScope> = context
        .checkpoint_scopes
        .iter()
        .map(|scope| (scope.id.as_str(), scope))
        .collect();
    let without_baseline: HashSet<(&str, u64)> = context
        .checkpoints
        .iter()
        .filter(|c| wire(&c.status) == "missing")
        .map(|c| (c.scope_id.as_str(), c.ordinal_within_scope + 1))
        .collect();
    for checkpoint in &context.checkpoints {
        let Some(run) = &checkpoint.run_id else {
            continue;
        };
        let Some(scope) = scopes.get(checkpoint.scope_id.as_str()) else {
            continue;
        };
        let Some(repository) = &scope.repository_path else {
            continue;
        };
        if wire(&checkpoint.status) != "ready" {
            continue;
        }
        let baseline_missing = checkpoint.files.is_empty()
            && without_baseline.contains(&(
                checkpoint.scope_id.as_str(),
                checkpoint.ordinal_within_scope,
            ));
        if checkpoint.files.is_empty() && !baseline_missing {
            continue;
        }
        let parent = scope
            .parent_scope_id
            .as_ref()
            .and_then(|id| scopes.get(id.as_str()));
        let basename = scope
            .cwd
            .rsplit(['/', '\\'])
            .find(|part| !part.is_empty())
            .unwrap_or_default();
        by_run
            .entry(run.as_str())
            .or_default()
            .push(RepositoryChanges {
                scope_id: scope.id.as_str().to_owned(),
                name: scope.label.clone().unwrap_or_else(|| basename.to_owned()),
                repository_path: repository.clone(),
                cwd: scope.cwd.clone(),
                relative_path: parent.and_then(|p| relative_folder_path(&p.cwd, &scope.cwd)),
                files: checkpoint.files.clone(),
                files_total: checkpoint.files_total.clone(),
                baseline_missing,
            });
    }
    for repositories in by_run.values_mut() {
        repositories.sort_by(|a, b| {
            (a.name.to_lowercase(), &a.repository_path)
                .cmp(&(b.name.to_lowercase(), &b.repository_path))
        });
    }
    by_run
}

pub(crate) fn turn_diffs(context: &ChatContext, items: &[Source]) -> Vec<TurnDiff> {
    let mut answers: HashMap<&str, &str> = HashMap::new();
    for source in items {
        if let TurnItem::AssistantMessage(v) = &source.item
            && let Some(run) = &v.run_id
        {
            answers.insert(run.as_str(), v.message_id.as_str());
        }
    }
    let repositories = repository_changes(context);
    context
        .checkpoints
        .iter()
        .filter_map(|checkpoint| {
            let turn_count = checkpoint.app_run_ordinal?;
            let run = checkpoint.run_id.as_ref()?.as_str();
            let status = wire(&checkpoint.status);
            (status != "stale").then(|| TurnDiff {
                checkpoint_id: checkpoint.id.as_str().to_owned(),
                scope_id: checkpoint.scope_id.as_str().to_owned(),
                run_id: run.to_owned(),
                turn_count,
                checkpoint_ref: checkpoint.r#ref.as_str().to_owned(),
                status: status.into(),
                files: checkpoint.files.clone(),
                files_total: checkpoint.files_total.clone(),
                repositories: repositories.get(run).cloned().unwrap_or_default(),
                assistant_message_id: answers.get(run).map(|id| (*id).to_owned()),
                completed_at: checkpoint.captured_at.epoch_millis(),
            })
        })
        .collect()
}
