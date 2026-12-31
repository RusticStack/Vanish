//! Everything known about one app-server's threads and turns, owned by [`super::process`].

use std::collections::{HashMap, HashSet, VecDeque};
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Weak};

use serde_json::Value;
use tokio::sync::mpsc::error::TrySendError;
use tokio::sync::{mpsc, watch};
use tokio::time::Instant;
use url::Url;
use vanish_codex::{Codex, Event, EventKind, Received};
use vanish_contracts::{
    DateTimeUtc, OrchestrationV2ProviderSession, OrchestrationV2ProviderThread, ThreadId,
};

use super::Shared;
use super::process::Process;
use super::usage::UsageState;
use crate::model::{ProviderError, ProviderErrorKind, ProviderResult, Update};

/// A change to the state, sent by a session or by finished work of the process.
pub(super) type Job = Box<dyn FnOnce(&mut State) + Send>;
/// Work that waits for Codex beside the actor and then changes the state.
pub(super) type Task = Pin<Box<dyn Future<Output = Job> + Send>>;

/// Notifications of a thread no session has registered yet are kept this far.
const MAX_EARLY_PER_THREAD: usize = 64;
const MAX_EARLY_THREADS: usize = 32;

/// One open native thread.
pub(super) struct Session {
    pub native_id: String,
    pub thread_id: ThreadId,
    pub provider_thread: OrchestrationV2ProviderThread,
    pub provider_session: OrchestrationV2ProviderSession,
    pub turns: super::turns::SessionTurns,
    pub requests: super::requests::SessionRequests,
    /// Extra context of the last turn, restored after a compaction on older Codex.
    pub context: Option<serde_json::Map<String, Value>>,
    pub loaded: super::open::LoadedConfig,
    /// MCP servers Codex is still starting.
    pub starting_servers: HashSet<String>,
    out: Outbox,
}

impl Session {
    /// When the wait for the next goal turn ends.
    pub(super) fn goal_deadline(&self) -> Option<Instant> {
        self.turns.goals.hold.as_ref()?.deadline
    }
}

struct Outbox {
    tx: mpsc::Sender<ProviderResult<Update>>,
    queue: VecDeque<ProviderResult<Update>>,
    /// A task waits for room in the channel.
    waiting: bool,
    /// The session ended: it goes once the queue is delivered.
    ended: bool,
}

pub(super) struct State {
    pub shared: Arc<Shared>,
    pub codex: Codex,
    process: Weak<Process>,
    pub sessions: HashMap<u64, Session>,
    last_token: u64,
    /// Native thread id to session, subagent threads included.
    pub threads: HashMap<String, u64>,
    /// Active and settled turns by native turn id.
    pub turns: HashMap<String, super::turns::Turn>,
    pub usage: HashMap<String, UsageState>,
    pub subagents: super::subagents::Subagents,
    spawned: Vec<Task>,
    early: HashMap<String, Vec<(String, Value)>>,
    /// The account's allowance as last reported.
    pub rate_limits: Value,
    /// Threads compacted since their last turn ended.
    pub compacted: HashSet<String>,
    /// Commands the user stopped: their end asks for no new turn.
    pub user_stopped: HashSet<String>,
    /// Codex's own sign-ins to MCP servers by the server's name, each good for every thread.
    pub mcp_sign_ins: HashMap<String, McpSignIn>,
    /// Names waiting for Codex to finish its resumes, by session; the latest wins.
    pub deferred_names: HashMap<u64, String>,
    finished: bool,
}

/// A sign-in Codex waits for at an address of its own.
#[derive(Clone)]
pub(super) struct McpSignIn {
    pub redirect: Url,
    pub state: String,
    /// Whether it succeeded, once Codex says so.
    pub end: watch::Sender<Option<bool>>,
}

impl State {
    pub(super) fn new(shared: Arc<Shared>, codex: Codex, process: Weak<Process>) -> Self {
        Self {
            shared,
            codex,
            process,
            sessions: HashMap::new(),
            last_token: 0,
            threads: HashMap::new(),
            turns: HashMap::new(),
            usage: HashMap::new(),
            subagents: super::subagents::Subagents::default(),
            spawned: Vec::new(),
            early: HashMap::new(),
            rate_limits: Value::Null,
            compacted: HashSet::new(),
            user_stopped: HashSet::new(),
            mcp_sign_ins: HashMap::new(),
            deferred_names: HashMap::new(),
            finished: false,
        }
    }

    pub(super) fn now(&self) -> DateTimeUtc {
        self.shared.env.clock.now()
    }

    // Sessions

    pub(super) fn add_session(
        &mut self,
        native_id: String,
        thread_id: ThreadId,
        provider_thread: OrchestrationV2ProviderThread,
        provider_session: OrchestrationV2ProviderSession,
        loaded: super::open::LoadedConfig,
        tx: mpsc::Sender<ProviderResult<Update>>,
    ) -> u64 {
        self.last_token += 1;
        let token = self.last_token;
        let session = Session {
            native_id: native_id.clone(),
            thread_id,
            provider_thread,
            provider_session,
            turns: Default::default(),
            requests: Default::default(),
            context: None,
            loaded,
            starting_servers: HashSet::new(),
            out: Outbox {
                tx,
                queue: VecDeque::new(),
                waiting: false,
                ended: false,
            },
        };
        self.sessions.insert(token, session);
        self.threads.insert(native_id, token);
        token
    }

    /// Ends a session. True when the process has nothing left to serve.
    pub(super) fn remove_session(&mut self, token: u64) -> bool {
        if self.sessions.remove(&token).is_some() {
            self.threads.retain(|thread, owner| {
                if *owner != token {
                    return true;
                }
                self.usage.remove(thread);
                self.compacted.remove(thread);
                self.subagents.remove_thread(thread);
                false
            });
            self.turns.retain(|_, turn| turn.session != token);
            self.subagents.remove_session(token);
        }
        self.idle()
    }

    fn idle(&self) -> bool {
        self.sessions.is_empty()
            && self
                .process
                .upgrade()
                .is_none_or(|process| process.opening.load(Ordering::SeqCst) == 0)
    }

    /// Closes the process when nothing uses it.
    pub(super) fn close_if_idle(&mut self) {
        if self.idle() {
            self.finish();
        }
    }

    fn finish(&mut self) {
        self.finished = true;
        if let Some(process) = self.process.upgrade() {
            process.close();
        }
    }

    pub(super) fn finished(&self) -> bool {
        self.finished
    }

    /// The process itself, for work that outlives one message.
    pub(super) fn handle(&self) -> Option<Arc<Process>> {
        self.process.upgrade()
    }

    // Updates

    /// Ends the session's update stream; it goes once what is queued is delivered.
    pub(super) fn close_stream(&mut self, token: u64) {
        if let Some(session) = self.sessions.get_mut(&token) {
            session.out.ended = true;
        }
    }

    pub(super) fn emit(&mut self, token: u64, update: Update) {
        if let Some(session) = self.sessions.get_mut(&token)
            && !session.out.ended
        {
            session.out.queue.push_back(Ok(update));
        }
    }

    pub(super) fn emit_all(&mut self, token: u64, updates: impl IntoIterator<Item = Update>) {
        for update in updates {
            self.emit(token, update);
        }
    }

    /// Ends the session's update stream with an error.
    pub(super) fn fail_session(&mut self, token: u64, error: ProviderError) {
        if let Some(session) = self.sessions.get_mut(&token)
            && !session.out.ended
        {
            session.out.queue.push_back(Err(error));
            session.out.ended = true;
        }
    }

    pub(super) fn backlog(&self) -> usize {
        self.sessions
            .values()
            .map(|session| session.out.queue.len())
            .sum()
    }

    /// Hands queued updates to their channels, as far as they take them.
    pub(super) fn flush(&mut self) {
        let mut gone = Vec::new();
        for (token, session) in &mut self.sessions {
            let out = &mut session.out;
            if out.waiting {
                continue;
            }
            while let Some(item) = out.queue.pop_front() {
                match out.tx.try_send(item) {
                    Ok(()) => {}
                    Err(TrySendError::Full(item)) => {
                        out.queue.push_front(item);
                        out.waiting = true;
                        let tx = out.tx.clone();
                        let token = *token;
                        self.spawned.push(Box::pin(async move {
                            let permit = tx.reserve_owned().await.ok();
                            Box::new(move |state: &mut State| state.resume(token, permit)) as Job
                        }));
                        break;
                    }
                    Err(TrySendError::Closed(_)) => out.queue.clear(),
                }
            }
            if out.ended && out.queue.is_empty() {
                gone.push(*token);
            }
        }
        for token in gone {
            if self.remove_session(token) {
                self.finish();
            }
        }
    }

    fn resume(&mut self, token: u64, permit: Option<mpsc::OwnedPermit<ProviderResult<Update>>>) {
        let Some(session) = self.sessions.get_mut(&token) else {
            return;
        };
        session.out.waiting = false;
        match permit {
            Some(permit) => {
                if let Some(item) = session.out.queue.pop_front() {
                    permit.send(item);
                }
            }
            None => session.out.queue.clear(),
        }
    }

    // Work and timers

    pub(super) fn is_resuming(&self) -> bool {
        self.process
            .upgrade()
            .is_some_and(|process| process.is_resuming())
    }

    pub(super) fn spawn<F>(&mut self, work: F)
    where
        F: Future<Output = Job> + Send + 'static,
    {
        self.spawned.push(Box::pin(work));
    }

    pub(super) fn take_spawned(&mut self) -> Vec<Task> {
        std::mem::take(&mut self.spawned)
    }

    /// The next time something is to be done by itself; `None` while idle.
    pub(super) fn next_deadline(&self) -> Option<Instant> {
        let turns = self
            .turns
            .values()
            .filter_map(super::turns::Turn::next_deadline);
        let goals = self.sessions.values().filter_map(Session::goal_deadline);
        turns.chain(goals).min()
    }

    pub(super) fn on_timer(&mut self, now: Instant) {
        let due: Vec<String> = self
            .turns
            .iter()
            .filter(|(_, turn)| turn.next_deadline().is_some_and(|at| at <= now))
            .map(|(id, _)| id.clone())
            .collect();
        for turn_id in due {
            self.turn_timer(&turn_id, now);
        }
        self.goal_timers(now);
    }

    // Codex

    pub(super) fn receive(&mut self, received: Received) {
        match received {
            Received::Notification { method, params } => self.notification(&method, params),
            Received::Event(event) => self.event(event),
            Received::Closed(error) => self.closed(Some(&error)),
        }
    }

    fn event(&mut self, event: Event) {
        match event.kind {
            EventKind::ApprovalRequested(request) => {
                let thread = event.thread_id.as_deref();
                self.approval_requested(thread, event.turn_id.as_deref(), request);
            }
            EventKind::QuestionsAsked(request) => {
                let thread = event.thread_id.as_deref();
                self.questions_asked(thread, event.turn_id.as_deref(), request);
            }
            EventKind::RequestResolved { request_id } => self.request_resolved(&request_id),
            _ => {}
        }
    }

    pub(super) fn notification(&mut self, method: &str, params: Value) {
        if method.starts_with("account/") || method.starts_with("mcpServer/oauthLogin") {
            self.account_notification(method, &params);
            return;
        }
        let Some(thread_id) = params["threadId"]
            .as_str()
            .or_else(|| params["thread"]["id"].as_str())
            .map(str::to_owned)
        else {
            return;
        };
        if !self.threads.contains_key(&thread_id) && !self.subagents.knows(&thread_id) {
            self.keep_early(thread_id, method, params);
            return;
        }
        self.thread_notification(&thread_id, method, &params);
    }

    fn keep_early(&mut self, thread_id: String, method: &str, params: Value) {
        if !self.early.contains_key(&thread_id) && self.early.len() >= MAX_EARLY_THREADS {
            self.early.clear();
        }
        let kept = self.early.entry(thread_id).or_default();
        if kept.len() < MAX_EARLY_PER_THREAD {
            kept.push((method.to_owned(), params));
        }
    }

    /// The notifications kept for a thread that just became known.
    pub(super) fn replay_early(&mut self, thread_id: &str) {
        for (method, params) in self.early.remove(thread_id).unwrap_or_default() {
            self.thread_notification(thread_id, &method, &params);
        }
    }

    pub(super) fn closed(&mut self, error: Option<&vanish_codex::Error>) {
        let cause = error.map(ToString::to_string);
        let tokens: Vec<u64> = self.sessions.keys().copied().collect();
        for token in tokens {
            let mut failure = ProviderError::new(
                ProviderErrorKind::EventStream,
                "Provider event stream failed.",
            );
            failure.cause.clone_from(&cause);
            self.fail_session(token, failure);
        }
        if let Some(process) = self.process.upgrade() {
            process.close();
        }
        if self.sessions.is_empty() {
            self.finish();
        }
    }

    pub(super) fn shut_down(&mut self) {
        self.sessions.clear();
        self.finish();
    }
}
