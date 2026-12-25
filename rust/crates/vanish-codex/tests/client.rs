//! Connection and thread revert behaviour, against a fake app-server.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "a failure here is a failed test"
)]

use std::collections::BTreeMap;
use std::time::Duration;

use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, DuplexStream, ReadHalf, WriteHalf};
use vanish_codex::{Codex, Decision, Error, Event, EventKind, Events, Launch};

const STEP: Duration = Duration::from_secs(10);

async fn within<T>(future: impl Future<Output = T>) -> T {
    tokio::time::timeout(STEP, future).await.expect("timed out")
}

/// The app-server's end of the pipe.
struct Server {
    lines: tokio::io::Lines<BufReader<ReadHalf<DuplexStream>>>,
    writer: WriteHalf<DuplexStream>,
}

impl Server {
    async fn send_line(&mut self, line: &str) {
        let line = format!("{line}\n");
        within(self.writer.write_all(line.as_bytes()))
            .await
            .unwrap();
    }

    async fn send(&mut self, frame: Value) {
        self.send_line(&frame.to_string()).await;
    }

    async fn recv(&mut self) -> Value {
        let line = within(self.lines.next_line()).await.unwrap();
        serde_json::from_str(&line.expect("client closed")).unwrap()
    }

    /// Reads one call, checks it, and answers with `outcome` (`result` or `error`).
    async fn serve(&mut self, method: &str, params: Value, key: &str, outcome: Value) {
        let call = self.recv().await;
        assert_eq!(call["method"], method);
        assert_eq!(call["params"], params);
        let mut answer = json!({ "id": call["id"] });
        answer[key] = outcome;
        self.send(answer).await;
    }

    async fn page(&mut self, cursor: Option<&str>, limit: u32, turns: &[&str], next: Option<&str>) {
        let turns: Vec<Value> = turns
            .iter()
            .map(|id| json!({ "id": id, "items": [], "status": "completed", "error": null }))
            .collect();
        let params = json!({
            "threadId": "thread", "cursor": cursor, "limit": limit,
            "sortDirection": "desc", "itemsView": "summary",
        });
        let result = json!({ "data": turns, "nextCursor": next });
        self.serve("thread/turns/list", params, "result", result)
            .await;
    }

    async fn refuse_revert(&mut self, before: &str, message: &str) {
        let params = json!({ "threadId": "thread", "beforeTurnId": before });
        let error = json!({ "code": -32603, "message": message });
        self.serve("thread/revert", params, "error", error).await;
    }
}

async fn connect() -> (Codex, Events, Server) {
    let (client_side, server_side) = tokio::io::duplex(1 << 20);
    let (client_read, client_write) = tokio::io::split(client_side);
    let (server_read, writer) = tokio::io::split(server_side);
    let mut server = Server {
        lines: BufReader::new(server_read).lines(),
        writer,
    };
    let handshake = async {
        let initialize = server.recv().await;
        assert_eq!(initialize["method"], "initialize");
        assert_eq!(initialize["params"]["clientInfo"]["name"], "vanish");
        let result = json!({ "userAgent": "vanish/0.179.0 (test)" });
        server
            .send(json!({ "id": initialize["id"], "result": result }))
            .await;
        assert_eq!(server.recv().await, json!({ "method": "initialized" }));
    };
    let (connected, ()) =
        within(async { tokio::join!(Codex::connect(client_read, client_write), handshake) }).await;
    let (codex, events) = connected.unwrap();
    (codex, events, server)
}

async fn next(events: &mut Events) -> Event {
    within(events.next()).await.expect("connection closed")
}

#[tokio::test]
async fn reverting_finds_the_boundary_across_pages() {
    let (codex, _events, mut server) = connect().await;
    let script = async {
        server
            .page(None, 3, &["newest", "middle"], Some("older"))
            .await;
        server.page(Some("older"), 1, &["boundary"], None).await;
        server.refuse_revert("boundary", "boundary reached").await;
    };
    let (result, ()) = tokio::join!(codex.revert_turns("thread", 3), script);
    assert_eq!(result.unwrap_err().to_string(), "boundary reached");
}

#[tokio::test]
async fn reverting_after_a_kept_turn_starts_at_the_turn_just_newer() {
    let (codex, _events, mut server) = connect().await;
    let script = async {
        server
            .page(None, 2, &["newest", "unrecorded"], Some("older"))
            .await;
        server
            .page(Some("older"), 2, &["kept", "oldest"], None)
            .await;
        server.refuse_revert("unrecorded", "boundary reached").await;
    };
    let (result, ()) = tokio::join!(codex.revert_after("thread", "kept", 1), script);
    assert_eq!(result.unwrap_err().to_string(), "boundary reached");

    let script = server.page(None, 2, &["newest", "older"], None);
    let (result, ()) = tokio::join!(codex.revert_after("thread", "kept", 1), script);
    let message = result.unwrap_err().to_string();
    assert_eq!(message, "Turn kept is not in Codex thread thread.");
}

#[tokio::test]
async fn reverting_known_turns_keeps_older_turns_on_retry() {
    let (codex, _events, mut server) = connect().await;
    let known = ["first-sent".to_owned(), "second-sent".to_owned()];
    let script = async {
        server
            .page(None, 100, &["second-sent"], Some("first"))
            .await;
        server
            .page(Some("first"), 100, &["first-sent"], Some("prefix"))
            .await;
        server.refuse_revert("first-sent", "reverted").await;
    };
    let (result, ()) = tokio::join!(codex.revert_known("thread", &known), script);
    assert_eq!(result.unwrap_err().to_string(), "reverted");

    let script = async {
        server
            .page(None, 100, &["newer-kept"], Some("older-kept"))
            .await;
        server
            .page(Some("older-kept"), 100, &["older-kept"], None)
            .await;
        let params = json!({ "threadId": "thread", "includeTurns": false });
        let error = json!({ "code": -32603, "message": "read only" });
        server.serve("thread/read", params, "error", error).await;
    };
    let (result, ()) = tokio::join!(codex.revert_known("thread", &known), script);
    assert_eq!(result.unwrap_err().to_string(), "read only");
}

fn command_approval(id: u32) -> Value {
    json!({ "id": id, "method": "item/commandExecution/requestApproval", "params": {
        "threadId": "thread", "turnId": "turn", "itemId": format!("item-{id}"),
        "command": "ls", "cwd": "/work", "startedAtMs": 0,
    }})
}

async fn start_turn(server: &mut Server, events: &mut Events) {
    let turn = json!({ "id": "turn", "items": [], "status": "inProgress", "error": null });
    server
        .send(json!({ "method": "turn/started", "params": { "threadId": "thread", "turn": turn } }))
        .await;
    assert!(matches!(next(events).await.kind, EventKind::TurnStarted));
}

#[tokio::test]
async fn an_open_approval_does_not_hold_up_other_calls() {
    let (codex, mut events, mut server) = connect().await;
    start_turn(&mut server, &mut events).await;
    server.send(command_approval(7)).await;
    let EventKind::ApprovalRequested(request) = next(&mut events).await.kind else {
        panic!("expected an approval");
    };
    let script = async {
        let call = server.recv().await;
        assert_eq!(call["method"], "thread/read");
        let error = json!({ "code": -32603, "message": "answered" });
        server
            .send(json!({ "id": call["id"], "error": error }))
            .await;
    };
    let (result, ()) = tokio::join!(codex.read_thread("thread"), script);
    assert_eq!(result.unwrap_err().to_string(), "answered");

    let (sent, frame) = tokio::join!(
        codex.resolve_approval(&request.request_id, Decision::Accept),
        server.recv()
    );
    sent.unwrap();
    assert_eq!(
        frame,
        json!({ "id": 7, "result": { "decision": "accept" } })
    );
}

#[tokio::test]
async fn requests_codex_resolves_itself_are_released() {
    let (codex, mut events, mut server) = connect().await;
    start_turn(&mut server, &mut events).await;
    // 32 may wait at once; the next one is refused.
    for id in 1..=33 {
        server.send(command_approval(id)).await;
    }
    let mut waiting = Vec::new();
    for _ in 0..32 {
        let EventKind::ApprovalRequested(request) = next(&mut events).await.kind else {
            panic!("expected an approval");
        };
        waiting.push(request.request_id);
    }
    let pump = tokio::spawn(async move {
        let mut released = 0;
        while released < 32 {
            if matches!(
                next(&mut events).await.kind,
                EventKind::RequestResolved { .. }
            ) {
                released += 1;
            }
        }
        events
    });
    let refused = server.recv().await;
    assert_eq!(refused["id"], 33);
    assert_eq!(refused["error"]["code"], -32001);
    for id in 1..=32 {
        let params = json!({ "threadId": "thread", "requestId": id });
        server
            .send(json!({ "method": "serverRequest/resolved", "params": params }))
            .await;
    }
    within(pump).await.unwrap();
    let error = codex.resolve_approval(&waiting[0], Decision::Accept).await;
    assert!(matches!(error, Err(Error::UnknownRequest { .. })));
}

/// An asynchronous message carries its questions itself, and the user answers with a message.
#[tokio::test]
async fn every_question_that_is_reported_can_be_answered() {
    let (codex, mut events, mut server) = connect().await;
    start_turn(&mut server, &mut events).await;
    let message = json!({
        "type": "agentMessage", "id": "message", "text": "", "delivery": "async",
        "questions": [{ "title": "Which one?", "options": ["a", "b"] }],
    });
    server
        .send(json!({ "method": "item/completed", "params": {
            "threadId": "thread", "turnId": "turn", "completedAtMs": 0, "item": message,
        }}))
        .await;
    let question = json!({ "id": "which", "header": "One", "question": "Which one?" });
    server
        .send(
            json!({ "id": 5, "method": "item/tool/requestUserInput", "params": {
                "threadId": "thread", "turnId": "turn", "itemId": "tool", "isBlocking": true,
                "questions": [question],
            }}),
        )
        .await;

    let EventKind::QuestionsAsked(request) = next(&mut events).await.kind else {
        panic!("expected questions");
    };
    let answers = BTreeMap::from([("which".to_owned(), json!(["a"]))]);
    let sent = codex.answer_questions(&request.request_id, answers).await;
    assert!(sent.is_ok(), "{sent:?}");
    assert_eq!(
        within(server.recv()).await,
        json!({ "id": 5, "result": { "answers": { "which": { "answers": ["a"] } } } })
    );
}

#[tokio::test]
async fn a_notification_that_cannot_be_read_warns_once_and_dispatching_goes_on() {
    let (_codex, mut events, mut server) = connect().await;
    start_turn(&mut server, &mut events).await;
    let delta = |params: Value| json!({ "method": "item/agentMessage/delta", "params": params });
    let malformed = json!({ "itemId": "item-1", "threadId": "thread", "turnId": "secret-value" });
    server.send(delta(malformed.clone())).await;
    server.send(delta(malformed)).await;
    server
        .send(delta(json!({
            "delta": "ok", "itemId": "item-1", "threadId": "thread", "turnId": "turn",
        })))
        .await;
    let warning = next(&mut events).await;
    let EventKind::Notice { message, .. } = &warning.kind else {
        panic!("expected a warning, got {warning:?}");
    };
    assert!(message.contains("item/agentMessage/delta"), "{message}");
    assert!(!message.contains("secret-value"), "{message}");
    let text = next(&mut events).await;
    assert!(
        matches!(&text.kind, EventKind::TextDelta { delta, .. } if delta == "ok"),
        "{text:?}"
    );
}

#[tokio::test]
async fn output_that_is_only_stray_lines_fails_the_waiting_call() {
    let (codex, _events, mut server) = connect().await;
    let script = async {
        server.recv().await;
        for _ in 0..101 {
            server.send_line("not json").await;
        }
    };
    let (result, ()) = tokio::join!(within(codex.read_thread("thread")), script);
    assert!(matches!(result, Err(Error::Protocol { .. })), "{result:?}");
}

#[tokio::test]
async fn the_end_of_input_fails_waiting_and_later_calls() {
    let (codex, _events, mut server) = connect().await;
    let script = async {
        server.recv().await;
        drop(server);
    };
    let (result, ()) = tokio::join!(within(codex.read_thread("thread")), script);
    assert!(matches!(result, Err(Error::InputEnded)), "{result:?}");
    let later = within(codex.read_thread("thread")).await;
    assert!(matches!(later, Err(Error::InputEnded)), "{later:?}");
}

#[tokio::test]
async fn an_api_key_goes_to_codex_and_is_not_repeated() {
    const KEY: &str = "sk-test-must-stay-private";
    let (codex, _events, mut server) = connect().await;
    let params = json!({ "type": "apiKey", "apiKey": KEY });
    let script = server.serve(
        "account/login/start",
        params.clone(),
        "result",
        json!({ "type": "apiKey" }),
    );
    let (result, ()) = tokio::join!(codex.login_with_api_key(KEY), script);
    result.unwrap();

    let refusal = json!({ "code": -32600, "message": format!("invalid key {KEY}") });
    let script = server.serve("account/login/start", params, "error", refusal);
    let (result, ()) = tokio::join!(codex.login_with_api_key(KEY), script);
    let error = result.unwrap_err();
    let printed = format!("{error} {error:?}");
    assert!(matches!(error, Error::ApiKeyRejected), "{printed}");
    assert!(!printed.contains(KEY), "{printed}");
}

#[tokio::test]
async fn a_missing_program_is_reported_with_its_command() {
    let mut launch = Launch::new(".");
    launch.binary = "vanish-no-such-codex".to_owned();
    let Err(error) = Codex::spawn(&launch).await else {
        panic!("spawned a program that does not exist");
    };
    let message = error.to_string();
    assert!(
        message.starts_with(
            "Failed to spawn Codex App Server process for command: vanish-no-such-codex app-server"
        ),
        "{message}"
    );
}

/// A program that writes to stderr a lot and exits before answering.
#[tokio::test]
async fn an_early_exit_reports_the_code_and_the_reason_from_stderr() {
    let directory = tempfile::tempdir().unwrap();
    // More than a pipe holds, so an undrained stderr would block the program.
    let noise = "diagnostic ".repeat(20);
    #[cfg(windows)]
    let (name, script) = (
        "codex.cmd",
        format!(
            "@echo off\r\nfor /L %%i in (1,1,600) do echo {noise} 1>&2\r\n\
             echo Error: the config file is broken 1>&2\r\nexit /b 1\r\n"
        ),
    );
    #[cfg(not(windows))]
    let (name, script) = (
        "codex.sh",
        format!(
            "#!/bin/sh\ni=0\nwhile [ $i -lt 600 ]; do echo '{noise}' >&2; i=$((i+1)); done\n\
             echo 'Error: the config file is broken' >&2\nexit 1\n"
        ),
    );
    let program = directory.path().join(name);
    std::fs::write(&program, script).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let mut launch = Launch::new(directory.path());
    launch.binary = program.to_string_lossy().into_owned();
    let Err(error) = within(Codex::spawn(&launch)).await else {
        panic!("connected to a program that exited");
    };
    let message = error.to_string();
    assert!(
        message.starts_with("Codex App Server process exited with code 1: "),
        "{message}"
    );
    assert!(message.contains("the config file is broken"), "{message}");
}
