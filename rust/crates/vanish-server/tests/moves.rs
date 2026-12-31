//! Chats that move between two servers of one person, both the real program with the replay agent.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

#[allow(dead_code, reason = "shared with the other tests")]
mod common;
#[allow(dead_code, reason = "shared with the other tests")]
#[path = "common/computers.rs"]
mod computers;
#[path = "moves/continuation.rs"]
mod continuation;
#[allow(dead_code, reason = "shared with the other tests")]
#[path = "common/fakes.rs"]
mod fakes;
#[path = "moves/ownership.rs"]
mod ownership;
#[allow(dead_code, reason = "shared with the other tests")]
#[path = "common/peer.rs"]
mod peer;
#[path = "moves/scheduled.rs"]
mod scheduled;
#[path = "moves/targets.rs"]
mod targets;

use std::io::{Read as _, Write as _};
use std::net::TcpStream;
use std::path::PathBuf;
use std::time::Duration;

use base64::Engine as _;
use base64::prelude::BASE64_STANDARD;
use computers::{Computer, ORIGIN, git, wait};
use serde_json::{Value, json};
use vanish_client::contracts::methods as m;

/// Two computers with the same repository, and a chat on the first that has answered once.
struct World {
    here: Computer,
    there: Computer,
    /// The id of the second one.
    id: String,
}

impl World {
    fn new() -> Self {
        let (here, there) = (Computer::new("Desk"), Computer::new("Laptop"));
        here.knows(&there);
        let source = here.folders.path("project");
        git(&source, &["init", "--quiet"]);
        std::fs::write(source.join("kept.txt"), "one\n").unwrap();
        std::fs::write(source.join("changed.txt"), "one\n").unwrap();
        git(&source, &["add", "."]);
        git(&source, &["commit", "--quiet", "-m", "first"]);
        git(&source, &["remote", "add", "origin", ORIGIN]);
        let target = there.folders.path("project");
        git(
            &target,
            &["clone", "--quiet", source.to_str().unwrap(), "."],
        );
        git(&target, &["remote", "set-url", "origin", ORIGIN]);
        // The servers run the Git of this computer, which may be set to change line ends.
        for folder in [&source, &target] {
            git(folder, &["config", "core.autocrlf", "false"]);
        }
        here.peer().create_project(&source);
        there.peer().create_project(&target);

        here.peer().create_chat("reply");
        here.peer().say("Remember the number 42");
        here.wait_until_idle("thread-one");

        git(&source, &["switch", "--quiet", "-c", "feature/x"]);
        std::fs::write(source.join("committed.txt"), "two\n").unwrap();
        git(&source, &["add", "."]);
        git(&source, &["commit", "--quiet", "-m", "second"]);
        std::fs::write(source.join("changed.txt"), "changed\n").unwrap();
        std::fs::write(source.join("new.txt"), "new\n").unwrap();
        let id = Self::only_option(&here)["environmentId"]
            .as_str()
            .unwrap()
            .to_owned();
        Self { here, there, id }
    }

    fn only_option(here: &Computer) -> Value {
        let options = here
            .peer()
            .call::<m::ThreadHandoffOptions>(json!({ "threadId": "thread-one" }))
            .unwrap();
        let options = options["options"].as_array().unwrap();
        assert_eq!(options.len(), 1, "{options:?}");
        options[0].clone()
    }

    fn assert_arrived(&self, departed: &Value) {
        let id = departed["threadId"].as_str().unwrap();
        let chat = self.there.wait_until_idle(id);
        assert!(chat["thread"]["importedTurn"].is_null());
        let turns = chat["runs"].as_array().unwrap();
        assert_eq!(
            turns.len(),
            1,
            "one first turn, even if its answer was lost"
        );
        assert_eq!(turns[0]["userMessageId"], format!("{id}:continue"));
        let texts: Vec<&str> = chat["messages"]
            .as_array()
            .unwrap()
            .iter()
            .map(|message| message["text"].as_str().unwrap())
            .collect();
        assert_eq!(texts[0], "Remember the number 42");
        assert!(
            texts
                .iter()
                .any(|text| text.contains("was just moved here")),
            "{texts:?}"
        );
        assert_eq!(chat["thread"]["branch"], "feature/x");
        let folder = PathBuf::from(chat["thread"]["worktreePath"].as_str().unwrap());
        let read = |name: &str| std::fs::read_to_string(folder.join(name)).unwrap();
        assert_eq!(
            [
                read("kept.txt"),
                read("changed.txt"),
                read("new.txt"),
                read("committed.txt")
            ],
            ["one\n", "changed\n", "new\n", "two\n"]
        );
        let status = git(&folder, &["status", "--porcelain"]);
        assert_eq!(status, "M changed.txt\n?? new.txt");
        let shells = self
            .there
            .peer()
            .client
            .server(&self.there.peer().key)
            .unwrap();
        assert_eq!(
            shells.chats.threads.len(),
            1,
            "one chat, however often it was asked for"
        );
        // What the first computer has stays as it was.
        let source = self.here.folders.path("project");
        assert_eq!(
            std::fs::read_to_string(source.join("new.txt")).unwrap(),
            "new\n"
        );
        assert_eq!(git(&source, &["stash", "list"]), "");
        for computer in [&self.here, &self.there] {
            let moves = computer.folders.path("data").join("userdata").join("moves");
            let left = std::fs::read_dir(moves).map_or(0, Iterator::count);
            assert_eq!(left, 0, "files of the move are left");
        }
    }
}

#[test]
fn the_ready_destination_can_be_chosen_while_another_is_still_checking() {
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
    use vanish_client::FeedEvent;
    use vanish_client::contracts::{ThreadHandoffOptionsInput, ThreadId};

    let mut world = World::new();
    world.here.kill();
    let stalled = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
    stalled.set_nonblocking(true).unwrap();
    let port = world.there.program.as_ref().unwrap().port;
    let list = json!([
        {"name":"other","host":"127.0.0.1","port":port},
        {"name":"duplicate","host":"127.0.0.1","port":port},
        {"name":"busy","host":"127.0.0.1","port":stalled.local_addr().unwrap().port()}
    ]);
    std::fs::write(world.here.folders.path("others.json"), list.to_string()).unwrap();
    world.here.start("Desk");
    let peer = world.here.peer();
    let mut feed = peer.client.perform::<m::ThreadHandoffWatch>(
        peer.key.clone(),
        &ThreadHandoffOptionsInput {
            thread_id: ThreadId::new("thread-one").unwrap(),
        },
    );
    let clock = std::time::Instant::now();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async {
        let slow = async {
            let listener = tokio::net::TcpListener::from_std(stalled).unwrap();
            let (mut probe, _) = listener.accept().await.unwrap();
            let mut first = [0; 3];
            probe.read_exact(&mut first).await.unwrap();
            assert_eq!(first, *b"GET");
            let body = r#"{"environmentId":"busy","label":"Busy"}"#;
            let response = format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
            probe.write_all(response.as_bytes()).await.unwrap();
            probe.shutdown().await.unwrap();
            // The compatibility request cannot finish until the test releases this socket.
            let (socket, _) = listener.accept().await.unwrap();
            (probe, socket)
        };
        let useful = async {
            while let Some(event) = feed.next().await {
                let FeedEvent::Value(batch) = event else { panic!("discovery failed") };
                assert!(batch.checking);
                let mut choices = batch.options.iter().filter(|row| row.environment_id.as_str() == world.id);
                if let Some(laptop) = choices.next()
                    && laptop.reason.is_none()
                {
                    assert!(choices.next().is_none());
                    assert!(batch.preview.is_some());
                    assert!(!laptop.targets.as_ref().unwrap().is_empty());
                    return clock.elapsed();
                }
            }
            panic!("discovery ended before a choice was ready");
        };
        let (held, first) = tokio::time::timeout(Duration::from_secs(30), async { tokio::join!(slow, useful) }).await.unwrap();
        drop(held);
        let last = tokio::time::timeout(Duration::from_secs(30), async {
            while let Some(FeedEvent::Value(batch)) = feed.next().await {
                if !batch.checking {
                    return batch;
                }
            }
            panic!("missing final list");
        }).await.unwrap();
        println!("first eligible {first:?}, all answers {:?}", clock.elapsed());
        assert_eq!(last.options.len(), 2);
        let failed = last.options.iter().find(|row| row.label == "Busy").unwrap();
        assert!(failed.reason.is_some());
        assert!(failed.targets.is_none());
    });
}

#[test]
fn a_chat_goes_on_at_the_other_computer_with_its_changes() {
    let world = World::new();
    let source = world.here.peer();
    let scheduled = source
        .call::<m::ScheduledTasksUpsert>(json!({
            "title": "Check the changes",
            "prompt": "Run the checks here.",
            "enabled": true,
            "schedule": { "type": "once", "runAt": "2099-01-01T00:00:00Z" },
            "projectId": "project-one",
            "threadId": "thread-one",
            "workspaceStrategy": { "type": "root" },
            "modelSelection": { "instanceId": "devReplay", "model": "reply" },
            "runtimeMode": "full-access",
            "interactionMode": "default",
        }))
        .unwrap();
    let option = World::only_option(&world.here);
    assert_eq!(option["label"], "Laptop");
    assert_eq!(
        (&option["projectId"], &option["reason"]),
        (&json!("project-one"), &Value::Null)
    );
    let started = world.here.start_move(&world.id);
    assert_eq!(started["state"], "departing", "{started}");
    let departed = world.here.wait_for_state("departed");
    world.assert_arrived(&departed);

    let refused = world.here.peer().call::<m::DispatchCommand>(json!({
        "type": "message.dispatch",
        "commandId": "command:late",
        "createdBy": "user",
        "creationSource": "web",
        "threadId": "thread-one",
        "messageId": "message-late",
        "text": "Still here?",
        "attachments": [],
        "dispatchMode": { "type": "start_immediately" },
    }));
    assert!(refused.is_err(), "the copy that stays is only read");

    // A rejection also has a receipt naming the thread. It cannot count as delivery.
    let ran = source
        .call::<m::ScheduledTasksRunNow>(json!({ "id": scheduled["task"]["id"] }))
        .unwrap();
    let task = &ran["task"];
    assert_eq!(task["lastRunStatus"], "failed", "{task}");
    assert_eq!(task["threadId"], "thread-one");
    assert!(
        task["lastRunError"]
            .as_str()
            .is_some_and(|why| why.contains("Laptop")),
        "{task}"
    );

    let chat = world.here.thread("thread-one");
    let before = chat["checkpoints"]
        .as_array()
        .unwrap()
        .iter()
        .find(|point| point["ordinalWithinScope"] == 0)
        .unwrap();
    let refused = world
        .here
        .peer()
        .call::<m::DispatchCommand>(json!({
            "type": "checkpoint.rollback", "commandId": "command:late-rewind",
            "threadId": "thread-one", "scopeId": before["scopeId"], "checkpointId": before["id"],
            "restoreFiles": false,
        }))
        .unwrap_err();
    assert!(refused.to_string().contains("moved to Laptop"), "{refused}");
}

#[test]
fn a_move_survives_a_power_cut_on_either_side() {
    let mut world = World::new();
    world.here.start_move(&world.id);
    wait("the move is not confirmed", || {
        let handoff = world.here.handoff();
        (handoff["confirmingImport"] == true || handoff["state"] == "departed").then_some(())
    });
    world.there.kill();
    world.here.kill();
    world.there.start("Laptop");
    world.here.knows(&world.there);
    world.here.start("Desk");
    let departed = world.here.wait_for_state("departed");
    world.assert_arrived(&departed);
}

#[test]
fn a_computer_that_is_off_leaves_the_chat_as_it_is() {
    let mut world = World::new();
    world.there.kill();
    // Known from before, so it is still listed.
    std::thread::sleep(Duration::from_secs(11));
    let option = World::only_option(&world.here);
    assert_eq!(option["reason"], "Not answering right now.");
    let input = json!({ "threadId": "thread-one", "environmentId": world.id });
    let refused = world.here.peer().call::<m::ThreadHandoffStart>(input);
    assert!(refused.is_err());
    assert_eq!(world.here.handoff(), Value::Null);
}

/// The state after a move that did not happen: the chat answers here, and nothing is there.
fn assert_stayed(world: &World, command: &str) {
    let peer = world.here.peer();
    assert_eq!(world.here.handoff(), Value::Null);
    peer.call::<m::DispatchCommand>(json!({
        "type": "message.dispatch",
        "commandId": command,
        "createdBy": "user",
        "creationSource": "web",
        "threadId": "thread-one",
        "messageId": format!("message-{command}"),
        "text": "Still here?",
        "attachments": [],
        "dispatchMode": { "type": "start_immediately" },
    }))
    .unwrap();
    world.here.wait_until_idle("thread-one");
    let there = world.there.peer();
    assert!(
        there
            .client
            .server(&there.key)
            .unwrap()
            .chats
            .threads
            .is_empty()
    );
    let target = world.there.folders.path("project");
    assert_eq!(git(&target, &["branch", "--list", "feature/x"]), "");
    assert_eq!(git(&target, &["worktree", "list"]).lines().count(), 1);
}

#[test]
fn a_cancelled_move_leaves_nothing_there_and_can_be_made_again() {
    let world = World::new();
    let cancel = |handoff: &Value| {
        let input = json!({ "threadId": "thread-one", "handoffId": handoff["handoffId"] });
        world.here.peer().call::<m::ThreadHandoffCancel>(input)
    };
    // At once, and a little later each time, so that it meets different steps.
    for (round, pause) in [0, 150, 600].into_iter().enumerate() {
        let started = world.here.start_move(&world.id);
        std::thread::sleep(Duration::from_millis(pause));
        if let Err(error) = cancel(&started) {
            assert!(error.to_string().contains("already arrived"), "{error}");
            println!("the move was faster than {pause} ms");
            world.assert_arrived(&world.here.handoff());
            return;
        }
        assert_stayed(&world, &format!("command:stay-{round}"));
    }
    world.here.start_move(&world.id);
    world.here.wait_for_state("departed");
}

#[test]
fn a_move_that_fails_says_why_and_the_chat_goes_on() {
    let mut world = World::new();
    // The other computer goes away while everything is sent.
    world.here.start_move(&world.id);
    world.there.kill();
    let state = wait("the move does not end", || {
        let handoff = world.here.handoff();
        (handoff["state"] == "failed" || handoff["confirmingImport"] == true).then_some(handoff)
    });
    world.there.start("Laptop");
    world.here.knows(&world.there);
    if state["state"] != "failed" {
        // It may have arrived, so the first computer asks until it knows.
        world.here.wait_for_state("departed");
        return;
    }
    let why = state["lastError"].as_str().unwrap();
    assert!(why.contains("Laptop"), "{why}");
    let input = json!({ "threadId": "thread-one", "handoffId": state["handoffId"] });
    world
        .here
        .peer()
        .call::<m::ThreadHandoffCancel>(input)
        .unwrap();
    assert_stayed(&world, "command:stay");
}

/// The smallest picture there is.
const PICTURE: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";

fn upload(to: &Computer, path: &str) {
    let port = to.program.as_ref().unwrap().port;
    let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    let picture = BASE64_STANDARD.decode(PICTURE).unwrap();
    let head = format!(
        "POST {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nx-vanish-app: test\r\n\
         Content-Length: {}\r\nConnection: close\r\n\r\n",
        picture.len()
    );
    stream
        .write_all(&[head.as_bytes(), &picture].concat())
        .unwrap();
    let mut answer = String::new();
    stream.read_to_string(&mut answer).unwrap();
    assert!(answer.starts_with("HTTP/1.1 20"), "{answer}");
}

#[test]
fn a_chat_without_a_project_takes_its_files_and_pictures_along() {
    let (here, there) = (Computer::new("Desk"), Computer::new("Laptop"));
    here.knows(&there);
    let peer = here.peer();
    let project = peer.call::<m::ProjectsEnsureScratch>(json!({})).unwrap()["projectId"].clone();
    let mut picture = json!({
        "type": "image", "name": "dot.png", "mimeType": "image/png", "sizeBytes": 70,
    });
    let place = peer
        .call::<m::AttachmentsCreateUploadUrl>(picture.clone())
        .unwrap();
    upload(&here, place["relativeUrl"].as_str().unwrap());
    picture["id"] = place["attachmentId"].clone();
    peer.call::<m::LaunchThread>(json!({
        "commandId": "command:launch",
        "threadId": "thread-one",
        "projectId": project,
        "title": "A chat",
        "modelSelection": { "instanceId": "devReplay", "model": "reply" },
        "runtimeMode": "full-access",
        "interactionMode": "default",
        "workspaceStrategy": { "type": "root" },
        "initialMessage": {
            "messageId": "message-one", "text": "Look at this", "attachments": [picture],
        },
    }))
    .unwrap();
    let chat = here.wait_until_idle("thread-one");
    let folder = PathBuf::from(chat["thread"]["worktreePath"].as_str().unwrap());
    std::fs::create_dir_all(folder.join("notes")).unwrap();
    std::fs::write(folder.join("notes").join("a.txt"), "a note\n").unwrap();
    std::fs::write(folder.join(".env"), "SECRET=1\n").unwrap();

    let option = World::only_option(&here);
    assert_eq!(option["reason"], Value::Null, "{option}");
    here.start_move(option["environmentId"].as_str().unwrap());
    let departed = here.wait_for_state("departed");
    let moved = there.wait_until_idle(departed["threadId"].as_str().unwrap());
    let landed = PathBuf::from(moved["thread"]["worktreePath"].as_str().unwrap());
    assert!(
        landed.starts_with(there.folders.root.path()),
        "{}",
        landed.display()
    );
    assert_eq!(
        std::fs::read_to_string(landed.join("notes").join("a.txt")).unwrap(),
        "a note\n"
    );
    assert!(!landed.join(".env").exists(), "secrets stay");
    assert!(folder.join(".env").exists() && folder.join("notes").join("a.txt").exists());

    let picture = &moved["messages"][0]["attachments"][0];
    assert_eq!(
        (&picture["name"], &picture["sizeBytes"]),
        (&json!("dot.png"), &json!(70))
    );
    let id = picture["id"].as_str().unwrap();
    let kept = there
        .folders
        .path("data")
        .join("userdata")
        .join("attachments");
    let found = std::fs::read_dir(&kept)
        .unwrap()
        .flatten()
        .map(|entry| entry.path());
    let file = found
        .into_iter()
        .find(|path| path.file_stem().is_some_and(|stem| stem == id));
    assert_eq!(
        std::fs::metadata(file.expect("the picture")).unwrap().len(),
        70
    );
}
