//! A stand-in for the core and a clock a test can set.
#![allow(dead_code, clippy::unwrap_used, clippy::indexing_slicing)]

use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use jiff::{Timestamp, ZonedDateTime};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use vanish_contracts::{ProjectId, ThreadId};
use vanish_github::pull::{Detail, PullRef};
use vanish_workflows::host::*;
use vanish_workflows::time::Clock;

#[derive(Clone)]
pub struct FakeClock {
    now: Arc<Mutex<Timestamp>>,
}

impl FakeClock {
    pub fn at(now: &str) -> Self {
        Self {
            now: Arc::new(Mutex::new(now.parse().unwrap())),
        }
    }

    pub fn set(&self, now: &str) {
        *self.now.lock().unwrap() = now.parse().unwrap();
    }

    pub fn advance(&self, by: Duration) {
        let mut now = self.now.lock().unwrap();
        *now = vanish_workflows::time::after(*now, by);
    }
}

impl Clock for FakeClock {
    fn now(&self) -> ZonedDateTime {
        self.now.lock().unwrap().in_tz("Europe/Berlin").unwrap()
    }
}

#[derive(Default)]
pub struct Seen {
    pub launches: Vec<Launch>,
    pub messages: Vec<Message>,
    pub agents: Vec<AgentStart>,
    pub interrupted: Vec<AgentTurn>,
    pub events: Vec<RunEvent>,
    /// What each next agent turn does; a turn past the end never finishes.
    pub ends: VecDeque<AgentEnd>,
    /// Launches that never return, as when the server stops in the middle of one.
    pub hang: Option<Hang>,
    /// The pull requests that are followed.
    pub pulls: Vec<(PullRef, UnboundedSender<Reading>)>,
    /// The setting that switches workflows off.
    pub off: bool,
    threads: HashMap<String, ThreadId>,
}

pub type Reading = Result<Arc<Detail>, vanish_github::Error>;

#[derive(Clone, Copy, PartialEq)]
pub enum Hang {
    BeforeAccepting,
    AfterAccepting,
}

pub struct StandIn {
    pub root: PathBuf,
    pub seen: Mutex<Seen>,
}

impl StandIn {
    pub fn new(root: PathBuf) -> Arc<Self> {
        Arc::new(Self {
            root,
            seen: Mutex::default(),
        })
    }

    fn thread_for(&self, command_id: &str) -> ThreadId {
        let mut seen = self.seen.lock().unwrap();
        let next = seen.threads.len() + 1;
        seen.threads
            .entry(command_id.to_owned())
            .or_insert_with(|| ThreadId::new(format!("thread-{next}")).unwrap())
            .clone()
    }
}

fn ready<'a, T: Send + 'a>(value: T) -> HostFuture<'a, T> {
    Box::pin(std::future::ready(value))
}

impl Host for StandIn {
    fn settings(&self) -> Settings {
        Settings {
            workflows_enabled: !self.seen.lock().unwrap().off,
            skipped_runs_kept: 2,
        }
    }

    fn project<'a>(&'a self, _: &'a str) -> HostResult<'a, Option<Project>> {
        ready(Ok(Some(Project {
            id: ProjectId::new("project-1").unwrap(),
            root: self.root.clone(),
        })))
    }

    fn repository<'a>(&'a self, _: &'a str) -> HostResult<'a, Option<Repository>> {
        ready(Ok(None))
    }

    fn follow_pull_request(&self, pull: PullRef) -> UnboundedReceiver<Reading> {
        let (sender, readings) = unbounded_channel();
        self.seen.lock().unwrap().pulls.push((pull, sender));
        readings
    }

    fn thread<'a>(&'a self, _: &'a ThreadId) -> HostResult<'a, Option<Thread>> {
        ready(Ok(Some(Thread {
            project_id: ProjectId::new("project-1").unwrap(),
            deleted: false,
            archived: false,
            worktree_path: None,
        })))
    }

    fn launch_thread(&self, launch: Launch) -> HostResult<'_, ThreadId> {
        let hang = self.seen.lock().unwrap().hang;
        let thread =
            (hang != Some(Hang::BeforeAccepting)).then(|| self.thread_for(&launch.command_id));
        self.seen.lock().unwrap().launches.push(launch);
        match thread {
            Some(thread) if hang.is_none() => ready(Ok(thread)),
            _ => Box::pin(std::future::pending()),
        }
    }

    fn send_message(&self, message: Message) -> HostResult<'_, bool> {
        self.seen.lock().unwrap().messages.push(message);
        ready(Ok(false))
    }

    fn command_thread<'a>(&'a self, command_id: &'a str) -> HostResult<'a, Option<ThreadId>> {
        let thread = self.seen.lock().unwrap().threads.get(command_id).cloned();
        ready(Ok(thread))
    }

    fn unread_steer<'a>(&'a self, _: &'a ThreadId, _: &'a str) -> HostResult<'a, bool> {
        ready(Ok(false))
    }

    fn unfinished_occurrence<'a>(
        &'a self,
        _: &'a str,
        _: &'a ThreadId,
        _: bool,
    ) -> HostResult<'a, Option<Occurrence>> {
        ready(Ok(None))
    }

    fn steer_queued<'a>(&'a self, _: &'a ThreadId, _: &'a str, _: &'a str) -> HostResult<'a, bool> {
        ready(Ok(false))
    }

    fn turn_change<'a>(
        &'a self,
        _: &'a ThreadId,
        _: &'a str,
        _: bool,
    ) -> HostFuture<'a, TurnChange> {
        ready(TurnChange::Completed)
    }

    fn consume_secret<'a>(&'a self, _: &'a str, _: &'a ProjectId) -> HostResult<'a, String> {
        ready(Ok("shared-secret".to_owned()))
    }

    fn start_agent(&self, start: AgentStart) -> HostResult<'_, AgentTurn> {
        let thread = start
            .thread_id
            .as_ref()
            .map_or_else(|| self.thread_for(&start.key), Clone::clone);
        let turn = AgentTurn {
            thread_id: thread.to_string(),
            turn_id: start.key.clone(),
            environment_id: start.environment.clone(),
        };
        self.seen.lock().unwrap().agents.push(start);
        ready(Ok(turn))
    }

    fn agent_end<'a>(&'a self, _: &'a AgentTurn, _: Option<Duration>) -> HostFuture<'a, AgentEnd> {
        match self.seen.lock().unwrap().ends.pop_front() {
            Some(end) => ready(end),
            None => Box::pin(std::future::pending()),
        }
    }

    fn interrupt_agent<'a>(&'a self, turn: &'a AgentTurn) -> HostResult<'a, ()> {
        self.seen.lock().unwrap().interrupted.push(turn.clone());
        ready(Ok(()))
    }

    fn notify(&self, event: RunEvent) {
        self.seen.lock().unwrap().events.push(event);
    }
}

pub fn input<T: serde::de::DeserializeOwned>(value: serde_json::Value) -> T {
    serde_json::from_value(value).unwrap()
}

pub fn model() -> serde_json::Value {
    serde_json::json!({ "instanceId": "claudeAgent", "model": "stand-in" })
}
