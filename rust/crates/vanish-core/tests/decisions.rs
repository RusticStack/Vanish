//! Replays the recorded decisions of the command types package C plans. `DECISIONS=a,b` checks
//! only those types, and `DECISIONS_SHOW=n` prints that many differences of each.

use std::collections::BTreeMap;

use serde_json::Value;
use vanish_core::testing::{Fixture, check_decision, decide_case, empty_store};

/// The command types of packages C and D.
const TYPES: &[&str] = &[
    "checkpoint.rollback",
    "checkpoint.rollback.fail",
    "message.dispatch",
    "notification.delivery.accept",
    "prepared-run.fail",
    "prepared-run.progress",
    "prepared-run.release",
    "prepared-run.retry",
    "provider-session.detach",
    "queue.resume",
    "queued-message.promote-to-steer",
    "queued-run.cancel",
    "queued-run.edit",
    "queued-run.reorder",
    "queued-run.start",
    "run.interrupt",
    "run.output.submit",
    "runtime-request.delivery.fail",
    "runtime-request.respond",
    "secret_request.record",
    "handoff_request.record",
    "link_request.record",
    "subagent.stop",
    "thread.active.reorder",
    "thread.archive",
    "thread.auto-settle",
    "thread.auto-settle.set",
    "thread.background-work.settle",
    "thread.create",
    "thread.delete",
    "thread.group.set",
    "thread.interaction-mode.set",
    "thread.interrupt.unresponsive",
    "thread.mark-unread",
    "thread.metadata.update",
    "thread.pin",
    "thread.pin.reorder",
    "thread.project.adopt-folder",
    "thread.pull-request-link.sync",
    "thread.pull-request-watch.checks-reopen",
    "thread.pull-request-watch.sync",
    "thread.pull-request.link",
    "thread.pull-request.sync",
    "thread.pull-request.unlink",
    "thread.pull-request.watch",
    "thread.runtime-mode.set",
    "thread.settle",
    "thread.snooze",
    "thread.stop",
    "thread.tag.set",
    "thread.title.regeneration.complete",
    "thread.tool-overrides.set",
    "thread.unarchive",
    "thread.unpin",
    "thread.unsettle",
    "thread.unsnooze",
    "thread.user-input.dismiss",
    "thread.visit",
    "thread.workspace.move",
    // Package D.
    "delegated_task.completion-delivery.acknowledge",
    "delegated_task.completion-delivery.dispose",
    "delegated_task.remote.complete",
    "delegated_task.remote.request",
    "delegated_task.remote.start",
    "delegated_task.remote.stop",
    "delegated_task.request",
    "delegated_task.wake-policy",
    "provider.switch",
    "thread.created.record",
    "thread.fork",
    "thread.handoff.update",
    "thread.link-origin.adopt",
    "thread.model-selection.set",
];

/// Recorded cases whose result differs on purpose: (command id, why).
const ACCEPTED: &[(&str, &str)] = &[
    (
        "dispatch-with-old-history",
        "the recording's state has an unreadable row whose ordinal (900) only its column held",
    ),
    (
        "command:shared",
        "the recorded answer is the receipt of an earlier command with the same id; dispatch answers it, not decide",
    ),
    (
        "switch-instance",
        "the recording's fake adapter asks for a session restart on a model change; no real driver does",
    ),
];

#[derive(Default)]
struct Tally {
    matched: usize,
    differed: usize,
    accepted: usize,
    /// Repeated command ids (decided by `dispatch`) and refusals for a caller's mode limit, which
    /// the recordings do not hold.
    skipped: usize,
    shown: Vec<String>,
}

fn selected() -> Vec<String> {
    match std::env::var("DECISIONS") {
        Ok(types) if !types.is_empty() => types.split(',').map(str::to_owned).collect(),
        _ => TYPES.iter().map(|name| (*name).to_owned()).collect(),
    }
}

fn skipped(case: &Value) -> bool {
    let tag = case["out"]["error"]["tag"].as_str().unwrap_or_default();
    case["replay"] == true || tag.contains("AboveModeLimit") || tag.contains("AboveCeiling")
}

#[tokio::test]
async fn recorded_decisions() {
    let fixture = Fixture::load("decisions").expect("the recording");
    let types = selected();
    let show: usize = std::env::var("DECISIONS_SHOW")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(2);
    let folder = tempfile::tempdir().expect("a folder");
    let mut tallies: BTreeMap<String, Tally> = BTreeMap::new();
    for (index, case) in fixture.cases.iter().enumerate() {
        let kind = case["command"]["type"].as_str().unwrap_or_default();
        if !types.iter().any(|name| name == kind) {
            continue;
        }
        let tally = tallies.entry(kind.to_owned()).or_default();
        if skipped(case) {
            tally.skipped += 1;
            continue;
        }
        let command_id = case["command"]["commandId"].as_str().unwrap_or_default();
        let difference = match fixture.decision(case) {
            Ok(decision) => {
                let store = empty_store(folder.path(), &format!("case{index}"))
                    .await
                    .expect("a store");
                match decide_case(&store, decision).await {
                    Ok(result) => check_decision(case, &result),
                    Err(error) => Some(format!("the state is not loaded: {error:?}")),
                }
            }
            Err(error) => Some(format!("the case is not read: {error}")),
        };
        match difference {
            None => tally.matched += 1,
            Some(_) if ACCEPTED.iter().any(|(id, _)| *id == command_id) => tally.accepted += 1,
            Some(difference) => {
                tally.differed += 1;
                if tally.shown.len() < show {
                    tally.shown.push(format!(
                        "#{index} {command_id} ({})\n{difference}",
                        case["test"].as_str().unwrap_or_default()
                    ));
                }
            }
        }
    }
    let mut report = String::new();
    let mut failed = 0;
    for (kind, tally) in &tallies {
        failed += tally.differed;
        report.push_str(&format!(
            "{kind}: {} of {} match, {} accepted, {} skipped\n",
            tally.matched,
            tally.matched + tally.differed + tally.accepted,
            tally.accepted,
            tally.skipped
        ));
    }
    for tally in tallies.values() {
        for shown in &tally.shown {
            report.push_str("\n");
            report.push_str(shown);
            report.push_str("\n");
        }
    }
    println!("{report}");
    assert_eq!(failed, 0, "{failed} recorded decisions differ");
}
