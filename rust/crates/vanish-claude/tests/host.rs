//! The worker's life: sharing, idle stop, crashes, accounts and pass-through, with the fake SDK.

#![allow(
    clippy::expect_used,
    clippy::panic,
    reason = "test helpers fail by panicking"
)]

mod common;

use std::time::Duration;

use serde_json::{Value, json};
use vanish_claude::account::{Account, ApiKey};
use vanish_claude::event::{Event, Status};
use vanish_claude::message::UserMessage;
use vanish_claude::{
    Claude, Control, Decision, PermissionMode, Session, SessionOptions, SessionStart,
    SettingsSource,
};

async fn open(
    claude: &Claude,
    account: Account,
    adjust: impl FnOnce(&mut SessionOptions),
) -> Session {
    let start = SessionStart::New {
        id: "00000000-0000-4000-8000-000000000001".to_owned(),
    };
    let mut options = SessionOptions::new(account, "claude".into(), "a-model", start);
    adjust(&mut options);
    claude.open(options).await.expect("open")
}

async fn send(session: &mut Session, text: &str) {
    let message = UserMessage::text(text)
        .build(&mut Default::default())
        .await
        .expect("message");
    session.send(message).await.expect("send");
}

/// Sends a command to the fake and returns the reply text of the turn it causes.
async fn run(session: &mut Session, command: &str) -> String {
    send(session, command).await;
    reply(session).await
}

async fn reply(session: &mut Session) -> String {
    let mut text = String::new();
    loop {
        match common::next(session).await.expect("the turn to end") {
            Event::Block { text: block, .. } => text = block,
            Event::TurnEnd { status, .. } => {
                assert_eq!(status, Status::Completed);
                return text;
            }
            Event::Closed { error } => panic!("closed early: {error:?}"),
            _ => {}
        }
    }
}

#[tokio::test]
async fn one_worker_serves_accounts_side_by_side() {
    let claude = common::fake_worker(Duration::from_secs(60));
    let mut work = common::account(&[
        ("CLAUDECODE", "1"),
        ("CLAUDE_CODE_ENTRYPOINT", "someone-else"),
    ]);
    work.config_dir = Some("/accounts/work".into());
    let mut keyed = common::account(&[]);
    keyed.api_key = Some(ApiKey::new("test-key"));
    let mut first = open(&claude, work, |o| {
        o.env = vec![("ENABLE_TOOL_SEARCH".to_owned(), "false".to_owned())]
    })
    .await;
    let mut second = open(&claude, keyed, |_| {}).await;

    assert_eq!(
        run(&mut first, "env CLAUDE_CONFIG_DIR").await,
        "/accounts/work"
    );
    assert_eq!(
        run(&mut second, "env CLAUDE_CONFIG_DIR").await,
        common::NO_ACCOUNT
    );
    assert_eq!(run(&mut second, "env ANTHROPIC_API_KEY").await, "test-key");
    assert_eq!(run(&mut first, "env ENABLE_TOOL_SEARCH").await, "false");
    assert_eq!(run(&mut first, "env CLAUDECODE").await, "<unset>");
    assert_eq!(
        run(&mut first, "env CLAUDE_CODE_ENTRYPOINT").await,
        "<unset>"
    );
    assert!(
        run(&mut first, "env CLAUDE_AGENT_SDK_CLIENT_APP")
            .await
            .starts_with("vanish/")
    );
    assert_eq!(
        run(&mut first, "pid").await,
        run(&mut second, "pid").await,
        "one process"
    );
}

#[tokio::test]
async fn a_program_that_says_nothing_after_starting_is_given_up() {
    let claude = common::fake_worker(Duration::from_secs(60));
    let mut session = open(&claude, common::account(&[]), |o| {
        o.start_timeout = Duration::from_millis(500);
    })
    .await;
    send(&mut session, "silent").await;
    let failure = loop {
        match common::next(&mut session).await.expect("the turn to end") {
            Event::TurnEnd {
                status, failure, ..
            } => {
                assert_eq!(status, Status::Failed);
                break failure.expect("a failure");
            }
            Event::Closed { error } => panic!("closed early: {error:?}"),
            _ => {}
        }
    };
    assert!(failure.message.contains("timed out while starting up"));
}

/// The SDK puts a settings object on the command line, where other programs can read it.
#[tokio::test]
async fn settings_reach_the_program_in_a_file_that_leaves_with_the_session() {
    let claude = common::fake_worker(Duration::from_secs(60));
    let mut session = open(&claude, common::account(&[]), |o| {
        o.settings
            .insert("apiKeyHelper".to_owned(), json!("print-my-key"));
    })
    .await;
    let reply = run(&mut session, "settings").await;
    let (path, content): (std::path::PathBuf, String) =
        serde_json::from_str(&reply).expect("a path and its content");
    let settings: Value = serde_json::from_str(&content).expect("settings");
    assert_eq!(settings["apiKeyHelper"], "print-my-key");
    drop(session);
    let gone = async {
        while path.exists() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(30), gone)
        .await
        .expect("the file is removed");
}

#[tokio::test]
async fn a_crash_closes_every_session_and_the_next_one_gets_a_new_worker() {
    let claude = common::fake_worker(Duration::from_secs(60));
    let mut first = open(&claude, common::account(&[]), |_| {}).await;
    let mut second = open(&claude, common::account(&[]), |_| {}).await;
    let before = run(&mut second, "pid").await;

    send(&mut first, "crash").await;
    for session in [&mut first, &mut second] {
        let mut closed = None;
        while let Some(event) = common::next(session).await {
            if let Event::Closed { error } = event {
                closed = error;
            }
        }
        let error = closed.expect("an error");
        assert!(error.starts_with("the Claude worker stopped"), "{error}");
        assert!(session.send(json!({})).await.is_err());
    }

    let mut again = open(&claude, common::account(&[]), |_| {}).await;
    assert_ne!(run(&mut again, "pid").await, before);
}

/// Reads a session to its end and returns how many flood messages reached it and why it closed.
async fn drain(session: &mut Session) -> (usize, String) {
    let (mut messages, mut error) = (0, String::new());
    while let Some(event) = common::next(session).await {
        match event {
            Event::Unknown { .. } => messages += 1,
            Event::Closed { error: why } => error = why.unwrap_or_default(),
            _ => {}
        }
    }
    (messages, error)
}

#[tokio::test]
async fn a_session_nobody_reads_holds_up_no_other() {
    let claude = common::fake_worker(Duration::from_secs(60));
    let mut unread = open(&claude, common::account(&[]), |_| {}).await;
    let mut read = open(&claude, common::account(&[]), |_| {}).await;

    // 5 MiB, well past what may wait for a session that takes nothing.
    send(&mut unread, "flood 5000 1024").await;
    assert_eq!(run(&mut read, "say still here").await, "still here");
    let model = read
        .control(Control::SetModel("b-model".to_owned()))
        .await
        .expect("a call answers");
    assert_eq!(model, json!({ "model": "b-model" }));

    send(&mut read, "crash").await;
    assert!(
        drain(&mut read)
            .await
            .1
            .starts_with("the Claude worker stopped")
    );
    let (messages, error) = drain(&mut unread).await;
    assert!(error.starts_with("the Claude worker stopped"), "{error}");
    assert!(
        (1..1100).contains(&messages),
        "only about 1 MiB waited here: {messages} messages"
    );
}

#[tokio::test]
async fn all_of_a_slow_sessions_output_arrives_in_order_of_reading() {
    let claude = common::fake_worker(Duration::from_secs(60));
    let mut session = open(&claude, common::account(&[]), |_| {}).await;
    send(&mut session, "flood 5000 1024").await;
    send(&mut session, "say done").await;
    let mut messages = 0;
    loop {
        match common::next(&mut session).await.expect("events") {
            Event::Unknown { .. } => messages += 1,
            Event::TurnEnd { .. } => break,
            _ => {}
        }
    }
    assert_eq!(messages, 5000);
}

#[tokio::test]
async fn output_far_past_the_limit_ends_only_that_session() {
    let claude = common::fake_worker(Duration::from_secs(60));
    let mut unread = open(&claude, common::account(&[]), |_| {}).await;
    let mut other = open(&claude, common::account(&[]), |_| {}).await;
    let before = run(&mut other, "pid").await;
    send(&mut unread, "flood 80 524288").await;
    assert_eq!(run(&mut other, "say on").await, "on");
    // Whether the worker has given up by now decides what the next read sees, not whether it does.
    tokio::time::sleep(Duration::from_secs(2)).await;
    let (messages, error) = drain(&mut unread).await;
    assert_eq!(error, "Claude's output was not read in time");
    assert!(messages < 10, "{messages}");
    assert_eq!(run(&mut other, "pid").await, before, "the same worker");
}

#[tokio::test]
async fn a_reply_the_cli_no_longer_takes_leaves_the_worker_running() {
    let claude = common::fake_worker(Duration::from_secs(60));
    let mut session = open(&claude, common::account(&[]), |o| {
        o.sdk_mcp_servers = vec!["ours".to_owned()]
    })
    .await;
    let before = run(&mut session, "pid").await;
    send(&mut session, "mcp-closed ours").await;
    loop {
        if let Some(Event::Mcp { .. }) = common::next(&mut session).await {
            break;
        }
    }
    session
        .reply_mcp("ours", json!({ "jsonrpc": "2.0", "id": 1, "result": {} }))
        .await
        .expect("sent");
    assert_eq!(reply(&mut session).await, "asked");
    // A second round trip: the first can be answered before an unhandled rejection is raised.
    run(&mut session, "say on").await;
    assert_eq!(run(&mut session, "pid").await, before, "the same worker");
}

#[tokio::test]
async fn a_request_that_gets_no_answer_fails_the_turn_and_ends_the_session() {
    let claude = common::fake_worker(Duration::from_secs(60));
    let mut session = open(&claude, common::account(&[]), |o| {
        o.unanswered_timeout = Duration::from_millis(300)
    })
    .await;
    send(&mut session, "hang").await;
    let Some(Event::TurnEnd {
        status: Status::Failed,
        failure: Some(failure),
        ..
    }) = common::next(&mut session).await
    else {
        panic!("a failed turn");
    };
    assert_eq!(failure.code.as_deref(), Some("claude_request_unanswered"));
    assert!(matches!(
        common::next(&mut session).await,
        Some(Event::Closed { error: None })
    ));
    assert!(common::next(&mut session).await.is_none());
}

#[tokio::test]
async fn a_refused_auto_mode_is_explained_from_the_accounts_settings() {
    let claude = common::fake_worker(Duration::from_secs(60));
    let mut account = common::account(&[]);
    account.config_dir = Some("/accounts/auto-off".into());
    let mut session = open(&claude, account, |o| {
        o.permission_mode = PermissionMode::Auto
    })
    .await;
    send(&mut session, "init").await;
    let message = loop {
        if let Some(Event::Notice { message, .. }) = common::next(&mut session).await {
            break message;
        }
    };
    assert!(
        message.starts_with("Asking about each action: your Claude settings turn auto mode off."),
        "{message}"
    );
}

#[tokio::test]
async fn a_subagent_shows_its_model_and_the_effort_its_transcript_records() {
    let claude = common::fake_worker(Duration::from_secs(60));
    let folder = tempfile::tempdir().expect("temp dir");
    let subagents = folder.path().join("projects/p/s1/subagents");
    std::fs::create_dir_all(&subagents).expect("folder");
    std::fs::write(
        subagents.join("agent-t1.jsonl"),
        r#"{"type":"assistant","effort":"high"}"#,
    )
    .expect("transcript");
    let mut account = common::account(&[]);
    account.config_dir = Some(folder.path().to_path_buf());
    let mut session = open(&claude, account, |_| {}).await;
    send(&mut session, "agent").await;
    let mut last = None;
    loop {
        match common::next(&mut session).await.expect("events") {
            Event::Subagent(subagent) => last = Some(subagent),
            Event::TurnEnd { .. } => break,
            _ => {}
        }
    }
    let subagent = last.expect("a subagent");
    assert_eq!(
        (subagent.model.as_deref(), subagent.effort.as_deref()),
        (Some("c-model"), Some("high"))
    );
}

#[tokio::test]
async fn limit_notices_name_the_model_once_usage_has() {
    let claude = common::fake_worker(Duration::from_secs(60));
    let mut session = open(&claude, common::account(&[]), |_| {}).await;
    session.control(Control::Usage).await.expect("usage");
    send(&mut session, "limit").await;
    loop {
        if let Some(Event::Notice { message, .. }) = common::next(&mut session).await {
            assert!(message.contains("the 7-day Fable limit"), "{message}");
            break;
        }
    }
}

#[tokio::test]
async fn the_catalog_lists_what_a_session_offers() {
    let claude = common::fake_worker(Duration::from_secs(60));
    let start = SessionStart::New {
        id: "00000000-0000-4000-8000-000000000002".to_owned(),
    };
    let options = SessionOptions::new(common::account(&[]), "claude".into(), "a-model", start);
    let catalog = claude.catalog(options).await.expect("catalog");
    assert_eq!(catalog.commands[0].name, "init");
    assert_eq!(catalog.skills[0].argument_hint, "<path>");
    assert_eq!(catalog.plugins[0].version.as_deref(), Some("1.0.0"));
}

#[tokio::test]
async fn the_worker_stops_once_idle() {
    let claude = common::fake_worker(Duration::from_millis(200));
    assert!(!claude.is_running().await, "starts on first use");
    let mut session = open(&claude, common::account(&[]), |_| {}).await;
    run(&mut session, "say hi").await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(claude.is_running().await, "an open session keeps it");
    drop(session);
    for _ in 0..100 {
        tokio::time::sleep(Duration::from_millis(50)).await;
        if !claude.is_running().await {
            return;
        }
    }
    panic!("the idle worker was not stopped");
}

#[tokio::test]
async fn unknown_messages_are_reported_and_the_turn_goes_on() {
    let claude = common::fake_worker(Duration::from_secs(60));
    let mut session = open(&claude, common::account(&[]), |_| {}).await;
    send(&mut session, "odd").await;
    let mut unknown = Vec::new();
    loop {
        match common::next(&mut session).await.expect("events") {
            Event::Unknown { kind } => unknown.push(kind),
            Event::TurnEnd { status, .. } => {
                assert_eq!(status, Status::Completed);
                break;
            }
            _ => {}
        }
    }
    assert_eq!(unknown, ["brand_new_message", "system.brand_new_subtype"]);
}

#[tokio::test]
async fn a_failed_query_ends_the_turn_with_its_error() {
    let claude = common::fake_worker(Duration::from_secs(60));
    let mut session = open(&claude, common::account(&[]), |_| {}).await;
    send(&mut session, "throw").await;
    let Some(Event::TurnEnd {
        status: Status::Failed,
        failure: Some(failure),
        ..
    }) = common::next(&mut session).await
    else {
        panic!("a failed turn");
    };
    assert_eq!(failure.message, "the query failed");
    assert!(matches!(
        common::next(&mut session).await,
        Some(Event::Closed { error: Some(_) })
    ));
    assert!(common::next(&mut session).await.is_none());
}

#[tokio::test]
async fn a_refusal_to_run_as_root_says_why() {
    let claude = common::fake_worker(Duration::from_secs(60));
    let mut session = open(&claude, common::account(&[]), |_| {}).await;
    send(&mut session, "as-root").await;
    let Some(Event::TurnEnd {
        failure: Some(failure),
        ..
    }) = common::next(&mut session).await
    else {
        panic!("a failed turn");
    };
    assert!(
        failure.message.contains("cannot be used with root/sudo"),
        "{}",
        failure.message
    );
}

#[tokio::test]
async fn questions_plans_controls_and_mcp_pass_through() {
    let claude = common::fake_worker(Duration::from_secs(60));
    let mut session = open(&claude, common::account(&[]), |o| {
        o.sdk_mcp_servers = vec!["ours".to_owned()]
    })
    .await;

    send(&mut session, "ask AskUserQuestion").await;
    let id = loop {
        if let Some(Event::Question { id, questions, .. }) = common::next(&mut session).await {
            assert_eq!(questions[0].header, "Question 1");
            break id;
        }
    };
    assert!(
        session
            .answer_permission(id, &Decision::Allow)
            .await
            .is_err(),
        "not a permission"
    );
    session
        .answer_question(id, &[("Which?".to_owned(), vec!["A".to_owned()])])
        .await
        .expect("answer");
    let answered: Value = serde_json::from_str(&reply(&mut session).await).expect("json");
    assert_eq!(answered["updatedInput"]["answers"]["Which?"], "A");

    send(&mut session, "ask ExitPlanMode").await;
    loop {
        if let Some(Event::Plan { markdown, .. }) = common::next(&mut session).await {
            assert_eq!(markdown, "1. do it");
            break;
        }
    }
    let denied: Value = serde_json::from_str(&reply(&mut session).await).expect("json");
    assert_eq!(denied["behavior"], "deny");

    let model = session
        .control(Control::SetModel("b-model".to_owned()))
        .await
        .expect("control");
    assert_eq!(model, json!({ "model": "b-model" }));
    let refused = session
        .control(Control::ContextUsage)
        .await
        .expect_err("the fake has none");
    assert_eq!(refused.to_string(), "no such method: getContextUsage");

    send(&mut session, "mcp ours").await;
    loop {
        if let Some(Event::Mcp { server, message }) = common::next(&mut session).await {
            assert_eq!(
                (server.as_str(), message["method"].as_str()),
                ("ours", Some("tools/list"))
            );
            session
                .reply_mcp("ours", json!({ "jsonrpc": "2.0", "id": 1, "result": {} }))
                .await
                .expect("reply");
            break;
        }
    }
    let echoed: Value = serde_json::from_str(&reply(&mut session).await).expect("json");
    assert_eq!(echoed["result"], json!({}));
}

#[tokio::test]
async fn stored_conversations_are_read_in_the_accounts_own_process() {
    let claude = common::fake_worker(Duration::from_secs(60));
    let mut account = common::account(&[]);
    account.config_dir = Some("/accounts/work".into());
    let messages = claude
        .session_messages(&account, "s", std::path::Path::new("/project"))
        .await
        .expect("messages");
    assert_eq!(messages[0]["configDir"], "/accounts/work");
    assert!(
        !claude.is_running().await,
        "the shared worker was not needed"
    );
}

/// The fake cannot show that the installed SDK is wired up; this does, without starting `claude`.
#[tokio::test]
async fn the_installed_sdk_reads_an_accounts_history_and_settings() {
    if !common::crate_dir().join("worker/node_modules").is_dir() {
        panic!("run `npm install --omit=optional` in crates/vanish-claude/worker first");
    }
    let temp = tempfile::tempdir().expect("temp dir");
    let worker = vanish_claude::WorkerConfig::installed(Duration::from_secs(1), temp.path());
    let claude = Claude::new(worker.expect("this program's folder"));
    let mut account = common::account(&[]);
    account.config_dir = Some(temp.path().to_path_buf());
    let messages = claude
        .session_messages(
            &account,
            "00000000-0000-4000-8000-000000000001",
            temp.path(),
        )
        .await
        .expect("messages");
    assert_eq!(messages, json!([]));

    // `resolveSettings` takes the user's settings from the account's folder.
    let project = tempfile::tempdir().expect("temp dir");
    let allowed = claude
        .mode_availability(&account, Some(project.path()), &Default::default())
        .await
        .expect("settings");
    assert_eq!(allowed.auto_disabled_by, None);
    std::fs::write(
        temp.path().join("settings.json"),
        r#"{ "disableAutoMode": "disable" }"#,
    )
    .expect("settings");
    let off = claude
        .mode_availability(&account, Some(project.path()), &Default::default())
        .await
        .expect("settings");
    assert_eq!(off.auto_disabled_by, Some(SettingsSource::User));
}
