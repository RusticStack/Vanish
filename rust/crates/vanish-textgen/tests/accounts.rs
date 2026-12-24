//! The accounts of the settings as the programs they stand for. Nothing is started.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "tests"
)]

mod common;

use std::sync::Arc;
use std::time::Duration;

use common::{script, selection};
use serde_json::json;
use vanish_claude::WorkerConfig;
use vanish_http::secrets::SecretStore;
use vanish_providers::registry::{Options, Providers};
use vanish_settings::settings::Settings;
use vanish_textgen::{Accounts as _, Program, ServerAccounts};

#[tokio::test]
async fn an_account_opens_as_its_own_program() {
    let folder = tempfile::tempdir().unwrap();
    let path = |name: &str| {
        let path = folder.path().join(name);
        std::fs::create_dir_all(&path).unwrap();
        path
    };
    let (home, project) = (path("home"), path("project"));
    let claude = script(folder.path(), "claude", "vendor.mjs");
    let codex = script(folder.path(), "codex", "vendor.mjs");
    let agy = script(folder.path(), "agy", "agy.mjs");
    let settings = json!({"providerInstances": {
        "claudeAgent": {
            "driver": "claudeAgent",
            "environment": [{"name": "TEAM", "value": "blue", "sensitive": false}],
            "config": {
                "binaryPath": claude,
                "launchArgs": "--settings '{\"language\":\"french\"}'",
            },
        },
        "work": {"driver": "codex", "config": {"binaryPath": codex}},
        "antigravity": {"driver": "antigravity", "enabled": true, "config": {"binaryPath": agy}},
    }});
    let settings_path = folder.path().join("settings.json");
    std::fs::write(&settings_path, settings.to_string()).unwrap();
    let secrets = SecretStore::open(path("secrets")).unwrap();
    let settings = Arc::new(Settings::new(settings_path, secrets));

    let home_text = home.to_string_lossy().into_owned();
    let env = ["HOME", "USERPROFILE", "LOCALAPPDATA", "PATH"]
        .map(|name| (name.to_owned(), home_text.clone()))
        .into_iter()
        .collect();
    let worker = WorkerConfig {
        runtime: "node".into(),
        runtime_args: Vec::new(),
        script: "worker.mjs".into(),
        idle_timeout: Duration::from_secs(1),
    };
    let options = Options {
        claude: vanish_claude::Claude::new(worker),
        env,
        folder: home,
        cache: path("cache"),
        profiles: path("profiles"),
        plans: path("plans"),
        replay: None,
        read_again: None,
        only_in: Some(folder.path().to_owned()),
    };
    let accounts = ServerAccounts {
        providers: Providers::new(options, &settings.get().unwrap()),
        settings,
    };
    let open = async |account: &str, model: &str, options| {
        let selection = selection(account, model, &options);
        let opened = accounts.open(&selection, &project, &project).await;
        opened.map(|opened| opened.program)
    };

    let options = json!({"effort": "high"});
    let program = open("claudeAgent", "claude-opus-5-5", options).await;
    let Ok(Program::Claude(program)) = program else {
        panic!("{program:?}");
    };
    assert_eq!(program.executable, claude);
    assert_eq!(program.env["TEAM"], "blue");
    assert_eq!(program.model, "claude-opus-5-5");
    assert_eq!(program.effort.as_deref(), Some("high"));
    assert_eq!(program.settings["language"], "french");

    let program = open("work", "gpt-5.5", json!({})).await;
    let Ok(Program::Codex(launch)) = program else {
        panic!("{program:?}");
    };
    assert_eq!(launch.binary, codex.to_string_lossy());
    assert_eq!(launch.cwd, project);

    let program = open("antigravity", "Gemini 3 Pro", json!({})).await;
    let Ok(Program::Antigravity(program)) = program else {
        panic!("{program:?}");
    };
    assert_eq!(program.launch.program, agy);
    assert!(program.data.starts_with(&program.settings));
    assert!(program.settings.starts_with(folder.path()));

    let missing = open("gone", "any", json!({})).await;
    assert_eq!(
        missing.unwrap_err(),
        "No provider instance registered for id 'gone'."
    );
}
