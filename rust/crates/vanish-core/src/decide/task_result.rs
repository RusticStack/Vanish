//! What a delegated task's child has to report, and whether it is ready to
//! (`subagentProjection.ts`). Package D.

use std::cmp::Ordering;
use std::collections::BTreeSet;

use vanish_contracts::{
    MessageId, OrchestrationV2Actor, OrchestrationV2ConversationMessage,
    OrchestrationV2NotificationSource, OrchestrationV2ProviderThread, OrchestrationV2ProviderTurn,
    OrchestrationV2Run, OrchestrationV2RunStatus as RunStatus, OrchestrationV2Subagent,
    OrchestrationV2TurnItem, OrchestrationV2TurnItemStatus as ItemStatus, RunId, TurnItemId,
};

use super::background::{holds_completion_tasks, subagent_holds_completion};
use super::thread_state::{latest_provider_turn_for_attempt, run_ran_after};
use crate::ids;

/// Run signal of the notice that carries a provider's stop reason on a completed run.
pub(crate) const PROVIDER_STOP_REASON_SIGNAL: &str = "provider-stop-reason";

/// Some agents report the model id with its thinking level appended.
const THINKING_LEVEL_SUFFIXES: [&str; 6] = ["minimal", "low", "medium", "high", "xhigh", "max"];

/// The run is over.
#[must_use]
pub fn is_terminal_run(status: RunStatus) -> bool {
    matches!(
        status,
        RunStatus::Completed
            | RunStatus::Failed
            | RunStatus::Cancelled
            | RunStatus::Interrupted
            | RunStatus::RolledBack
    )
}

/// The task status a run of this status ends with, when it ends one.
pub(crate) fn terminal_task_status(status: RunStatus) -> Option<ItemStatus> {
    match status {
        RunStatus::Completed => Some(ItemStatus::Completed),
        RunStatus::Failed => Some(ItemStatus::Failed),
        RunStatus::Cancelled | RunStatus::RolledBack => Some(ItemStatus::Cancelled),
        RunStatus::Interrupted => Some(ItemStatus::Interrupted),
        _ => None,
    }
}

/// Newest first, where neither ran after the other they keep their place.
fn newest_first(left: &OrchestrationV2Run, right: &OrchestrationV2Run) -> Ordering {
    if run_ran_after(left, right) {
        Ordering::Less
    } else if run_ran_after(right, left) {
        Ordering::Greater
    } else {
        Ordering::Equal
    }
}

/// Monitor-update runs that are never a task's work: queued ones, which can wait on a usage
/// limit without a hold, and completed ones, which only acknowledged the update.
pub(crate) fn monitor_update_run_ids<'a, 'r>(
    messages: &[OrchestrationV2ConversationMessage],
    runs: impl IntoIterator<Item = &'r &'a OrchestrationV2Run>,
) -> BTreeSet<&'a RunId>
where
    'a: 'r,
{
    let updates: BTreeSet<&RunId> = messages
        .iter()
        .filter(|message| {
            message.notification.as_ref().is_some_and(|notification| {
                matches!(
                    notification.source,
                    OrchestrationV2NotificationSource::Monitor(_)
                ) && notification.outcome.as_str() == "updated"
            })
        })
        .filter_map(|message| message.run_id.as_ref())
        .collect();
    runs.into_iter()
        .copied()
        .filter(|run| {
            matches!(run.status, RunStatus::Completed | RunStatus::Queued)
                && updates.contains(&run.id)
        })
        .map(|run| &run.id)
        .collect()
}

/// The same task's completed runs before `run`, latest first: where its report is when `run`
/// completed without saying anything.
pub(crate) fn delegated_task_report_runs<'a>(
    runs: &[&'a OrchestrationV2Run],
    messages: &[OrchestrationV2ConversationMessage],
    run: &OrchestrationV2Run,
) -> Vec<&'a OrchestrationV2Run> {
    if run.status != RunStatus::Completed {
        return Vec::new();
    }
    let monitor = monitor_update_run_ids(messages, runs);
    let mut earlier: Vec<&OrchestrationV2Run> = runs
        .iter()
        .copied()
        .filter(|candidate| {
            candidate.id != run.id
                && candidate.started_at.is_some()
                && candidate.status != RunStatus::RolledBack
                && !monitor.contains(&candidate.id)
                && run_ran_after(run, candidate)
        })
        .collect();
    earlier.sort_by(|left, right| newest_first(left, right));
    let end = earlier.iter().position(|candidate| {
        candidate.status != RunStatus::Completed
            || candidate.delegated_task_id != run.delegated_task_id
    });
    if let Some(end) = end {
        earlier.truncate(end);
    }
    earlier
}

/// The records of a child thread its task's result is read from.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ChildOutput<'a> {
    pub messages: &'a [OrchestrationV2ConversationMessage],
    /// Assistant messages, errors, system notices and interrupt results of the runs read.
    pub items: &'a [OrchestrationV2TurnItem],
    pub provider_turns: &'a [OrchestrationV2ProviderTurn],
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct TaskResult {
    pub text: String,
    pub message_id: Option<MessageId>,
    pub turn_item_id: Option<TurnItemId>,
}

/// The message of the notice carrying a provider's stop reason for a run.
pub(crate) fn stop_notice<'a>(
    output: &ChildOutput<'a>,
    run: &OrchestrationV2Run,
) -> Option<&'a str> {
    let ids = [
        ids::run_signal_turn_item(&run.id, PROVIDER_STOP_REASON_SIGNAL),
        ids::run_signal_turn_item(&run.id, "interrupt-result"),
    ];
    output.items.iter().find_map(|item| match item {
        OrchestrationV2TurnItem::SystemNotice(item)
            if ids.contains(&item.id) && item.status != ItemStatus::Cancelled =>
        {
            Some(item.message.as_str())
        }
        OrchestrationV2TurnItem::RunInterruptResult(item)
            if ids.contains(&item.id) && item.status != ItemStatus::Cancelled =>
        {
            Some(item.message.as_str())
        }
        _ => None,
    })
}

fn reports_requested_model(requested: &str, executed: &str) -> bool {
    executed == requested
        || executed
            .strip_prefix(requested)
            .and_then(|rest| rest.strip_prefix('-'))
            .is_some_and(|suffix| THINKING_LEVEL_SUFFIXES.contains(&suffix))
}

/// A delegated result, led by a note when the provider reported running another model.
pub(crate) fn with_executed_model_note(
    result: String,
    requested: &str,
    executed: Option<&str>,
) -> String {
    match executed {
        Some(executed) if !reports_requested_model(requested, executed) => format!(
            "Requested model {requested}; the provider reported running {executed}.\n\n{result}"
        ),
        _ => result,
    }
}

fn result_of_run(output: &ChildOutput<'_>, run: &OrchestrationV2Run) -> TaskResult {
    let said = output
        .items
        .iter()
        .filter_map(|item| match item {
            OrchestrationV2TurnItem::AssistantMessage(item)
                if item.run_id.as_ref() == Some(&run.id) && !item.text.trim().is_empty() =>
            {
                Some(item)
            }
            _ => None,
        })
        .max_by_key(|item| item.ordinal);
    let messages = output.messages.iter().filter(|message| {
        message.run_id.as_ref() == Some(&run.id)
            && message.role.as_str() == "assistant"
            && !message.text.trim().is_empty()
    });
    // Turn item order first: providers can finalize messages with identical timestamps.
    let message = said
        .and_then(|item| {
            messages
                .clone()
                .find(|message| message.id == item.message_id)
        })
        .or_else(|| {
            messages.clone().min_by(|left, right| {
                (right.updated_at, right.created_at).cmp(&(left.updated_at, left.created_at))
            })
        });
    let failure = (run.status == RunStatus::Failed)
        .then(|| {
            output
                .items
                .iter()
                .filter_map(|item| match item {
                    OrchestrationV2TurnItem::Error(item)
                        if item.run_id.as_ref() == Some(&run.id) =>
                    {
                        Some(item)
                    }
                    _ => None,
                })
                .max_by_key(|item| item.ordinal)
        })
        .flatten();
    let report = message
        .map(|message| message.text.as_str())
        .or_else(|| said.map(|item| item.text.as_str()));
    let text = match failure {
        Some(failure) => {
            let before = said
                .filter(|said| said.ordinal < failure.ordinal)
                .and(report);
            match before {
                None => failure.failure.message.clone(),
                Some(before) => format!(
                    "{}\n\nLast assistant message before the run failed:\n\n{before}",
                    failure.failure.message
                ),
            }
        }
        None => {
            let text = report.map_or_else(
                || {
                    if run.status == RunStatus::Completed {
                        "Child task completed without an assistant result.".to_owned()
                    } else {
                        format!("Child task ended with status {}.", run.status.as_str())
                    }
                },
                str::to_owned,
            );
            match stop_notice(output, run) {
                Some(notice) => format!("{text}\n\n{notice}"),
                None => text,
            }
        }
    };
    let executed =
        latest_provider_turn_for_attempt(output.provider_turns, run.active_attempt_id.as_ref())
            .and_then(|turn| turn.model.as_deref());
    TaskResult {
        text: with_executed_model_note(text, &run.model_selection.model, executed),
        message_id: if failure.is_none() {
            message
                .map(|message| message.id.clone())
                .or_else(|| said.map(|item| item.message_id.clone()))
        } else {
            None
        },
        turn_item_id: failure
            .map(|item| item.id.clone())
            .or_else(|| said.map(|item| item.id.clone())),
    }
}

/// The result of `run`. `runs` scopes where a run that completed without saying anything finds
/// its report; `output` must hold the records of those runs too.
pub(crate) fn subagent_result_for_run(
    output: &ChildOutput<'_>,
    runs: &[&OrchestrationV2Run],
    run: &OrchestrationV2Run,
) -> TaskResult {
    let result = result_of_run(output, run);
    if run.status != RunStatus::Completed
        || result.message_id.is_some()
        || result.turn_item_id.is_some()
        || stop_notice(output, run).is_some()
    {
        return result;
    }
    for earlier in delegated_task_report_runs(runs, output.messages, run) {
        let report = result_of_run(output, earlier);
        if report.message_id.is_some() || report.turn_item_id.is_some() {
            return report;
        }
    }
    result
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ProgressState {
    Working,
    WaitingForChildren,
    ResultAvailable,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Progress<'a> {
    pub state: ProgressState,
    pub result_run: Option<&'a OrchestrationV2Run>,
    /// Working only because of a held message the user wrote, which a cancel does not wait for.
    pub only_awaits_user_run: bool,
}

/// `unsettled`: the task has no result and no cancel, so a monitor-woken run that completed
/// continued its wait and is its work, not an acknowledgement after its report.
pub(crate) fn delegated_task_progress<'a>(
    runs: &[&'a OrchestrationV2Run],
    messages: &[OrchestrationV2ConversationMessage],
    subagents: &[OrchestrationV2Subagent],
    provider_threads: &[OrchestrationV2ProviderThread],
    unsettled: bool,
) -> Progress<'a> {
    let monitored: Vec<&OrchestrationV2Run> = runs
        .iter()
        .copied()
        .filter(|run| !unsettled || run.status == RunStatus::Queued)
        .collect();
    let monitor = monitor_update_run_ids(messages, &monitored);
    let work: Vec<&OrchestrationV2Run> = runs
        .iter()
        .copied()
        .filter(|run| !monitor.contains(&run.id) && run.status != RunStatus::RolledBack)
        .collect();
    let held =
        |run: &OrchestrationV2Run| run.status == RunStatus::Queued && run.queue_held == Some(true);
    let active = work
        .iter()
        .any(|run| !is_terminal_run(run.status) && !held(run));
    // Held wakes wait on nobody, but a held message the user wrote is the child's next work.
    let user_runs: BTreeSet<&RunId> = messages
        .iter()
        .filter(|message| {
            message.created_by == OrchestrationV2Actor::User && message.notification.is_none()
        })
        .filter_map(|message| message.run_id.as_ref())
        .collect();
    let awaits_user_run = work
        .iter()
        .any(|run| held(run) && user_runs.contains(&run.id));
    let children = subagents.iter().any(subagent_holds_completion)
        || provider_threads
            .iter()
            .any(|thread| holds_completion_tasks(&thread.pending_background_tasks));
    let mut finished: Vec<&OrchestrationV2Run> = work
        .iter()
        .copied()
        .filter(|run| is_terminal_run(run.status) && (run.started_at.is_some() || run.ordinal == 1))
        .collect();
    finished.sort_by(|left, right| newest_first(left, right));
    let result_run = finished.first().copied();
    Progress {
        state: if active || awaits_user_run || result_run.is_none() {
            ProgressState::Working
        } else if children {
            ProgressState::WaitingForChildren
        } else {
            ProgressState::ResultAvailable
        },
        result_run,
        only_awaits_user_run: awaits_user_run && !active && result_run.is_some(),
    }
}

/// Whether a cancel of `cancelled_run_id` also covers `run`, the task's latest work run: it does
/// when the stopped run can never be a result.
pub(crate) fn cancel_covers_run(
    runs: &[&OrchestrationV2Run],
    messages: &[OrchestrationV2ConversationMessage],
    cancelled_run_id: Option<&RunId>,
    run: &OrchestrationV2Run,
) -> bool {
    let Some(cancelled_run_id) = cancelled_run_id else {
        return false;
    };
    if *cancelled_run_id == run.id {
        return true;
    }
    let Some(cancelled) = runs.iter().copied().find(|run| run.id == *cancelled_run_id) else {
        return false;
    };
    if cancelled.completed_at.is_none() {
        return false;
    }
    let never_result = cancelled.started_at.is_none()
        || (cancelled.status == RunStatus::Completed
            && monitor_update_run_ids(messages, &[cancelled]).contains(&cancelled.id));
    never_result && run_ran_after(cancelled, run)
}
