//! Notification rows of delegated completions (`notification.ts`). Package C.

use vanish_contracts::{
    DelegatedTaskNotificationSource, MonitorNotificationSourcePullRequestSectionOutcome as Outcome,
    OrchestrationV2ConversationMessage,
    OrchestrationV2ConversationMessageDelegatedCompletion as DelegatedCompletion,
    OrchestrationV2Notification, OrchestrationV2NotificationSource, OrchestrationV2Subagent,
    OrchestrationV2SubagentOrigin, OrchestrationV2ThreadReference, OrchestrationV2TurnItem,
    OrchestrationV2TurnItemNotification, OrchestrationV2TurnItemStatus, lit,
};

const LABEL_MAX_LENGTH: usize = 80;

/// The first line of a task's name, cut to 80 characters.
pub(super) fn report_label(label: Option<&str>) -> Option<String> {
    let first = label?.trim().split('\n').next()?.trim();
    if first.is_empty() {
        return None;
    }
    if first.chars().map(char::len_utf16).sum::<usize>() <= LABEL_MAX_LENGTH {
        return Some(first.to_owned());
    }
    let mut cut = String::new();
    let mut units = 0;
    for character in first.chars() {
        units += character.len_utf16();
        if units > LABEL_MAX_LENGTH - 1 {
            break;
        }
        cut.push(character);
    }
    cut.push('…');
    Some(cut)
}

struct Report<'a> {
    task: Option<&'a OrchestrationV2Subagent>,
    label: Option<String>,
    outcome: Outcome,
}

#[derive(Clone, Copy, PartialEq)]
enum Group {
    Failed,
    Cancelled,
    Updated,
    Completed,
}

const GROUPS: [Group; 4] = [
    Group::Failed,
    Group::Cancelled,
    Group::Updated,
    Group::Completed,
];

impl Group {
    fn of(outcome: &Outcome) -> Self {
        match outcome {
            Outcome::Failed => Self::Failed,
            Outcome::Cancelled => Self::Cancelled,
            Outcome::Updated => Self::Updated,
            _ => Self::Completed,
        }
    }

    fn verb(self, count: usize) -> &'static str {
        match self {
            Self::Failed => "failed",
            Self::Cancelled if count == 1 => "was stopped",
            Self::Cancelled => "were stopped",
            Self::Updated => "updated",
            Self::Completed => "finished",
        }
    }
}

fn combined(reports: &[Report<'_>]) -> Outcome {
    let any = |group: Group| {
        reports
            .iter()
            .any(|report| Group::of(&report.outcome) == group)
    };
    if any(Group::Failed) {
        Outcome::Failed
    } else if any(Group::Cancelled) {
        Outcome::Cancelled
    } else if !reports.is_empty()
        && reports
            .iter()
            .all(|report| report.outcome == Outcome::Completed)
    {
        Outcome::Completed
    } else if any(Group::Updated) {
        Outcome::Updated
    } else {
        Outcome::Unknown
    }
}

fn join_names(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [only] => only.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

fn completion_notification(
    completion: &DelegatedCompletion,
    tasks: &[OrchestrationV2Subagent],
) -> OrchestrationV2Notification {
    let task_ids = &completion.task_ids;
    let reports: Vec<Report<'_>> = task_ids
        .iter()
        .map(|id| {
            let task = tasks.iter().find(|task| task.id == *id);
            let outcome = match task.map(|task| &task.status) {
                Some(OrchestrationV2TurnItemStatus::Failed) => Outcome::Failed,
                Some(
                    OrchestrationV2TurnItemStatus::Cancelled
                    | OrchestrationV2TurnItemStatus::Interrupted,
                ) => Outcome::Cancelled,
                Some(OrchestrationV2TurnItemStatus::Completed) => Outcome::Completed,
                _ => Outcome::Unknown,
            };
            let label = task.and_then(|task| {
                task.title
                    .as_deref()
                    .map(str::trim)
                    .filter(|title| !title.is_empty())
                    .or(Some(task.prompt.as_str()))
            });
            Report {
                task,
                label: report_label(label),
                outcome,
            }
        })
        .collect();
    let delegated_by_run = tasks
        .iter()
        .filter(|task| {
            task.origin == OrchestrationV2SubagentOrigin::AppOwned
                && task.run_id.as_ref() == Some(&completion.parent_run_id)
        })
        .count();
    let outcome = combined(&reports);
    let verb = match outcome {
        Outcome::Failed => "failed",
        Outcome::Cancelled => "stopped",
        _ => "finished",
    };
    // In the order the summary names them, so tasks that share a title keep their own.
    let threads: Vec<OrchestrationV2ThreadReference> = GROUPS
        .iter()
        .flat_map(|group| {
            reports
                .iter()
                .filter(|report| Group::of(&report.outcome) == *group)
        })
        .filter_map(|report| {
            let task = report.task?;
            let title = report.label.clone();
            if let Some(thread_id) = &task.child_thread_id {
                return Some(OrchestrationV2ThreadReference {
                    thread_id: thread_id.clone(),
                    environment_id: None,
                    title,
                });
            }
            let remote = task.remote_child.as_ref()?;
            Some(OrchestrationV2ThreadReference {
                thread_id: remote.thread_id.clone(),
                environment_id: Some(remote.environment_id.clone()),
                title,
            })
        })
        .collect();
    let source = |child_thread_id| {
        OrchestrationV2NotificationSource::DelegatedTask(DelegatedTaskNotificationSource {
            kind: lit::DelegatedTask,
            task_ids: task_ids.clone(),
            child_thread_id,
        })
    };
    if let [only] = reports.as_slice() {
        let child = only.task.and_then(|task| task.child_thread_id.clone());
        let name = only
            .label
            .as_ref()
            .map(|label| format!(" \"{label}\""))
            .unwrap_or_default();
        let lists_threads = child.is_none() && !threads.is_empty();
        return OrchestrationV2Notification {
            source: source(child),
            source_run_id: None,
            outcome,
            summary: format!("Delegated task{name} {verb}"),
            detail: None,
            threads: lists_threads.then_some(threads),
        };
    }
    let groups: Vec<(Group, usize, Vec<String>)> = GROUPS
        .iter()
        .filter_map(|group| {
            let members: Vec<&Report<'_>> = reports
                .iter()
                .filter(|report| Group::of(&report.outcome) == *group)
                .collect();
            let labels = members.iter().filter_map(|report| report.label.clone());
            (!members.is_empty()).then(|| (*group, members.len(), labels.collect()))
        })
        .collect();
    let partial = delegated_by_run > task_ids.len();
    let count = if partial {
        format!("{} of {delegated_by_run}", task_ids.len())
    } else {
        task_ids.len().to_string()
    };
    let named = |labels: &[String]| {
        if labels.is_empty() {
            String::new()
        } else {
            format!(" ({})", labels.join(", "))
        }
    };
    let summary = if groups.len() > 1 {
        let parts: Vec<String> = groups
            .iter()
            .enumerate()
            .map(|(index, (group, n, labels))| {
                let subject = match (index == 0 && !partial, *n) {
                    (false, _) => "",
                    (true, 1) => " delegated task",
                    (true, _) => " delegated tasks",
                };
                format!("{n}{subject} {}{}", group.verb(*n), named(labels))
            })
            .collect();
        let lead = if partial {
            format!("{count} delegated tasks: ")
        } else {
            String::new()
        };
        format!("{lead}{}", join_names(&parts))
    } else {
        let labels = groups
            .first()
            .map(|(_, _, labels)| labels.as_slice())
            .unwrap_or_default();
        let listed = if labels.is_empty() {
            String::new()
        } else {
            format!(": {}", labels.join(", "))
        };
        format!("{count} delegated tasks {verb}{listed}")
    };
    OrchestrationV2Notification {
        source: source(None),
        source_run_id: None,
        outcome,
        summary,
        detail: None,
        threads: (!threads.is_empty()).then_some(threads),
    }
}

/// A user message item that a notification sends shows as a notification row
/// (`notificationTurnItem`). `tasks` are those of the completion's parent run.
pub(super) fn notification_turn_item(
    item: OrchestrationV2TurnItem,
    message: &OrchestrationV2ConversationMessage,
    tasks: &[OrchestrationV2Subagent],
) -> OrchestrationV2TurnItem {
    let OrchestrationV2TurnItem::UserMessage(user) = item else {
        return item;
    };
    let notification = match &message.delegated_completion {
        Some(completion) => Some(completion_notification(completion, tasks)),
        None => message.notification.clone(),
    };
    let Some(notification) = notification else {
        return OrchestrationV2TurnItem::UserMessage(user);
    };
    let user = *user;
    OrchestrationV2TurnItem::Notification(Box::new(OrchestrationV2TurnItemNotification {
        deferred_work: user.deferred_work,
        tool_non_execution_kind: user.tool_non_execution_kind,
        tool_surface: user.tool_surface,
        tool_icon: user.tool_icon,
        tool_source: user.tool_source,
        id: user.id,
        thread_id: user.thread_id,
        run_id: user.run_id,
        node_id: user.node_id,
        provider_thread_id: user.provider_thread_id,
        provider_turn_id: user.provider_turn_id,
        native_item_ref: user.native_item_ref,
        parent_item_id: user.parent_item_id,
        ordinal: user.ordinal,
        status: user.status,
        title: user.title,
        started_at: user.started_at,
        completed_at: user.completed_at,
        updated_at: user.updated_at,
        r#type: lit::Notification,
        source: notification.source,
        source_run_id: notification.source_run_id,
        outcome: notification.outcome,
        summary: notification.summary,
        detail: notification.detail,
        threads: notification.threads,
        detail_truncated: None,
    }))
}
