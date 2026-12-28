//! Runs the client against a fake `agy`: this test binary, started again with a script to follow.
//!
//! `acp_*.ndjson` are recorded transcripts. `antigravity_*.ndjson` are written by hand; no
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
use vanish_acp::{
    Agent, ApiKey, Error, Form, Home, Incoming, Login, Profile, SessionOptions, SignIn,
    answered_option, configured_mcp_servers, launch, logout, read_text_file,
};

/// Generous: the tests run beside builds.
const LIMIT: Duration = Duration::from_secs(120);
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
    let args: Vec<String> = std::env::args().skip(1).collect();
    let runtime = tokio::runtime::Runtime::new().unwrap();
    macro_rules! run {
        ($($test:ident),*) => {
            // How cargo-nextest asks for the tests, and once more for the ignored ones.
            if args.iter().any(|arg| arg == "--list") {
                if !args.iter().any(|arg| arg == "--ignored") {
                    $(println!("{}: test", stringify!($test));)*
                }
                return;
            }
            let wanted = args.iter().find(|arg| !arg.starts_with('-'));
            $(if wanted.is_none_or(|wanted| stringify!($test).contains(wanted.as_str())) {
                runtime.block_on($test());
                println!("test {} ... ok", stringify!($test));
            })*
        };
    }
    run!(
        recorded_forms,
        an_agent_over_pipes,
        a_resumed_session_keeps_its_settings,
        a_signed_out_agy_says_so,
        an_agent_that_does_not_answer_is_given_up,
        sign_in_passes_link_and_code,
        an_api_key_authenticates_through_the_environment,
        a_refused_api_key_is_not_repeated,
        agent_platform_project_goes_to_the_settings,
        servers_of_the_profile_are_known,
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

/// The next message; the fake agent answers at once.
async fn next(agent: &mut Agent) -> Incoming {
    tokio::time::timeout(LIMIT, agent.receive())
        .await
        .expect("no message")
}

/// The id and parameters of the next message, which must be this request.
async fn asked(agent: &mut Agent, expected: &str) -> (Value, Value) {
    loop {
        match next(agent).await {
            Incoming::Request { id, method, params } => {
                assert_eq!(method, expected);
                return (id, params);
            }
            Incoming::Notification { .. } => {}
            other => panic!("expected {expected}, got {other:?}"),
        }
    }
}

async fn answered(agent: &mut Agent, request: i64) -> Result<Value, i64> {
    loop {
        match next(agent).await {
            Incoming::Response { id, result } => {
                assert_eq!(id, request);
                return result.map_err(|error| error.code);
            }
            Incoming::Notification { .. } => {}
            other => panic!("expected an answer, got {other:?}"),
        }
    }
}

fn prompt(agent: &mut Agent, session: &str, text: &str) -> i64 {
    let blocks = [json!({"type": "text", "text": text})];
    agent
        .request(
            "session/prompt",
            json!({"sessionId": session, "prompt": blocks}),
        )
        .unwrap()
}

async fn recorded_form(script: &str, answers: Value) {
    let fake = Fake::new(script);
    let text = std::fs::read_to_string(&fake.script)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .find(|step| step["frame"]["method"] == "session/prompt")
        .unwrap()["frame"]["params"]["prompt"][0]["text"]
        .as_str()
        .unwrap()
        .to_owned();
    let (mut agent, info) = Agent::start(&fake.options()).await.unwrap();
    let turn = prompt(&mut agent, &info.session_id, &text);
    let (id, params) = asked(&mut agent, "elicitation/create").await;
    let message = params["message"].as_str().unwrap();
    let form = Form::parse_antigravity(&params["requestedSchema"], message).unwrap();
    let response = form.respond(&serde_json::from_value(answers).unwrap());
    agent.respond(&id, response).unwrap();
    let end = answered(&mut agent, turn).await.unwrap();
    assert_eq!(end["stopReason"], "end_turn");
    agent.stop().await;
    fake.check();
}

async fn recorded_forms() {
    recorded_form(
        "acp_elicitation.ndjson",
        json!({"schema_vs_ui_flexibility": "Strict schemas (Recommended)"}),
    )
    .await;
    recorded_form(
        "acp_titled_multiselect.ndjson",
        json!({"fixture_areas": ["ui", "schemas"]}),
    )
    .await;
}

async fn an_agent_over_pipes() {
    let fake = Fake::new("antigravity_turns.ndjson");
    let mut options = fake.options();
    options.system_prompt_append = Some("Be brief.".into());
    let (mut agent, mut info) = Agent::start(&options).await.unwrap();
    assert_eq!(info.session_id, SESSION);
    assert_eq!(info.version(), Some([1, 5, 30]));
    assert!(!info.can_fork());
    assert_eq!(info.current_model(), Some("gemini-a"));
    assert_eq!(info.models().len(), 2);
    for (option, value) in [("model", "gemini-b"), ("mode", "default")] {
        let params = json!({"sessionId": SESSION, "configId": option, "value": value});
        let request = agent.request("session/set_config_option", params).unwrap();
        info.config_options = answered(&mut agent, request).await.unwrap()["configOptions"].clone();
    }
    assert_eq!(info.current_model(), Some("gemini-b"));
    assert_eq!(info.current_mode().1, Some("default"));

    let chosen = |id: &str| json!({"outcome": {"outcome": "selected", "optionId": id}});
    let turn = prompt(&mut agent, SESSION, "run the checks");
    let (id, _) = asked(&mut agent, "session/request_permission").await;
    agent.respond(&id, chosen("once")).unwrap();
    for _ in 0..2 {
        let (id, params) = asked(&mut agent, "fs/read_text_file").await;
        match read_text_file(params, fake.workspace(), Vec::new()).await {
            Ok(content) => agent.respond(&id, content).unwrap(),
            Err((code, message)) => agent.respond_error(&id, code, &message).unwrap(),
        }
    }
    let (id, _) = asked(&mut agent, "terminal/create").await;
    agent
        .respond_error(&id, -32601, "Method not found")
        .unwrap();
    let (id, params) = asked(&mut agent, "session/request_permission").await;
    let option = answered_option(&params, &json!("Needs review")).unwrap();
    agent.respond(&id, chosen(&option)).unwrap();
    let end = answered(&mut agent, turn).await.unwrap();
    assert_eq!(end["usage"]["totalTokens"], 30);

    let turn = prompt(&mut agent, SESSION, "wait for me");
    let (id, _) = asked(&mut agent, "session/request_permission").await;
    let cancelled = json!({"outcome": {"outcome": "cancelled"}});
    agent.respond(&id, cancelled).unwrap();
    agent
        .notify("session/cancel", json!({"sessionId": SESSION}))
        .unwrap();
    let end = answered(&mut agent, turn).await.unwrap();
    assert_eq!(end["stopReason"], "cancelled");

    let turn = prompt(&mut agent, SESSION, "one more");
    assert_eq!(answered(&mut agent, turn).await, Err(-32000));

    prompt(&mut agent, SESSION, "and crash");
    loop {
        match next(&mut agent).await {
            Incoming::Notification { .. } => {}
            Incoming::Closed(reason) => {
                assert_eq!(reason, None);
                break;
            }
            other => panic!("unexpected {other:?}"),
        }
    }
    // Its output ends a moment before the program does.
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(agent.stop().await, Some(7));
    fake.check();
}

async fn a_resumed_session_keeps_its_settings() {
    let fake = Fake::new("antigravity_resume.ndjson");
    let mut options = fake.options();
    options.resume = Some(SESSION.into());
    options.mcp_servers = vec![
        json!({"type": "http", "name": "vanish", "url": "http://127.0.0.1:1/mcp", "headers": []}),
    ];
    options.own_mcp_tools = Some(vanish_acp::OwnMcpTools {
        server: "vanish".into(),
        tools: ["link_pull_request".to_owned()].into(),
    });
    let gates = fake.folder.path().join("gates");
    options.launch.gates = Some(gates.clone());
    let (mut agent, info) = Agent::start(&options).await.unwrap();
    let count = || std::fs::read_dir(&gates).unwrap().count();
    assert_eq!(count(), 1);
    assert_eq!(info.session_id, SESSION);
    // Reported before the session was there.
    assert_eq!(info.current_model(), Some("gemini-b"));
    let turn = prompt(&mut agent, SESSION, "again");
    let end = answered(&mut agent, turn).await.unwrap();
    assert_eq!(end["stopReason"], "max_tokens");
    agent.stop().await;
    assert_eq!(count(), 0);
    fake.check();
}

async fn a_signed_out_agy_says_so() {
    let fake = Fake::new("antigravity_signed_out.ndjson");
    let error = Agent::start(&fake.options()).await.unwrap_err();
    assert!(matches!(error, Error::AuthRequired(_)), "{error}");
    fake.check();
}

async fn an_agent_that_does_not_answer_is_given_up() {
    let fake = Fake::new("antigravity_silent.ndjson");
    let mut options = fake.options();
    options.startup = Duration::from_secs(2);
    let error = Agent::start(&options).await.unwrap_err();
    assert!(matches!(error, Error::Timeout("session/new")), "{error}");
    fake.check();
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
    let (agent, _) = Agent::start(&options).await.unwrap();
    agent.stop().await;
    fake.check();
}

async fn a_refused_api_key_is_not_repeated() {
    let fake = Fake::new("antigravity_api_key_refused.ndjson");
    let error = Agent::start(&api_key_options(&fake)).await.unwrap_err();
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

async fn servers_of_the_profile_are_known() {
    let folder = tempfile::tempdir().unwrap();
    let profile = Profile::create(folder.path(), "mcp", SignIn::Google).unwrap();
    let launch = launch("agy", Vec::new(), Home::Profile(&profile));
    assert!(configured_mcp_servers(&launch).is_empty());
    let config = profile.directory().join("config");
    std::fs::create_dir_all(&config).unwrap();
    let servers = r#"{"mcpServers": {"docs": {"serverUrl": "http://127.0.0.1:1"},
        "off": {"command": "x", "disabled": true}}}"#;
    std::fs::write(config.join("mcp_config.json"), servers).unwrap();
    assert_eq!(configured_mcp_servers(&launch), ["docs".to_owned()].into());
}

async fn sign_out_uses_the_agents_logout() {
    let fake = Fake::new("antigravity_logout.ndjson");
    logout(&fake.options().launch).await.unwrap();
    fake.check();
}
