//! Where the card of a new worktree stands, case by case as the web app's own test has it
//! (`MessagesTimeline.logic.test.ts`, "keeps the working header in place across worktree setup handoff").

#![allow(clippy::unwrap_used, clippy::panic)]

mod common;

use std::sync::Arc;

use serde_json::{Value, json};
use vanish_contracts::WorktreeSetupSnapshot;
use vanish_timeline::*;

const START: &str = "2026-01-01T00:00:00.000Z";

/// Items and runs of a recording, to be filled with what a case needs.
struct Templates {
    user: Value,
    answer: Value,
    run: Value,
}

impl Templates {
    fn new() -> Self {
        let (cases, _) = common::cases();
        let of_type = |kind: &str| {
            let items = cases
                .iter()
                .flat_map(|case| case.projection["visibleTurnItems"].as_array().unwrap());
            items
                .into_iter()
                .find(|item| item["item"]["type"] == kind)
                .unwrap()
                .clone()
        };
        Self {
            user: of_type("user_message"),
            answer: of_type("assistant_message"),
            run: cases[0].projection["runs"][0].clone(),
        }
    }

    fn item(template: &Value, id: &str, run: Option<&str>, ordinal: u64, at: &str) -> Value {
        let mut item = template.clone();
        item["sourceItemId"] = id.into();
        item["visibility"] = "local".into();
        let inner = &mut item["item"];
        inner["id"] = id.into();
        inner["messageId"] = id.into();
        inner["runId"] = run.into();
        inner["ordinal"] = ordinal.into();
        inner["status"] = "completed".into();
        for key in ["startedAt", "updatedAt", "completedAt"] {
            inner[key] = at.into();
        }
        item
    }

    fn user(&self, id: &str, ordinal: u64, at: &str) -> Value {
        let mut item = Self::item(&self.user, id, None, ordinal, at);
        item["item"]["text"] = "Build it".into();
        item["item"]["inputIntent"] = "turn_start".into();
        item
    }

    fn answer(&self, id: &str, run: &str, ordinal: u64, at: &str, streaming: bool) -> Value {
        let mut item = Self::item(&self.answer, id, Some(run), ordinal, at);
        item["item"]["text"] = "On it".into();
        item["item"]["streaming"] = streaming.into();
        if streaming {
            item["item"]["status"] = "running".into();
            item["item"]["completedAt"] = Value::Null;
        }
        item
    }

    fn run(&self, id: &str, status: &str, started: &str, completed: Option<&str>) -> Value {
        let mut run = self.run.clone();
        run["id"] = id.into();
        run["status"] = status.into();
        run["requestedAt"] = START.into();
        run["startedAt"] = started.into();
        run["workStartedAt"] = Value::Null;
        run["completedAt"] = completed.into();
        run
    }
}

fn stage(id: &str, status: &str) -> Value {
    let ended = (status != "running").then_some("2026-01-01T00:00:11.000Z");
    json!({
        "id": id, "status": status, "startedAt": "2026-01-01T00:00:10.000Z", "endedAt": ended,
        "percent": null, "detail": null, "tail": [],
    })
}

fn setup(phase: &str, ended: Option<&str>, stages: &[Value]) -> WorktreeSetupSnapshot {
    let setup = json!({
        "threadId": "thread-setup", "phase": phase, "startedAt": START, "endedAt": ended,
        "branch": "feature", "baseRef": "main", "worktreePath": null, "setupScript": null,
        "stages": stages, "error": null, "sequence": 3,
    });
    serde_json::from_value(setup).unwrap()
}

/// The kinds of the rows; a message by its id, the card with whether it is embedded.
fn rows(
    items: &[Value],
    runs: &[Value],
    setup: WorktreeSetupSnapshot,
    sending: bool,
    zen: bool,
) -> Vec<String> {
    let mut timeline = Timeline::new(Settings {
        tool_call_visibility: if zen {
            ToolCallVisibility::Zen
        } else {
            ToolCallVisibility::ShowAll
        },
        ..Settings::default()
    })
    .unwrap();
    timeline.set_client(ClientState {
        sending,
        send_started_at: sending.then_some(1_767_225_600_000),
        worktree_setup: Some(Arc::new(setup)),
        ..ClientState::default()
    });
    timeline.load(
        items
            .iter()
            .map(|item| serde_json::from_value(item.clone()).unwrap())
            .collect(),
        ChatContext {
            runs: runs
                .iter()
                .map(|run| serde_json::from_value(run.clone()).unwrap())
                .collect(),
            ..ChatContext::default()
        },
    );
    let name = |row: &Arc<Row>| match &row.kind {
        RowKind::Message(message) => message.source.source_item_id.as_str().to_owned(),
        RowKind::WorktreeSetup(card) if card.embedded => "setup, embedded".to_owned(),
        RowKind::WorktreeSetup(_) => "setup".to_owned(),
        RowKind::Working(_) => "working".to_owned(),
        kind => format!("{kind:?}")
            .split(['(', ' '])
            .next()
            .unwrap()
            .to_lowercase(),
    };
    timeline.rows().iter().map(name).collect()
}

#[test]
fn before_the_agent_starts_the_card_follows_the_working_line() {
    let templates = Templates::new();
    let user = templates.user("user-1", 1, START);
    assert_eq!(
        rows(&[], &[], setup("running", None, &[]), true, false),
        ["working", "setup"]
    );

    // The agent has the prompt, but its turn has not begun.
    let handing_over = [stage("setup-script", "running"), stage("agent", "done")];
    let found = rows(
        std::slice::from_ref(&user),
        &[],
        setup("running", None, &handing_over),
        true,
        false,
    );
    assert_eq!(found, ["user-1", "working", "setup"]);
    let done = [stage("setup-script", "done"), stage("agent", "done")];
    let found = rows(&[user], &[], setup("done", None, &done), true, false);
    assert_eq!(found, ["user-1", "working", "setup"]);
}

#[test]
fn a_failed_setup_stays_under_the_prompt() {
    let templates = Templates::new();
    let user = templates.user("user-1", 1, START);
    let answer = templates.answer("assistant-1", "turn-1", 2, "2026-01-01T00:00:30.000Z", true);
    let found = rows(
        &[user, answer],
        &[],
        setup("failed", None, &[]),
        true,
        false,
    );
    assert_eq!(found, ["user-1", "setup", "working", "assistant-1"]);
}

#[test]
fn a_working_turn_takes_the_place_of_the_card() {
    let templates = Templates::new();
    let user = templates.user("user-1", 1, START);
    let run = templates.run("turn-1", "running", "2026-01-01T00:00:11.000Z", None);
    for script in ["running", "done"] {
        let stages = [stage("setup-script", script), stage("agent", "done")];
        let found = rows(
            std::slice::from_ref(&user),
            std::slice::from_ref(&run),
            setup("running", None, &stages),
            false,
            false,
        );
        assert_eq!(found, ["user-1", "working", "thinking"], "script {script}");
    }
    // Once the turn is over the script that still runs has its card again.
    let over = templates.run(
        "turn-1",
        "completed",
        "2026-01-01T00:00:11.000Z",
        Some("2026-01-01T00:00:20.000Z"),
    );
    let stages = [stage("setup-script", "running"), stage("agent", "done")];
    let found = rows(
        &[user],
        &[over],
        setup("running", None, &stages),
        false,
        false,
    );
    assert_eq!(found, ["user-1", "setup, embedded"]);
}

#[test]
fn a_setup_that_ended_late_stands_after_the_turn_it_ended_in() {
    let templates = Templates::new();
    let items = [
        templates.user("user-1", 1, START),
        templates.answer(
            "assistant-1",
            "turn-1",
            2,
            "2026-01-01T00:00:30.000Z",
            false,
        ),
        templates.user("user-2", 3, "2026-01-01T00:01:00.000Z"),
        templates.answer(
            "assistant-2",
            "turn-2",
            4,
            "2026-01-01T00:01:20.000Z",
            false,
        ),
    ];
    let run = templates.run(
        "turn-2",
        "completed",
        "2026-01-01T00:01:10.000Z",
        Some("2026-01-01T00:01:30.000Z"),
    );
    let stages = [stage("setup-script", "failed"), stage("agent", "done")];
    let order = |ended: &str| {
        let mut found = rows(
            &items,
            std::slice::from_ref(&run),
            setup("done", Some(ended), &stages),
            false,
            false,
        );
        found.retain(|row| {
            row.starts_with("user") || row.starts_with("assistant-") || row.starts_with("setup")
        });
        found
    };
    assert_eq!(
        order("2026-01-01T00:02:00.000Z"),
        [
            "user-1",
            "assistant-1",
            "user-2",
            "assistant-2",
            "setup, embedded"
        ]
    );
    assert_eq!(
        order("2026-01-01T00:00:40.000Z"),
        [
            "user-1",
            "setup, embedded",
            "assistant-1",
            "user-2",
            "assistant-2"
        ]
    );
}
