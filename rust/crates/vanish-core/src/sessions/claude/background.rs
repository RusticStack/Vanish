//! What runs on beside and after a turn: background commands and monitors, a scheduled wakeup
//! and session cron jobs, and what the program reports when one of them ends.

use std::collections::HashSet;

use indexmap::IndexMap;
use serde_json::Value;
use vanish_claude::event::{BackgroundTask, Status, ToolCall, ToolDetail};
use vanish_contracts::{
    DateTimeUtc, MonitorNotificationSource, MonitorNotificationSourcePullRequestSectionOutcome,
    OrchestrationV2Notification, OrchestrationV2NotificationSource,
    OrchestrationV2PendingBackgroundTask, OrchestrationV2PendingBackgroundTaskBackgroundTask,
    OrchestrationV2PendingBackgroundTaskCommand, OrchestrationV2PendingBackgroundTaskMonitor,
    RunId, ThreadId, lit,
};

use super::turn::rfc3339;
use crate::sessions::notification::{Report, Work, background_work};

const WAKEUP_ID: &str = "claude-scheduled-wakeup";
/// The program fires a wakeup early by up to a minute before the time it reports; the rest is
/// slack.
const EARLY_WAKE_MS: i64 = 120_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Command,
    Monitor,
    Other,
}

#[derive(Debug, Clone)]
struct Task {
    kind: Kind,
    description: Option<String>,
    parent_task_id: Option<String>,
    /// The tool call that started it.
    native_item_id: Option<String>,
    run_id: Option<RunId>,
    awaited: bool,
    /// Since when it waits for the user.
    needs_user_action: Option<DateTimeUtc>,
}

#[derive(Default)]
pub(super) struct Background {
    tasks: IndexMap<String, Task>,
    /// `ScheduleWakeup` reports no task: its result is the only sign of one. The time it names,
    /// in milliseconds.
    wakeup: Option<i64>,
    /// Id and schedule of the session's cron jobs.
    crons: Vec<(String, String)>,
    monitor_calls: HashSet<String>,
    /// What ended without a turn to tell it, with the prompt count it ended at.
    reports: IndexMap<String, (u64, Report)>,
    prompts: u64,
}

fn outcome(status: Status) -> MonitorNotificationSourcePullRequestSectionOutcome {
    match status {
        Status::Completed => MonitorNotificationSourcePullRequestSectionOutcome::Completed,
        Status::Running => MonitorNotificationSourcePullRequestSectionOutcome::Updated,
        Status::Cancelled | Status::Interrupted => {
            MonitorNotificationSourcePullRequestSectionOutcome::Cancelled
        }
        _ => MonitorNotificationSourcePullRequestSectionOutcome::Failed,
    }
}

fn present(text: &str) -> Option<String> {
    (!text.trim().is_empty()).then(|| text.to_owned())
}

impl Background {
    fn report(&mut self, task_id: String, report: Report) {
        self.reports.insert(task_id, (self.prompts, report));
    }

    /// A prompt is sent: a report is kept for the turn it arrived in and the one after.
    pub(super) fn prompted(&mut self) {
        self.prompts += 1;
        let oldest = self.prompts - 1;
        self.reports.retain(|_, (at, _)| *at >= oldest);
    }

    /// The program answered for the work itself, inside a turn of ours.
    pub(super) fn reports_seen(&mut self) {
        self.reports.clear();
    }

    /// Watches the calls that start background work.
    pub(super) fn tool(&mut self, call: &ToolCall) {
        match call.name.as_str() {
            "Monitor" => {
                self.monitor_calls.insert(call.id.clone());
            }
            "ScheduleWakeup" if call.status != Status::Running => {
                let ToolDetail::Other { output } = &call.detail else {
                    return;
                };
                // A stopped loop reports 0; a failed call also ends the hold.
                self.wakeup = output
                    .as_ref()
                    .and_then(|o| o["scheduledFor"].as_i64())
                    .filter(|at| *at > 0);
            }
            _ => {}
        }
    }

    fn insert(&mut self, task: &BackgroundTask, run_id: Option<&RunId>) {
        let kind = if task
            .tool_id
            .as_ref()
            .is_some_and(|id| self.monitor_calls.contains(id))
        {
            Kind::Monitor
        } else {
            Kind::Command
        };
        let entry = self.tasks.entry(task.task_id.clone()).or_insert(Task {
            kind,
            description: None,
            parent_task_id: None,
            native_item_id: None,
            run_id: run_id.cloned(),
            awaited: false,
            needs_user_action: None,
        });
        if let Some(description) = present(&task.description) {
            entry.description = Some(description);
        }
        if let Some(parent) = &task.parent_task_id {
            entry.parent_task_id = Some(parent.clone());
        }
        if let Some(tool) = &task.tool_id {
            entry.native_item_id = Some(tool.clone());
            if entry.kind == Kind::Command && self.monitor_calls.contains(tool) {
                entry.kind = Kind::Monitor;
            }
        }
    }

    /// A task started or ended. Whether the list changed.
    pub(super) fn task(&mut self, task: &BackgroundTask, run_id: Option<&RunId>) -> bool {
        if task.status == Status::Running {
            if task.task_type != "local_bash" && !task.task_type.is_empty() {
                return false;
            }
            self.insert(task, run_id);
            return true;
        }
        let Some(known) = self.tasks.shift_remove(&task.task_id) else {
            return false;
        };
        self.report(
            task.task_id.clone(),
            Report {
                work: match known.kind {
                    Kind::Command => Work::Command { exit_code: None },
                    Kind::Monitor => Work::Monitor,
                    Kind::Other => Work::BackgroundTask,
                },
                label: known.description.or_else(|| present(&task.description)),
                outcome: outcome(task.status),
            },
        );
        true
    }

    /// A subagent that stopped while no turn ran, also one that still waits: what the program will react to.
    pub(super) fn subagent_ended(
        &mut self,
        task_id: &str,
        title: &str,
        child_thread_id: Option<ThreadId>,
        status: Status,
    ) {
        let Some(child_thread_id) = child_thread_id else {
            return;
        };
        self.report(
            task_id.to_owned(),
            Report {
                work: Work::Subagent {
                    child_thread_id: Some(child_thread_id),
                },
                label: present(title),
                outcome: outcome(status),
            },
        );
    }

    /// The program's own list of what runs now.
    pub(super) fn roster(&mut self, tasks: &[BackgroundTask], run_id: Option<&RunId>) {
        let listed: HashSet<&str> = tasks.iter().map(|t| t.task_id.as_str()).collect();
        self.tasks.retain(|id, _| listed.contains(id.as_str()));
        for task in tasks.iter().filter(|t| t.task_type == "local_bash") {
            self.insert(task, run_id);
        }
    }

    /// The cron jobs a `Stop` hook names.
    pub(super) fn crons(&mut self, input: &Value) {
        let Some(crons) = input["session_crons"].as_array() else {
            return;
        };
        self.crons = crons
            .iter()
            .filter_map(|cron| {
                Some((
                    cron["id"].as_str()?.to_owned(),
                    cron["schedule"].as_str().unwrap_or_default().to_owned(),
                ))
            })
            .collect();
    }

    pub(super) fn published(&self) -> Vec<OrchestrationV2PendingBackgroundTask> {
        let mut out: Vec<OrchestrationV2PendingBackgroundTask> = self
            .tasks
            .iter()
            .map(|(id, task)| pending(id, task))
            .collect();
        let fixed = |id: String, kind: Kind, description: String| {
            pending(
                &id,
                &Task {
                    kind,
                    description: Some(description),
                    parent_task_id: None,
                    native_item_id: None,
                    run_id: None,
                    awaited: false,
                    needs_user_action: None,
                },
            )
        };
        if self.wakeup.is_some() {
            out.push(fixed(
                WAKEUP_ID.to_owned(),
                Kind::Other,
                "Scheduled wakeup".to_owned(),
            ));
        }
        out.extend(self.crons.iter().map(|(id, schedule)| {
            fixed(
                format!("claude-session-cron:{id}"),
                Kind::Command,
                format!("Scheduled job ({schedule})"),
            )
        }));
        out
    }

    /// Marks the tasks the agent will resume from; the ids that matched.
    pub(super) fn mark_awaited(
        &mut self,
        ids: &[String],
        awaited: bool,
        needs_user_action: bool,
        now: DateTimeUtc,
    ) -> Vec<String> {
        ids.iter()
            .filter(|id| {
                let Some(task) = self.tasks.get_mut(id.as_str()) else {
                    return false;
                };
                task.awaited = awaited;
                task.needs_user_action =
                    (awaited && needs_user_action).then(|| task.needs_user_action.unwrap_or(now));
                true
            })
            .cloned()
            .collect()
    }

    pub(super) fn is_empty(&self) -> bool {
        self.tasks.is_empty() && self.wakeup.is_none() && self.crons.is_empty()
    }

    /// The commands and monitors that run in the process.
    pub(super) fn task_ids(&self) -> impl Iterator<Item = &str> {
        self.tasks.keys().map(String::as_str)
    }

    /// Something the program will go on for by itself later.
    pub(super) fn waits(&self) -> bool {
        self.wakeup.is_some() || !self.crons.is_empty() || self.owes_report()
    }

    /// A turn begins: a wakeup whose time has come has fired. Whether it was cleared.
    pub(super) fn wakeup_due(&mut self, now: DateTimeUtc) -> bool {
        let due = self.wakeup.is_some_and(|at| now.epoch_millis() >= at);
        if due {
            self.wakeup = None;
        }
        due
    }

    /// A turn the program begins now may be the wakeup, fired early.
    pub(super) fn may_be_wakeup(&self, now: DateTimeUtc) -> bool {
        self.wakeup
            .is_some_and(|at| now.epoch_millis() >= at - EARLY_WAKE_MS)
    }

    /// The wakeup turned out to have fired. Whether one was pending.
    pub(super) fn wakeup_fired(&mut self) -> bool {
        self.wakeup.take().is_some()
    }

    /// Something ended that the program will react to.
    pub(super) fn owes_report(&self) -> bool {
        !self.reports.is_empty()
    }

    /// The notice for what ended since the last one.
    pub(super) fn take_notification(&mut self) -> Option<OrchestrationV2Notification> {
        let mut reports: Vec<Report> = std::mem::take(&mut self.reports)
            .into_values()
            .map(|(_, report)| report)
            .collect();
        // A running monitor's output wakes the program with nothing ended.
        let watched = self.tasks.values().any(|t| matches!(t.kind, Kind::Monitor));
        if reports.is_empty() && watched && self.wakeup.is_none() && self.crons.is_empty() {
            reports.push(Report {
                work: Work::Monitor,
                label: None,
                outcome: MonitorNotificationSourcePullRequestSectionOutcome::Updated,
            });
        }
        let monitor =
            !reports.is_empty() && reports.iter().all(|r| matches!(r.work, Work::Monitor));
        let mut notification = background_work(&reports)?;
        if monitor {
            notification.source =
                OrchestrationV2NotificationSource::Monitor(Box::new(MonitorNotificationSource {
                    kind: lit::Monitor,
                    pull_request: None,
                    other_pull_requests: None,
                }));
        }
        Some(notification)
    }

    /// The process is gone and its work with it: what was running.
    pub(super) fn clear(&mut self) -> Vec<OrchestrationV2PendingBackgroundTask> {
        let lost = self.published();
        *self = Self::default();
        lost
    }
}

fn pending(id: &str, task: &Task) -> OrchestrationV2PendingBackgroundTask {
    macro_rules! entry {
        ($variant:ident, $record:ident) => {
            OrchestrationV2PendingBackgroundTask::$variant(Box::new($record {
                command: None,
                item_id: None,
                source_thread_id: None,
                task_id: id.to_owned(),
                description: task.description.clone(),
                parent_task_id: task.parent_task_id.clone(),
                native_item_id: task.native_item_id.clone(),
                run_id: task.run_id.clone(),
                awaited: task.awaited.then_some(lit::True),
                needs_user_action: task.needs_user_action.map(|_| lit::True),
                needs_user_action_at: task
                    .needs_user_action
                    .and_then(|at| rfc3339(at.epoch_millis())),
                kind: lit::$variant,
            }))
        };
    }
    match task.kind {
        Kind::Command => entry!(Command, OrchestrationV2PendingBackgroundTaskCommand),
        Kind::Monitor => entry!(Monitor, OrchestrationV2PendingBackgroundTaskMonitor),
        Kind::Other => entry!(
            BackgroundTask,
            OrchestrationV2PendingBackgroundTaskBackgroundTask
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_report_is_owed_for_the_next_prompt_only() {
        let mut background = Background::default();
        let child = ThreadId::new("child").unwrap();
        background.subagent_ended("a", "Look", Some(child.clone()), Status::Completed);
        background.prompted();
        assert!(background.take_notification().is_some());
        background.subagent_ended("a", "Look", Some(child), Status::Completed);
        background.prompted();
        background.prompted();
        assert!(background.take_notification().is_none());
    }
}
