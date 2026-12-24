//! Chats that move between two servers of one person, both the real program with the replay agent.
#![cfg(not(feature = "ts-client"))]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

#[allow(dead_code, reason = "shared with the other tests")]
mod common;
#[allow(dead_code, reason = "shared with the other tests")]
#[path = "common/computers.rs"]
mod computers;
#[allow(dead_code, reason = "shared with the other tests")]
#[path = "common/fakes.rs"]
mod fakes;
#[allow(dead_code, reason = "shared with the other tests")]
#[path = "common/peer.rs"]
mod peer;

use std::path::PathBuf;
use std::time::Duration;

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
        git(&target, &["clone", "--quiet", source.to_str().unwrap(), "."]);
        git(&target, &["remote", "set-url", "origin", ORIGIN]);
        here.peer().create_project(&source);
        there.peer().create_project(&target);

        here.peer().create_chat("echo");
        here.peer().say("Remember the number 42");
        here.wait_until_idle("thread-one");

        git(&source, &["switch", "--quiet", "-c", "feature/x"]);
        std::fs::write(source.join("committed.txt"), "two\n").unwrap();
        git(&source, &["add", "."]);
        git(&source, &["commit", "--quiet", "-m", "second"]);
        std::fs::write(source.join("changed.txt"), "changed\n").unwrap();
        std::fs::write(source.join("new.txt"), "new\n").unwrap();
        let id = Self::only_option(&here)["environmentId"].as_str().unwrap().to_owned();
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
        let texts: Vec<&str> = chat["messages"]
            .as_array()
            .unwrap()
            .iter()
            .map(|message| message["text"].as_str().unwrap())
            .collect();
        assert_eq!(texts[0], "Remember the number 42");
        assert!(texts.iter().any(|text| text.contains("was just moved here")), "{texts:?}");
        assert_eq!(chat["thread"]["branch"], "feature/x");
        let folder = PathBuf::from(chat["thread"]["worktreePath"].as_str().unwrap());
        let read = |name: &str| std::fs::read_to_string(folder.join(name)).unwrap();
        assert_eq!(
            [read("kept.txt"), read("changed.txt"), read("new.txt"), read("committed.txt")],
            ["one\n", "changed\n", "new\n", "two\n"]
        );
        let status = git(&folder, &["status", "--porcelain"]);
        assert_eq!(status, "M changed.txt\n?? new.txt");
        let shells = self.there.peer().client.server(&self.there.peer().key).unwrap();
        assert_eq!(shells.chats.threads.len(), 1, "one chat, however often it was asked for");
        // What the first computer has stays as it was.
        let source = self.here.folders.path("project");
        assert_eq!(std::fs::read_to_string(source.join("new.txt")).unwrap(), "new\n");
        assert_eq!(git(&source, &["stash", "list"]), "");
        for computer in [&self.here, &self.there] {
            let moves = computer.folders.path("data").join("userdata").join("moves");
            let left = std::fs::read_dir(moves).map_or(0, Iterator::count);
            assert_eq!(left, 0, "files of the move are left");
        }
    }
}

#[test]
fn a_chat_goes_on_at_the_other_computer_with_its_changes() {
    let world = World::new();
    let option = World::only_option(&world.here);
    assert_eq!(option["label"], "Laptop");
    assert_eq!((&option["projectId"], &option["reason"]), (&json!("project-one"), &Value::Null));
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
