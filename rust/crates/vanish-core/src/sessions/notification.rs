//! The wording of a "background work finished" notice (`notification.ts`), shared by the
//! bridges.

use vanish_contracts::{
    CommandNotificationSource, MonitorNotificationSourcePullRequestSectionOutcome as Outcome,
    OrchestrationV2Notification, OrchestrationV2NotificationSource, OrchestrationV2ThreadReference,
    SubagentNotificationSource, ThreadId,
};

use super::bridge::grapheme_prefix;

#[derive(Debug, Clone)]
pub enum Work {
    Subagent { child_thread_id: Option<ThreadId> },
    Command { exit_code: Option<i64> },
    Monitor,
    BackgroundTask,
}

/// One piece of work that ended.
#[derive(Debug, Clone)]
pub struct Report {
    pub work: Work,
    pub label: Option<String>,
    pub outcome: Outcome,
}

const LABEL_MAX: usize = 80;

/// The first line of a label, short enough for one line of a list.
#[must_use]
pub fn report_label(label: Option<&str>) -> Option<String> {
    let line = label?.trim().split('\n').next()?.trim();
    if line.is_empty() {
        return None;
    }
    Some(if line.encode_utf16().count() <= LABEL_MAX {
        line.to_owned()
    } else {
        format!("{}…", grapheme_prefix(line, LABEL_MAX - 1))
    })
}

fn kind(work: &Work) -> u8 {
    match work {
        Work::Subagent { .. } => 0,
        Work::Command { .. } => 1,
        Work::Monitor => 2,
        Work::BackgroundTask => 3,
    }
}

fn nouns(work: &Work) -> (&'static str, &'static str) {
    match work {
        Work::Subagent { .. } => ("Subagent", "subagents"),
        Work::Command { .. } => ("Command", "commands"),
        Work::Monitor => ("Monitor", "monitors"),
        Work::BackgroundTask => ("Background task", "background tasks"),
    }
}

fn verb(work: &Work, outcome: Outcome) -> &'static str {
    match outcome {
        Outcome::Failed => "failed",
        Outcome::Cancelled => "was stopped",
        Outcome::Updated if matches!(work, Work::Monitor) => "reported new output",
        Outcome::Updated => "updated",
        _ => "finished",
    }
}

fn combined(reports: &[Report]) -> Outcome {
    let any = |outcome| reports.iter().any(|report| report.outcome == outcome);
    if any(Outcome::Failed) {
        Outcome::Failed
    } else if any(Outcome::Cancelled) {
        Outcome::Cancelled
    } else if !reports.is_empty()
        && reports
            .iter()
            .all(|report| report.outcome == Outcome::Completed)
    {
        Outcome::Completed
    } else if any(Outcome::Updated) {
        Outcome::Updated
    } else {
        Outcome::Unknown
    }
}

fn exit_suffix(report: &Report) -> String {
    match report.work {
        Work::Command {
            exit_code: Some(code),
        } => format!(" (exit {code})"),
        _ => String::new(),
    }
}

fn label_suffix(report: &Report) -> String {
    report_label(report.label.as_deref())
        .map(|label| format!(" \"{label}\""))
        .unwrap_or_default()
}

fn named(report: &Report, capitalize: bool, verb: Option<&str>) -> String {
    let noun = nouns(&report.work).0;
    let noun = if capitalize {
        noun.to_owned()
    } else {
        noun.to_lowercase()
    };
    let verb = verb.map(|verb| format!(" {verb}")).unwrap_or_default();
    format!(
        "{noun}{}{verb}{}",
        label_suffix(report),
        exit_suffix(report)
    )
}

fn join_names(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [only] => only.clone(),
        [first @ .., last] => format!("{} and {last}", first.join(", ")),
    }
}

fn summary(first: &Report, reports: &[Report]) -> String {
    if reports.len() == 1 {
        return format!(
            "{}{} {}{}",
            nouns(&first.work).0,
            label_suffix(first),
            verb(&first.work, first.outcome),
            exit_suffix(first),
        );
    }
    const ORDER: [Outcome; 4] = [
        Outcome::Failed,
        Outcome::Cancelled,
        Outcome::Updated,
        Outcome::Completed,
    ];
    let groups: Vec<(Outcome, usize)> = ORDER
        .into_iter()
        .filter_map(|group| {
            let count = reports
                .iter()
                .filter(|report| match report.outcome {
                    Outcome::Unknown => group == Outcome::Completed,
                    outcome => outcome == group,
                })
                .count();
            (count > 0).then_some((group, count))
        })
        .collect();
    let group_verb = |group, count| match group {
        Outcome::Failed => "failed",
        Outcome::Cancelled if count == 1 => "was stopped",
        Outcome::Cancelled => "were stopped",
        Outcome::Updated => "updated",
        _ => "finished",
    };
    let unnamed = reports
        .iter()
        .all(|report| report_label(report.label.as_deref()).is_none());
    if reports.len() > 3 || unnamed {
        let one_kind = reports
            .iter()
            .all(|report| kind(&report.work) == kind(&first.work));
        let (noun, plural) = if one_kind {
            nouns(&first.work)
        } else {
            nouns(&Work::BackgroundTask)
        };
        let parts: Vec<String> = groups
            .iter()
            .enumerate()
            .map(|(index, &(group, count))| {
                let noun = match (index, count) {
                    (0, 1) => format!(" {}", noun.to_lowercase()),
                    (0, _) => format!(" {plural}"),
                    _ => String::new(),
                };
                format!("{count}{noun} {}", group_verb(group, count))
            })
            .collect();
        return join_names(&parts);
    }
    if groups.len() > 1 {
        let parts: Vec<String> = reports
            .iter()
            .enumerate()
            .map(|(index, report)| {
                named(report, index == 0, Some(verb(&report.work, report.outcome)))
            })
            .collect();
        return join_names(&parts);
    }
    let parts: Vec<String> = reports
        .iter()
        .enumerate()
        .map(|(index, report)| named(report, index == 0, None))
        .collect();
    let group = groups.first().map_or(Outcome::Completed, |group| group.0);
    format!(
        "{} {}",
        join_names(&parts),
        group_verb(group, reports.len())
    )
}

fn source(first: &Report, reports: &[Report]) -> OrchestrationV2NotificationSource {
    use OrchestrationV2NotificationSource as Source;
    if reports
        .iter()
        .any(|report| kind(&report.work) != kind(&first.work))
    {
        return Source::BackgroundTask;
    }
    match &first.work {
        Work::Subagent { child_thread_id } => Source::Subagent(SubagentNotificationSource {
            kind: Default::default(),
            child_thread_id: child_thread_id.clone().filter(|_| reports.len() == 1),
        }),
        Work::Command { .. } => Source::Command(CommandNotificationSource {
            kind: Default::default(),
            command_count: Some(reports.len() as u64),
        }),
        // A monitor's source needs details only its own bridge has.
        Work::Monitor | Work::BackgroundTask => Source::BackgroundTask,
    }
}

/// The notice for the reports; none without any. `detail` is the whole command when its
/// summary line shows only a part of it.
#[must_use]
pub fn background_work(reports: &[Report]) -> Option<OrchestrationV2Notification> {
    let first = reports.first()?;
    let command = match (&first.work, reports.len()) {
        (Work::Command { .. }, 1) => first.label.as_deref().map(str::trim),
        _ => None,
    };
    let threads: Vec<OrchestrationV2ThreadReference> = if reports.len() == 1 {
        Vec::new()
    } else {
        reports
            .iter()
            .filter_map(|report| match &report.work {
                Work::Subagent {
                    child_thread_id: Some(thread_id),
                } => Some(OrchestrationV2ThreadReference {
                    thread_id: thread_id.clone(),
                    environment_id: None,
                    title: report_label(report.label.as_deref()),
                }),
                _ => None,
            })
            .collect()
    };
    Some(OrchestrationV2Notification {
        source: source(first, reports),
        source_run_id: None,
        outcome: combined(reports),
        summary: summary(first, reports),
        detail: command
            .filter(|command| !command.is_empty())
            .filter(|command| report_label(Some(command)).as_deref() != Some(command))
            .map(str::to_owned),
        threads: (!threads.is_empty()).then_some(threads),
    })
}
