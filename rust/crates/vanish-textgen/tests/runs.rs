//! How `claude` and `codex` are started, and what becomes of their answers, against the recorded
//! runs (`fixtures/runs.json.gz`).
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "tests"
)]

mod common;

use std::io::Read as _;
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::time::Duration;

use common::{Scene, account, claude, codex, selection, settings};
use serde_json::{Value, json};
use vanish_contracts::ChatAttachment;
use vanish_textgen::{Attachment, BranchSubject, Changes, Error, Origin, Program, TitleSubject};

const PNG: [u8; 11] = [0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 1, 2, 3];

fn recorded(vendor: &str) -> Vec<Value> {
    let packed = include_bytes!("fixtures/runs.json.gz");
    let mut text = String::new();
    flate2::read::GzDecoder::new(&packed[..])
        .read_to_string(&mut text)
        .unwrap();
    let mut recorded: Value = serde_json::from_str(&text).unwrap();
    serde_json::from_value(recorded[vendor].take()).unwrap()
}

fn origin(cwd: &std::path::Path) -> Origin<'_> {
    Origin {
        cwd,
        project: None,
        chat: None,
    }
}

/// The recorded request, and its answer as the recording has it.
async fn ask(scene: &Scene, case: &Value, attachments: &[Attachment]) -> Value {
    let input = &case["input"];
    let cwd = scene.project();
    let answer = |result: Result<Value, Error>| {
        result.unwrap_or_else(|error| json!({"error": error.detail}))
    };
    match case["operation"].as_str().unwrap() {
        "generateCommitMessage" => {
            let changes = Changes {
                branch: input["branch"].as_str(),
                staged_summary: input["stagedSummary"].as_str().unwrap(),
                staged_patch: input["stagedPatch"].as_str().unwrap(),
                with_branch: false,
            };
            let message = scene.texts.commit_message(origin(&cwd), &changes).await;
            answer(message.map(|m| json!({"subject": m.subject, "body": m.body})))
        }
        "generateBranchName" => {
            let subject = BranchSubject {
                message: input["message"].as_str().unwrap(),
                attachments,
            };
            let name = scene.texts.branch_name(origin(&cwd), &subject).await;
            answer(name.map(|branch| json!({"branch": branch})))
        }
        "generateThreadTitle" => {
            let subject = TitleSubject {
                project_title: None,
                message: input["message"].as_str().unwrap(),
                attachments,
                previous_title: None,
                fork_source: None,
            };
            let title = scene.texts.thread_title(origin(&cwd), &subject).await;
            answer(title.map(|title| json!({"title": title})))
        }
        other => panic!("{other}"),
    }
}

async fn compare(vendor: &str, driver: &str) {
    let files = tempfile::tempdir().unwrap();
    let image: PathBuf = files.path().join("shot.webp");
    std::fs::write(&image, PNG).unwrap();
    for (index, case) in recorded(vendor).iter().enumerate() {
        let chosen = selection(driver, case["model"].as_str().unwrap(), &case["options"]);
        let settings = settings(json!({
            "textGenerationModelSelection": chosen,
            "branchNamePrefix": "me",
            "sourceControlWritingStyle": {"mode": "custom", "customInstructions": ""},
        }));
        let mut fields = json!({"version": case["version"]});
        for field in ["models", "installedVersion"] {
            if let Some(value) = case.get(field) {
                fields[field] = value.clone();
            }
        }
        let accounts = vec![account(driver, fields)];
        let user_arguments = case["settings"]["launchArgs"].as_str().unwrap_or_default();
        let scene = Scene::new(&case["plan"], settings, accounts, |folder| {
            if vendor == "codex" {
                let mut launch = codex(folder);
                launch.launch_args = user_arguments.to_owned();
                return Program::Codex(launch);
            }
            let mut claude = claude(folder, case["model"].as_str().unwrap());
            if let Some(effort) = case["options"]["effort"].as_str() {
                claude.effort = Some(effort.to_owned());
            }
            if user_arguments.starts_with("--settings") {
                let settings = user_arguments.split('\'').nth(1).unwrap();
                claude.settings = serde_json::from_str(settings).unwrap();
            }
            Program::Claude(claude)
        });
        let attachments: Vec<Attachment> = case["input"]["attachments"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|a| {
                let a: ChatAttachment = serde_json::from_value(a.clone()).unwrap();
                Attachment::new(&a, Some(image.clone()))
            })
            .collect();
        for expected in case["outputs"].as_array().unwrap() {
            let ours = ask(&scene, case, &attachments).await;
            assert_eq!(ours, *expected, "{vendor} {index}");
        }
        let mut calls = scene.calls(Some(&image));
        for call in &mut calls {
            // The recording's folder for titles had another name.
            if call["cwd"] == "titles" {
                call["cwd"] = "claude-title".into();
            }
        }
        assert_eq!(calls.len(), case["calls"].as_array().unwrap().len());
        for (ours, expected) in calls.iter().zip(case["calls"].as_array().unwrap()) {
            assert_eq!(ours, expected, "{vendor} {index}");
        }
        assert!(!scene.fakes.held.load(Ordering::SeqCst));
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn claude_is_asked_as_before() {
    compare("claude", "claudeAgent").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn codex_is_asked_as_before() {
    compare("codex", "codex").await;
}

fn title(message: &str) -> TitleSubject<'_> {
    TitleSubject {
        project_title: None,
        message,
        attachments: &[],
        previous_title: None,
        fork_source: None,
    }
}

fn answers(value: &Value) -> Value {
    json!([{"stdout": json!({"type": "result", "structured_output": value}).to_string()}])
}

fn claude_scene(
    plan: &Value,
    changes: Value,
    accounts: Vec<vanish_contracts::ServerProvider>,
) -> Scene {
    let mut all = json!({
        "textGenerationModelSelection": {"instanceId": "claudeAgent", "model": "claude-haiku-5-5"},
    });
    all.as_object_mut()
        .unwrap()
        .extend(changes.as_object().unwrap().clone());
    Scene::new(plan, settings(all), accounts, |folder| {
        Program::Claude(claude(folder, "claude-haiku-5-5"))
    })
}

fn is_alive(pid: u64) -> bool {
    let probe =
        format!("try{{process.kill({pid},0)}}catch(e){{process.exit(e.code==='EPERM'?0:1)}}");
    std::process::Command::new("node")
        .args(["-e", &probe])
        .status()
        .unwrap()
        .success()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_caller_who_leaves_ends_the_program_and_its_helpers() {
    let plan = json!([{"hangs": true}]);
    let scene = claude_scene(&plan, json!({}), vec![account("claudeAgent", json!({}))]);
    let cwd = scene.project();
    let pids = scene.folder.path().join("pids.json");
    let subject = title("Fix the login");
    tokio::select! {
        title = scene.texts.thread_title(origin(&cwd), &subject) => panic!("{title:?}"),
        () = async {
            while std::fs::read(&pids).map_or(true, |text| text.is_empty()) {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        } => {}
    }
    // The account's program stays held until nothing of it runs.
    while scene.fakes.held.load(Ordering::SeqCst) {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let pids: Vec<u64> = serde_json::from_slice(&std::fs::read(&pids).unwrap()).unwrap();
    assert_eq!(pids.len(), 2);
    assert!(pids.into_iter().all(|pid| !is_alive(pid)));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_linked_pull_request_gives_the_title_its_subject() {
    let plan = answers(&json!({"title": "Queue rework"}));
    let scene = claude_scene(&plan, json!({}), vec![account("claudeAgent", json!({}))]);
    let github = json!({"title": "Rework the queue", "body": "Because it stalls."});
    std::fs::write(scene.folder.path().join("github.json"), github.to_string()).unwrap();
    let cwd = scene.project();
    let subject = title("Review https://github.com/o/r/pull/7 please");
    let made = scene.texts.thread_title(origin(&cwd), &subject).await;
    assert_eq!(made.unwrap(), "Queue rework");
    let asked = &scene.calls(None)[0]["stdin"];
    assert!(asked.as_str().unwrap().contains("Rework the queue"));
    assert!(asked.as_str().unwrap().contains("Because it stalls."));
    let requests = std::fs::read_to_string(scene.folder.path().join("gh.jsonl")).unwrap();
    assert_eq!(requests.lines().count(), 1);
    assert!(requests.contains("repos/o/r/issues/7"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_commit_message_follows_the_repository() {
    let plan = answers(&json!({"subject": "Add it", "body": "", "branch": "Add It"}));
    let changes = json!({
        "sourceControlWritingStyle": {"mode": "repo_conventions", "customInstructions": "unused"},
    });
    let scene = claude_scene(&plan, changes, vec![account("claudeAgent", json!({}))]);
    let cwd = scene.project();
    let git = |args: &[&str]| {
        let identity = ["-c", "user.name=T", "-c", "user.email=t@example.com"];
        let done = std::process::Command::new("git")
            .args(identity)
            .args(args)
            .current_dir(&cwd)
            .status();
        assert!(done.unwrap().success(), "{args:?}");
    };
    git(&["init", "--quiet"]);
    for subject in ["core: first", "docs: second"] {
        git(&[
            "commit",
            "--quiet",
            "--allow-empty",
            "--no-gpg-sign",
            "-m",
            subject,
        ]);
    }
    std::fs::write(cwd.join("AGENTS.md"), "Be brief.\n").unwrap();
    let ask = async || {
        let changes = Changes {
            branch: Some("main"),
            staged_summary: "M a",
            staged_patch: "diff",
            with_branch: true,
        };
        scene
            .texts
            .commit_message(origin(&cwd), &changes)
            .await
            .unwrap()
    };
    let message = ask().await;
    assert_eq!(message.branch.as_deref(), Some("feature/add-it"));
    assert!(!message.conventional_commits);

    std::fs::write(cwd.join("CLAUDE.md"), "Be brief.\n").unwrap();
    ask().await;
    std::fs::write(cwd.join("CLAUDE.md"), "Mention tests.").unwrap();
    ask().await;
    std::fs::write(cwd.join("AGENTS.md"), "x".repeat(20_001)).unwrap();
    ask().await;

    let subjects = "Follow the repository's established commit message style when examples are available.\n\nRecent commit subjects from this repository:\ndocs: second\ncore: first\n\n";
    let expected = [
        format!("{subjects}Local AGENTS.md:\nBe brief.\n\n"),
        // The copy is not sent twice.
        format!("{subjects}Local AGENTS.md:\nBe brief.\n\n"),
        format!("{subjects}Local AGENTS.md:\nBe brief.\n\nLocal CLAUDE.md:\nMention tests.\n\n"),
        format!("{subjects}Local CLAUDE.md:\nMention tests.\n\n"),
    ];
    for (call, expected) in scene.calls(None).iter().zip(expected) {
        let asked = call["stdin"].as_str().unwrap();
        assert!(asked.contains(&expected), "{asked}");
    }
}

fn full(id: &str) -> Value {
    json!({"usageLimits": {"checkedAt": "2026-01-01T00:00:00.000Z", "windows": [
        {"id": id, "label": "Limit", "usedPercent": 100},
    ]}})
}

const NOBODY_FOR_A_TITLE: &str = "Only Claude Code and Codex can write a title. Turn one on in Settings → Providers, or choose its model in Settings → Threads → Text generation model.";

/// Who answers a title when the user's choice is `claude-haiku-5-5` of `claudeAgent`.
async fn asked(
    chat: Option<Value>,
    changes: Value,
    accounts: Vec<vanish_contracts::ServerProvider>,
) -> Result<String, String> {
    let scene = claude_scene(&answers(&json!({"title": "T"})), changes, accounts);
    let chat = chat.map(|chat| serde_json::from_value(chat).unwrap());
    let cwd = scene.project();
    let origin = Origin {
        chat: chat.as_ref(),
        ..origin(&cwd)
    };
    let made = scene.texts.thread_title(origin, &title("Hello")).await;
    let opened = scene.fakes.opened.lock().unwrap();
    made.map_err(|error| error.detail)?;
    let [chosen] = opened.as_slice() else {
        panic!("{opened:?}");
    };
    Ok(format!("{} {}", chosen.instance_id.as_str(), chosen.model))
}

#[tokio::test(flavor = "multi_thread")]
async fn only_the_chats_own_account_stands_in() {
    let codex = || account("codex", json!({}));
    let sol = || Some(json!({"instanceId": "codex", "model": "gpt-6-sol"}));
    let chosen = Ok("claudeAgent claude-haiku-5-5".to_owned());
    let nobody = Err(NOBODY_FOR_A_TITLE.to_owned());

    let ready = account("claudeAgent", json!({}));
    assert_eq!(asked(sol(), json!({}), vec![ready, codex()]).await, chosen);

    // A used-up limit moves nothing to another account.
    let used_up = account("claudeAgent", full("five_hour"));
    assert_eq!(
        asked(sol(), json!({}), vec![used_up, codex()]).await,
        chosen
    );
    // The one of another model stops nothing.
    let used_up = account("claudeAgent", full("seven_day_opus"));
    assert_eq!(
        asked(sol(), json!({}), vec![used_up, codex()]).await,
        chosen
    );

    let off = || account("claudeAgent", json!({"enabled": false}));
    let cheap = Ok("codex gpt-6-luna".to_owned());
    assert_eq!(asked(sol(), json!({}), vec![off(), codex()]).await, cheap);
    // Another account the chat does not use is left alone.
    assert_eq!(asked(None, json!({}), vec![off(), codex()]).await, nobody);
    let default = json!({"defaultModelSelection": {"instanceId": "codex", "model": "gpt-6-sol"}});
    assert_eq!(asked(None, default, vec![off(), codex()]).await, cheap);

    // A signed-out program is asked, and says so, when nothing else is the user's choice.
    let signed_out = || {
        account(
            "claudeAgent",
            json!({"status": "error", "auth": {"status": "unauthenticated"}}),
        )
    };
    assert_eq!(
        asked(sol(), json!({}), vec![signed_out(), codex()]).await,
        cheap
    );
    assert_eq!(
        asked(None, json!({}), vec![signed_out(), codex()]).await,
        chosen
    );
}

/// The original has Antigravity write texts too. Google's terms allow its program in a chat, but
/// not as a model behind other software, so a choice of it counts like an account that is off.
#[tokio::test(flavor = "multi_thread")]
async fn agents_for_chats_only_never_write_titles_or_commits() {
    for driver in ["antigravity", "devin", "grok"] {
        check_chat_account(driver).await;
    }
}

async fn check_chat_account(driver: &str) {
    let selected = || json!({"instanceId": driver, "model": "any"});
    let chosen = || {
        json!({
            "textGenerationModelSelection": selected(),
            "sourceControlWriterModelSelection": selected(),
            "defaultModelSelection": selected(),
            "providerInstances": {(driver): {"driver": driver, "enabled": true}},
        })
    };
    let accounts = || vec![account(driver, json!({})), account("codex", json!({}))];
    let nobody = Err(NOBODY_FOR_A_TITLE.to_owned());
    assert_eq!(asked(Some(selected()), chosen(), accounts()).await, nobody);
    assert_eq!(asked(None, chosen(), accounts()).await, nobody);
    let sol = json!({"instanceId": "codex", "model": "gpt-6-sol"});
    let cheap = Ok("codex gpt-6-luna".to_owned());
    assert_eq!(asked(Some(sol), chosen(), accounts()).await, cheap);

    // Nor does it stand in for the account that is off.
    let mut off = chosen();
    off["textGenerationModelSelection"] = json!({"instanceId": "claudeAgent", "model": "any"});
    assert_eq!(asked(Some(selected()), off, accounts()).await, nobody);

    let scene = claude_scene(&json!([]), chosen(), accounts());
    let cwd = scene.project();
    let changes = Changes {
        branch: None,
        staged_summary: "M a.txt",
        staged_patch: "+a",
        with_branch: false,
    };
    let refused = scene.texts.commit_message(origin(&cwd), &changes).await;
    let refused = refused.unwrap_err().detail;
    assert!(
        refused.starts_with("Only Claude Code and Codex can write a commit message."),
        "{refused}"
    );
    assert!(scene.fakes.opened.lock().unwrap().is_empty());
}
