//! A task an agent gives to another account through Vanish's tools, with fakes of the vendors'
//! programs.
#![cfg(not(feature = "ts-client"))]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

#[allow(dead_code, reason = "shared with the other tests")]
mod common;
#[allow(dead_code, reason = "shared with the other tests")]
#[path = "common/fakes.rs"]
mod fakes;
#[allow(dead_code, reason = "shared with the other tests")]
#[path = "common/peer.rs"]
mod peer;

use std::path::PathBuf;
use std::time::{Duration, Instant};

use common::{Folders, Program};
use peer::Peer;
use serde_json::{Value, json};
use vanish_client::contracts::methods as m;

struct World {
    log: PathBuf,
    program: Program,
    peer: Peer,
    _folders: Folders,
}

impl World {
    /// A chat on Codex whose agent gives a task to Claude. Claude's fake behaves as `marker` says.
    fn new(marker: &str) -> Self {
        let folders = Folders::new();
        let log = folders.path("log");
        fakes::install_vendors(folders.root.path(), &log);
        std::fs::write(folders.path(marker), "").unwrap();
        let program = folders.start_with(|command| {
            command
                .env_remove("VANISH_REPLAY")
                .env("VANISH_FAKE_PROGRAMS", folders.root.path());
        });
        let peer = Peer::connect(&program);
        peer.create_project(&folders.path("project"));
        peer.create_chat_with(&json!({ "instanceId": "codex", "model": "gpt-test" }));
        peer.say("Give this to claudeAgent");
        Self {
            log,
            program,
            peer,
            _folders: folders,
        }
    }

    fn wait<T>(&self, what: &str, look: impl Fn() -> Option<T>) -> T {
        let began = Instant::now();
        loop {
            if let Some(found) = look() {
                return found;
            }
            assert!(
                began.elapsed() < Duration::from_secs(120),
                "{what}: {:#?}",
                self.logged()
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn logged(&self) -> Vec<Value> {
        let log = std::fs::read_to_string(&self.log).unwrap();
        log.lines()
            .filter_map(|line| serde_json::from_str(line).ok())
            .collect()
    }

    /// What the tool told the agent.
    fn answer(&self) -> Option<String> {
        let logged = self.logged();
        let answer = logged
            .iter()
            .find(|entry| entry["method"] == "delegate_task")?;
        Some(answer["answer"].as_str().unwrap().to_owned())
    }

    fn claude_worked(&self) -> bool {
        self.logged()
            .iter()
            .any(|entry| entry["program"] == "claude")
    }

    fn child(&self) -> Option<String> {
        let server = self.peer.client.server(&self.peer.key)?;
        let child = server
            .chats
            .threads
            .values()
            .find(|thread| thread.title == "Counting")?;
        Some(child.id.to_string())
    }
}

#[test]
fn a_task_waits_until_its_account_is_known() {
    let world = World::new("log.hold");
    world.wait("the agent does not work", || {
        (!world.logged().is_empty()).then_some(())
    });
    std::thread::sleep(Duration::from_millis(500));
    assert!(world.answer().is_none() && !world.claude_worked() && world.child().is_none());

    std::fs::remove_file(world.log.with_extension("hold")).unwrap();
    let child = world.wait("no chat for the task", || world.child());
    world.wait("the task does not end", || {
        let input = json!({ "threadId": child });
        let child = world.peer.call::<m::GetThreadProjection>(input).unwrap();
        (child["runs"][0]["status"] == "completed").then_some(())
    });
    assert!(world.claude_worked());
    world.program.end();
}

#[test]
fn a_task_for_an_account_without_a_sign_in_does_not_start() {
    let world = World::new("log.signed-out");
    let answer = world.wait("the tool does not answer", || world.answer());
    assert!(answer.contains("provider_unavailable"), "{answer}");
    assert!(world.child().is_none() && !world.claude_worked());
    world.program.end();
}
