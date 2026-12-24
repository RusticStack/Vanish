//! Replays the recorded app-server transcripts of the TypeScript testkit.
//!
//! Every frame the client writes must equal the recorded one (bar `clientInfo`, which names
//! this app), and the events must tell what `CodexAdapter.ts` projected from the same
//! transcript (`fixtures/ts`, made by `fixtures/dump_ts_projection.ts`).
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "a failure here is a failed test"
)]

use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Map, Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, DuplexStream, ReadHalf, WriteHalf};
use tokio::task::JoinHandle;
use vanish_codex::{
    Access, ApprovalKind, Codex, Decision, Error, Event, EventKind, Events, Input, Mode,
    Permissions, ThreadOptions, Tool, Trigger, TurnOptions, TurnStatus,
};

const STEP: Duration = Duration::from_secs(10);
/// Requests the client makes on its own, inside a call or after an event.
const AUTOMATIC: [&str; 4] = [
    "initialized",
    "thread/revert",
    "thread/backgroundTerminals/terminate",
    "thread/backgroundTerminals/list",
];

async fn within<T>(what: &str, future: impl Future<Output = T>) -> T {
    match tokio::time::timeout(STEP, future).await {
        Ok(value) => value,
        Err(_) => panic!("timed out: {what}"),
    }
}

fn testkit() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../apps/server/testkit/fixtures")
}

fn entries(scenario: &str) -> Vec<Value> {
    let path = testkit().join(scenario).join("codex_transcript.ndjson");
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    text.lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| serde_json::from_str(&line.replace("<workspace>", "/workspace")).unwrap())
        .collect()
}

/// The app-server's end of the pipe.
struct Server {
    lines: tokio::io::Lines<BufReader<ReadHalf<DuplexStream>>>,
    writer: WriteHalf<DuplexStream>,
    /// Frames read while waiting for something else.
    stash: VecDeque<Value>,
    barriers: u32,
}

impl Server {
    async fn send(&mut self, frame: &Value) {
        let line = format!("{frame}\n");
        within("writing", self.writer.write_all(line.as_bytes()))
            .await
            .unwrap();
    }

    async fn read(&mut self, what: &str) -> Value {
        let line = within(what, self.lines.next_line()).await.unwrap();
        serde_json::from_str(&line.unwrap_or_else(|| panic!("client closed: {what}"))).unwrap()
    }

    async fn recv(&mut self, what: &str) -> Value {
        match self.stash.pop_front() {
            Some(frame) => frame,
            None => self.read(what).await,
        }
    }

    /// Returns once the client has handled everything sent so far.
    async fn barrier(&mut self) {
        self.barriers += 1;
        let id = format!("barrier-{}", self.barriers);
        self.send(&json!({ "id": id, "method": "test/barrier" }))
            .await;
        loop {
            let frame = self.read(&id).await;
            if frame["id"] == id.as_str() {
                return;
            }
            self.stash.push_back(frame);
        }
    }
}

type Call = JoinHandle<Result<(), Error>>;
type Connect = JoinHandle<Result<(Codex, Events), Error>>;

struct Connection {
    server: Server,
    connecting: Option<Connect>,
    client: Option<Codex>,
    pump: Option<JoinHandle<()>>,
}

impl Connection {
    fn open() -> Self {
        let (client_side, server_side) = tokio::io::duplex(1 << 22);
        let (client_read, client_write) = tokio::io::split(client_side);
        let (server_read, writer) = tokio::io::split(server_side);
        Self {
            server: Server {
                lines: BufReader::new(server_read).lines(),
                writer,
                stash: VecDeque::new(),
                barriers: 0,
            },
            connecting: Some(tokio::spawn(Codex::connect(client_read, client_write))),
            client: None,
            pump: None,
        }
    }

    async fn connected(&mut self, log: &Arc<Mutex<Vec<Event>>>) {
        let Some(connecting) = self.connecting.take() else {
            return;
        };
        let (client, mut events) = within("connect", connecting).await.unwrap().unwrap();
        let log = Arc::clone(log);
        self.pump = Some(tokio::spawn(async move {
            while let Some(event) = events.next().await {
                log.lock().unwrap().push(event);
            }
        }));
        self.client = Some(client);
    }

    /// Drops the server end and waits for the client's last events.
    async fn exit(self) {
        let Self { server, pump, .. } = self;
        drop(server);
        if let Some(pump) = pump {
            within("events end", pump).await.unwrap();
        }
    }
}

fn text(value: &Value) -> String {
    value.as_str().unwrap_or_default().to_owned()
}

fn thread_options(params: &Value) -> ThreadOptions {
    let mut config: Map<String, Value> = params["config"].as_object().cloned().unwrap_or_default();
    for standard in [
        "tools.update_plan.enabled",
        "mcp_optional_startup_grace_ms",
        "features.concurrent_reasoning_summaries",
        "suppress_unstable_features_warning",
    ] {
        config.remove(standard);
    }
    let effort = config.remove("model_reasoning_effort");
    ThreadOptions {
        cwd: params["cwd"].as_str().map(str::to_owned),
        model: params["model"].as_str().map(str::to_owned),
        reasoning_effort: effort.map(|effort| text(&effort)),
        background_compaction: config.remove("features.async_compaction").is_some(),
        config,
        thread_source: params["threadSource"].as_str().map(str::to_owned),
        ..ThreadOptions::default()
    }
}

/// The permissions that make `turn/start` send what was recorded.
fn permissions(params: &Value) -> Permissions {
    let sandbox = &params["sandboxPolicy"];
    let access = match sandbox["type"].as_str() {
        Some("dangerFullAccess") => Access::FullAccess,
        Some("readOnly") => Access::ApprovalRequired,
        _ if params["approvalsReviewer"] == "auto_review" => Access::Auto,
        _ => Access::AutoAcceptEdits,
    };
    let mut permissions = Permissions::new(access);
    let approval = &params["approvalPolicy"];
    let default_approval = match access {
        Access::ApprovalRequired => approval == "untrusted",
        Access::AutoAcceptEdits | Access::Auto => approval == "on-request",
        Access::FullAccess => approval.is_object(),
    };
    if !default_approval {
        permissions.approval_policy = Some(approval.clone());
    }
    if sandbox.as_object().is_none_or(|fields| fields.len() > 1) {
        permissions.sandbox_policy = Some(sandbox.clone());
    }
    permissions
}

fn inputs(params: &Value) -> Vec<Input> {
    params["input"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|input| match input["type"].as_str() {
            Some("text") => Input::Text(text(&input["text"])),
            Some("image") => Input::Image(text(&input["url"])),
            other => panic!("unsupported input {other:?}"),
        })
        .collect()
}

fn turn_options(params: &Value) -> TurnOptions {
    let mut turn = TurnOptions::new(
        text(&params["threadId"]),
        text(&params["model"]),
        permissions(params),
        inputs(params),
    );
    let optional = |key: &str| params[key].as_str().map(str::to_owned);
    turn.cwd = optional("cwd");
    turn.reasoning_effort = optional("effort");
    turn.service_tier = optional("serviceTier");
    turn.cyber_access_program = optional("cyberAccessProgram");
    turn.reasoning_summary = optional("summary").filter(|summary| summary != "auto");
    turn.additional_context = params.get("additionalContext").cloned();
    turn.message_id = optional("clientUserMessageId");
    turn.trigger = match params["turnTrigger"].as_str() {
        Some("user") => Some(Trigger::User),
        Some("automation") => Some(Trigger::Automation),
        Some("agent") => Some(Trigger::Agent),
        _ => None,
    };
    if params["collaborationMode"]["mode"] == "plan" {
        turn.mode = Mode::Plan;
    }
    turn
}

/// The call that makes the client send `frame`. `rest` is what the transcript does next.
fn call(client: &Codex, frame: &Value, rest: &[Value]) -> Call {
    let client = client.clone();
    let params = frame["params"].clone();
    let method = text(&frame["method"]);
    let thread = text(&params["threadId"]);
    // A revert lists turns first; what it keeps follows from the recorded answer.
    let kept = (method == "thread/turns/list").then(|| {
        let listed: Vec<String> = rest
            .iter()
            .find_map(|entry| entry["frame"]["result"]["data"].as_array())
            .into_iter()
            .flatten()
            .map(|turn| text(&turn["id"]))
            .collect();
        let before = rest
            .iter()
            .find_map(|entry| entry["frame"]["params"]["beforeTurnId"].as_str())
            .unwrap_or_default()
            .to_owned();
        let index = listed.iter().position(|id| *id == before);
        index.and_then(|index| listed.get(index + 1).cloned())
    });
    tokio::spawn(async move {
        match method.as_str() {
            "config/read" => client.read_config(params["cwd"].as_str()).await.map(drop),
            "thread/start" => client
                .start_thread(&thread_options(&params))
                .await
                .map(drop),
            "thread/resume" => client
                .resume_thread(&thread, &thread_options(&params))
                .await
                .map(drop),
            "thread/name/set" => {
                client
                    .set_thread_name(&thread, &text(&params["name"]))
                    .await
            }
            "thread/read" => client.read_thread(&thread).await.map(drop),
            "thread/turns/list" => {
                let limit = params["limit"].as_u64().unwrap() as usize;
                match kept.flatten() {
                    Some(kept) => client
                        .revert_after(&thread, &kept, limit - 1)
                        .await
                        .map(drop),
                    None => client.revert_turns(&thread, limit).await,
                }
            }
            "turn/start" => client.start_turn(turn_options(&params)).await.map(drop),
            "turn/steer" => {
                client
                    .steer(
                        &thread,
                        &text(&params["expectedTurnId"]),
                        inputs(&params),
                        &text(&params["clientUserMessageId"]),
                    )
                    .await
            }
            "turn/interrupt" => client.interrupt(&thread, &text(&params["turnId"])).await,
            other => panic!("no call makes the client send {other}"),
        }
    })
}

/// Answers a server request the way the recording did, if the client surfaced it.
async fn answer(client: &Codex, request: &Value, result: &Value, log: &Arc<Mutex<Vec<Event>>>) {
    let params = &request["params"];
    let id = params["approvalId"]
        .as_str()
        .or_else(|| params["itemId"].as_str())
        .unwrap_or_default();
    let surfaced = log.lock().unwrap().iter().any(|event| match &event.kind {
        EventKind::ApprovalRequested(approval) => approval.request_id == id,
        EventKind::QuestionsAsked(questions) => questions.request_id == id,
        _ => false,
    });
    if !surfaced {
        return;
    }
    if let Some(answers) = result["answers"].as_object() {
        let answers: BTreeMap<String, Value> = answers
            .iter()
            .map(|(id, answer)| (id.clone(), answer["answers"].clone()))
            .collect();
        client.answer_questions(id, answers).await.unwrap();
    } else {
        let decision: Decision = serde_json::from_value(result["decision"].clone()).unwrap();
        client.resolve_approval(id, decision).await.unwrap();
    }
}

async fn replay(scenario: &str) -> Vec<Event> {
    let entries = entries(scenario);
    let log = Arc::new(Mutex::new(Vec::new()));
    let mut connection: Option<Connection> = None;
    let mut calls: Vec<Call> = Vec::new();
    let mut server_requests: BTreeMap<String, Value> = BTreeMap::new();

    for (index, entry) in entries.iter().enumerate() {
        let what = format!("{scenario} entry {index} {}", entry["label"]);
        let frame = &entry["frame"];
        match entry["type"].as_str() {
            Some("expect_outbound") => {
                let method = frame["method"].as_str();
                if method == Some("initialize") {
                    connection = Some(Connection::open());
                }
                let open = connection.as_mut().expect("initialize comes first");
                if let Some(method) = method {
                    if method != "initialize" && !AUTOMATIC.contains(&method) {
                        open.connected(&log).await;
                        let client = open.client.as_ref().unwrap();
                        calls.push(call(client, frame, &entries[index + 1..]));
                    }
                } else {
                    let request = &server_requests[&frame["id"].to_string()];
                    let client = open.client.as_ref().unwrap();
                    answer(client, request, &frame["result"], &log).await;
                }
                let got = open.server.recv(&what).await;
                let mut expected = frame.clone();
                if method == Some("initialize") {
                    expected["params"]["clientInfo"] = json!({
                        "name": "vanish",
                        "title": "Vanish",
                        "version": env!("CARGO_PKG_VERSION"),
                    });
                }
                assert_eq!(got, expected, "{what}");
            }
            Some("emit_inbound") => {
                let open = connection.as_mut().expect("initialize comes first");
                open.server.send(frame).await;
                let is_response = frame.get("method").is_none();
                let next = entries[index + 1..]
                    .iter()
                    .find(|entry| entry["type"] != "emit_inbound");
                // A call with more requests of its own cannot finish yet.
                let continues = next.is_some_and(|next| {
                    next["type"] == "expect_outbound"
                        && next["frame"]["method"]
                            .as_str()
                            .is_some_and(|m| m != "initialized" && AUTOMATIC.contains(&m))
                });
                if is_response {
                    if open.connecting.is_none() && !continues {
                        for call in calls.drain(..) {
                            within(&what, call)
                                .await
                                .unwrap()
                                .unwrap_or_else(|error| panic!("{what}: {error}"));
                        }
                    }
                } else if frame.get("id").is_some() {
                    server_requests.insert(frame["id"].to_string(), frame.clone());
                }
                let acts_next = entries
                    .get(index + 1)
                    .is_some_and(|next| next["type"] == "expect_outbound");
                if acts_next && open.client.is_some() {
                    open.server.barrier().await;
                }
            }
            Some("runtime_exit") => {
                if let Some(open) = connection.take() {
                    open.exit().await;
                }
            }
            _ => {}
        }
    }
    if let Some(mut open) = connection.take() {
        open.connected(&log).await;
        open.server.barrier().await;
        open.exit().await;
    }
    log.lock().unwrap().clone()
}

/// What `dump_ts_projection.ts` records for an item, reduced to what this crate reports.
fn ts_items(dump: &Value) -> Vec<Value> {
    let mut items = Vec::new();
    for thread in dump["threads"].as_array().unwrap() {
        for item in thread["items"].as_array().unwrap() {
            let keys: &[&str] = match item["type"].as_str().unwrap() {
                "assistant_message" => &["text", "phase"],
                "reasoning" => &["text"],
                "command_execution" => &["status", "input", "output", "exitCode"],
                "file_change" => &["status", "diffStr"],
                "web_search" => &["patterns"],
                "todo_list" => &["steps"],
                "proposed_plan" => &["markdown"],
                "approval_request" => &["requestKind", "prompt", "reason"],
                "user_input_request" => &["questions"],
                // Turns, checkpoints and subagent cards are built by the orchestrator.
                _ => continue,
            };
            let mut kept = Map::new();
            for key in ["type", "nativeItemId", "nativeThreadId"]
                .iter()
                .chain(keys)
            {
                // A subagent's approval is filed under its parent thread.
                if *key == "nativeThreadId" && item["type"] == "approval_request" {
                    continue;
                }
                if let Some(value) = item.get(*key).filter(|value| !value.is_null()) {
                    kept.insert((*key).to_owned(), value.clone());
                }
            }
            items.push(Value::from(kept));
        }
    }
    items
}

/// The same projection of our events: one entry per item, updated in place.
fn our_items(events: &[Event]) -> Vec<Value> {
    let mut items: Vec<(String, Value)> = Vec::new();
    let mut put = |key: String, item: Value| match items.iter_mut().find(|(k, _)| *k == key) {
        Some((_, known)) => *known = item,
        None => items.push((key, item)),
    };
    for event in events {
        let thread = event.thread_id.clone().unwrap_or_default();
        match &event.kind {
            EventKind::Text {
                item_id,
                text,
                phase,
            } => {
                let mut item = json!({
                    "type": "assistant_message", "nativeItemId": item_id,
                    "nativeThreadId": thread, "text": text,
                });
                if let Some(phase) = phase {
                    item["phase"] = phase.as_str().into();
                }
                put(format!("text {item_id}"), item);
            }
            EventKind::Reasoning {
                item_id,
                part,
                text,
            } => put(
                format!("reasoning {item_id} {part}"),
                json!({ "type": "reasoning", "nativeItemId": item_id, "nativeThreadId": thread,
                        "text": text }),
            ),
            EventKind::ToolStarted(call) | EventKind::ToolFinished(call) => {
                let mut item = json!({ "nativeItemId": call.item_id, "nativeThreadId": thread });
                match &call.tool {
                    Tool::Command {
                        command,
                        output,
                        exit_code,
                        ..
                    } => {
                        item["type"] = "command_execution".into();
                        item["status"] = serde_json::to_value(call.status).unwrap();
                        item["input"] = command.as_str().into();
                        if let Some(output) = output {
                            item["output"] = output.as_str().into();
                        }
                        if let Some(code) = exit_code {
                            item["exitCode"] = (*code).into();
                        }
                    }
                    Tool::FileChange { patch, .. } => {
                        item["type"] = "file_change".into();
                        item["status"] = serde_json::to_value(call.status).unwrap();
                        item["diffStr"] = patch.as_str().into();
                    }
                    Tool::WebSearch { queries } => {
                        item["type"] = "web_search".into();
                        item["patterns"] = json!(queries);
                    }
                    _ => continue,
                }
                put(format!("tool {thread} {}", call.item_id), item);
            }
            EventKind::TodoList { steps, .. } => {
                let turn = event.turn_id.clone().unwrap_or_default();
                let steps: Vec<Value> = steps
                    .iter()
                    .enumerate()
                    .map(|(index, step)| {
                        json!({ "id": format!("step-{}", index + 1), "text": step.text,
                                "status": step.status })
                    })
                    .collect();
                put(
                    format!("todo {turn}"),
                    json!({ "type": "todo_list", "nativeItemId": format!("turn-plan:{turn}"),
                            "nativeThreadId": thread, "steps": steps }),
                );
            }
            EventKind::Plan { item_id, markdown } => put(
                format!("plan {item_id}"),
                json!({ "type": "proposed_plan", "nativeItemId": item_id,
                        "nativeThreadId": thread, "markdown": markdown }),
            ),
            EventKind::ApprovalRequested(approval) => {
                let kind = match approval.kind {
                    ApprovalKind::McpElicitation => json!("mcp-elicitation"),
                    kind => serde_json::to_value(kind).unwrap(),
                };
                let mut item = json!({
                    "type": "approval_request", "nativeItemId": approval.item_id,
                    "requestKind": kind,
                });
                if let Some(prompt) = &approval.prompt {
                    item["prompt"] = prompt.as_str().into();
                }
                if let Some(reason) = &approval.reason {
                    item["reason"] = reason.as_str().into();
                }
                put(format!("approval {}", approval.request_id), item);
            }
            EventKind::QuestionsAsked(request) => {
                let questions: Vec<Value> = request
                    .questions
                    .iter()
                    .map(|question| {
                        json!({ "id": question.id, "header": question.header,
                                "question": question.question, "options": question.options })
                    })
                    .collect();
                put(
                    format!("questions {}", request.request_id),
                    json!({ "type": "user_input_request", "nativeItemId": request.item_id,
                            "nativeThreadId": thread, "questions": questions }),
                );
            }
            _ => {}
        }
    }
    items.into_iter().map(|(_, item)| item).collect()
}

/// Per thread, in the order the items appeared.
fn by_thread(items: Vec<Value>) -> BTreeMap<String, Vec<Value>> {
    let mut threads: BTreeMap<String, Vec<Value>> = BTreeMap::new();
    for item in items {
        threads
            .entry(text(&item["nativeThreadId"]))
            .or_default()
            .push(item);
    }
    threads
}

fn ts_turns(dump: &Value) -> BTreeMap<String, Value> {
    let mut turns = BTreeMap::new();
    for thread in dump["threads"].as_array().unwrap() {
        for turn in thread["providerTurns"].as_array().unwrap() {
            turns.insert(
                text(&turn["nativeTurnId"]),
                json!({ "status": turn["status"], "usage": turn["tokenUsage"] }),
            );
        }
    }
    turns
}

fn our_turns(events: &[Event]) -> BTreeMap<String, Value> {
    let mut turns: BTreeMap<String, Value> = BTreeMap::new();
    for event in events {
        let Some(turn) = &event.turn_id else {
            continue;
        };
        let entry = turns
            .entry(turn.clone())
            .or_insert_with(|| json!({ "status": "running", "usage": null }));
        match &event.kind {
            EventKind::TurnEnded { status, .. } => {
                entry["status"] = match status {
                    TurnStatus::Completed => "completed",
                    TurnStatus::Interrupted => "interrupted",
                    TurnStatus::Failed => "failed",
                }
                .into();
            }
            EventKind::Usage(usage) => {
                let mut usage = serde_json::to_value(usage).unwrap();
                usage
                    .as_object_mut()
                    .unwrap()
                    .remove("totalProcessedTokens");
                entry["usage"] = usage;
            }
            _ => {}
        }
    }
    turns
}

async fn matches_typescript(scenario: &str) {
    let events = replay(scenario).await;
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/ts")
        .join(format!("{scenario}.json"));
    let dump: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    assert_eq!(
        by_thread(our_items(&events)),
        by_thread(ts_items(&dump)),
        "{scenario} items"
    );
    let expected = ts_turns(&dump);
    let mut ours = our_turns(&events);
    ours.retain(|turn, _| expected.contains_key(turn));
    assert_eq!(ours, expected, "{scenario} turns");
}

macro_rules! scenarios {
    ($($name:ident)*) => {$(
        #[tokio::test]
        async fn $name() {
            matches_typescript(stringify!($name)).await;
        }
    )*};
}

scenarios! {
    codex_model_reroute command_output_streaming message_steering multi_turn plan_questions
    proposed_plan queued_turn simple subagent subagent_continue subagent_v2 subagent_v2_approval
    subagent_v2_nested subagent_v2_nested_approval thread_rollback thread_rollback_after_restart
    thread_rollback_to_stopped_turn todo_list tool_call_read_only_on_request
    tool_call_restricted_granular tool_call_workspace_never turn_interrupt
    turn_interrupt_mid_tool web_search
}

/// These have no TypeScript projection dump; the client must still send the recorded frames.
#[tokio::test]
async fn resume_and_delegated_transcripts_send_the_recorded_frames() {
    for scenario in ["provider_thread_resume", "delegated_task_status"] {
        let events = replay(scenario).await;
        assert!(
            events.iter().any(|event| matches!(
                event.kind,
                EventKind::TurnEnded {
                    status: TurnStatus::Completed,
                    ..
                }
            )),
            "{scenario}"
        );
    }
}
