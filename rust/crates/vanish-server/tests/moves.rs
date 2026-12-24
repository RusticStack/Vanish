//! Chats that move between two servers of one person, both the real program with the replay agent.
#![cfg(not(feature = "ts-client"))]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

#[allow(dead_code, reason = "shared with the other tests")]
mod common;
#[allow(dead_code, reason = "shared with the other tests")]
#[path = "common/peer.rs"]
mod peer;

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use common::{Folders, Program};
use peer::Peer;
use serde_json::{Value, json};
use vanish_client::contracts::methods as m;

/// The address of both repositories, which tells that they are the same one.
const ORIGIN: &str = "https://example.com/acme/app.git";

fn git(folder: &Path, arguments: &[&str]) -> String {
    let output = Command::new("git")
        .args(["-c", "user.name=Test", "-c", "user.email=test@example.com"])
        .args(["-c", "core.autocrlf=false", "-c", "init.defaultBranch=main"])
        .args(arguments)
        .current_dir(folder)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", folder.join("no-such-file"))
        .output()
        .unwrap();
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "git {arguments:?}: {error}");
    String::from_utf8_lossy(&output.stdout).trim().to_owned()
}

fn wait<T>(what: &str, mut look: impl FnMut() -> Option<T>) -> T {
    let began = Instant::now();
    loop {
        if let Some(found) = look() {
            return found;
        }
        assert!(began.elapsed() < Duration::from_secs(120), "{what}");
        std::thread::sleep(Duration::from_millis(25));
    }
}

/// One computer.
struct Computer {
    folders: Folders,
    program: Option<Program>,
    peer: Option<Peer>,
}

impl Computer {
    fn new(name: &str) -> Self {
        let folders = Folders::new();
        let mut computer = Self { folders, program: None, peer: None };
        computer.start(name);
        computer
    }

    fn list(&self) -> PathBuf {
        self.folders.path("others.json")
    }

    fn start(&mut self, name: &str) {
        let list = self.list();
        let program = self.folders.start_with(|command| {
            command
                .env("VANISH_OTHER_COMPUTERS", list)
                .env("VANISH_ENVIRONMENT_LABEL", name)
                .env("VANISH_REPLAY_PAUSE", "20");
        });
        self.peer = Some(Peer::connect(&program));
        self.program = Some(program);
    }

    /// Without a word to anybody, as in a power cut.
    fn kill(&mut self) {
        self.peer = None;
        self.program = None;
    }

    fn peer(&self) -> &Peer {
        self.peer.as_ref().unwrap()
    }

    fn knows(&self, other: &Self) {
        let port = other.program.as_ref().unwrap().port;
        let list = json!([{ "name": "other", "host": "127.0.0.1", "port": port }]);
        std::fs::write(self.list(), list.to_string()).unwrap();
    }

    fn thread(&self, id: &str) -> Value {
        self.peer().call::<m::GetThreadProjection>(json!({ "threadId": id })).unwrap()
    }

    fn handoff(&self) -> Value {
        self.thread("thread-one")["thread"]["handoff"].clone()
    }

    fn wait_for_state(&self, state: &str) -> Value {
        let mut seen = Value::Null;
        wait(&format!("the chat is not {state}"), || {
            let handoff = self.handoff();
            if handoff != seen {
                println!("{handoff}");
                seen = handoff.clone();
            }
            (handoff["state"] == state).then_some(handoff)
        })
    }

    fn start_move(&self, to: &str) -> Value {
        let input = json!({ "threadId": "thread-one", "environmentId": to });
        self.peer().call::<m::ThreadHandoffStart>(input).unwrap()
    }

    fn wait_until_idle(&self, id: &str) -> Value {
        wait("the agent does not finish", || {
            let chat = self.thread(id);
            let runs = chat["runs"].as_array()?;
            let done = !runs.is_empty() && runs.iter().all(|run| run["status"] == "completed");
            done.then_some(chat)
        })
    }
}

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
