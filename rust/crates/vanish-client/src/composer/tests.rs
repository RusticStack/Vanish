//! The composer's reading of a chat, on a recorded one that each test changes where it matters.

use std::collections::HashMap;
use std::sync::Arc;

use serde_json::{Value, json};
use vanish_contracts::{
    DateTimeUtc, OrchestrationV2RunModes, ProviderInteractionMode, RuntimeMode,
};

use super::context::shown_part;
use super::visible_text::visible_text;
use super::*;
use crate::chat::ChatData;
use crate::shell::Threads;
use crate::{ChatKey, ChatSnapshot, ServerConfig, ServerKey, SyncStatus};

const FIRST: usize = 0;
const LAST: usize = 1;

fn projection() -> Value {
    serde_json::from_str(include_str!("../../tests/fixtures/thread-projection.json")).unwrap()
}

fn config() -> Value {
    serde_json::from_str(include_str!("../../tests/fixtures/server-config.json")).unwrap()
}

fn data(projection: Value) -> ChatData {
    ChatData::from_projection(serde_json::from_value(projection).unwrap())
}

fn server(config: Value) -> ServerConfig {
    serde_json::from_value(config).unwrap()
}

#[test]
fn the_destination_distinguishes_import_dispatch_and_provider_start() {
    let mut view = projection();
    view["thread"]["id"] = json!("thread:import:example");
    view["thread"]["importedTurn"] = json!({
        "sender": { "environmentId": "home", "threadId": "source", "title": "Work" },
        "text": "Finish the task.", "instanceId": "codex"
    });
    let shown = |view: &Value| notices(Some(&data(view.clone())), None, None, "away", 0).0;
    assert_eq!(shown(&view)[0].title, "Imported");
    view["thread"]["importedTurn"]["problem"] = json!("Sign in first.");
    assert!(shown(&view)[0].actions.is_empty());
    let target = json!({
        "environmentId":"away", "driver":"codex", "instanceId":"codex", "identity":"approved",
        "label":"Work", "model":"example", "modelAvailable":true,
        "runtimeMode":"full-access", "interactionMode":"default",
    });
    view["thread"]["importedTurn"]["target"] = target.clone();
    view["thread"]["importedTurn"]["worktreePath"] = json!("checkout");
    view["thread"]["worktreePath"] = json!("other");
    assert!(shown(&view)[0].actions.is_empty());
    view["thread"]["worktreePath"] = json!("checkout");
    let problem = &shown(&view)[0];
    assert_eq!(problem.actions[0].0.name(), "retry-import");
    assert_eq!(
        problem.detail,
        Detail::Text("Sign in first.\n\nFinish the task.".into())
    );
    view["thread"]
        .as_object_mut()
        .unwrap()
        .remove("importedTurn");
    view["runs"][LAST]["userMessageId"] = json!("thread:import:example:continue");
    for (status, title) in [
        ("queued", "First turn queued"),
        ("starting", "First turn queued"),
        ("running", "First turn running"),
        ("failed", "First turn needs attention"),
    ] {
        view["runs"][LAST]["status"] = json!(status);
        assert_eq!(shown(&view)[0].title, title);
    }
    view["runs"][LAST]["importDestination"] =
        json!({ "target": target, "worktreePath":"checkout" });
    view["runs"][LAST]["startedAt"] = Value::Null;
    assert_eq!(shown(&view)[0].actions[0].0.name(), "resume");
    view["runs"][LAST]["status"] = json!("completed");
    assert!(shown(&view).is_empty());
}

fn snapshot(projection: Value) -> ChatSnapshot {
    ChatSnapshot {
        key: ChatKey::new(ServerKey::new("here"), "chat"),
        status: SyncStatus::Live,
        error: None,
        data: Some(Arc::new(data(projection))),
        has_more_history: false,
        loading_history: false,
        history_error: None,
        pending: Arc::default(),
    }
}

fn at(text: &str) -> i64 {
    DateTimeUtc::parse(text).unwrap().epoch_millis()
}

fn running(projection: &mut Value) {
    let run = &mut projection["runs"][LAST];
    run["status"] = "running".into();
    run["completedAt"] = Value::Null;
}

/// A turn item of the last run, made from what the recording has and the fields given.
fn item(projection: &mut Value, id: &str, fields: Value) {
    let run = projection["runs"][LAST].clone();
    let mut item = json!({
        "id": id,
        "threadId": run["threadId"],
        "runId": run["id"],
        "nodeId": run["rootNodeId"],
        "providerThreadId": run["providerThreadId"],
        "providerTurnId": null,
        "nativeItemRef": null,
        "parentItemId": null,
        "ordinal": 9_000_000,
        "status": "completed",
        "title": null,
        "startedAt": "2026-12-23T20:33:00.000Z",
        "completedAt": null,
        "updatedAt": "2026-12-23T20:33:00.000Z",
    });
    for (key, value) in fields.as_object().unwrap() {
        item[key] = value.clone();
    }
    projection["turnItems"].as_array_mut().unwrap().push(item);
}

fn wait_in_line(projection: &mut Value, id: &str, place: u64, text: &str) {
    let mut run = projection["runs"][LAST].clone();
    let mut message = projection["messages"][0].clone();
    message["id"] = format!("message-{id}").into();
    message["runId"] = id.into();
    message["text"] = text.into();
    run["id"] = id.into();
    run["ordinal"] = (place + 10).into();
    run["queuePosition"] = place.into();
    run["status"] = "queued".into();
    run["userMessageId"] = message["id"].clone();
    run["startedAt"] = Value::Null;
    run["completedAt"] = Value::Null;
    run["activeAttemptId"] = Value::Null;
    projection["runs"].as_array_mut().unwrap().push(run);
    projection["messages"].as_array_mut().unwrap().push(message);
}

fn ask(projection: &mut Value, id: &str, kind: &str, capability: Value) {
    let node = projection["runs"][LAST]["rootNodeId"].clone();
    let request = json!({
        "id": id,
        "nodeId": node,
        "providerTurnId": null,
        "nativeRequestRef": null,
        "kind": kind,
        "status": "pending",
        "responseCapability": capability,
        "createdAt": "2026-12-23T20:33:00.000Z",
        "resolvedAt": null,
    });
    projection["runtimeRequests"]
        .as_array_mut()
        .unwrap()
        .push(request);
}

fn live() -> Value {
    json!({ "type": "live", "providerSessionId": "session" })
}

/// The recorded chat with a working Claude account in place of the replayed agent.
fn claude(config: &mut Value) -> &mut Value {
    let provider = &mut config["providers"][1];
    provider["enabled"] = true.into();
    provider["installed"] = true.into();
    provider["status"] = "ready".into();
    provider["auth"] = json!({ "status": "authenticated" });
    provider
}

fn chosen(instance: &str, model: &str) -> Selection {
    Selection {
        instance: instance.to_owned(),
        model: model.to_owned(),
        options: Vec::new(),
    }
}

#[test]
fn a_finished_chat_rests_and_a_running_turn_takes_messages() {
    let (rests, _) = turn(&snapshot(projection()), None, None, 0);
    assert_eq!(rests, Turn::default());

    let mut works = projection();
    running(&mut works);
    let (works, next) = turn(&snapshot(works), None, None, 0);
    assert_eq!((works.phase, works.can_steer), (TurnPhase::Running, true));
    assert_eq!(next, None);
}

#[test]
fn a_stop_shows_at_once_and_can_be_asked_again_after_ten_seconds() {
    let mut works = projection();
    running(&mut works);
    let works = snapshot(works);
    let run = turn(&works, None, None, 0).0.run;
    let press = StopPress { run, at: 1_000 };

    let (stops, next) = turn(&works, None, Some(&press), 1_000);
    assert_eq!((stops.phase, stops.can_steer), (TurnPhase::Stopping, false));
    assert!(!stops.stop_timed_out);
    assert_eq!(next, Some(11_000));
    assert!(turn(&works, None, Some(&press), 11_000).0.stop_timed_out);

    // The press was meant for an earlier turn.
    let old = StopPress {
        run: Some("another".into()),
        at: 1_000,
    };
    assert_eq!(
        turn(&works, None, Some(&old), 1_000).0.phase,
        TurnPhase::Running
    );
}

#[test]
fn only_a_turn_that_was_cut_off_can_go_on() {
    let mut cut = projection();
    cut["runs"][LAST]["status"] = "interrupted".into();
    assert!(turn(&snapshot(cut.clone()), None, None, 0).0.can_resume);

    // This provider cannot take up its own conversation, and it had the message already.
    cut["attempts"][LAST]["providerTurnId"] = cut["providerTurns"][LAST]["id"].clone();
    assert!(!turn(&snapshot(cut), None, None, 0).0.can_resume);

    let mut failed = projection();
    failed["runs"][LAST]["status"] = "failed".into();
    assert!(!turn(&snapshot(failed), None, None, 0).0.can_resume);
}

#[test]
fn waiting_messages_keep_their_order_and_say_why_they_wait() {
    let mut works = projection();
    running(&mut works);
    works["providerTurns"][LAST]["status"] = "running".into();
    wait_in_line(&mut works, "second", 2, "then this");
    wait_in_line(&mut works, "first", 1, "this first");
    let waiting = queue(&snapshot(works.clone()), None, &[]);
    let texts: Vec<_> = waiting.iter().map(|message| &*message.text).collect();
    assert_eq!(texts, ["this first", "then this"]);
    assert_eq!(waiting[0].held, None);

    works["runs"][2]["freshContext"] = true.into();
    works["providerSessions"][0]["capabilities"]["turns"]["supportsInterrupt"] = false.into();
    let waiting = queue(&snapshot(works), None, &[]);
    assert_eq!(
        waiting[0].held.as_deref(),
        Some("It is sent when this turn ends")
    );
}

/// The chat was in Full access when the first was queued and is in Plan since.
#[test]
fn a_waiting_message_tells_where_its_modes_are_not_the_chats() {
    let mut works = projection();
    running(&mut works);
    works["providerTurns"][LAST]["status"] = "running".into();
    wait_in_line(&mut works, "same", 1, "as the chat is");
    wait_in_line(&mut works, "builds", 2, "this builds");
    wait_in_line(&mut works, "asks", 3, "this asks first");
    works["thread"]["runtimeMode"] = "auto-accept-edits".into();
    works["thread"]["interactionMode"] = "plan".into();
    let modes = |runtime: &str, interaction: &str| json!({ "runtimeMode": runtime, "interactionMode": interaction });
    works["attempts"][LAST]["startedModes"] = modes("auto-accept-edits", "default");
    works["runs"][LAST]["activeAttemptId"] = works["attempts"][LAST]["id"].clone();
    works["runs"][3]["modes"] = modes("full-access", "default");
    works["runs"][4]["modes"] = modes("approval-required", "plan");
    let chat = snapshot(works);
    let waiting = queue(&chat, None, &[]);
    let told: Vec<_> = waiting
        .iter()
        .map(|message| (message.runtime_mode, message.interaction_mode))
        .collect();
    let (builds, asks) = (
        ProviderInteractionMode::Default,
        RuntimeMode::ApprovalRequired,
    );
    assert_eq!(
        told,
        [(None, None), (None, Some(builds)), (Some(asks), None)]
    );
    // The turn builds and accepts edits, which is more than the last one is allowed.
    let held: Vec<_> = waiting
        .iter()
        .map(|message| message.held.is_some())
        .collect();
    assert_eq!(held, [false, false, true]);
    let next = |runtime_mode, interaction_mode| {
        let modes = OrchestrationV2RunModes {
            runtime_mode,
            interaction_mode,
        };
        turn(&chat, Some(modes), None, 0).0.can_steer
    };
    assert!(next(RuntimeMode::FullAccess, builds));
    assert!(!next(
        RuntimeMode::FullAccess,
        ProviderInteractionMode::Plan
    ));
}

/// The plan of a message that was sent to plan can be agreed to in a chat that builds, until the
/// next turn.
#[test]
fn a_plan_is_offered_after_a_message_that_was_to_plan() {
    let mut chat = projection();
    chat["thread"]["interactionMode"] = "default".into();
    let run = chat["runs"][LAST].clone();
    chat["plans"] = json!([{
        "id": "plan", "threadId": run["threadId"], "runId": run["id"],
        "nodeId": run["rootNodeId"], "status": "active", "kind": "proposed_plan",
        "markdown": "# Limits",
    }]);
    let offered = |chat: &Value| !requests(&data(chat.clone()), &HashMap::new()).is_empty();
    assert!(!offered(&chat));
    chat["runs"][LAST]["modes"] =
        json!({ "runtimeMode": "full-access", "interactionMode": "plan" });
    assert!(offered(&chat));
}

#[test]
fn a_goal_tells_how_far_it_is_and_who_can_resume_it() {
    let mut chat = projection();
    assert_eq!(goal(&data(chat.clone())), None);
    chat["providerThreads"][0]["goal"] = json!({
        "objective": "All tests pass",
        "status": "paused",
        "tokensUsed": 12_400,
        "tokenBudget": 1_200_000,
        "timeUsedSeconds": 3_900,
        "checks": 1,
    });
    let found = goal(&data(chat.clone())).unwrap();
    assert_eq!(found.progress, "12k / 1.2M tokens · 1h 5m · 1 check");
    assert!(found.can_resume && found.can_clear && !found.active);

    chat["providerThreads"][0]["driver"] = "claudeAgent".into();
    assert!(!goal(&data(chat)).unwrap().can_resume);
}

#[test]
fn a_summary_replaces_what_was_measured_before_it() {
    let mut chat = projection();
    assert_eq!(context_use(&data(chat.clone())), None);
    chat["providerTurns"][FIRST]["tokenUsage"] = json!({
        "usedTokens": 150_000, "maxTokens": 200_000, "updatedAt": "2026-12-23T20:32:04.000Z",
    });
    let used = |used| {
        Some(ContextUse {
            used,
            max: Some(200_000),
            input: None,
            cached: None,
            output: None,
        })
    };
    assert_eq!(context_use(&data(chat.clone())), used(150_000));

    item(
        &mut chat,
        "summary",
        json!({
            "type": "compaction", "driver": "claudeAgent",
            "beforeTokenCount": 150_000, "afterTokenCount": 9_000,
        }),
    );
    assert_eq!(context_use(&data(chat.clone())), used(9_000));

    chat["providerTurns"][LAST]["tokenUsage"] = json!({
        "usedTokens": 12_000, "maxTokens": 200_000, "updatedAt": "2026-12-23T20:40:00.000Z",
    });
    assert_eq!(context_use(&data(chat)), used(12_000));
}

#[test]
fn the_meter_measures_against_what_claude_fills_before_it_summarizes() {
    let mut chat = projection();
    chat["providerTurns"][LAST]["tokenUsage"] = json!({
        "usedTokens": 120_000, "maxTokens": 1_000_000, "updatedAt": "2026-12-23T20:32:08.000Z",
    });
    let max = |chat: &Value| context_use(&data(chat.clone())).unwrap().max;
    assert_eq!(max(&chat), Some(1_000_000));
    chat["providerThreads"][0]["nativeMetadata"] =
        json!({ "claudeContextWindow": { "model": "claude-opus-5-6[1m]", "tokens": 400_000 } });
    assert_eq!(max(&chat), Some(400_000));

    assert!(!tells_context_parts(&data(chat.clone())));
    chat["providerSessions"][0]["capabilities"]["context"]["reportsParts"] = true.into();
    assert!(tells_context_parts(&data(chat)));
}

#[test]
fn what_fills_the_context_is_named_as_far_as_it_is_worth() {
    let part = |items: Value| {
        let part = json!({ "name": "Memory files", "tokens": 9_000, "items": items });
        shown_part(serde_json::from_value(part).unwrap()).items
    };
    let files = json!([
        { "name": "C:\\Users\\me\\.claude\\CLAUDE.md", "tokens": 700 },
        { "name": "/home/me/orchard/CLAUDE.md", "tokens": 600 },
        { "name": "plugin:docs", "tokens": 500 },
    ]);
    let named = |name: &str, tokens| (name.to_owned(), tokens);
    assert_eq!(
        part(files),
        [
            named(".claude\\CLAUDE.md", 700),
            named("orchard/CLAUDE.md", 600),
            named("plugin:docs", 500),
        ]
    );
    let servers = |count: u64| {
        let one = |at| json!({ "name": format!("server {at}"), "tokens": 100 - at });
        Value::from_iter((1..=count).map(one))
    };
    assert_eq!(part(servers(6)).len(), 6);
    let many = part(servers(9));
    assert_eq!(many.len(), 6);
    assert_eq!(many[5], named("4 more", 94 + 93 + 92 + 91));
}

#[test]
fn a_summary_is_offered_once_claude_has_forgotten_a_long_chat() {
    let mut settings = config();
    claude(&mut settings)["slashCommands"] = json!([{ "name": "compact" }]);
    let mut chat = projection();
    for run in chat["runs"].as_array_mut().unwrap() {
        run["modelSelection"]["instanceId"] = "claudeAgent".into();
    }
    chat["providerTurns"][LAST]["tokenUsage"] = json!({
        "usedTokens": 300_000, "maxTokens": 1_000_000, "updatedAt": "2026-12-23T20:32:08.000Z",
    });
    let chat = data(chat);
    let choice = chosen("claudeAgent", "claude-opus-5-6");
    let measured = at("2026-12-23T20:32:08.000Z");
    let forgotten = measured + 70 * 60_000;
    let on = server(settings.clone());
    let early = compaction_offer(&chat, &on, &choice, measured);
    assert_eq!((early.tokens, early.from), (None, Some(forgotten)));
    let late = compaction_offer(&chat, &on, &choice, forgotten);
    assert_eq!((late.tokens, late.from), (Some(300_000), None));

    settings["settings"]["idleCompaction"] = "off".into();
    let off = compaction_offer(&chat, &server(settings), &choice, forgotten);
    assert_eq!(off, CompactionOffer::default());
}

#[test]
fn an_approval_shows_what_hides_in_its_command() {
    let mut chat = projection();
    running(&mut chat);
    ask(&mut chat, "ask", "command", live());
    item(
        &mut chat,
        "approval",
        json!({
            "type": "approval_request",
            "status": "waiting",
            "requestId": "ask",
            "requestKind": "command",
            "prompt": "echo hi\u{202E} && rm -rf /",
            "options": [
                { "decision": "cancel", "label": "Cancel" },
                { "decision": "acceptAlways", "label": "Always", "scope": "project" },
                { "decision": "accept", "label": "Yes" },
            ],
        }),
    );
    let found = requests(&data(chat), &HashMap::new());
    let Ask::Approval(approval) = &found[0].ask else {
        panic!("not an approval: {found:?}");
    };
    assert_eq!(approval.text.text, "echo hiU+202E && rm -rf /");
    assert_eq!(approval.text.marks[0].label, "U+202E");
    assert_eq!(approval.language, Some("bash"));
    let labels: Vec<_> = approval.options.iter().map(|o| &*o.label).collect();
    assert_eq!(labels, ["Yes", "Always allow in this project", "Cancel"]);
    assert_eq!(found[0].problem, None);
}

#[test]
fn a_request_whose_agent_is_gone_says_so_and_a_child_asks_only_for_approvals() {
    let mut chat = projection();
    running(&mut chat);
    ask(
        &mut chat,
        "lost",
        "file-change",
        json!({ "type": "not_resumable", "reason": "restart" }),
    );
    ask(&mut chat, "question", "user_input", live());
    item(
        &mut chat,
        "asked",
        json!({
            "type": "user_input_request",
            "status": "waiting",
            "requestId": "question",
            "questions": [{
                "id": "q", "header": "Color", "question": "Which one?",
                "options": [{ "label": "Red", "description": "The warm one" }],
            }],
        }),
    );
    let chat = data(chat);
    let own = requests(&chat, &HashMap::new());
    assert_eq!(own.len(), 2);
    assert!(own[0].problem.is_some());
    let Ask::Question(set) = &own[1].ask else {
        panic!("not a question: {own:?}");
    };
    assert_eq!(set.questions[0].options[0].value, "Red");
    assert!(set.questions[0].allow_custom_answer && !set.dismissible);

    let child = child_requests(&chat, "Helper");
    assert_eq!(child.len(), 1);
    assert_eq!(child[0].from.as_deref(), Some("Helper"));
}

#[test]
fn a_secret_request_opens_only_web_pages() {
    let mut chat = projection();
    item(
        &mut chat,
        "secret",
        json!({
            "type": "secret_request",
            "status": "waiting",
            "label": "API key",
            "reason": " to deploy ",
            "url": "file:///C:/Windows/System32/calc.exe",
            "secretStatus": "pending",
        }),
    );
    let found = requests(&data(chat), &HashMap::new());
    let Ask::Secret(secret) = &found[0].ask else {
        panic!("not a secret: {found:?}");
    };
    assert_eq!((&*secret.reason, &secret.url), ("to deploy", &None));
    assert!(secret.fields[0].secret && secret.fields[0].name.is_empty());
}

#[test]
fn a_computer_whose_project_is_still_to_be_chosen_can_be_chosen_itself() {
    let project = json!({ "id": "p1", "title": "Harbor", "workspaceRoot": "D:/harbor" });
    let options = json!({ "options": [
        {
            "environmentId": "tower",
            "label": "Tower",
            "projectId": null,
            "reason": "Choose one of the matching projects.",
            "projectSelectionRequired": true,
            "projectChoices": [project],
            "targets": [{
                "environmentId": "tower", "instanceId": "office", "driver": "codex",
                "label": "Office", "model": "full", "modelAvailable": true,
                "runtimeMode": "full-access", "interactionMode": "default",
                "repository": "example.com/harbor", "project": project,
            }],
        },
        {
            "environmentId": "attic",
            "label": "Attic",
            "projectId": null,
            "reason": "Add it there first.",
            "projectSelectionRequired": true,
            "targets": [],
        },
        { "environmentId": "laptop", "label": "Laptop", "projectId": null, "reason": "Offline" },
    ] });
    let mut options: vanish_contracts::ThreadHandoffOptionsOutput =
        serde_json::from_value(options).unwrap();
    let places = handoff_places(&options);
    options.preview = Some(vanish_contracts::ThreadHandoffPreview {
        estimated_bytes: 4096,
        untracked: vec!["file with spaces.md".into()],
        untracked_count: 7,
        revision: "complete-set".into(),
        omissions: vec!["No ignored files".into()],
    });
    let preview = HandoffReview::new(&options, places.clone())
        .preview
        .unwrap();
    assert_eq!(preview.paths, "file with spaces.md");
    assert_eq!(
        preview.included,
        "7 untracked files included (first 1 shown)"
    );
    assert_eq!(preview.revision, "complete-set");
    assert!(scheduled_places(&options, "run").is_err());
    options.boundary =
        Some(serde_json::from_value(json!({"runId":"run", "instructionRevision":92})).unwrap());
    assert!(scheduled_places(&options, "new-run").is_err());
    let scheduled = scheduled_places(&options, "run").unwrap();
    let thread = vanish_contracts::ThreadId::new("thread-one").unwrap();
    assert!(scheduled_move(thread.clone(), &places[0].accounts[0].selection, true).is_err());
    for stop in [false, true] {
        let input =
            scheduled_move(thread.clone(), &scheduled[0].accounts[0].selection, stop).unwrap();
        assert_eq!(input.stop_first, stop);
        assert_eq!(input.boundary.run_id.as_str(), "run");
        assert_eq!(input.boundary.instruction_revision, 92);
        assert_eq!(input.target.instance_id.as_str(), "office");
        assert_eq!(input.target.project.unwrap().id.as_str(), "p1");
    }
    let account = &places[0].accounts[0];
    assert!(!account.suggested);
    let target: vanish_contracts::ThreadHandoffTarget =
        vanish_contracts::json::from_str(&account.selection).unwrap();
    assert_eq!(target.instance_id.as_str(), "office");
    assert_eq!(target.project.unwrap().id.as_str(), "p1");
    let shown: Vec<_> = places
        .iter()
        .map(|place| {
            (
                &*place.label,
                place.problem.as_deref(),
                place.projects.len(),
                place.lacks_project,
            )
        })
        .collect();
    let expected = [
        ("Tower", None, 1, false),
        ("Attic", Some("Add it there first."), 0, true),
        ("Laptop", Some("Offline"), 0, false),
    ];
    assert_eq!(shown, expected);
}

#[test]
fn a_usage_limit_offers_to_wait_and_reads_differently_after_the_reset() {
    let mut chat = projection();
    chat["runs"][LAST]["status"] = "failed".into();
    item(
        &mut chat,
        "limit",
        json!({
            "type": "error",
            "status": "failed",
            "failure": {
                "class": "usage_limit",
                "message": "limit",
                "code": null,
                "retryable": false,
                "resetAt": "2026-12-24T01:00:00.000Z",
            },
        }),
    );
    let chat = data(chat);
    let reset = at("2026-12-24T01:00:00.000Z");
    let names = |now| {
        let (found, next) = notices(Some(&chat), None, None, "test-pc", now);
        let names: Vec<_> = found[0].actions.iter().map(|(a, _)| a.name()).collect();
        (names, next)
    };
    assert_eq!(
        names(reset - 1),
        (vec!["auto-resume", "snooze"], Some(reset))
    );
    assert_eq!(names(reset), (vec!["resume"], None));
}

#[test]
fn a_reached_limit_never_moves_a_new_chat_to_another_account() {
    let now = at("2026-12-24T00:00:00.000Z");
    let reset = "2026-12-24T03:00:00.000Z";
    let mut settings = config();
    let limited = claude(&mut settings);
    limited["usageLimits"] = json!({
        "checkedAt": "2026-12-23T23:00:00.000Z",
        "windows": [{
            "id": "five_hour",
            "kind": "session",
            "label": "5 hours",
            "usedPercent": 100,
            "resetsAt": reset,
        }],
    });
    let mut other = settings["providers"][1].clone();
    other["instanceId"] = "claude-second".into();
    other.as_object_mut().unwrap().remove("usageLimits");
    settings["providers"] = json!([settings["providers"][1], other]);

    // Nothing was chosen, then the limited account is the default.
    for default in [
        Value::Null,
        json!({ "instanceId": "claudeAgent", "model": "claude-opus-5-6" }),
    ] {
        settings["settings"]["defaultModelSelection"] = default;
        let config = server(settings.clone());
        let taken = default_selection(&config, None, &Threads::default(), None).unwrap();
        assert_eq!(taken.instance, "claudeAgent");

        let (found, next) = notices(None, Some(&config), Some(&taken), "test-pc", now);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].title, "Claude has reached its usage limit");
        assert_eq!(
            found[0].detail,
            Detail::Time {
                before: "Resets",
                at: at(reset)
            }
        );
        assert_eq!(next, Some(at(reset)));
        let after = notices(None, Some(&config), Some(&taken), "test-pc", at(reset));
        assert_eq!(after, (Vec::new(), None));
    }
}

#[test]
fn a_new_chat_goes_on_with_the_model_of_the_open_one_unless_a_default_is_set() {
    let mut settings = config();
    claude(&mut settings);
    let open = chosen("claudeAgent", "claude-opus-5-6");
    let taken = |settings: &Value| {
        let config = server(settings.clone());
        default_selection(&config, None, &Threads::default(), Some(&open)).unwrap()
    };
    assert_eq!(taken(&settings), open);
    settings["settings"]["defaultModelSelection"] =
        json!({ "instanceId": "devReplay", "model": "showcase" });
    assert_eq!(taken(&settings), chosen("devReplay", "showcase"));
}

#[test]
fn an_account_says_in_the_words_of_this_app_why_it_cannot_work() {
    let mut settings = config();
    claude(&mut settings);
    let title = |settings: &Value| {
        let config = server(settings.clone());
        let choice = chosen("claudeAgent", "claude-opus-5-6");
        let (found, _) = notices(None, Some(&config), Some(&choice), "test-pc", 0);
        found.first().map(|notice| notice.title.clone())
    };
    assert_eq!(title(&settings), None);

    let provider = &mut settings["providers"][1];
    provider["status"] = "error".into();
    provider["auth"]["status"] = "unauthenticated".into();
    let signed_out = title(&settings);
    assert_eq!(
        signed_out.as_deref(),
        Some("Claude is not signed in on test-pc")
    );

    let provider = &mut settings["providers"][1];
    provider["auth"]["status"] = "unknown".into();
    provider["message"] = "Vanish could not start Claude.".into();
    let listed = providers(&server(settings.clone()), None, None);
    let problem = listed.iter().find_map(|account| account.problem.clone());
    assert_eq!(problem.as_deref(), Some("Vanish could not start Claude."));

    let offers = |settings: &Value| {
        let choice = chosen("claudeAgent", "claude-opus-5-6");
        let config = server(settings.clone());
        let (found, _) = notices(None, Some(&config), Some(&choice), "test-pc", 0);
        let actions = found[0].actions.iter().map(|(action, _)| action.name());
        actions.collect::<Vec<_>>()
    };
    assert_eq!(offers(&settings), ["set-up", "check-again"]);

    settings["providers"][1]["enabled"] = false.into();
    assert_eq!(offers(&settings), ["set-up"]);
    assert_eq!(
        title(&settings).as_deref(),
        Some("Claude is turned off on test-pc")
    );
}

#[test]
fn only_options_that_the_model_has_go_to_the_server_in_their_own_type() {
    let mut settings = config();
    claude(&mut settings)["models"] = json!([{
        "slug": "claude-opus-5-6", "name": "Claude Opus 5.6", "aliases": ["opus"], "isCustom": false,
        "capabilities": { "optionDescriptors": [
            { "id": "effort", "label": "Reasoning", "type": "select", "options": [
                { "id": "low", "label": "Low" }, { "id": "high", "label": "High", "isDefault": true },
            ] },
            { "id": "fast", "label": "Fast", "type": "boolean" },
        ] },
    }]);
    let mut choice = chosen("claudeAgent", "opus");
    for (id, value) in [("effort", "low"), ("fast", "true"), ("gone", "x")] {
        choice.options.push(OptionValue {
            id: id.to_owned(),
            value: value.to_owned(),
        });
    }
    let sent = wire_selection(Some(&server(settings)), &choice).unwrap();
    assert_eq!(
        serde_json::to_value(sent).unwrap(),
        json!({
            "instanceId": "claudeAgent",
            "model": "claude-opus-5-6",
            "options": [{ "id": "effort", "value": "low" }, { "id": "fast", "value": true }],
        })
    );
}

#[test]
fn commands_match_by_name_first_and_name_why_they_cannot_run() {
    let mut settings = config();
    let provider = claude(&mut settings);
    provider["slashCommands"] = json!([
        { "name": "review", "description": "Review the changes" },
        { "name": "clear", "description": "The agent's own" },
        { "name": "compact" },
    ]);
    provider["skills"] = json!([
        { "name": "code-review", "path": "/skills/code-review", "enabled": true },
        { "name": "hidden", "path": "/skills/hidden", "enabled": false },
    ]);
    let settings = server(settings);
    let choice = chosen("claudeAgent", "claude-opus-5-6");
    let mut chat = projection();
    let started = data(chat.clone());
    chat["runs"] = json!([]);
    let empty = data(chat);
    let place = |chat| Place {
        chat: Some(chat),
        config: Some(&settings),
        selection: Some(&choice),
        folder: None,
        skills_are_commands: true,
    };
    let ids = |found: Vec<Suggestion>| -> Vec<String> { found.into_iter().map(|s| s.id).collect() };

    let found = ids(suggest(place(&started), Marker::Command, "review", true));
    assert_eq!(found, ["command/review", "skill/code-review"]);
    let all = ids(suggest(place(&started), Marker::Command, "", true));
    assert!(all.contains(&"command/compact".to_owned()));
    assert!(!all.contains(&"command/clear".to_owned()) && all.contains(&"app/clear".to_owned()));
    // In the middle of a text only what does not need the whole message.
    let inside = ids(suggest(place(&started), Marker::Command, "", false));
    assert_eq!(inside, ["app/model", "app/secret", "skill/code-review"]);

    let mut alone = place(&started);
    alone.skills_are_commands = false;
    let found = ids(suggest(alone, Marker::Command, "review", true));
    assert_eq!(found, ["command/review"]);

    let found = suggest(place(&empty), Marker::Command, "side", true);
    assert_eq!(found[0].insert, "/side");
    assert!(found[0].disabled.is_some());
}

#[test]
fn a_long_text_keeps_its_end_and_an_emoji_stays_whole() {
    let family = "\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467} 1\u{FE0F}\u{20E3}";
    assert!(visible_text(family).marks.is_empty());

    let shown = visible_text("a\u{200B}\u{200B}b\nc\u{1B}[2K");
    assert_eq!(shown.text, "aU+200BU+200Bb\nc\\e[2K");
    let places: Vec<_> = shown
        .marks
        .iter()
        .map(|mark| (mark.line, mark.start, mark.end))
        .collect();
    assert_eq!(places, [(0, 1, 13), (1, 1, 3)]);

    let long = format!("{}; rm -rf /", "x".repeat(200_000));
    let shown = visible_text(&long);
    assert!(shown.text.ends_with("; rm -rf /"));
    assert!(shown.text.encode_utf16().count() < 101_000);
    assert_eq!(
        shown.marks[0].label,
        "100010 characters in the middle are not shown. The text ends with:"
    );
}
