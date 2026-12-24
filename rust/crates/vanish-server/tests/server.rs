//! The real program, driven by the client the apps use.
#![cfg(not(feature = "ts-client"))]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod common;
#[path = "common/peer.rs"]
mod peer;

use std::time::{Duration, Instant};

use common::Folders;
use peer::Peer;
use serde_json::{Value, json};
use vanish_client::chat::TurnItem;
use vanish_client::contracts::methods as m;
use vanish_client::{ChatKey, ChatSnapshot};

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

#[test]
fn a_message_becomes_a_turn_with_an_answer() {
    let folders = Folders::new();
    let project = folders.path("project");
    let program = folders.start();
    let peer = Peer::connect(&program);
    let config = peer.call::<m::ServerGetConfig>(json!({})).unwrap();
    assert_only_replay(&config);

    let created = peer
        .call::<m::ProjectsMutate>(json!({
            "type": "project.create",
            "commandId": "command:project",
            "projectId": "project-one",
            "title": "One",
            "workspaceRoot": project.to_str().unwrap(),
        }))
        .unwrap();
    assert_eq!(created["title"], "One");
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
    let answered = |chat: &ChatSnapshot| {
        chat.data.iter().flat_map(|data| data.turn_items.values()).any(|item| {
            matches!(&**item, TurnItem::AssistantMessage(answer)
                if !answer.streaming && answer.text.contains("Good morning"))
        })
    };
    let began = Instant::now();
    while !peer.client.chat(&key).is_some_and(|chat| answered(&chat)) {
        assert!(
            began.elapsed() < Duration::from_secs(90),
            "no answer: {:?}",
            peer.client.chat(&key)
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    println!("answered after {:?}", began.elapsed());
    let threads = peer.client.server(&peer.key).unwrap();
    println!("{:?}", threads.chats);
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
