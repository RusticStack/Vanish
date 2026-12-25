//! The recording loader and the comparison, proved on the recordings. Every case of every file
//! is read into the crate's types and written back; a type that drops or changes a field fails
//! here.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::{BTreeMap, HashSet};

use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use vanish_contracts::{
    ApplicationProjectEvent, OrchestrationV2ShellStreamItem, OrchestrationV2ThreadStreamItem,
};
use vanish_core::model::{
    AttentionItem, AttentionKind, Command, DomainEvent, Effect, EffectCancellation, EffectRequest,
    EffectStatus, EventExt as _, IngestInput, PendingEffect, Records, StoredEvent,
};
use vanish_core::testing::{Fixture, compare, diff, differences, is_placeholder, outbox_snapshot};

/// What the contract types change on the way through, all of it also done by the original when it
/// reads a stored value: decoding defaults and spellings of older rows.
const CONTRACT_CHANGES: [&str; 9] = [
    ".pendingBackgroundTasks: not in the recording: []",
    ".goal: not in the recording: null",
    ".contextUsage: not in the recording: null",
    ".nativeMetadata: not in the recording: null",
    ".progress: missing, expected null",
    ".source.kind: expected \"subagent\", got \"background_task\"",
    ".source.kind: expected \"command\", got \"background_command\"",
    ".source.work: not in the recording: \"subagent\"",
    ".linkedPullRequest.host: missing, expected \"github.com\"",
];

/// What some recorded tests fed in on purpose: a field no schema has, and untrimmed text.
const TEST_EXTRAS: [&str; 3] = [
    "$.payload.openedAt: missing",
    "$.event.node.extra: missing",
    "$.event.node.nativeItemRef.nativeId: expected \"  call-1  \"",
];

/// The differences that are neither.
fn unexplained(recorded: &Value, written: &Value, ignored: &[&str]) -> Option<String> {
    let lines: Vec<String> = differences(recorded, written, ignored)
        .into_iter()
        .filter(|line| !CONTRACT_CHANGES.iter().any(|known| line.ends_with(known)))
        .filter(|line| !TEST_EXTRAS.iter().any(|known| line.starts_with(known)))
        .take(8)
        .collect();
    (!lines.is_empty()).then(|| lines.join("\n"))
}

/// Failures of one kind, the first of each shown.
#[derive(Default)]
struct Failures(BTreeMap<String, (usize, String)>);

impl Failures {
    fn add(&mut self, kind: impl Into<String>, detail: impl FnOnce() -> String) {
        self.0
            .entry(kind.into())
            .and_modify(|entry| entry.0 += 1)
            .or_insert_with(|| (1, detail()));
    }

    fn check<T: DeserializeOwned + Serialize>(&mut self, recorded: &Value, kind: &str) {
        self.check_ignoring::<T>(recorded, kind, &[]);
    }

    fn check_ignoring<T: DeserializeOwned + Serialize>(
        &mut self,
        recorded: &Value,
        kind: &str,
        ignored: &[&str],
    ) {
        match T::deserialize(recorded) {
            Ok(value) => {
                let written = serde_json::to_value(&value).unwrap();
                if let Some(difference) = unexplained(recorded, &written, ignored) {
                    self.add(format!("{kind} is written back differently"), || difference);
                }
            }
            Err(error) => self.add(format!("{kind} is not read"), || {
                format!("{error}: {:.600}", recorded.to_string())
            }),
        }
    }

    fn assert_none(&self) {
        let lines: Vec<String> = self
            .0
            .iter()
            .map(|(kind, (count, detail))| format!("== {kind} ({count}x)\n{detail}"))
            .collect();
        assert!(lines.is_empty(), "\n{}", lines.join("\n"));
    }
}

fn each(value: &Value) -> impl Iterator<Item = &Value> {
    value.as_array().into_iter().flatten()
}

/// Every state row of every case, once, read into its type and written back.
fn check_state_rows(fixture: &Fixture, failures: &mut Failures) {
    let mut seen = HashSet::new();
    for case in &fixture.cases {
        for id in each(&case["state"]) {
            if !seen.insert(id.as_u64()) {
                continue;
            }
            let (table, row) = fixture.row(id).unwrap();
            if is_placeholder(row) {
                continue;
            }
            let records = match fixture.state(&Value::Array(vec![id.clone()])) {
                Ok(records) => records,
                Err(error) => {
                    failures.add(format!("state row of {table} is not read"), || {
                        error.to_string()
                    });
                    continue;
                }
            };
            // Rows with the original's columns are converted, not copied.
            if matches!(table, "effect_outbox" | "projection_projects") {
                continue;
            }
            for written in written(&records) {
                if let Some(difference) = unexplained(row, &written, &[]) {
                    failures.add(
                        format!("state row of {table} is written back differently"),
                        || difference,
                    );
                }
            }
        }
    }
}

/// The records of `records` that are contract values, as JSON.
fn written(records: &Records) -> Vec<Value> {
    fn all<T: Serialize>(items: &[T]) -> impl Iterator<Item = Value> {
        items.iter().map(|item| serde_json::to_value(item).unwrap())
    }
    all(&records.threads)
        .chain(all(&records.runs))
        .chain(all(&records.run_attempts))
        .chain(all(&records.nodes))
        .chain(all(&records.subagents))
        .chain(all(&records.provider_sessions))
        .chain(all(&records.session_bindings))
        .chain(all(&records.provider_threads))
        .chain(all(&records.provider_turns))
        .chain(all(&records.runtime_requests))
        .chain(all(&records.messages))
        .chain(all(&records.plans))
        .chain(all(&records.turn_items))
        .chain(all(&records.turn_item_positions))
        .chain(all(&records.checkpoint_scopes))
        .chain(all(&records.checkpoints))
        .chain(all(&records.context_handoffs))
        .chain(all(&records.context_transfers))
        .collect()
}

#[test]
fn decisions_load() {
    let fixture = Fixture::load("decisions").unwrap();
    let mut failures = Failures::default();
    check_state_rows(&fixture, &mut failures);
    for case in &fixture.cases {
        if let Err(error) = fixture.decision(case) {
            failures.add("case does not load", || error.to_string());
        }
        let command = &case["command"];
        let kind = command["type"].as_str().unwrap();
        failures.check::<Command>(command, &format!("command {kind}"));
        if let Ok(read) = serde_json::from_value::<Command>(command.clone()) {
            assert_eq!(read.type_name(), kind);
            assert_eq!(
                read.command_id().as_str(),
                command["commandId"].as_str().unwrap()
            );
        }
        for event in each(&case["out"]["events"]) {
            failures.check::<DomainEvent>(event, "out event");
        }
        for rewritten in each(&case["out"]["rewritten"]) {
            failures.check::<DomainEvent>(&rewritten["event"], "rewritten event");
        }
        for effect in each(&case["out"]["effects"]) {
            failures.check::<PendingEffect>(effect, "out effect");
        }
        if !case["out"]["cancelEffects"].is_null() {
            failures.check::<EffectCancellation>(&case["out"]["cancelEffects"], "cancellation");
        }
    }
    failures.assert_none();
}

#[test]
fn writes_load() {
    let fixture = Fixture::load("writes").unwrap();
    let mut failures = Failures::default();
    check_state_rows(&fixture, &mut failures);
    for case in &fixture.cases {
        for event in each(&case["events"]) {
            failures.check::<DomainEvent>(event, "event");
        }
        for effect in each(&case["effects"]) {
            failures.check::<PendingEffect>(effect, "effect");
        }
        if !case["cancelEffects"].is_null() {
            failures.check::<EffectCancellation>(&case["cancelEffects"], "cancellation");
        }
    }
    failures.assert_none();
}

#[test]
fn ingest_loads() {
    let fixture = Fixture::load("ingest").unwrap();
    let mut failures = Failures::default();
    check_state_rows(&fixture, &mut failures);
    for case in &fixture.cases {
        let kind = case["input"]["event"]["type"].as_str().unwrap();
        failures.check::<IngestInput>(&case["input"], &format!("update {kind}"));
        for stored in each(&case["out"]["stored"]) {
            failures.check::<StoredEvent>(stored, "stored event");
        }
    }
    failures.assert_none();
}

#[test]
fn execute_loads() {
    let fixture = Fixture::load("execute").unwrap();
    let mut failures = Failures::default();
    for case in &fixture.cases {
        // There is no lease here: one process owns the database.
        failures.check_ignoring::<Effect>(&case["effect"], "effect", &["leaseOwner"]);
        // Of the commands an effect sent, only type and id were recorded.
        for command in each(&case["commands"]) {
            assert!(command["type"].is_string() && command["commandId"].is_string());
        }
    }
    failures.assert_none();
}

#[test]
fn outbox_loads() {
    let fixture = Fixture::load("outbox").unwrap();
    let mut failures = Failures::default();
    let mut seen = HashSet::new();
    for case in &fixture.cases {
        for op in each(&case["ops"]) {
            for id in each(&op["table"]) {
                if !seen.insert(id.as_u64()) {
                    continue;
                }
                let (_, row) = fixture.row(id).unwrap();
                let row = outbox_snapshot(row).unwrap();
                // One test plants a type no build knows: the claim must fail it.
                if row["request"]["type"] != "future.effect" {
                    failures.check::<EffectRequest>(&row["request"], "outbox request");
                }
                failures.check::<EffectStatus>(&row["status"], "outbox status");
            }
        }
    }
    assert!(!seen.is_empty());
    failures.assert_none();
}

#[test]
fn projections_load() {
    let fixture = Fixture::load("projections").unwrap();
    let mut failures = Failures::default();
    for case in &fixture.cases {
        for batch in each(&case["batches"]) {
            for event in each(&batch["events"]) {
                failures.check::<StoredEvent>(event, "stored event");
            }
            for event in each(&batch["project"]) {
                failures.check::<ApplicationProjectEvent>(event, "project event");
            }
        }
    }
    failures.assert_none();
}

#[test]
fn streams_load() {
    let fixture = Fixture::load("streams").unwrap();
    let mut failures = Failures::default();
    for case in &fixture.cases {
        for subscription in each(&case["subscriptions"]) {
            let shell = subscription["name"].as_str().unwrap().starts_with("shell");
            for item in each(&subscription["items"]) {
                // How a subscription failed, not a wire item.
                if !item["failed"].is_null() {
                    continue;
                }
                if shell {
                    failures.check::<OrchestrationV2ShellStreamItem>(item, "shell item");
                } else {
                    failures.check::<OrchestrationV2ThreadStreamItem>(item, "thread item");
                }
            }
        }
    }
    failures.assert_none();
}

/// A database keeps what a version wrote: an event with members that went since reads without them,
/// and the two kinds of a chat's change that nothing writes any more are still known.
#[test]
fn a_stored_event_reads_without_what_went_and_keeps_its_kind() {
    let fixture = Fixture::load("decisions").unwrap();
    let read = |event: &Value| serde_json::from_value::<DomainEvent>(event.clone()).unwrap();
    let mut kinds = HashSet::new();
    for case in &fixture.cases {
        for event in each(&case["out"]["events"]) {
            let mut older = event.clone();
            older["rawEventId"] = "raw:1".into();
            for name in ["deferredWork", "linkOrigin", "tags", "toolOverrides"] {
                older["payload"][name] = json!({ "kept": true });
            }
            assert_eq!(read(&older), read(event));
            assert_eq!(read(&older).event_type(), event["type"]);
            if event["type"] == "thread.archived" {
                for kind in ["thread.issue-synced", "thread.tool-overrides-updated"] {
                    older["type"] = kind.into();
                    assert_eq!(read(&older).event_type(), kind);
                    kinds.insert(kind);
                }
            }
        }
    }
    assert_eq!(kinds.len(), 2);
}

#[test]
fn a_recording_compares_with_a_result() {
    let fixture = Fixture::load("decisions").unwrap();
    let case = fixture
        .cases
        .iter()
        .find(|case| each(&case["out"]["events"]).count() > 1)
        .unwrap();
    let events: Vec<DomainEvent> = serde_json::from_value(case["out"]["events"].clone()).unwrap();
    assert_eq!(compare(&case["out"]["events"], &events, &[]), None);
    let shown = compare(&case["out"]["events"], &events[1..].to_vec(), &[]).unwrap();
    assert!(shown.starts_with("$: expected "), "{shown}");
}

#[test]
fn differences_name_their_place() {
    let recorded = serde_json::json!({"events": [{"status": "queued", "ordinal": 1}]});
    let result = serde_json::json!({"events": [{"status": "running", "ordinal": 1.0, "x": 2}]});
    assert_eq!(
        diff(&recorded, &result, &[]).unwrap(),
        "$.events[0].status: expected \"queued\", got \"running\"\n\
         $.events[0].x: not in the recording: 2"
    );
    assert_eq!(diff(&recorded, &recorded, &[]), None);
}

#[test]
fn attention_items_on_the_wire() {
    let item = AttentionItem::Attention {
        sequence: 7,
        thread_id: vanish_contracts::ThreadId::new("thread-1").unwrap(),
        title: "Title".to_owned(),
        attention: AttentionKind::Cleared,
        text: String::new(),
        origin: None,
        origin_id: None,
        clears: Some(4),
    };
    assert_eq!(
        serde_json::to_value(item).unwrap(),
        serde_json::json!({
            "kind": "attention", "sequence": 7, "threadId": "thread-1", "title": "Title",
            "attention": "cleared", "text": "", "clears": 4,
        })
    );
}
