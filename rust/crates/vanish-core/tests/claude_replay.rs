//! Plays every recorded Claude transcript through the bridge (worker and fake SDK of
//! `vanish-claude`) and compares the records with what the original's adapter made of the same
//! transcript (`vanish-claude/tests/fixtures/adapter`).

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Map, Value, json};
use tokio::sync::mpsc;
use vanish_contracts::{
    DateTimeUtc, OrchestrationV2Actor, OrchestrationV2ProviderThread, OrchestrationV2ProviderTurn,
    OrchestrationV2Subagent, ProviderInstanceId, ServerSettings, ThreadId,
};
use vanish_core::Env;
use vanish_core::ids::RandomIds;
use vanish_core::model::{
    BoxFuture, ForkInput, ProviderAdapter, ProviderError, ProviderErrorKind, ProviderResult,
    ProviderSession, RequestAnswer, RollbackTarget, SteerInput, TerminalStatus, TurnInput,
    TurnMessage, Update,
};
use vanish_core::sessions::claude::{ClaudeAdapter, ClaudeApp, ClaudeConfig, Skill};
use vanish_core::sessions::mcp::{McpSession, McpSessions, McpStartupFailure};
use vanish_core::testing::{FixedClock, FixedSettings, empty_store, folder};

/// Item types the orchestrator produces, not the provider.
const ORCHESTRATION: [&str; 5] = [
    "user_message",
    "checkpoint",
    "run_interrupt_request",
    "run_interrupt_result",
    "notification",
];

/// Needs the adapter's restart harness, so it was not recorded.
const UNRECORDED: &str = "claude_subagent_resume_after_restart";

#[derive(Default)]
struct App {
    /// The ids the recording's prompts were sent with.
    uuids: Mutex<VecDeque<String>>,
}

impl McpSessions for App {
    fn mcp_session<'a>(&'a self, _: &'a ThreadId) -> BoxFuture<'a, Option<McpSession>> {
        Box::pin(async { None })
    }

    fn report_mcp_startup(
        &self,
        _: &ThreadId,
        _: &ProviderInstanceId,
        _: &str,
        _: Option<McpStartupFailure>,
    ) {
    }

    fn has_pending_wake<'a>(&'a self, _: &'a ThreadId) -> BoxFuture<'a, bool> {
        Box::pin(async { false })
    }
}

impl ClaudeApp for App {
    fn message_uuid(&self) -> Option<String> {
        self.uuids.lock().unwrap().pop_front()
    }

    fn skills<'a>(&'a self, _: Option<&'a str>) -> BoxFuture<'a, HashMap<String, Skill>> {
        let skill = Skill {
            path: "/skills/full-send".to_owned(),
            user_invocation_only: false,
        };
        Box::pin(async { HashMap::from([("full-send".to_owned(), skill)]) })
    }
}

/// What the fake SDK found different from the recording: it says so in a message of a type
/// nobody knows, which the bridge logs.
#[derive(Clone, Default)]
struct Mismatches(Arc<Mutex<Vec<String>>>, Arc<AtomicUsize>);

struct Text(String);

impl tracing::field::Visit for Text {
    fn record_debug(&mut self, _: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        self.0.push_str(&format!("{value:?}"));
    }
}

impl tracing::Subscriber for Mismatches {
    fn enabled(&self, _: &tracing::Metadata<'_>) -> bool {
        true
    }
    fn new_span(&self, _: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        tracing::span::Id::from_u64(1)
    }
    fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}
    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}
    fn event(&self, event: &tracing::Event<'_>) {
        let mut text = Text(String::new());
        event.record(&mut text);
        let warns = *event.metadata().level() <= tracing::Level::WARN;
        // The fake also says how far it has played.
        if text.0.contains("type replay_") {
            self.1.fetch_add(1, Ordering::Relaxed);
        }
        // Prompts carry ids of our own.
        if (warns || text.0.contains("mismatch")) && !text.0.contains("mismatch: prompt") {
            self.0.lock().unwrap().push(text.0);
        }
    }
    fn enter(&self, _: &tracing::span::Id) {}
    fn exit(&self, _: &tracing::span::Id) {}
}

fn crate_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn claude_dir() -> PathBuf {
    crate_dir().join("../vanish-claude")
}

/// The recorded transcripts, unchanged.
fn transcripts() -> PathBuf {
    claude_dir().join("tests/fixtures/transcripts")
}

fn worker() -> vanish_claude::Claude {
    let hooks = claude_dir()
        .join("tests/fake/hooks.mjs")
        .display()
        .to_string()
        .replace('\\', "/");
    let slash = if hooks.starts_with('/') { "" } else { "/" };
    vanish_claude::Claude::new(vanish_claude::WorkerConfig {
        runtime: "node".into(),
        runtime_args: vec!["--import".into(), format!("file://{slash}{hooks}").into()],
        script: claude_dir().join("worker/worker.mjs"),
        idle_timeout: Duration::from_secs(60),
    })
}

/// The bridge's settings, for an account nobody has.
fn config(claude: &vanish_claude::Claude) -> ClaudeConfig {
    let mut variables: BTreeMap<String, String> = std::env::vars().collect();
    // No test may look into the real account of whoever runs it.
    variables.insert("CLAUDE_CONFIG_DIR".into(), "/vanish-test-no-account".into());
    ClaudeConfig {
        instance_id: ProviderInstanceId::new("claudeAgent").unwrap(),
        claude: claude.clone(),
        account: vanish_claude::Account {
            base_env: Some(variables),
            ..vanish_claude::Account::default()
        },
        executable: "claude".into(),
        settings: Map::new(),
        attachments_dir: crate_dir(),
        additional_directories: Vec::new(),
        permission_mode: None,
        extra_args: Vec::new(),
        plugins: Vec::new(),
        append_system_prompt: None,
        subagent_prompt_cache_ttl: None,
        auto_compact_window: None,
        resume_compaction: false,
    }
}

fn adapter(
    env: &Env,
    claude: &vanish_claude::Claude,
    name: &str,
    segment: usize,
    uuids: VecDeque<String>,
) -> ClaudeAdapter {
    let transcript = transcripts().join(name).join("claude_transcript.ndjson");
    let mut config = config(claude);
    let variables = config.account.base_env.get_or_insert_default();
    if name.ends_with("unavailable") {
        variables.insert("CLAUDE_CONFIG_DIR".into(), "/vanish-test-auto-off".into());
    }
    variables.insert("VANISH_REPLAY".into(), transcript.display().to_string());
    variables.insert("VANISH_SEGMENT".into(), segment.to_string());
    let app = App {
        uuids: Mutex::new(uuids),
    };
    ClaudeAdapter::new(env.clone(), config, Arc::new(app)).unwrap()
}

async fn env(dir: &std::path::Path) -> Env {
    let clock = Arc::new(FixedClock(DateTimeUtc::parse(AT).unwrap()));
    Env {
        store: empty_store(dir, "replay").await.unwrap(),
        ids: Arc::new(RandomIds::new(clock.clone())),
        clock,
        // The recordings were made without prompt suggestions, which restart the process before a
        // message that gets none.
        settings: Arc::new(FixedSettings(Arc::new(
            serde_json::from_value::<ServerSettings>(json!({ "promptSuggestionsEnabled": false }))
                .unwrap(),
        ))),
    }
}

/// The policy each scenario runs under. Three were recorded with a policy of approval that asked, as
/// supervised chats do.
fn policy(name: &str, cwd: &str) -> Value {
    let mode = match name {
        "tool_call_denied_write"
        | "tool_call_read_only_on_request"
        | "tool_call_restricted_granular" => "approval-required",
        _ if name.starts_with("claude_auto_mode") => "auto",
        _ => "full-access",
    };
    json!({ "runtimeMode": mode, "interactionMode": "default", "cwd": cwd })
}

const AT: &str = "2026-01-01T00:00:00.000Z";
const THREAD: &str = "thread-fixture";

fn selection(model: &str) -> Value {
    json!({ "instanceId": "claudeAgent", "model": model })
}

struct Run {
    session: Arc<dyn ProviderSession>,
    updates: mpsc::Receiver<ProviderResult<Update>>,
}

/// What the whole scenario produced.
#[derive(Default)]
struct Seen {
    /// Latest state of each turn item, by id.
    items: Vec<(String, Value)>,
    runs: Vec<&'static str>,
    turns: Vec<OrchestrationV2ProviderTurn>,
    provider_thread: Option<OrchestrationV2ProviderThread>,
    pending_requests: VecDeque<(Value, String)>,
    /// A turn runs.
    active: bool,
    continuations: usize,
    run_ordinal: u64,
    problems: Vec<String>,
    /// Marks the fake has sent, and how many the step just taken ends with.
    marks: Arc<AtomicUsize>,
    due: usize,
}

impl Seen {
    fn apply(&mut self, update: Update) {
        match update {
            Update::TurnItemUpdated { turn_item, .. } => {
                let item = serde_json::to_value(&turn_item).unwrap();
                let id = item["id"].as_str().unwrap().to_owned();
                match self.items.iter_mut().find(|(k, _)| *k == id) {
                    Some((_, existing)) => *existing = item,
                    None => self.items.push((id, item)),
                }
            }
            Update::ProviderThreadUpdated {
                provider_thread, ..
            } => self.provider_thread = Some(*provider_thread),
            Update::ProviderTurnUpdated { provider_turn, .. } => {
                self.turns.retain(|t| t.id != provider_turn.id);
                self.turns.push(*provider_turn);
            }
            Update::RuntimeRequestUpdated {
                runtime_request, ..
            } => {
                let request = serde_json::to_value(&runtime_request).unwrap();
                if request["status"] == "pending" {
                    let id = request["id"].as_str().unwrap().to_owned();
                    self.pending_requests.push_back((request, id));
                }
            }
            Update::ContinuationRequested { .. } => self.continuations += 1,
            Update::TurnTerminal(terminal) => {
                self.active = false;
                self.runs.push(match terminal.status {
                    TerminalStatus::Completed => "completed",
                    TerminalStatus::Interrupted => "interrupted",
                    TerminalStatus::Cancelled => "cancelled",
                    TerminalStatus::Failed => "failed",
                });
            }
            _ => {}
        }
    }
}

fn turn_input(
    seen: &mut Seen,
    model: &str,
    policy: &Value,
    text: &str,
    continuation: bool,
) -> TurnInput {
    seen.run_ordinal += 1;
    let n = seen.run_ordinal;
    let selection = selection(model);
    let app_thread = json!({
        "createdBy": "user", "creationSource": "web", "id": THREAD, "projectId": "project-1",
        "title": "Fixture", "providerInstanceId": "claudeAgent", "modelSelection": selection,
        "runtimeMode": policy["runtimeMode"], "interactionMode": "default", "branch": null,
        "worktreePath": null, "activeProviderThreadId": null,
        "lineage": { "parentThreadId": null, "relationshipToParent": null, "rootThreadId": THREAD },
        "forkedFrom": null, "createdAt": AT, "updatedAt": AT, "archivedAt": null,
        "deletedAt": null,
    });
    let provider_thread = seen.provider_thread.clone().unwrap();
    let native_thread_has_turns = !seen.turns.is_empty();
    seen.active = true;
    TurnInput {
        primary_repository: None,
        app_thread: serde_json::from_value(app_thread).unwrap(),
        run_id: serde_json::from_value(json!(format!("run-{n}"))).unwrap(),
        run_ordinal: n,
        attempt_id: serde_json::from_value(json!(format!("attempt-{n}"))).unwrap(),
        root_node_id: serde_json::from_value(json!(format!("root-{n}"))).unwrap(),
        provider_thread: Box::new(provider_thread),
        provider_turn_ordinal: n,
        native_thread_has_turns,
        restart_continuation_of_run_id: None,
        resume: false,
        message: message(n, text, continuation),
        inline_context_length: 0,
        model_selection: serde_json::from_value(selection).unwrap(),
        runtime_policy: serde_json::from_value(policy.clone()).unwrap(),
    }
}

fn message(n: u64, text: &str, continuation: bool) -> TurnMessage {
    let (by, source) = if continuation {
        ("agent", "provider")
    } else {
        ("user", "web")
    };
    let origin = json!({
        "createdBy": by, "creationSource": source, "id": format!("message-{n}"),
        "threadId": THREAD, "runId": format!("run-{n}"), "nodeId": null, "role": "user",
        "text": text, "attachments": [], "streaming": false, "createdAt": AT, "updatedAt": AT,
    });
    TurnMessage {
        message_id: serde_json::from_value(json!(format!("message-{n}"))).unwrap(),
        text: text.to_owned(),
        attachments: Vec::new(),
        carried_steer_message_ids: Vec::new(),
        origin: serde_json::from_value(origin).unwrap(),
    }
}

/// Takes updates until the turn ended and nothing more comes, or nothing comes for `quiet`
/// while the script wants something from us.
async fn drain(run: &mut Run, seen: &mut Seen, answers: &mut VecDeque<Value>, waits: bool) {
    let mut last = Instant::now();
    loop {
        let next = tokio::time::timeout(Duration::from_millis(50), run.updates.recv()).await;
        let Ok(update) = next else {
            let quiet = if seen.active && !waits {
                Duration::from_secs(60)
            } else if seen.marks.load(Ordering::Relaxed) >= seen.due {
                // Everything was played; this is for what is still on its way here.
                Duration::from_millis(500)
            } else {
                Duration::from_secs(3)
            };
            if last.elapsed() < quiet {
                continue;
            }
            if seen.active && !waits {
                seen.problems.push("the turn did not end".to_owned());
                seen.active = false;
            }
            return;
        };
        last = Instant::now();
        let Some(update) = update else {
            seen.problems.push("the updates ended".to_owned());
            return;
        };
        match update {
            Ok(update) => {
                if std::env::var_os("VANISH_TRACE").is_some() {
                    let text = serde_json::to_string(&update).unwrap();
                    eprintln!("{}", text.chars().take(300).collect::<String>());
                }
                seen.apply(update);
            }
            Err(error) => seen.problems.push(error.message),
        }
        while let Some((_, id)) = seen.pending_requests.pop_front() {
            let Some(recorded) = answers.pop_front() else {
                seen.problems.push("a request nobody recorded".to_owned());
                continue;
            };
            let decision = match (
                recorded["behavior"].as_str(),
                recorded["decisionClassification"].as_str(),
            ) {
                (Some("allow"), Some("user_permanent")) => "acceptForSession",
                (Some("allow"), _) => "accept",
                _ if recorded["interrupt"] == true => "cancel",
                _ => "decline",
            };
            let answer = RequestAnswer {
                request_id: serde_json::from_value(json!(id)).unwrap(),
                decision: Some(serde_json::from_value(json!(decision)).unwrap()),
                feedback: None,
                answers: None,
            };
            if let Err(error) = run.session.respond(answer).await {
                seen.problems.push(error.message);
            }
        }
    }
}

/// Runs what the program started on its own.
async fn continuations(
    run: &mut Run,
    seen: &mut Seen,
    answers: &mut VecDeque<Value>,
    model: &str,
    policy: &Value,
) {
    while seen.continuations > 0 {
        seen.continuations = 0;
        let input = turn_input(seen, model, policy, "", true);
        if let Err(error) = run.session.start_turn(input).await {
            seen.problems.push(error.message);
            return;
        }
        drain(run, seen, answers, false).await;
    }
}

async fn play(
    env: &Env,
    claude: &vanish_claude::Claude,
    name: &str,
    cwd: &str,
    marks: Arc<AtomicUsize>,
) -> Seen {
    let text = std::fs::read_to_string(transcripts().join(name).join("claude_transcript.ndjson"))
        .expect("transcript");
    let entries: Vec<Value> = text
        .lines()
        .filter(|l| !l.is_empty())
        .map(|l| serde_json::from_str(l).expect("json"))
        .collect();
    let mut segments: Vec<(Value, Vec<Value>)> = Vec::new();
    let mut answers = VecDeque::new();
    for entry in &entries {
        if entry["type"] != "expect_outbound" {
            continue;
        }
        let frame = &entry["frame"];
        match frame["type"].as_str().unwrap_or_default() {
            "query.open" => segments.push((frame["options"].clone(), Vec::new())),
            "permission.response" => answers.push_back(frame["result"].clone()),
            "prompt.offer" | "query.interrupt" => {
                segments.last_mut().expect("open").1.push(frame.clone());
            }
            _ => {}
        }
    }

    let policy = policy(name, cwd);
    let mut seen = Seen {
        marks,
        ..Seen::default()
    };
    for (index, (options, steps)) in segments.iter().enumerate() {
        let model = options["model"].as_str().unwrap_or_default();
        let uuids = steps
            .iter()
            .filter_map(|step| step["message"]["uuid"].as_str().map(str::to_owned))
            .collect();
        let adapter = adapter(env, claude, name, index, uuids);
        let request = vanish_core::model::OpenSession {
            thread_id: serde_json::from_value(json!(THREAD)).unwrap(),
            provider_session_id: serde_json::from_value(json!(format!("session-{index}"))).unwrap(),
            model_selection: serde_json::from_value(selection(model)).unwrap(),
            runtime_policy: serde_json::from_value(policy.clone()).unwrap(),
            provider_thread: seen.provider_thread.clone().map(Box::new),
            resume_from_session: None,
            initial_native_thread_id: options["sessionId"].as_str().map(str::to_owned),
            imported_native_session: false,
            fork_native_session: false,
            restart_continuation_run_id: None,
        };
        let opened = match adapter.open(request).await {
            Ok(opened) => opened,
            Err(error) => {
                seen.problems.push(error.message);
                break;
            }
        };
        seen.provider_thread = Some(*opened.provider_thread);
        let mut run = Run {
            session: opened.session,
            updates: opened.updates,
        };
        // Each step is one mark, and the end of the query another.
        let base = seen.marks.load(Ordering::Relaxed);
        let mut steps = steps.iter().enumerate().peekable();
        while let Some((at, step)) = steps.next() {
            let waits = steps.peek().is_some_and(|(_, next)| {
                next["type"] == "query.interrupt" || next["message"]["priority"] == "next"
            });
            let prompt = match &step["message"]["message"]["content"] {
                Value::String(text) => text.clone(),
                content => content[0]["text"].as_str().unwrap_or_default().to_owned(),
            };
            let turn = seen.turns.last().map(|t| t.id.clone());
            let done: Result<(), ProviderError> = if step["type"] == "query.interrupt" {
                match turn {
                    Some(turn) => run.session.interrupt(turn, false).await,
                    None => Ok(()),
                }
            } else if step["message"]["priority"] == "next" {
                let n = seen.run_ordinal;
                run.session
                    .steer(SteerInput {
                        run_id: serde_json::from_value(json!(format!("run-{n}"))).unwrap(),
                        provider_turn_id: turn.expect("a turn to steer"),
                        message: message(n + 100, &prompt, false),
                        model_selection: None,
                        requeued_if_unread: false,
                    })
                    .await
            } else {
                continuations(&mut run, &mut seen, &mut answers, model, &policy).await;
                let input = turn_input(&mut seen, model, &policy, &prompt, false);
                run.session.start_turn(input).await
            };
            if let Err(error) = done {
                seen.problems
                    .push(format!("{:?}: {}", error.kind, error.message));
                seen.active = false;
            }
            seen.due = base + at + 2;
            drain(&mut run, &mut seen, &mut answers, waits).await;
        }
        continuations(&mut run, &mut seen, &mut answers, model, &policy).await;
        if let Some((next, _)) = segments.get(index + 1)
            && let Some(at) = next["resumeSessionAt"].as_str()
        {
            let target = seen.turns.iter().find(|t| {
                t.native_turn_ref
                    .as_ref()
                    .is_some_and(|r| r.native_id.as_deref() == Some(at))
            });
            if let Some(turn) = target {
                let target = RollbackTarget::ProviderTurn {
                    app_run_ordinal: 1,
                    provider_turn: turn.clone().into(),
                };
                match run.session.rollback(target, seen.turns.clone()).await {
                    Ok(thread) => seen.provider_thread = Some(thread),
                    Err(error) => seen.problems.push(error.message),
                }
            }
        }
        if let Err(error) = run.session.close().await {
            seen.problems.push(error.message);
        }
    }
    seen
}

/// The fields of a record that describe what the provider did.
fn comparable(item: &Value) -> Value {
    let kind = item["type"].as_str().unwrap_or_default();
    let keys: &[&str] = match kind {
        "assistant_message" | "reasoning" => &["status", "title", "text", "streaming"],
        "command_execution" => &[
            "status",
            "title",
            "input",
            "description",
            "output",
            "exitCode",
        ],
        "file_change" => &[
            "status",
            "title",
            "fileName",
            "diffStr",
            "operation",
            "toolNonExecutionKind",
        ],
        "web_search" => &["status", "title", "patterns", "results", "output"],
        "dynamic_tool" => &[
            "status",
            "title",
            "toolName",
            "input",
            "output",
            "toolIcon",
            "toolSource",
        ],
        // Its status follows the answer, which the core records.
        "approval_request" => &["title", "requestKind", "prompt"],
        "subagent" => &[
            "status",
            "title",
            "origin",
            "driver",
            "providerInstanceId",
            "prompt",
            "progress",
            "result",
        ],
        "compaction" => &[
            "status",
            "title",
            "driver",
            "beforeTokenCount",
            "afterTokenCount",
        ],
        "system_notice" => &["status", "title", "message"],
        "error" => &["status", "title", "failure"],
        _ => &["status", "title"],
    };
    let mut kept = Map::new();
    kept.insert("type".into(), item["type"].clone());
    for key in keys {
        let Some(value) = item.get(*key).filter(|v| !v.is_null()) else {
            continue;
        };
        let value = if *key == "failure" {
            json!({ "class": value["class"], "message": value["message"], "code": value["code"] })
        } else {
            value.clone()
        };
        let mut value = value;
        strip_ids(&mut value);
        kept.insert((*key).to_owned(), value);
    }
    let mut kept = Value::Object(kept);
    shorten(&mut kept);
    sorted(kept)
}

/// Text that names this machine's folders, or a reason read from settings files, is compared
/// by its start.
fn shorten(value: &mut Value) {
    match value {
        Value::String(text) => {
            for prefix in [
                "Claude could not authenticate.",
                "Asking about each action:",
            ] {
                if text.starts_with(prefix) {
                    prefix.clone_into(text);
                }
            }
        }
        Value::Object(map) => map.values_mut().for_each(shorten),
        Value::Array(items) => items.iter_mut().for_each(shorten),
        _ => {}
    }
}

/// The recording dropped these keys wherever they appeared, ids and times being ours to make.
fn strip_ids(value: &mut Value) {
    match value {
        Value::Object(map) => {
            for key in [
                "id",
                "threadId",
                "runId",
                "messageId",
                "requestId",
                "createdAt",
                "updatedAt",
                "startedAt",
                "completedAt",
            ] {
                map.shift_remove(key);
            }
            map.values_mut().for_each(strip_ids);
        }
        Value::Array(items) => items.iter_mut().for_each(strip_ids),
        _ => {}
    }
}

/// Key order and the ids inside a value are ours to choose.
fn sorted(value: Value) -> Value {
    match value {
        Value::Object(map) => {
            let ordered: BTreeMap<String, Value> = map.into_iter().collect();
            Value::Object(
                ordered
                    .into_iter()
                    .filter(|(_, v)| !v.is_null())
                    .map(|(k, v)| (k, sorted(v)))
                    .collect(),
            )
        }
        Value::Array(items) => Value::Array(items.into_iter().map(sorted).collect()),
        other => other,
    }
}

/// The program holds a skill for a turn of its own, so a message that calls one is not steered
/// into another.
#[tokio::test]
async fn a_message_that_calls_a_skill_waits_for_a_turn_of_its_own() {
    const CALLS: &str = "then fix it with $full-send . Ask it";
    let claude = worker();
    let dir = folder().unwrap();
    let env = env(&dir).await;
    let name = "message_steering";
    let model = "claude-sonnet-4-6";
    let policy = policy(name, &dir.display().to_string());
    let opened = adapter(&env, &claude, name, 0, VecDeque::new())
        .open(vanish_core::model::OpenSession {
            thread_id: serde_json::from_value(json!(THREAD)).unwrap(),
            provider_session_id: serde_json::from_value(json!("session-0")).unwrap(),
            model_selection: serde_json::from_value(selection(model)).unwrap(),
            runtime_policy: serde_json::from_value(policy.clone()).unwrap(),
            provider_thread: None,
            resume_from_session: None,
            initial_native_thread_id: Some("05f72f7d-81d5-4db9-a3cf-234191cf79f9".to_owned()),
            imported_native_session: false,
            fork_native_session: false,
            restart_continuation_run_id: None,
        })
        .await
        .unwrap();
    let mut seen = Seen {
        provider_thread: Some(*opened.provider_thread),
        ..Seen::default()
    };
    let mut run = Run {
        session: opened.session,
        updates: opened.updates,
    };
    let mut answers = VecDeque::new();
    // With no turn running, nothing has to wait.
    assert!(!run.session.needs_own_turn(CALLS.to_owned()).await);
    let first = "Respond with exactly: steering fixture initial response";
    let input = turn_input(&mut seen, model, &policy, first, false);
    run.session.start_turn(input).await.unwrap();
    for _ in 0..100 {
        if !seen.turns.is_empty() {
            break;
        }
        drain(&mut run, &mut seen, &mut answers, true).await;
    }
    assert!(run.session.needs_own_turn(CALLS.to_owned()).await);
    let other = "also check $HOME/cache and $unknown-skill";
    assert!(!run.session.needs_own_turn(other.to_owned()).await);
    let steer = |seen: &Seen, text: &str| SteerInput {
        run_id: serde_json::from_value(json!("run-1")).unwrap(),
        provider_turn_id: seen.turns.last().expect("a turn to steer").id.clone(),
        message: message(100, text, false),
        model_selection: None,
        requeued_if_unread: false,
    };
    let declined = run.session.steer(steer(&seen, CALLS)).await.unwrap_err();
    assert_eq!(declined.kind, ProviderErrorKind::SteerDeclined);
    // The fake plays on only for the recorded steer, so nothing was sent before it.
    let recorded = "Actually, respond with exactly: steering fixture observed";
    run.session.steer(steer(&seen, recorded)).await.unwrap();
    drain(&mut run, &mut seen, &mut answers, false).await;
    assert_eq!(seen.runs, ["completed"]);
    assert_eq!(seen.problems, Vec::<String>::new());
    run.session.close().await.unwrap();
}

/// A chat brought over from elsewhere has the program's conversation but no session of ours. Its
/// first message continues that conversation in the account's folder, or a copy of it.
#[tokio::test]
async fn an_imported_chat_resumes_the_programs_conversation() {
    const NATIVE: &str = "0b7b1f0e-5d0c-4f57-9a55-2c1d3e4f5a6b";
    const ACCOUNT: &str = "/vanish-test-imported-account";
    let claude = worker();
    let dir = folder().unwrap();
    let env = env(&dir).await;
    let cwd = dir.display().to_string();
    let policy = policy("simple", &cwd);
    for copy in [false, true] {
        let mut config = config(&claude);
        config.account.config_dir = Some(ACCOUNT.into());
        let adapter = ClaudeAdapter::new(env.clone(), config, Arc::new(App::default())).unwrap();
        let request = |session: &str, thread: Option<OrchestrationV2ProviderThread>| {
            let imported = thread.is_some();
            vanish_core::model::OpenSession {
                thread_id: serde_json::from_value(json!(THREAD)).unwrap(),
                provider_session_id: serde_json::from_value(json!(session)).unwrap(),
                model_selection: serde_json::from_value(selection("claude-sonnet-4-6")).unwrap(),
                runtime_policy: serde_json::from_value(policy.clone()).unwrap(),
                provider_thread: thread.map(Box::new),
                resume_from_session: None,
                initial_native_thread_id: (!imported).then(|| NATIVE.to_owned()),
                imported_native_session: imported,
                fork_native_session: imported && copy,
                restart_continuation_run_id: None,
            }
        };
        // The record an import writes: the program's id, and no provider session.
        let first = adapter.open(request("session-a", None)).await.unwrap();
        first.session.close().await.unwrap();
        let opened = adapter
            .open(request("session-b", Some(*first.provider_thread)))
            .await
            .unwrap();
        let mut seen = Seen {
            provider_thread: Some(*opened.provider_thread),
            ..Seen::default()
        };
        let mut run = Run {
            session: opened.session,
            updates: opened.updates,
        };
        let input = turn_input(&mut seen, "claude-sonnet-4-6", &policy, "started-as", false);
        run.session.start_turn(input).await.unwrap();
        drain(&mut run, &mut seen, &mut VecDeque::new(), false).await;
        run.session.close().await.unwrap();
        assert_eq!(seen.problems, Vec::<String>::new());

        let said = seen
            .items
            .iter()
            .find_map(|(_, item)| {
                (item["type"] == "assistant_message").then(|| item["text"].as_str())?
            })
            .expect("the program's answer");
        let started: Value = serde_json::from_str(said).unwrap();
        let stored = seen
            .provider_thread
            .and_then(|thread| thread.native_thread_ref)
            .and_then(|native| native.native_id)
            .unwrap();
        assert_eq!(started["resume"], NATIVE);
        assert_eq!(started["cwd"], cwd.as_str());
        assert_eq!(started["configDir"], ACCOUNT);
        // `/clear` keeps the task list.
        assert_eq!(started["taskList"], THREAD);
        if copy {
            assert_eq!(started["forkSession"], true);
            assert_ne!(stored, NATIVE);
            assert_eq!(started["sessionId"], stored.as_str());
        } else {
            assert_eq!(started["forkSession"], Value::Null);
            assert_eq!(stored, NATIVE);
        }
    }
}

/// The file in a scripted chat's folder that holds the program's stored conversation.
const HISTORY: &str = "history.json";

/// Its account folder there, which the program would write transcripts to.
const ACCOUNT: &str = "account";

/// A chat on the scripted fake, whose prompts are commands.
struct Scripted {
    run: Run,
    seen: Seen,
    env: Env,
}

impl Scripted {
    const MODEL: &str = "claude-sonnet-4-6";

    async fn open() -> (Self, Value) {
        Self::open_with(None, json!({})).await
    }

    async fn open_with(
        record: Option<OrchestrationV2ProviderThread>,
        settings: Value,
    ) -> (Self, Value) {
        let dir = folder().unwrap();
        let mut env = env(&dir).await;
        let settings = serde_json::from_value::<ServerSettings>(settings).unwrap();
        env.settings = Arc::new(FixedSettings(Arc::new(settings)));
        let policy = policy("simple", &dir.display().to_string());
        let (run, record) = Self::session(&env, &policy, record).await;
        let seen = Seen {
            provider_thread: Some(record),
            ..Seen::default()
        };
        (Self { run, seen, env }, policy)
    }

    async fn session(
        env: &Env,
        policy: &Value,
        record: Option<OrchestrationV2ProviderThread>,
    ) -> (Run, OrchestrationV2ProviderThread) {
        let mut config = config(&worker());
        let history = format!("{}/{HISTORY}", policy["cwd"].as_str().unwrap());
        config.auto_compact_window = policy["autoCompactWindow"].as_u64();
        let variables = config.account.base_env.get_or_insert_default();
        variables.insert("VANISH_HISTORY".into(), history);
        let account = format!("{}/{ACCOUNT}", policy["cwd"].as_str().unwrap());
        variables.insert("CLAUDE_CONFIG_DIR".into(), account);
        let adapter = ClaudeAdapter::new(env.clone(), config, Arc::new(App::default())).unwrap();
        let opened = adapter
            .open(vanish_core::model::OpenSession {
                thread_id: serde_json::from_value(json!(THREAD)).unwrap(),
                provider_session_id: serde_json::from_value(json!("session-a")).unwrap(),
                model_selection: serde_json::from_value(selection(Self::MODEL)).unwrap(),
                runtime_policy: serde_json::from_value(policy.clone()).unwrap(),
                provider_thread: record.map(Box::new),
                resume_from_session: None,
                initial_native_thread_id: None,
                imported_native_session: false,
                fork_native_session: false,
                restart_continuation_run_id: None,
            })
            .await
            .unwrap();
        let run = Run {
            session: opened.session,
            updates: opened.updates,
        };
        (run, *opened.provider_thread)
    }

    /// As after a restart of the server: a new session with the record as stored.
    async fn restart(&mut self, policy: &Value) {
        self.run.session.close().await.unwrap();
        let record = self.seen.provider_thread.clone();
        let (run, record) = Self::session(&self.env, policy, record).await;
        self.run = run;
        self.seen.provider_thread = Some(record);
    }

    /// Rewinds to where the message `uuid` ended a turn.
    async fn rewind(&mut self, uuid: &str) -> OrchestrationV2ProviderThread {
        let mut turn = self.seen.turns[0].clone();
        turn.native_turn_ref.as_mut().unwrap().native_id = Some(uuid.to_owned());
        let target = RollbackTarget::ProviderTurn {
            app_run_ordinal: 1,
            provider_turn: turn.into(),
        };
        let rewound = self.run.session.rollback(target, self.seen.turns.clone());
        let rewound = rewound.await.unwrap();
        self.seen.provider_thread = Some(rewound.clone());
        rewound
    }

    /// How much of which model's context the program is known to fill before it compacts.
    fn window(&self) -> Option<(&str, u64)> {
        let metadata = self
            .seen
            .provider_thread
            .as_ref()?
            .native_metadata
            .as_ref()?;
        let window = metadata.claude_context_window.as_ref()?;
        Some((&window.model, window.tokens))
    }

    fn native_id(&self) -> Option<String> {
        let thread = self.seen.provider_thread.as_ref()?;
        thread.native_thread_ref.as_ref()?.native_id.clone()
    }

    async fn start(&mut self, policy: &Value, command: &str) -> Result<(), String> {
        let input = turn_input(&mut self.seen, Self::MODEL, policy, command, false);
        let started = self.run.session.start_turn(input).await;
        self.seen.active = started.is_ok();
        started.map_err(|error| error.message)
    }

    /// Runs a command and whatever the program goes on with by itself.
    async fn turn(&mut self, policy: &Value, command: &str) {
        self.start(policy, command).await.unwrap();
        let mut answers = VecDeque::new();
        drain(&mut self.run, &mut self.seen, &mut answers, false).await;
        continuations(
            &mut self.run,
            &mut self.seen,
            &mut answers,
            Self::MODEL,
            policy,
        )
        .await;
        assert_eq!(self.seen.problems, Vec::<String>::new());
    }

    fn pending(&self) -> Vec<String> {
        let thread = self.seen.provider_thread.as_ref().unwrap();
        let tasks = serde_json::to_value(&thread.pending_background_tasks).unwrap();
        let tasks = tasks.as_array().cloned().unwrap_or_default();
        tasks
            .iter()
            .map(|task| task["taskId"].as_str().unwrap().to_owned())
            .collect()
    }

    /// Takes updates until one is what `found` looks for.
    async fn until<T>(&mut self, mut found: impl FnMut(&Update) -> Option<T>) -> T {
        loop {
            let next = tokio::time::timeout(Duration::from_secs(20), self.run.updates.recv());
            let update = next.await.expect("in time").expect("open").unwrap();
            if let Some(found) = found(&update) {
                return found;
            }
            self.seen.apply(update);
        }
    }

    /// The text of the last reply.
    fn last_reply(&self) -> String {
        let text = |(_, item): &(String, Value)| item["text"].as_str().map(str::to_owned);
        self.seen
            .items
            .iter()
            .rev()
            .find_map(text)
            .unwrap_or_default()
    }

    fn said(&self, text: &str) -> bool {
        self.seen.items.iter().any(|(_, item)| item["text"] == text)
    }
}

/// What the chat shows of a subagent at work: which kind it is, what it used, who started it, and
/// all it says and runs in a chat of its own.
#[tokio::test]
async fn a_subagent_is_shown_with_its_kind_its_numbers_and_its_whole_transcript() {
    let (mut chat, policy) = Scripted::open().await;
    let transcripts = PathBuf::from(policy["cwd"].as_str().unwrap())
        .join(ACCOUNT)
        .join("projects/p/s1/subagents");
    std::fs::create_dir_all(&transcripts).unwrap();
    let reply = r#"{"type":"assistant","effort":"high"}"#;
    std::fs::write(transcripts.join("agent-t1.jsonl"), reply).unwrap();
    chat.start(&policy, "agents").await.unwrap();
    let mut records: Vec<OrchestrationV2Subagent> = Vec::new();
    let mut while_it_worked = None;
    chat.until(|update| {
        if let Update::SubagentUpdated { subagent, .. } = update {
            if subagent.progress.as_deref() == Some("Running ls") {
                while_it_worked.get_or_insert((subagent.total_tokens, subagent.tool_calls));
            }
            records.retain(|known| known.id != subagent.id);
            records.push((**subagent).clone());
        }
        matches!(update, Update::TurnTerminal(_)).then_some(())
    })
    .await;

    assert_eq!(while_it_worked, Some((Some(1200), Some(1))));
    records.sort_by(|a, b| a.title.cmp(&b.title));
    let [look, deeper] = records.as_slice() else {
        panic!("the program's own task is no subagent: {records:?}");
    };
    assert_eq!(look.agent_type.as_deref(), Some("Explore"));
    assert_eq!((look.total_tokens, look.tool_calls), (Some(3400), Some(2)));
    let selection = serde_json::to_value(&look.model_selection).unwrap();
    let effort = json!([{ "id": "effort", "value": "high" }]);
    assert_eq!(selection["options"], effort, "read once it had answered");
    assert_eq!(deeper.parent_node_id, look.id, "started by the other one");

    let child = json!(look.child_thread_id);
    let shown: Vec<(&str, &str)> = chat
        .seen
        .items
        .iter()
        .filter(|(_, item)| item["threadId"] == child)
        .map(|(_, item)| {
            let text = item["text"].as_str().or(item["output"].as_str());
            (item["type"].as_str().unwrap(), text.unwrap_or_default())
        })
        .collect();
    assert_eq!(
        shown,
        [
            ("user_message", "Look around"),
            ("command_execution", "a.txt"),
            ("assistant_message", "Looking."),
            ("assistant_message", "One file."),
        ]
    );
    chat.run.session.close().await.unwrap();
}

/// Only what is left of a conversation takes room from new attachments.
#[tokio::test]
async fn a_rewind_and_a_fork_count_the_room_for_attachments_anew() {
    let (mut chat, policy) = Scripted::open().await;
    let stored = |role: &str, uuid: &str, content: Value| json!({ "type": role, "uuid": uuid, "message": { "content": content } });
    let picture = json!([{ "type": "image", "source": { "data": "x".repeat(1000) } }]);
    let history = json!([
        stored("user", "u1", json!("echo first")),
        stored("assistant", "a1", json!([])),
        stored("user", "u2", picture),
        stored("assistant", "a2", json!([])),
    ]);
    let folder = PathBuf::from(policy["cwd"].as_str().unwrap());
    std::fs::write(folder.join(HISTORY), history.to_string()).unwrap();
    let used = |thread: &OrchestrationV2ProviderThread| {
        let metadata = thread.native_metadata.as_ref().unwrap();
        let budget = metadata.claude_attachment_budget.as_ref().unwrap();
        (budget.bytes_used, budget.pages_used)
    };
    let length = |text: &str| json!(text).to_string().len() as u64;
    let long = format!("echo {}", "x".repeat(1000));
    chat.turn(&policy, "echo first").await;
    chat.turn(&policy, &long).await;
    let before = length("echo first") + length(&long);
    assert_eq!(
        used(chat.seen.provider_thread.as_ref().unwrap()),
        (before, 0)
    );

    let turn = serde_json::to_value(&chat.seen.turns[0]).unwrap();
    let ended_on = |uuid: &str| -> OrchestrationV2ProviderTurn {
        let mut turn = turn.clone();
        turn["nativeTurnRef"]["nativeId"] = json!(uuid);
        serde_json::from_value(turn).unwrap()
    };
    let fork = ForkInput {
        source_provider_thread: chat.seen.provider_thread.clone().unwrap().into(),
        target_thread_id: serde_json::from_value(json!("thread-fork")).unwrap(),
        source_turns: vec![ended_on("a1"), chat.seen.turns[1].clone()],
        provider_turn_id: Some(chat.seen.turns[0].id.clone()),
        model_selection: None,
        runtime_policy: Some(serde_json::from_value(policy.clone()).unwrap()),
    };
    let forked = chat.run.session.fork(fork).await.unwrap();
    assert_eq!(used(&forked), (length("echo first"), 0));

    assert_eq!(used(&chat.rewind("a1").await), (length("echo first"), 0));
    chat.turn(&policy, "echo third").await;
    let after = length("echo first") + length("echo third");
    assert_eq!(
        used(chat.seen.provider_thread.as_ref().unwrap()),
        (after, 0)
    );
}

/// The program resumes only at a message since its last compaction, so a chat rewound to before
/// it goes on in a copy.
#[tokio::test]
async fn a_rewind_to_before_a_compaction_leaves_a_chat_that_goes_on() {
    let (mut chat, policy) = Scripted::open().await;
    chat.turn(&policy, "echo first").await;
    chat.turn(&policy, "echo second").await;
    let folder = PathBuf::from(policy["cwd"].as_str().unwrap());
    let stored = |role: &str, uuid: &str| json!({ "type": role, "uuid": uuid, "message": { "content": "Summary" } });
    let since = json!([stored("user", "summary"), stored("assistant", "a9")]);
    std::fs::write(folder.join(HISTORY), since.to_string()).unwrap();
    let native = chat.native_id().unwrap();

    chat.rewind("a2").await;
    let copy = format!("copy of {native} until a2");
    assert_eq!(chat.native_id().as_ref(), Some(&copy));
    chat.restart(&policy).await;
    chat.turn(&policy, "started-as").await;
    let started: Value = serde_json::from_str(&chat.last_reply()).unwrap();
    assert_eq!(started["resume"], copy.as_str());
    assert_eq!(started["resumeSessionAt"], Value::Null);

    // The turns before it name messages of the conversation it was copied from.
    chat.rewind("a1").await;
    let copy = format!("copy of {native} until a1");
    assert_eq!(chat.native_id(), Some(copy));
    // A message the program still lists needs no copy.
    let pinned = chat.rewind("a9").await.native_conversation_head_ref;
    assert_eq!(pinned.unwrap().native_id.as_deref(), Some("a9"));
}

#[tokio::test]
async fn a_change_that_would_end_background_work_is_refused() {
    let (mut chat, policy) = Scripted::open().await;
    chat.turn(&policy, "serve").await;
    assert_eq!(chat.pending(), ["b1"]);
    let mut asking = policy.clone();
    asking["runtimeMode"] = json!("approval-required");
    let refused = chat.start(&asking, "echo changed").await.unwrap_err();
    assert!(
        refused.contains("this model or setting change would cancel"),
        "{refused}"
    );
    // The process stays, and with it what runs in it.
    chat.turn(&policy, "echo still here").await;
    assert!(chat.said("still here"));
    assert_eq!(chat.pending(), ["b1"]);
}

#[tokio::test]
async fn a_message_moves_the_command_it_waits_on_to_the_background() {
    let (mut chat, policy) = Scripted::open().await;
    chat.start(&policy, "long").await.unwrap();
    while !chat
        .seen
        .items
        .iter()
        .any(|(_, item)| item["type"] == "command_execution")
    {
        let update = chat.run.updates.recv().await.unwrap().unwrap();
        chat.seen.apply(update);
    }
    chat.run
        .session
        .steer(vanish_core::model::SteerInput {
            run_id: serde_json::from_value(json!("run-1")).unwrap(),
            provider_turn_id: chat.seen.turns[0].id.clone(),
            message: message(2, "read me", false),
            model_selection: None,
            requeued_if_unread: false,
        })
        .await
        .unwrap();
    drain(&mut chat.run, &mut chat.seen, &mut VecDeque::new(), false).await;
    assert_eq!(chat.seen.problems, Vec::<String>::new());
    assert!(chat.said("moved toolu_l"));
}

#[tokio::test]
async fn a_wakeup_that_has_fired_is_no_longer_pending() {
    let (mut chat, policy) = Scripted::open().await;
    let now = chat.env.clock.now().epoch_millis();
    let wakeup = ["claude-scheduled-wakeup"];
    // Far off: the program went on for something else.
    chat.turn(&policy, &format!("wake {}", now + 3_600_000))
        .await;
    assert_eq!(chat.pending(), wakeup);
    // The program fires up to a minute early.
    chat.turn(&policy, &format!("wake {}", now + 60_000)).await;
    assert_eq!(chat.pending(), Vec::<String>::new());
    chat.turn(&policy, &format!("wake {}", now - 1_000)).await;
    assert_eq!(chat.pending(), Vec::<String>::new());
}

#[tokio::test]
async fn the_session_the_program_names_is_stored_and_resumed() {
    // The core's record of a new chat names no conversation.
    let record = serde_json::from_value(json!({
        "id": "provider-thread:new", "driver": "claudeAgent",
        "providerInstanceId": "claudeAgent", "providerSessionId": null, "appThreadId": THREAD,
        "ownerNodeId": null, "nativeThreadRef": null, "nativeConversationHeadRef": null,
        "status": "not_loaded", "firstRunOrdinal": 1, "lastRunOrdinal": 1, "handoffIds": [],
        "forkedFrom": null, "pendingBackgroundTasks": [], "createdAt": AT, "updatedAt": AT,
    }))
    .unwrap();
    let (mut chat, policy) = Scripted::open_with(Some(record), json!({})).await;
    assert_eq!(
        chat.run.session.completed_idle_timeout(),
        Some(Duration::ZERO)
    );
    let asked = chat
        .native_id()
        .expect("the id the program is asked to use");
    // The fake names another one.
    chat.turn(&policy, "init").await;
    assert_ne!(asked, "s1");
    assert_eq!(chat.native_id().as_deref(), Some("s1"));
    chat.restart(&policy).await;
    chat.turn(&policy, "started-as").await;
    let started = chat
        .seen
        .items
        .iter()
        .find_map(|(_, item)| {
            let said = item["text"].as_str()?;
            serde_json::from_str::<Value>(said).ok()
        })
        .expect("how the program was started");
    assert_eq!(started["resume"], "s1");
}

#[tokio::test]
async fn a_guess_at_the_next_message_follows_a_finished_turn() {
    let settings = json!({ "promptSuggestionsEnabled": true });
    let (mut chat, policy) = Scripted::open_with(None, settings).await;
    chat.start(&policy, "suggest").await.unwrap();
    let text = chat
        .until(|update| match update {
            Update::PromptSuggestionUpdated { text, .. } => Some(text.clone()),
            _ => None,
        })
        .await;
    assert_eq!(text, "Run the tests");
}

#[tokio::test]
async fn the_thread_follows_a_model_the_program_switched_to() {
    let (mut chat, policy) = Scripted::open().await;
    chat.start(&policy, "switch").await.unwrap();
    let change = chat
        .until(|update| match update {
            Update::ThreadModelSelectionUpdated { model_change, .. } => model_change.clone(),
            _ => None,
        })
        .await;
    assert_eq!(
        (change.from.as_str(), change.to.as_str()),
        (Scripted::MODEL, "claude-haiku-4-5")
    );
}

#[tokio::test]
async fn a_plan_mode_the_program_stayed_in_is_left_with_the_next_message() {
    let (mut chat, policy) = Scripted::open().await;
    chat.turn(&policy, "mode").await;
    let opened = chat.last_reply();
    chat.turn(&policy, "plan").await;
    chat.turn(&policy, "mode").await;
    assert_ne!(opened, "plan");
    assert_eq!(chat.last_reply(), opened);
}

#[tokio::test]
async fn a_message_done_without_a_turn_fails_the_run() {
    let (mut chat, policy) = Scripted::open().await;
    chat.turn(&policy, "dropped").await;
    let failed = chat.seen.items.iter().any(|(_, item)| {
        item["failure"]["message"]
            == "Claude acknowledged the message but never started a turn for it."
    });
    assert!(failed, "{:?}", chat.seen.items);
}

#[tokio::test]
async fn a_held_message_of_another_session_is_told_to_an_idle_chat() {
    let (mut chat, policy) = Scripted::open().await;
    chat.start(&policy, "held").await.unwrap();
    let told = chat
        .until(|update| match update {
            Update::TurnItemUpdated {
                turn_item,
                session_scoped: Some(true),
                ..
            } => Some(serde_json::to_string(turn_item).unwrap()),
            _ => None,
        })
        .await;
    assert!(
        told.contains("Cross-session message from reviewer is held"),
        "{told}"
    );
}

/// Claude Code refuses some calls without asking, as in auto mode. A turn that ends at one waits
/// for the user, unless Claude got something else done since.
#[tokio::test]
async fn a_turn_that_ends_at_a_refused_call_waits_for_the_user() {
    let (mut chat, policy) = Scripted::open().await;
    for (prompt, waits) in [
        ("refused", true),
        ("refused TodoWrite", true),
        ("refused Read", false),
    ] {
        chat.start(&policy, prompt).await.unwrap();
        let denied = chat
            .until(|update| match update {
                Update::TurnTerminal(end) => Some(end.permission_denied),
                _ => None,
            })
            .await;
        assert_eq!(denied, waits.then_some(true), "{prompt}");
        let items = std::mem::take(&mut chat.seen.items);
        let notices: Vec<_> = items
            .iter()
            .filter(|(_, item)| item["type"] == "system_notice")
            .map(|(_, item)| (item["level"].as_str(), item["message"].as_str()))
            .collect();
        let expected = (
            Some("warning"),
            Some("Claude Code blocked Bash: Pushes to main"),
        );
        assert_eq!(notices, if waits { vec![expected] } else { vec![] });
    }
}

/// Claude is asked only while its program runs. The window it names counts for the chat from then
/// on; without its word, the user's own setting does.
#[tokio::test]
async fn a_running_program_says_what_fills_its_context() {
    let (mut chat, mut policy) = Scripted::open().await;
    assert_eq!(chat.run.session.context_parts().await.unwrap(), None);
    chat.turn(&policy, "echo first").await;
    assert_eq!(chat.window(), None);

    let parts = chat.run.session.context_parts().await.unwrap().unwrap();
    let told: Vec<_> = parts.iter().map(|p| (p.name.as_str(), p.tokens)).collect();
    assert_eq!(told, [("Messages", 900), ("Memory files", 100)]);
    let update = chat.run.updates.recv().await.unwrap().unwrap();
    chat.seen.apply(update);
    assert_eq!(chat.window(), Some((Scripted::MODEL, 400_000)));
    chat.restart(&policy).await;
    chat.turn(&policy, "echo second").await;
    assert_eq!(chat.window(), Some((Scripted::MODEL, 400_000)));

    policy["autoCompactWindow"] = json!(300_000);
    chat.restart(&policy).await;
    chat.turn(&policy, "echo third").await;
    assert_eq!(chat.window(), Some((Scripted::MODEL, 300_000)));
}

/// Claude Code reports a subagent as completed each time it stops, also while it waits for a
/// command it started itself.
#[tokio::test]
async fn a_subagent_that_waits_for_its_own_command_still_runs() {
    let waiting = "Waiting for its own background work";
    for (then, status, result) in [
        ("tests-end", "completed", Some("All passed.")),
        ("stop-subagent", "cancelled", None),
    ] {
        let (mut chat, policy) = Scripted::open().await;
        let card = |chat: &Scripted| {
            let mut items = chat.seen.items.iter();
            let (_, card) = items.find(|(_, item)| item["type"] == "subagent").unwrap();
            let text = |field: &str| card[field].as_str().map(str::to_owned);
            (text("status"), text("progress"), text("result"))
        };
        chat.turn(&policy, "delegate").await;
        let text = |text: &str| Some(text.to_owned());
        assert_eq!(card(&chat), (text("running"), text(waiting), None));
        assert_eq!(chat.pending(), ["b1"]);
        chat.turn(&policy, then).await;
        assert_eq!(card(&chat), (text(status), None, result.map(str::to_owned)));
        assert!(chat.pending().is_empty());
    }
}

/// Claude Code fails every message to a conversation that fills the context, until it is
/// compacted. That is done once for a message, which is then answered.
#[tokio::test]
async fn a_message_that_no_longer_fits_is_sent_again_after_compacting_once() {
    let (mut chat, policy) = Scripted::open().await;
    let full = Some("prompt_too_long");
    for (prompt, failure, compacted, reply) in [
        ("full once", None, "completed", Some("answered")),
        // Claude had begun: it goes on.
        (
            "full late",
            None,
            "completed",
            Some("from where you left off."),
        ),
        ("full stuck", full, "failed", None),
        ("full always", full, "completed", None),
    ] {
        chat.start(&policy, prompt).await.unwrap();
        let ended = chat
            .until(|update| match update {
                Update::TurnTerminal(end) => Some((end.status, end.failure.clone())),
                _ => None,
            })
            .await;
        let code = ended.1.and_then(|failure| failure.code);
        assert_eq!(code.as_deref(), failure, "{prompt}");
        assert_eq!(ended.0 == TerminalStatus::Completed, failure.is_none());
        let items = std::mem::take(&mut chat.seen.items);
        let of = |kind: &str, field: &str| -> Vec<String> {
            let items = items.iter().filter(|(_, item)| item["type"] == kind);
            items
                .map(|(_, item)| item[field].as_str().unwrap_or_default().to_owned())
                .collect()
        };
        assert_eq!(of("compaction", "status"), [compacted], "{prompt}");
        assert_eq!(of("assistant_message", "text"), Vec::from_iter(reply));
    }
}

/// The fake answers with what follows the first word of the last text block: a skill that runs
/// starts a block of its own.
#[tokio::test]
async fn only_what_a_person_wrote_runs_a_skill() {
    let (mut chat, policy) = Scripted::open().await;
    let text = "echo the $full-send skill reported nothing";
    chat.turn(&policy, text).await;
    assert_eq!(chat.last_reply(), "skill reported nothing");

    let model = Scripted::MODEL;
    let mut input = turn_input(&mut chat.seen, model, &policy, text, false);
    input.message.origin.created_by = OrchestrationV2Actor::Agent;
    chat.run.session.start_turn(input).await.unwrap();
    drain(&mut chat.run, &mut chat.seen, &mut VecDeque::new(), false).await;
    assert_eq!(chat.last_reply(), "the $full-send skill reported nothing");
}

#[tokio::test]
async fn a_mod_that_waits_in_its_pane_fails_the_run() {
    let (mut chat, policy) = Scripted::open().await;
    chat.turn(&policy, "pane").await;
    let failed = chat
        .seen
        .items
        .iter()
        .any(|(_, item)| item["failure"]["code"] == "claude_mod_ui_unsupported");
    assert!(failed, "{:?}", chat.seen.items);
}

/// What differs between the records of one recording and the adapter's own.
async fn check(
    env: &Env,
    claude: &vanish_claude::Claude,
    name: &str,
    cwd: &str,
    mismatches: &Mismatches,
) -> Vec<String> {
    let played = tokio::time::timeout(
        Duration::from_secs(600),
        play(env, claude, name, cwd, mismatches.1.clone()),
    );
    let mut seen = played.await.unwrap_or_else(|_| Seen {
        problems: vec!["the scenario did not finish".to_owned()],
        ..Seen::default()
    });
    seen.problems.extend(mismatches.0.lock().unwrap().drain(..));
    let expected: Value = serde_json::from_str(
        &std::fs::read_to_string(
            claude_dir()
                .join("tests/fixtures/adapter")
                .join(format!("{name}.json")),
        )
        .expect("recorded adapter output"),
    )
    .expect("json");
    let mut want_main = Vec::new();
    let mut want_children = Vec::new();
    let mut want_runs = Vec::new();
    for thread in expected["threads"].as_array().unwrap() {
        let items: Vec<Value> = thread["items"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|i| !ORCHESTRATION.contains(&i["type"].as_str().unwrap_or_default()))
            .map(comparable)
            .collect();
        if thread["subagent"] == true {
            want_children.push(json!(items).to_string());
        } else {
            want_main.extend(items);
            // Rolling a turn back is the orchestrator's doing.
            want_runs.extend(
                thread["runs"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .filter_map(Value::as_str)
                    .map(|r| if r == "rolled_back" { "completed" } else { r }.to_owned()),
            );
        }
    }

    let mut threads: BTreeMap<String, Vec<(u64, Value)>> = BTreeMap::new();
    for (_, item) in &seen.items {
        let thread = item["threadId"].as_str().unwrap_or_default().to_owned();
        threads
            .entry(thread)
            .or_default()
            .push((item["ordinal"].as_u64().unwrap_or_default(), item.clone()));
    }
    let mut got_main = Vec::new();
    let mut got_children = Vec::new();
    for (thread, mut items) in threads {
        items.sort_by_key(|(ordinal, _)| *ordinal);
        let items: Vec<Value> = items
            .iter()
            .map(|(_, i)| i)
            .filter(|i| !ORCHESTRATION.contains(&i["type"].as_str().unwrap_or_default()))
            .map(comparable)
            .collect();
        if thread == THREAD {
            got_main = items;
        } else {
            got_children.push(json!(items).to_string());
        }
    }
    want_children.sort();
    got_children.sort();

    let mut report = seen.problems;
    if seen.runs != want_runs {
        report.push(format!("runs: {:?} want {want_runs:?}", seen.runs));
    }
    let most = got_main.len().max(want_main.len());
    for at in 0..most {
        if got_main.get(at) != want_main.get(at) {
            report.push(format!(
                "item {at} of {}/{}:\n  got  {}\n  want {}",
                got_main.len(),
                want_main.len(),
                short(got_main.get(at)),
                short(want_main.get(at))
            ));
            break;
        }
    }
    if std::env::var_os("VANISH_DUMP").is_some() {
        for (label, list) in [("got", &got_main), ("want", &want_main)] {
            for item in list {
                eprintln!(
                    "{label} {}",
                    short(Some(item)).chars().take(160).collect::<String>()
                );
            }
        }
    }
    for (got, want) in got_main
        .iter()
        .zip(&want_main)
        .filter(|(a, b)| a != b)
        .take(1)
    {
        let empty = Map::new();
        let (got, want) = (
            got.as_object().unwrap_or(&empty),
            want.as_object().unwrap_or(&empty),
        );
        for key in got.keys().chain(want.keys()) {
            if got.get(key) != want.get(key) {
                let (got, want) = (short(got.get(key)), short(want.get(key)));
                let at = got
                    .chars()
                    .zip(want.chars())
                    .take_while(|(a, b)| a == b)
                    .count();
                let from = |text: &str| {
                    text.chars()
                        .skip(at.saturating_sub(40))
                        .take(160)
                        .collect::<String>()
                };
                report.push(format!("  {key}: {:?} want {:?}", from(&got), from(&want)));
            }
        }
    }
    if got_children != want_children {
        let all = |list: &[String]| short(Some(&json!(list)));
        report.push(format!(
            "children:\n  got  {}\n  want {}",
            all(&got_children),
            all(&want_children)
        ));
    }
    report
}

/// Recordings played at the same time: each mostly waits.
const AT_ONCE: usize = 12;

#[test]
fn recorded_transcripts_give_the_adapters_records() {
    let only = std::env::var("VANISH_ONLY").unwrap_or_default();
    let names: VecDeque<String> = std::fs::read_dir(transcripts())
        .expect("fixtures")
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .filter(|n| {
            transcripts()
                .join(n)
                .join("claude_transcript.ndjson")
                .is_file()
                && n != UNRECORDED
                && only.split(',').any(|part| n.contains(part))
        })
        .collect();
    let total = names.len();
    let names = Mutex::new(names);
    let failures = Mutex::new(BTreeMap::new());
    // A thread each, so that what the bridge logs is told apart by the recording it played.
    std::thread::scope(|scope| {
        for _ in 0..AT_ONCE {
            scope.spawn(|| {
                let runtime = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .unwrap();
                runtime.block_on(async {
                    let claude = worker();
                    let dir = folder().unwrap();
                    let env = env(&dir).await;
                    let cwd = dir.display().to_string();
                    let mismatches = Mismatches::default();
                    let _logs = tracing::subscriber::set_default(mismatches.clone());
                    loop {
                        let Some(name) = names.lock().unwrap().pop_front() else {
                            break;
                        };
                        let report = check(&env, &claude, &name, &cwd, &mismatches).await;
                        if !report.is_empty() {
                            failures.lock().unwrap().insert(name, report);
                        }
                    }
                });
            });
        }
    });
    let failures = failures.into_inner().unwrap();
    let text: String = failures
        .iter()
        .map(|(name, report)| format!("== {name}\n{}\n", report.join("\n")))
        .collect();
    assert!(
        failures.is_empty(),
        "{} of {total} differ\n{text}",
        failures.len()
    );
}

fn short(value: Option<&Value>) -> String {
    let text = value.map_or_else(|| "nothing".to_owned(), Value::to_string);
    match text.char_indices().nth(600) {
        Some((end, _)) => format!("{}...", &text[..end]),
        None => text,
    }
}
