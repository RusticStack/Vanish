//! The checks of a pull request's head, one per name and workflow.

use std::collections::{HashMap, HashSet};

use serde_json::Value;

use crate::model::{Check, CheckStatus, ChecksState};
use crate::value::{count, text, trimmed};

const UNSET_TIMESTAMP: &str = "0001-01-01T00:00:00Z";
const STILL_RUNNING: &str = "9999-12-31T23:59:59Z";

pub(crate) fn status(raw: &Value) -> CheckStatus {
    let status = text(raw, "status").trim().to_ascii_uppercase();
    if !status.is_empty() && status != "COMPLETED" {
        return CheckStatus::Pending;
    }
    let conclusion = raw
        .get("conclusion")
        .and_then(Value::as_str)
        .unwrap_or_else(|| text(raw, "state"));
    match conclusion.trim().to_ascii_uppercase().as_str() {
        "SUCCESS" => CheckStatus::Success,
        "ACTION_REQUIRED" => CheckStatus::ActionRequired,
        "FAILURE" | "ERROR" | "TIMED_OUT" | "STARTUP_FAILURE" => CheckStatus::Failure,
        "CANCELLED" => CheckStatus::Cancelled,
        "SKIPPED" => CheckStatus::Skipped,
        "PENDING" | "EXPECTED" => CheckStatus::Pending,
        _ => CheckStatus::Neutral,
    }
}

/// The checks of a pull request in one word; `None` when none of them says anything.
pub(crate) fn summary(statuses: impl IntoIterator<Item = CheckStatus>) -> Option<ChecksState> {
    let mut state = None;
    for status in statuses {
        match status {
            CheckStatus::Failure | CheckStatus::Cancelled => return Some(ChecksState::Failing),
            CheckStatus::Pending | CheckStatus::ActionRequired => {
                state = Some(ChecksState::Pending)
            }
            CheckStatus::Success => state = state.or(Some(ChecksState::Passing)),
            CheckStatus::Skipped | CheckStatus::Neutral => {}
        }
    }
    state
}

/// The workflow run behind a check context, if it is one.
struct RunRef {
    lineage: String,
    number: u64,
    pull_request: bool,
}

fn run_of(context: &Value) -> Option<RunRef> {
    let run = context.get("checkSuite")?.get("workflowRun")?;
    let workflow = run.get("workflow")?;
    let event = text(run, "event");
    Some(RunRef {
        lineage: format!("{} {event}", text(workflow, "id")),
        number: count(run, "runNumber"),
        pull_request: event == "pull_request" || event == "pull_request_target",
    })
}

struct Entry {
    check: Check,
    workflow: Option<String>,
    at: Option<String>,
}

/// Reads the contexts, leaving out the cancelled runs a newer run of the same workflow replaced.
fn entries(contexts: &[Value]) -> Vec<Entry> {
    let mut newest: HashMap<String, u64> = HashMap::new();
    for context in contexts {
        if let Some(run) = run_of(context).filter(|run| run.pull_request) {
            let name = trimmed(context, "name").unwrap_or_default();
            let named = format!("{} {name}", run.lineage);
            for key in [run.lineage, named] {
                let entry = newest.entry(key).or_insert(run.number);
                *entry = (*entry).max(run.number);
            }
        }
    }
    let real =
        |context: &Value, key: &str| trimmed(context, key).filter(|at| at != UNSET_TIMESTAMP);
    contexts
        .iter()
        .filter_map(|context| {
            let name = trimmed(context, "name").or_else(|| trimmed(context, "context"))?;
            let status = status(context);
            let required = context.get("isRequired").and_then(Value::as_bool);
            if status == CheckStatus::Cancelled
                && let Some(run) = run_of(context)
            {
                let replaced_by = if required == Some(true) {
                    format!("{} {name}", run.lineage)
                } else {
                    run.lineage
                };
                if newest
                    .get(&replaced_by)
                    .is_some_and(|number| run.number < *number)
                {
                    return None;
                }
            }
            let workflow = context
                .pointer("/checkSuite/workflowRun/workflow")
                .and_then(|workflow| trimmed(workflow, "name"));
            Some(Entry {
                at: if status == CheckStatus::Pending {
                    Some(STILL_RUNNING.to_owned())
                } else {
                    real(context, "completedAt").or_else(|| real(context, "startedAt"))
                },
                check: Check {
                    name,
                    status,
                    description: trimmed(context, "description"),
                    url: trimmed(context, "detailsUrl").or_else(|| trimmed(context, "targetUrl")),
                    required,
                    placeholder: None,
                },
                workflow,
            })
        })
        .collect()
}

/// One check per name and workflow, the newest, failures first.
pub(crate) fn of_contexts(contexts: &[Value]) -> Vec<Check> {
    let mut order = Vec::new();
    let mut held: HashMap<(Option<String>, String), Entry> = HashMap::new();
    for entry in entries(contexts) {
        let key = (entry.workflow.clone(), entry.check.name.clone());
        let newer = match held.get(&key) {
            None => {
                order.push(key.clone());
                true
            }
            Some(previous) => match (&entry.at, &previous.at) {
                (Some(at), Some(before)) => at >= before,
                (None, Some(_)) => false,
                _ => true,
            },
        };
        if newer {
            held.insert(key, entry);
        }
    }
    let survivors: Vec<Entry> = order.iter().filter_map(|key| held.remove(key)).collect();
    let mut names = HashSet::new();
    let shared: HashSet<String> = survivors
        .iter()
        .filter(|entry| !names.insert(entry.check.name.as_str()))
        .map(|entry| entry.check.name.clone())
        .collect();
    let mut checks: Vec<Check> = survivors
        .into_iter()
        .map(|mut entry| {
            if let Some(workflow) = entry.workflow
                && shared.contains(&entry.check.name)
            {
                entry.check.name = format!("{workflow} / {}", entry.check.name);
            }
            entry.check
        })
        .collect();
    // The sort is stable.
    checks.sort_by_key(|check| {
        !matches!(check.status, CheckStatus::Failure | CheckStatus::Cancelled)
    });
    checks
}
