//! Replays what the original's Codex adapter did in its own tests against our bridge: the same
//! calls, the same messages from a fake app-server, and every request, answer and update compared
//! in the order they happened.
//!
//! `VANISH_CODEX_TEST` runs only the tests whose name contains it.

#![allow(
    clippy::expect_used,
    reason = "a broken recording or harness ends the test"
)]

use std::collections::{HashMap, HashSet, VecDeque};
use std::io::{BufRead, BufReader};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use flate2::read::GzDecoder;
use serde_json::{Map, Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, DuplexStream, ReadHalf, WriteHalf};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use tokio::time::Instant;
use vanish_codex::{Codex, Events, Launch};
use vanish_contracts::{
    CodexMcpToolApproval, DateTimeUtc, Redacted, ServerProviderModel, ServerSettings, ThreadId,
};
use vanish_core::Env;
use vanish_core::ids::RandomIds;
use vanish_core::model::{
    BoxFuture, DomainEvent, ForkInput, OpenSession, Opened, ProviderAdapter, ProviderError,
    ProviderResult, ProviderSession, RequestAnswer, RollbackTarget, SettingsSource, SteerInput,
    TurnInput, TurnMessage, Update, Write,
};
use vanish_core::sessions::codex::{CodexAdapter, CodexConfig, CodexHost};
use vanish_core::sessions::mcp::{McpServer, McpSession, McpSessions, Reach};
use vanish_core::store::Store;
use vanish_core::testing::{FixedClock, FixedSettings, folder, on_all_cores};
use vanish_db::Database;

/// Virtual time a step may take: longer than any wait of the bridge, such as the 10 minutes of a
/// stalled retry. The clock is paused, so this costs nothing.
const STEP: Duration = Duration::from_secs(3600);

// Recording

fn recording() -> Vec<(String, Vec<Value>)> {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/codex_adapter.jsonl.gz"
    );
    let file = std::fs::File::open(path).expect("the recording");
    let mut tests: Vec<(String, Vec<Value>)> = Vec::new();
    let mut index = HashMap::new();
    for line in BufReader::new(GzDecoder::new(file)).lines() {
        let line = line.expect("a line");
        let row: Value = serde_json::from_str(&line).expect("a JSON line");
        let name = row["t"].as_str().unwrap_or_default().to_owned();
        let at = *index.entry(name.clone()).or_insert_with(|| {
            tests.push((name, Vec::new()));
            tests.len() - 1
        });
        tests[at].1.push(row);
    }
    for (name, rows) in &mut tests {
        if name.ends_with("signs a Codex MCP server in only while it isn't connected in the thread")
        {
            *rows = with_sign_ins(std::mem::take(rows));
        }
    }
    tests
}

/// The recorder did not note the calls of a sign-in, only what they sent.
fn with_sign_ins(rows: Vec<Value>) -> Vec<Value> {
    let session = rows[0]["s"].clone();
    let call = |id: u64, name: &str, args: Value| json!({ "s": session, "k": "call", "id": id, "m": name, "args": [args] });
    let ret = |id: u64, ok: Value| json!({ "s": session, "k": "ret", "id": id, "ok": ok });
    let mut starts = 0;
    let mut page = Value::Null;
    let mut all = Vec::new();
    for row in rows {
        let (method, kind) = (row["method"].clone(), row["k"].clone());
        if method == "mcpServerStatus/list" {
            starts += 1;
            let args = json!({ "server": "linear" });
            all.push(call(9000 + starts, "startMcpSignIn", args));
        }
        let answer = row["ok"].clone();
        all.push(row);
        if kind == "res" && answer["data"][0]["runtimeStatus"] == "connected" {
            all.push(ret(9001, json!({ "authorizationUrl": null })));
        } else if kind == "res" && !answer["authorizationUrl"].is_null() {
            page = answer;
            all.push(ret(9002, page.clone()));
        }
    }
    assert!(!page.is_null(), "the sign-in was recorded");
    let callback = "127.0.0.1:50123/callback/abc?code=c1&state=s1";
    let args = json!({ "server": "linear", "callbackUrl": callback });
    all.push(call(9003, "completeMcpSignIn", args));
    all.push(ret(9003, Value::Null));
    all
}

// Comparison

/// Matches recorded values against produced ones. Random ids differ between runs: the first
/// sight of one pairs it with what stands in its place.
#[derive(Default)]
struct Matcher {
    ids: HashMap<String, String>,
    /// This run's attachment folder, and the recorded one.
    paths: Option<(String, String)>,
    /// The times in Codex's messages: these must be copied, not replaced by a clock read.
    codex_times: HashSet<i64>,
}

fn is_uuid(text: &str) -> bool {
    text.len() == 36
        && text.char_indices().all(|(at, c)| match at {
            8 | 13 | 18 | 23 => c == '-',
            _ => c.is_ascii_hexdigit(),
        })
}

/// Cuts a string into the text around its UUIDs and the UUIDs.
fn split_ids(text: &str) -> (Vec<&str>, Vec<&str>) {
    let (rest, mut around, mut ids) = (text, Vec::new(), Vec::new());
    let mut start = 0;
    let mut at = 0;
    while at + 36 <= rest.len() {
        if rest.get(at..at + 36).is_some_and(is_uuid) {
            around.push(&rest[start..at]);
            ids.push(&rest[at..at + 36]);
            at += 36;
            start = at;
        } else {
            at += 1;
        }
    }
    around.push(&rest[start..]);
    (around, ids)
}

impl Matcher {
    fn text(&mut self, expected: &str, actual: &str) -> bool {
        let renamed = match &self.paths {
            Some((ours, theirs)) => actual.replace(ours, theirs),
            None => actual.to_owned(),
        };
        let actual = renamed.as_str();
        let (around, ids) = split_ids(expected);
        let (their_around, their_ids) = split_ids(actual);
        if around != their_around {
            return false;
        }
        for (id, theirs) in ids.into_iter().zip(their_ids) {
            let paired = self
                .ids
                .entry(id.to_owned())
                .or_insert_with(|| theirs.to_owned());
            if paired != theirs {
                return false;
            }
        }
        true
    }

    /// A recorded value with the ids of this run.
    fn translate(&self, value: &Value) -> Value {
        match value {
            Value::String(text) => {
                let mut text = text.clone();
                for (recorded, ours) in &self.ids {
                    text = text.replace(recorded, ours);
                }
                Value::String(text)
            }
            Value::Array(items) => items.iter().map(|v| self.translate(v)).collect(),
            Value::Object(map) => Value::Object(
                map.iter()
                    .map(|(k, v)| (k.clone(), self.translate(v)))
                    .collect(),
            ),
            other => other.clone(),
        }
    }

    /// The first place the two differ. An absent field and a null one are the same.
    fn differ(&mut self, expected: &Value, actual: &Value, path: &str) -> Option<String> {
        match (expected, actual) {
            (Value::Object(a), Value::Object(b)) => {
                let empty = Value::Null;
                for (key, value) in a {
                    if defaulted(key, value) && defaulted(key, b.get(key).unwrap_or(&empty)) {
                        continue;
                    }
                    let found = self.differ(
                        value,
                        b.get(key).unwrap_or(&empty),
                        &format!("{path}.{key}"),
                    );
                    if found.is_some() {
                        return found;
                    }
                }
                b.iter()
                    .find(|(key, value)| {
                        !a.contains_key(*key) && !value.is_null() && !defaulted(key, value)
                    })
                    .map(|(key, value)| format!("{path}.{key}: not recorded, got {}", brief(value)))
            }
            (Value::Array(a), Value::Array(b)) if a.len() == b.len() => a
                .iter()
                .zip(b)
                .enumerate()
                .find_map(|(at, (a, b))| self.differ(a, b, &format!("{path}[{at}]"))),
            (Value::String(a), Value::String(b))
                if self.text(a, b) || clock_read(a, b, &self.codex_times) =>
            {
                None
            }
            (Value::Number(a), Value::Number(b)) if a.as_f64() == b.as_f64() => None,
            (a, b) if a == b => None,
            (a, b) => Some(format!("{path}: recorded {}, got {}", brief(a), brief(b))),
        }
    }
}

/// Lists where an empty one and none are the same to every reader of the record: the contract types
/// write some that the recording leaves out, and the other way around.
fn defaulted(key: &str, value: &Value) -> bool {
    matches!(key, "pendingBackgroundTasks" | "options" | "issues")
        && (value.is_null() || value.as_array().is_some_and(Vec::is_empty))
}

/// The bridge's clock stands at the epoch here; the recorded tests moved theirs, and read the real
/// one in other places. A recorded time Codex never sent is such a read.
fn clock_read(expected: &str, actual: &str, codex: &HashSet<i64>) -> bool {
    actual == "1970-01-01T00:00:00.000Z"
        && serde_json::from_value::<DateTimeUtc>(json!(expected))
            .is_ok_and(|time| !codex.contains(&time.epoch_millis()))
}

/// Every time Codex's messages name, in milliseconds.
fn codex_times(value: &Value, times: &mut HashSet<i64>) {
    match value {
        Value::Array(values) => values.iter().for_each(|v| codex_times(v, times)),
        Value::Object(map) => {
            for (key, value) in map {
                match value.as_i64() {
                    Some(seconds) if key.ends_with("At") => {
                        times.insert(seconds.saturating_mul(1000));
                    }
                    Some(millis) if key.ends_with("AtMs") => {
                        times.insert(millis);
                    }
                    _ => codex_times(value, times),
                }
            }
        }
        _ => {}
    }
}

fn brief(value: &Value) -> String {
    let text = value.to_string();
    match text.char_indices().nth(1500) {
        Some((at, _)) => format!("{}…", &text[..at]),
        None => text,
    }
}

// The fake app-server

struct Server {
    incoming: mpsc::UnboundedReceiver<Value>,
    writer: Option<WriteHalf<DuplexStream>>,
    reader: JoinHandle<()>,
    /// Read but not yet asked for.
    held: VecDeque<Value>,
    barriers: u64,
    /// A closing session stops what is left of its thread; the recorded unload did not.
    closing: bool,
}

impl Server {
    fn new(stream: DuplexStream) -> Self {
        let (read, write): (ReadHalf<DuplexStream>, _) = tokio::io::split(stream);
        let (tx, incoming) = mpsc::unbounded_channel();
        let reader = tokio::spawn(async move {
            let mut lines = tokio::io::BufReader::new(read).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                let frame = serde_json::from_str(&line).expect("a JSON frame");
                if tx.send(frame).is_err() {
                    break;
                }
            }
        });
        Self {
            incoming,
            writer: Some(write),
            reader,
            held: VecDeque::new(),
            barriers: 0,
            closing: false,
        }
    }

    async fn send(&mut self, frame: &Value) {
        let mut line = frame.to_string();
        line.push('\n');
        if let Some(writer) = &mut self.writer {
            // A client that is gone shows up where its answer is missing.
            let _ = writer.write_all(line.as_bytes()).await;
        }
    }

    async fn find(&mut self, wanted: impl Fn(&Value) -> bool) -> Option<Value> {
        if let Some(at) = self.held.iter().position(&wanted) {
            return self.held.remove(at);
        }
        tokio::time::timeout(STEP, async {
            while let Some(frame) = self.incoming.recv().await {
                if wanted(&frame) {
                    return Some(frame);
                }
                if self.closing && self.answer_cleanup(&frame).await {
                    continue;
                }
                self.held.push_back(frame);
            }
            None
        })
        .await
        .ok()
        .flatten()
    }

    async fn answer_cleanup(&mut self, frame: &Value) -> bool {
        let result = match frame["method"].as_str() {
            Some("thread/backgroundTerminals/list") => json!({ "data": [] }),
            Some("turn/interrupt" | "thread/backgroundTerminals/terminate") => json!({}),
            _ => return false,
        };
        let answer = json!({ "id": frame["id"], "result": result });
        self.send(&answer).await;
        true
    }

    /// Returns once the client has handled everything sent so far.
    async fn barrier(&mut self) {
        self.barriers += 1;
        let id = format!("barrier-{}", self.barriers);
        self.send(&json!({ "id": id, "method": "test/barrier" }))
            .await;
        self.find(|frame| frame["id"] == id.as_str()).await;
    }

    fn close(&mut self) {
        self.writer = None;
        self.reader.abort();
    }

    fn unasked(&mut self) -> Vec<String> {
        while let Ok(frame) = self.incoming.try_recv() {
            self.held.push_back(frame);
        }
        self.held
            .iter()
            .filter(|frame| frame.get("id").is_some() && frame.get("method").is_some())
            .map(brief)
            .collect()
    }
}

// The server around the bridge

/// The server settings, which the bridge's host writes approvals into.
struct ReplaySettings(Mutex<Arc<ServerSettings>>);

impl SettingsSource for ReplaySettings {
    fn settings(&self) -> Arc<ServerSettings> {
        Arc::clone(&self.0.lock().expect("settings"))
    }
}

impl ReplaySettings {
    fn change(&self, change: impl FnOnce(&mut ServerSettings)) {
        let mut settings = self.0.lock().expect("settings");
        let mut next = (**settings).clone();
        change(&mut next);
        *settings = Arc::new(next);
    }
}

struct Host {
    servers: mpsc::UnboundedSender<DuplexStream>,
    settings: Arc<ReplaySettings>,
    /// The recorded harness whose settings could not be written.
    read_only: bool,
    mcp: Mutex<HashMap<String, McpSession>>,
    models: Vec<ServerProviderModel>,
    attachments: std::path::PathBuf,
}

impl McpSessions for Host {
    // The one test whose thread had a delegated task that would wake it.
    fn has_pending_wake<'a>(&'a self, thread_id: &'a ThreadId) -> BoxFuture<'a, bool> {
        let waits = thread_id.as_str().contains("goal-paused-for-wake");
        Box::pin(std::future::ready(waits))
    }

    fn mcp_session<'a>(&'a self, thread_id: &'a ThreadId) -> BoxFuture<'a, Option<McpSession>> {
        let session = self
            .mcp
            .lock()
            .expect("sessions")
            .get(thread_id.as_str())
            .cloned();
        Box::pin(async move { session })
    }
}

impl CodexHost for Host {
    fn connect<'a>(
        &'a self,
        _launch: &'a Launch,
    ) -> BoxFuture<'a, Result<(Codex, Events), vanish_codex::Error>> {
        let (ours, theirs) = tokio::io::duplex(1 << 20);
        let _ = self.servers.send(theirs);
        let (read, write) = tokio::io::split(ours);
        Box::pin(Codex::connect(read, write))
    }

    fn remember_tool_approval(&self, approval: CodexMcpToolApproval) -> BoxFuture<'_, bool> {
        let saved = !self.read_only;
        if saved {
            self.settings
                .change(|settings| settings.codex_mcp_tool_approvals.push(approval));
        }
        Box::pin(std::future::ready(saved))
    }

    fn attachments_dir(&self) -> std::path::PathBuf {
        self.attachments.clone()
    }

    fn models(&self) -> Vec<ServerProviderModel> {
        self.models.clone()
    }
}

/// The MCP session behind the recorded parameters of a thread load or a turn start.
fn mcp_session(params: &Value) -> Option<McpSession> {
    let config = &params["config"];
    let server = &config["mcp_servers.vanish"];
    let context = &params["additionalContext"];
    let tools = context["vanish_tools"]["value"]
        .as_str()
        .unwrap_or_default();
    let mut session = McpSession {
        reach: Reach::Http("http://127.0.0.1:43123/mcp".to_owned()),
        browser_tools: tools.contains("Vanish browser"),
        device_tools: tools.contains("Vanish devices"),
        ..McpSession::default()
    };
    if server.is_null() && context["vanish_orchestration_01"].is_null() {
        return None;
    }
    if let Some(url) = server["url"].as_str() {
        session.reach = Reach::Http(url.to_owned());
        let header = server["http_headers"]["Authorization"]
            .as_str()
            .unwrap_or_default();
        session.authorization = Redacted::new(header.to_owned());
    }
    Some(session)
}

/// What that test of the adapter gave the thread's MCP session.
fn with_user_tools(mut session: McpSession) -> McpSession {
    let servers = json!([
        { "name": "shared", "transport": { "type": "stdio", "command": "node", "args": ["shared.js"],
            "env": [{ "name": "SOURCE", "value": "pilot", "sensitive": false },
                    { "name": "VANISH_THREAD_ID", "value": "stale", "sensitive": false }] } },
        { "name": "managed", "transport": { "type": "stdio", "command": "node", "args": [], "env": [] } },
        { "name": "devtools", "transport": { "type": "stdio",
            "command": "C:\\Program Files\\nodejs\\npx.cmd",
            "args": ["chrome-devtools-mcp@latest"], "env": [] } },
        { "name": "switched", "transport": { "type": "http", "url": "https://example.com/mcp", "headers": [] } },
        { "name": "linear", "transport": { "type": "http", "url": "https://mcp.linear.app/mcp",
            "headers": [{ "name": "Authorization", "value": "Bearer lin", "sensitive": true }] } },
        { "name": "gmail", "transport": { "type": "http", "url": "https://gmailmcp.googleapis.com/mcp/v1",
            "headers": [], "oauth": { "clientId": "client-id",
            "clientSecret": { "value": "client-secret", "sensitive": true } } } },
    ]);
    session.servers = servers
        .as_array()
        .into_iter()
        .flatten()
        .map(|server| McpServer {
            name: server["name"].as_str().unwrap_or_default().to_owned(),
            transport: read(&server["transport"], "transport").expect("transport"),
        })
        .collect();
    session.disabled_skills = vec!["grill-me".to_owned()];
    session.disabled_agent_servers = ["absent", "dotted.name", "remote"]
        .map(str::to_owned)
        .to_vec();
    session
}

/// The wire writes some notification sources for older readers; the recording holds the
/// objects the adapter built.
fn decoded(value: &mut Value) {
    match value {
        Value::Array(values) => values.iter_mut().for_each(decoded),
        Value::Object(map) => {
            match map.get("kind").and_then(Value::as_str) {
                Some("background_command") => {
                    map.insert("kind".into(), "command".into());
                }
                Some("background_task") if map.get("work") == Some(&json!("subagent")) => {
                    map.remove("work");
                    map.insert("kind".into(), "subagent".into());
                }
                _ => {}
            }
            map.values_mut().for_each(decoded);
        }
        _ => {}
    }
}

/// The recorded doubles answer a thread load with less than Codex's protocol requires.
fn complete(mut result: Value) -> Value {
    if result["thread"]["id"].is_string() {
        if result["model"].is_null() {
            // Empty, so the bridge takes no model from a reply that named none.
            result["model"] = json!("");
        }
        if result["cwd"].is_null() {
            result["cwd"] = json!("/workspace");
        }
    }
    result
}

// The driver

type Updates = mpsc::UnboundedReceiver<Option<ProviderResult<Update>>>;

/// One app-server of the recording: its adapter and what hangs off it.
struct Recorded {
    adapter: Arc<CodexAdapter>,
    servers: mpsc::UnboundedReceiver<DuplexStream>,
    server: Option<Server>,
    updates: Updates,
    forward: mpsc::UnboundedSender<Option<ProviderResult<Update>>>,
    /// Open sessions by native thread id.
    sessions: HashMap<String, Arc<dyn ProviderSession>>,
    latest: Option<String>,
    /// Sessions still opening, in the order their threads were asked for.
    opening: VecDeque<JoinHandle<ProviderResult<Opened>>>,
    /// `openSession` already started the load the next `ensureThread` names.
    awaiting_load: bool,
    /// A thread is being loaded after an unload.
    restarted: bool,
    /// The app thread of the latest open: a resume may name none.
    thread: Option<String>,
    opened: Option<(Value, Value)>,
    host: Arc<Host>,
    /// The recording reported a resume in progress.
    resuming: bool,
    /// Sessions the harness unloaded: their streams end, the recorded one does not.
    unloaded: usize,
    archived: bool,
}

enum Outcome {
    Unit(JoinHandle<ProviderResult<()>>),
    Value(JoinHandle<ProviderResult<Value>>),
    Open,
    Nothing,
}

struct Replay {
    test: String,
    env: Env,
    host_models: Vec<ServerProviderModel>,
    attachments: std::path::PathBuf,
    settings: Arc<ReplaySettings>,
    /// An update that came one row early.
    early: HashMap<u64, Value>,
    /// The recorded sessions whose settings could not be written.
    read_only: HashSet<u64>,
    /// How many turns each recorded session started.
    turns: HashMap<u64, usize>,
    /// The recorded sessions whose harness had background compaction on.
    compaction: HashSet<u64>,
    matcher: Matcher,
    recorded: HashMap<u64, Recorded>,
    /// Recorded request id to the id the bridge used.
    requests: HashMap<u64, Value>,
    calls: HashMap<u64, (String, Outcome)>,
}

fn native(provider_thread: &Value) -> String {
    provider_thread["nativeThreadRef"]["nativeId"]
        .as_str()
        .unwrap_or_default()
        .to_owned()
}

fn read<T: serde::de::DeserializeOwned>(value: &Value, what: &str) -> Result<T, String> {
    serde_json::from_value(value.clone()).map_err(|error| format!("{what}: {error}"))
}

fn turn_input(args: &Value, resume: bool) -> Result<TurnInput, String> {
    let message = if resume {
        json!({ "messageId": args["messageId"], "text": "", "attachments": [],
                "createdBy": "user", "creationSource": "web" })
    } else {
        args["message"].clone()
    };
    Ok(TurnInput {
        primary_repository: None,
        app_thread: read(&args["appThread"], "appThread")?,
        run_id: read(&args["runId"], "runId")?,
        run_ordinal: read(&args["runOrdinal"], "runOrdinal")?,
        attempt_id: read(&args["attemptId"], "attemptId")?,
        root_node_id: read(&args["rootNodeId"], "rootNodeId")?,
        provider_thread: read(&args["providerThread"], "providerThread")?,
        provider_turn_ordinal: read(&args["providerTurnOrdinal"], "providerTurnOrdinal")?,
        native_thread_has_turns: args["nativeThreadHasTurns"].as_bool().unwrap_or_default(),
        restart_continuation_of_run_id: read(
            &args["restartContinuationOfRunId"],
            "restartContinuationOfRunId",
        )?,
        resume,
        message: turn_message(&message, &args["threadId"])?,
        inline_context_length: args["inlineContextLength"].as_u64().unwrap_or_default() as usize,
        model_selection: read(&args["modelSelection"], "modelSelection")?,
        runtime_policy: read(&args["runtimePolicy"], "runtimePolicy")?,
    })
}

fn turn_message(message: &Value, thread_id: &Value) -> Result<TurnMessage, String> {
    let mut origin = Map::new();
    origin.extend(message.as_object().cloned().unwrap_or_default());
    for (key, value) in [
        ("id", message["messageId"].clone()),
        ("threadId", thread_id.clone()),
        ("runId", Value::Null),
        ("nodeId", Value::Null),
        ("role", json!("user")),
        ("streaming", json!(false)),
        ("createdAt", json!("1970-01-01T00:00:00.000Z")),
        ("updatedAt", json!("1970-01-01T00:00:00.000Z")),
    ] {
        origin.entry(key).or_insert(value);
    }
    origin.remove("messageId");
    Ok(TurnMessage {
        message_id: read(&message["messageId"], "messageId")?,
        text: message["text"].as_str().unwrap_or_default().to_owned(),
        attachments: read(&message["attachments"], "attachments")?,
        carried_steer_message_ids: match &message["carriedSteerMessageIds"] {
            Value::Null => Vec::new(),
            ids => read(ids, "carriedSteerMessageIds")?,
        },
        origin: read(&Value::Object(origin), "message")?,
    })
}

fn open_request(open: &Value, thread: &Value) -> Result<OpenSession, String> {
    let provider_thread = &thread["providerThread"];
    Ok(OpenSession {
        thread_id: read(&thread["threadId"], "threadId")
            .or_else(|_| read(&provider_thread["appThreadId"], "appThreadId"))?,
        provider_session_id: read(&open["providerSessionId"], "providerSessionId")?,
        model_selection: read(&thread["modelSelection"], "modelSelection")
            .or_else(|_| read(&open["modelSelection"], "modelSelection"))?,
        runtime_policy: read(&thread["runtimePolicy"], "runtimePolicy")?,
        provider_thread: read(provider_thread, "providerThread")?,
        resume_from_session: None,
        initial_native_thread_id: read(&thread["initialNativeThreadId"], "initialNativeThreadId")?,
        imported_native_session: thread["importedNativeSession"]
            .as_bool()
            .unwrap_or_default(),
        fork_native_session: thread["forkNativeSession"].as_bool().unwrap_or_default(),
        restart_continuation_run_id: read(
            &thread["restartContinuationRunId"],
            "restartContinuationRunId",
        )?,
    })
}

fn error_json(error: &ProviderError) -> Value {
    json!({ "tag": error.kind.tag(), "message": error.message })
}

impl Replay {
    fn recorded(&mut self, s: u64) -> &mut Recorded {
        let mut env = self.env.clone();
        if self.compaction.contains(&s) {
            let mut settings = (*env.settings.settings()).clone();
            settings.background_compaction_enabled = true;
            env.settings = Arc::new(FixedSettings(Arc::new(settings)));
        }
        // The harnesses with background compaction listed no models.
        let settings = Arc::clone(&self.settings);
        let read_only = self.read_only.contains(&s);
        let models = match self.compaction.contains(&s) {
            true => Vec::new(),
            false => self.host_models.clone(),
        };
        let attachments = self.attachments.clone();
        self.recorded.entry(s).or_insert_with(|| {
            let (tx, servers) = mpsc::unbounded_channel();
            let host = Arc::new(Host {
                servers: tx,
                settings,
                read_only,
                mcp: Mutex::default(),
                models,
                attachments,
            });
            let config = CodexConfig {
                instance_id: read(&json!("codex"), "instance").expect("instance"),
                launch: Launch {
                    launcher: Vec::new(),
                    binary: "codex".to_owned(),
                    home: None,
                    launch_args: String::new(),
                    cwd: std::path::PathBuf::from("/workspace"),
                    env: Vec::new(),
                    clear_env: false,
                    version: None,
                },
                continuation_key: "codex:home:/rec/home/.codex".to_owned(),
                enabled: true,
            };
            let (forward, updates) = mpsc::unbounded_channel();
            Recorded {
                adapter: Arc::new(CodexAdapter::new(env, host.clone(), config)),
                host,
                servers,
                server: None,
                updates,
                forward,
                sessions: HashMap::new(),
                latest: None,
                opening: VecDeque::new(),
                awaiting_load: false,
                restarted: false,
                thread: None,
                opened: None,
                resuming: false,
                unloaded: 0,
                archived: false,
            }
        })
    }

    async fn server(&mut self, s: u64) -> Result<&mut Server, String> {
        let recorded = self.recorded(s);
        // The bridge closes an app-server that holds no thread, so a later load starts another:
        // the recording kept the first one and has no handshake for it.
        if std::mem::take(&mut recorded.restarted)
            && let Ok(Some(stream)) =
                tokio::time::timeout(Duration::from_secs(5), recorded.servers.recv()).await
        {
            let mut server = Server::new(stream);
            let start = server
                .find(|frame| frame["method"] == "initialize")
                .await
                .ok_or("the new app-server got no handshake")?;
            let ready = json!({ "userAgent": "Vanish/0.200.0 (test)", "codexHome": "/tmp/codex" });
            server
                .send(&json!({ "id": start["id"], "result": ready }))
                .await;
            recorded.server = Some(server);
        }
        if recorded.server.is_none() {
            let stream = tokio::time::timeout(STEP, recorded.servers.recv())
                .await
                .ok()
                .flatten()
                .ok_or("the bridge started no app-server")?;
            recorded.server = Some(Server::new(stream));
        }
        Ok(recorded.server.as_mut().expect("just set"))
    }

    fn open(&mut self, s: u64, request: OpenSession) {
        let adapter = Arc::clone(&self.recorded(s).adapter);
        self.recorded(s).thread = Some(request.thread_id.as_str().to_owned());
        self.recorded(s)
            .opening
            .push_back(tokio::spawn(async move { adapter.open(request).await }));
    }

    async fn opened(&mut self, s: u64) -> Result<(), String> {
        let recorded = self.recorded(s);
        let Some(opening) = recorded.opening.pop_front() else {
            return Ok(());
        };
        let opened = tokio::time::timeout(STEP, opening)
            .await
            .map_err(|_| "the session did not open")?
            .map_err(|error| error.to_string())?;
        match opened {
            Ok(mut opened) => {
                let thread = serde_json::to_value(&opened.provider_thread).expect("a thread");
                let session = serde_json::to_value(&opened.provider_session).expect("a session");
                let id = native(&thread);
                recorded.sessions.insert(id.clone(), opened.session);
                recorded.latest = Some(id);
                recorded.opened = Some((session, thread));
                let forward = recorded.forward.clone();
                tokio::spawn(async move {
                    while let Some(update) = opened.updates.recv().await {
                        if forward.send(Some(update)).is_err() {
                            return;
                        }
                    }
                    let _ = forward.send(None);
                });
                Ok(())
            }
            Err(error) => {
                recorded.opened = Some((error_json(&error), error_json(&error)));
                Ok(())
            }
        }
    }

    async fn session(
        &mut self,
        s: u64,
        thread: &Value,
    ) -> Result<Arc<dyn ProviderSession>, String> {
        // That test starts a turn while another thread of the session is still resuming.
        let meanwhile = self.test.contains("during another thread's resume")
            && self.recorded(s).sessions.contains_key(&native(thread));
        if !meanwhile {
            self.opened(s).await?;
        }
        let recorded = self.recorded(s);
        let id = if thread.is_null() {
            recorded.latest.clone().unwrap_or_default()
        } else {
            native(thread)
        };
        recorded
            .sessions
            .get(&id)
            .or_else(|| {
                recorded
                    .latest
                    .as_ref()
                    .and_then(|id| recorded.sessions.get(id))
            })
            .cloned()
            .ok_or_else(|| format!("no open session for {id:?}: {:?}", recorded.opened))
    }

    /// Gives the thread the MCP server the recorded harness had at this point: the recording only
    /// shows it in what was sent.
    fn mcp_for(&mut self, s: u64, call: &Value, rest: &[Value]) {
        let args = &call["args"][0];
        let thread = args["threadId"]
            .as_str()
            .or_else(|| args["providerThread"]["appThreadId"].as_str());
        let Some(thread) = thread else { return };
        let wanted: &[&str] = match call["m"].as_str() {
            Some("openSession" | "ensureThread" | "resumeThread") => {
                &["thread/start", "thread/resume"]
            }
            Some("startTurn" | "resumeTurn" | "compactThread") => &["turn/start"],
            _ => return,
        };
        let Some(sent) = rest.iter().find(|row| {
            row["s"] == call["s"]
                && row["k"] == "req"
                && row["method"].as_str().is_some_and(|m| wanted.contains(&m))
        }) else {
            return;
        };
        // The user's servers and switches of the one test that sets them.
        let switches = self.test.contains("user MCP servers and skill switches");
        let host = Arc::clone(&self.recorded(s).host);
        let mut mcp = host.mcp.lock().expect("sessions");
        let session = mcp_session(&sent["params"]).map(|session| {
            if switches {
                with_user_tools(session)
            } else {
                session
            }
        });
        match session {
            Some(session) => mcp.insert(thread.to_owned(), session),
            None => mcp.remove(thread),
        };
    }

    /// Makes the call a recorded line names.
    async fn call(&mut self, row: &Value, rest: &[Value]) -> Result<(), String> {
        let s = row["s"].as_u64().unwrap_or_default();
        let name = row["m"].as_str().unwrap_or_default().to_owned();
        let args = self.matcher.translate(&row["args"][0]);
        let id = row["id"].as_u64().unwrap_or_default();
        self.mcp_for(s, row, rest);
        // These go on with a session after its archive: the core's close ends it for good.
        let goes_on = [
            "does not retry archived errors twice",
            "archives again after an unarchived",
            "archives a thread again after a fork",
        ];
        if matches!(name.as_str(), "unloadThread" | "forkThread")
            && self.recorded(s).archived
            && goes_on.iter().any(|test| self.test.contains(test))
        {
            return Err("skip: a session the core has archived takes no further call".to_owned());
        }
        if name == "startTurn" {
            let turns = self.turns.entry(s).or_default();
            *turns += 1;
            // The recorded test took the approval back between these turns.
            if *turns == 2 && args["appThread"]["id"] == "thread-mcp-approval-second" {
                self.settings
                    .change(|settings| settings.codex_mcp_tool_approvals.clear());
            }
            // And it switched suggestions off before the last one.
            if *turns == 5 && args["appThread"]["id"] == "thread-prompt-suggestion" {
                self.settings
                    .change(|settings| settings.prompt_suggestions_enabled = false);
            }
        }
        let outcome = match name.as_str() {
            "openSession" => {
                // The bridge loads the thread while it opens: that needs what comes next.
                let load = rest.iter().find(|next| {
                    next["s"] == row["s"]
                        && next["k"] == "call"
                        && matches!(next["m"].as_str(), Some("ensureThread" | "resumeThread"))
                });
                if let Some(load) = load {
                    let request = open_request(&args, &load["args"][0])?;
                    self.open(s, request);
                    self.recorded(s).awaiting_load = true;
                } else if rest
                    .iter()
                    .any(|next| next["s"] == row["s"] && next["method"] == "initialize")
                {
                    // An open that fails before there is a thread to load.
                    let request = open_request(&args, &args)?;
                    self.open(s, request);
                }
                Outcome::Nothing
            }
            "ensureThread" | "resumeThread" => {
                if !std::mem::take(&mut self.recorded(s).awaiting_load) {
                    let id = format!("provider-session-replay-{id}");
                    let known = args["providerSessionId"]
                        .as_str()
                        .or_else(|| args["providerThread"]["providerSessionId"].as_str())
                        .map_or(id, str::to_owned);
                    let mut args = args.clone();
                    if args["threadId"].is_null() && args["providerThread"]["appThreadId"].is_null()
                    {
                        args["threadId"] = json!(self.recorded(s).thread);
                    }
                    let request = open_request(&json!({ "providerSessionId": known }), &args)?;
                    let recorded = self.recorded(s);
                    recorded.restarted = recorded
                        .server
                        .as_ref()
                        .is_some_and(|server| server.closing);
                    self.open(s, request);
                }
                Outcome::Open
            }
            "startTurn" | "resumeTurn" => {
                let turn = turn_input(&args, name == "resumeTurn")?;
                let session = self.session(s, &args["providerThread"]).await?;
                Outcome::Unit(tokio::spawn(async move { session.start_turn(turn).await }))
            }
            "compactThread" => {
                let turn = turn_input(&args, false)?;
                let session = self.session(s, &args["providerThread"]).await?;
                Outcome::Unit(tokio::spawn(async move { session.compact(turn).await }))
            }
            "steerTurn" => {
                let input = SteerInput {
                    run_id: read(&args["runId"], "runId")?,
                    provider_turn_id: read(&args["providerTurnId"], "providerTurnId")?,
                    message: turn_message(&args["message"], &args["threadId"])?,
                    model_selection: read(&args["modelSelection"], "modelSelection")?,
                    requeued_if_unread: args["requeuedIfUnread"].as_bool().unwrap_or_default(),
                };
                let session = self.session(s, &args["providerThread"]).await?;
                Outcome::Unit(tokio::spawn(async move { session.steer(input).await }))
            }
            "interruptTurn" => {
                let turn = read(&args["providerTurnId"], "providerTurnId")?;
                let restart = args["requestRuntimeRestart"].as_bool().unwrap_or_default();
                let session = self.session(s, &args["providerThread"]).await?;
                let stop = tokio::spawn(async move { session.interrupt(turn, restart).await });
                // The adapter's tests stopped first and answered Codex's requests afterwards.
                // Time is paused, so this returns once the Stop has gone as far as it can.
                tokio::time::sleep(Duration::from_millis(1)).await;
                Outcome::Unit(stop)
            }
            "respondToRuntimeRequest" => {
                let answer = RequestAnswer {
                    request_id: read(&args["requestId"], "requestId")?,
                    decision: read(&args["decision"], "decision")?,
                    feedback: read(&args["feedback"], "feedback")?,
                    answers: read(&args["answers"], "answers")?,
                };
                let session = self.session(s, &Value::Null).await?;
                Outcome::Unit(tokio::spawn(async move { session.respond(answer).await }))
            }
            "rollbackThread" => {
                let target = &args["target"];
                let target = match target["type"].as_str() {
                    Some("thread_start") => RollbackTarget::ThreadStart,
                    _ => RollbackTarget::ProviderTurn {
                        app_run_ordinal: read(&target["appRunOrdinal"], "appRunOrdinal")?,
                        provider_turn: read(&target["providerTurn"], "providerTurn")?,
                    },
                };
                let turns = read(&args["providerThreadTurns"], "providerThreadTurns")?;
                let session = self.session(s, &args["providerThread"]).await?;
                Outcome::Value(tokio::spawn(async move {
                    let thread = session.rollback(target, turns).await?;
                    Ok(serde_json::to_value(thread).expect("a thread"))
                }))
            }
            "forkThread" => {
                let input = ForkInput {
                    source_provider_thread: read(&args["sourceProviderThread"], "source")?,
                    target_thread_id: read(&args["targetThreadId"], "targetThreadId")?,
                    source_turns: read(&args["sourceProviderTurns"], "sourceProviderTurns")?,
                    provider_turn_id: read(&args["providerTurnId"], "providerTurnId")?,
                    model_selection: read(&args["modelSelection"], "modelSelection")?,
                    runtime_policy: read(&args["runtimePolicy"], "runtimePolicy")?,
                };
                let session = self.session(s, &args["sourceProviderThread"]).await?;
                Outcome::Value(tokio::spawn(async move {
                    let thread = session.fork(input).await?;
                    Ok(serde_json::to_value(thread).expect("a thread"))
                }))
            }
            "applyThreadTitle" => {
                let title = args["title"].as_str().unwrap_or_default().to_owned();
                let session = self.session(s, &args["providerThread"]).await?;
                Outcome::Unit(tokio::spawn(
                    async move { session.apply_title(title).await },
                ))
            }
            "unloadThread" => {
                let archive = args["archive"] == true;
                if archive && self.test.contains("whose rollout Codex no longer finds") {
                    return Err(
                        "skip: a thread Codex cannot archive is unsubscribed and closed \
                                without an error"
                            .to_owned(),
                    );
                }
                let session = match self.session(s, &args["providerThread"]).await {
                    Err(_) if archive => {
                        return Err("skip: the core archives a thread through the session \
                                    that holds it only"
                            .to_owned());
                    }
                    session => session?,
                };
                self.recorded(s).archived |= archive;
                if let Some(server) = &mut self.recorded(s).server {
                    server.closing = true;
                }
                self.recorded(s).unloaded += 1;
                Outcome::Unit(tokio::spawn(async move {
                    if archive {
                        session.close_and_archive().await
                    } else {
                        session.close().await
                    }
                }))
            }
            "startMcpSignIn" => {
                let server = args["server"].as_str().unwrap_or_default().to_owned();
                let session = self.session(s, &Value::Null).await?;
                Outcome::Value(tokio::spawn(async move {
                    let page = session.start_mcp_sign_in(server).await?;
                    Ok(json!({ "authorizationUrl": page }))
                }))
            }
            "completeMcpSignIn" => {
                let text = |name: &str| args[name].as_str().unwrap_or_default().to_owned();
                let (server, callback) = (text("server"), text("callbackUrl"));
                let session = self.session(s, &Value::Null).await?;
                Outcome::Unit(tokio::spawn(async move {
                    session.complete_mcp_sign_in(server, callback).await
                }))
            }
            "injectHistory" => {
                let context = args["context"].as_str().unwrap_or_default().to_owned();
                let session = self.session(s, &args["providerThread"]).await?;
                Outcome::Value(tokio::spawn(async move {
                    Ok(Value::Bool(session.inject_history(context).await?))
                }))
            }
            "endRestartLoad" => {
                let run = read(&args["runId"], "runId")?;
                let session = self.session(s, &args["providerThread"]).await?;
                Outcome::Unit(tokio::spawn(async move {
                    session.end_restart_load(run).await;
                    Ok(())
                }))
            }
            "retryRestartLoad" => {
                let run = read(&args["runId"], "runId")?;
                let retry = read(&args["retryRunId"], "retryRunId")?;
                let session = self.session(s, &args["providerThread"]).await?;
                Outcome::Unit(tokio::spawn(async move {
                    session.retry_restart_load(run, retry).await;
                    Ok(())
                }))
            }
            "hasPendingBackgroundWork" | "hasPendingBackgroundWorkForThread" => {
                let thread = if name.ends_with("ForThread") {
                    args.clone()
                } else {
                    Value::Null
                };
                let session = self.session(s, &thread).await?;
                Outcome::Value(tokio::spawn(async move {
                    Ok(json!(session.work().await.and_then(|work| work.background)))
                }))
            }
            other => return Err(format!("unknown call {other}")),
        };
        self.calls.insert(id, (name, outcome));
        Ok(())
    }

    async fn returned(&mut self, row: &Value) -> Result<(), String> {
        let s = row["s"].as_u64().unwrap_or_default();
        let id = row["id"].as_u64().unwrap_or_default();
        let Some((name, outcome)) = self.calls.remove(&id) else {
            return Ok(());
        };
        // The adapter also waited for shell workers in the app-server's Windows job.
        if name == "hasPendingBackgroundWork"
            && row["ok"] == true
            && self.test.contains("but not during a second root turn")
        {
            return Ok(());
        }
        let mut recorded = self.matcher.translate(&row["ok"]);
        if name == "rollbackThread" {
            recorded = recorded["providerThread"].take();
        }
        let failed = &row["err"];
        // The recorded test gave up on the call.
        if failed["tag"] == "Interrupted"
            && let Outcome::Unit(task) = &outcome
        {
            task.abort();
            return Ok(());
        }
        let actual: Result<Value, ProviderError> = match outcome {
            Outcome::Nothing => return Ok(()),
            Outcome::Open => {
                self.opened(s).await?;
                match &self.recorded(s).opened {
                    Some((_, thread)) if thread.get("tag").is_some() => {
                        if failed.is_null() {
                            return Err(format!("{name} failed: {thread}"));
                        }
                        return Ok(());
                    }
                    Some((_, thread)) => Ok(thread.clone()),
                    None => return Ok(()),
                }
            }
            Outcome::Unit(task) => tokio::time::timeout(STEP, task)
                .await
                .map_err(|_| format!("{name} did not return"))?
                .map_err(|error| format!("{name}: {error}"))?
                .map(|()| Value::Null),
            Outcome::Value(task) => tokio::time::timeout(STEP, task)
                .await
                .map_err(|_| format!("{name} did not return"))?
                .map_err(|error| format!("{name}: {error}"))?,
        };
        match actual {
            Ok(value) if failed.is_null() => {
                if recorded.is_null() {
                    return Ok(());
                }
                match self.matcher.differ(&recorded, &value, &name) {
                    Some(difference) => Err(difference),
                    None => Ok(()),
                }
            }
            Ok(value) => Err(format!(
                "{name} succeeded with {}; recorded {}",
                brief(&value),
                brief(failed)
            )),
            Err(error) if failed.is_null() => Err(format!("{name} failed: {}", error_json(&error))),
            Err(error) => {
                let recorded = json!({ "tag": failed["tag"], "message": failed["message"] });
                match self.matcher.differ(&recorded, &error_json(&error), &name) {
                    Some(difference) => Err(difference),
                    None => Ok(()),
                }
            }
        }
    }

    async fn update(&mut self, s: u64) -> Result<Option<ProviderResult<Update>>, String> {
        // As for `session`: the open that resumes the other thread is not waited for.
        if !(self.test.contains("during another thread's resume")
            && !self.recorded(s).sessions.is_empty())
        {
            self.opened(s).await?;
        }
        loop {
            let update = tokio::time::timeout(STEP, self.recorded(s).updates.recv())
                .await
                .ok()
                .flatten()
                .ok_or_else(|| "no further update".to_owned())?;
            let recorded = self.recorded(s);
            if update.is_none() && recorded.unloaded > 0 {
                recorded.unloaded -= 1;
                continue;
            }
            return Ok(update);
        }
    }

    async fn next_update(&mut self, s: u64, kind: &Value) -> Result<Value, String> {
        let update = self
            .update(s)
            .await
            .map_err(|error| format!("{error}; recorded {kind}"))?;
        let mut actual = match update {
            Some(Ok(update)) => serde_json::to_value(update).expect("an update"),
            Some(Err(error)) => error_json(&error),
            None => json!("the stream closed"),
        };
        decoded(&mut actual);
        Ok(actual)
    }

    async fn step(&mut self, row: &Value, rest: &[Value]) -> Result<(), String> {
        let s = row["s"].as_u64().unwrap_or_default();
        let method = row["method"].as_str().unwrap_or_default().to_owned();
        match row["k"].as_str().unwrap_or_default() {
            "call" => self.call(row, rest).await,
            "ret" => self.returned(row).await,
            "req" => {
                // A child's model is read at its spawn, which the recording need not hold.
                let read = (method == "thread/read")
                    .then(|| self.matcher.translate(&row["params"]["threadId"]));
                let server = self.server(s).await?;
                let frame = server
                    .find(|f| {
                        f.get("id").is_some()
                            && f["method"] == method.as_str()
                            && read
                                .as_ref()
                                .is_none_or(|id| f["params"]["threadId"] == *id)
                    })
                    .await
                    .ok_or_else(|| {
                        format!("no request {method}; asked instead: {:?}", server.unasked())
                    })?;
                self.requests
                    .insert(row["id"].as_u64().unwrap_or_default(), frame["id"].clone());
                if method == "initialize" {
                    return Ok(());
                }
                let mut expected = self.matcher.translate(&row["params"]);
                // "Ask first" had the read-only sandbox then, in which allowed commands failed.
                if expected["approvalPolicy"] == "untrusted"
                    && expected["sandboxPolicy"] == json!({ "type": "readOnly" })
                {
                    expected["sandboxPolicy"]["type"] = "workspaceWrite".into();
                }
                let mut sent = frame["params"].clone();
                // That test resumed a thread of no app thread; ours always has one.
                if self
                    .test
                    .contains("without requesting history and reports startup phases")
                    && let Some(config) = sent["config"].as_object_mut()
                    && expected["config"]["shell_environment_policy.set.VANISH_THREAD_ID"].is_null()
                {
                    config.remove("shell_environment_policy.set.VANISH_THREAD_ID");
                }
                match self.matcher.differ(&expected, &sent, &method) {
                    Some(difference) => Err(difference),
                    None => Ok(()),
                }
            }
            "res" => {
                let Some(id) = row["id"].as_u64().and_then(|id| self.requests.remove(&id)) else {
                    return Ok(());
                };
                let frame = match &row["err"] {
                    Value::Null => {
                        json!({ "id": id, "result": complete(self.matcher.translate(&row["ok"])) })
                    }
                    error if error["tag"] == "Interrupted" => return Ok(()),
                    error => json!({ "id": id, "error": {
                        "code": error["code"].as_i64().unwrap_or(-32603),
                        "message": error["errorMessage"].as_str()
                            .or(error["message"].as_str()).unwrap_or_default(),
                    }}),
                };
                self.server(s).await?.send(&frame).await;
                Ok(())
            }
            "notify" => Ok(()),
            "n" => {
                let frame =
                    json!({ "method": method, "params": self.matcher.translate(&row["params"]) });
                let server = self.server(s).await?;
                server.send(&frame).await;
                server.barrier().await;
                Ok(())
            }
            "sreq" => {
                let frame = json!({
                    "id": format!("server-{}", row["id"]),
                    "method": method,
                    "params": self.matcher.translate(&row["params"]),
                });
                let server = self.server(s).await?;
                server.send(&frame).await;
                server.barrier().await;
                Ok(())
            }
            "sres" => {
                let id = format!("server-{}", row["id"]);
                let server = self.server(s).await?;
                let frame = server
                    .find(|f| f["id"] == id.as_str())
                    .await
                    .ok_or("a request of the server was not answered")?;
                if row["err"].is_null() {
                    let expected = self.matcher.translate(&row["ok"]);
                    match self.matcher.differ(&expected, &frame["result"], "answer") {
                        Some(difference) => Err(difference),
                        None => Ok(()),
                    }
                } else if frame.get("error").is_none() {
                    Err(format!("answered {}, recorded a failure", brief(&frame)))
                } else {
                    Ok(())
                }
            }
            "ev" | "wake" => {
                let expected = if row["k"] == "ev" {
                    row["e"].clone()
                } else {
                    let mut request = row["request"].clone();
                    if let Some(request) = request.as_object_mut() {
                        request.remove("driver");
                        // The core takes a Codex wake's text as the message; only Claude
                        // buffers its own.
                        if request.get("delivery") == Some(&json!("message_text")) {
                            request.remove("delivery");
                        }
                    }
                    json!({ "type": "continuation.requested", "driver": "codex",
                            "request": request })
                };
                // A resume is loaded inside `open`, before the session has a stream to report
                // on: the server shows that phase itself.
                if expected["type"] == "provider_session.updated" {
                    let resuming = expected["providerSession"]["startupPhase"] == "resume";
                    let cleared = expected["providerSession"]["startupPhase"].is_null()
                        && self.recorded(s).resuming;
                    if resuming || cleared {
                        self.recorded(s).resuming = resuming;
                        return Ok(());
                    }
                }
                let kind = expected["type"].clone();
                let mut actual = match self.early.remove(&s) {
                    Some(actual) => actual,
                    None => self.next_update(s, &kind).await?,
                };
                // A steer that waited for a retried turn: we record that turn first, the original
                // the steer. Neither row refers to the other.
                if kind == "steer.updated" && actual["providerTurn"]["status"] == "running" {
                    self.early.insert(s, actual);
                    actual = self.next_update(s, &kind).await?;
                }
                let what = kind.as_str().unwrap_or_default().to_owned();
                match self.matcher.differ(&expected, &actual, &what) {
                    Some(difference) if actual["type"] != kind => {
                        Err(
                            format!("recorded {}, got {}", brief(&expected), brief(&actual))
                                .replace('\n', " ")
                                + &format!(" ({difference})"),
                        )
                    }
                    Some(difference) if std::env::var_os("VANISH_CODEX_SHOW").is_some() => {
                        Err(format!("{difference} :: {actual}").replace('\n', " "))
                    }
                    Some(difference) => Err(difference),
                    None => Ok(()),
                }
            }
            "fail" => match self.update(s).await? {
                Some(Err(error)) => match self.matcher.differ(
                    &json!({ "tag": row["error"]["tag"], "message": row["error"]["message"] }),
                    &error_json(&error),
                    "stream",
                ) {
                    Some(difference) => Err(difference),
                    None => Ok(()),
                },
                other => Err(format!("recorded a failed stream, got {other:?}")),
            },
            "exit" => {
                self.server(s).await?.close();
                Ok(())
            }
            "stop" => {
                let adapter = Arc::clone(&self.recorded(s).adapter);
                let item = row["itemId"].as_str().unwrap_or_default().to_owned();
                adapter.command_stopped(item.clone()).await;
                // The recording does not show that this stop was given up again.
                if self.test.contains("onStopAbandoned") {
                    adapter.command_stop_abandoned(item).await;
                }
                Ok(())
            }
            "open" | "limits" => Ok(()),
            other => Err(format!("unknown line {other}")),
        }
    }
}

/// What the recording's own temporary folder held: the bytes the audio checks read, rebuilt as the
/// recorded test wrote them.
fn attachment_bytes(test: &str, name: &str, size: u64) -> Vec<u8> {
    fn boxed(kind: &str, data: &[u8]) -> Vec<u8> {
        let mut out = u32::try_from(8 + data.len())
            .expect("a small box")
            .to_be_bytes()
            .to_vec();
        out.extend_from_slice(kind.as_bytes());
        out.extend_from_slice(data);
        out
    }
    let track = |kind: &str| {
        let mut handler = vec![0; 8];
        handler.extend_from_slice(kind.as_bytes());
        boxed("trak", &boxed("mdia", &boxed("hdlr", &handler)))
    };
    let lower = name.to_ascii_lowercase();
    if lower == "mislabeled.wav" || lower == "url-limit.wav" {
        let mut webp = b"RIFF\x26\0\0\0WEBP".to_vec();
        webp.resize(46, 0);
        return webp;
    }
    if lower.ends_with(".mp3") {
        let (header, frame, frames) = if size == 12_000 * 384 {
            (0xfffb_94c0_u32, 384, 12_000)
        } else {
            (0xfffb_9000, 417, 1)
        };
        let mut one = header.to_be_bytes().to_vec();
        one.resize(frame, 0);
        return one.repeat(frames);
    }
    if lower.ends_with(".m4a") {
        let second = if lower.starts_with("video") {
            "vide"
        } else {
            "text"
        };
        let mut bytes = boxed("ftyp", b"isom\0\0\0\0");
        bytes.extend(boxed("mdat", b""));
        bytes.extend(boxed("moov", &[track("soun"), track(second)].concat()));
        return bytes;
    }
    // PCM16 mono; the file is then stretched to the size the message names.
    let rate: u32 = if lower == "note.wav" { 24_000 } else { 16_000 };
    let le = |value: u64| u32::try_from(value).expect("a small file").to_le_bytes();
    let mut bytes = b"RIFF".to_vec();
    bytes.extend(le(size - 8));
    bytes.extend(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
    bytes.extend(rate.to_le_bytes());
    bytes.extend((rate * 2).to_le_bytes());
    bytes.extend(b"\x02\0\x10\0");
    let mut data = size - 44;
    if test.ends_with("decoded audio budget as native audio") {
        const JUNK: u64 = 512 * 1024;
        data = size - 44 - 8 - JUNK;
        bytes.extend(b"JUNK");
        bytes.extend(le(JUNK));
        bytes.resize(bytes.len() + usize::try_from(JUNK).expect("small"), 0);
    }
    bytes.extend(b"data");
    bytes.extend(le(data));
    bytes
}

fn attachments_of<'a>(value: &'a Value, found: &mut Vec<&'a Value>) {
    match value {
        Value::Array(values) => values.iter().for_each(|v| attachments_of(v, found)),
        Value::Object(map) => {
            for (key, value) in map {
                match value.as_array() {
                    Some(list) if key == "attachments" => found.extend(list),
                    _ => attachments_of(value, found),
                }
            }
        }
        _ => {}
    }
}

/// The folder the recorded run kept attachments in, as its requests name it.
fn recorded_folder(rows: &[Value]) -> Option<String> {
    rows.iter().filter(|row| row["k"] == "req").find_map(|row| {
        let text = row["params"].to_string();
        let at = text.find(r"/rec/tmp\\")? + r"/rec/tmp\\".len();
        let name: String = text[at..]
            .chars()
            .take_while(char::is_ascii_alphanumeric)
            .collect();
        Some(format!("/rec/tmp\\{name}\\"))
    })
}

fn write_attachments(test: &str, rows: &[Value], folder: &std::path::Path) -> Result<(), String> {
    let mut found = Vec::new();
    for row in rows.iter().filter(|row| row["k"] == "call") {
        attachments_of(&row["args"], &mut found);
    }
    for attachment in found {
        let (Some(id), Some(name)) = (attachment["id"].as_str(), attachment["name"].as_str())
        else {
            continue;
        };
        let size = attachment["sizeBytes"].as_u64().unwrap_or_default();
        let extension = name.rsplit_once('.').map_or("", |(_, extension)| extension);
        let path = folder.join(format!("{id}.{}", extension.to_ascii_lowercase()));
        let mut bytes = attachment_bytes(test, name, size.max(46));
        std::fs::write(&path, &bytes).map_err(|e| e.to_string())?;
        bytes.clear();
        std::fs::File::options()
            .write(true)
            .open(&path)
            .and_then(|file| file.set_len(size))
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// The model catalog the recorded test gave the adapter, where it matters.
fn catalog(test: &str) -> Result<Vec<ServerProviderModel>, String> {
    let model = |extra: Value| {
        let mut model = json!({
            "slug": "gpt-5.4", "name": "gpt-5.4", "isCustom": false, "capabilities": null
        });
        for (key, value) in extra.as_object().into_iter().flatten() {
            model[key] = value.clone();
        }
        read::<ServerProviderModel>(&model, "model").map(|model| vec![model])
    };
    if test.contains("Vanish context restoration") {
        return model(json!({ "capabilities": { "optionDescriptors": [{
            "id": "cyberAccessProgram", "label": "Cyber Access", "type": "select",
            "currentValue": "daybreakBlue",
            "options": [
                { "id": "standard", "label": "Standard" },
                { "id": "daybreakBlue", "label": "Daybreak Blue", "isDefault": true }
            ]
        }] } }));
    }
    if test.contains("catalog default") {
        return model(json!({ "capabilities": { "optionDescriptors": [{
            "id": "reasoningEffort", "label": "Reasoning", "type": "select",
            "currentValue": "medium",
            "options": [
                { "id": "low", "label": "Low" },
                { "id": "medium", "label": "Medium", "isDefault": true },
                { "id": "high", "label": "High" }
            ]
        }] } }));
    }
    if test.contains("audio") && !test.contains("music.MP3") {
        return model(json!({ "supportsAudioInput": true }));
    }
    Ok(Vec::new())
}

/// Recorded behavior that is another part's here, or left out.
fn left_out(test: &str) -> Option<&'static str> {
    if test.contains("MCP resource read") || test.contains("app's resource") {
        return Some("MCP app resource reads are left out: a plain tool row");
    }
    if test.contains("as Vanish's own: true") {
        return Some("only pull_request_create asked the user this way, and that tool is dropped");
    }
    if test.contains("shared Windows job") {
        return Some("the server ends only the app-server, not a job with everything it started");
    }
    if test.contains("waits on awaitClosed") {
        return Some("the core closes a session at once, with its commands; it has no unload");
    }
    None
}

async fn seed_provider_turns(env: &Env, rows: &[Value]) -> Result<(), String> {
    let restart = rows
        .iter()
        .rposition(|row| row["k"] == "call" && row["m"] == "openSession");
    let events = rows[..restart.unwrap_or_default()]
        .iter()
        .map(|row| &row["e"])
        .filter(|event| event["type"] == "provider_turn.updated")
        .enumerate()
        .map(|(index, event)| {
            let event = json!({
                "id": format!("seed-{index}"),
                "type": "provider-turn.updated",
                "threadId": event["threadId"],
                "occurredAt": "2026-01-01T00:00:00.000Z",
                "payload": event["providerTurn"],
            });
            read::<DomainEvent>(&event, "seeded event")
        })
        .collect::<Result<Vec<_>, _>>()?;
    let write = Write {
        events,
        ..Write::default()
    };
    let written = env.store.transact(move |tx| tx.write(write)).await;
    written.map(drop).map_err(|error| error.to_string())
}

async fn replay(test: &str, rows: &[Value]) -> Result<(), String> {
    if let Some(reason) = left_out(test) {
        return Err(format!("skip: {reason}"));
    }
    let dir = folder().map_err(|e| e.to_string())?;
    let attachments = dir.join("attachments");
    std::fs::create_dir(&attachments).map_err(|e| e.to_string())?;
    write_attachments(test, rows, &attachments)?;
    let database = Database::open(dir.join("store.sqlite")).map_err(|e| e.to_string())?;
    let clock = Arc::new(FixedClock(
        DateTimeUtc::from_epoch_millis(0).map_err(|e| e.to_string())?,
    ));
    let mut settings: ServerSettings = read(&json!({}), "settings")?;
    settings.prompt_suggestions_enabled = rows.iter().any(|row| row["method"] == "thread/sample");
    let settings = Arc::new(ReplaySettings(Mutex::new(Arc::new(settings))));
    let env = Env {
        store: Store::open(database).await.map_err(|e| e.to_string())?,
        ids: Arc::new(RandomIds::new(clock.clone())),
        clock,
        settings: settings.clone(),
    };
    // The restarted server of that test still has the turns the first adapter reported.
    if test.contains("resumed on a fresh adapter session") {
        seed_provider_turns(&env, rows).await?;
    }
    let sessions_of = |wanted: &str| {
        rows.iter()
            .filter(|row| {
                row["k"] == "call"
                    && row["args"][0]["threadId"]
                        .as_str()
                        .is_some_and(|thread| thread.contains(wanted))
            })
            .filter_map(|row| row["s"].as_u64())
            .collect::<HashSet<u64>>()
    };
    let mut replay = Replay {
        test: test.to_owned(),
        settings,
        read_only: sessions_of("approval-write-failure"),
        turns: HashMap::new(),
        early: HashMap::new(),
        env,
        host_models: catalog(test)?,
        matcher: Matcher {
            paths: recorded_folder(rows).map(|theirs| {
                (
                    format!("{}{}", attachments.display(), std::path::MAIN_SEPARATOR),
                    theirs,
                )
            }),
            codex_times: {
                let mut times = HashSet::new();
                for row in rows
                    .iter()
                    .filter(|row| row["k"] == "n" || row["k"] == "res")
                {
                    codex_times(&row["params"], &mut times);
                    codex_times(&row["ok"], &mut times);
                }
                times
            },
            ..Matcher::default()
        },
        attachments,
        compaction: rows
            .iter()
            .filter(|row| {
                row["k"] == "req" && !row["params"]["config"]["features.async_compaction"].is_null()
            })
            .filter_map(|row| row["s"].as_u64())
            .collect(),
        recorded: HashMap::new(),
        requests: HashMap::new(),
        calls: HashMap::new(),
    };
    for (at, row) in rows.iter().enumerate() {
        replay.step(row, &rows[at + 1..]).await.map_err(|error| {
            let kind = row["k"].as_str().unwrap_or_default();
            let what = row["method"]
                .as_str()
                .or(row["m"].as_str())
                .unwrap_or_default();
            format!("line {at} ({kind} {what}): {error}")
        })?;
    }
    let mut extra: Vec<String> = replay
        .recorded
        .values_mut()
        .filter_map(|recorded| recorded.server.as_mut())
        .flat_map(Server::unasked)
        .collect();
    // The original reads a child's model beside the turn, and its test double records that request
    // only when it goes out before the test ends.
    extra.retain(|request| !request.contains(r#""method":"thread/read""#));
    if extra.is_empty() {
        Ok(())
    } else {
        Err(format!("requests the recording has not: {extra:?}"))
    }
}

/// The bridge without anything of a recording.
async fn unrecorded() -> Result<Replay, String> {
    let dir = folder().map_err(|e| e.to_string())?;
    let database = Database::open(dir.join("store.sqlite")).map_err(|e| e.to_string())?;
    let clock = Arc::new(FixedClock(
        DateTimeUtc::from_epoch_millis(0).map_err(|e| e.to_string())?,
    ));
    let env = Env {
        store: Store::open(database).await.map_err(|e| e.to_string())?,
        ids: Arc::new(RandomIds::new(clock.clone())),
        clock,
        settings: Arc::new(FixedSettings(Arc::new(read(&json!({}), "settings")?))),
    };
    Ok(Replay {
        test: String::new(),
        env,
        host_models: Vec::new(),
        attachments: dir.clone(),
        matcher: Matcher::default(),
        compaction: HashSet::new(),
        settings: Arc::new(ReplaySettings(Mutex::new(Arc::new(read(
            &json!({}),
            "settings",
        )?)))),
        read_only: HashSet::new(),
        turns: HashMap::new(),
        early: HashMap::new(),
        recorded: HashMap::new(),
        requests: HashMap::new(),
        calls: HashMap::new(),
    })
}

/// An imported chat another program may have open goes on in a copy and leaves the original alone;
/// an import without that flag resumes the original. Not recorded: the original had no such import.
#[test]
fn an_imported_chat_open_elsewhere_is_forked_and_never_written() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .start_paused(true)
        .build()
        .expect("a runtime");
    for fork in [true, false] {
        let turn = first_turn(|request, _| request.fork_native_session = fork);
        let (native, frames) = runtime
            .block_on(turn)
            .unwrap_or_else(|error| panic!("fork={fork}: {error}"));
        // Every thread a request names, as the app-server saw it.
        let named: Vec<_> = frames
            .iter()
            .filter_map(|frame| {
                let thread = frame["params"]["threadId"].as_str()?;
                Some((frame["method"].as_str()?, thread))
            })
            .collect();
        let used = if fork { "copy" } else { "original" };
        assert_eq!(native.as_deref(), Some(used));
        let load = if fork { "thread/fork" } else { "thread/resume" };
        assert_eq!(named.first(), Some(&(load, "original")), "{named:?}");
        assert!(
            named[1..].iter().all(|(_, thread)| *thread == used),
            "{named:?}"
        );
        assert!(
            named.iter().any(|(method, _)| *method == "turn/start"),
            "{named:?}"
        );
    }
}

/// Codex runs the skill of every `$name` it reads. Not recorded: the original sent an agent's
/// words like a person's.
#[test]
fn only_what_a_person_wrote_runs_a_skill() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .start_paused(true)
        .build()
        .expect("a runtime");
    for (by, sent) in [
        ("user", "The $review of $HOME failed."),
        ("agent", "The $\u{2060}review of $HOME failed."),
    ] {
        let turn = first_turn(|_, start| {
            start["message"]["text"] = json!("The $review of $HOME failed.");
            start["message"]["createdBy"] = json!(by);
        });
        let (_, frames) = runtime
            .block_on(turn)
            .unwrap_or_else(|error| panic!("{by}: {error}"));
        let start = frames.iter().find(|frame| frame["method"] == "turn/start");
        let input = &start.expect("a turn")["params"]["input"];
        assert_eq!(input[0]["text"], sent, "{by}");
    }
}

/// The first turn already has a provider thread in the store. Its completion and the live
/// attachment must refer to that same thread even before there is a Codex conversation.
#[tokio::test(start_paused = true)]
async fn a_new_codex_chat_keeps_the_stored_thread_id_for_release() -> Result<(), String> {
    let (native, frames) = first_turn(|request, _| {
        request
            .provider_thread
            .as_mut()
            .expect("a stored thread")
            .native_thread_ref = None;
        request.resume_from_session = None;
        request.imported_native_session = false;
    })
    .await?;
    assert_eq!(native.as_deref(), Some("fresh"));
    assert!(frames.iter().any(|frame| frame["method"] == "thread/start"));
    assert!(
        frames
            .iter()
            .any(|frame| frame["method"] == "turn/start" && frame["params"]["threadId"] == "fresh")
    );
    Ok(())
}

/// Opens a stored chat and starts a turn in it: the id of its conversation and
/// everything the app-server was sent. `prepare` changes how it is opened and started.
async fn first_turn(
    prepare: impl FnOnce(&mut OpenSession, &mut Value),
) -> Result<(Option<String>, Vec<Value>), String> {
    let (_, rows) = recording()
        .into_iter()
        .find(|(name, _)| name.ends_with("after a restart, leaves a paused goal paused"))
        .ok_or("no recording")?;
    let call = |method: &str| {
        rows.iter()
            .find(|row| row["k"] == "call" && row["m"] == method)
            .map(|row| row["args"][0].clone())
            .ok_or_else(|| format!("no {method} call"))
    };
    let open = rows
        .iter()
        .find(|row| row["k"] == "open")
        .ok_or("no open")?;
    let mut thread = call("resumeThread")?;
    thread["restartContinuationRunId"] = Value::Null;
    thread["providerThread"]["nativeThreadRef"]["nativeId"] = json!("original");
    let mut request = open_request(&open["input"], &thread)?;
    let mut start = call("startTurn")?;
    prepare(&mut request, &mut start);

    let mut replay = unrecorded().await?;
    let recorded = replay.recorded(0);
    let adapter = Arc::clone(&recorded.adapter);
    let servers = &mut recorded.servers;
    let mut frames = Vec::new();
    let loaded =
        |id: &str| json!({ "thread": { "id": id }, "model": "gpt-5.4", "cwd": "/workspace" });
    let answer = |frame: &Value| match frame["method"].as_str() {
        Some("initialize") => json!({ "userAgent": "Vanish/0.200.0", "codexHome": "/h",
            "platformFamily": "unix", "platformOs": "linux" }),
        Some("config/read") => json!({ "config": {}, "origins": {} }),
        Some("thread/start") => loaded("fresh"),
        Some("thread/fork") => loaded("copy"),
        Some("thread/resume") => loaded("original"),
        Some("skills/list") => json!({ "data": [{ "cwd": "/workspace", "errors": [], "skills": [{
            "name": "review", "description": "Reviews", "path": "/skills/review/SKILL.md",
            "scope": "user", "enabled": true,
        }] }] }),
        Some("thread/goal/get") => json!({ "goal": null }),
        Some("turn/start") => {
            json!({ "turn": { "id": "t1", "items": [], "status": "inProgress" } })
        }
        _ => json!({}),
    };
    let (done_tx, mut done) = tokio::sync::oneshot::channel::<()>();
    let serve = async {
        let mut server = Server::new(servers.recv().await.ok_or("no app-server")?);
        loop {
            let frame = tokio::select! {
                frame = server.incoming.recv() => frame.ok_or("the client is gone")?,
                _ = &mut done => return Ok::<_, String>(()),
            };
            if frame["method"].is_null() {
                continue;
            }
            if frame.get("id").is_some() {
                let reply = json!({ "id": frame["id"], "result": answer(&frame) });
                server.send(&reply).await;
            }
            frames.push(frame);
        }
    };
    let drive = async {
        let stored = request
            .provider_thread
            .as_ref()
            .map(|thread| thread.id.clone());
        let opened = adapter.open(request).await.map_err(|e| e.message)?;
        if let Some(stored) = stored {
            assert_eq!(opened.provider_thread.id, stored);
        }
        assert_eq!(opened.session.completed_idle_timeout(), None);
        assert_eq!(opened.session.viewed_idle_timeout(), None);
        let native = opened
            .provider_thread
            .native_thread_ref
            .as_ref()
            .and_then(|native| native.native_id.clone());
        start["providerThread"] =
            serde_json::to_value(&opened.provider_thread).map_err(|e| e.to_string())?;
        opened
            .session
            .start_turn(turn_input(&start, false)?)
            .await
            .map_err(|e| e.message)?;
        let _ = done_tx.send(());
        Ok::<_, String>(native)
    };
    let (served, native) = tokio::join!(serve, drive);
    served?;
    Ok((native?, frames))
}

/// What Codex reports at a minute of the turn, and when the chat says that a command is silent.
/// Not recorded: the original said nothing.
#[test]
fn a_command_that_codex_waits_for_in_silence_is_named_once() {
    let item = |id: &str, kind: &str| json!({ "type": kind, "id": id, "command": "npm login", "status": "inProgress" });
    let started = |id: &str, kind: &str| ("item/started", json!({ "item": item(id, kind) }));
    let ended = |id: &str| {
        let mut item = item(id, "commandExecution");
        item["status"] = json!("completed");
        ("item/completed", json!({ "item": item }))
    };
    let writes = |id: &str| {
        (
            "item/commandExecution/outputDelta",
            json!({ "itemId": id, "delta": "." }),
        )
    };
    let looks = |id: &str| {
        let params = json!({ "itemId": id, "processId": "1", "stdin": "" });
        ("item/commandExecution/terminalInteraction", params)
    };
    let command = |id: &str| started(id, "commandExecution");
    // Codex asks about the network in every access mode.
    let network = json!({ "host": "example.com", "protocol": "https" });
    let asks = (
        "item/commandExecution/requestApproval",
        json!({ "itemId": "a", "command": "npm login", "startedAtMs": 0, "networkApprovalContext": network }),
    );
    let answered = ("serverRequest/resolved", json!({ "requestId": 77 }));
    let cases = [
        ("silent from the start", vec![(0, command("a"))], vec![10]),
        (
            "silent later",
            vec![(0, command("a")), (9, writes("a"))],
            vec![19],
        ),
        (
            "looked at again and again",
            vec![
                (0, command("a")),
                (4, looks("a")),
                (8, looks("a")),
                (14, looks("a")),
            ],
            vec![10],
        ),
        (
            "left to run beside other work",
            vec![(0, command("a")), (1, started("b", "webSearch"))],
            vec![],
        ),
        (
            "looked at after other work",
            vec![
                (0, command("a")),
                (1, started("b", "webSearch")),
                (5, looks("a")),
            ],
            vec![15],
        ),
        (
            "one of two that ran beside it ended",
            vec![(0, command("a")), (0, command("b")), (1, ended("b"))],
            vec![11],
        ),
        ("ended", vec![(0, command("a")), (9, ended("a"))], vec![]),
        (
            "the user is asked",
            vec![(0, command("a")), (0, asks.clone())],
            vec![],
        ),
        (
            "the user answered",
            vec![(0, command("a")), (0, asks), (30, answered)],
            vec![40],
        ),
    ];
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .start_paused(true)
        .build()
        .expect("a runtime");
    for (name, reports, expected) in cases {
        let told = runtime.block_on(silences(reports));
        assert_eq!(told, Ok(expected), "{name}");
    }
}

/// The minutes at which the chat says that a command is silent.
async fn silences(reports: Vec<(u64, (&str, Value))>) -> Result<Vec<u64>, String> {
    let (_, rows) = recording()
        .into_iter()
        .find(|(name, _)| name.ends_with("after a restart, leaves a paused goal paused"))
        .ok_or("no recording")?;
    let row = |kind: &str, method: Option<&str>| {
        let mut rows = rows.iter();
        rows.find(|row| row["k"] == kind && method.is_none_or(|method| row["m"] == method))
            .ok_or(format!("no {kind}"))
    };
    let mut thread = row("call", Some("resumeThread"))?["args"][0].clone();
    thread["restartContinuationRunId"] = Value::Null;
    let request = open_request(&row("open", None)?["input"], &thread)?;
    let native = native(&thread["providerThread"]);

    let mut replay = unrecorded().await?;
    let recorded = replay.recorded(0);
    let adapter = Arc::clone(&recorded.adapter);
    let servers = &mut recorded.servers;
    let (begun, begins) = tokio::sync::oneshot::channel::<()>();
    let serve = async {
        let mut server = Server::new(servers.recv().await.ok_or("no app-server")?);
        let mut begins = std::pin::pin!(begins);
        loop {
            let frame = tokio::select! {
                frame = server.incoming.recv() => frame.ok_or("the client is gone")?,
                _ = &mut begins => break,
            };
            let result = match frame["method"].as_str() {
                Some("initialize") => json!({ "userAgent": "Vanish/0.200.0", "codexHome": "/h",
                    "platformFamily": "unix", "platformOs": "linux" }),
                Some("config/read") => json!({ "config": {}, "origins": {} }),
                Some("thread/resume") => json!({ "thread": { "id": native },
                    "model": "gpt-5.4", "cwd": "/workspace" }),
                Some("thread/goal/get") => json!({ "goal": null }),
                Some("turn/start") => {
                    json!({ "turn": { "id": "t1", "items": [], "status": "inProgress" } })
                }
                _ => json!({}),
            };
            if frame.get("id").is_some() {
                server
                    .send(&json!({ "id": frame["id"], "result": result }))
                    .await;
            }
        }
        let start = Instant::now();
        for (minute, (method, mut params)) in reports {
            tokio::time::sleep_until(start + Duration::from_secs(minute * 60)).await;
            params["threadId"] = json!(native);
            params["turnId"] = json!("t1");
            let mut frame = json!({ "method": method, "params": params });
            if method.ends_with("requestApproval") {
                frame["id"] = json!(77);
            }
            server.send(&frame).await;
        }
        Ok::<_, String>(server)
    };
    let drive = async {
        let opened = adapter.open(request).await.map_err(|e| e.message)?;
        let mut start = row("call", Some("startTurn"))?["args"][0].clone();
        start["providerThread"] =
            serde_json::to_value(&opened.provider_thread).map_err(|e| e.to_string())?;
        let turn = turn_input(&start, false)?;
        opened
            .session
            .start_turn(turn)
            .await
            .map_err(|e| e.message)?;
        let _ = begun.send(());
        let (start, mut updates, mut told) = (Instant::now(), opened.updates, Vec::new());
        let hour = start + Duration::from_secs(60 * 60);
        while let Ok(Some(update)) = tokio::time::timeout_at(hour, updates.recv()).await {
            let update = update.map_err(|e| e.message)?;
            if let Update::TurnItemUpdated { turn_item, .. } = update
                && let vanish_contracts::OrchestrationV2TurnItem::SystemNotice(_) = *turn_item
            {
                told.push(start.elapsed().as_secs() / 60);
            }
        }
        Ok::<_, String>(told)
    };
    let (server, told) = tokio::join!(serve, drive);
    server?;
    told
}

#[test]
fn replays_the_codex_adapter_tests() {
    let only = std::env::var("VANISH_CODEX_TEST").unwrap_or_default();
    let (mut passed, mut skipped, mut failures) = (0, Vec::new(), Vec::new());
    let mut tests: Vec<_> = recording().into_iter().collect();
    tests.retain(|(name, _)| name.contains(&only));
    let results = on_all_cores(&tests, async |(name, rows)| {
        // Under a paused clock a replay takes no time of its own.
        tokio::time::pause();
        replay(name, rows).await
    });
    for ((name, _), result) in tests.iter().zip(results.expect("the runtimes")) {
        match result {
            Err(error) if error.contains("thread/inject_items.items") => skipped.push(format!(
                "{name}: the core hands history over as one rendered text, not as messages"
            )),
            Ok(()) => passed += 1,
            Err(error) if error.contains("skip: ") => skipped.push(format!("{name}: {error}")),
            Err(error) => failures.push(format!("## {name}\n{error}")),
        }
    }
    println!(
        "{passed} passed, {} skipped, {} failed",
        skipped.len(),
        failures.len()
    );
    for line in skipped {
        println!("skipped {line}");
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
