//! The line over a folded group of tool calls.

use std::borrow::Cow;
use std::collections::HashSet;

use serde_json::Value;
use vanish_contracts::OrchestrationV2TurnItem as TurnItem;

use crate::item::head;
use crate::row::{Icon, SummaryKind, Tone, ToolSource, ToolStatus};
use crate::tool::{activity, own};
use crate::work::{Action, Work};

fn counted(count: usize, verb: &str, one: &str, other: &str) -> String {
    let noun = if count == 1 { one } else { other };
    format!("{verb} {count} {noun}")
}

fn action_label(action: Action, count: usize) -> String {
    match action {
        Action::LinkPr => counted(count, "Linked", "pull request", "pull requests"),
        Action::UnlinkPr => counted(count, "Unlinked", "pull request", "pull requests"),
        Action::WatchPr => counted(count, "Watching", "pull request", "pull requests"),
        Action::UnwatchPr => counted(count, "Stopped watching", "pull request", "pull requests"),
        Action::Read => counted(count, "Read", "file", "files"),
        Action::Edit => counted(count, "Changed", "file", "files"),
        Action::Command => counted(count, "Ran", "command", "commands"),
        Action::ThreadCreate => counted(count, "Created", "thread", "threads"),
        Action::Device => counted(count, "Used device controls", "time", "times"),
        Action::Browser => counted(count, "Used browser", "time", "times"),
        Action::Search => counted(count, "Searched the web", "time", "times"),
        Action::FileSearch => "Searched files".to_owned(),
        Action::CodeSearch => counted(count, "Searched code", "time", "times"),
        Action::Other => counted(count, "Used", "tool", "tools"),
        Action::Update => counted(count, "Received", "update", "updates"),
    }
}

/// An edit that failed changed nothing, and a command that was not allowed never ran. One that
/// only failed did run.
fn came_to_nothing(action: Action, work: &Work) -> bool {
    match action {
        Action::Edit => matches!(
            work.status(),
            Some(ToolStatus::Failed | ToolStatus::Declined)
        ),
        Action::Command => head(work.item()).non_execution.is_some(),
        _ => false,
    }
}

fn action_summary(action: Action, entries: &[&Work]) -> String {
    let done: Vec<&Work> = entries
        .iter()
        .copied()
        .filter(|work| !came_to_nothing(action, work))
        .collect();
    if !done.is_empty() {
        return action_label(action, action_count(action, &done));
    }
    let count = action_count(action, entries);
    match action {
        Action::Command => counted(count, "Tried to run", "command", "commands"),
        _ => counted(count, "Tried to change", "file", "files"),
    }
}

fn join_clauses(items: &[String]) -> String {
    match items {
        [] => String::new(),
        [only] => only.clone(),
        [first, second] => format!("{first} and {second}"),
        [rest @ .., last] => format!("{}, and {last}", rest.join(", ")),
    }
}

/// Which clauses survive when only two fit: lower goes first.
fn priority(key: &str) -> u8 {
    match key {
        "command" | "edit" | "delegate" | "task-cancel" | "thread-create" | "thread-send"
        | "thread-interrupt" | "workflow-stop" | "background-wait" | "schedule-create"
        | "schedule-update" | "schedule-delete" | "schedule-run" | "thread-configure"
        | "thread-fork" | "thread-merge" | "thread-organize" | "thread-update" | "queue-edit"
        | "queue-cancel" | "queue-reorder" | "queue-steer" | "question-respond"
        | "worktree-handoff" | "project-create" | "project-update" | "project-delete"
        | "project-clone" | "environment-update" | "mcp-server-update" | "mcp-server-remove"
        | "attachment-prepare" | "attachment-discard" | "attachment-send" => 0,
        "other" | "update" | "tool-search" => 2,
        _ => 1,
    }
}

const fn action_key(action: Action) -> &'static str {
    match action {
        Action::LinkPr => "link-pr",
        Action::UnlinkPr => "unlink-pr",
        Action::WatchPr => "watch-pr",
        Action::UnwatchPr => "unwatch-pr",
        Action::Read => "read",
        Action::Edit => "edit",
        Action::Command => "command",
        Action::ThreadCreate => "thread-create",
        Action::Browser => "browser",
        Action::Device => "device",
        Action::FileSearch => "file-search",
        Action::CodeSearch => "code-search",
        Action::Search => "search",
        Action::Other => "other",
        Action::Update => "update",
    }
}

fn own_summary(work: &Work) -> Option<&'static str> {
    let item = work.item();
    own::summary_action(
        crate::work::tool_name(item, &work.raw_label),
        &crate::work::tool_input(item),
    )
}

/// Approvals and completion notices report on other steps, so counting them
/// inflates the total.
fn steps<'a>(entries: &[&'a Work]) -> Vec<&'a Work> {
    let tools: Vec<&Work> = entries
        .iter()
        .copied()
        .filter(|work| !matches!(work.item(), TurnItem::Reasoning(_)))
        .collect();
    let steps: Vec<&Work> = tools
        .iter()
        .copied()
        .filter(|work| {
            !matches!(
                work.item(),
                TurnItem::ApprovalRequest(_) | TurnItem::Notification(_)
            )
        })
        .collect();
    if steps.is_empty() { tools } else { steps }
}

fn only_reasoning(entries: &[&Work]) -> bool {
    !entries.is_empty()
        && entries
            .iter()
            .all(|work| matches!(work.item(), TurnItem::Reasoning(_)))
}

struct Group<'a> {
    key: &'static str,
    action: Action,
    own: Option<&'static str>,
    entries: Vec<&'a Work>,
}

/// Files when the action is about files, calls otherwise.
fn action_count(action: Action, entries: &[&Work]) -> usize {
    if !matches!(action, Action::Edit | Action::Read) {
        return entries.len();
    }
    let mut files: HashSet<&str> = HashSet::new();
    let mut without = 0;
    for work in entries {
        let item = work.item();
        let touched: Vec<&str> = match item {
            TurnItem::DynamicTool(v) if action == Action::Read => {
                activity::file_paths(&v.input, true)
            }
            TurnItem::FileChange(v) if action == Action::Read => std::iter::once(&*v.file_name)
                .chain(v.changes.iter().flatten().flat_map(|change| {
                    std::iter::once(change.path.as_str()).chain(change.old_path.as_deref())
                }))
                .collect(),
            _ if action == Action::Edit => crate::work::changed_files(item),
            _ => Vec::new(),
        };
        if touched.is_empty() {
            without += 1;
        } else {
            files.extend(touched);
        }
    }
    files.len() + without
}

/// The summary line and whether any call in it failed.
pub(crate) fn summarize(entries: &[&Work]) -> (String, bool) {
    if only_reasoning(entries) {
        let summary = if entries.len() == 1 {
            "Thought".to_owned()
        } else {
            format!("Thought (×{})", entries.len())
        };
        return (summary, false);
    }
    let entries = steps(entries);
    let mut groups: Vec<Group<'_>> = Vec::new();
    let mut sources: Vec<(&ToolSource, Option<bool>)> = Vec::new();
    let mut sourced = 0;
    for &work in &entries {
        let own = own_summary(work);
        if let Some(source) = work.entry.tool_source.as_deref() {
            if crate::work::definition(work.item(), &work.raw_label).is_none() {
                sourced += 1;
            }
            if own.is_none() {
                let integration = Some(
                    crate::work::tool_facts(work.item()).source_kind.as_deref()
                        == Some("integration"),
                );
                match sources.iter_mut().find(|(s, _)| s.key == source.key) {
                    Some(known) => *known = (source, integration),
                    None => sources.push((source, integration)),
                }
                continue;
            }
        }
        let action = work.action;
        let key = own.unwrap_or(action_key(action));
        match groups.iter_mut().find(|group| group.key == key) {
            Some(group) => group.entries.push(work),
            None => groups.push(Group {
                key,
                action,
                own,
                entries: vec![work],
            }),
        }
    }
    let mut has_failure = false;
    let summaries: Vec<(u8, usize, String)> = groups
        .iter()
        .map(|group| {
            let (label, failed) = match group.own {
                Some(action) => summarize_own(action, &group.entries),
                None => (
                    action_summary(group.action, &group.entries),
                    group.entries.iter().filter(|w| w.entry.failed).count(),
                ),
            };
            has_failure |= failed > 0;
            (priority(group.key), group.entries.len(), label)
        })
        .collect();
    let mut selected: Vec<usize> = (0..summaries.len()).collect();
    selected.sort_by_key(|&index| (summaries[index].0, index));
    selected.truncate(2);
    selected.sort_unstable();
    let mut labels: Vec<String> = selected.iter().map(|&i| summaries[i].2.clone()).collect();
    if !sources.is_empty() {
        let mut names: Vec<String> = Vec::new();
        for (source, _) in &sources {
            if !names.iter().any(|name| **name == *source.name) {
                names.push(source.name.to_string());
            }
        }
        let count = names.len();
        let names = join_clauses(&names);
        let label = if sources
            .iter()
            .all(|(_, integration)| *integration == Some(true))
        {
            let noun = if count == 1 {
                "integration"
            } else {
                "integrations"
            };
            format!("Used {names} {noun}")
        } else {
            format!("Used {names}")
        };
        labels.insert(0, label);
    }
    let shown: usize = selected.iter().map(|&i| summaries[i].1).sum();
    let remaining = entries.len().saturating_sub(sourced + shown);
    if remaining > 0 {
        let noun = if remaining == 1 { "action" } else { "actions" };
        labels.push(format!("Performed {remaining} other {noun}"));
    }
    for label in labels.iter_mut().skip(1) {
        let mut chars = label.chars();
        if let Some(first) = chars.next() {
            *label = first.to_lowercase().chain(chars).collect();
        }
    }
    (join_clauses(&labels), has_failure)
}

fn summarize_own(action: &str, entries: &[&Work]) -> (String, usize) {
    let data: Vec<(Cow<'_, Value>, Cow<'_, Value>, own::Outcome)> = entries
        .iter()
        .map(|work| {
            let outcome = match work.status() {
                Some(ToolStatus::Failed | ToolStatus::Declined) => own::Outcome::Failed,
                _ if work.entry.tone == Tone::Error => own::Outcome::Failed,
                Some(ToolStatus::Completed) => own::Outcome::Completed,
                _ => own::Outcome::Unfinished,
            };
            (
                crate::work::tool_input(work.item()),
                crate::work::tool_output(work.item()),
                outcome,
            )
        })
        .collect();
    let calls: Vec<own::Call<'_>> = data
        .iter()
        .map(|(input, output, outcome)| own::Call {
            input,
            output,
            outcome: *outcome,
        })
        .collect();
    own::summarize(action, &calls)
}

/// What the summary is mostly about, for its icon.
pub(crate) fn kind(entries: &[&Work]) -> SummaryKind {
    if only_reasoning(entries) {
        return SummaryKind::Reasoning;
    }
    let entries = steps(entries);
    let pull_request = |work: &&Work| {
        crate::work::definition(work.item(), &work.raw_label)
            .is_some_and(|definition| definition.icon == Icon::PullRequest)
    };
    if !entries.is_empty() && entries.iter().all(pull_request) {
        return SummaryKind::PullRequest;
    }
    let Some(first) = entries.first() else {
        return SummaryKind::Mixed;
    };
    let action = first.action;
    if entries.iter().any(|work| work.action != action) {
        return SummaryKind::Mixed;
    }
    match action {
        Action::LinkPr | Action::UnlinkPr | Action::WatchPr | Action::UnwatchPr => {
            SummaryKind::PullRequest
        }
        Action::Read => SummaryKind::Read,
        Action::Edit => SummaryKind::Edit,
        Action::Command => SummaryKind::Command,
        Action::ThreadCreate => SummaryKind::ThreadCreate,
        Action::Browser => SummaryKind::Browser,
        Action::Device => SummaryKind::Device,
        Action::FileSearch => SummaryKind::FileSearch,
        Action::CodeSearch => SummaryKind::CodeSearch,
        Action::Search => SummaryKind::Search,
        Action::Update => SummaryKind::Update,
        Action::Other => {
            let fallback = |work: &Work| match (work.item(), work.entry.tone) {
                (TurnItem::DynamicTool(_), _) => SummaryKind::DynamicTool,
                (TurnItem::Subagent(_), _) | (_, Tone::Thinking) => SummaryKind::AgentTool,
                (_, Tone::Tool) => SummaryKind::Tool,
                _ => SummaryKind::Other,
            };
            let kind = fallback(first);
            if entries.iter().any(|work| fallback(work) != kind) {
                SummaryKind::Mixed
            } else {
                kind
            }
        }
    }
}
