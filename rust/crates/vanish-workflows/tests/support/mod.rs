//! A stand-in for the core and a clock a test can set.
#![allow(dead_code, clippy::unwrap_used, clippy::indexing_slicing)]

use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use jiff::{Timestamp, ZonedDateTime};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio::sync::oneshot;
use vanish_contracts::{ProjectId, ThreadId};
use vanish_github::pull::{Detail, PullRef};
use vanish_workflows::host::*;
use vanish_workflows::time::Clock;

#[derive(Clone)]
pub struct FakeClock {
    now: Arc<Mutex<Timestamp>>,
    jump: Arc<Mutex<Option<Duration>>>,
}

impl FakeClock {
    pub fn at(now: &str) -> Self {
        Self {
            now: Arc::new(Mutex::new(now.parse().unwrap())),
            jump: Arc::default(),
        }
    }

    pub fn set(&self, now: &str) {
        *self.now.lock().unwrap() = now.parse().unwrap();
    }

    pub fn advance(&self, by: Duration) {
        let mut now = self.now.lock().unwrap();
        *now = vanish_workflows::time::after(*now, by);
    }

    pub fn advance_after_next_read(&self, by: Duration) {
        *self.jump.lock().unwrap() = Some(by);
    }
}

impl Clock for FakeClock {
    fn now(&self) -> ZonedDateTime {
        let at = *self.now.lock().unwrap();
        if let Some(by) = self.jump.lock().unwrap().take() {
            self.advance(by);
        }
        at.in_tz("Europe/Berlin").unwrap()
    }
}

#[derive(Default)]
pub struct Seen {
    pub launch_reply: Option<oneshot::Receiver<()>>,
    pub held: bool,
    pub failed_turn: Option<oneshot::Receiver<()>>,
    pub launches: Vec<Launch>,
    pub messages: Vec<Message>,
    pub agents: Vec<AgentStart>,
    pub interrupted: Vec<AgentTurn>,
    pub started: Option<oneshot::Sender<AgentStart>>,
    pub reply: Option<oneshot::Receiver<()>>,
    pub stops: Option<UnboundedSender<Stop>>,
    pub hold_stop: bool,
    pub events: Vec<RunEvent>,
    /// What each next agent turn does; a turn past the end never finishes.
    pub ends: VecDeque<AgentEnd>,
    /// Launches that never return, as when the server stops in the middle of one.
    pub hang: Option<Hang>,
    pub starting: bool,
    pub lost_reply: bool,
    pub receipt_error: Option<HostError>,
    pub lookups: Vec<String>,
    /// The pull requests that are followed.
    pub pulls: Vec<(PullRef, UnboundedSender<Reading>)>,
    /// The setting that switches workflows off.
    pub off: bool,
    pub settings_reads: usize,
    threads: HashMap<String, ThreadId>,
}

pub type Reading = Result<Arc<Detail>, vanish_github::Error>;

#[derive(Debug, PartialEq, Eq)]
pub enum Stop {
    Launch(AgentLaunch),
    Turn(AgentTurn),
}

#[derive(Clone, Copy, PartialEq)]
pub enum Hang {
    BeforeAccepting,
    AfterAccepting,
}

pub struct StandIn {
    pub root: PathBuf,
    pub seen: Mutex<Seen>,
    pub launched: tokio::sync::Notify,
    pub looked_up: tokio::sync::Notify,
}

impl StandIn {
    pub fn new(root: PathBuf) -> Arc<Self> {
        Arc::new(Self {
            root,
            seen: Mutex::default(),
            launched: tokio::sync::Notify::new(),
            looked_up: tokio::sync::Notify::new(),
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

    fn stop(&self, target: Stop) -> HostResult<'_, ()> {
        let seen = self.seen.lock().unwrap();
        if let Some(stops) = &seen.stops {
            stops.send(target).unwrap();
        }
        if seen.hold_stop {
            return Box::pin(std::future::pending());
        }
        ready(Ok(()))
    }
}

fn ready<'a, T: Send + 'a>(value: T) -> HostFuture<'a, T> {
    Box::pin(std::future::ready(value))
}

impl Host for StandIn {
    fn settings(&self) -> Settings {
        let mut seen = self.seen.lock().unwrap();
        seen.settings_reads += 1;
        Settings {
            workflows_enabled: !seen.off,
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
        let (hang, starting, lost) = {
            let seen = self.seen.lock().unwrap();
            (seen.hang, seen.starting, seen.lost_reply)
        };
        let thread = (!starting && hang != Some(Hang::BeforeAccepting))
            .then(|| self.thread_for(&launch.command_id));
        self.seen.lock().unwrap().launches.push(launch);
        self.launched.notify_one();
        match thread {
            None if starting => ready(Err(HostError::Starting)),
            Some(_) if lost => ready(Err(HostError::Failed("Reply lost.".to_owned()))),
            Some(thread) if hang.is_none() => {
                let reply = self.seen.lock().unwrap().launch_reply.take();
                Box::pin(async move {
                    if let Some(wait) = reply {
                        wait.await.unwrap();
                    }
                    Ok(thread)
                })
            }
            _ => Box::pin(std::future::pending()),
        }
    }

    fn send_message(&self, message: Message) -> HostResult<'_, bool> {
        let mut seen = self.seen.lock().unwrap();
        if !matches!(seen.receipt_error, Some(HostError::Rejected(_))) {
            seen.threads
                .insert(message.command_id.clone(), message.thread_id.clone());
        }
        seen.messages.push(message);
        if seen.held {
            return ready(Ok(true));
        }
        if seen.lost_reply {
            ready(Err(HostError::Failed("Reply lost.".to_owned())))
        } else {
            ready(Ok(false))
        }
    }

    fn command_thread<'a>(&'a self, command_id: &'a str) -> HostResult<'a, Option<ThreadId>> {
        let mut seen = self.seen.lock().unwrap();
        seen.lookups.push(command_id.to_owned());
        self.looked_up.notify_one();
        match seen.receipt_error.clone() {
            Some(error) => ready(Err(error)),
            None => ready(Ok(seen.threads.get(command_id).cloned())),
        }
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
        ready(Ok(self
            .seen
            .lock()
            .unwrap()
            .held
            .then_some(Occurrence::Held)))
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
        if let Some(reply) = self.seen.lock().unwrap().failed_turn.take() {
            return Box::pin(async move {
                reply.await.unwrap();
                TurnChange::Failed("Agent stopped".into())
            });
        }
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
        let mut seen = self.seen.lock().unwrap();
        if let Some(starting) = seen.started.take() {
            starting.send(start.clone()).unwrap();
        }
        seen.agents.push(start);
        let reply = seen.reply.take();
        Box::pin(async move {
            if let Some(reply) = reply
                && reply.await.is_err()
            {
                return Err(HostError::Unconfirmed("The reply was lost.".to_owned()));
            }
            Ok(turn)
        })
    }

    fn agent_end<'a>(&'a self, _: &'a AgentTurn, _: Option<Duration>) -> HostFuture<'a, AgentEnd> {
        match self.seen.lock().unwrap().ends.pop_front() {
            Some(end) => ready(end),
            None => Box::pin(std::future::pending()),
        }
    }

    fn interrupt_agent<'a>(&'a self, turn: &'a AgentTurn) -> HostResult<'a, ()> {
        self.seen.lock().unwrap().interrupted.push(turn.clone());
        self.stop(Stop::Turn(turn.clone()))
    }

    fn cancel_launch<'a>(&'a self, launch: &'a AgentLaunch) -> HostResult<'a, ()> {
        self.stop(Stop::Launch(launch.clone()))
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
