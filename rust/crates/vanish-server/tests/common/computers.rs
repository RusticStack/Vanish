//! Two computers of one person: each a server of its own with its own folders on this one.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use vanish_client::contracts::methods as m;

use crate::common::{Folders, Program};
use crate::fakes;
use crate::peer::Peer;

/// The address of both repositories, which tells that they are the same one.
pub const ORIGIN: &str = "https://example.com/acme/app.git";

pub fn git(folder: &Path, arguments: &[&str]) -> String {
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

pub fn wait<T>(what: &str, mut look: impl FnMut() -> Option<T>) -> T {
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
pub struct Computer {
    pub folders: Folders,
    pub program: Option<Program>,
    peer: Option<Peer>,
    /// Stand-ins for the vendors' programs instead of the replay agent.
    has_vendors: bool,
}

impl Computer {
    pub fn new(name: &str) -> Self {
        Self::with(name, false)
    }

    /// One whose agents are stand-ins for the vendors' programs. They log to [`Self::log`].
    pub fn with_vendors(name: &str) -> Self {
        Self::with(name, true)
    }

    fn with(name: &str, has_vendors: bool) -> Self {
        let folders = Folders::new();
        let mut computer = Self {
            folders,
            program: None,
            peer: None,
            has_vendors,
        };
        if has_vendors {
            fakes::install_vendors(computer.folders.root.path(), &computer.log());
        }
        computer.start(name);
        computer
    }

    pub fn log(&self) -> PathBuf {
        self.folders.path("log")
    }

    fn list(&self) -> PathBuf {
        self.folders.path("others.json")
    }

    pub fn start(&mut self, name: &str) {
        let list = self.list();
        let program = self.folders.start_with(|command| {
            command
                .env("VANISH_OTHER_COMPUTERS", list)
                .env("VANISH_ENVIRONMENT_LABEL", name)
                .env("VANISH_REPLAY_PAUSE", "20");
            if self.has_vendors {
                command
                    .env_remove("VANISH_REPLAY")
                    .env("VANISH_FAKE_PROGRAMS", self.folders.root.path());
            }
        });
        self.peer = Some(Peer::connect(&program));
        self.program = Some(program);
    }

    /// Without a word to anybody, as in a power cut.
    pub fn kill(&mut self) {
        self.peer = None;
        self.program = None;
    }

    pub fn peer(&self) -> &Peer {
        self.peer.as_ref().unwrap()
    }

    pub fn knows(&self, other: &Self) {
        let port = other.program.as_ref().unwrap().port;
        let list = json!([{ "name": "other", "host": "127.0.0.1", "port": port }]);
        std::fs::write(self.list(), list.to_string()).unwrap();
    }

    pub fn thread(&self, id: &str) -> Value {
        self.peer()
            .call::<m::GetThreadProjection>(json!({ "threadId": id }))
            .unwrap()
    }

    pub fn handoff(&self) -> Value {
        self.thread("thread-one")["thread"]["handoff"].clone()
    }

    pub fn wait_for_state(&self, state: &str) -> Value {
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

    pub fn start_move(&self, to: &str) -> Value {
        let input = json!({ "threadId": "thread-one", "environmentId": to });
        self.peer().call::<m::ThreadHandoffStart>(input).unwrap()
    }

    pub fn wait_until_idle(&self, id: &str) -> Value {
        wait("the agent does not finish", || {
            let chat = self.thread(id);
            let runs = chat["runs"].as_array()?;
            let done = !runs.is_empty() && runs.iter().all(|run| run["status"] == "completed");
            done.then_some(chat)
        })
    }
}
