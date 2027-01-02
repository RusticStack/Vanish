//! The task of one open session: it hands the provider's updates to the runs that follow them,
//! closes the session when nothing needs it, and records that. With no run, no retry and no
//! idle limit ahead it only waits on its two channels, so an idle server does nothing.

use std::collections::HashMap;
use std::future::pending;
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinSet;
use tokio::time::Instant;
use vanish_contracts::{
    AgentSessionState as State, ProviderInstanceId, ProviderSessionId, ProviderTurnId,
    ReleaseSessionOutcome as Outcome, RunId, ThreadId,
};

use super::release::{self, Delivery, LostWork, Reason, Released};
use super::run::{Flow, Lost, Run};
use super::stall::Stall;
use super::{Key, PROBE, Shared, bridge, media};
use crate::model::{
    IngestInput, ProviderError, ProviderResult, ProviderSession, SessionLogin, TerminalStatus,
    TurnTerminal, Update,
};

/// How long an idle session stays open; longer where a closed one cannot be resumed.
pub(super) const IDLE: Duration = Duration::from_secs(2 * 60);
pub(super) const IDLE_NO_RESUME: Duration = Duration::from_secs(30 * 60);
/// How long background work the process would survive, or a command that runs on, keeps a session
/// open.
const MAX_PIN: Duration = Duration::from_secs(4 * 60 * 60);
const CLOSE_TIMEOUT: Duration = Duration::from_secs(30);
const INTERRUPT_TIMEOUT: Duration = Duration::from_secs(15);
/// How long a release waits for its runs to be settled before it goes on.
const SETTLE_TIMEOUT: Duration = Duration::from_secs(5);

/// A request to close the session.
#[derive(Debug, Clone)]
pub(super) struct Close {
    pub reason: Reason,
    pub detail: Option<String>,
    /// The thread is taken off the session, which stops its turn first.
    pub detach: bool,
    /// Leave the session open unless all its checks confirm it is idle.
    pub unless_busy: bool,
}

pub(super) enum Command {
    Start(Box<Run>, oneshot::Sender<()>),
    Take(RunId, oneshot::Sender<Option<Box<Run>>>),
    /// The session is in use.
    Touch,
    /// A client opened the thread.
    Viewed,
    /// The network the session is connected through is gone: the idle limit counts as reached.
    /// Answers whether the session closed. The sender holds the session's open lock.
    Disconnected(oneshot::Sender<bool>),
    /// Answers whether a turn or its background work might still be running.
    Working(oneshot::Sender<bool>),
    /// A user saw this completed turn. The pump takes the lock if still idle.
    Release(RunId, oneshot::Sender<Outcome>),
    /// Answers whether the session closed. The sender holds the session's open lock.
    Close(Close, oneshot::Sender<bool>),
}

pub(super) struct Pump {
    shared: Arc<Shared>,
    key: Key,
    instance_id: ProviderInstanceId,
    session: Arc<dyn ProviderSession>,
    /// The sign-in the session was opened with.
    login: Option<Arc<dyn SessionLogin>>,
    updates: mpsc::Receiver<ProviderResult<Update>>,
    commands: mpsc::UnboundedReceiver<Command>,
    #[allow(clippy::vec_box)] // A run is large and arrives boxed.
    runs: Vec<Box<Run>>,
    /// Ordinals of the turns the provider has not ended.
    busy: HashMap<u64, RunId>,
    /// Last successful root reply that the program can resume. Reset on the next start.
    completed: Option<RunId>,
    /// When to look whether the session can close.
    idle_at: Option<Instant>,
    idle_since: Instant,
    /// The session is past its limit and stays open for the client that shows its thread.
    kept_for_viewer: bool,
    pinned_since: Option<Instant>,
    failed_checks: u32,
    stall: Stall,
}

#[derive(PartialEq, Eq)]
enum Activity {
    Idle,
    /// A detached command or a delivery can wait for up to MAX_PIN.
    Pinned,
    Busy,
    Unknown,
}

/// Why the pump stops.
enum End {
    /// Somebody who holds the open lock waits for it.
    Close(Close, oneshot::Sender<bool>),
    Release(super::shared::KeyLock, oneshot::Sender<Outcome>),
    Idle(super::shared::KeyLock),
    /// The stream failed; the runtime is gone.
    Failed(ProviderError),
    /// The stream closed.
    Closed,
}

enum Wake {
    Command(Option<Command>),
    Update(Option<ProviderResult<Update>>),
    Timer,
    /// The account was signed in to anew.
    LoginChanged,
}

impl Pump {
    pub fn new(
        shared: Arc<Shared>,
        key: Key,
        instance_id: ProviderInstanceId,
        session: Arc<dyn ProviderSession>,
        login: Option<Arc<dyn SessionLogin>>,
        updates: mpsc::Receiver<ProviderResult<Update>>,
        commands: mpsc::UnboundedReceiver<Command>,
    ) -> Self {
        let mut pump = Self {
            shared,
            key,
            instance_id,
            session,
            login,
            updates,
            commands,
            runs: Vec::new(),
            busy: HashMap::new(),
            completed: None,
            idle_at: None,
            idle_since: Instant::now(),
            kept_for_viewer: false,
            pinned_since: None,
            failed_checks: 0,
            stall: Stall::default(),
        };
        pump.arm_idle();
        pump
    }

    pub async fn run(mut self) {
        let end = loop {
            let due = [
                self.idle_at,
                self.stall.due(),
                self.runs.iter().filter_map(|run| run.next_due()).min(),
            ]
            .into_iter()
            .flatten()
            .min();
            let timer = async {
                match due {
                    Some(due) => tokio::time::sleep_until(due).await,
                    None => pending().await,
                }
            };
            let login = self.login.as_ref().filter(|_| self.kept_for_viewer);
            let login_changed = async {
                match login {
                    Some(login) => login.changed().await,
                    None => pending().await,
                }
            };
            let wake = tokio::select! {
                biased;
                command = self.commands.recv() => Wake::Command(command),
                update = self.updates.recv() => Wake::Update(update),
                () = timer => Wake::Timer,
                () = login_changed => Wake::LoginChanged,
            };
            let end = match wake {
                // Every handle is gone: the server is going down.
                Wake::Command(None) => return,
                Wake::Command(Some(command)) => self.command(command).await,
                Wake::Update(Some(Ok(update))) => {
                    self.update(update).await;
                    None
                }
                Wake::Update(Some(Err(error))) => Some(End::Failed(error)),
                Wake::Update(None) => Some(End::Closed),
                Wake::Timer => self.timer().await,
                Wake::LoginChanged => self.close_idle(Instant::now()).await,
            };
            if let Some(end) = end {
                break end;
            }
        };
        self.end(end).await;
    }

    async fn command(&mut self, command: Command) -> Option<End> {
        match command {
            Command::Start(run, reply) => {
                self.busy.insert(run.ordinal(), run.run_id().clone());
                self.completed = None;
                self.shared.attachment(&self.key, Some(State::InUse));
                self.idle_at = None;
                self.kept_for_viewer = false;
                self.pinned_since = None;
                self.runs.push(run);
                let _ = reply.send(());
            }
            Command::Take(run_id, reply) => {
                let run = self
                    .runs
                    .iter()
                    .position(|run| *run.run_id() == run_id)
                    .map(|index| self.runs.remove(index));
                if let Some(run) = &run {
                    self.busy.remove(&run.ordinal());
                    self.arm_idle();
                }
                let _ = reply.send(run);
            }
            Command::Touch => self.arm_idle(),
            Command::Disconnected(reply) => {
                if self.busy.is_empty() && self.idle(Instant::now()).await {
                    return Some(End::Close(Close::new(Reason::IdleTimeout, None), reply));
                }
                let _ = reply.send(false);
            }
            Command::Working(reply) => {
                let _ = reply.send(self.activity().await != Activity::Idle);
            }
            Command::Release(run, reply) => {
                if self.completed.as_ref() != Some(&run) {
                    let _ = reply.send(Outcome::Changed);
                } else if !self.runs.is_empty() || !self.resumable() {
                    let _ = reply.send(Outcome::InUse);
                } else {
                    let outcome = match self.checked_activity(Some(&run)).await {
                        Activity::Idle => {
                            if let Some(lock) = self.claim_idle() {
                                return Some(End::Release(lock, reply));
                            }
                            Outcome::InUse
                        }
                        Activity::Unknown => {
                            self.shared.attachment(&self.key, Some(State::Unknown));
                            Outcome::Unconfirmed
                        }
                        _ => Outcome::InUse,
                    };
                    let _ = reply.send(outcome);
                }
            }
            Command::Viewed => {
                for index in (0..self.runs.len()).rev() {
                    if let Err(lost) = self.runs[index].viewed().await {
                        self.fail(index, lost);
                    }
                }
            }
            Command::Close(close, reply) => {
                if close.unless_busy && self.activity().await != Activity::Idle {
                    let _ = reply.send(false);
                    return None;
                }
                return Some(End::Close(close, reply));
            }
        }
        None
    }

    fn timeout(&self) -> Duration {
        self.session.idle_timeout().unwrap_or_else(|| {
            if self.session.can_resume_after_restart() {
                IDLE
            } else {
                IDLE_NO_RESUME
            }
        })
    }

    /// The idle limit starts over, unless a turn is running.
    fn arm_idle(&mut self) {
        self.failed_checks = 0;
        self.idle_since = Instant::now();
        self.rest();
        if self.completed.is_some()
            && self.busy.is_empty()
            && self.runs.is_empty()
            && let Some(delay) = self.session.completed_idle_timeout()
        {
            self.idle_at = Some(self.idle_since + delay);
        }
    }

    /// Looks again after another idle limit, unless a turn is running.
    fn rest(&mut self) {
        self.kept_for_viewer = false;
        self.idle_at = self
            .busy
            .is_empty()
            .then(|| Instant::now() + self.timeout());
    }

    /// How much longer a client that shows the thread keeps the session open at most.
    fn viewed_until(&self, now: Instant) -> Option<Instant> {
        let limit = self.session.viewed_idle_timeout()?;
        let until = self.idle_since + limit;
        (self.session.idle_timeout().is_none()
            && self.session.completed_idle_timeout().is_none()
            && self.session.can_resume_after_restart()
            && now < until
            && self.shared.deps.batcher.is_viewed(&self.key.1))
        .then_some(until)
    }

    async fn timer(&mut self) -> Option<End> {
        let now = Instant::now();
        if let Some(turn_id) = self.stall.fire(now) {
            self.interrupt(turn_id);
        }
        for index in (0..self.runs.len()).rev() {
            if self.runs[index].next_due().is_none_or(|due| due > now) {
                continue;
            }
            match self.runs[index].flush_due().await {
                Ok(Flow::Done) => {
                    self.runs.remove(index);
                }
                Ok(_) => {}
                Err(lost) => self.fail(index, lost),
            }
        }
        if self.idle_at.is_some_and(|at| at <= now) {
            if let Some(until) = self.viewed_until(now) {
                self.idle_at = Some(until.min(now + self.timeout()));
                self.kept_for_viewer = true;
                return None;
            }
            return self.close_idle(now).await;
        }
        None
    }

    async fn close_idle(&mut self, now: Instant) -> Option<End> {
        if self.idle(now).await {
            if let Some(lock) = self.claim_idle() {
                return Some(End::Idle(lock));
            }
            self.rest();
        }
        None
    }

    /// The open lock excludes a new open. Holds use the registry lock instead. Close the
    /// command channel under that same lock so a late hold or turn will ask for a new session.
    fn claim_idle(&mut self) -> Option<super::shared::KeyLock> {
        let lock = self.shared.try_lock(&self.key)?;
        let registry = self.shared.registry();
        let entry = registry.sessions.get(&self.key)?;
        if Arc::strong_count(&entry.holds) != 1
            || !self.commands.is_empty()
            || !self.updates.is_empty()
        {
            return None;
        }
        self.commands.close();
        Some(lock)
    }

    /// Closes the session, unless something still needs it.
    async fn idle(&mut self, now: Instant) -> bool {
        let activity = self.checked_activity(self.completed.as_ref()).await;
        if activity == Activity::Unknown {
            let delay = (PROBE * (1 << self.failed_checks.min(5))).min(IDLE);
            self.failed_checks = self.failed_checks.saturating_add(1);
            if self.failed_checks == 2 {
                tracing::warn!(thread = %self.key.1, "cannot confirm that the session is idle, keeping it open");
            }
            self.kept_for_viewer = false;
            self.idle_at = Some(Instant::now() + delay);
            self.shared.attachment(&self.key, Some(State::Unknown));
            return false;
        }
        self.failed_checks = 0;
        if activity == Activity::Busy
            || (activity == Activity::Pinned
                && now - *self.pinned_since.get_or_insert(now) < MAX_PIN)
            || !self.commands.is_empty()
        {
            if activity != Activity::Idle {
                self.shared.attachment(&self.key, Some(State::InUse));
            }
            self.rest();
            return false;
        }
        true
    }

    /// A single deadline covers the provider, any local server and the pending delivery.
    async fn activity(&self) -> Activity {
        self.checked_activity(None).await
    }

    async fn checked_activity(&self, after: Option<&RunId>) -> Activity {
        let in_use =
            || !self.busy.is_empty() || self.shared.held(&self.key) || !self.updates.is_empty();
        if in_use() {
            return Activity::Busy;
        }
        match tokio::time::timeout(PROBE, self.probe(after)).await {
            Ok(Some(_)) if in_use() => Activity::Busy,
            Ok(Some(activity)) => activity,
            _ => Activity::Unknown,
        }
    }

    async fn probe(&self, after: Option<&RunId>) -> Option<Activity> {
        let work = self.session.work().await?;
        if work.background == Some(true) && self.session.background_tasks_end_with_process() {
            return Some(Activity::Busy);
        }
        if let Some(machine) = self.shared.machine.get() {
            let processes = self.session.processes().await?;
            if machine.has_agent_server(&self.key.1, processes).await? {
                return Some(Activity::Busy);
            }
        }
        let pinned = work.background == Some(true) || work.detached == Some(true);
        if let Some(run) = after.cloned() {
            let key = self.key.clone();
            let provider = self
                .shared
                .registry()
                .sessions
                .get(&key)?
                .provider_thread
                .id
                .clone();
            // A detached command may time out. Queued work and approvals never do.
            return self
                .shared
                .deps
                .store
                .read(move |conn| {
                    if !release::ready(conn, &key, &provider, &run)? {
                        return Ok(Activity::Busy);
                    }
                    if pinned || release::task_delivery(conn, &key.1)? == Some(Delivery::Awaited) {
                        return Ok(Activity::Pinned);
                    }
                    Ok(Activity::Idle)
                })
                .await
                .ok();
        }
        if pinned || self.delivery().await.ok()? == Some(Delivery::Awaited) {
            return Some(Activity::Pinned);
        }
        Some(Activity::Idle)
    }

    /// Where the result of the delegated task this thread worked on is, for a session whose
    /// conversation can be archived.
    async fn delivery(&self) -> Result<Option<Delivery>, crate::model::Error> {
        if !self.session.can_archive() {
            return Ok(None);
        }
        let thread_id = self.key.1.clone();
        self.shared
            .deps
            .store
            .read(move |conn| release::task_delivery(conn, &thread_id))
            .await
            .inspect_err(|error| {
                tracing::debug!(%error, "failed to read the task of an idle session");
            })
    }

    fn interrupt(&self, turn_id: ProviderTurnId) {
        let session = Arc::clone(&self.session);
        tokio::spawn(async move {
            let stopped =
                tokio::time::timeout(INTERRUPT_TIMEOUT, session.interrupt(turn_id, false)).await;
            if !matches!(stopped, Ok(Ok(()))) {
                tracing::warn!("failed to interrupt a provider turn");
            }
        });
    }

    /// Takes the run out and settles it in a task of its own: it may have to retry for long.
    fn fail(&mut self, index: usize, lost: Lost) {
        let run = self.runs.remove(index);
        self.busy.remove(&run.ordinal());
        tokio::spawn(run.fail(lost));
    }

    async fn update(&mut self, mut update: Update) {
        match &update {
            // A query process can exit under a live session, after the run's last event.
            Update::BackgroundWorkLost {
                thread_id,
                provider_thread_id,
                tasks,
                ..
            } => {
                let lost = LostWork {
                    provider_thread_id: provider_thread_id.clone(),
                    tasks: tasks.clone(),
                    item_ids: Vec::new(),
                };
                note_lost_work(&self.shared, thread_id.clone(), vec![lost]).await;
                return;
            }
            Update::CommandOutputDelta {
                thread_id,
                item_id,
                chunk,
                replace,
                ..
            } => {
                self.shared.live.command_output(
                    thread_id,
                    item_id,
                    chunk,
                    replace.unwrap_or_default(),
                );
                self.provider_activity();
                return;
            }
            Update::PromptSuggestionUpdated {
                thread_id,
                run_id,
                text,
                ..
            } => {
                self.shared.live.prompt_suggestion(thread_id, run_id, text);
                return;
            }
            Update::ContinuationRequested { driver, request } => {
                let _ = self
                    .shared
                    .continuations
                    .send((driver.clone(), request.as_ref().clone()));
                self.provider_activity();
                return;
            }
            Update::ProviderSessionUpdated {
                provider_session, ..
            } => {
                self.shared.record(&self.key, provider_session);
                // Every thread of the session shows its status.
                for thread_id in self.shared.attached(&self.key.0) {
                    self.store_for(thread_id, update.clone()).await;
                }
                return;
            }
            Update::ProviderThreadUpdated {
                provider_thread, ..
            } => self.shared.provider_thread(&self.key, provider_thread),
            _ => {}
        }
        media::measure(&mut update, || {
            let registry = self.shared.registry();
            registry.sessions.get(&self.key)?.cwd.clone()
        })
        .await;
        self.stall.track(&mut update, Instant::now());
        if let Update::TurnTerminal(terminal) = &mut update {
            self.name_memory_kill(terminal).await;
        }
        if session_scoped(&update) {
            self.store(update.clone()).await;
        } else {
            for index in (0..self.runs.len()).rev() {
                match self.runs[index].offer(&update).await {
                    Ok(Flow::Continue) => {}
                    Ok(Flow::Done) => {
                        self.runs.remove(index);
                    }
                    Ok(Flow::Interrupt(turn_id)) => self.interrupt(turn_id),
                    Err(lost) => self.fail(index, lost),
                }
            }
        }
        if let Update::TurnTerminal(terminal) = &update {
            self.ended(terminal);
        } else {
            self.provider_activity();
        }
    }

    /// A program without memory just ends; its own words say nothing of why.
    async fn name_memory_kill(&self, terminal: &mut TurnTerminal) {
        if terminal.status != TerminalStatus::Failed {
            return;
        }
        if let (Some(failure), Some(machine)) = (&mut terminal.failure, self.shared.machine.get())
            && machine.out_of_memory(&self.key.1).await
        {
            failure.message = "Killed: out of memory.".to_owned();
            failure.code = Some("oom_kill".to_owned());
        }
    }

    fn ended(&mut self, terminal: &TurnTerminal) {
        let is_root = self
            .shared
            .registry()
            .sessions
            .get(&self.key)
            .is_some_and(|entry| entry.provider_thread.id == terminal.provider_thread_id);
        if is_root
            && let Some(run) = self.busy.remove(&terminal.run_ordinal)
            && self.busy.is_empty()
        {
            if terminal.status == TerminalStatus::Completed
                && terminal.thread_disposition == crate::model::ThreadDisposition::Reusable
                && terminal.prompt_dropped != Some(true)
                && self.resumable()
            {
                self.completed = Some(run);
            }
            self.report();
        }
        self.arm_idle();
    }

    fn resumable(&self) -> bool {
        self.session.can_resume_after_restart()
            && self
                .shared
                .registry()
                .sessions
                .get(&self.key)
                .is_some_and(|entry| release::resumable(&entry.provider_thread))
    }

    fn report(&self) {
        let state = if !self.runs.is_empty() {
            State::InUse
        } else if self.completed.is_some() {
            State::Attached
        } else {
            State::Retained
        };
        self.shared.attachment(&self.key, Some(state));
    }

    fn provider_activity(&mut self) {
        self.pinned_since = None;
        if self.idle_at.is_some() {
            self.report();
            self.arm_idle();
        }
    }

    /// Stores an update that belongs to the session rather than to a run.
    async fn store(&mut self, update: Update) {
        self.store_for(self.key.1.clone(), update).await;
    }

    async fn store_for(&mut self, thread_id: ThreadId, update: Update) {
        let input = IngestInput {
            provider_session_id: self.key.0.clone(),
            provider_instance_id: self.instance_id.clone(),
            command_id: None,
            thread_id,
            run_id: None,
            node_id: None,
            update,
            write_if_run_current: None,
            write_if_provider_thread_owner: None,
        };
        if let Err(error) = self.shared.deps.ingest_input(input).await {
            tracing::warn!(%error, "failed to store a session update");
        }
    }

    async fn end(mut self, end: End) {
        // A release a caller asked for runs under the caller's lock; the others take it, and
        // hand over to a caller that holds it and asks meanwhile.
        let mut requested = None;
        let mut _lock = None;
        let stream_closed = matches!(end, End::Closed);
        let runtime_lost = matches!(end, End::Failed(_));
        let mut close = match end {
            End::Close(close, reply) => {
                requested = Some(reply);
                close
            }
            // The request can be cancelled by a disconnect while the provider closes.
            End::Release(_guard, reply) => {
                let closed = self
                    .release(Close::new(Reason::ManualShutdown, None), false, false)
                    .await;
                let _ = reply.send(if closed {
                    Outcome::Released
                } else {
                    Outcome::Unconfirmed
                });
                return;
            }
            End::Idle(lock) => {
                _lock = Some(lock);
                Close::new(Reason::IdleTimeout, None)
            }
            End::Failed(error) => Close::new(Reason::RuntimeError, Some(error.message)),
            End::Closed => {
                if self.shared.stopped(&self.key) {
                    Close::new(Reason::ManualShutdown, None)
                } else {
                    Close::new(
                        Reason::RuntimeError,
                        Some("Provider event stream ended unexpectedly.".to_owned()),
                    )
                }
            }
        };
        if requested.is_none() && _lock.is_none() {
            let lock = self.shared.lock(self.key.clone());
            tokio::pin!(lock);
            while _lock.is_none() && requested.is_none() {
                tokio::select! {
                    guard = &mut lock => _lock = Some(guard),
                    command = self.commands.recv() => match command {
                        Some(Command::Close(asked, reply)) => {
                            requested = Some(reply);
                            if asked.detach {
                                close = asked;
                            }
                        }
                        Some(_) => {}
                        None => return,
                    },
                }
            }
        }
        let graceful = stream_closed && close.reason == Reason::ManualShutdown;
        self.release(close, graceful, runtime_lost).await;
        if let Some(reply) = requested {
            let _ = reply.send(true);
        }
    }

    async fn release(mut self, close: Close, graceful: bool, runtime_lost: bool) -> bool {
        let released_at = self.shared.env.clock.now();
        let Some(entry) = self.shared.remove(&self.key) else {
            return false;
        };
        self.shared.attachment(&self.key, Some(State::Releasing));
        if close.detach {
            for run in &self.runs {
                if let Some(turn_id) = run.running_turn() {
                    self.interrupt(turn_id);
                }
            }
        }
        // What the provider already reported goes first.
        while let Ok(Ok(update)) = self.updates.try_recv() {
            self.update(update).await;
        }
        let ends_with_process = self.session.background_tasks_end_with_process();
        let lost = if close.reason == Reason::RuntimeError && ends_with_process {
            self.lost_work(&entry.record.id).await
        } else {
            Vec::new()
        };
        let mut settling = JoinSet::new();
        for run in std::mem::take(&mut self.runs) {
            if close.reason == Reason::ServerShutdown {
                continue;
            }
            if graceful {
                if run.root_turn_running() {
                    settling.spawn(run.fail(Lost::stream_ended()));
                }
                continue;
            }
            let message = close
                .detail
                .clone()
                .unwrap_or_else(|| format!("Provider session released: {}.", close.reason.text()));
            let mut lost = Lost::new(message);
            lost.runtime_lost = runtime_lost;
            lost.detached_thread = close.detach.then(|| self.key.1.clone());
            settling.spawn(run.fail(lost));
        }
        // The provider's programs list a delegated task like any conversation, so a finished one is
        // put away once its parent has the result.
        let archive = (close.reason == Reason::IdleTimeout || close.detach)
            && matches!(self.delivery().await, Ok(Some(Delivery::Done)));
        // The stream is dropped first, so that a bridge writing to it cannot hold up its close.
        drop(self.updates);
        let closing = if archive {
            self.session.close_and_archive()
        } else {
            self.session.close()
        };
        let closed = matches!(
            tokio::time::timeout(CLOSE_TIMEOUT, closing).await,
            Ok(Ok(()))
        );
        if !closed {
            tracing::warn!("a provider session did not close cleanly");
        }
        self.shared
            .attachment(&self.key, (!closed).then_some(State::Unknown));
        // Runs still retrying go on by themselves.
        if tokio::time::timeout(SETTLE_TIMEOUT, async {
            while settling.join_next().await.is_some() {}
        })
        .await
        .is_err()
        {
            settling.detach_all();
        }
        let released = Released {
            thread_id: self.key.1.clone(),
            record: entry.record,
            reason: close.reason,
            detail: close.detail,
            released_at,
            ends_with_process,
            detached: close.detach,
            status_threads: self.shared.released(&self.key, close.detach),
        };
        self.shared.deps.batcher.barrier(&self.key.1).await;
        release::write_records(&self.shared.deps.store, &self.shared.deps.ingest, released).await;
        note_lost_work(&self.shared, self.key.1.clone(), lost).await;
        closed
    }

    async fn lost_work(&self, session_id: &ProviderSessionId) -> Vec<LostWork> {
        let (thread_id, session_id) = (self.key.1.clone(), session_id.clone());
        self.shared
            .deps
            .store
            .read(move |conn| release::lost_work(conn, &thread_id, &session_id))
            .await
            .unwrap_or_else(|error| {
                tracing::warn!(%error, "failed to read the work a provider session lost");
                Vec::new()
            })
    }
}

async fn note_lost_work(shared: &Shared, thread_id: ThreadId, lost: Vec<LostWork>) {
    if lost.is_empty() {
        return;
    }
    let ingest = shared.deps.ingest.clone();
    let written = shared
        .deps
        .store
        .transact(move |tx| release::work_note(tx, &ingest, &thread_id, &lost))
        .await;
    if let Err(error) = written {
        tracing::warn!(%error, "failed to note the work a provider session lost");
    }
}

impl Close {
    pub fn new(reason: Reason, detail: Option<String>) -> Self {
        Self {
            reason,
            detail,
            detach: false,
            unless_busy: false,
        }
    }
}

/// Updates stored also when no run listens.
fn session_scoped(update: &Update) -> bool {
    use vanish_contracts::OrchestrationV2TurnItem as Item;
    match update {
        Update::ProviderThreadUpdated { session_scoped, .. }
        | Update::SubagentUpdated { session_scoped, .. } => *session_scoped == Some(true),
        Update::RuntimeRequestUpdated {
            runtime_request, ..
        } => runtime_request.provider_turn_id.is_none(),
        Update::NodeUpdated { node, .. } => {
            node.run_id.is_none() && node.runtime_request_id.is_some()
        }
        Update::TurnItemUpdated {
            turn_item,
            session_scoped,
            ..
        } => {
            *session_scoped == Some(true)
                || (bridge::item_scope(turn_item).1.is_none()
                    && matches!(
                        turn_item.as_ref(),
                        Item::ApprovalRequest(_) | Item::UserInputRequest(_)
                    ))
        }
        _ => false,
    }
}
