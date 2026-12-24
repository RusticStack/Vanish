//! The real program, driven by the client the apps use.
#![cfg(not(feature = "ts-client"))]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;

use std::time::{Duration, Instant};

use common::{Folders, Program};
use serde_json::{Value, json};
use vanish_client::contracts::{Rpc, methods as m};
use vanish_client::chat::TurnItem;
use vanish_client::{
    ChatKey, ChatSnapshot, Client, CommandError, Options, Phase, ServerKey, ServerTarget,
};

struct Peer {
    client: Client,
    key: ServerKey,
}

impl Peer {
    fn connect(program: &Program) -> Self {
        let client = Client::start(Options::default()).unwrap();
        let key = ServerKey::new("server");
        let url = format!("ws://127.0.0.1:{}", program.port);
        client.add_server(ServerTarget::new(key.clone(), "Test", url));
        let began = Instant::now();
        while client.connection(&key).map(|status| status.phase) != Some(Phase::Connected) {
            assert!(
                began.elapsed() < Duration::from_secs(90),
                "not connected: {:?}",
                client.connection(&key)
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        Self { client, key }
    }

    fn call<M: Rpc>(&self, input: Value) -> Result<Value, CommandError>
    where
        M::Input: serde::de::DeserializeOwned + serde::Serialize,
        M::Output: serde::de::DeserializeOwned + serde::Serialize + Send + 'static,
    {
        let input: M::Input = serde_json::from_value(input).unwrap();
        let answer = self.client.call::<M>(self.key.clone(), &input).wait()?;
        Ok(serde_json::to_value(answer).unwrap())
    }

    fn create_project(&self, folder: &std::path::Path) {
        let created = self
            .call::<m::ProjectsMutate>(json!({
                "type": "project.create",
                "commandId": "command:project",
                "projectId": "project-one",
                "title": "One",
                "workspaceRoot": folder.to_str().unwrap(),
            }))
            .unwrap();
        assert_eq!(created["title"], "One");
    }

    fn wait_for_answer(&self, key: &ChatKey) {
        let answered = |chat: &ChatSnapshot| {
            chat.data.iter().flat_map(|data| data.turn_items.values()).any(|item| {
                matches!(&**item, TurnItem::AssistantMessage(answer)
                    if !answer.streaming && answer.text.contains("Good morning"))
            })
        };
        let began = Instant::now();
        while !self.client.chat(key).is_some_and(|chat| answered(&chat)) {
            assert!(
                began.elapsed() < Duration::from_secs(90),
                "no answer: {:?}",
                self.client.chat(key)
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        println!("answered after {:?}", began.elapsed());
    }
}

#[test]
fn a_client_works_with_files_settings_and_stays_out_of_what_is_missing() {
    let folders = Folders::new();
    let project = folders.path("project");
    std::fs::write(project.join("read me.txt"), "hello").unwrap();
    std::fs::write(project.join("page.html"), "<h1>hello</h1>").unwrap();
    let cwd = project.to_str().unwrap();

    let program = folders.start();
    let peer = Peer::connect(&program);
    let config = peer.call::<m::ServerGetConfig>(json!({})).unwrap();
    let id = config["environment"]["environmentId"].clone();
    assert!(id.is_string());

    let listed = peer.call::<m::ProjectsListEntries>(json!({ "cwd": cwd })).unwrap();
    assert_eq!(listed["entries"].as_array().unwrap().len(), 2);
    let read = peer
        .call::<m::ProjectsReadFile>(json!({ "cwd": cwd, "relativePath": "read me.txt" }))
        .unwrap();
    assert_eq!(read["contents"], "hello");

    // The address is signed, so a page without the app's header may load it.
    let resource = json!({ "_tag": "draft-workspace-file", "cwd": cwd, "path": "page.html" });
    let issued = peer
        .call::<m::AssetsCreateUrl>(json!({ "resource": resource }))
        .unwrap();
    let (status, page) = program.http("GET", issued["relativeUrl"].as_str().unwrap(), "");
    assert_eq!(status, 200);
    assert!(page.contains("<h1>hello</h1>"));
    assert_eq!(program.http("GET", "/api/assets/forged/page.html", "").0, 404);

    peer.call::<m::ServerUpdateSettings>(json!({ "patch": { "environmentName": "Desk" } }))
        .unwrap();
    assert!(peer.call::<m::WorkflowsGetDefinition>(json!({})).is_ok());

    // The tools of agents are there, for who has a chat's token.
    let app = "x-vanish-app: agent\r\n";
    assert_eq!(program.http("POST", "/mcp", "").0, 403);
    assert_eq!(program.http("POST", "/mcp", app).0, 401);
    let forged = format!("{app}Authorization: Bearer forged\r\n");
    assert_eq!(program.http("POST", "/mcp", &forged).0, 401);

    // Only this PC may end the server, and only an app.
    assert_eq!(program.http("POST", "/api/shutdown", "").0, 403);
    let ended = program.end();
    assert!(ended < Duration::from_secs(20), "took {ended:?} to end");

    let program = folders.start();
    let peer = Peer::connect(&program);
    let config = peer.call::<m::ServerGetConfig>(json!({})).unwrap();
    assert_eq!(config["environment"]["environmentId"], id);
    assert_eq!(config["environment"]["label"], "Desk");
    program.end();
}

fn assert_only_replay(config: &Value) {
    let (replay, others): (Vec<_>, Vec<_>) = config["providers"]
        .as_array()
        .unwrap()
        .iter()
        .partition(|provider| provider["instanceId"] == "devReplay");
    assert_eq!(replay[0]["displayName"], "Replay (dev)");
    assert!(!others.is_empty());
    for other in others {
        assert_eq!(other["availability"], "unavailable");
        assert_eq!(other["installed"], false);
        assert_eq!(
            other["unavailableReason"],
            "This server only runs the replay agent."
        );
    }
}

/// Programs with the vendors' names are found here, and write down that they were started.
#[cfg(debug_assertions)]
#[test]
fn a_development_build_starts_no_vendor_program_without_being_told() {
    let folders = Folders::new();
    let (programs, started) = (folders.path("programs"), folders.path("started"));
    std::fs::create_dir(&programs).unwrap();
    for name in ["claude", "codex", "agy"] {
        let (file, text) = if cfg!(windows) {
            let text = format!("@echo {name}>>\"{}\"\r\n", started.display());
            (format!("{name}.cmd"), text)
        } else {
            let text = format!("#!/bin/sh\necho {name} >> '{}'\n", started.display());
            (name.to_owned(), text)
        };
        let file = programs.join(file);
        std::fs::write(&file, text).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
    }
    let program = folders.start_with(|command| {
        let path = std::env::join_paths(
            std::iter::once(programs.clone()).chain(std::env::split_paths(&Folders::search_path())),
        );
        command.env("PATH", path.unwrap()).env_remove("VANISH_REPLAY");
    });
    let peer = Peer::connect(&program);
    assert_only_replay(&peer.call::<m::ServerGetConfig>(json!({})).unwrap());
    // Even when a person asks for it.
    let _ = peer.call::<m::ServerRefreshProviders>(json!({}));
    assert_only_replay(&peer.call::<m::ServerGetConfig>(json!({})).unwrap());
    program.end();
    assert!(!started.exists(), "{}", std::fs::read_to_string(&started).unwrap());
}

/// What a client is told about an account over the server's own connection. The sign-ins and
/// installations themselves are tested in vanish-providers, with fakes of the programs.
#[test]
fn the_methods_of_accounts_answer() {
    let folders = Folders::new();
    let program = folders.start();
    let peer = Peer::connect(&program);
    let refreshed = peer
        .call::<m::ServerRefreshProviders>(json!({ "instanceId": "devReplay" }))
        .unwrap();
    let replay = |answer: &Value| {
        let mut providers = answer["providers"].as_array().unwrap().iter();
        providers.find(|provider| provider["instanceId"] == "devReplay").cloned().unwrap()
    };
    assert_eq!(replay(&refreshed)["status"], "ready");
    let cwd = folders.path("project");
    let modes = json!({ "instanceId": "devReplay", "cwd": cwd.to_str().unwrap() });
    peer.call::<m::ServerGetProviderRuntimeModeLimits>(modes).unwrap();

    // Nobody signs in to the replay agent, and the others are not there.
    for instance in ["devReplay", "codex"] {
        let account = json!({ "instanceId": instance });
        let start = json!({ "instanceId": instance, "methodId": "chatgpt" });
        let refused = [
            peer.call::<m::ProviderAuthStart>(start).unwrap_err(),
            peer.call::<m::ProviderAuthLogout>(account.clone()).unwrap_err(),
            peer.call::<m::ProviderInstallStart>(account.clone()).unwrap_err(),
            peer.call::<m::ProviderInstallRemove>(account.clone()).unwrap_err(),
            peer.call::<m::ProviderConsumeResetCredit>(account).unwrap_err(),
        ];
        println!("{instance}: {refused:#?}");
        assert!(refused.iter().all(|error| !format!("{error:?}").contains("not available")));
    }

    // Clients hear of a change of the settings by themselves.
    let instances = json!({ "devReplay": { "driver": "devReplay", "displayName": "Rehearsal" } });
    peer.call::<m::ServerUpdateSettings>(json!({ "patch": { "providerInstances": instances } }))
        .unwrap();
    let began = Instant::now();
    let shown = || {
        let server = peer.client.server(&peer.key)?;
        let config = serde_json::to_value(server.config.as_deref()?).unwrap();
        Some(replay(&config)["displayName"] == "Rehearsal")
    };
    while shown() != Some(true) {
        assert!(began.elapsed() < Duration::from_secs(60), "the new name does not arrive");
        std::thread::sleep(Duration::from_millis(10));
    }
    program.end();
}

#[test]
fn a_message_becomes_a_turn_with_an_answer() {
    let folders = Folders::new();
    let project = folders.path("project");
    let program = folders.start();
    let peer = Peer::connect(&program);
    let config = peer.call::<m::ServerGetConfig>(json!({})).unwrap();
    assert_only_replay(&config);

    peer.create_project(&project);
    let selection = json!({ "instanceId": "devReplay", "model": "command" });
    peer.call::<m::DispatchCommand>(json!({
        "type": "thread.create",
        "commandId": "command:thread",
        "createdBy": "user",
        "creationSource": "web",
        "threadId": "thread-one",
        "projectId": "project-one",
        "title": "A chat",
        "modelSelection": selection,
        "runtimeMode": "full-access",
        "interactionMode": "default",
        "branch": null,
        "worktreePath": null,
    }))
    .unwrap();
    let key = ChatKey::new(peer.key.clone(), "thread-one");
    peer.client.open_chat(key.clone());
    peer.call::<m::DispatchCommand>(json!({
        "type": "message.dispatch",
        "commandId": "command:message",
        "createdBy": "user",
        "creationSource": "web",
        "threadId": "thread-one",
        "messageId": "message-one",
        "text": "Good morning",
        "attachments": [],
        "dispatchMode": { "type": "start_immediately" },
    }))
    .unwrap();
    peer.wait_for_answer(&key);
    program.end();
}

fn git(folder: &std::path::Path, arguments: &[&str]) -> String {
    let who = ["-c", "user.name=Test", "-c", "user.email=test@example.invalid"];
    let done = std::process::Command::new("git")
        .current_dir(folder)
        .args(who)
        .args(arguments)
        .output()
        .unwrap();
    assert!(done.status.success(), "{done:?}");
    String::from_utf8(done.stdout).unwrap().trim().to_owned()
}

#[test]
fn a_chat_starts_in_a_worktree_of_its_own() {
    let folders = Folders::new();
    let project = folders.path("project");
    git(&project, &["init", "-q", "-b", "main"]);
    std::fs::write(project.join("read me.txt"), "hello").unwrap();
    git(&project, &["add", "."]);
    git(&project, &["commit", "-q", "-m", "first"]);
    let program = folders.start();
    let peer = Peer::connect(&program);
    peer.create_project(&project);

    let launch = |command: &str, strategy: Value| {
        json!({
            "commandId": command,
            "threadId": "thread-one",
            "projectId": "project-one",
            "title": "A chat",
            "modelSelection": { "instanceId": "devReplay", "model": "command" },
            "runtimeMode": "full-access",
            "interactionMode": "default",
            "workspaceStrategy": strategy,
            "initialMessage": { "text": "Good morning", "attachments": [] },
        })
    };
    let worktree = |base: &str| json!({ "type": "worktree", "baseRef": base });
    let why = peer
        .call::<m::LaunchThread>(launch("command:bad", worktree("nowhere")))
        .unwrap_err()
        .to_string();
    assert!(why.contains("nowhere"), "{why}");

    let input = launch("command:launch", worktree("main"));
    let launched = peer.call::<m::LaunchThread>(input.clone()).unwrap();
    assert_eq!(launched["threadId"], "thread-one");
    assert_eq!(launched["resumed"], false);
    let key = ChatKey::new(peer.key.clone(), "thread-one");
    peer.client.open_chat(key.clone());
    peer.wait_for_answer(&key);

    let folder = peer
        .call::<m::GetThreadProjection>(json!({ "threadId": "thread-one" }))
        .unwrap()["thread"]["worktreePath"]
        .as_str()
        .unwrap()
        .to_owned();
    let folder = std::path::Path::new(&folder);
    assert_eq!(std::fs::read_to_string(folder.join("read me.txt")).unwrap(), "hello");
    assert_ne!(git(folder, &["branch", "--show-current"]), "main");
    assert_eq!(git(&project, &["branch", "--show-current"]), "main");

    // The same command again starts nothing.
    let again = peer.call::<m::LaunchThread>(input).unwrap();
    assert_eq!(again["resumed"], true);
    assert_eq!(again["projection"]["runs"].as_array().unwrap().len(), 1);
    // Another one cannot take the same chat.
    let taken = peer.call::<m::LaunchThread>(launch("command:other", json!({ "type": "root" })));
    assert!(taken.is_err());
    program.end();
}

#[test]
fn a_data_folder_has_one_server() {
    let folders = Folders::new();
    let program = folders.start();
    let data = folders.path("data");
    let second = folders
        .command(&["serve", "--port", "0", "--base-dir", data.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(!second.status.success());
    program.end();
}

/// `cargo test --release -- --ignored measure --nocapture`
#[test]
#[ignore = "measures"]
fn measure() {
    let folders = Folders::new();
    folders.start().end();
    let program = folders.start();
    println!("ready after {:?}", program.started_in);
    println!("process {}", program.child.id());
    std::thread::sleep(Duration::from_secs(60));
    println!("ended after {:?}", program.end());
}
