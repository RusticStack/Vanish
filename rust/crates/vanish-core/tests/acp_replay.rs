//! Replays what the ACP adapter did as Antigravity in its own tests against the
//! Rust bridge: the same calls, the same messages of an agent in this process, and every prompt,
//! answer and update compared in the order they happened. Time is virtual on both sides.
//!
//! `VANISH_ACP_TEST` runs only the tests whose name contains it.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;

use flate2::read::GzDecoder;
use regex::Regex;
use serde_json::{Map, Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, DuplexStream, ReadHalf, WriteHalf};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use tokio::time::Instant;
use vanish_acp::{Agent, SessionInfo, SessionOptions};
use vanish_contracts::{DateTimeUtc, ServerSettings, ThreadId};
use vanish_core::Env;
use vanish_core::ids::RandomIds;
use vanish_core::model::{
    BoxFuture, Clock, ForkInput, OpenSession, Opened, ProviderAdapter, ProviderError,
    ProviderErrorKind, ProviderResult, ProviderSession, RequestAnswer, RollbackTarget, SteerInput,
    TurnInput, TurnMessage, Update,
};
use vanish_core::sessions::acp::{AcpAdapter, AcpConfig, AcpHost};
use vanish_core::sessions::mcp::{McpSession, McpSessions, Reach};
use vanish_core::sessions::replay;
use vanish_core::store::Store;
use vanish_core::testing::{FixedSettings, folder};
use vanish_db::Database;

/// Virtual time a step may take; the clock is paused, so this costs nothing.
const STEP: Duration = Duration::from_secs(3_600);

// Recording

/// Puts the folders of a test that reads files into `dir`, with the files it read.
fn with_files(rows: Vec<Value>, dir: &Path) -> Vec<Value> {
    static ROOT: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r#"/repo\b[^\s"'<>()]*"#).expect("constant pattern"));
    fn moved(value: Value, dir: &Path) -> Value {
        match value {
            Value::String(text) => {
                let place = |found: &regex::Captures<'_>| {
                    let path = format!("{}{}", dir.display(), &found[0]);
                    if cfg!(windows) {
                        path
                    } else {
                        path.replace('\\', "/")
                    }
                };
                Value::String(ROOT.replace_all(&text, place).into_owned())
            }
            Value::Array(items) => items.into_iter().map(|v| moved(v, dir)).collect(),
            Value::Object(map) => {
                Value::Object(map.into_iter().map(|(k, v)| (k, moved(v, dir))).collect())
            }
            other => other,
        }
    }
    let reads = |row: &Value| row["k"] == "sreq" && row["m"] == "fs/read_text_file";
    if !rows.iter().any(reads) {
        return rows;
    }
    let rows: Vec<Value> = rows.into_iter().map(|row| moved(row, dir)).collect();
    for row in rows.iter().filter(|row| reads(row)) {
        let answer = rows
            .iter()
            .find(|r| r["k"] == "sres" && r["id"] == row["id"]);
        let content = answer.and_then(|answer| answer["ok"]["content"].as_str());
        let path = PathBuf::from(text_of(&row["params"]["path"]));
        if let Some(content) = content {
            std::fs::create_dir_all(path.parent().expect("a folder")).expect("the folder");
            std::fs::write(path, content).expect("the file");
        }
    }
    rows
}

fn recording() -> Vec<(String, Vec<Value>)> {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/acp_adapter.jsonl.gz"
    );
    let file = std::fs::File::open(path).expect("the recording");
    let mut tests: Vec<(String, Vec<Value>)> = Vec::new();
    let mut index = HashMap::new();
    for line in BufReader::new(GzDecoder::new(file)).lines() {
        let row: Value = serde_json::from_str(&line.expect("a line")).expect("a JSON line");
        let name = row["t"].as_str().unwrap_or_default().to_owned();
        let at = *index.entry(name.clone()).or_insert_with(|| {
            tests.push((name, Vec::new()));
            tests.len() - 1
        });
        tests[at].1.push(row);
    }
    tests
}

// Comparison

/// Matches recorded values against produced ones. Random ids differ between runs: the first
/// sight of one pairs it with what stands in its place.
#[derive(Default, Clone)]
struct Matcher {
    ids: HashMap<String, String>,
    /// How far apart times may be, in milliseconds.
    slack: u64,
    /// The recorded conversation is older than ids that name the instance.
    without_instance: bool,
}

impl Matcher {
    fn new(name: &str) -> Self {
        Self {
            // Text is written in steps of 50 ms on both sides, counted from different moments.
            // The recorded clock ran on while the adapter read files.
            // The adapter withdrew a request 2 s after a stop; the bridge does so at once.
            slack: match name {
                name if name.contains("mid-turn restart recovery") => 1_000,
                name if name.contains(ANY_ORDER[0].0) => 2_100,
                _ => 100,
            },
            without_instance: ["cancels before a restart", "skips cancel on a regular"]
                .iter()
                .any(|part| name.contains(part)),
            ..Self::default()
        }
    }

    fn same_time(&self, expected: &str, actual: &str) -> bool {
        let time = |text: &str| serde_json::from_value::<DateTimeUtc>(json!(text)).ok();
        expected.len() == 24
            && match (time(expected), time(actual)) {
                (Some(a), Some(b)) => a.epoch_millis().abs_diff(b.epoch_millis()) <= self.slack,
                _ => false,
            }
    }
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
    let (mut around, mut ids) = (Vec::new(), Vec::new());
    let (mut start, mut at) = (0, 0);
    while at + 36 <= text.len() {
        if text.get(at..at + 36).is_some_and(is_uuid) {
            around.push(&text[start..at]);
            ids.push(&text[at..at + 36]);
            at += 36;
            start = at;
        } else {
            at += 1;
        }
    }
    around.push(&text[start..]);
    (around, ids)
}

impl Matcher {
    fn text(&mut self, expected: &str, actual: &str) -> bool {
        if self.without_instance && actual.contains("provider-instance%") {
            let actual = actual
                .replace("provider-instance%253Aantigravity-test%253A", "")
                .replace("provider-instance%3Aantigravity-test%3A", "");
            return expected == actual;
        }
        let (around, ids) = split_ids(expected);
        let (their_around, their_ids) = split_ids(actual);
        around == their_around
            && ids.into_iter().zip(their_ids).all(|(id, theirs)| {
                self.ids
                    .entry(id.to_owned())
                    .or_insert_with(|| theirs.to_owned())
                    == theirs
            })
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
                let none = Value::Null;
                // The real session marks a changed snippet, whose place in the file is not
                // known; the recorded double did not, so it shows a diff from line 1.
                let snippet = b.get("oldStr").is_some_and(Value::is_string);
                for (key, value) in a {
                    if snippet && key == "diffStr" {
                        continue;
                    }
                    let theirs = b.get(key).unwrap_or(&none);
                    if defaulted(key, value) && defaulted(key, theirs) {
                        continue;
                    }
                    // Our ids always name the instance.
                    if self.without_instance && key == "nativeMetadata" {
                        continue;
                    }
                    let found = self.differ(value, theirs, &format!("{path}.{key}"));
                    if found.is_some() {
                        return found;
                    }
                }
                b.iter()
                    .find(|(key, value)| {
                        !a.contains_key(*key)
                            && !value.is_null()
                            && !defaulted(key, value)
                            && !(snippet && matches!(key.as_str(), "oldStr" | "newStr"))
                    })
                    .map(|(key, value)| format!("{path}.{key}: not recorded, got {}", brief(value)))
            }
            // A hunk of one line, written in both ways of a unified diff.
            (Value::String(a), Value::String(b))
                if a.contains("@@ -") && a.replace(",1 ", " ") == *b =>
            {
                None
            }
            (Value::Array(a), Value::Array(b)) if a.len() == b.len() => a
                .iter()
                .zip(b)
                .enumerate()
                .find_map(|(at, (a, b))| self.differ(a, b, &format!("{path}[{at}]"))),
            (Value::String(a), Value::String(b)) if self.text(a, b) || self.same_time(a, b) => None,
            (Value::Number(a), Value::Number(b)) if a.as_f64() == b.as_f64() => None,
            (a, b) if a == b => None,
            (a, b) => Some(format!("{path}: recorded {}, got {}", brief(a), brief(b))),
        }
    }
}

/// Values that mean the same as none to every reader of the record.
fn defaulted(key: &str, value: &Value) -> bool {
    value.is_null()
        || match key {
            "pendingBackgroundTasks" | "options" | "issues" => {
                value.as_array().is_some_and(Vec::is_empty)
            }
            "multiSelect" => value == false,
            _ => false,
        }
}

fn brief(value: &Value) -> String {
    let text = value.to_string();
    match text.char_indices().nth(900) {
        Some((at, _)) => format!("{}…", &text[..at]),
        None => text,
    }
}

// The agent

/// What the session is set to.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Setup {
    model: Option<String>,
    mode: Option<String>,
    options: BTreeMap<String, String>,
}

fn text_of(value: &Value) -> String {
    value
        .as_str()
        .map_or_else(|| value.to_string(), str::to_owned)
}

impl Setup {
    /// From the answer that opened a session.
    fn of(opened: &Value) -> Self {
        let mut setup = Self {
            mode: opened["modes"]["currentModeId"].as_str().map(str::to_owned),
            ..Self::default()
        };
        for option in opened["configOptions"].as_array().into_iter().flatten() {
            setup.set(option, &option["currentValue"]);
        }
        setup
    }

    fn set(&mut self, option: &Value, value: &Value) {
        let value = text_of(value);
        match option["category"].as_str() {
            Some("model") => self.model = Some(value),
            Some("mode") => self.mode = Some(value),
            _ => {
                self.options.insert(text_of(&option["id"]), value);
            }
        }
    }
}

#[derive(Default)]
struct AgentState {
    /// How often a session was opened, and the answers to give, in order.
    openings: VecDeque<Result<Value, Value>>,
    initialize: Value,
    client_terminal: bool,
    prompt_id: Value,
    fork: Option<Value>,
    session: Value,
    setup: Setup,
    /// Values the recorded agent refused, with its answer.
    refused: Vec<(String, Value)>,
    prompts: VecDeque<(Value, Value, Setup)>,
    answers: HashMap<String, Value>,
    cancels: VecDeque<Value>,
    opened_with: Vec<(String, Value)>,
    /// The client is gone.
    closed: bool,
}

impl AgentState {
    /// The answer to a request, `None` for one the recording answers.
    fn answer(&mut self, frame: &Value) -> Option<Result<Value, Value>> {
        let params = &frame["params"];
        Some(match frame["method"].as_str().unwrap_or_default() {
            "initialize" => {
                self.client_terminal = params["clientCapabilities"]["terminal"] == true;
                Ok(self.initialize.clone())
            }
            method @ ("session/new" | "session/resume" | "session/load") => {
                self.opened_with.push((method.to_owned(), params.clone()));
                let opening = if self.openings.len() > 1 {
                    self.openings.pop_front()
                } else {
                    self.openings.front().cloned()
                };
                let answer = opening.unwrap_or_else(|| Ok(json!({"sessionId": "unrecorded"})));
                if let Ok(session) = &answer {
                    self.session = session.clone();
                    self.setup = Setup::of(session);
                }
                answer
            }
            "session/fork" => Ok(self.fork.clone().unwrap_or(Value::Null)),
            "session/set_mode" => match self.refusal(&params["modeId"]) {
                Some(refusal) => Err(refusal),
                None => {
                    self.setup.mode = Some(text_of(&params["modeId"]));
                    Ok(json!({}))
                }
            },
            "session/set_config_option" => match self.refusal(&params["value"]) {
                Some(refusal) => Err(refusal),
                None => {
                    let id = &params["configId"];
                    let options = self.session["configOptions"].as_array_mut();
                    let option = options
                        .into_iter()
                        .flatten()
                        .find(|option| option["id"] == *id);
                    if let Some(option) = option {
                        option["currentValue"] = params["value"].clone();
                        let option = option.clone();
                        self.setup.set(&option, &params["value"]);
                    }
                    Ok(json!({"configOptions": self.session["configOptions"]}))
                }
            },
            "session/prompt" => {
                self.prompt_id = params["_meta"]["promptId"].clone();
                let entry = (
                    frame["id"].clone(),
                    params["prompt"].clone(),
                    self.setup.clone(),
                );
                self.prompts.push_back(entry);
                return None;
            }
            _ => Ok(json!({})),
        })
    }

    fn refusal(&self, value: &Value) -> Option<Value> {
        let value = text_of(value);
        let refused = self.refused.iter().find(|(refused, _)| *refused == value);
        refused.map(|(_, error)| error.clone())
    }
}

/// One agent process of the recording.
struct Double {
    state: Arc<Mutex<AgentState>>,
    writer: Arc<tokio::sync::Mutex<Option<WriteHalf<DuplexStream>>>>,
    reader: JoinHandle<()>,
    changed: Arc<tokio::sync::Notify>,
    barriers: u64,
}

async fn send(writer: &tokio::sync::Mutex<Option<WriteHalf<DuplexStream>>>, frame: &Value) {
    let line = format!("{frame}\n");
    if let Some(writer) = &mut *writer.lock().await {
        // A client that is gone shows up where its answer is missing.
        let _ = writer.write_all(line.as_bytes()).await;
    }
}

impl Double {
    fn new(stream: DuplexStream, state: AgentState) -> Self {
        let (read, write): (ReadHalf<DuplexStream>, _) = tokio::io::split(stream);
        let state = Arc::new(Mutex::new(state));
        let writer = Arc::new(tokio::sync::Mutex::new(Some(write)));
        let changed = Arc::new(tokio::sync::Notify::new());
        let (theirs, answers, note) = (state.clone(), writer.clone(), changed.clone());
        let reader = tokio::spawn(async move {
            let mut lines = tokio::io::BufReader::new(read).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                let frame: Value = serde_json::from_str(&line).expect("a JSON frame");
                let id = &frame["id"];
                let answer = {
                    let mut state = theirs.lock().expect("agent");
                    if frame.get("method").is_none() {
                        state.answers.insert(text_of(id), frame.clone());
                        None
                    } else if id.is_null() {
                        if frame["method"] == "session/cancel" {
                            state.cancels.push_back(frame["params"].clone());
                        }
                        None
                    } else {
                        state.answer(&frame)
                    }
                };
                let frame = match answer {
                    Some(Ok(result)) => json!({"jsonrpc": "2.0", "id": id, "result": result}),
                    Some(Err(error)) => json!({"jsonrpc": "2.0", "id": id, "error": error}),
                    None => {
                        note.notify_waiters();
                        continue;
                    }
                };
                send(&answers, &frame).await;
                note.notify_waiters();
            }
            theirs.lock().expect("agent").closed = true;
            note.notify_waiters();
        });
        Self {
            state,
            writer,
            reader,
            changed,
            barriers: 0,
        }
    }

    async fn send(&self, frame: &Value) {
        send(&self.writer, frame).await;
    }

    async fn wait<T>(&self, find: impl Fn(&mut AgentState) -> Option<T>) -> Option<T> {
        tokio::time::timeout(STEP, async {
            loop {
                let changed = self.changed.notified();
                tokio::pin!(changed);
                changed.as_mut().enable();
                if let Some(found) = find(&mut self.state.lock().expect("agent")) {
                    return found;
                }
                changed.await;
            }
        })
        .await
        .ok()
    }

    /// Returns once the client has handled everything sent so far.
    async fn barrier(&mut self) {
        self.barriers += 1;
        let id = format!("barrier-{}", self.barriers);
        self.send(&json!({"jsonrpc": "2.0", "id": id, "method": "test/barrier", "params": {}}))
            .await;
        if self.writer.lock().await.is_some() {
            self.wait(|state| match state.closed {
                true => Some(Value::Null),
                false => state.answers.remove(&id),
            })
            .await;
        }
    }

    async fn close(&self) {
        *self.writer.lock().await = None;
        self.reader.abort();
    }
}

const OPENS: [&str; 4] = ["start", "newSession", "loadSession", "resumeSession"];

/// The recorded answers of one agent process. The adapter opened further sessions in the running
/// process where the bridge starts another one, so each of them gets a process of its own.
fn agent_states(rows: &[Value], s: &Value, p: &Value) -> VecDeque<AgentState> {
    let mut states = VecDeque::from([AgentState::default()]);
    let mut asked: HashMap<u64, (&str, &Value)> = HashMap::new();
    for row in rows.iter().filter(|row| row["s"] == *s && row["p"] == *p) {
        let id = row["id"].as_u64().unwrap_or_default();
        if row["k"] == "req" {
            asked.insert(id, (row["m"].as_str().unwrap_or_default(), &row["args"]));
        }
        let (true, Some((method, args))) = (row["k"] == "res", asked.get(&id)) else {
            continue;
        };
        let error = &row["err"];
        let refusal = json!({
            "code": error["code"].as_i64().unwrap_or(-32603),
            "message": error["errorMessage"].as_str()
                .or(error["message"].as_str()).unwrap_or_default(),
        });
        if OPENS.contains(method)
            && states
                .back()
                .is_some_and(|state| matches!(state.openings.back(), Some(Ok(_))))
        {
            states.push_back(AgentState::default());
        }
        let state = states.back_mut().expect("a state");
        match *method {
            method if OPENS.contains(&method) && error.is_null() => {
                state.initialize = row["ok"]["initializeResult"].clone();
                let mut opened = row["ok"]["sessionSetupResult"].clone();
                if !row["ok"]["sessionId"].is_null() {
                    opened["sessionId"] = row["ok"]["sessionId"].clone();
                }
                state.openings.push_back(Ok(opened));
            }
            method if OPENS.contains(&method) && error["tag"] != "Interrupted" => {
                state.openings.push_back(Err(refusal));
            }
            "forkSession" => state.fork = Some(row["ok"]["sessionSetupResult"].clone()),
            "setModel" | "setMode" | "setConfigOption" if !error.is_null() => {
                let value = args.as_array().and_then(|args| args.last());
                let value = value.map(text_of).unwrap_or_default();
                state.refused.push((value, refusal));
            }
            _ => {}
        }
    }
    for state in &mut states {
        if state.initialize["protocolVersion"].is_null() {
            state.initialize =
                json!({"protocolVersion": 1, "agentInfo": {"name": "agy", "version": "1.6.3"}});
        }
        let version = &mut state.initialize["agentInfo"]["version"];
        if version == "1.5.11" || version == "1.5.29" {
            // Older releases are refused; nothing these tests show changed with the next one.
            *version = "1.5.30".into();
        }
    }
    states
}

// The server around the bridge

struct Host {
    /// The next processes, by session.
    states: Mutex<VecDeque<AgentState>>,
    started: mpsc::UnboundedSender<Double>,
    observed_model: Mutex<Option<String>>,
    mcp: Option<McpSession>,
}

impl McpSessions for Host {
    fn mcp_session<'a>(&'a self, _: &'a ThreadId) -> BoxFuture<'a, Option<McpSession>> {
        Box::pin(async { self.mcp.clone() })
    }
}

impl AcpHost for Host {
    fn session_changed(&self, _: &Path, info: &SessionInfo) {
        *self.observed_model.lock().unwrap() = info.current_model().map(str::to_owned);
    }

    fn connect<'a>(
        &'a self,
        options: &'a SessionOptions,
    ) -> BoxFuture<'a, Result<(Agent, SessionInfo), vanish_acp::Error>> {
        let (ours, theirs) = tokio::io::duplex(1 << 20);
        let state = self.states.lock().expect("states").pop_front();
        let double = Double::new(theirs, state.unwrap_or_default());
        // The test may have ended.
        let _ = self.started.send(double);
        let (read, write) = tokio::io::split(ours);
        Box::pin(Agent::connect(read, write, options))
    }

    fn attachments_dir(&self) -> PathBuf {
        PathBuf::from("/rec/attachments")
    }

    fn skills<'a>(&'a self, _: &'a Path) -> BoxFuture<'a, HashSet<String>> {
        Box::pin(async { HashSet::from(["review".to_owned(), "hidden".to_owned()]) })
    }
}

/// The test's clock: the recorded start and the virtual time since.
struct VirtualClock(i64, Instant);

impl Clock for VirtualClock {
    fn now(&self) -> DateTimeUtc {
        let passed = i64::try_from(self.1.elapsed().as_millis()).unwrap_or_default();
        DateTimeUtc::from_epoch_millis(self.0 + passed).expect("a time")
    }
}

// The driver

type Updates = mpsc::UnboundedReceiver<Option<ProviderResult<Update>>>;

/// One provider session of the recording.
struct Recorded {
    adapter: Arc<AcpAdapter>,
    /// Where the agents get the folders that have them ask first.
    gates: PathBuf,
    started: mpsc::UnboundedReceiver<Double>,
    /// Processes by their recorded number, in the order they started.
    doubles: Vec<(u64, Double)>,
    updates: Updates,
    /// Updates that were looked at and are still to be compared.
    held: VecDeque<Value>,
    forward: mpsc::UnboundedSender<Option<ProviderResult<Update>>>,
    session: Option<Arc<dyn ProviderSession>>,
    opening: Option<JoinHandle<ProviderResult<Opened>>>,
    opened: Option<Result<Value, ProviderError>>,
    /// What the recorded adapter has set its agent to.
    setup: Setup,
}

enum Outcome {
    Unit(JoinHandle<ProviderResult<()>>),
    Value(JoinHandle<ProviderResult<Value>>),
    Open,
    Nothing,
}

struct Replay<'a> {
    name: &'a str,
    rows: &'a [Value],
    /// The provider thread as the recording last reported it.
    thread: Value,
    env: Env,
    began: Instant,
    epoch: i64,
    matcher: Matcher,
    recorded: HashMap<u64, Recorded>,
    /// Recorded prompt id to its process and JSON-RPC id.
    prompts: HashMap<u64, (u64, Value)>,
    requests: HashMap<u64, (String, Value)>,
    calls: HashMap<u64, (String, Outcome)>,
}

fn read<T: serde::de::DeserializeOwned>(value: &Value, what: &str) -> Result<T, String> {
    serde_json::from_value(value.clone()).map_err(|error| format!("{what}: {error}"))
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
        text: text_of(&message["text"]),
        attachments: read(&message["attachments"], "attachments")?,
        carried_steer_message_ids: Vec::new(),
        origin: read(&Value::Object(origin), "message")?,
    })
}

fn turn_input(args: &Value) -> Result<TurnInput, String> {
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
        restart_continuation_of_run_id: read(&args["restartContinuationOfRunId"], "runId")?,
        resume: false,
        message: turn_message(&args["message"], &args["threadId"])?,
        inline_context_length: 0,
        model_selection: read(&args["modelSelection"], "modelSelection")?,
        runtime_policy: read(&args["runtimePolicy"], "runtimePolicy")?,
    })
}

fn error_json(error: &ProviderError) -> Value {
    json!({"tag": error.kind.tag(), "message": error.message, "cause": error.cause})
}

impl Replay<'_> {
    fn recorded(&mut self, s: u64, instance: &Value) -> &mut Recorded {
        let (rows, env) = (self.rows, self.env.clone());
        self.recorded.entry(s).or_insert_with(|| {
            let states = rows
                .iter()
                .filter(|row| row["s"] == s && row["k"] == "open")
                .flat_map(|row| agent_states(rows, &row["s"], &row["p"]))
                .collect();
            let (tx, started) = mpsc::unbounded_channel();
            let host = Arc::new(Host {
                states: Mutex::new(states),
                started: tx,
                observed_model: Mutex::default(),
                mcp: None,
            });
            let gates = folder().expect("a folder");
            let config = AcpConfig {
                instance_id: read(instance, "instance").expect("an instance"),
                launch: vanish_acp::Launch {
                    gates: Some(gates.clone()),
                    ..vanish_acp::Launch::default()
                },
                default_model: None,
                continuation_key: None,
                enabled: true,
            };
            let (forward, updates) = mpsc::unbounded_channel();
            Recorded {
                adapter: Arc::new(AcpAdapter::new(env, host, config)),
                gates,
                started,
                doubles: Vec::new(),
                updates,
                held: VecDeque::new(),
                forward,
                session: None,
                opening: None,
                opened: None,
                setup: Setup::default(),
            }
        })
    }

    /// The process the recording calls `p`.
    async fn double(&mut self, s: u64, p: u64) -> Result<&mut Double, String> {
        let recorded = self.recorded(s, &Value::Null);
        if !recorded.doubles.iter().any(|(known, _)| *known == p) {
            let double = tokio::time::timeout(STEP, recorded.started.recv())
                .await
                .ok()
                .flatten()
                .ok_or("the bridge started no agent")?;
            recorded.doubles.push((p, double));
        }
        let at = recorded.doubles.iter().position(|(known, _)| *known == p);
        Ok(&mut recorded.doubles[at.expect("just added")].1)
    }

    async fn opened(&mut self, s: u64) -> Result<(), String> {
        let recorded = self.recorded(s, &Value::Null);
        let Some(opening) = recorded.opening.take() else {
            return Ok(());
        };
        let opened = tokio::time::timeout(STEP, opening)
            .await
            .map_err(|_| "the session did not open")?
            .map_err(|error| error.to_string())?;
        recorded.opened = Some(opened.map(|mut opened| {
            assert_eq!(
                opened.session.completed_idle_timeout(),
                Some(Duration::from_secs(30))
            );
            recorded.session = Some(opened.session);
            let forward = recorded.forward.clone();
            tokio::spawn(async move {
                while let Some(update) = opened.updates.recv().await {
                    if forward.send(Some(update)).is_err() {
                        return;
                    }
                }
                let _ = forward.send(None);
            });
            json!(opened.provider_thread)
        }));
        Ok(())
    }

    async fn session(&mut self, s: u64) -> Result<Arc<dyn ProviderSession>, String> {
        self.opened(s).await?;
        self.recorded(s, &Value::Null)
            .session
            .clone()
            .ok_or_else(|| "no open session".to_owned())
    }

    /// Makes the call a recorded line names.
    async fn call(&mut self, row: &Value, rest: &[Value]) -> Result<(), String> {
        let s = row["s"].as_u64().unwrap_or_default();
        let name = text_of(&row["m"]);
        let args = self.matcher.translate(&row["args"][0]);
        let id = row["id"].as_u64().unwrap_or_default();
        let outcome = match name.as_str() {
            "openSession" => {
                // The bridge opens the conversation at once: that needs what comes next.
                let load = rest.iter().find(|next| {
                    next["s"] == row["s"]
                        && next["k"] == "call"
                        && matches!(next["m"].as_str(), Some("ensureThread" | "resumeThread"))
                });
                let load = load.map_or(Value::Null, |load| load["args"][0].clone());
                let known = [&load["existingProviderThread"], &load["providerThread"]]
                    .into_iter()
                    .find(|thread| !thread.is_null());
                let request = OpenSession {
                    thread_id: read(&args["threadId"], "threadId")
                        .or_else(|_| read(&load["threadId"], "threadId"))?,
                    provider_session_id: read(&args["providerSessionId"], "providerSessionId")?,
                    model_selection: read(&args["modelSelection"], "modelSelection")?,
                    runtime_policy: read(&args["runtimePolicy"], "runtimePolicy")?,
                    provider_thread: match known {
                        Some(thread) => read(thread, "providerThread")?,
                        None => None,
                    },
                    resume_from_session: None,
                    initial_native_thread_id: read(&args["initialNativeThreadId"], "native id")?,
                    imported_native_session: false,
                    fork_native_session: false,
                    restart_continuation_run_id: None,
                };
                let recorded = self.recorded(s, &row["instance"]);
                let adapter = Arc::clone(&recorded.adapter);
                recorded.opening = Some(tokio::spawn(async move { adapter.open(request).await }));
                Outcome::Nothing
            }
            "ensureThread" | "resumeThread" => Outcome::Open,
            "startTurn" => {
                let turn = turn_input(&args)?;
                let session = self.session(s).await?;
                Outcome::Unit(tokio::spawn(async move { session.start_turn(turn).await }))
            }
            "compactThread" => {
                let mut turn = turn_input(&args)?;
                // The core calls it for this text only.
                turn.message.text = "/compact".into();
                let session = self.session(s).await?;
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
                let session = self.session(s).await?;
                Outcome::Unit(tokio::spawn(async move { session.steer(input).await }))
            }
            "interruptTurn" => {
                let turn = read(&args["providerTurnId"], "providerTurnId")?;
                let restart = args["requestRuntimeRestart"].as_bool().unwrap_or_default();
                let session = self.session(s).await?;
                Outcome::Unit(tokio::spawn(async move {
                    session.interrupt(turn, restart).await
                }))
            }
            "respondToRuntimeRequest" => {
                let answer = RequestAnswer {
                    request_id: read(&args["requestId"], "requestId")?,
                    decision: read(&args["decision"], "decision")?,
                    feedback: read(&args["feedback"], "feedback")?,
                    answers: read(&args["answers"], "answers")?,
                };
                let session = self.session(s).await?;
                Outcome::Unit(tokio::spawn(async move { session.respond(answer).await }))
            }
            "rollbackThread" => {
                let target = RollbackTarget::ThreadStart;
                let turns = read(&args["providerThreadTurns"], "providerThreadTurns")?;
                let session = self.session(s).await?;
                Outcome::Value(tokio::spawn(async move {
                    Ok(json!(session.rollback(target, turns).await?))
                }))
            }
            "forkThread" => {
                let source = &args["sourceProviderThread"];
                let input = ForkInput {
                    source_provider_thread: read(source, "source")?,
                    target_thread_id: read(&args["targetThreadId"], "targetThreadId")?,
                    source_turns: read(&args["sourceProviderTurns"], "sourceProviderTurns")?,
                    provider_turn_id: read(&args["providerTurnId"], "providerTurnId")?,
                    model_selection: self.selection(s)?,
                    runtime_policy: self.policy(s)?,
                };
                let session = self.session(s).await?;
                Outcome::Value(tokio::spawn(async move {
                    Ok(json!(session.fork(input).await?))
                }))
            }
            "hasPendingBackgroundWork" => {
                let session = self.session(s).await?;
                Outcome::Value(tokio::spawn(async move {
                    Ok(json!(session.work().await.and_then(|work| work.background)))
                }))
            }
            "hasRunningDetachedCommand" => {
                let session = self.session(s).await?;
                Outcome::Value(tokio::spawn(async move {
                    Ok(json!(session.work().await.and_then(|work| work.detached)))
                }))
            }
            "awaitBackgroundTasks" => {
                let ids = read(&args["taskIds"], "taskIds")?;
                let awaited = args["awaited"].as_bool().unwrap_or(true);
                let session = self.session(s).await?;
                Outcome::Value(tokio::spawn(async move {
                    let matched = session.await_background_tasks(ids, awaited, false).await?;
                    Ok(json!({ "matched": matched }))
                }))
            }
            // Nothing the core asks of this bridge.
            _ => Outcome::Nothing,
        };
        self.calls.insert(id, (name, outcome));
        Ok(())
    }

    fn opening_args(&self, s: u64) -> &Value {
        self.rows
            .iter()
            .find(|row| row["s"] == s && row["m"] == "openSession")
            .map_or(&Value::Null, |row| &row["args"][0])
    }

    fn selection<T: serde::de::DeserializeOwned>(&self, s: u64) -> Result<T, String> {
        read(&self.opening_args(s)["modelSelection"], "modelSelection")
    }

    fn policy<T: serde::de::DeserializeOwned>(&self, s: u64) -> Result<T, String> {
        read(&self.opening_args(s)["runtimePolicy"], "runtimePolicy")
    }

    async fn returned(&mut self, row: &Value) -> Result<(), String> {
        let s = row["s"].as_u64().unwrap_or_default();
        let id = row["id"].as_u64().unwrap_or_default();
        let Some((name, outcome)) = self.calls.remove(&id) else {
            return Ok(());
        };
        let failed = &row["err"];
        let mut recorded = self.matcher.translate(&row["ok"]);
        if name == "rollbackThread" {
            recorded = recorded["providerThread"].take();
        }
        async fn done<T>(task: JoinHandle<ProviderResult<T>>) -> Result<ProviderResult<T>, String> {
            tokio::time::timeout(STEP, task)
                .await
                .map_err(|_| "did not return".to_owned())?
                .map_err(|error| error.to_string())
        }
        let actual = match outcome {
            Outcome::Nothing => return Ok(()),
            Outcome::Open => {
                self.opened(s).await?;
                match &self.recorded(s, &Value::Null).opened {
                    Some(opened) => opened.clone(),
                    None => return Ok(()),
                }
            }
            // A test that ends drops what it still waits for.
            _ if failed["tag"] == "Interrupted" => return Ok(()),
            Outcome::Unit(task) => done(task)
                .await
                .map_err(|error| format!("{name} {error}"))?
                .map(|()| Value::Null),
            Outcome::Value(task) => done(task)
                .await
                .map_err(|error| format!("{name} {error}"))?,
        };
        if name == "startTurn" && actual.is_ok() {
            self.asks_as_the_turn_says(s, id)?;
        }
        match actual {
            Ok(value) if failed.is_null() => {
                if recorded.is_null() {
                    return Ok(());
                }
                self.matcher
                    .differ(&recorded, &value, &name)
                    .map_or(Ok(()), Err)
            }
            Ok(value) => Err(format!(
                "{name} succeeded with {}; recorded {}",
                brief(&value),
                brief(failed)
            )),
            Err(error) if failed.is_null() => Err(format!("{name} failed: {}", error_json(&error))),
            Err(error) => {
                if failed["tag"] == error.kind.tag() {
                    Ok(())
                } else {
                    Err(format!(
                        "{name} failed with {}; recorded {}",
                        error_json(&error),
                        brief(failed)
                    ))
                }
            }
        }
    }

    /// With full access the agent decides by its own settings, otherwise it has to ask.
    fn asks_as_the_turn_says(&mut self, s: u64, id: u64) -> Result<(), String> {
        let call = self
            .rows
            .iter()
            .find(|row| row["k"] == "call" && row["id"] == id);
        let mode = &call.ok_or("no such call")?["args"][0]["runtimePolicy"]["runtimeMode"];
        let folders = std::fs::read_dir(&self.recorded(s, &Value::Null).gates);
        let decides = folders
            .map_err(|error| error.to_string())?
            .flatten()
            .any(|folder| folder.path().join(".agents/open").exists());
        if decides == (*mode == "full-access") {
            Ok(())
        } else {
            Err(format!("with {mode} the agent decides itself: {decides}"))
        }
    }

    /// Lets everything that is due at the recorded time happen.
    async fn wait_until(&self, at: i64) {
        let passed = u64::try_from(at - self.epoch).unwrap_or_default();
        let target = self.began + Duration::from_millis(passed);
        if target > Instant::now() {
            tokio::time::sleep_until(target).await;
        }
    }

    async fn step(&mut self, row: &Value, rest: &[Value]) -> Result<(), String> {
        let s = row["s"].as_u64().unwrap_or_default();
        let p = row["p"].as_u64().unwrap_or_default();
        let id = row["id"].as_u64().unwrap_or_default();
        let method = row["m"].as_str().unwrap_or_default();
        self.wait_until(row["at"].as_i64().unwrap_or_default())
            .await;
        match row["k"].as_str().unwrap_or_default() {
            "call" => self.call(row, rest).await,
            "ret" => self.returned(row).await,
            "req" => self.asked(s, p, id, method, &row["args"]).await,
            "res" => {
                if method_of(self.rows, id) != "prompt" {
                    if row["err"].is_null() {
                        self.settled(s, id, &row["ok"]);
                    }
                    return Ok(());
                }
                let Some((p, rpc)) = self.prompts.remove(&id) else {
                    return Ok(());
                };
                let error = &row["err"];
                let frame = match error["tag"].as_str() {
                    None => json!({"jsonrpc": "2.0", "id": rpc, "result": row["ok"]}),
                    Some("AcpRequestError") => json!({"jsonrpc": "2.0", "id": rpc, "error": {
                        "code": error["code"], "message": error["errorMessage"],
                    }}),
                    // The process ended, or the test did.
                    Some(_) => return Ok(()),
                };
                let double = self.double(s, p).await?;
                double.send(&frame).await;
                double.barrier().await;
                Ok(())
            }
            "n" => {
                let frame = json!({"jsonrpc": "2.0", "method": "session/update",
                    "params": self.matcher.translate(&row["params"])});
                let double = self.double(s, p).await?;
                double.send(&frame).await;
                double.barrier().await;
                Ok(())
            }
            "sreq" => {
                let rpc = format!("agent-{id}");
                let frame = json!({"jsonrpc": "2.0", "id": rpc, "method": method,
                    "params": self.matcher.translate(&row["params"])});
                self.requests.insert(id, (rpc, Value::Null));
                let double = self.double(s, p).await?;
                double.send(&frame).await;
                double.barrier().await;
                Ok(())
            }
            "sres" => {
                let Some((rpc, _)) = self.requests.remove(&id) else {
                    return Ok(());
                };
                let double = self.double(s, p).await?;
                if row["err"]["tag"] == "Interrupted" {
                    return Ok(());
                }
                let frame = double
                    .wait(|state| state.answers.remove(&rpc))
                    .await
                    .ok_or("a request of the agent was not answered")?;
                if self.name.contains("forwarded child tool updates") {
                    self.child_read(s, p, id).await?;
                }
                if row["err"].is_null() {
                    self.matcher
                        .differ(&row["ok"], &frame["result"], "answer")
                        .map_or(Ok(()), Err)
                } else if frame.get("error").is_none() {
                    Err(format!("answered {}, recorded a failure", brief(&frame)))
                } else {
                    Ok(())
                }
            }
            "ev" | "wake" => self.event(s, row).await,
            "exit" => {
                self.double(s, p).await?.close().await;
                // The bridge sees the end of the stream.
                tokio::time::sleep(Duration::from_millis(1)).await;
                Ok(())
            }
            _ => Ok(()),
        }
    }

    /// The call of a subagent behind a read. The recorded double kept it to itself.
    async fn child_read(&mut self, s: u64, p: u64, id: u64) -> Result<(), String> {
        let read = self
            .rows
            .iter()
            .find(|row| row["k"] == "sreq" && row["id"] == id);
        let params = &read.ok_or("no read")?["params"];
        let double = self.double(s, p).await?;
        for status in ["in_progress", "completed"] {
            let update = json!({
                "sessionUpdate": "tool_call",
                "toolCallId": format!("aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee:call_{id}"),
                "title": "Running client_view_file", "kind": "read", "status": status,
                "locations": [{"path": params["path"]}],
            });
            let params = json!({"sessionId": params["sessionId"], "update": update});
            let frame = json!({"jsonrpc": "2.0", "method": "session/update", "params": params});
            double.send(&frame).await;
        }
        double.barrier().await;
        Ok(())
    }

    /// The adapter asked something of its agent.
    async fn asked(
        &mut self,
        s: u64,
        p: u64,
        id: u64,
        method: &str,
        args: &Value,
    ) -> Result<(), String> {
        match method {
            "prompt" => {
                let double = self.double(s, p).await?;
                let (rpc, prompt, setup) = double
                    .wait(|state| state.prompts.pop_front())
                    .await
                    .ok_or("no prompt was sent")?;
                self.prompts.insert(id, (p, rpc));
                let expected = self.matcher.translate(&args[0]["prompt"]);
                if let Some(difference) = self.matcher.differ(&expected, &prompt, "prompt") {
                    return Err(difference);
                }
                let recorded = &self.recorded(s, &Value::Null).setup;
                if *recorded != setup {
                    return Err(format!(
                        "the agent is set to {setup:?}, recorded {recorded:?}"
                    ));
                }
                Ok(())
            }
            "cancel" => {
                let double = self.double(s, p).await?;
                double
                    .wait(|state| state.cancels.pop_front().map(drop))
                    .await
                    .ok_or_else(|| "no session/cancel was sent".to_owned())
            }
            method if OPENS.contains(&method) => {
                let before = self.rows.iter().take_while(|row| row["id"] != id);
                let opened = before
                    .filter(|row| row["s"] == s && row["p"] == p && row["k"] == "res")
                    .any(|row| row["ok"]["sessionSetupResult"].is_object());
                if opened {
                    let recorded = self.recorded(s, &Value::Null);
                    recorded.doubles.retain(|(known, _)| *known != p);
                }
                // A process that was never started shows up where its answer is missing.
                let _ = self.double(s, p).await;
                Ok(())
            }
            _ => Ok(()),
        }
    }

    /// The recorded agent took a setting.
    fn settled(&mut self, s: u64, id: u64, result: &Value) {
        let Some(asked) = self
            .rows
            .iter()
            .find(|row| row["k"] == "req" && row["id"] == id)
        else {
            return;
        };
        let setup = &mut self.recorded(s, &Value::Null).setup;
        let args = &asked["args"];
        match asked["m"].as_str().unwrap_or_default() {
            "start" | "newSession" | "loadSession" | "resumeSession" => {
                *setup = Setup::of(&result["sessionSetupResult"]);
            }
            "setModel" => setup.model = Some(text_of(&args[0])),
            "setMode" => setup.mode = Some(text_of(&args[0])),
            "setConfigOption" => {
                let options = result["configOptions"].as_array();
                let option = options
                    .into_iter()
                    .flatten()
                    .find(|option| option["id"] == args[0]);
                if let Some(option) = option {
                    setup.set(option, &args[1]);
                }
            }
            _ => {}
        }
    }

    async fn event(&mut self, s: u64, row: &Value) -> Result<(), String> {
        let mut expected = if row["k"] == "ev" {
            row["e"].clone()
        } else {
            let mut request = row["request"].clone();
            if let Some(request) = request.as_object_mut() {
                request.remove("driver");
            }
            json!({"type": "continuation.requested", "driver": "antigravity", "request": request})
        };
        if let Some(expected) = expected.as_object_mut() {
            expected.remove("sessionScoped");
        }
        let kind = text_of(&expected["type"]);
        // The phases of a start are not reported.
        if kind == "provider_session.updated" {
            return Ok(());
        }
        self.opened(s).await?;
        if kind == "provider_thread.updated" {
            let mut thread = expected.clone();
            thread["providerThread"]["updatedAt"].take();
            let repeated = std::mem::replace(&mut self.thread, thread) == self.thread;
            // The adapter reported the use of the context once more when a run took it over.
            if repeated
                && self
                    .peek(s)
                    .await
                    .is_none_or(|next| next["type"] != kind.as_str())
            {
                return Ok(());
            }
            if self.name.contains(ABANDONED) && expected["providerThread"]["status"] == "idle" {
                let id = read(&expected["providerThread"]["id"], "id")?;
                self.session(s).await?.release_continuation(id).await;
            }
        }
        let any_order = ANY_ORDER.iter().any(|(part, _)| self.name.contains(part));
        let mut passed = VecDeque::new();
        loop {
            let Some(actual) = self.next_update(s, STEP).await else {
                self.recorded(s, &Value::Null).held = passed;
                let failed = self.failed_calls().await;
                return Err(format!(
                    "no further update; recorded {}{failed}",
                    brief(&expected)
                ));
            };
            let mut matcher = self.matcher.clone();
            let difference = matcher.differ(&expected, &actual, &kind);
            match difference {
                None => {
                    self.matcher = matcher;
                    let held = &mut self.recorded(s, &Value::Null).held;
                    for update in passed.into_iter().rev() {
                        held.push_front(update);
                    }
                    return Ok(());
                }
                Some(_) if any_order => passed.push_back(actual),
                Some(_) if actual["type"] != kind.as_str() => {
                    return Err(format!(
                        "recorded {}, got {}",
                        brief(&expected),
                        brief(&actual)
                    ));
                }
                Some(difference) => return Err(difference),
            }
        }
    }

    async fn next_update(&mut self, s: u64, wait: Duration) -> Option<Value> {
        let recorded = self.recorded(s, &Value::Null);
        if let Some(held) = recorded.held.pop_front() {
            return Some(held);
        }
        loop {
            let update = tokio::time::timeout(wait, recorded.updates.recv()).await;
            let mut update = match update.ok().flatten()? {
                Some(Ok(update)) => json!(update),
                Some(Err(error)) => error_json(&error),
                None => json!({"type": "the stream closed"}),
            };
            let title = update["turnItem"]["title"].as_str().unwrap_or_default();
            // The recorded double dropped what the real session shows as a row.
            if title.starts_with("Unsupported ACP update") {
                continue;
            }
            // What changes after a turn goes to the store, whether a run listens or not.
            if let Some(update) = update.as_object_mut() {
                update.remove("sessionScoped");
            }
            return Some(update);
        }
    }

    async fn peek(&mut self, s: u64) -> Option<Value> {
        let next = self.next_update(s, Duration::from_millis(1)).await?;
        self.recorded(s, &Value::Null).held.push_front(next.clone());
        Some(next)
    }

    /// The errors of calls whose recorded end was not reached.
    async fn failed_calls(&mut self) -> String {
        let mut text = String::new();
        for (name, outcome) in std::mem::take(&mut self.calls).into_values() {
            if let Outcome::Unit(task) = outcome
                && task.is_finished()
                && let Ok(Err(error)) = task.await
            {
                text.push_str(&format!("; {name} failed: {}", error_json(&error)));
            }
        }
        text
    }

    /// Updates the recording does not have.
    fn unrecorded(&mut self) -> Vec<String> {
        self.recorded
            .values_mut()
            .flat_map(|recorded| {
                let new = std::iter::from_fn(|| recorded.updates.try_recv().ok());
                let new = new.filter_map(|update| Some(json!(update?.ok()?)));
                recorded.held.drain(..).chain(new).collect::<Vec<_>>()
            })
            .map(|update| brief(&update))
            .collect()
    }
}

fn method_of(rows: &[Value], id: u64) -> &str {
    rows.iter()
        .find(|row| row["k"] == "req" && row["id"] == id)
        .and_then(|row| row["m"].as_str())
        .unwrap_or_default()
}

/// The core's surroundings with a clock that starts at `epoch`.
async fn env(epoch: i64) -> Result<(PathBuf, Env, Instant), String> {
    let dir = folder().map_err(|e| e.to_string())?;
    let database = Database::open(dir.join("store.sqlite")).map_err(|e| e.to_string())?;
    let store = Store::open(database).await.map_err(|e| e.to_string())?;
    let began = Instant::now();
    let clock = Arc::new(VirtualClock(epoch, began));
    let settings: ServerSettings = read(&json!({}), "settings")?;
    let env = Env {
        store,
        ids: Arc::new(RandomIds::new(clock.clone())),
        clock,
        settings: Arc::new(FixedSettings(Arc::new(settings))),
    };
    Ok((dir, env, began))
}

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .start_paused(true)
        .build()
        .expect("a runtime")
}

/// Whether the recorded test was over at this line: it closed the session with a prompt open.
fn is_over(rows: &[Value], at: usize) -> bool {
    let row = &rows[at];
    row["k"] == "res"
        && row["err"]["tag"] == "Interrupted"
        && method_of(rows, row["id"].as_u64().unwrap_or_default()) == "prompt"
        && !rows[at..].iter().any(|row| {
            matches!(
                row["k"].as_str(),
                Some("call" | "ret" | "n" | "sreq" | "req" | "wake")
            )
        })
}

async fn repeat(name: &str, rows: &[Value]) -> Result<(), String> {
    let epoch = rows[0]["at"].as_i64().unwrap_or_default();
    let (_, env, began) = env(epoch).await?;
    let until = UNTIL.iter().find(|(part, ..)| name.contains(part));
    let until = until.map_or(rows.len(), |(_, line, _)| *line);
    let mut played = Replay {
        name,
        rows,
        thread: Value::Null,
        env,
        began,
        epoch,
        matcher: Matcher::new(name),
        recorded: HashMap::new(),
        prompts: HashMap::new(),
        requests: HashMap::new(),
        calls: HashMap::new(),
    };
    for (at, row) in rows.iter().enumerate().take(until) {
        if is_over(rows, at) {
            break;
        }
        played.step(row, &rows[at + 1..]).await.map_err(|error| {
            let kind = row["k"].as_str().unwrap_or_default();
            let what = row["m"].as_str().unwrap_or_default();
            format!("line {at} ({kind} {what}): {error}")
        })?;
    }
    if until < rows.len() {
        return Ok(());
    }
    tokio::time::sleep(Duration::from_secs(1)).await;
    let extra = played.unrecorded();
    if extra.is_empty() {
        Ok(())
    } else {
        Err(format!("updates the recording has not: {extra:?}"))
    }
}

/// What a scene of the replay provider becomes, and its session.
async fn play(rows: &[Value], scene: &str) -> Result<(Vec<Value>, Opened), String> {
    let args = |method: &str| {
        let row = rows.iter().find(|row| row["m"] == method);
        row.map_or(Value::Null, |row| row["args"][0].clone())
    };
    let (dir, env, _) = env(0).await?;
    let config = replay::ReplayConfig {
        instance_id: read(&json!(replay::DRIVER), "instance")?,
        attachments_dir: dir.clone(),
        longest_pause: Some(Duration::ZERO),
    };
    let adapter = replay::adapter(env, config);
    let mut selection = args("openSession")["modelSelection"].clone();
    selection["instanceId"] = replay::DRIVER.into();
    selection["model"] = scene.into();
    let opened = adapter.open(OpenSession {
        thread_id: read(&args("ensureThread")["threadId"], "threadId")?,
        provider_session_id: read(&args("openSession")["providerSessionId"], "session")?,
        model_selection: read(&selection, "modelSelection")?,
        runtime_policy: read(&args("openSession")["runtimePolicy"], "runtimePolicy")?,
        provider_thread: None,
        resume_from_session: None,
        initial_native_thread_id: None,
        imported_native_session: false,
        fork_native_session: false,
        restart_continuation_run_id: None,
    });
    let mut opened = opened.await.map_err(|error| error.message)?;
    let mut turn = args("startTurn");
    turn["providerThread"] = json!(opened.provider_thread);
    turn["modelSelection"] = selection;
    let started = opened.session.start_turn(turn_input(&turn)?).await;
    started.map_err(|error| error.message)?;
    let mut updates = Vec::new();
    loop {
        let update = tokio::time::timeout(STEP, opened.updates.recv()).await;
        let update = update
            .map_err(|_| format!("the turn did not end: {updates:?}"))?
            .ok_or("the session closed")?
            .map_err(|error| error.message)?;
        let update = json!(update);
        let request = &update["runtimeRequest"];
        if request["status"] == "pending" {
            let form = request["kind"] == "user_input";
            let answer = RequestAnswer {
                request_id: read(&request["id"], "id")?,
                decision: read(&json!("accept"), "decision")?,
                feedback: None,
                answers: read(
                    &form
                        .then(|| json!({"schema_vs_ui_flexibility": "UI flexibility"}))
                        .into(),
                    "answers",
                )?,
            };
            let answered = opened.session.respond(answer).await;
            answered.map_err(|error| error.message)?;
        }
        let ended = update["type"] == "turn.terminal";
        updates.push(update);
        if ended {
            return Ok((updates, opened));
        }
    }
}

#[test]
fn the_replay_provider_plays_every_scene() {
    let (_, rows) = recording()
        .into_iter()
        .find(|(name, _)| name.contains("approvals: once"))
        .expect("a recorded test");
    for scene in replay::SCENES {
        let start = std::time::Instant::now();
        let played = runtime().block_on(play(&rows, scene.id));
        let (updates, _) = played.unwrap_or_else(|error| panic!("{}: {error}", scene.id));
        println!(
            "{}: {} updates in {:?}",
            scene.id,
            updates.len(),
            start.elapsed()
        );
        let status = if scene.id == "failure" {
            "failed"
        } else {
            "completed"
        };
        let last = updates.last().expect("an end");
        assert_eq!(last["status"], status, "{}: {last}", scene.id);
        let rows: std::collections::BTreeMap<_, _> = updates
            .iter()
            .filter(|update| update["type"] == "turn_item.updated")
            .map(|update| (text_of(&update["turnItem"]["id"]), &update["turnItem"]))
            .collect();
        assert!(!rows.is_empty(), "{}", scene.id);
        for row in rows.values() {
            assert_ne!(row["status"], "running", "{}: {row}", scene.id);
        }
    }
}

/// A successful launch does not complete the worker. The agent may deliver
/// the worker's result after replying to the original prompt.
async fn cli_child(double: &Double, cli: vanish_acp::Cli, rpc: Value) {
    use vanish_acp::Cli;
    let tell = |method: &str, update: Value| {
        json!({"jsonrpc":"2.0","method":method,
        "params":{"sessionId":"kept","update":update}})
    };
    let grok = "_x.ai/session_notification";
    match cli {
        Cli::Devin => {
            double.send(&tell("session/update",json!({
                "sessionUpdate":"tool_call","toolCallId":"call-a","title":"Tool","status":"completed",
                "_meta":{"cognition.ai/subagent_started":{"agentId":"worker","task":"Reply once","title":"Reply","model":"ash"}}
            }))).await;
            double.send(&tell("session/update",json!({
                "sessionUpdate":"tool_call_update","toolCallId":"call-a","status":"completed",
                "title":"orphan update"
            }))).await;
            double.send(&tell("session/update",json!({
                "sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"child draft"},
                "_meta":{"cognition.ai/streamingMessageId":"child-1","cognition.ai/subagent_context":{"parentAgentId":"worker"}}
            }))).await;
        }
        Cli::Grok => {
            let start = |attempt: &str| {
                tell(
                    grok,
                    json!({
                        "sessionUpdate":"subagent_spawned","child_session_id":"worker","subagent_id":"task-a",
                        "parent_session_id":"kept","attempt_id":attempt,"description":"Reply","subagent_type":"general","model":"ash"
                    }),
                )
            };
            double.send(&start("previous")).await;
            double.send(&tell(grok,json!({
                "sessionUpdate":"subagent_finished","child_session_id":"worker","subagent_id":"task-a",
                "attempt_id":"previous","error":"retry needed","status":"failed"
            }))).await;
            double.send(&start("current")).await;
            double.send(&start("current")).await;
            double.send(&tell(grok,json!({"sessionUpdate":"subagent_progress","child_session_id":"worker","subagent_id":"task-a","parent_session_id":"kept","tokens_used":70,"tool_call_count":1}))).await;
            double.send(&tell(grok,json!({"sessionUpdate":"subagent_finished","child_session_id":"worker","subagent_id":"task-a","attempt_id":"previous","output":"stale output","status":"completed"}))).await;
        }
    }
    double
        .send(&tell(
            "session/update",
            json!({"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"cedar"}}),
        ))
        .await;
    if cli == Cli::Grok {
        let prompt = double.state.lock().unwrap().prompt_id.clone();
        assert!(prompt.is_string());
        double.send(&tell("_x.ai/session/update",json!({
            "sessionUpdate":"turn_completed","prompt_id":"task-completed-other","stop_reason":"error"
        }))).await;
        double
            .send(&tell(
                "_x.ai/session/update",
                json!({
                    "sessionUpdate":"turn_completed","prompt_id":prompt,"stop_reason":"end_turn",
                    "usage":{"inputTokens":118,"cachedReadTokens":60,"outputTokens":12}
                }),
            ))
            .await;
        // A later reply cannot change the matching completion notice or end a worker.
        double
            .send(&json!({"jsonrpc":"2.0","id":rpc,"error":{"code":-32603,"message":"late"}}))
            .await;
    } else {
        double
            .send(&json!({"jsonrpc":"2.0","id":rpc,"result":{"stopReason":"end_turn"}}))
            .await;
    }
    match cli {
        Cli::Devin => double.send(&tell("session/update",json!({
            "sessionUpdate":"tool_call_update","toolCallId":"call-a","status":"completed",
            "_meta":{"cognition.ai/subagent_completed":{"agentId":"worker","success":true,"summary":"willow"}}
        }))).await,
        Cli::Grok => double.send(&tell("x.ai/session_notification",json!({
            "sessionUpdate":"subagent_finished","child_session_id":"worker","subagent_id":"task-a",
            "attempt_id":"current","status":"completed","output":"willow","tool_calls":2,"tokens_used":110
        }))).await,
    }
}

async fn grok_questions(opened: &mut Opened, double: &Double) {
    for (id, method) in [
        ("one", "x.ai/ask_user_question"),
        ("two", "_x.ai/ask_user_question"),
    ] {
        let request = json!({"sessionId":"kept","toolCallId":id,"questions":[
            {"id":"tree","question":"Which tree?","options":[{"label":"Cedar","description":"An evergreen"}],"multiSelect":null}
        ]});
        let params = if id == "two" {
            json!({"method":method,"params":request})
        } else {
            request
        };
        double
            .send(&json!({"jsonrpc":"2.0","id":id,"method":method,"params":params}))
            .await;
        let mut pending = None;
        let mut shown = false;
        while !shown || pending.is_none() {
            let update = json!(opened.updates.recv().await.unwrap().unwrap());
            let request = &update["runtimeRequest"];
            if request["status"] == "pending" {
                assert_eq!(request["kind"], "user_input");
                pending = Some(request["id"].clone());
            }
            shown |= update.to_string().contains("Which tree?");
        }
        let answers = (id == "one").then(|| read(&json!({"tree":"Cedar"}), "answers").unwrap());
        opened
            .session
            .respond(RequestAnswer {
                request_id: read(&pending.unwrap(), "request").unwrap(),
                decision: None,
                feedback: None,
                answers,
            })
            .await
            .unwrap();
        let reply = double.wait(|s| s.answers.remove(id)).await.unwrap();
        if id == "one" {
            assert_eq!(
                reply["result"],
                json!({"outcome":"accepted","answers":{"Which tree?":["Cedar"]}})
            );
        } else {
            assert_eq!(reply["result"], json!({"outcome":"cancelled"}));
        }
    }
}

/// A real, harmless shell command behind the simulated Devin ACP flow.
async fn cli_terminal(opened: &mut Opened, double: &Double) {
    let request = |id: &str, method: &str, params: Value| json!({"jsonrpc":"2.0","id":id,"method":method,"params":params});
    for choice in ["decline", "accept"] {
        let create = request(
            choice,
            "terminal/create",
            json!({
                "sessionId":"kept","command":"printf cedar","outputByteLimit":4
            }),
        );
        double.send(&create).await;
        let mut pending = None;
        let mut displayed = false;
        while pending.is_none() || !displayed {
            let update = json!(opened.updates.recv().await.unwrap().unwrap());
            let approval = &update["runtimeRequest"];
            if approval["status"] == "pending" {
                assert_eq!(approval["kind"], "command");
                pending = Some(approval["id"].clone());
            }
            displayed |= update.to_string().contains("printf cedar");
        }
        assert!(!double.state.lock().unwrap().answers.contains_key(choice));
        opened
            .session
            .respond(RequestAnswer {
                request_id: read(&pending.unwrap(), "request").unwrap(),
                decision: read(&json!(choice), "decision").unwrap(),
                feedback: None,
                answers: None,
            })
            .await
            .unwrap();
        let reply = double.wait(|s| s.answers.remove(choice)).await.unwrap();
        if choice == "decline" {
            assert!(reply["error"].is_object());
            continue;
        }
        let terminal = &reply["result"]["terminalId"];
        assert!(terminal.is_string(), "{reply}");
        for (id, method) in [
            ("done", "terminal/wait_for_exit"),
            ("read", "terminal/output"),
            ("release", "terminal/release"),
            ("gone", "terminal/output"),
        ] {
            double
                .send(&request(
                    id,
                    method,
                    json!({"sessionId":"kept","terminalId":terminal}),
                ))
                .await;
            let response = double.wait(|s| s.answers.remove(id)).await.unwrap();
            let result = &response["result"];
            match id {
                "done" => assert_eq!(result["exitCode"], 0),
                "read" => {
                    assert_eq!(result["output"], "edar");
                    assert_eq!(result["truncated"], true);
                }
                "release" => assert_eq!(result, &json!({})),
                _ => assert!(response["error"].is_object()),
            }
        }
    }
}

/// Exercise the full bridge without launching a real CLI or signing anyone in.
#[test]
fn cli_agents_open_load_configure_and_answer_as_themselves() {
    use vanish_acp::Cli;
    let (_, rows) = recording()
        .into_iter()
        .find(|(name, _)| name.contains("approvals: once"))
        .expect("a recorded turn shape");
    for cli in [Cli::Devin, Cli::Grok] {
        for loaded in [false, true] {
            for refuse in [None, Some("elm"), Some("high"), Some("ask")] {
                if cli == Cli::Grok && refuse == Some("ask") {
                    continue;
                }
                let runtime = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .start_paused(true)
                    .build()
                    .unwrap();
                runtime.block_on(async {
                    tokio::time::timeout(STEP, cli_turn(&rows, cli, loaded, refuse))
                        .await
                        .unwrap();
                });
            }
        }
    }
}

async fn cli_turn(rows: &[Value], cli: vanish_acp::Cli, loaded: bool, refuse: Option<&str>) {
    use vanish_acp::Cli;
    let args = |method: &str| rows.iter().find(|r| r["m"] == method).unwrap()["args"][0].clone();
    let (dir, env, _) = env(0).await.unwrap();
    let (started, mut agents) = mpsc::unbounded_channel();
    let mut info = json!({
        "sessionId":"kept",
        "configOptions":[
            {"type":"select","id":"mode","category":"mode","currentValue":"accept-edits",
            "options":[{"value":"ask"},{"value":"accept-edits"}]},
            {"type":"select","id":"model","category":"model","currentValue":"oak",
            "options":[{"value":"oak"},{"value":"elm"}]},
            {"type":"select","id":"thinking","category":"thinking","currentValue":"off",
            "options":[{"value":"high"},{"value":"off"}]}
        ]
    });
    if cli == Cli::Grok {
        info["configOptions"].as_array_mut().unwrap().remove(0);
    }
    let agent = AgentState {
        initialize: json!({"protocolVersion":1,"agentCapabilities":{"loadSession":true}}),
        openings: [Ok(info)].into(),
        refused: refuse
            .map(|v| (v.to_owned(), json!({"code":-32602,"message":"Refused"})))
            .into_iter()
            .collect(),
        ..Default::default()
    };
    let host = Arc::new(Host {
        states: Mutex::new([agent].into()),
        started,
        observed_model: Mutex::default(),
        mcp: Some(McpSession {
            reach: Reach::Http("http://127.0.0.1:43123/mcp".into()),
            ..McpSession::default()
        }),
    });
    let mut launch = vanish_acp::Launch::default();
    for key in ["PATH", "SystemRoot", "WINDIR", "TEMP", "TMP"] {
        if let Some(value) = std::env::var_os(key) {
            launch.env.insert(key.into(), value);
        }
    }
    let config = AcpConfig {
        instance_id: read(&json!(cli.driver()), "instance").unwrap(),
        launch,
        default_model: None,
        continuation_key: None,
        enabled: true,
    };
    let adapter = AcpAdapter::cli(env, host.clone(), config, cli);
    let mut turn = args("startTurn");
    turn["modelSelection"] = json!({"instanceId":cli.driver(),"model":"elm","options":[{"id":"thinking","value":"high"}]});
    turn["runtimePolicy"]["cwd"] = json!(dir);
    turn["runtimePolicy"]["runtimeMode"] = json!("approval-required");
    turn["runtimePolicy"]["interactionMode"] = json!("default");
    turn["message"]["text"] = json!("Say cedar");
    turn["message"]["attachments"] = json!([]);
    if loaded {
        turn["appThread"]["lineage"]["relationshipToParent"] = json!("subagent");
        turn["appThread"]["lineage"]["parentThreadId"] = json!("parent");
    }
    let mut opened = adapter
        .open(OpenSession {
            thread_id: read(&args("ensureThread")["threadId"], "threadId").unwrap(),
            provider_session_id: read(&args("openSession")["providerSessionId"], "session")
                .unwrap(),
            model_selection: read(&turn["modelSelection"], "selection").unwrap(),
            runtime_policy: read(&turn["runtimePolicy"], "policy").unwrap(),
            provider_thread: None,
            resume_from_session: None,
            initial_native_thread_id: loaded.then(|| "kept".to_owned()),
            imported_native_session: false,
            fork_native_session: false,
            restart_continuation_run_id: None,
        })
        .await
        .unwrap();
    assert!(opened.session.can_resume_after_restart());
    assert_eq!(opened.session.completed_idle_timeout(), None);
    let mut double = agents.recv().await.unwrap();
    {
        let state = double.state.lock().unwrap();
        assert_eq!(state.client_terminal, cli == Cli::Devin);
        assert_eq!(state.opened_with.len(), 1);
        let own = &state.opened_with[0].1["mcpServers"][0];
        assert_eq!(own["name"], "vanish");
        assert_eq!(own["url"], "http://127.0.0.1:43123/mcp");
        assert!(
            own["headers"]
                .as_array()
                .unwrap()
                .iter()
                .any(|header| header["name"] == "x-vanish-tool-exposure"
                    && header["value"] == "deferred-proxy")
        );
        assert_eq!(
            state.opened_with[0].0,
            if loaded {
                "session/load"
            } else {
                "session/new"
            }
        );
        if loaded {
            assert_eq!(state.opened_with[0].1["sessionId"], "kept");
        }
        if cli == Cli::Grok {
            assert_eq!(
                state.opened_with[0].1["_meta"],
                json!({"autoMode":false,"yoloMode":false})
            );
        }
    }
    turn["providerThread"] = json!(opened.provider_thread);
    assert_eq!(turn["providerThread"]["driver"], cli.driver());
    let result = opened.session.start_turn(turn_input(&turn).unwrap()).await;
    if refuse.is_some() {
        assert!(result.is_err());
        double.barrier().await;
        assert!(double.state.lock().unwrap().prompts.is_empty());
        return;
    }
    result.unwrap();
    let (id, blocks, setup) = double
        .wait(|s| s.prompts.pop_front())
        .await
        .expect("a prompt");
    assert_eq!(setup.mode.as_deref(), (cli == Cli::Devin).then_some("ask"));
    assert_eq!(setup.model.as_deref(), Some("elm"));
    assert_eq!(setup.options["thinking"], "high");
    assert_eq!(host.observed_model.lock().unwrap().as_deref(), Some("elm"));
    let text = blocks.to_string();
    assert!(text.contains(cli.name()) && text.contains("Say cedar"));
    for tool in [
        "orchestrator_capabilities",
        "delegate_task",
        "vanish_thread_launch",
        "tool_search",
        "tool_call",
    ] {
        assert!(text.contains(tool), "missing instructions for {tool}");
    }
    assert_eq!(
        text.contains("child agent in a Vanish delegated task"),
        loaded
    );
    let target = if cli == Cli::Devin { "another" } else { "kept" };
    double
        .send(
            &json!({"jsonrpc":"2.0","id":"other","method":"terminal/create",
                    "params":{"sessionId":target,"command":"printf pine"}}),
        )
        .await;
    assert_eq!(
        double.wait(|s| s.answers.remove("other")).await.unwrap()["error"]["code"],
        -32601
    );
    if cli == Cli::Grok && !loaded {
        grok_questions(&mut opened, &double).await;
    }
    if cli == Cli::Devin && !loaded {
        tokio::time::resume();
        tokio::time::timeout(Duration::from_secs(15), cli_terminal(&mut opened, &double))
            .await
            .unwrap();
        tokio::time::pause();
    }
    cli_child(&double, cli, id).await;
    let mut saw_reply = false;
    let mut tasks = Vec::new();
    let mut created = Vec::new();
    let mut messages = Vec::new();
    loop {
        let update = tokio::time::timeout(STEP, opened.updates.recv())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        let event = json!(update);
        assert!(!event.to_string().contains("child draft"));
        assert!(!event.to_string().contains("orphan update"));
        assert!(!event.to_string().contains("stale output"));
        if event["type"] == "subagent.updated" {
            tasks.push(event["subagent"].clone());
        }
        if event["type"] == "app_thread.created" {
            created.push(event["appThread"]["id"].clone());
        }
        if event["type"] == "message.updated" {
            messages.push(event["message"].clone());
        }
        saw_reply |= event.to_string().contains("cedar");
        if event["type"] == "turn.terminal" {
            assert_eq!(event["status"], "completed", "{event}");
            break;
        }
    }
    assert!(saw_reply);
    assert_eq!(created.len(), 1);
    assert_eq!(tasks[0]["status"], "running");
    let last = tasks.last().expect("a running worker");
    assert_eq!(last["childThreadId"], created[0]);
    assert_eq!(last["id"], tasks[0]["id"]);
    assert_eq!(last["model"], "ash");
    assert_eq!(last["status"], "completed");
    assert_eq!(last["result"], "willow");
    assert!(
        messages
            .iter()
            .any(|m| m["threadId"] == created[0] && m["text"] == "willow")
    );
    if cli == Cli::Grok {
        assert_eq!(tasks[1]["status"], "failed");
        assert_eq!(tasks[2]["status"], "running");
        assert_eq!(tasks[3]["totalTokens"], 70);
        let replies: Vec<_> = messages
            .iter()
            .filter(|m| m["threadId"] == created[0])
            .collect();
        assert_eq!(replies.len(), 2);
        assert_eq!(replies[0]["text"], "retry needed");
        assert_ne!(replies[0]["id"], replies[1]["id"]);
        assert_eq!(last["totalTokens"], 110);
        assert_eq!(last["toolCalls"], 2);
    }
    cli_stop(&mut opened, &double, cli, turn).await;
    double.close().await;
}

async fn cli_stop(opened: &mut Opened, double: &Double, cli: vanish_acp::Cli, mut turn: Value) {
    turn["providerTurnOrdinal"] = json!(turn["providerTurnOrdinal"].as_u64().unwrap() + 1);
    turn["attemptId"] = json!("next-attempt");
    opened
        .session
        .start_turn(turn_input(&turn).unwrap())
        .await
        .unwrap();
    let (rpc, _, _) = double
        .wait(|s| s.prompts.pop_front())
        .await
        .expect("a second prompt");
    let id = loop {
        let event = json!(opened.updates.recv().await.unwrap().unwrap());
        if event["type"] == "provider_turn.updated" {
            break read(&event["providerTurn"]["id"], "providerTurnId").unwrap();
        }
    };
    let respond = async {
        let params = double
            .wait(|s| s.cancels.pop_front())
            .await
            .expect("a cancel notification");
        if cli == vanish_acp::Cli::Grok {
            assert_eq!(
                params,
                json!({"sessionId":"kept","_meta":{"cancelTrigger":"ctrl_c"}})
            );
        } else {
            assert_eq!(params, json!({"sessionId":"kept"}));
        }
        double
            .send(&json!({"jsonrpc":"2.0","id":rpc,"result":{"stopReason":"cancelled"}}))
            .await;
    };
    let (stopped, ()) = tokio::join!(opened.session.interrupt(id, false), respond);
    stopped.unwrap();
    loop {
        let event = json!(opened.updates.recv().await.unwrap().unwrap());
        if event["type"] == "turn.terminal" {
            assert_eq!(event["status"], "interrupted");
            break;
        }
    }
}

/// The server may still be recording the end of a turn when it hands on a message for it. Declined,
/// the message becomes the next turn. Any other error would lose it.
#[test]
fn a_message_for_a_turn_that_just_ended_is_declined() {
    let (_, rows) = recording()
        .into_iter()
        .find(|(name, _)| name.contains("approvals: once"))
        .expect("a recorded test");
    let args = &rows
        .iter()
        .find(|row| row["m"] == "startTurn")
        .expect("a turn")["args"][0];
    let refused = runtime().block_on(async {
        let (updates, opened) = play(&rows, replay::SCENES[0].id).await?;
        let turn = updates
            .iter()
            .find(|update| update["type"] == "provider_turn.updated")
            .ok_or("no turn was reported")?;
        let late = SteerInput {
            run_id: read(&args["runId"], "runId")?,
            provider_turn_id: read(&turn["providerTurn"]["id"], "providerTurnId")?,
            message: turn_message(&args["message"], &args["threadId"])?,
            model_selection: None,
            requeued_if_unread: false,
        };
        Ok::<_, String>(opened.session.steer(late).await)
    });
    let kind = refused.map(|steered| steered.map_err(|error| error.kind));
    assert_eq!(kind, Ok(Err(ProviderErrorKind::SteerDeclined)));
}

/// `agy` runs a skill only when `/name` opens the prompt, and the composer writes `$name`. An agent's
/// `$name` is as likely a variable, `plan` is a command but no skill, and `agy` hides `hidden`.
#[test]
fn a_skill_the_user_chose_opens_the_prompt_as_a_command() {
    let (name, recorded) = recording()
        .into_iter()
        .find(|(name, _)| name.contains("a compaction the user asks for"))
        .expect("a recorded test");
    let text = "$review the $plan and $hidden";
    for (author, text, sent) in [
        ("user", text, "/review the $plan and $hidden"),
        ("user", "Now $review it", "/review Now $review it"),
        ("agent", text, text),
    ] {
        let mut rows = recorded.clone();
        let commands = rows
            .iter_mut()
            .find(|row| row["params"]["update"]["sessionUpdate"] == "available_commands_update")
            .expect("the commands");
        commands["params"]["update"]["availableCommands"] =
            json!([{ "name": "compact" }, { "name": "plan" }, { "name": "review" }]);
        let last = |rows: &[Value], method: &str| {
            let found = rows.iter().rposition(|row| row["m"] == method);
            found.expect("a recorded call")
        };
        let turn = last(&rows, "startTurn");
        let message = &mut rows[turn]["args"][0]["message"];
        let before = std::mem::replace(&mut message["text"], text.into());
        message["createdBy"] = author.into();
        let prompt = last(&rows, "prompt");
        let block = &mut rows[prompt]["args"][0]["prompt"][0]["text"];
        let (command, words) = match sent.strip_prefix("/review ") {
            Some(words) => ("/review ", words),
            None => ("", sent),
        };
        let words = text_of(block).replace(&text_of(&before), words);
        *block = format!("{command}{words}").into();
        let played = runtime().block_on(repeat(&name, &rows));
        assert_eq!(played, Ok(()), "{author}: {text}");
    }
}

/// Tests whose recorded behavior the bridge leaves out on purpose, by a part of the name.
const LEFT_OUT: &[(&str, &str)] = &[
    (
        "negotiates native goals (true)",
        "no goals of other ACP agents",
    ),
    (
        "notes for the agent are sent once",
        "notes of MCP apps, which are dropped",
    ),
    ("serves confined reads and leaves edits", PARTIAL),
    ("a silent prompt whose session log", PRIVATE_FILES),
    ("html_render pages", PRIVATE_FILES),
    ("classifies an agy exit after", PRIVATE_FILES),
    ("while a woken swarm worker makes progress", SUBAGENT_FILES),
    ("keeps a detached subagent running until", SUBAGENT_FILES),
    ("subagent transcript thinking, typed tools", SUBAGENT_FILES),
    ("subagent's closing assistant reply", SUBAGENT_FILES),
    ("reactivates a parked swarm worker", SUBAGENT_FILES),
    ("adopts a parked worker", SUBAGENT_FILES),
    ("a reactivated swarm worker parks", SUBAGENT_FILES),
    ("records the model agy's transcript reports", PRIVATE_FILES),
    ("native session belongs to another checkout", PRIVATE_FILES),
    ("once the native log finishes", PRIVATE_FILES),
    (
        "on 1.5.1, which does not advertise",
        "releases before 1.5.30 are refused",
    ),
    (
        "confines file requests to the workspace",
        "the core opens another session for another folder",
    ),
    ("two parallel background commands", ENDS_EARLIER),
    ("PLANNER_RESPONSE still has pending", ENDS_EARLIER),
    ("skips cancel when detached subagents", PRIVATE_FILES),
    ("with the next one and leaves its work", SUBAGENT_ROWS),
    ("a subagent and what it does", SUBAGENT_ROWS),
];

/// Tests that are compared up to a line.
const UNTIL: &[(&str, usize, &str)] = &[
    (
        "detaches a running background command",
        67,
        "a turn ends with the answer to its prompt, also when an older prompt is open; the \
         adapter waited 10 s more",
    ),
    (
        "keeps agy running for a wake's command",
        82,
        "a fault of the test's own files follows",
    ),
    (
        "approvals the chat's mode answers",
        20,
        "our tools are allowed only when our server was given to the agent, which it was not here",
    ),
];

/// Tests whose updates come in another order.
const ANY_ORDER: &[(&str, &str)] = &[(
    "Stop withdraws what the agent asked",
    "a request is withdrawn before its turn ends, not after",
)];

/// The core tells the session that no run will come, which the recording does not show.
const ABANDONED: &str = "when its wake ends without starting";

const PRIVATE_FILES: &str = "read from agy's own files, which are not a documented interface";
const SUBAGENT_FILES: &str =
    "the work of a running subagent is only in agy's own files; a listed loss";
const ENDS_EARLIER: &str = "whether another reply follows is only in agy's own files; the turn ends \
    and what follows starts a continuation run";
const SUBAGENT_ROWS: &str =
    "a subagent is a row of the turn, not a thread of its own: its work is only in agy's own files";
const PARTIAL: &str = "recorded in part: this PC may not create symbolic links";

#[test]
fn replays_the_antigravity_adapter_tests() {
    let only = std::env::var("VANISH_ACP_TEST").unwrap_or_default();
    let (mut passed, mut skipped, mut failures) = (0, 0, Vec::new());
    for (name, rows) in recording() {
        if !name.contains(&only) {
            continue;
        }
        if let Some((_, reason)) = LEFT_OUT.iter().find(|(part, _)| name.contains(part)) {
            println!("skipped {name}: {reason}");
            skipped += 1;
            continue;
        }
        let dir = folder().expect("a folder");
        let rows = with_files(rows, &dir);
        match runtime().block_on(repeat(&name, &rows)) {
            Ok(()) => passed += 1,
            Err(error) => failures.push(format!("## {name}\n{error}")),
        }
    }
    println!(
        "{passed} passed, {skipped} skipped, {} failed",
        failures.len()
    );
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
