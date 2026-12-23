//! Runs the client against a fake `agy`: this test binary, started again with a script to follow.
//!
//! `acp_*.ndjson` are the recorded transcripts of `apps/server/testkit/fixtures`, unchanged.
//! `antigravity_*.ndjson` are derived from the frames of the TypeScript Antigravity tests; no
//! recording of `agy` itself exists.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "tests"
)]

use std::collections::HashMap;
use std::ffi::OsString;
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{Value, json};
use tokio::sync::mpsc::Receiver;
use vanish_acp::event::{Decision, Event};
use vanish_acp::{
    ApiKey, Error, Home, Login, Profile, RuntimeMode, Session, SessionOptions, SignIn, Timeouts,
    launch, logout,
};

const SCRIPT: &str = "VANISH_FAKE_AGENT";
const WORKSPACE: &str = "VANISH_FAKE_WORKSPACE";
const KEY: &str = "test-key-must-stay-private";
const SESSION: &str = "11111111-2222-4333-8444-555555555555";
const LINK: &str = "https://accounts.google.com/o/oauth2/auth?response_type=code&state=abc&redirect_uri=https%3A%2F%2Fantigravity.google%2Foauth-callback";

fn main() {
    if let Some(script) = std::env::var_os(SCRIPT) {
        fake_agent(Path::new(&script));
        return;
    }
    let runtime = tokio::runtime::Runtime::new().unwrap();
    macro_rules! run {
        ($($test:ident),*) => {$(
            runtime.block_on($test());
            println!("test {} ... ok", stringify!($test));
        )*};
    }
    run!(
        recorded_elicitation,
        recorded_titled_multiselect,
        antigravity_turns,
        a_resumed_session_skips_replayed_history,
        a_signed_out_agy_says_so,
        an_unfinished_cancel_stops_the_process,
        a_silent_agent_is_stopped,
        sign_in_passes_link_and_code,
        an_api_key_authenticates_through_the_environment,
        a_refused_api_key_is_not_repeated,
        agent_platform_project_goes_to_the_settings,
        sign_out_uses_the_agents_logout
    );
}

// The fake agent.

fn matches(expected: &Value, actual: &Value, workspace: &str) -> bool {
    match expected {
        Value::String(text) => match text.as_str() {
            "<any>" => true,
            "<workspace>" => actual == workspace,
            "<probe>" => actual.as_str() == Some(&inside(workspace)),
            "<outside>" => actual.as_str() == Some(&outside(workspace)),
            _ => match text.split_once("<any>") {
                Some((head, tail)) => actual
                    .as_str()
                    .is_some_and(|a| a.starts_with(head) && a.ends_with(tail)),
                None => actual == expected,
            },
        },
        Value::Array(items) => actual.as_array().is_some_and(|actual| {
            actual.len() == items.len()
                && items
                    .iter()
                    .zip(actual)
                    .all(|(e, a)| matches(e, a, workspace))
        }),
        Value::Object(fields) => actual.as_object().is_some_and(|actual| {
            actual.len() == fields.len()
                && fields
                    .iter()
                    .all(|(k, e)| actual.get(k).is_some_and(|a| matches(e, a, workspace)))
        }),
        _ => expected == actual,
    }
}

fn inside(workspace: &str) -> String {
    Path::new(workspace)
        .join("probe.txt")
        .to_string_lossy()
        .into_owned()
}

fn outside(workspace: &str) -> String {
    Path::new(workspace)
        .with_file_name("secret.txt")
        .to_string_lossy()
        .into_owned()
}

fn substitute(value: &mut Value, workspace: &str) {
    match value {
        Value::String(text) if text == "<probe>" => *text = inside(workspace),
        Value::String(text) if text == "<outside>" => *text = outside(workspace),
        Value::Array(items) => items.iter_mut().for_each(|v| substitute(v, workspace)),
        Value::Object(fields) => fields.values_mut().for_each(|v| substitute(v, workspace)),
        _ => {}
    }
}

fn say(value: &Value) {
    let mut out = std::io::stdout().lock();
    writeln!(out, "{value}").unwrap();
    out.flush().unwrap();
}

fn fake_agent(script: &Path) {
    let workspace = std::env::var(WORKSPACE).unwrap();
    let args: Vec<String> = std::env::args().skip(1).collect();
    assert_eq!(args.first().map(String::as_str), Some("acp"));
    assert_eq!(args[1], "--gemini-dir");
    assert_eq!(std::env::var("GEMINI_HOME").as_ref(), Ok(&args[2]));
    // Both kinds of home name their data folder; only an own profile keeps its sign-in in files.
    assert_eq!(args[3], "--app-data-dir");
    let own = std::env::var_os("AGY_CLI_FORCE_FILE_TOKEN_STORAGE").is_some();
    let data = if own {
        "antigravity-acp"
    } else {
        "antigravity-cli"
    };
    assert_eq!(args[4], data);
    // Keys and projects from the surrounding environment never reach agy.
    let key = std::env::var("GEMINI_API_KEY").ok();
    if script.to_string_lossy().contains("api_key") {
        assert_eq!(key.as_deref(), Some(KEY));
    } else {
        assert_eq!(key, None);
    }
    assert!(args.iter().all(|arg| !arg.contains(KEY)));
    let report = script.with_extension("failed");
    let fail = |message: String| -> ! {
        std::fs::write(&report, message).unwrap();
        std::process::exit(3);
    };
    let mut input = std::io::stdin().lock().lines();
    if args.last().map(String::as_str) == Some("--login") {
        assert!(std::env::var_os("DISPLAY").is_none());
        println!("Open this link to sign in:");
        println!("{LINK}");
        let code = input.next().unwrap().unwrap();
        std::process::exit(i32::from(code != "4/0code"));
    }
    let mut client_ids: HashMap<String, Value> = HashMap::new();
    let mut agent_ids: HashMap<String, Value> = HashMap::new();
    let mut next = 0;
    for line in std::fs::read_to_string(script).unwrap().lines() {
        let step: Value = serde_json::from_str(line).unwrap();
        let mut frame = step["frame"].clone();
        let method = frame["method"].as_str().unwrap_or_default().to_owned();
        match step["type"].as_str().unwrap() {
            "expect_outbound" => {
                let Some(Ok(line)) = input.next() else {
                    fail(format!("input ended while expecting {frame}"));
                };
                let got: Value = serde_json::from_str(&line).unwrap();
                let good = match frame["kind"].as_str().unwrap() {
                    "request" => {
                        client_ids.insert(method.clone(), got["id"].clone());
                        got["method"] == method.as_str()
                            && got.get("id").is_some()
                            && matches(&frame["params"], &got["params"], &workspace)
                    }
                    "notification" => {
                        got["method"] == method.as_str()
                            && got.get("id").is_none()
                            && matches(&frame["params"], &got["params"], &workspace)
                    }
                    "response" => {
                        Some(&got["id"]) == agent_ids.get(&method)
                            && matches(&frame["result"], &got["result"], &workspace)
                    }
                    _ => {
                        Some(&got["id"]) == agent_ids.get(&method)
                            && got["error"]["code"] == frame["code"]
                    }
                };
                if !good {
                    fail(format!("expected {frame}\ngot {got}"));
                }
            }
            "emit_inbound" => {
                substitute(&mut frame, &workspace);
                let message = match frame["kind"].as_str().unwrap() {
                    "request" => {
                        next += 1;
                        let id = json!(format!("agent-{next}"));
                        agent_ids.insert(method.clone(), id.clone());
                        json!({"jsonrpc": "2.0", "id": id, "method": method, "params": frame["params"]})
                    }
                    "response" => {
                        let id = client_ids[&method].clone();
                        match frame.get("error") {
                            Some(error) => json!({"jsonrpc": "2.0", "id": id, "error": error}),
                            None => json!({"jsonrpc": "2.0", "id": id, "result": frame["result"]}),
                        }
                    }
                    _ => json!({"jsonrpc": "2.0", "method": method, "params": frame["params"]}),
                };
                say(&message);
            }
            "exit" => std::process::exit(i32::try_from(step["code"].as_i64().unwrap()).unwrap()),
            "hang" => loop {
                std::thread::sleep(Duration::from_secs(60));
            },
            // `transcript_start` and `runtime_exit`.
            _ => {}
        }
    }
    // Stay up until the client closes the input.
    if let Some(line) = input.next() {
        fail(format!("unexpected {}", line.unwrap()));
    }
}

// The client side.

struct Fake {
    folder: tempfile::TempDir,
    script: PathBuf,
}

impl Fake {
    fn new(script: &str) -> Self {
        let folder = tempfile::tempdir().unwrap();
        let workspace = dunce::canonicalize(folder.path())
            .unwrap()
            .join("workspace");
        std::fs::create_dir(&workspace).unwrap();
        std::fs::write(workspace.join("probe.txt"), "probe\n").unwrap();
        std::fs::write(workspace.with_file_name("secret.txt"), "secret").unwrap();
        let copy = folder.path().join(script);
        let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
        std::fs::copy(fixtures.join(script), &copy).unwrap();
        Self {
            folder,
            script: copy,
        }
    }

    fn workspace(&self) -> PathBuf {
        dunce::canonicalize(self.folder.path())
            .unwrap()
            .join("workspace")
    }

    fn environment(&self) -> Vec<(OsString, OsString)> {
        let mut env: Vec<(OsString, OsString)> = std::env::vars_os()
            .filter(|(name, _)| name != "AGY_CLI_FORCE_FILE_TOKEN_STORAGE")
            .collect();
        env.push((SCRIPT.into(), self.script.clone().into()));
        env.push((WORKSPACE.into(), self.workspace().into()));
        env.push(("GEMINI_API_KEY".into(), "must-not-arrive".into()));
        env.push(("DISPLAY".into(), ":0".into()));
        env
    }

    fn options(&self) -> SessionOptions {
        let program = std::env::current_exe().unwrap();
        let home = Home::Shared {
            gemini_dir: self.folder.path(),
            app_data_dir: Home::USER_DATA_DIR,
        };
        SessionOptions::new(launch(program, self.environment(), home), self.workspace())
    }

    /// Fails with what the fake agent did not get as scripted.
    fn check(&self) {
        let report = std::fs::read_to_string(self.script.with_extension("failed"));
        assert!(report.is_err(), "{}", report.unwrap_or_default());
    }
}

struct Events(Receiver<Event>, String);

impl Events {
    async fn next(&mut self) -> Value {
        let event = tokio::time::timeout(Duration::from_secs(20), self.0.recv())
            .await
            .expect("no event")
            .expect("the session ended");
        assert_eq!(event.thread_id.as_deref(), Some(self.1.as_str()));
        let mut event = serde_json::to_value(event).unwrap();
        event.as_object_mut().unwrap().remove("threadId");
        event
    }

    /// Events up to and including the first of `kind`.
    async fn through(&mut self, kind: &str) -> Vec<Value> {
        let mut events = Vec::new();
        loop {
            let event = self.next().await;
            let done = event["type"] == kind;
            events.push(event);
            if done {
                return events;
            }
        }
    }
}

async fn start(options: SessionOptions) -> (Session, Events) {
    let (session, events) = Session::start(options).await.unwrap();
    let id = session.id().to_owned();
    (session, Events(events, id))
}

fn text(prompt: &str) -> Vec<Value> {
    vec![json!({"type": "text", "text": prompt})]
}

/// The questions and responses the TypeScript code makes of a form of `cases.json`.
fn typescript_form(name: &str) -> Value {
    let read = |file: &str| -> Value {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures")
            .join(file);
        serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
    };
    let cases = read("cases.json");
    let index = cases["forms"]
        .as_array()
        .unwrap()
        .iter()
        .position(|case| case["name"] == name)
        .unwrap();
    read("expected.json")["forms"][index].clone()
}

async fn recorded_form(script: &str, form: &str, answers: Value, reply: &str) {
    let fake = Fake::new(script);
    let prompt = std::fs::read_to_string(&fake.script)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .find(|step| step["frame"]["method"] == "session/prompt")
        .unwrap()["frame"]["params"]["prompt"][0]["text"]
        .as_str()
        .unwrap()
        .to_owned();
    let (session, mut events) = start(fake.options()).await;
    session.prompt(text(&prompt)).await.unwrap();
    let asked = events.through("questions_asked").await;
    let request = asked.last().unwrap()["requestId"].as_str().unwrap();
    assert_eq!(
        asked.last().unwrap()["questions"],
        typescript_form(form)["questions"]
    );
    session
        .answer_questions(request, Some(serde_json::from_value(answers).unwrap()))
        .await
        .unwrap();
    let rest = events.through("turn_ended").await;
    assert_eq!(
        rest,
        [
            json!({"type": "request_resolved", "requestId": request}),
            json!({"type": "text_delta", "itemId": "1:assistant:1", "delta": reply}),
            json!({"type": "text", "itemId": "1:assistant:1", "text": reply, "phase": "final_answer"}),
            json!({"type": "turn_ended", "status": "completed"}),
        ]
    );
    session.close().await;
    fake.check();
}

async fn recorded_elicitation() {
    recorded_form(
        "acp_elicitation.ndjson",
        "recorded_elicitation",
        json!({"schema_vs_ui_flexibility": "Strict schemas (Recommended)"}),
        "plan questions fixture complete",
    )
    .await;
}

async fn recorded_titled_multiselect() {
    recorded_form(
        "acp_titled_multiselect.ndjson",
        "recorded_multiselect",
        json!({"fixture_areas": ["ui", "schemas"]}),
        "titled multi-select fixture complete",
    )
    .await;
}

async fn antigravity_turns() {
    let fake = Fake::new("antigravity_turns.ndjson");
    let mut options = fake.options();
    options.system_prompt_append = Some("Be brief.".into());
    let (session, mut events) = start(options).await;
    assert_eq!(session.id(), SESSION);
    let info = session.info().await.unwrap();
    assert_eq!(info.current_model(), Some("gemini-a"));
    assert_eq!(info.models().len(), 2);
    let unknown = session.set_config_option("model", "gemini-z").await;
    assert_eq!(
        unknown.unwrap_err().to_string(),
        "Antigravity model 'gemini-z' is unavailable for this Google account. Select an available model."
    );
    session
        .set_config_option("model", "gemini-b")
        .await
        .unwrap();

    session.prompt(text("run the checks")).await.unwrap();
    assert!(session.prompt(text("too soon")).await.is_err());
    let mut seen = events.through("approval_requested").await;
    let approval = seen.last().unwrap().clone();
    let request = approval["requestId"].as_str().unwrap().to_owned();
    assert_eq!(approval["prompt"], "cat probe.txt");
    assert_eq!(approval["kind"], "command");
    session
        .answer_approval(&request, Decision::Accept)
        .await
        .unwrap();
    assert!(
        session
            .answer_approval(&request, Decision::Accept)
            .await
            .is_err()
    );
    seen.extend(events.through("questions_asked").await);
    let question = seen.last().unwrap().clone();
    let request = question["requestId"].as_str().unwrap().to_owned();
    assert_eq!(question["questions"][0]["question"], "Which label?");
    let answers = [("interaction_1".to_owned(), json!("Needs review"))].into();
    session
        .answer_questions(&request, Some(answers))
        .await
        .unwrap();
    seen.extend(events.through("turn_ended").await);
    let summary: Vec<String> = seen.iter().map(describe).collect();
    assert_eq!(
        summary,
        [
            "turn_started",
            "reasoning_delta 1:reasoning:1 Thinking.",
            "reasoning 1:reasoning:1 Thinking.",
            "text_delta 1:assistant:2 Running it.",
            "todo_list Run checks=running Report=pending",
            "text 1:assistant:2 Running it.",
            "tool_started cmd-1 running command",
            "approval_requested",
            "request_resolved",
            "tool_finished cmd-1 completed command",
            "tool_started read-1 running other",
            "tool_finished read-1 completed other",
            "questions_asked",
            "request_resolved",
            "text_delta 1:assistant:3 All ",
            "text_delta 1:assistant:3 good.",
            "usage 1200",
            "text 1:assistant:3 All good. final_answer",
            "usage 1200",
            "turn_ended completed",
        ]
    );
    let command = seen.iter().find(|e| e["type"] == "tool_finished").unwrap();
    assert_eq!(
        command["tool"],
        json!({"kind": "command", "command": "cat probe.txt", "cwd": "/workspace",
               "output": "after\n", "exitCode": 0})
    );
    assert_eq!(
        seen[seen.len() - 2],
        json!({"type": "usage", "usedTokens": 1200, "maxTokens": 100_000, "inputTokens": 15,
               "cachedInputTokens": 5, "outputTokens": 20, "reasoningOutputTokens": 3})
    );

    session.prompt(text("wait for me")).await.unwrap();
    events.through("approval_requested").await;
    session.interrupt().await.unwrap();
    let ended: Vec<String> = events
        .through("turn_ended")
        .await
        .iter()
        .map(describe)
        .collect();
    assert_eq!(
        ended,
        [
            "request_resolved",
            "tool_finished cmd-2 interrupted command",
            "turn_ended interrupted",
        ]
    );

    session.prompt(text("one more")).await.unwrap();
    let failed = events.through("turn_ended").await;
    assert_eq!(
        failed.last().unwrap()["failure"],
        json!({"message": "Authentication required", "code": "-32000", "class": "permission_error"})
    );

    session.prompt(text("and crash")).await.unwrap();
    let crashed = events.through("turn_ended").await;
    let end = crashed.last().unwrap();
    assert_eq!(end["status"], "failed");
    assert_eq!(end["failure"]["class"], "transport_error");
    assert_eq!(
        end["failure"]["message"],
        "Antigravity's process exited with code 7."
    );
    assert!(session.prompt(text("gone")).await.is_err());
    fake.check();
}

/// One line that names what an event says.
fn describe(event: &Value) -> String {
    let field = |key: &str| event[key].as_str().unwrap_or_default().to_owned();
    let kind = field("type");
    match kind.as_str() {
        "text_delta" | "reasoning_delta" => {
            format!("{kind} {} {}", field("itemId"), field("delta"))
        }
        "text" | "reasoning" => {
            let phase = field("phase");
            let line = format!("{kind} {} {}", field("itemId"), field("text"));
            if phase.is_empty() {
                line
            } else {
                format!("{line} {phase}")
            }
        }
        "tool_started" | "tool_finished" => format!(
            "{kind} {} {} {}",
            field("itemId"),
            field("status"),
            event["tool"]["kind"].as_str().unwrap_or_default()
        ),
        "todo_list" => {
            let steps: Vec<String> = event["steps"]
                .as_array()
                .unwrap()
                .iter()
                .map(|step| {
                    format!(
                        "{}={}",
                        step["text"].as_str().unwrap(),
                        step["status"].as_str().unwrap()
                    )
                })
                .collect();
            format!("{kind} {}", steps.join(" "))
        }
        "usage" => format!("{kind} {}", event["usedTokens"]),
        "turn_ended" => format!("{kind} {}", field("status")),
        _ => kind,
    }
}

async fn a_resumed_session_skips_replayed_history() {
    let fake = Fake::new("antigravity_resume.ndjson");
    let mut options = fake.options();
    options.resume = Some(SESSION.into());
    options.policy.runtime_mode = RuntimeMode::ApprovalRequired;
    options.mcp_servers = vec![
        json!({"type": "http", "name": "t3-code", "url": "http://127.0.0.1:1/mcp", "headers": []}),
    ];
    options.own_mcp_tools = Some(vanish_acp::OwnMcpTools {
        server: "t3-code".into(),
        tools: ["link_pull_request".to_owned()].into(),
    });
    let (session, mut events) = start(options).await;
    assert_eq!(
        session.info().await.unwrap().current_model(),
        Some("gemini-b")
    );
    session.prompt(text("again")).await.unwrap();
    let seen = events.through("turn_ended").await;
    let summary: Vec<String> = seen.iter().map(describe).collect();
    assert_eq!(
        summary,
        [
            "turn_started",
            "text_delta 1:assistant:1 Back.",
            "text 1:assistant:1 Back.",
            "turn_ended failed",
        ]
    );
    assert_eq!(seen[3]["failure"]["code"], "max_tokens");
    session.close().await;
    fake.check();
}

async fn a_signed_out_agy_says_so() {
    let fake = Fake::new("antigravity_signed_out.ndjson");
    let error = Session::start(fake.options()).await.unwrap_err();
    assert!(matches!(error, Error::AuthRequired(_)), "{error}");
    fake.check();
}

async fn hung(script: &str, timeouts: Timeouts, cancel: bool) -> String {
    let fake = Fake::new(script);
    let mut options = fake.options();
    options.timeouts = timeouts;
    let (session, mut events) = start(options).await;
    session.prompt(text("hang")).await.unwrap();
    events.through("turn_started").await;
    if cancel {
        session.interrupt().await.unwrap();
    }
    let seen = events.through("turn_ended").await;
    fake.check();
    seen.last().unwrap()["failure"]["message"]
        .as_str()
        .unwrap()
        .to_owned()
}

async fn an_unfinished_cancel_stops_the_process() {
    let timeouts = Timeouts {
        cancel: Duration::from_millis(500),
        ..Timeouts::default()
    };
    assert_eq!(
        hung("antigravity_stuck.ndjson", timeouts, true).await,
        "The ACP agent did not finish cancellation. Its process was stopped."
    );
}

async fn a_silent_agent_is_stopped() {
    let timeouts = Timeouts {
        inactivity: Duration::from_millis(500),
        ..Timeouts::default()
    };
    assert_eq!(
        hung("antigravity_silent.ndjson", timeouts, false).await,
        "Antigravity sent nothing for 1 minute, so Vanish stopped the turn and restarted the agent. Send a message to continue."
    );
}

async fn sign_in_passes_link_and_code() {
    let fake = Fake::new("antigravity_logout.ndjson");
    let accounts = fake.folder.path().join("accounts");
    let profile = Profile::create(&accounts, "work", SignIn::Google).unwrap();
    let other = Profile::create(&accounts, "Work", SignIn::Google).unwrap();
    assert_ne!(
        profile.directory().to_string_lossy().to_lowercase(),
        other.directory().to_string_lossy().to_lowercase()
    );
    let program = std::env::current_exe().unwrap();
    let launch = launch(program, fake.environment(), Home::Profile(&profile));
    let login = Login::start(&launch).await.unwrap();
    assert_eq!(login.url(), LINK);
    login.finish(" 4/0code ").await.unwrap();
    let login = Login::start(&launch).await.unwrap();
    assert!(login.finish("4/0wrong").await.is_err());
    // Signing in leaves the profile to agy; only the settings file is ours.
    let data = profile.directory().join("antigravity-acp");
    assert_eq!(std::fs::read_dir(profile.directory()).unwrap().count(), 1);
    assert_eq!(std::fs::read_dir(&data).unwrap().count(), 1);
    assert_eq!(
        settings(&profile),
        json!({"auth": {"type": "oauth-personal"}})
    );
}

fn settings(profile: &Profile) -> Value {
    let path = profile.directory().join("antigravity-acp/settings.json");
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

fn api_key_options(fake: &Fake) -> SessionOptions {
    let key = ApiKey::new(&format!(" {KEY} ")).unwrap();
    let accounts = fake.folder.path().join("accounts");
    let profile = Profile::create(&accounts, "key", SignIn::GeminiApiKey(key)).unwrap();
    assert_eq!(
        settings(&profile),
        json!({"auth": {"type": "gemini-api-key"}})
    );
    let program = std::env::current_exe().unwrap();
    let launch = launch(program, fake.environment(), Home::Profile(&profile));
    for printed in [format!("{profile:?}"), format!("{launch:?}")] {
        assert!(!printed.contains(KEY), "{printed}");
    }
    assert!(
        launch
            .args
            .iter()
            .all(|a| !a.to_string_lossy().contains(KEY))
    );
    SessionOptions::new(launch, fake.workspace())
}

async fn an_api_key_authenticates_through_the_environment() {
    let fake = Fake::new("antigravity_api_key.ndjson");
    let options = api_key_options(&fake);
    let error = Login::start(&options.launch).await.unwrap_err();
    assert!(matches!(error, Error::Invalid(_)), "{error}");
    let (session, _events) = Session::start(options).await.unwrap();
    fake.check();
    drop(session);
}

async fn a_refused_api_key_is_not_repeated() {
    let fake = Fake::new("antigravity_api_key_refused.ndjson");
    let error = Session::start(api_key_options(&fake)).await.unwrap_err();
    let printed = format!("{error} {error:?}");
    assert!(printed.contains("did not accept the sign-in"), "{printed}");
    assert!(!printed.contains(KEY), "{printed}");
    fake.check();
}

async fn agent_platform_project_goes_to_the_settings() {
    let folder = tempfile::tempdir().unwrap();
    let project = |api_key| SignIn::AgentPlatformProject {
        project: "my-project".into(),
        location: "us-central1".into(),
        api_key,
    };
    let key = ApiKey::new(KEY).unwrap();
    for (account, sign_in, variable) in [
        ("adc", project(None), None),
        ("both", project(Some(key.clone())), Some("GOOGLE_API_KEY")),
        (
            "express",
            SignIn::AgentPlatformKey(key),
            Some("GOOGLE_API_KEY"),
        ),
    ] {
        let profile = Profile::create(folder.path(), account, sign_in).unwrap();
        let written = settings(&profile);
        assert_eq!(written["auth"]["type"], "agent-platform");
        assert!(!written.to_string().contains(KEY));
        let expected = if account == "express" {
            Value::Null
        } else {
            json!({"project": "my-project", "location": "us-central1"})
        };
        assert_eq!(written["gcp"], expected, "{account}");
        let launch = launch("agy", Vec::new(), Home::Profile(&profile));
        assert_eq!(launch.auth_method, Some("agent-platform"));
        let value = variable.and_then(|name| launch.env.get(&OsString::from(name)));
        assert_eq!(
            value.cloned(),
            variable.map(|_| OsString::from(KEY)),
            "{account}"
        );
        assert!(!format!("{launch:?}").contains(KEY));
    }
    let blank = SignIn::AgentPlatformProject {
        project: " ".into(),
        location: "us-central1".into(),
        api_key: None,
    };
    assert!(Profile::create(folder.path(), "blank", blank).is_err());
    assert!(ApiKey::new("  ").is_err());
}

async fn sign_out_uses_the_agents_logout() {
    let fake = Fake::new("antigravity_logout.ndjson");
    logout(&fake.options().launch).await.unwrap();
    fake.check();
}
