//! Can each command type be replayed from its recorded state? For every type, at least one
//! accepted case must load with no row missing: everything the command names, everything its
//! rows point to, and everything its events change is in the state (or is made by the case).
//!
//! A state is a dump of the whole database the test had. So a row that is not there was not
//! there in TypeScript either: what these checks find is what the tests never stored, and a
//! replay must get the recorded result without it. Never in a state: receipts and the event log.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;
use vanish_core::testing::{DecisionCase, Fixture};

/// No recording at all (`tests/record/README.md`); 67 of 76 types have one.
const NEVER_RECORDED: [&str; 9] = [
    "handoff_request.record",
    "notification.delivery.accept",
    "queued-run.reorder",
    "runtime-request.delivery.fail",
    "subagent.stop",
    "thread.interrupt.unresponsive",
    "thread.merge_back",
    "thread.pin.reorder",
    "thread.unpin",
];

/// Types whose every accepted case points to a row its test never stored (a project apart).
const INCOMPLETE: [&str; 5] = [
    // Each has a seeded run whose user message was never stored.
    "delegated_task.remote.start",
    "delegated_task.remote.stop",
    "link_request.record",
    "secret_request.record",
    "thread.pin",
];

/// Types whose every otherwise complete case has a thread without its project row.
const WITHOUT_PROJECT: [&str; 39] = [
    "checkpoint.rollback.fail",
    "delegated_task.completion-delivery.acknowledge",
    "delegated_task.completion-delivery.dispose",
    "delegated_task.remote.complete",
    "delegated_task.remote.request",
    "delegated_task.request",
    "delegated_task.wake-policy",
    "prepared-run.fail",
    "prepared-run.progress",
    "provider-session.detach",
    "provider.switch",
    "queue.resume",
    "queued-message.promote-to-steer",
    "queued-run.edit",
    "queued-run.start",
    "thread.active.reorder",
    "thread.auto-settle.set",
    "thread.background-work.settle",
    "thread.created.record",
    "thread.handoff.update",
    "thread.interaction-mode.set",
    "thread.issue.link",
    "thread.issue.unlink",
    "thread.mark-unread",
    "thread.model-selection.set",
    "thread.pull-request-link.sync",
    "thread.pull-request-watch.checks-reopen",
    "thread.pull-request-watch.sync",
    "thread.pull-request.unlink",
    "thread.pull-request.watch",
    "thread.runtime-mode.set",
    "thread.settle",
    "thread.tag.set",
    "thread.tool-overrides.set",
    "thread.unarchive",
    "thread.unsettle",
    "thread.unsnooze",
    "thread.user-input.dismiss",
    "thread.visit",
];

fn each(value: &Value) -> impl Iterator<Item = &Value> {
    value.as_array().into_iter().flatten()
}

/// The ids of each kind, by the name of the field that points to them.
#[derive(Default)]
struct Ids(BTreeMap<&'static str, BTreeSet<String>>);

impl Ids {
    fn add(&mut self, kind: &'static str, id: &Value) {
        if let Some(id) = id.as_str() {
            self.0.entry(kind).or_default().insert(id.to_owned());
        }
    }

    fn has(&self, kind: &'static str, id: &str) -> bool {
        self.0.get(kind).is_some_and(|ids| ids.contains(id))
    }
}

fn json<T: serde::Serialize>(items: &[T]) -> Vec<Value> {
    items
        .iter()
        .map(|item| serde_json::to_value(item).unwrap())
        .collect()
}

/// What an event of this type creates or changes, as an id kind.
fn kind_of_event(event_type: &str) -> Option<&'static str> {
    Some(match event_type.split_once('.')?.0 {
        "thread" => "thread",
        "run" => "run",
        "run-attempt" => "attempt",
        "node" => "node",
        "provider-thread" => "providerThread",
        "provider-turn" => "providerTurn",
        "provider-session" => "providerSession",
        "runtime-request" => "request",
        "message" => "message",
        "turn-item" => "turnItem",
        "context-transfer" => "transfer",
        _ => return None,
    })
}

/// The id kind a command field of this name points to.
fn kind_of_field(field: &str) -> Option<&'static str> {
    let lower = field.to_ascii_lowercase();
    [
        ("providerthreadid", "providerThread"),
        ("providerturnid", "providerTurn"),
        ("providersessionid", "providerSession"),
        ("threadid", "thread"),
        ("runid", "run"),
        ("messageid", "message"),
        ("requestid", "request"),
        ("projectid", "project"),
    ]
    .into_iter()
    .find(|(suffix, _)| lower.ends_with(suffix))
    .map(|(_, kind)| kind)
}

/// A field of a row that points to another row, and the kind it points to.
type Link = (&'static str, &'static str);

fn missing_rows(fixture: &Fixture, case: &Value) -> Vec<String> {
    let DecisionCase { state, facts, .. } = match fixture.decision(case) {
        Ok(decision) => decision,
        Err(error) => return vec![error.to_string()],
    };
    let mut have = Ids::default();
    for (kind, rows) in [
        ("thread", json(&state.threads)),
        ("run", json(&state.runs)),
        ("attempt", json(&state.run_attempts)),
        ("node", json(&state.nodes)),
        ("providerThread", json(&state.provider_threads)),
        ("providerTurn", json(&state.provider_turns)),
        ("providerSession", json(&state.provider_sessions)),
        ("request", json(&state.runtime_requests)),
        ("message", json(&state.messages)),
        ("turnItem", json(&state.turn_items)),
        ("transfer", json(&state.context_transfers)),
    ] {
        for row in rows {
            have.add(kind, &row["id"]);
        }
    }
    for project in &state.projects {
        have.add("project", &Value::from(project.project_id.as_str()));
    }
    for session in facts.sessions.keys() {
        have.add("providerSession", &Value::from(session.as_str()));
    }

    let mut missing = Vec::new();
    // What the case's own events make. Changing a thread, run or attempt needs its row first.
    let mut made = Ids::default();
    for event in each(&case["out"]["events"]) {
        let event_type = event["type"].as_str().unwrap();
        let Some(kind) = kind_of_event(event_type) else {
            continue;
        };
        let Some(id) = event["payload"]["id"].as_str() else {
            continue;
        };
        let changes =
            matches!(kind, "thread" | "run" | "attempt") && !event_type.ends_with(".created");
        if changes && !have.has(kind, id) && !made.has(kind, id) {
            missing.push(format!(
                "{event_type} changes {kind} {id}, which has no row"
            ));
        }
        made.add(kind, &event["payload"]["id"]);
    }

    let command = &case["command"];
    let creates_thread = command["type"] == "thread.create";
    for (field, value) in command.as_object().unwrap() {
        let (Some(kind), Some(id)) = (kind_of_field(field), value.as_str()) else {
            continue;
        };
        // In these two, `requestId` is the id of an earlier command, not a runtime request.
        let earlier_command = field == "requestId"
            && (command["type"] == "checkpoint.rollback.fail"
                || command["type"] == "thread.title.regeneration.complete");
        if field == "commandId" || earlier_command || (creates_thread && field == "threadId") {
            continue;
        }
        if !have.has(kind, id) && !made.has(kind, id) {
            missing.push(format!("the command's {field} {id} has no row"));
        }
    }

    let thread_fields: &[Link] = &[
        ("activeProviderThreadId", "providerThread"),
        ("projectId", "project"),
    ];
    let run_fields: &[Link] = &[
        ("threadId", "thread"),
        ("providerThreadId", "providerThread"),
        ("activeAttemptId", "attempt"),
        ("rootNodeId", "node"),
        ("userMessageId", "message"),
    ];
    for (name, rows, fields) in [
        ("run", json(&state.runs), run_fields),
        ("thread", json(&state.threads), thread_fields),
    ] {
        for row in rows {
            for &(field, kind) in fields {
                if let Some(id) = row[field].as_str()
                    && !have.has(kind, id)
                {
                    missing.push(format!("{name} {} points to {field} {id}", row["id"]));
                }
            }
        }
    }
    missing
}

/// A missing project row is listed apart: the tests rarely make one.
fn is_project(gap: &str) -> bool {
    gap.contains(" points to projectId ") || gap.starts_with("the command's projectId ")
}

/// The best case of one type.
#[derive(Default)]
struct Best {
    /// Gaps other than projects of the case with the fewest, `None` before the first case.
    gaps: Option<Vec<String>>,
    /// Some case with no gap at all.
    with_projects: bool,
}

#[test]
fn every_recorded_command_type_has_a_case_that_loads_completely() {
    let fixture = Fixture::load("decisions").unwrap();
    let mut types: BTreeMap<String, Best> = BTreeMap::new();
    for case in &fixture.cases {
        let kind = case["command"]["type"].as_str().unwrap().to_owned();
        let best = types.entry(kind).or_default();
        // A repeated command id needs its receipt, which no state holds.
        if best.with_projects || case["replay"] == true || case["out"]["receipt"] == "rejected" {
            continue;
        }
        let missing = missing_rows(&fixture, case);
        best.with_projects |= missing.is_empty();
        let gaps: Vec<String> = missing.into_iter().filter(|gap| !is_project(gap)).collect();
        if best
            .gaps
            .as_ref()
            .is_none_or(|fewest| gaps.len() < fewest.len())
        {
            best.gaps = Some(gaps);
        }
    }
    let incomplete: Vec<&str> = types
        .iter()
        .filter(|(_, best)| best.gaps.as_ref().is_none_or(|gaps| !gaps.is_empty()))
        .map(|(kind, _)| kind.as_str())
        .collect();
    let without_project: Vec<&str> = types
        .iter()
        .filter(|(kind, best)| !best.with_projects && !incomplete.contains(&kind.as_str()))
        .map(|(kind, _)| kind.as_str())
        .collect();
    for kind in &incomplete {
        println!("{kind}: {:?}", types[*kind].gaps);
    }
    println!("without a project row: {without_project:?}");
    assert_eq!(types.len(), 67);
    assert!(NEVER_RECORDED.iter().all(|kind| !types.contains_key(*kind)));
    assert_eq!(incomplete, INCOMPLETE, "see the list above");
    assert_eq!(without_project, WITHOUT_PROJECT, "see the list above");
}
