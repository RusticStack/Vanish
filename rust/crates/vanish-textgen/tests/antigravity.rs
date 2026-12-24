//! Short texts from a fake `agy`: what it is told, and that anything but plain text ends the run.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "tests"
)]

mod common;

use std::path::Path;
use std::sync::atomic::Ordering;
use std::time::Duration;

use common::{Scene, account, script, selection, settings};
use serde_json::{Value, json};
use vanish_acp::Home;
use vanish_textgen::{Antigravity, BranchSubject, Error, Origin, Program, TitleSubject};

const SESSION: &str = "11111111-2222-4333-8444-555555555555";

fn choice(id: &str, category: &str, current: &str, values: &[&str]) -> Value {
    let values: Vec<Value> = values
        .iter()
        .map(|value| json!({"value": value, "name": value}))
        .collect();
    json!({
        "id": id, "name": id, "category": category, "type": "select",
        "currentValue": current, "options": values,
    })
}

fn options() -> Value {
    json!([
        choice("mode", "mode", "yolo", &["default", "auto_edit", "yolo"]),
        choice(
            "model",
            "model",
            "gemini-4-pro",
            &["gemini-4-pro", "gemini-3.8-flash", "gemini-3.8"]
        ),
        choice("thinking", "thought_level", "low", &["low", "high"]),
    ])
}

fn scene_with(plan: &Value, model: &str, saved: &Value, default_model: Option<&str>) -> Scene {
    let mut plan = plan.clone();
    if plan.get("options").is_none() {
        plan["options"] = options();
    }
    let settings = settings(json!({
        "textGenerationModelSelection": selection("antigravity", model, saved),
        "providerInstances": {"antigravity": {"driver": "antigravity", "enabled": true}},
        "branchNamePrefix": "me",
    }));
    let accounts = vec![account("antigravity", json!({}))];
    Scene::new(&plan, settings, accounts, |folder| {
        let mut env: Vec<_> = std::env::vars_os().collect();
        env.push(("VANISH_FAKE".into(), folder.into()));
        let settings = folder.join("profile");
        let home = Home::Shared {
            gemini_dir: &settings,
            app_data_dir: "antigravity-acp",
        };
        Program::Antigravity(Antigravity {
            launch: vanish_acp::launch(script(folder, "agy", "agy.mjs"), env, home),
            settings,
            data: folder.join("profile/antigravity-acp"),
            default_model: default_model.map(str::to_owned),
        })
    })
}

fn scene(plan: &Value) -> Scene {
    scene_with(plan, "antigravity-default", &json!({}), None)
}

async fn title(scene: &Scene) -> Result<String, String> {
    let cwd = scene.project();
    let origin = Origin {
        cwd: &cwd,
        project: None,
        chat: None,
    };
    let subject = TitleSubject {
        project_title: None,
        message: "Fix the login",
        attachments: &[],
        previous_title: None,
        fork_source: None,
    };
    let title = scene.texts.thread_title(origin, &subject).await;
    title.map_err(|error: Error| error.detail)
}

fn frames(scene: &Scene) -> Vec<Value> {
    let frames = std::fs::read_to_string(scene.folder.path().join("frames.jsonl"));
    frames
        .unwrap_or_default()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

fn files(root: &Path) -> Vec<String> {
    let mut found = Vec::new();
    let mut folders = vec![root.to_owned()];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(folder).into_iter().flatten() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                folders.push(path);
            } else {
                found.push(path.file_name().unwrap().to_string_lossy().into_owned());
            }
        }
    }
    found
}

#[tokio::test(flavor = "multi_thread")]
async fn an_answer_in_text_becomes_a_title() {
    let scene = scene(&json!({"says": ["Sure:\n```json\n{\"title\":", "\"Fix login\"}\n```"]}));
    assert_eq!(title(&scene).await.unwrap(), "Fix login");

    let frames = frames(&scene);
    let methods: Vec<&str> = frames.iter().filter_map(|f| f["method"].as_str()).collect();
    assert_eq!(
        methods,
        [
            "initialize",
            "session/new",
            "session/set_config_option",
            "session/prompt"
        ]
    );
    let reads = &frames[0]["params"]["clientCapabilities"]["fs"]["readTextFile"];
    assert_eq!(*reads, false);
    let started = &frames[1]["params"];
    assert_eq!(started["mcpServers"], json!([]));
    let cwd = Path::new(started["cwd"].as_str().unwrap());
    assert!(!cwd.starts_with(scene.folder.path()));
    assert!(!cwd.exists());
    assert_eq!(frames[2]["params"]["configId"], "mode");
    assert_eq!(frames[2]["params"]["value"], "default");
    let prompt = frames[3]["params"]["prompt"][0]["text"].as_str().unwrap();
    assert!(prompt.starts_with("Use only the input below. Do not use tools, read or write files, run commands, or ask questions.\nReturn only the requested JSON object.\n\nGenerate a title"));
    assert!(prompt.ends_with("Fix the login"));

    assert_eq!(files(&scene.folder.path().join("profile")), [""; 0]);
    assert!(!scene.fakes.held.load(Ordering::SeqCst));
}

fn configured(scene: &Scene) -> Vec<(String, String)> {
    let mut configured = Vec::new();
    for frame in frames(scene) {
        let (id, value) = (&frame["params"]["configId"], &frame["params"]["value"]);
        if let (Some(id), Some(value)) = (id.as_str(), value.as_str())
            && id != "mode"
        {
            configured.push((id.to_owned(), value.to_owned()));
        }
    }
    configured
}

#[tokio::test(flavor = "multi_thread")]
async fn the_model_and_its_thinking_level_are_selected() {
    let plan = json!({"says": ["{\"title\":\"T\"}"]});
    let chosen = async |model: &str, saved: Value, default_model| {
        let scene = scene_with(&plan, model, &saved, default_model);
        title(&scene).await.unwrap();
        configured(&scene)
    };
    let pair = |id: &str, value: &str| (id.to_owned(), value.to_owned());

    let none = json!({});
    assert_eq!(
        chosen("antigravity-default", none.clone(), Some("gemini-4-pro")).await,
        []
    );
    assert_eq!(
        chosen("antigravity-default", none, Some("gemini-3.8-flash")).await,
        [pair("model", "gemini-3.8-flash")]
    );
    // An older name: the longest family it starts with.
    assert_eq!(
        chosen("gemini-3.8-flash-high", json!({"thinking": "high"}), None).await,
        [pair("model", "gemini-3.8-flash"), pair("thinking", "high")]
    );
    // A level this account no longer has.
    assert_eq!(
        chosen("gemini-3.8", json!({"thinking": "extreme"}), None).await,
        [pair("model", "gemini-3.8")]
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn anything_but_text_ends_the_run() {
    let tool = json!({"sessionUpdate": "tool_call", "toolCallId": "t", "title": "Read files", "status": "in_progress"});
    let permission = json!({
        "toolCall": {"toolCallId": "t", "kind": "execute", "title": "Run"},
        "options": [{"optionId": "1", "name": "Allow", "kind": "allow_once"}],
    });
    let question = json!({
        "toolCall": {"toolCallId": "interaction_1", "kind": "other", "title": "Which?"},
        "options": [
            {"optionId": "1", "name": "A", "kind": "allow_once"},
            {"optionId": "2", "name": "B", "kind": "allow_once"},
        ],
    });
    let says = json!(["{\"title\":\"T\"}"]);
    for (plan, expected) in [
        (
            json!({"updates": [tool]}),
            "Antigravity attempted tool work during text generation.",
        ),
        (
            json!({"asks": permission}),
            "Antigravity text generation requested a tool permission or user input.",
        ),
        (
            json!({"asks": question}),
            "Antigravity text generation requested user input.",
        ),
        (
            json!({"says": says, "writes": ["notes.md"]}),
            "Antigravity wrote files during text generation.",
        ),
        (
            json!({"says": says, "writes": [".agents/skills/x/SKILL.md"]}),
            "Antigravity wrote files during text generation.",
        ),
        (
            json!({"says": says, "id": "../../other"}),
            "Antigravity returned an invalid text helper session ID.",
        ),
        (
            json!({"says": ["x".repeat(64_001), "x".repeat(64_000)]}),
            "Antigravity text generation exceeded the output limit.",
        ),
        (
            json!({"says": says, "stop": "cancelled"}),
            "Antigravity text generation was cancelled.",
        ),
        (
            json!({"error": {"code": -32603, "message": "no"}}),
            "Antigravity text generation failed.",
        ),
        (
            json!({"signedOut": true}),
            "Sign in to Antigravity in Settings before you continue.",
        ),
        (
            json!({"says": [" \n"]}),
            "Antigravity returned empty text generation output.",
        ),
        (
            json!({"says": ["no JSON"]}),
            "Antigravity returned invalid structured output.",
        ),
        (
            json!({"says": ["{\"name\":1}"]}),
            "Antigravity returned invalid structured output.",
        ),
    ] {
        let scene = scene(&plan);
        let error = title(&scene).await.unwrap_err();
        assert_eq!(error, expected);
        if plan.get("id").is_none() {
            let left = files(&scene.folder.path().join("profile"));
            assert_eq!(left, [""; 0], "{expected}");
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_file_is_not_read_for_the_agent() {
    let plan = json!({"reads": "secret.txt", "says": ["{\"title\":\"T\"}"]});
    let scene = scene(&plan);
    assert_eq!(title(&scene).await.unwrap(), "T");
    let refused = frames(&scene).last().unwrap()["error"]["code"].clone();
    assert_eq!(refused, -32601);
}

#[tokio::test(flavor = "multi_thread")]
async fn only_profiles_without_hooks_and_servers_are_used() {
    let says = json!({"says": ["{\"title\":\"T\"}"]});
    let refusal = "Antigravity text generation is unavailable for profiles with global hooks or MCP configuration. Select another system model.";
    for (name, text, is_used) in [
        ("hooks.json", "{}", true),
        ("hooks.json", " \n", true),
        ("hooks.json", "{\"hooks\":{}}", true),
        ("hooks.json", "{\"hooks\":{\"start\":[]}}", false),
        ("hooks.json", "{\"other\":1}", false),
        ("hooks.json", "[]", false),
        ("hooks.json", "{", false),
        ("mcp_config.json", "{\"mcpServers\":{}}", true),
        ("mcp_config.json", "{\"mcpServers\":{\"a\":{}}}", false),
    ] {
        let scene = scene(&says);
        let config = scene.folder.path().join("profile/config");
        std::fs::create_dir_all(&config).unwrap();
        std::fs::write(config.join(name), text).unwrap();
        let expected = if is_used { Ok("T") } else { Err(refusal) };
        let made = title(&scene).await;
        assert_eq!(
            made.as_deref().map_err(String::as_str),
            expected,
            "{name} {text}"
        );
        assert_eq!(frames(&scene).is_empty(), !is_used);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_chat_of_the_user_with_the_same_id_is_kept() {
    let scene = scene(&json!({"says": ["{\"title\":\"T\"}"]}));
    let chats = scene
        .folder
        .path()
        .join("profile/antigravity-acp/conversations");
    std::fs::create_dir_all(&chats).unwrap();
    std::fs::write(chats.join(format!("{SESSION}.db")), "mine").unwrap();
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert_eq!(title(&scene).await.unwrap(), "T");
    assert!(chats.join(format!("{SESSION}.db")).exists());
    assert_eq!(files(&scene.folder.path().join("profile")).len(), 5);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_branch_name_waits_twenty_seconds_for_the_answer() {
    let scene = scene(&json!({"hangs": true}));
    let cwd = scene.project();
    let origin = Origin {
        cwd: &cwd,
        project: None,
        chat: None,
    };
    let subject = BranchSubject {
        message: "Fix the login",
        attachments: &[],
        chosen_title: None,
    };
    let started = std::time::Instant::now();
    let error = scene.texts.branch_name(origin, &subject).await.unwrap_err();
    assert_eq!(error.detail, "Timed out after 20 seconds.");
    assert!(started.elapsed() >= Duration::from_secs(20));
    assert_eq!(files(&scene.folder.path().join("profile")), [""; 0]);
    assert!(!scene.fakes.held.load(Ordering::SeqCst));
}
