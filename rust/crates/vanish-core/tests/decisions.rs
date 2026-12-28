//! Replays the recorded decisions. `DECISIONS=a,b` checks only those types, and `DECISIONS_SHOW=n`
//! prints that many differences of each. `DECISIONS_COMPARE=1` also replays every selected
//! case with a fresh migration and compares the results in recording order.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use serde_json::Value;
use vanish_core::store::Store;
use vanish_core::testing::{
    Fixture, check_decision, decide_case, empty_store, folder, in_parallel,
};
use vanish_db::Database;

/// The command types.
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
    "thread.title.regeneration.complete",
    "thread.unarchive",
    "thread.unpin",
    "thread.unsettle",
    "thread.unsnooze",
    "thread.user-input.dismiss",
    "thread.visit",
    "thread.workspace.move",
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
    (
        "command:launch:concurrent",
        "the recorded answer is the receipt of the launch that won; dispatch answers it, not decide",
    ),
    (
        "respond:remember-without-settings-scope",
        "permission scopes are not part of this server",
    ),
    (
        "respond:approval-feedback",
        "the recorded request has no node; the replay gives it one, whose end is one event more",
    ),
    (
        "mcp:680eee61-8ce3-4838-9357-91e12d80bfab",
        "the recorded request has no node; the replay gives it one, whose end is one event more",
    ),
    (
        "command:21",
        "the original reads move requests only, so it writes over another card with the same id; here it is refused",
    ),
    (
        "pr-watch-archive",
        "a watch that ends with the chat's archive is marked, so that it goes on when the chat comes back",
    ),
    (
        "close-used-side-chat",
        "the chat's only message is an unreadable row in the recording and cannot be loaded",
    ),
    (
        "runtime-layer-lifecycle-pr-sync-stale-replacement",
        "it compares the thread's last event, and the recorded state has no event log",
    ),
    (
        "command:stop:laptop",
        "it also closes a card that asks for a link to a machine; no agent here asks for one",
    ),
    (
        "create:thread:native-import-original",
        "it also records the program's own chat; here an import writes that",
    ),
    (
        "create:thread:native-import-replacement",
        "it also records the program's own chat; here an import writes that",
    ),
    (
        "create:thread:duplicate-create",
        "it also records the program's own chat; here an import writes that",
    ),
    (
        "lifecycle-group-off",
        "thread groups are on the page Threads of the settings now, not among the experiments",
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

#[test]
fn recorded_decisions() {
    let fixtures =
        ["decisions", "commands"].map(|name| Fixture::load(name).expect("the recording"));
    let types = selected();
    let show: usize = std::env::var("DECISIONS_SHOW")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(2);
    let mut tallies: BTreeMap<String, Tally> = BTreeMap::new();
    let cases = fixtures
        .iter()
        .flat_map(|fixture| fixture.cases.iter().map(move |case| (fixture, case)));
    let kind = |case: &Value| {
        case["command"]["type"]
            .as_str()
            .unwrap_or_default()
            .to_owned()
    };
    let (skipped, cases): (Vec<_>, Vec<_>) = cases
        .enumerate()
        .filter(|(_, (_, case))| types.contains(&kind(case)))
        .partition(|(_, (_, case))| skipped(case));
    for (_, (_, case)) in skipped {
        tallies.entry(kind(case)).or_default().skipped += 1;
    }
    // The case workers and SQLite's blocking pool do the work. The runtime just dispatches it.
    let start = Instant::now();
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .expect("a runtime");
    let built = start.elapsed();
    let start = Instant::now();
    let dir = folder().expect("a template folder");
    let store = runtime
        .block_on(empty_store(&dir, "template"))
        .expect("a store");
    // Closing checkpoints the WAL, so the one file contains the whole empty schema.
    runtime
        .block_on(store.close())
        .expect("checkpoint the template");
    let template = std::fs::read(dir.join("template.sqlite")).expect("the empty database");
    println!(
        "Runtime {built:?}, migration and template {:?}",
        start.elapsed()
    );

    let replay = |label: &str, template: Option<&[u8]>| {
        let dir = folder().expect("a case folder");
        let start = Instant::now();
        let results = in_parallel(&cases, |(index, (fixture, case))| {
            let opening = Instant::now();
            let path = dir.join(format!("case{index}.sqlite"));
            if let Some(bytes) = template {
                std::fs::write(&path, bytes)?;
            }
            let db = Database::open(path).expect("a case database");
            let store = runtime.block_on(Store::open(db)).expect("a case store");
            let opened = opening.elapsed();
            let deciding = Instant::now();
            let difference = match fixture.decision(case) {
                Err(error) => Some(format!("the case is not read: {error}")),
                Ok(decision) => match runtime.block_on(decide_case(&store, decision)) {
                    Ok(result) => check_decision(case, &result),
                    Err(error) => Some(format!("the state is not loaded: {error:?}")),
                },
            };
            Ok((opened, deciding.elapsed(), difference))
        })
        .expect("replay workers");
        let elapsed = start.elapsed();
        let opened: Duration = results.iter().map(|(open, _, _)| *open).sum();
        let decided: Duration = results.iter().map(|(_, decide, _)| *decide).sum();
        println!(
            "{label} took {elapsed:?} wall time. Worker totals were {opened:?} opening stores and {decided:?} deciding and comparing."
        );
        results
            .into_iter()
            .map(|(_, _, difference)| difference)
            .collect::<Vec<_>>()
    };
    let differences = replay("Template replay", Some(&template));
    assert_eq!(differences.len(), cases.len());
    if std::env::var("DECISIONS_COMPARE").as_deref() == Ok("1") {
        let fresh = replay("Fresh migrations", None);
        assert_eq!(fresh.len(), cases.len());
        for ((index, _), (copied, migrated)) in cases.iter().zip(differences.iter().zip(fresh)) {
            assert_eq!(copied, &migrated, "different result for case #{index}");
        }
    }
    for ((index, (_, case)), difference) in cases.iter().zip(differences) {
        let tally = tallies.entry(kind(case)).or_default();
        let command_id = case["command"]["commandId"].as_str().unwrap_or_default();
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
    let mut total = Tally::default();
    for (kind, tally) in &tallies {
        total.matched += tally.matched;
        total.accepted += tally.accepted;
        total.skipped += tally.skipped;
        total.differed += tally.differed;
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
            report.push('\n');
            report.push_str(shown);
            report.push('\n');
        }
    }
    println!(
        "{} matched, {} accepted, {} skipped, {} differed",
        total.matched, total.accepted, total.skipped, total.differed
    );
    if total.differed != 0 || std::env::var_os("DECISIONS").is_some() {
        println!("{report}");
    }
    assert_eq!(total.differed, 0, "recorded decisions differ");
}
