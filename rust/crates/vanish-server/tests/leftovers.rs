//! What the agents' programs start and leave behind ends with them, however they end. On Linux
//! the scopes of systemd see to that.
#![cfg(all(windows, debug_assertions, not(feature = "ts-client")))]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

#[allow(dead_code, reason = "shared with the other tests")]
mod common;
#[allow(dead_code, reason = "shared with the other tests")]
#[path = "common/fakes.rs"]
mod fakes;
#[allow(dead_code, reason = "shared with the other tests")]
#[path = "common/peer.rs"]
mod peer;

use std::time::{Duration, Instant};

use common::{Folders, Program};
use peer::Peer;
use serde_json::{Value, json};
use vanish_client::contracts::methods as m;

const AGENTS: [(&str, &str); 3] = [
    ("codex", "gpt-test"),
    ("claudeAgent", "claude-sonnet-5-6"),
    ("antigravity", "antigravity-default"),
];

struct World {
    folders: Folders,
    program: Program,
    peer: Peer,
    helpers: Vec<u32>,
}

impl World {
    /// One chat with each agent, whose programs have left a helper that ignores the end of its
    /// input.
    fn new() -> Self {
        let folders = Folders::new();
        fakes::install_vendors(folders.root.path(), &folders.path("log"));
        let program = folders.start_with(|command| {
            command
                .env_remove("VANISH_REPLAY")
                .env("VANISH_FAKE_PROGRAMS", folders.root.path());
        });
        let peer = Peer::connect(&program);
        let instances = json!({ "antigravity": { "driver": "antigravity", "enabled": true } });
        peer.call::<m::ServerUpdateSettings>(
            json!({ "patch": { "providerInstances": instances } }),
        )
        .unwrap();
        peer.create_project(&folders.path("project"));
        let mut world = Self {
            folders,
            program,
            peer,
            helpers: Vec::new(),
        };
        for (agent, model) in AGENTS {
            world.dispatch(
                agent,
                json!({
                    "type": "thread.create",
                    "createdBy": "user",
                    "creationSource": "web",
                    "projectId": "project-one",
                    "title": agent,
                    "modelSelection": { "instanceId": agent, "model": model },
                    "runtimeMode": "full-access",
                    "interactionMode": "default",
                    "branch": null,
                    "worktreePath": null,
                }),
            );
            world.dispatch(
                agent,
                json!({
                    "type": "message.dispatch",
                    "createdBy": "user",
                    "creationSource": "web",
                    "messageId": format!("message-{agent}"),
                    "text": "Leave a helper",
                    "attachments": [],
                    "dispatchMode": { "type": "start_immediately" },
                }),
            );
        }
        world.wait("not every agent left a helper", || world.left().len() == 3);
        for (agent, _) in AGENTS {
            world.wait("a turn does not end", || {
                let input = json!({ "threadId": agent });
                let chat = world.peer.call::<m::GetThreadProjection>(input).unwrap();
                chat["runs"][0]["status"] == "completed"
            });
        }
        world.helpers = world.left();
        assert_eq!(world.alive().len(), 3);
        world
    }

    fn dispatch(&self, thread: &str, mut command: Value) {
        command["threadId"] = json!(thread);
        command["commandId"] = json!(format!("{}:{thread}", command["type"]));
        self.peer.call::<m::DispatchCommand>(command).unwrap();
    }

    fn log(&self) -> String {
        std::fs::read_to_string(self.folders.path("log")).unwrap()
    }

    fn left(&self) -> Vec<u32> {
        self.log()
            .lines()
            .filter_map(|line| serde_json::from_str::<Value>(line).ok()?["helper"].as_u64())
            .map(|pid| u32::try_from(pid).unwrap())
            .collect()
    }

    fn alive(&self) -> Vec<u32> {
        alive(&self.helpers)
    }

    fn wait(&self, what: &str, look: impl Fn() -> bool) {
        let began = Instant::now();
        while !look() {
            let patient = began.elapsed() < Duration::from_secs(90);
            assert!(patient, "{what}: {}", self.log());
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

fn alive(helpers: &[u32]) -> Vec<u32> {
    let running = vanish_terminal::process::process_table().unwrap();
    let running = running.into_iter().map(|process| process.pid);
    running.filter(|pid| helpers.contains(pid)).collect()
}

fn all_end(helpers: &[u32], within: Duration) {
    let began = Instant::now();
    while !alive(helpers).is_empty() {
        assert!(
            began.elapsed() < within,
            "still there: {:?}",
            alive(helpers)
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    println!("ended after {:?}", began.elapsed());
}

#[test]
fn with_their_chats() {
    let world = World::new();
    for (agent, _) in AGENTS {
        world.dispatch(agent, json!({ "type": "thread.delete" }));
    }
    all_end(&world.helpers, Duration::from_secs(20));
    world.program.end();
}

#[test]
#[ignore = "takes the two minutes after which an idle agent ends"]
fn with_an_idle_agent() {
    let world = World::new();
    std::thread::sleep(Duration::from_secs(60));
    assert_eq!(world.alive().len(), 3);
    all_end(&world.helpers, Duration::from_secs(120));
    world.program.end();
}

#[test]
fn with_the_server() {
    let world = World::new();
    world.program.end();
    all_end(&world.helpers, Duration::from_secs(2));
}

#[test]
fn with_a_server_that_is_killed() {
    let mut world = World::new();
    world.program.child.kill().unwrap();
    all_end(&world.helpers, Duration::from_secs(5));
}
