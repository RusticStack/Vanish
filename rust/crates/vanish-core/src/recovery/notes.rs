//! What a restart, a provider exit or a Stop left behind, and the notes that tell the agent about
//! it (`RestartBackgroundNote.ts`). The pure parts the dispatch decisions need are in
//! [`crate::decide::restart_note`]. Package D.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use vanish_contracts::{
    DateTimeUtc, MessageId, NodeId, OrchestrationV2ConversationMessage,
    OrchestrationV2DelegatedCompletionCohortDisposition as Disposition,
    OrchestrationV2DelegatedCompletionTaskDeliveryState as DeliveryState,
    OrchestrationV2PendingBackgroundTask as PendingTask, OrchestrationV2ProviderFailureClass,
    OrchestrationV2ProviderThread, OrchestrationV2ProviderTurn,
    OrchestrationV2ProviderTurnStatus as TurnStatus,
    OrchestrationV2RestartCancelledBackgroundWork as Work,
    OrchestrationV2RestartCancelledBackgroundWorkKind as WorkKind, OrchestrationV2Run,
    OrchestrationV2RunAttempt, OrchestrationV2RunStatus as RunStatus, OrchestrationV2Subagent,
    OrchestrationV2SubagentOrigin, OrchestrationV2TurnItem, OrchestrationV2TurnItemStatus,
    OrchestrationV2TurnItemSubagent, ProviderThreadId, RunId, ThreadPullRequestLink,
    ThreadPullRequestLinkSource,
};

use crate::decide::background::{holds_completion_tasks, subagent_holds_completion};
use crate::decide::restart_note::{continuation_failed_before_prompt, is_awaited, is_note_source};
use crate::decide::text::grapheme_prefix;
use crate::decide::thread_state;

const MAX_LABEL_LENGTH: usize = 160;
const MAX_NOTE_ENTRIES: usize = 10;
const CONTINUATION_START_RETRY_DELAYS_MS: [u64; 2] = [60_000, 180_000];
const DELEGATED_DELIVERY_START_RETRY_DELAYS_MS: [u64; 2] = [5_000, 30_000];

/// Why background work stopped.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum LossCause {
    #[default]
    ServerRestart,
    /// The provider's process exited under a live server.
    ProviderExit,
}

/// Whether `run` ran after `other`, or neither after the other.
fn ran_after(run: &OrchestrationV2Run, other: &OrchestrationV2Run) -> bool {
    thread_state::run_ran_after(run, other)
}

/// White space collapsed, cut to `max_length` code units with an ellipsis; nothing when empty.
fn compact_label(value: &str, max_length: usize) -> Option<String> {
    let text = crate::decide::text::collapse_whitespace(value);
    if text.is_empty() {
        return None;
    }
    if crate::decide::text::utf16_len(&text) <= max_length {
        return Some(text);
    }
    Some(format!(
        "{}…",
        grapheme_prefix(&text, max_length.saturating_sub(1))
    ))
}

/// A bounded label that keeps its id suffix whole whenever it fits.
fn label_with_id(name: &str, fallback: &str, suffix: &str) -> String {
    let budget = MAX_LABEL_LENGTH.saturating_sub(crate::decide::text::utf16_len(suffix));
    if budget < 2 {
        return compact_label(&format!("{fallback}{suffix}"), MAX_LABEL_LENGTH)
            .unwrap_or_else(|| fallback.to_owned());
    }
    let name = compact_label(name, budget)
        .or_else(|| compact_label(fallback, budget))
        .unwrap_or_default();
    format!("{name}{suffix}")
}

/// The title when it says something, else `other`.
fn title_or<'a>(title: Option<&'a str>, other: &'a str) -> &'a str {
    title
        .filter(|title| !crate::decide::text::collapse_whitespace(title).is_empty())
        .unwrap_or(other)
}

fn work(kind: WorkKind, label: String, id: String, awaited: bool, run_id: Option<RunId>) -> Work {
    Work {
        kind,
        label,
        id: Some(id),
        awaited: awaited.then(Default::default),
        run_id,
    }
}

fn subagent_work(item: &OrchestrationV2TurnItemSubagent, resume_id: Option<&str>) -> Work {
    let native = item.origin == OrchestrationV2SubagentOrigin::ProviderNative;
    let reference = item.native_item_ref.as_ref();
    let native_id = native
        .then(|| resume_id.or_else(|| reference.and_then(|r| r.native_id.as_deref())))
        .flatten();
    let claude = reference.is_some_and(|r| r.driver.as_str() == "claudeAgent");
    let suffix = match native_id {
        None => String::new(),
        Some(id) if claude => format!(" (id {id}; resume it with SendMessage to '{id}')"),
        Some(id) => format!(" (id {id})"),
    };
    let label = label_with_id(
        title_or(item.title.as_deref(), &item.prompt),
        "subagent",
        &suffix,
    );
    // Resuming a native child can give it a new turn item on each restart.
    let id = match resume_id {
        Some(resume_id) if native => format!("resume:{}:{resume_id}", item.driver.as_str()),
        _ => item.id.as_str().to_owned(),
    };
    work(WorkKind::Subagent, label, id, false, item.run_id.clone())
}

/// The work a turn item stands for, when cancelling it loses any. `resume_id` overrides the item
/// id for a native resume, such as Codex's child provider thread id.
pub(crate) fn cancelled_turn_item_work(
    item: &OrchestrationV2TurnItem,
    resume_id: Option<&str>,
) -> Option<Work> {
    match item {
        OrchestrationV2TurnItem::Subagent(item) => Some(subagent_work(item, resume_id)),
        OrchestrationV2TurnItem::CommandExecution(item) => Some(work(
            if item.monitor == Some(true) {
                WorkKind::Monitor
            } else {
                WorkKind::Shell
            },
            compact_label(&item.input, MAX_LABEL_LENGTH)
                .or_else(|| compact_label(item.title.as_deref()?, MAX_LABEL_LENGTH))
                .unwrap_or_else(|| "background command".to_owned()),
            item.id.as_str().to_owned(),
            item.completion_wake.is_some(),
            item.run_id.clone(),
        )),
        OrchestrationV2TurnItem::DynamicTool(item) => {
            let persistent = item
                .input
                .get("persistent")
                .and_then(serde_json::Value::as_bool);
            Some(work(
                if persistent == Some(true) {
                    WorkKind::Monitor
                } else {
                    WorkKind::Task
                },
                item.title
                    .as_deref()
                    .and_then(|title| compact_label(title, MAX_LABEL_LENGTH))
                    .or_else(|| compact_label(item.tool_name.as_deref()?, MAX_LABEL_LENGTH))
                    .unwrap_or_else(|| "background tool".to_owned()),
                item.id.as_str().to_owned(),
                false,
                item.run_id.clone(),
            ))
        }
        _ => None,
    }
}

/// The provider thread that awaits an item. A native subagent can run on a child thread while its
/// launching turn awaits it.
pub(crate) fn awaiting_provider_thread_id<'a>(
    item: &'a OrchestrationV2TurnItem,
    runs: &'a [OrchestrationV2Run],
) -> Option<&'a ProviderThreadId> {
    use crate::decide::items::TurnItemExt as _;
    let of_run = runs
        .iter()
        .find(|run| Some(&run.id) == item.item_run_id())
        .and_then(|run| run.provider_thread_id.as_ref());
    let own = item.item_provider_thread_id();
    match item {
        OrchestrationV2TurnItem::Subagent(subagent)
            if subagent.origin == OrchestrationV2SubagentOrigin::ProviderNative =>
        {
            of_run.or(own)
        }
        _ => own.or(of_run),
    }
}

macro_rules! task_fields {
    ($task:ident, $field:ident) => {
        match $task {
            PendingTask::Subagent(task) => &task.$field,
            PendingTask::Command(task) => &task.$field,
            PendingTask::Monitor(task) => &task.$field,
            PendingTask::BackgroundTask(task) => &task.$field,
        }
    };
}

/// The work a task of a provider thread's background list stands for.
pub(crate) fn cancelled_roster_task_work(task: &PendingTask) -> Work {
    let kind = match task {
        PendingTask::Subagent(_) => WorkKind::Subagent,
        PendingTask::Command(_) => WorkKind::Shell,
        PendingTask::Monitor(_) => WorkKind::Monitor,
        PendingTask::BackgroundTask(_) => WorkKind::Task,
    };
    let task_id: &String = task_fields!(task, task_id);
    let description: &Option<String> = task_fields!(task, description);
    let run_id: &Option<RunId> = task_fields!(task, run_id);
    if let Some(parent) = task_fields!(task, parent_task_id) {
        return work(
            WorkKind::Subagent,
            label_with_id(
                description.as_deref().unwrap_or_default(),
                "background task",
                &format!(" (subagent {parent})"),
            ),
            parent.clone(),
            false,
            run_id.clone(),
        );
    }
    let label = match description
        .as_deref()
        .and_then(|description| compact_label(description, MAX_LABEL_LENGTH))
    {
        Some(description) => format!("{description} (id {task_id})"),
        None => task_id.clone(),
    };
    work(
        kind,
        compact_label(&label, MAX_LABEL_LENGTH).unwrap_or_else(|| "background task".to_owned()),
        task_id.clone(),
        task_fields!(task, awaited).is_some(),
        run_id.clone(),
    )
}

/// Keeps the first entry of each piece of work.
pub(crate) fn merge_restart_cancelled_background_work<'a>(
    groups: impl IntoIterator<Item = &'a [Work]>,
) -> Vec<Work> {
    let identity = |entry: &Work| match &entry.id {
        None => format!("label:{}:{}", entry.kind.as_str(), entry.label),
        Some(id) if entry.kind != WorkKind::Subagent => format!("work:{id}"),
        // Older Codex records stored the turn item for "<call id>:<child thread id>".
        Some(id) => format!("subagent:{}", codex_child(id).unwrap_or_else(|| id.clone())),
    };
    let mut seen = BTreeSet::new();
    let mut merged = Vec::new();
    for group in groups {
        for entry in group {
            if seen.insert(identity(entry)) {
                merged.push(entry.clone());
            }
        }
    }
    merged
}

/// `turn-item:provider:codex:native-item:<call>%3A<child>` as `resume:codex:<child>`.
fn codex_child(id: &str) -> Option<String> {
    let rest = id.strip_prefix("turn-item:provider:codex:native-item:")?;
    let (call, child) = rest.split_once("%3A")?;
    let word = !child.is_empty()
        && child
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
    (!call.is_empty() && !call.contains(':') && word).then(|| format!("resume:codex:{child}"))
}

fn omitted(lines: &mut Vec<String>, total: usize) {
    if total > MAX_NOTE_ENTRIES {
        lines.push(format!("- and {} more", total - MAX_NOTE_ENTRIES));
    }
}

/// Bounds entries and labels to protect the context budget.
pub(crate) fn restart_cancelled_background_work_note(work: &[Work], cause: LossCause) -> String {
    let cause = match cause {
        LossCause::ProviderExit => "the agent runtime process exited",
        LossCause::ServerRestart => "the Vanish server restarted",
    };
    let mut lines = vec![format!(
        "Note: {cause}, and this background work was cancelled before it finished. It will not report back on its own, so resume or restart what you still need and wait for its result:"
    )];
    lines.extend(
        work.iter()
            .take(MAX_NOTE_ENTRIES)
            .map(|entry| format!("- {}: {}", entry.kind.as_str(), entry.label)),
    );
    omitted(&mut lines, work.len());
    lines.join("\n")
}

/// The thread's records the pending notes are derived from.
#[derive(Debug, Clone, Copy)]
pub(crate) struct History<'a> {
    pub runs: &'a [OrchestrationV2Run],
    pub provider_turns: &'a [OrchestrationV2ProviderTurn],
    pub attempts: &'a [OrchestrationV2RunAttempt],
    /// User messages that are compaction commands: their turns tell the agent nothing.
    pub compaction_message_ids: &'a BTreeSet<MessageId>,
}

fn completed_attempts(history: &History<'_>) -> BTreeSet<String> {
    history
        .provider_turns
        .iter()
        .filter(|turn| turn.status == TurnStatus::Completed)
        .filter_map(|turn| turn.run_attempt_id.as_ref())
        .map(|id| id.as_str().to_owned())
        .collect()
}

/// When the latest turn that completed on the provider thread was asked for.
fn last_completed_turn_request(
    history: &History<'_>,
    provider_thread_id: Option<&ProviderThreadId>,
) -> Option<DateTimeUtc> {
    let attempts = completed_attempts(history);
    let runs: BTreeSet<&RunId> = history
        .attempts
        .iter()
        .filter(|attempt| attempts.contains(attempt.id.as_str()))
        .map(|attempt| &attempt.run_id)
        .collect();
    history
        .runs
        .iter()
        .filter(|run| {
            run.provider_thread_id.as_ref() == provider_thread_id
                && run.status != RunStatus::RolledBack
                && !history
                    .compaction_message_ids
                    .contains(&run.user_message_id)
                && runs.contains(&run.id)
        })
        .map(|run| run.requested_at)
        .max()
}

/// The run's delegated tasks may include ones a Stop interrupted.
fn cohort_was_stopped(run: &OrchestrationV2Run) -> bool {
    run.delegated_completion.as_ref().is_some_and(|cohort| {
        cohort.disposition == Disposition::Stopped || cohort.reopened_after_stop.is_some()
    })
}

/// Runs on this provider thread whose Stop may have interrupted delegated tasks; a rewind erases
/// them.
pub(crate) fn stopped_run_ids_on_provider_thread<'a>(
    runs: &'a [OrchestrationV2Run],
    provider_thread_id: Option<&ProviderThreadId>,
) -> Vec<&'a RunId> {
    runs.iter()
        .filter(|run| {
            run.provider_thread_id.as_ref() == provider_thread_id
                && run.status != RunStatus::RolledBack
                && cohort_was_stopped(run)
        })
        .map(|run| &run.id)
        .collect()
}

/// Delegated tasks a Stop on this provider thread interrupted, until a turn requested after they
/// ended completes.
pub(crate) fn pending_stopped_delegated_tasks<'a>(
    history: &History<'_>,
    provider_thread_id: Option<&ProviderThreadId>,
    subagents: &'a [OrchestrationV2Subagent],
) -> Vec<&'a OrchestrationV2Subagent> {
    let stopped: BTreeSet<&RunId> =
        stopped_run_ids_on_provider_thread(history.runs, provider_thread_id)
            .into_iter()
            .collect();
    if stopped.is_empty() {
        return Vec::new();
    }
    let told = last_completed_turn_request(history, provider_thread_id);
    subagents
        .iter()
        .filter(|task| {
            task.origin == OrchestrationV2SubagentOrigin::AppOwned
                && task.run_id.as_ref().is_some_and(|id| stopped.contains(id))
                && task.status == OrchestrationV2TurnItemStatus::Interrupted
                && task.cancelled_run_id.is_none()
                && task
                    .completion_delivery
                    .as_ref()
                    .is_some_and(|delivery| delivery.state == DeliveryState::Disposed)
                && task
                    .completed_at
                    .is_some_and(|completed| told.is_none_or(|told| told <= completed))
        })
        .collect()
}

pub(crate) fn stopped_delegated_tasks_note(tasks: &[&OrchestrationV2Subagent]) -> String {
    let mut lines = vec![
        "Note: Stop on this thread also stopped these delegated tasks before they finished. They will not report back on their own, so check them with task_status and start again what you still need:".to_owned(),
    ];
    lines.extend(tasks.iter().take(MAX_NOTE_ENTRIES).map(|task| {
        format!(
            "- {}",
            label_with_id(
                title_or(task.title.as_deref(), &task.prompt),
                "delegated task",
                &format!(" (task {})", task.id.as_str()),
            )
        )
    }));
    omitted(&mut lines, tasks.len());
    lines.join("\n")
}

/// Pull request watches a Stop on this provider thread ended, until a turn requested after it
/// completes.
pub(crate) fn pending_stopped_pull_request_watches<'a>(
    history: &History<'_>,
    provider_thread_id: Option<&ProviderThreadId>,
    pull_requests: &'a [ThreadPullRequestLink],
) -> Vec<&'a ThreadPullRequestLink> {
    let ended = |link: &ThreadPullRequestLink| {
        let snapshot_ended = link
            .snapshot
            .as_ref()
            .is_some_and(|snapshot| matches!(snapshot.state.as_str(), "merged" | "closed"));
        link.watch.is_none()
            && link.source != ThreadPullRequestLinkSource::StackDismissed
            && !snapshot_ended
    };
    let candidates: Vec<(&ThreadPullRequestLink, &str)> = pull_requests
        .iter()
        .filter(|link| ended(link))
        .filter_map(|link| {
            let stopped = link.ended_watch.as_ref()?.stopped_at.as_deref()?;
            Some((link, stopped))
        })
        .collect();
    if candidates.is_empty() {
        return Vec::new();
    }
    let Some(earliest) = history
        .runs
        .iter()
        .filter(|run| {
            run.provider_thread_id.as_ref() == provider_thread_id
                && run.status != RunStatus::RolledBack
        })
        .map(|run| run.requested_at)
        .min()
    else {
        return Vec::new();
    };
    let told = last_completed_turn_request(history, provider_thread_id);
    candidates
        .into_iter()
        .filter(|(_, stopped)| {
            DateTimeUtc::parse(stopped)
                .is_some_and(|at| earliest <= at && told.is_none_or(|told| told <= at))
        })
        .map(|(link, _)| link)
        .collect()
}

pub(crate) fn stopped_pull_request_watches_note(links: &[&ThreadPullRequestLink]) -> String {
    let mut lines = vec![
        "Note: Stop on this thread also stopped watching these pull requests. Vanish will not wake you on their changes unless you call watch_pull_request again:".to_owned(),
    ];
    lines.extend(
        links
            .iter()
            .take(MAX_NOTE_ENTRIES)
            .map(|link| format!("- #{} ({})", link.number, link.url)),
    );
    omitted(&mut lines, links.len());
    lines.join("\n")
}

/// Whether the run before this one on its provider thread failed and the app interrupted its
/// turn. Claude records that interrupt as the user rejecting the running tool.
pub(crate) fn previous_turn_interrupted_on_failure(
    run: &OrchestrationV2Run,
    runs: &[OrchestrationV2Run],
    provider_turns: &[OrchestrationV2ProviderTurn],
) -> bool {
    let others: Vec<&OrchestrationV2Run> = runs.iter().filter(|other| other.id != run.id).collect();
    latest_started(&others, run.provider_thread_id.as_ref()).is_some_and(|previous| {
        previous.status == RunStatus::Failed
            && thread_state::latest_provider_turn_for_attempt(
                provider_turns,
                previous.active_attempt_id.as_ref(),
            )
            .is_some_and(|turn| turn.status == TurnStatus::Interrupted)
    })
}

/// Told to a turn after [`previous_turn_interrupted_on_failure`].
pub(crate) const SERVER_FAILURE_INTERRUPT_NOTE: &str = "Note: Vanish stopped your previous turn because of a server error, not because of the user. A tool call reported as rejected or interrupted by the user in that turn was cut short by that error; no person asked you to stop.";

/// Unstarted runs have no lost work to continue, except prepared continuations.
pub(crate) fn never_started(run: &OrchestrationV2Run) -> bool {
    run.started_at.is_none() && run.restart_continuation_of_run_id.is_none()
}

/// Restart-cancelled unstarted runs supersede nothing.
pub(crate) fn cancelled_before_start(run: &OrchestrationV2Run) -> bool {
    run.status == RunStatus::Cancelled && never_started(run)
}

/// The status a run that lost awaited work counts as.
#[must_use]
pub fn run_outcome(run: &OrchestrationV2Run) -> RunStatus {
    let lost = run
        .restart_cancelled_background_work
        .iter()
        .flatten()
        .any(is_awaited);
    if matches!(run.status, RunStatus::Completed | RunStatus::Cancelled) && lost {
        RunStatus::Interrupted
    } else {
        run.status
    }
}

fn latest_started<'a>(
    runs: &[&'a OrchestrationV2Run],
    provider_thread_id: Option<&ProviderThreadId>,
) -> Option<&'a OrchestrationV2Run> {
    let mut latest: Option<&OrchestrationV2Run> = None;
    for run in runs.iter().copied() {
        if run.provider_thread_id.as_ref() == provider_thread_id
            && !matches!(run.status, RunStatus::Queued | RunStatus::RolledBack)
            && !never_started(run)
            && latest.is_none_or(|latest| ran_after(run, latest))
        {
            latest = Some(run);
        }
    }
    latest
}

/// The run whose continuation carries a provider thread's lost background work.
pub(crate) fn latest_started_run<'a>(
    runs: &'a [OrchestrationV2Run],
    provider_thread_id: Option<&ProviderThreadId>,
) -> Option<&'a OrchestrationV2Run> {
    latest_started(&runs.iter().collect::<Vec<_>>(), provider_thread_id)
}

/// A follow-up task's runs: those tagged with it, and the untagged wakes for subagents they
/// started.
pub(crate) fn delegated_task_runs<'a>(
    runs: &'a [OrchestrationV2Run],
    messages: &[OrchestrationV2ConversationMessage],
    task_id: &NodeId,
) -> Vec<&'a OrchestrationV2Run> {
    let mut owned: BTreeSet<&RunId> = runs
        .iter()
        .filter(|run| run.delegated_task_id.as_ref() == Some(task_id))
        .map(|run| &run.id)
        .collect();
    let untagged: BTreeSet<&RunId> = runs
        .iter()
        .filter(|run| run.delegated_task_id.is_none())
        .map(|run| &run.id)
        .collect();
    let mut grew = !owned.is_empty();
    while grew {
        grew = false;
        for message in messages {
            let (Some(run_id), Some(completion)) = (&message.run_id, &message.delegated_completion)
            else {
                continue;
            };
            if let Some(run_id) = untagged.get(run_id)
                && !owned.contains(run_id)
                && owned.contains(&completion.parent_run_id)
            {
                owned.insert(run_id);
                grew = true;
            }
        }
    }
    runs.iter().filter(|run| owned.contains(&run.id)).collect()
}

/// Whether a follow-up task's runs still owe a subagent its result or await background work.
pub(crate) fn delegated_task_awaits_work(
    runs: &[&OrchestrationV2Run],
    subagents: &[OrchestrationV2Subagent],
    provider_threads: &[OrchestrationV2ProviderThread],
) -> bool {
    let ids: BTreeSet<&RunId> = runs.iter().map(|run| &run.id).collect();
    subagents.iter().any(|task| {
        task.run_id.as_ref().is_some_and(|id| ids.contains(id)) && subagent_holds_completion(task)
    }) || provider_threads.iter().any(|thread| {
        holds_completion_tasks(thread.pending_background_tasks.iter().filter(|task| {
            let run_id: &Option<RunId> = task_fields!(task, run_id);
            run_id.as_ref().is_some_and(|id| ids.contains(id))
        }))
    })
}

/// A follow-up task's latest run, passing over queued work it no longer waits on.
pub(crate) fn delegated_task_result_run<'a>(
    runs: &[&'a OrchestrationV2Run],
) -> Option<&'a OrchestrationV2Run> {
    let mut task_runs = runs.to_vec();
    task_runs.sort_by_key(|run| std::cmp::Reverse(run.ordinal));
    let awaited: Vec<&OrchestrationV2Run> = task_runs
        .iter()
        .copied()
        .filter(|run| {
            !cancelled_before_start(run)
                && !(run.status == RunStatus::Queued && run.queue_held == Some(true))
        })
        .collect();
    // Executing work reports the task's state; a reordered queue can finish a newer run first.
    awaited
        .iter()
        .find(|run| thread_state::is_active_run(run))
        .or_else(|| awaited.iter().find(|run| run.status == RunStatus::Queued))
        .or_else(|| awaited.first())
        .or_else(|| task_runs.first())
        .copied()
}

/// When to start a continuation again whose start failed before its prompt; `None` to give up.
/// `items` must hold the run's error rows.
pub(crate) fn continuation_start_retry_delay_ms(
    run: &OrchestrationV2Run,
    runs: &[OrchestrationV2Run],
    provider_turns: &[OrchestrationV2ProviderTurn],
    items: &[OrchestrationV2TurnItem],
) -> Option<u64> {
    if !continuation_failed_before_prompt(run, provider_turns) || fails_again(run, items) {
        return None;
    }
    let mut failed_starts = 0;
    let mut current = Some(run);
    while let Some(run) = current
        && continuation_failed_before_prompt(run, provider_turns)
        && failed_starts <= CONTINUATION_START_RETRY_DELAYS_MS.len()
    {
        failed_starts += 1;
        current = runs
            .iter()
            .find(|candidate| Some(&candidate.id) == run.restart_continuation_of_run_id.as_ref());
    }
    CONTINUATION_START_RETRY_DELAYS_MS
        .get(failed_starts - 1)
        .copied()
}

/// These fail the same way however often they start.
fn fails_again(run: &OrchestrationV2Run, items: &[OrchestrationV2TurnItem]) -> bool {
    use OrchestrationV2ProviderFailureClass as Class;
    thread_state::latest_root_provider_failure(run, items).is_some_and(|failure| {
        matches!(
            failure.class,
            Class::UsageLimit | Class::PermissionError | Class::ValidationError
        )
    })
}

/// The provider never accepted this completion wake's prompt, so retrying repeats nothing.
pub(crate) fn delegated_delivery_failed_before_prompt(
    run: &OrchestrationV2Run,
    provider_turns: &[OrchestrationV2ProviderTurn],
) -> bool {
    let mut own = provider_turns
        .iter()
        .filter(|turn| turn.run_attempt_id == run.active_attempt_id);
    match run.status {
        RunStatus::Failed => !own.any(|turn| turn.prompt_dropped.is_none()),
        RunStatus::Interrupted => own.any(|turn| turn.prompt_dropped.is_some()),
        _ => false,
    }
}

/// The tasks of a wake that failed before its prompt, and how long to wait before retrying them.
pub(crate) fn delegated_delivery_start_retry(
    delivery_run: &OrchestrationV2Run,
    parent_run_id: &RunId,
    delivery_task_ids: &[NodeId],
    runs: &[OrchestrationV2Run],
    messages: &[OrchestrationV2ConversationMessage],
    provider_turns: &[OrchestrationV2ProviderTurn],
    items: &[OrchestrationV2TurnItem],
) -> Option<(BTreeSet<NodeId>, u64)> {
    if !delegated_delivery_failed_before_prompt(delivery_run, provider_turns)
        || fails_again(delivery_run, items)
    {
        return None;
    }
    let tasks_by_message: HashMap<&MessageId, &[NodeId]> = messages
        .iter()
        .filter_map(|message| {
            let completion = message.delegated_completion.as_ref()?;
            (completion.parent_run_id == *parent_run_id)
                .then_some((&message.id, completion.task_ids.as_slice()))
        })
        .collect();
    let mut failed: BTreeMap<&NodeId, usize> = BTreeMap::new();
    for run in runs {
        if run.ordinal > delivery_run.ordinal
            || !delegated_delivery_failed_before_prompt(run, provider_turns)
        {
            continue;
        }
        for task in tasks_by_message
            .get(&run.user_message_id)
            .into_iter()
            .copied()
            .flatten()
        {
            *failed.entry(task).or_default() += 1;
        }
    }
    let mut retry = BTreeSet::new();
    let mut delay = 0;
    for task in delivery_task_ids {
        let starts = failed.get(task).copied().unwrap_or(0);
        if let Some(task_delay) = starts
            .checked_sub(1)
            .and_then(|index| DELEGATED_DELIVERY_START_RETRY_DELAYS_MS.get(index))
        {
            retry.insert(task.clone());
            delay = delay.max(*task_delay);
        }
    }
    (!retry.is_empty()).then_some((retry, delay))
}

/// The end of the continuation chain that starts at `run`.
pub(crate) fn latest_restart_continuation<'a>(
    runs: &'a [OrchestrationV2Run],
    run: &'a OrchestrationV2Run,
) -> &'a OrchestrationV2Run {
    let mut current = run;
    for _ in 0..runs.len() {
        match runs.iter().find(|candidate| {
            candidate.restart_continuation_of_run_id.as_ref() == Some(&current.id)
        }) {
            Some(next) => current = next,
            None => break,
        }
    }
    current
}

/// The lost work a continuation of `source` reports, and whether its turn may have ended.
/// Running does not prove the prompt arrived, so notes are carried until a turn completes.
pub(crate) fn restart_continuation_note(
    source: &OrchestrationV2Run,
    runs: &[OrchestrationV2Run],
    provider_turns: &[OrchestrationV2ProviderTurn],
    attempts: &[OrchestrationV2RunAttempt],
) -> (Vec<Work>, bool) {
    let completed: BTreeSet<&str> = provider_turns
        .iter()
        .filter(|turn| turn.status == TurnStatus::Completed)
        .filter_map(|turn| turn.run_attempt_id.as_ref())
        .map(|id| id.as_str())
        .collect();
    let completed_runs: BTreeSet<&RunId> = attempts
        .iter()
        .filter(|attempt| completed.contains(attempt.id.as_str()))
        .map(|attempt| &attempt.run_id)
        .collect();
    let mut current = source;
    let mut groups = vec![
        current
            .restart_cancelled_background_work
            .as_deref()
            .unwrap_or_default(),
    ];
    let mut visited = BTreeSet::from([&current.id]);
    while let Some(of) = &current.restart_continuation_of_run_id
        && !completed_runs.contains(&current.id)
        && !current
            .active_attempt_id
            .as_ref()
            .is_some_and(|id| completed.contains(id.as_str()))
    {
        let Some(previous) = runs.iter().find(|run| run.id == *of) else {
            break;
        };
        if !visited.insert(&previous.id) {
            break;
        }
        current = previous;
        groups.push(
            current
                .restart_cancelled_background_work
                .as_deref()
                .unwrap_or_default(),
        );
    }
    groups.reverse();
    (
        merge_restart_cancelled_background_work(groups),
        is_note_source(current, provider_turns),
    )
}

/// Whether `run` is a continuation that carries a note about lost work.
pub(crate) fn is_restart_note_continuation(
    run: &OrchestrationV2Run,
    runs: &[OrchestrationV2Run],
    provider_turns: &[OrchestrationV2ProviderTurn],
    attempts: &[OrchestrationV2RunAttempt],
) -> bool {
    run.restart_continuation_of_run_id
        .as_ref()
        .and_then(|id| runs.iter().find(|source| source.id == *id))
        .is_some_and(|source| {
            !restart_continuation_note(source, runs, provider_turns, attempts)
                .0
                .is_empty()
        })
}

/// Lost work the turn of `run` still has to be told: what a continuation would have carried, when
/// no completed turn on the provider thread has had it since.
pub(crate) fn pending_restart_cancelled_background_work(
    history: &History<'_>,
    run: &OrchestrationV2Run,
) -> Vec<Work> {
    if run.provider_thread_id.is_none() || run.restart_continuation_of_run_id.is_some() {
        return Vec::new();
    }
    let same_thread = || {
        history
            .runs
            .iter()
            .filter(|other| other.provider_thread_id == run.provider_thread_id)
    };
    let sources: Vec<&OrchestrationV2Run> = same_thread()
        .filter(|source| {
            source
                .restart_cancelled_background_work
                .as_ref()
                .is_some_and(|work| !work.is_empty())
                && ran_after(run, source)
        })
        .collect();
    let compaction = |run: &OrchestrationV2Run| {
        history
            .compaction_message_ids
            .contains(&run.user_message_id)
    };
    if sources.is_empty() || compaction(run) {
        return Vec::new();
    }
    let delivered: BTreeSet<&str> = history
        .provider_turns
        .iter()
        .filter(|turn| {
            Some(&turn.provider_thread_id) == run.provider_thread_id.as_ref()
                && turn.status == TurnStatus::Completed
        })
        .filter_map(|turn| turn.run_attempt_id.as_ref())
        .map(|id| id.as_str())
        .collect();
    // Earlier attempts may already have delivered the note; a steer's replacement must not repeat it.
    if history.attempts.iter().any(|attempt| {
        attempt.run_id == run.id
            && Some(&attempt.id) != run.active_attempt_id.as_ref()
            && delivered.contains(attempt.id.as_str())
    }) {
        return Vec::new();
    }
    let delivered_runs: BTreeSet<&RunId> = history
        .attempts
        .iter()
        .filter(|attempt| delivered.contains(attempt.id.as_str()))
        .map(|attempt| &attempt.run_id)
        .collect();
    let mut latest_prompted: Option<&OrchestrationV2Run> = None;
    for candidate in same_thread() {
        let Some(attempt) = &candidate.active_attempt_id else {
            continue;
        };
        if candidate.id != run.id
            && candidate.status != RunStatus::RolledBack
            && (delivered.contains(attempt.as_str()) || delivered_runs.contains(&candidate.id))
            && !compaction(candidate)
            && (candidate.restart_continuation_of_run_id.is_none()
                || is_restart_note_continuation(
                    candidate,
                    history.runs,
                    history.provider_turns,
                    history.attempts,
                ))
            && latest_prompted.is_none_or(|latest| ran_after(candidate, latest))
        {
            latest_prompted = Some(candidate);
        }
    }
    merge_restart_cancelled_background_work(
        sources
            .into_iter()
            .filter(|source| latest_prompted.is_none_or(|latest| !ran_after(latest, source)))
            .map(|source| {
                source
                    .restart_cancelled_background_work
                    .as_deref()
                    .unwrap_or_default()
            }),
    )
}
