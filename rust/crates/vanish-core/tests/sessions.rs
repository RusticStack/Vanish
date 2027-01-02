//! Runs driven by a scripted provider: what a turn's updates leave in the store, how a session
//! closes, and what a failing provider does to its run.

use std::net::{IpAddr, Ipv4Addr};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Value, json};
use tokio::sync::{Notify, mpsc};
use vanish_contracts::{
    AgentSessionState as Attachment, DateTimeUtc, OrchestrationV2Actor,
    OrchestrationV2ProviderCapabilities, OrchestrationV2ProviderFailure,
    OrchestrationV2ProviderSession, OrchestrationV2ProviderThread, OrchestrationV2RunStatus,
    OrchestrationV2TurnItem, ProviderDriverKind, ProviderInstanceId, ProviderSessionId,
    ProviderTurnId, ReleaseSessionInput, ReleaseSessionOutcome as Released, RunId,
    ServerProviderAuth, ServerSettings, ThreadId,
};
use vanish_core::Env;
use vanish_core::dispatch::{CommandSink as _, Dispatcher};
use vanish_core::model::{
    BoxFuture, DomainEvent, ForkInput, IngestInput, OpenSession, Opened, ProviderAdapter,
    ProviderError, ProviderErrorKind, ProviderResult, ProviderSession, Records, RequestAnswer,
    RollbackTarget, RuntimePolicy, SessionLogin, SessionWork, SteerInput, TerminalStatus,
    ThreadDisposition, TurnInput, TurnMessage, TurnTerminal, Update,
};
use vanish_core::sessions::{Machine, Sessions};
use vanish_core::store::{Store, reads};
use vanish_core::streams::Live;
use vanish_core::testing::{FixedClock, FixedSettings, Fixture, compare, decode, folder, time};
use vanish_db::Database;

type Outcome = Result<(), Box<dyn std::error::Error>>;
type Sender = mpsc::Sender<ProviderResult<Update>>;

/// What the scripted provider does with a turn.
#[derive(Clone, Copy)]
enum Script {
    Answer,
    /// Keep the recorded fixture's queued follow-up.
    Queued,
    /// A durable reply with a provider-specific grace period.
    Resume(Duration),
    /// Answers after the agent's program refused a call.
    Denied,
    LostThread,
    Refuse,
    Crash,
    CrashWithCommand,
    /// Starts the turn and says nothing more.
    Hang,
    /// Ends the turn as a recorded run ended.
    End(TerminalStatus),
    /// Says that its program ended.
    Exit,
}

struct Fake {
    script: Script,
    /// What [`Script::End`] reports with a failed turn.
    failure: Option<Box<OrchestrationV2ProviderFailure>>,
    running: Value,
    thread: OrchestrationV2ProviderThread,
    session: OrchestrationV2ProviderSession,
    instance_id: ProviderInstanceId,
    driver: ProviderDriverKind,
    /// How long its sessions stay open idle, when they have a limit of their own.
    idle: Option<Duration>,
    /// Told when the account is signed in to anew.
    signed_in: Arc<Notify>,
    /// A command of an earlier turn still runs.
    detached: Arc<AtomicBool>,
    closed: Arc<AtomicUsize>,
    checks: Arc<Checks>,
    /// The stream of the last session opened.
    stream: Arc<Mutex<Option<Sender>>>,
}

struct FakeSession {
    script: Script,
    /// What [`Script::End`] reports with a failed turn.
    failure: Option<Box<OrchestrationV2ProviderFailure>>,
    running: Value,
    idle: Option<Duration>,
    detached: Arc<AtomicBool>,
    updates: Mutex<Option<Sender>>,
    closed: Arc<AtomicUsize>,
    checks: Arc<Checks>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Check {
    Work,
    Processes,
    Ports,
}

#[derive(Default)]
struct Checks {
    selected: Mutex<Option<Check>>,
    answer: AtomicBool,
    failed: Mutex<Option<Check>>,
    count: AtomicUsize,
    asked: Notify,
    closed: Notify,
    fail_close: AtomicBool,
    no_resume: AtomicBool,
}

impl Checks {
    async fn read(&self, what: Check) -> Option<()> {
        let selected = self.selected.lock().ok().and_then(|check| *check);
        if selected == Some(what) {
            self.count.fetch_add(1, Ordering::SeqCst);
            self.asked.notify_one();
            if !self.answer.load(Ordering::SeqCst) {
                std::future::pending::<()>().await;
            }
        }
        (*self.failed.lock().ok()? != Some(what)).then_some(())
    }

    async fn next(&self) -> Outcome {
        tokio::time::timeout(Duration::from_secs(20), self.asked.notified()).await?;
        Ok(())
    }
}

struct Login(Arc<Notify>);

impl SessionLogin for Login {
    fn is_current(&self, _: Option<&ServerProviderAuth>) -> bool {
        true
    }

    fn changed(&self) -> BoxFuture<'_, ()> {
        Box::pin(self.0.notified())
    }
}

/// The computer the sessions run on.
struct Computer {
    checks: Arc<Checks>,
    serves: AtomicBool,
    /// No memory is left for an agent.
    is_full: AtomicBool,
    address: Mutex<IpAddr>,
}

impl Machine for Computer {
    fn has_agent_server<'a>(
        &'a self,
        _: &'a ThreadId,
        processes: Vec<u32>,
    ) -> BoxFuture<'a, Option<bool>> {
        Box::pin(async move {
            self.checks.read(Check::Ports).await?;
            Some(self.serves.load(Ordering::SeqCst) && processes == PROCESSES)
        })
    }

    fn internet_address(&self) -> Option<IpAddr> {
        self.address.lock().ok().map(|address| *address)
    }

    fn out_of_memory<'a>(&'a self, _: &'a ThreadId) -> BoxFuture<'a, bool> {
        Box::pin(async { self.is_full.load(Ordering::SeqCst) })
    }

    /// Everything but a tunnel.
    fn are_on_network_cards(&self, addresses: &[IpAddr]) -> bool {
        !addresses.contains(&TUNNEL)
    }
}

/// Those of every session.
const PROCESSES: [u32; 2] = [100, 101];
const HOME: IpAddr = IpAddr::V4(Ipv4Addr::new(192, 168, 0, 7));
const OFFICE: IpAddr = IpAddr::V4(Ipv4Addr::new(10, 0, 0, 7));
const TUNNEL: IpAddr = IpAddr::V4(Ipv4Addr::new(100, 64, 0, 7));

impl ProviderAdapter for Fake {
    fn instance_id(&self) -> &ProviderInstanceId {
        &self.instance_id
    }

    fn driver(&self) -> &ProviderDriverKind {
        &self.driver
    }

    fn capabilities(&self) -> OrchestrationV2ProviderCapabilities {
        self.session.capabilities.clone()
    }

    fn login(&self) -> Option<Arc<dyn SessionLogin>> {
        Some(Arc::new(Login(Arc::clone(&self.signed_in))))
    }

    fn open(&self, request: OpenSession) -> BoxFuture<'_, ProviderResult<Opened>> {
        let (updates, receiver) = mpsc::channel(16);
        if let Ok(mut stream) = self.stream.lock() {
            *stream = Some(updates.clone());
        }
        let session = FakeSession {
            script: self.script,
            failure: self.failure.clone(),
            running: self.running.clone(),
            idle: self.idle,
            detached: Arc::clone(&self.detached),
            updates: Mutex::new(Some(updates)),
            closed: Arc::clone(&self.closed),
            checks: Arc::clone(&self.checks),
        };
        let mut record = self.session.clone();
        record.id = request.provider_session_id;
        Box::pin(async move {
            Ok(Opened {
                session: Arc::new(session),
                provider_thread: Box::new(self.thread.clone()),
                provider_session: Box::new(record),
                updates: receiver,
            })
        })
    }
}

fn unsupported<'a, T: Send + 'a>() -> BoxFuture<'a, ProviderResult<T>> {
    Box::pin(async {
        Err(ProviderError::new(
            ProviderErrorKind::Protocol,
            "not scripted",
        ))
    })
}

impl ProviderSession for FakeSession {
    fn processes(&self) -> BoxFuture<'_, Option<Vec<u32>>> {
        Box::pin(async {
            self.checks.read(Check::Processes).await?;
            Some(PROCESSES.to_vec())
        })
    }

    fn start_turn(&self, turn: TurnInput) -> BoxFuture<'_, ProviderResult<()>> {
        let updates = self.updates.lock().ok().and_then(|held| held.clone());
        Box::pin(async move {
            let Some(updates) = updates else {
                return Err(ProviderError::new(
                    ProviderErrorKind::SessionStopped,
                    "gone",
                ));
            };
            match self.script {
                Script::LostThread => Err(ProviderError::new(
                    ProviderErrorKind::ResumeThread,
                    "The session no longer exists.",
                )),
                Script::Refuse => Err(ProviderError::new(
                    ProviderErrorKind::TurnStart,
                    "The model is not available.",
                )),
                Script::Answer
                | Script::Queued
                | Script::Resume(_)
                | Script::Denied
                | Script::Crash
                | Script::CrashWithCommand
                | Script::Hang
                | Script::Exit
                | Script::End(_) => {
                    let running: Update =
                        serde_json::from_value(self.running.clone()).map_err(|error| {
                            ProviderError::new(ProviderErrorKind::Protocol, error.to_string())
                        })?;
                    let (script, failure) = (self.script, self.failure.clone());
                    tokio::spawn(async move {
                        answer(script, failure, turn, running, updates).await;
                    });
                    Ok(())
                }
            }
        })
    }

    fn steer(&self, _: SteerInput) -> BoxFuture<'_, ProviderResult<()>> {
        unsupported()
    }

    fn interrupt(&self, _: ProviderTurnId, _: bool) -> BoxFuture<'_, ProviderResult<()>> {
        Box::pin(async { Ok(()) })
    }

    fn respond(&self, _: RequestAnswer) -> BoxFuture<'_, ProviderResult<()>> {
        unsupported()
    }

    fn fork(&self, _: ForkInput) -> BoxFuture<'_, ProviderResult<OrchestrationV2ProviderThread>> {
        unsupported()
    }

    fn rollback(
        &self,
        _: RollbackTarget,
        _: Vec<vanish_contracts::OrchestrationV2ProviderTurn>,
    ) -> BoxFuture<'_, ProviderResult<OrchestrationV2ProviderThread>> {
        unsupported()
    }

    fn close(&self) -> BoxFuture<'_, ProviderResult<()>> {
        self.closed.fetch_add(1, Ordering::SeqCst);
        self.checks.closed.notify_one();
        if let Ok(mut held) = self.updates.lock() {
            *held = None;
        }
        if self.checks.fail_close.load(Ordering::SeqCst) {
            return unsupported();
        }
        Box::pin(async { Ok(()) })
    }

    fn needs_own_turn(&self, text: String) -> BoxFuture<'_, bool> {
        Box::pin(async move { text.contains("$ship") })
    }

    fn work(&self) -> BoxFuture<'_, Option<SessionWork>> {
        Box::pin(async {
            self.checks.read(Check::Work).await?;
            Some(SessionWork {
                background: None,
                detached: Some(self.detached.load(Ordering::SeqCst)),
            })
        })
    }

    fn idle_timeout(&self) -> Option<Duration> {
        self.idle
    }

    fn can_resume_after_restart(&self) -> bool {
        !self.checks.no_resume.load(Ordering::SeqCst)
    }

    fn completed_idle_timeout(&self) -> Option<Duration> {
        match self.script {
            Script::Resume(delay) => Some(delay),
            _ => None,
        }
    }

    fn viewed_idle_timeout(&self) -> Option<Duration> {
        Some(Duration::from_mins(8))
    }

    fn releases_on_network_change(&self) -> bool {
        true
    }

    fn background_tasks_end_with_process(&self) -> bool {
        true
    }
}

fn terminal(turn: &TurnInput, turn_id: ProviderTurnId, status: TerminalStatus) -> TurnTerminal {
    TurnTerminal {
        driver: turn.provider_thread.driver.clone(),
        provider_thread_id: turn.provider_thread.id.clone(),
        provider_turn_id: turn_id,
        run_ordinal: turn.run_ordinal,
        status,
        failure: None,
        reason: None,
        thread_disposition: ThreadDisposition::Reusable,
        failure_item_ordinal: None,
        failure_item_id: None,
        rate_limited: None,
        model_cooldown: None,
        retry: None,
        retry_started_at: None,
        prompt_dropped: None,
        permission_denied: None,
        child_turns_continue: None,
        retained_runtime_request_ids: None,
    }
}

/// The turn starts, says one thing and completes, or the provider dies after starting.
async fn answer(
    script: Script,
    failure: Option<Box<OrchestrationV2ProviderFailure>>,
    turn: TurnInput,
    mut running: Update,
    updates: Sender,
) {
    let Update::ProviderTurnUpdated { provider_turn, .. } = &mut running else {
        return;
    };
    let turn_id = provider_turn.id.clone();
    let node_id = provider_turn.node_id.clone();
    let driver = turn.provider_thread.driver.clone();
    if updates.send(Ok(running)).await.is_err() {
        return;
    }
    if matches!(script, Script::Hang) {
        // The sender stays with the session; the stream stays open.
        return;
    }
    if let Script::End(status) = script {
        let mut ended = terminal(&turn, turn_id, status);
        ended.failure = failure;
        let _ = updates
            .send(Ok(Update::TurnTerminal(Box::new(ended))))
            .await;
        return;
    }
    if matches!(script, Script::Exit) {
        let mut ended = terminal(&turn, turn_id, TerminalStatus::Failed);
        ended.failure = serde_json::from_value(json!({
            "class": "unknown", "message": "The program exited.", "code": null, "retryable": null,
        }))
        .ok();
        let ended = Update::TurnTerminal(Box::new(ended));
        let _ = updates.send(Ok(ended)).await;
        return;
    }
    if matches!(script, Script::CrashWithCommand) {
        let command = json!({
            "type": "command_execution",
            "id": "turn-item:fake:command",
            "threadId": turn.app_thread.id,
            "runId": turn.run_id,
            "nodeId": node_id,
            "providerThreadId": turn.provider_thread.id,
            "providerTurnId": turn_id,
            "nativeItemRef": null,
            "parentItemId": null,
            "ordinal": turn.provider_turn_ordinal * 100 + 1,
            "status": "running",
            "title": null,
            "startedAt": "1970-01-01T00:00:00.001Z",
            "completedAt": null,
            "updatedAt": "1970-01-01T00:00:00.001Z",
            "input": "npm run dev",
        });
        if let Ok(command) = serde_json::from_value(command) {
            let started = Update::TurnItemUpdated {
                driver: driver.clone(),
                turn_item: Box::new(command),
                rate_limited: None,
                retry_model: None,
                session_scoped: None,
            };
            let _ = updates.send(Ok(started)).await;
        }
    }
    if matches!(script, Script::Crash | Script::CrashWithCommand) {
        let lost = ProviderError::new(ProviderErrorKind::EventStream, "The program exited.");
        let _ = updates.send(Err(lost)).await;
        return;
    }
    let item: OrchestrationV2TurnItem = match serde_json::from_value(json!({
        "type": "assistant_message",
        "id": "turn-item:fake:answer",
        "threadId": turn.app_thread.id,
        "runId": turn.run_id,
        "nodeId": node_id,
        "providerThreadId": turn.provider_thread.id,
        "providerTurnId": turn_id,
        "nativeItemRef": null,
        "parentItemId": null,
        "ordinal": turn.provider_turn_ordinal * 100 + 1,
        "status": "completed",
        "title": null,
        "startedAt": "1970-01-01T00:00:00.001Z",
        "completedAt": "1970-01-01T00:00:00.002Z",
        "updatedAt": "1970-01-01T00:00:00.002Z",
        "messageId": "message:fake:answer",
        "text": "Done.",
        "streaming": false,
    })) {
        Ok(item) => item,
        Err(_) => return,
    };
    let answered = Update::TurnItemUpdated {
        driver: driver.clone(),
        turn_item: Box::new(item),
        rate_limited: None,
        retry_model: None,
        session_scoped: None,
    };
    let mut ended = terminal(&turn, turn_id, TerminalStatus::Completed);
    ended.permission_denied = matches!(script, Script::Denied).then_some(true);
    let ended = Update::TurnTerminal(Box::new(ended));
    if updates.send(Ok(answered)).await.is_ok() {
        let _ = updates.send(Ok(ended)).await;
    }
}

struct Setup {
    env: Env,
    sessions: Arc<Sessions>,
    store: Store,
    turn: TurnInput,
    instance_id: ProviderInstanceId,
    session_id: ProviderSessionId,
    closed: Arc<AtomicUsize>,
    signed_in: Arc<Notify>,
    detached: Arc<AtomicBool>,
    computer: Arc<Computer>,
    stream: Arc<Mutex<Option<Sender>>>,
    checks: Arc<Checks>,
}

/// The state of a recorded run whose provider turn is just starting.
fn recorded_start(
    fixture: &Fixture,
) -> Result<(Value, IngestInput, Records), Box<dyn std::error::Error>> {
    for case in &fixture.cases {
        if case["input"]["event"]["type"] != "provider_turn.updated"
            || case["input"]["event"]["providerTurn"]["status"] != "running"
        {
            continue;
        }
        let input: IngestInput = decode(&case["input"], "input")?;
        let records = fixture.state(&case["state"])?;
        let starting = records.provider_turns.is_empty()
            && records.runs.iter().any(|run| {
                Some(&run.id) == input.run_id.as_ref()
                    && run.status == OrchestrationV2RunStatus::Running
            });
        if starting {
            return Ok((case.clone(), input, records));
        }
    }
    Err("no recorded start of a run".into())
}

async fn setup(
    script: Script,
    idle: impl Into<Option<Duration>>,
) -> Result<Setup, Box<dyn std::error::Error>> {
    let fixture = Fixture::load("ingest")?;
    let (case, input, mut records) = recorded_start(&fixture)?;
    if matches!(script, Script::Answer | Script::Resume(_)) {
        records
            .runs
            .retain(|run| run.status != OrchestrationV2RunStatus::Queued);
    }
    let run_id = input.run_id.ok_or("run id")?;
    let running = case["input"]["event"].clone();
    let settings = fixture.settings(&case)?;
    let now = time(&case["now"])?;
    drive(records, &run_id, script, running, settings, now, idle).await
}

/// A store holding `records` and sessions whose one provider plays `script` for the run.
async fn drive(
    records: Records,
    run_id: &RunId,
    script: Script,
    running: Value,
    settings: Arc<ServerSettings>,
    now: DateTimeUtc,
    idle: impl Into<Option<Duration>>,
) -> Result<Setup, Box<dyn std::error::Error>> {
    let run = records
        .runs
        .iter()
        .find(|run| run.id == *run_id)
        .ok_or("run")?
        .clone();
    let thread = records
        .threads
        .iter()
        .find(|thread| thread.id == run.thread_id)
        .ok_or("thread")?
        .clone();
    let attempt_id = run.active_attempt_id.clone().ok_or("attempt")?;
    let root_node_id = run.root_node_id.clone().ok_or("root node")?;
    let provider_thread = records
        .provider_threads
        .iter()
        .find(|thread| Some(&thread.id) == run.provider_thread_id.as_ref())
        .ok_or("provider thread")?
        .clone();
    let session = records.provider_sessions.first().ok_or("session")?.clone();
    let message = records
        .messages
        .iter()
        .find(|message| message.run_id.as_ref() == Some(&run.id))
        .ok_or("message")?
        .clone();
    let turn = TurnInput {
        primary_repository: None,
        run_id: run.id.clone(),
        run_ordinal: run.ordinal,
        attempt_id,
        root_node_id,
        provider_thread: Box::new(provider_thread.clone()),
        provider_turn_ordinal: 1,
        native_thread_has_turns: false,
        restart_continuation_of_run_id: None,
        resume: false,
        message: TurnMessage {
            message_id: message.id.clone(),
            text: message.text.clone(),
            attachments: Vec::new(),
            carried_steer_message_ids: Vec::new(),
            origin: Box::new(message),
        },
        inline_context_length: 0,
        model_selection: run.model_selection.clone(),
        runtime_policy: RuntimePolicy {
            runtime_mode: thread.runtime_mode,
            interaction_mode: thread.interaction_mode,
            cwd: None,
            workspace: None,
            environment: Default::default(),
        },
        app_thread: Box::new(thread),
    };
    let failure = records.turn_items.iter().find_map(|item| match item {
        OrchestrationV2TurnItem::Error(item) if item.run_id.as_ref() == Some(&run.id) => {
            Some(Box::new(item.failure.clone()))
        }
        _ => None,
    });
    let dir = folder()?;
    let database = Database::open(dir.join("core.sqlite"))?;
    let store = Store::open(database).await?;
    store.transact(move |tx| tx.load(&records)).await?;
    let clock = Arc::new(FixedClock(now));
    let env = Env {
        store: store.clone(),
        ids: Arc::new(vanish_core::ids::RandomIds::new(Arc::clone(&clock) as _)),
        clock,
        settings: Arc::new(FixedSettings(settings)),
    };
    let closed = Arc::new(AtomicUsize::new(0));
    let signed_in = Arc::new(Notify::new());
    let detached = Arc::new(AtomicBool::new(false));
    let checks = Arc::<Checks>::default();
    let stream = Arc::default();
    let instance_id = run.provider_instance_id.clone();
    let adapter = Fake {
        script,
        failure,
        running,
        thread: provider_thread,
        driver: session.driver.clone(),
        session: session.clone(),
        instance_id: instance_id.clone(),
        idle: idle.into(),
        signed_in: Arc::clone(&signed_in),
        detached: Arc::clone(&detached),
        closed: Arc::clone(&closed),
        stream: Arc::clone(&stream),
        checks: Arc::clone(&checks),
    };
    let sessions = Sessions::new(
        env.clone(),
        Arc::new(Live::default()),
        vec![Arc::new(adapter)],
    );
    let computer = Arc::new(Computer {
        checks: Arc::clone(&checks),
        serves: AtomicBool::new(false),
        is_full: AtomicBool::new(false),
        address: Mutex::new(HOME),
    });
    sessions.use_machine(Arc::clone(&computer) as _);
    Ok(Setup {
        env,
        checks,
        stream,
        signed_in,
        detached,
        computer,
        sessions,
        store,
        turn,
        instance_id,
        session_id: session.id,
        closed,
    })
}

impl Setup {
    async fn open(&self) -> Result<(), Box<dyn std::error::Error>> {
        self.open_as(self.turn.app_thread.id.clone(), self.session_id.clone())
            .await
    }

    async fn open_as(
        &self,
        thread_id: ThreadId,
        provider_session_id: ProviderSessionId,
    ) -> Outcome {
        self.sessions
            .open(
                &self.instance_id,
                OpenSession {
                    thread_id,
                    provider_session_id,
                    model_selection: self.turn.model_selection.clone(),
                    runtime_policy: self.turn.runtime_policy.clone(),
                    provider_thread: None,
                    resume_from_session: None,
                    initial_native_thread_id: None,
                    imported_native_session: false,
                    fork_native_session: false,
                    restart_continuation_run_id: None,
                },
            )
            .await?;
        Ok(())
    }

    async fn start(&self) -> Result<(), vanish_core::model::Error> {
        self.sessions
            .start_turn(&self.session_id, self.turn.clone(), Vec::new())
            .await
    }

    async fn run_status(&self) -> Result<OrchestrationV2RunStatus, vanish_core::model::Error> {
        let run_id = self.turn.run_id.clone();
        let run = self
            .store
            .read(move |conn| reads::run(conn, &run_id))
            .await?;
        Ok(run.map_or(OrchestrationV2RunStatus::Queued, |run| run.status))
    }

    /// The text of each turn item of the run.
    async fn items(&self) -> Result<Vec<Value>, Box<dyn std::error::Error>> {
        let thread_id = self.turn.app_thread.id.clone();
        let items = self
            .store
            .read(move |conn| reads::turn_items(conn, &thread_id))
            .await?;
        let run_id = json!(self.turn.run_id);
        let mut values = Vec::new();
        for item in items {
            let value = serde_json::to_value(item)?;
            if value["runId"] == run_id {
                values.push(value);
            }
        }
        Ok(values)
    }

    async fn session_status(&self) -> Result<Value, Box<dyn std::error::Error>> {
        let thread_id = self.turn.app_thread.id.clone();
        let sessions = self
            .store
            .read(move |conn| reads::provider_sessions(conn, &thread_id))
            .await?;
        let found = sessions
            .iter()
            .find(|session| session.id == self.session_id);
        Ok(serde_json::to_value(found)?)
    }
}

async fn until<F: Future<Output = bool>>(mut condition: impl FnMut() -> F) -> Outcome {
    tokio::time::timeout(Duration::from_secs(120), async {
        while !condition().await {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .map_err(|_| "the condition did not come true")?;
    Ok(())
}

impl Setup {
    fn release_input(&self) -> ReleaseSessionInput {
        ReleaseSessionInput {
            thread_id: self.turn.app_thread.id.clone(),
            provider_session_id: self.session_id.clone(),
            provider_thread_id: self.turn.provider_thread.id.clone(),
            latest_run_id: self.turn.run_id.clone(),
        }
    }

    async fn attachment(&self, wanted: Option<Attachment>) -> Outcome {
        let mut state = self.sessions.attachments();
        let _current = tokio::time::timeout(
            Duration::from_secs(8),
            state.wait_for(|rows| {
                rows.iter()
                    .find(|row| row.thread_id == self.turn.app_thread.id)
                    .map(|r| r.state)
                    == wanted
            }),
        )
        .await??;
        Ok(())
    }

    async fn completed(&self) -> Outcome {
        self.open().await?;
        self.start().await?;
        self.attachment(Some(Attachment::Attached)).await
    }
}

#[tokio::test]
async fn session_release_after_reply_preserves_the_saved_chat() -> Outcome {
    let setup = setup(Script::Resume(Duration::ZERO), None).await?;
    setup.sessions.use_viewers(Arc::new(|_| true));
    setup.open().await?;
    setup.attachment(Some(Attachment::Retained)).await?;
    setup.start().await?;
    setup.attachment(None).await?;
    assert_eq!(setup.closed.load(Ordering::SeqCst), 1);
    assert_eq!(
        setup.run_status().await?,
        OrchestrationV2RunStatus::Completed
    );
    assert!(
        setup
            .items()
            .await?
            .iter()
            .any(|item| item["text"] == "Done.")
    );
    let id = setup.turn.provider_thread.id.clone();
    let saved = setup
        .store
        .read(move |conn| reads::provider_thread(conn, &id))
        .await?
        .ok_or("lost provider thread")?;
    assert_eq!(
        saved.native_thread_ref,
        setup.turn.provider_thread.native_thread_ref
    );
    assert_eq!(saved.provider_session_id.as_ref(), Some(&setup.session_id));
    Ok(())
}

#[tokio::test]
async fn session_release_needs_a_way_to_resume_even_with_a_native_id() -> Outcome {
    let setup = setup(Script::Resume(Duration::ZERO), None).await?;
    setup.checks.no_resume.store(true, Ordering::SeqCst);
    setup.open().await?;
    setup.start().await?;
    setup.attachment(Some(Attachment::Retained)).await?;
    assert_eq!(
        setup.sessions.release_idle(setup.release_input()).await,
        Released::Changed
    );
    tokio::time::pause();
    tokio::time::advance(Duration::from_mins(29)).await;
    assert!(setup.is_open());
    tokio::time::advance(Duration::from_mins(2)).await;
    tokio::time::resume();
    setup.attachment(None).await?;
    assert_eq!(setup.closed.load(Ordering::SeqCst), 1);
    Ok(())
}

#[tokio::test]
async fn immediate_session_release_yields_to_a_server_and_retries_at_the_normal_interval() -> Outcome
{
    let setup = setup(Script::Resume(Duration::ZERO), None).await?;
    *setup.checks.selected.lock().map_err(|_| "checks")? = Some(Check::Ports);
    setup.checks.answer.store(true, Ordering::SeqCst);
    setup.computer.serves.store(true, Ordering::SeqCst);
    setup.open().await?;
    setup.start().await?;
    setup.checks.next().await?;
    setup.attachment(Some(Attachment::InUse)).await?;
    setup.computer.serves.store(false, Ordering::SeqCst);
    tokio::time::pause();
    tokio::time::advance(Duration::from_secs(119)).await;
    assert!(setup.is_open());
    assert_eq!(setup.checks.count.load(Ordering::SeqCst), 1);
    tokio::time::advance(Duration::from_secs(2)).await;
    tokio::time::resume();
    setup.attachment(None).await?;
    assert_eq!(setup.checks.count.load(Ordering::SeqCst), 2);
    Ok(())
}

#[tokio::test]
async fn session_release_grace_period_starts_after_the_reply() -> Outcome {
    let setup = setup(Script::Resume(Duration::from_secs(30)), None).await?;
    setup.completed().await?;
    tokio::time::pause();
    tokio::time::advance(Duration::from_secs(29)).await;
    assert!(setup.is_open());
    tokio::time::advance(Duration::from_secs(2)).await;
    tokio::time::resume();
    setup.attachment(None).await?;
    assert_eq!(setup.closed.load(Ordering::SeqCst), 1);
    Ok(())
}

#[tokio::test]
async fn manual_session_release_requires_the_seen_turn_and_confirmed_idle() -> Outcome {
    let setup = setup(Script::Resume(Duration::from_secs(30)), None).await?;
    setup.completed().await?;
    let mut stale = setup.release_input();
    stale.latest_run_id = RunId::new("an-older-turn".to_owned())?;
    assert_eq!(setup.sessions.release_idle(stale).await, Released::Changed);
    let ask = || setup.sessions.release_idle(setup.release_input());
    let held = setup
        .sessions
        .hold(&setup.session_id, &setup.turn.app_thread.id)
        .await
        .ok_or("hold")?;
    assert_eq!(ask().await, Released::InUse);
    drop(held);
    setup.detached.store(true, Ordering::SeqCst);
    assert_eq!(ask().await, Released::InUse);
    setup.detached.store(false, Ordering::SeqCst);
    setup.computer.serves.store(true, Ordering::SeqCst);
    assert_eq!(ask().await, Released::InUse);
    setup.computer.serves.store(false, Ordering::SeqCst);
    *setup.checks.failed.lock().map_err(|_| "checks")? = Some(Check::Work);
    assert_eq!(ask().await, Released::Unconfirmed);
    *setup.checks.failed.lock().map_err(|_| "checks")? = None;
    assert!(setup.is_open());
    assert_eq!(ask().await, Released::Released);
    assert_eq!(ask().await, Released::Changed);
    assert_eq!(setup.closed.load(Ordering::SeqCst), 1);
    Ok(())
}

#[tokio::test]
async fn manual_session_release_leaves_a_sibling_on_the_same_provider_open() -> Outcome {
    let setup = setup(Script::Resume(Duration::from_secs(30)), None).await?;
    let mut other = (*setup.turn.app_thread).clone();
    other.id = ThreadId::new("other".to_owned())?;
    let peer = other.id.clone();
    setup
        .store
        .transact(move |tx| {
            tx.load(&Records {
                threads: vec![other],
                ..Records::default()
            })
        })
        .await?;
    setup
        .open_as(peer.clone(), setup.session_id.clone())
        .await?;
    setup.completed().await?;
    assert_eq!(setup.sessions.attachments().borrow().len(), 2);
    assert_eq!(
        setup.sessions.release_idle(setup.release_input()).await,
        Released::Released
    );
    let remaining = setup.sessions.attachments();
    assert_eq!(remaining.borrow().len(), 1);
    assert_eq!(remaining.borrow()[0].thread_id, peer);
    assert!(setup.sessions.is_live(&setup.session_id));
    assert_eq!(setup.session_status().await?["status"], "ready");
    Ok(())
}

#[tokio::test]
async fn manual_session_release_leaves_a_queued_follow_up_alone() -> Outcome {
    let setup = setup(Script::Queued, None).await?;
    setup.completed().await?;
    assert_eq!(
        setup.sessions.release_idle(setup.release_input()).await,
        Released::InUse
    );
    assert!(setup.is_open());
    Ok(())
}

#[tokio::test]
async fn ordinary_idle_timeout_also_respects_a_queued_follow_up() -> Outcome {
    let setup = setup(Script::Queued, None).await?;
    setup.completed().await?;
    tokio::time::pause();
    tokio::time::advance(Duration::from_secs(121)).await;
    tokio::time::resume();
    setup.attachment(Some(Attachment::InUse)).await?;
    assert!(setup.is_open());
    Ok(())
}

#[tokio::test]
async fn a_queued_reply_survives_the_idle_limit_for_a_detached_command() -> Outcome {
    let setup = setup(Script::Queued, None).await?;
    setup.detached.store(true, Ordering::SeqCst);
    setup.completed().await?;
    let mut sessions = setup.sessions.attachments();
    // Let the command's four hours pass, then recover from a failed check. The
    // queued reply still needs the session even though the command no longer pins it.
    for (after, failure, state) in [
        (Duration::from_secs(121), None, Attachment::InUse),
        (
            Duration::from_hours(4),
            Some(Check::Work),
            Attachment::Unknown,
        ),
        (Duration::from_secs(121), None, Attachment::InUse),
    ] {
        *setup.checks.failed.lock().map_err(|_| "checks")? = failure;
        tokio::time::pause();
        tokio::time::advance(after).await;
        tokio::time::resume();
        tokio::time::timeout(Duration::from_secs(8), sessions.changed()).await??;
        assert_eq!(sessions.borrow().first().map(|row| row.state), Some(state));
    }
    assert!(setup.is_open());
    Ok(())
}

#[tokio::test]
async fn manual_session_release_reports_an_unconfirmed_close() -> Outcome {
    let setup = setup(Script::Resume(Duration::from_secs(30)), None).await?;
    setup.completed().await?;
    setup.checks.fail_close.store(true, Ordering::SeqCst);
    assert_eq!(
        setup.sessions.release_idle(setup.release_input()).await,
        Released::Unconfirmed
    );
    setup.attachment(Some(Attachment::Unknown)).await
}

#[tokio::test]
async fn a_turn_completes_its_run_and_the_idle_session_closes() -> Outcome {
    let setup = setup(Script::Answer, Duration::from_secs(2)).await?;
    setup.open().await?;
    assert_eq!(setup.session_status().await?["status"], "ready");
    setup.start().await?;
    until(async || {
        matches!(
            setup.run_status().await,
            Ok(OrchestrationV2RunStatus::Completed)
        )
    })
    .await?;
    let items = setup.items().await?;
    assert!(
        items.iter().any(|item| item["text"] == "Done."),
        "{items:?}"
    );
    until(async || !setup.sessions.is_live(&setup.session_id)).await?;
    until(async || {
        setup
            .session_status()
            .await
            .is_ok_and(|session| session["status"] == "stopped")
    })
    .await?;
    assert_eq!(setup.closed.load(Ordering::SeqCst), 1);
    Ok(())
}

impl Setup {
    /// A turn came and went.
    async fn after_a_turn(&self) -> Outcome {
        self.open().await?;
        self.start().await?;
        until(async || {
            matches!(
                self.run_status().await,
                Ok(OrchestrationV2RunStatus::Completed)
            )
        })
        .await?;
        tokio::time::sleep(Duration::from_millis(300)).await;
        Ok(())
    }

    fn is_open(&self) -> bool {
        self.sessions.is_live(&self.session_id)
    }
}

/// Lets time pass at once, and then the session do what it is due for.
async fn pass(time: Duration) {
    tokio::time::pause();
    tokio::time::advance(time).await;
    tokio::time::resume();
    tokio::time::sleep(Duration::from_millis(100)).await;
}

#[tokio::test]
async fn a_client_that_shows_the_thread_keeps_its_session_open_longer() -> Outcome {
    for (is_viewed, minutes) in [(false, 2), (true, 8)] {
        let setup = setup(Script::Answer, None::<Duration>).await?;
        setup.sessions.use_viewers(Arc::new(move |_| is_viewed));
        setup.after_a_turn().await?;
        for _ in 0..minutes * 2 - 1 {
            pass(Duration::from_secs(30)).await;
            assert!(setup.is_open(), "closed before {minutes} minutes");
        }
        pass(Duration::from_mins(1)).await;
        until(async || !setup.is_open()).await?;
    }
    Ok(())
}

/// A session kept only for its viewer would go on with the old sign-in.
#[tokio::test]
async fn a_new_sign_in_ends_the_wait_for_the_viewer() -> Outcome {
    let setup = setup(Script::Answer, None::<Duration>).await?;
    setup.sessions.use_viewers(Arc::new(|_| true));
    setup.after_a_turn().await?;
    pass(Duration::from_mins(3)).await;
    assert!(setup.is_open());
    setup.signed_in.notify_one();
    until(async || !setup.is_open()).await
}

#[tokio::test]
async fn unanswered_idle_checks_back_off_then_release_after_confirmed_idle() -> Outcome {
    for check in [Check::Work, Check::Processes, Check::Ports] {
        let setup = setup(Script::Answer, Duration::from_secs(10)).await?;
        let checks = &setup.checks;
        *checks.selected.lock().map_err(|_| "check")? = Some(check);
        setup.open().await?;
        tokio::time::pause();
        checks.next().await?;
        let first = tokio::time::Instant::now();
        checks.next().await?;
        let second = tokio::time::Instant::now();
        assert!(second - first >= Duration::from_secs(10));
        assert!(setup.is_open());

        // The outstanding read still times out. The following read discovers a live server.
        setup.computer.serves.store(true, Ordering::SeqCst);
        checks.answer.store(true, Ordering::SeqCst);
        checks.next().await?;
        assert!(second.elapsed() >= Duration::from_secs(15));
        assert!(setup.is_open());
        setup.computer.serves.store(false, Ordering::SeqCst);
        tokio::time::timeout(Duration::from_secs(15), checks.closed.notified()).await?;
        assert!(!setup.is_open());
        tokio::time::advance(Duration::from_hours(5)).await;
        assert_eq!(checks.count.load(Ordering::SeqCst), 4);
        tokio::time::resume();
    }
    Ok(())
}

#[tokio::test]
async fn visits_skip_bridges_and_messages_probe_only_their_shared_session() -> Outcome {
    let setup = setup(Script::Hang, None).await?;
    // The ingest recording has no project. A dispatch needs a working directory.
    let mut active = (*setup.turn.app_thread).clone();
    active.worktree_path = Some(folder()?.to_string_lossy().into_owned());
    let mut other = active.clone();
    other.id = ThreadId::new("other".to_owned())?;
    let peer = other.id.clone();
    // This thread is still bound on disk. Only its peers have reopened in this process.
    let mut previous = active.clone();
    previous.id = ThreadId::new("previous".to_owned())?;
    let previous_id = previous.id.clone();
    let binding = vanish_core::model::SessionBinding {
        provider_session_id: setup.session_id.clone(),
        thread_id: previous.id.clone(),
    };
    setup
        .store
        .transact(move |tx| {
            tx.load(&Records {
                threads: vec![active, other, previous],
                session_bindings: vec![binding],
                ..Records::default()
            })
        })
        .await?;
    setup.open().await?;
    setup
        .open_as(peer.clone(), setup.session_id.clone())
        .await?;
    for index in 0..18 {
        setup
            .open_as(
                peer.clone(),
                ProviderSessionId::new(format!("unrelated:{index}"))?,
            )
            .await?;
    }
    let checks = &setup.checks;
    *checks.selected.lock().map_err(|_| "check")? = Some(Check::Work);
    checks.answer.store(true, Ordering::SeqCst);
    let dispatcher = Dispatcher::new(setup.env.clone(), Arc::clone(&setup.sessions));
    let visit = json!({
        "type":"thread.visit", "threadId":setup.turn.app_thread.id, "commandId":"visit",
        "visitedAt":"2030-01-01T10:00:00.000Z",
    });
    let result = dispatcher.dispatch(decode(&visit, "visit")?).await?;
    assert_eq!(result.stored_events.len(), 1);
    let visits = checks.count.swap(0, Ordering::SeqCst);
    let send = json!({
        "type":"message.dispatch", "commandId":"send", "messageId":"send", "text":"Next",
        "createdBy":"user", "creationSource":"web",
        "threadId":setup.turn.app_thread.id, "modelSelection":setup.turn.model_selection,
        "attachments":[], "dispatchMode":{"type":"queue_after_active"},
    });
    dispatcher.dispatch(decode(&send, "send")?).await?;
    let sends = checks.count.swap(0, Ordering::SeqCst);
    checks.answer.store(false, Ordering::SeqCst);
    tokio::time::pause();
    let mut blocked = send;
    blocked["commandId"] = json!("blocked");
    blocked["messageId"] = json!("blocked");
    let before = tokio::time::Instant::now();
    dispatcher.dispatch(decode(&blocked, "blocked")?).await?;
    let wait = before.elapsed();
    let at = tokio::time::Instant::now();
    let (_, facts) = setup.sessions.facts().await;
    let elapsed = at.elapsed();
    let change = json!({
        "type":"thread.metadata.update", "threadId":previous_id, "commandId":"move",
        "worktreePath":folder()?.to_string_lossy(),
    });
    let refused = dispatcher.dispatch(decode(&change, "move")?).await;
    tokio::time::resume();
    assert!(
        matches!(refused, Err(error) if error.receipt_message().contains("background agents or commands"))
    );
    assert_eq!(facts.len(), 19);
    assert!(facts.values().all(|facts| facts.has_background_work));
    assert_eq!((visits, sends), (0, 2));
    let budget = Duration::from_secs(5)..=Duration::from_millis(5001);
    assert!(
        budget.contains(&wait) && budget.contains(&elapsed),
        "{wait:?} and {elapsed:?}"
    );
    Ok(())
}

#[tokio::test]
async fn a_failed_work_read_blocks_a_move_and_an_idle_close_until_it_recovers() -> Outcome {
    let setup = setup(Script::Answer, Duration::from_mins(2)).await?;
    let id = &setup.turn.app_thread.id;
    setup.open().await?;
    for check in [Check::Work, Check::Processes, Check::Ports] {
        *setup.checks.failed.lock().map_err(|_| "check")? = Some(check);
        assert!(!setup.sessions.can_move(id).await);
        assert!(
            !setup
                .sessions
                .close_if_idle(&setup.session_id, id, "Idle")
                .await
        );
        assert!(setup.is_open());
        if check == Check::Work {
            assert!(setup.sessions.facts().await.1[&setup.session_id].has_background_work);
        }
    }
    *setup.checks.failed.lock().map_err(|_| "check")? = None;
    setup.detached.store(true, Ordering::SeqCst);
    assert!(!setup.sessions.can_move(id).await);
    setup.detached.store(false, Ordering::SeqCst);
    setup.computer.serves.store(true, Ordering::SeqCst);
    assert!(!setup.sessions.can_move(id).await);
    assert!(
        !setup
            .sessions
            .close_if_idle(&setup.session_id, id, "Idle")
            .await
    );
    setup.computer.serves.store(false, Ordering::SeqCst);
    assert!(setup.sessions.can_move(id).await);
    assert!(setup.is_open());
    assert!(
        setup
            .sessions
            .close_if_idle(&setup.session_id, id, "Idle")
            .await
    );
    Ok(())
}

#[tokio::test]
async fn a_stalled_idle_check_does_not_prevent_shutdown_or_provider_exit() -> Outcome {
    for shutdown in [true, false] {
        let setup = setup(Script::Answer, Duration::from_secs(10)).await?;
        *setup.checks.selected.lock().map_err(|_| "check")? = Some(Check::Work);
        setup.open().await?;
        tokio::time::pause();
        setup.checks.next().await?;
        if shutdown {
            setup.sessions.shutdown().await;
        } else {
            let stream = setup
                .stream
                .lock()
                .map_err(|_| "stream")?
                .clone()
                .ok_or("stream")?;
            let lost = ProviderError::new(ProviderErrorKind::EventStream, "The program exited.");
            stream
                .send(Err(lost))
                .await
                .map_err(|_| "session ended too early")?;
        }
        tokio::time::timeout(Duration::from_secs(10), setup.checks.closed.notified()).await?;
        assert!(!setup.is_open());
        tokio::time::advance(Duration::from_hours(5)).await;
        assert_eq!(setup.checks.count.load(Ordering::SeqCst), 1);
        tokio::time::resume();
    }
    Ok(())
}

#[tokio::test]
async fn a_server_the_agent_left_running_keeps_its_session_open() -> Outcome {
    let setup = setup(Script::Answer, Duration::from_mins(1)).await?;
    setup.computer.serves.store(true, Ordering::SeqCst);
    setup.after_a_turn().await?;
    // Longer than the longest wait for work that outlives the session.
    for _ in 0..5 {
        pass(Duration::from_hours(1)).await;
        assert!(setup.is_open());
    }
    setup.computer.serves.store(false, Ordering::SeqCst);
    pass(Duration::from_mins(2)).await;
    until(async || !setup.is_open()).await
}

/// The command would end with the program, and the agent never go on with its result.
#[tokio::test]
async fn a_command_that_runs_on_keeps_its_session_open_for_four_hours() -> Outcome {
    let setup = setup(Script::Answer, Duration::from_mins(2)).await?;
    setup.detached.store(true, Ordering::SeqCst);
    setup.after_a_turn().await?;
    // The four hours count from the first look, after 55 minutes.
    for _ in 0..5 {
        pass(Duration::from_mins(55)).await;
        assert!(setup.is_open());
    }
    pass(Duration::from_mins(30)).await;
    until(async || !setup.is_open()).await?;

    setup.open().await?;
    pass(Duration::from_mins(55)).await;
    assert!(setup.is_open());
    setup.detached.store(false, Ordering::SeqCst);
    pass(Duration::from_mins(3)).await;
    until(async || !setup.is_open()).await
}

#[tokio::test]
async fn an_idle_session_on_a_lost_network_is_opened_anew() -> Outcome {
    let setup = setup(Script::Answer, Duration::from_secs(600)).await?;
    let move_to = |address: IpAddr| -> Outcome {
        *setup.computer.address.lock().map_err(|_| "address")? = address;
        Ok(())
    };
    let closed = || setup.closed.load(Ordering::SeqCst);
    setup.after_a_turn().await?;
    // From one card to another, connections usually live on.
    move_to(OFFICE)?;
    setup.open().await?;
    assert_eq!(closed(), 0);
    move_to(TUNNEL)?;
    setup.open().await?;
    assert_eq!(closed(), 1);
    assert!(setup.is_open());
    // The new session is connected through the tunnel.
    setup.open().await?;
    assert_eq!(closed(), 1);
    Ok(())
}

#[tokio::test]
async fn a_working_session_survives_a_network_change() -> Outcome {
    let setup = setup(Script::Hang, Duration::from_secs(600)).await?;
    setup.open().await?;
    setup.start().await?;
    *setup.computer.address.lock().map_err(|_| "address")? = TUNNEL;
    setup.open().await?;
    assert_eq!(setup.closed.load(Ordering::SeqCst), 0);
    assert!(setup.is_open());
    Ok(())
}

/// A session that waits for its next turn has one timer, its idle deadline: nothing polls. The
/// few wake-ups are tokio's timer wheel moving a long deadline down its levels.
#[tokio::test]
async fn an_open_idle_session_wakes_nothing() -> Outcome {
    let setup = setup(Script::Answer, Duration::from_secs(600)).await?;
    setup.open().await?;
    setup.start().await?;
    until(async || {
        matches!(
            setup.run_status().await,
            Ok(OrchestrationV2RunStatus::Completed)
        )
    })
    .await?;
    // What the turn left behind: the last snapshot batch and the release of its run.
    tokio::time::sleep(Duration::from_millis(500)).await;
    let metrics = tokio::runtime::Handle::current().metrics();
    let parks = metrics.worker_park_count(0);
    let busy = metrics.worker_total_busy_duration(0);
    let quiet = std::env::var("IDLE_SECONDS")
        .ok()
        .and_then(|seconds| seconds.parse().ok())
        .unwrap_or(2);
    tokio::time::sleep(Duration::from_secs(quiet)).await;
    let parks = metrics.worker_park_count(0) - parks;
    let busy = metrics.worker_total_busy_duration(0) - busy;
    println!("idle for {quiet} s: {parks} parks, {busy:?} busy");
    assert!(setup.sessions.is_live(&setup.session_id));
    assert!(parks <= 6, "the runtime was woken {parks} times");
    assert!(busy < Duration::from_millis(5), "busy for {busy:?}");
    Ok(())
}

#[tokio::test]
async fn a_lost_native_thread_leaves_the_run_to_the_caller() -> Outcome {
    let setup = setup(Script::LostThread, Duration::from_secs(600)).await?;
    setup.open().await?;
    let error = setup.start().await.err().ok_or("accepted")?;
    assert!(
        matches!(
            &error,
            vanish_core::model::Error::Provider(error)
                if error.kind == ProviderErrorKind::ResumeThread
        ),
        "{error}"
    );
    assert_eq!(setup.run_status().await?, OrchestrationV2RunStatus::Running);
    Ok(())
}

#[tokio::test]
async fn a_refused_turn_fails_the_run_with_what_the_provider_said() -> Outcome {
    let setup = setup(Script::Refuse, Duration::from_secs(600)).await?;
    setup.open().await?;
    setup.start().await?;
    assert_eq!(setup.run_status().await?, OrchestrationV2RunStatus::Failed);
    let items = setup.items().await?;
    assert!(
        items.iter().any(|item| {
            item["type"] == "error" && item["failure"]["message"] == "The model is not available."
        }),
        "{items:?}"
    );
    Ok(())
}

#[tokio::test]
async fn a_run_keeps_that_its_agent_ended_at_a_refused_call() -> Outcome {
    for (script, expected) in [(Script::Answer, json!(null)), (Script::Denied, json!(true))] {
        let setup = setup(script, Duration::from_secs(600)).await?;
        setup.after_a_turn().await?;
        let run_id = setup.turn.run_id.clone();
        let run = setup.store.read(move |conn| reads::run(conn, &run_id));
        assert_eq!(
            serde_json::to_value(run.await?)?["permissionDenied"],
            expected
        );
    }
    Ok(())
}

#[tokio::test]
async fn an_agent_that_ran_out_of_memory_says_so() -> Outcome {
    for (is_full, expected) in [
        (true, json!(["Killed: out of memory.", "oom_kill"])),
        (false, json!(["The program exited.", null])),
    ] {
        let setup = setup(Script::Exit, Duration::from_secs(600)).await?;
        setup.computer.is_full.store(is_full, Ordering::SeqCst);
        setup.open().await?;
        setup.start().await?;
        until(async || {
            matches!(
                setup.run_status().await,
                Ok(OrchestrationV2RunStatus::Failed)
            )
        })
        .await?;
        let items = setup.items().await?;
        let failure = items
            .iter()
            .map(|item| &item["failure"])
            .find(|failure| failure.is_object())
            .ok_or("no failure")?;
        assert_eq!(json!([failure["message"], failure["code"]]), expected);
    }
    Ok(())
}

#[tokio::test]
async fn a_dead_provider_fails_its_run_and_records_the_session_error() -> Outcome {
    let setup = setup(Script::Crash, Duration::from_secs(600)).await?;
    setup.open().await?;
    setup.start().await?;
    until(async || {
        matches!(
            setup.run_status().await,
            Ok(OrchestrationV2RunStatus::Failed)
        )
    })
    .await?;
    let items = setup.items().await?;
    assert!(
        items
            .iter()
            .any(|item| item["failure"]["message"] == "The program exited."),
        "{items:?}"
    );
    until(async || {
        setup
            .session_status()
            .await
            .is_ok_and(|session| session["status"] == "error")
    })
    .await?;
    Ok(())
}

#[tokio::test]
async fn an_exit_records_the_lost_command_on_its_run_and_queues_a_continuation() -> Outcome {
    let setup = setup(Script::CrashWithCommand, Duration::from_secs(600)).await?;
    setup.open().await?;
    setup.start().await?;
    let run_id = setup.turn.run_id.clone();
    let lost = async || {
        let run_id = run_id.clone();
        setup
            .store
            .read(move |conn| reads::run(conn, &run_id))
            .await
            .ok()
            .flatten()
            .and_then(|run| run.restart_cancelled_background_work)
            .unwrap_or_default()
    };
    until(async || !lost().await.is_empty()).await?;
    let lost = serde_json::to_value(lost().await)?;
    assert_eq!(lost[0]["label"], "npm run dev", "{lost}");
    assert_eq!(lost[0]["kind"], "shell");
    let effect = format!("effect:restart-continuation:{}", setup.turn.run_id);
    let queued: i64 = setup
        .store
        .read(move |conn| {
            Ok::<_, vanish_core::model::Error>(conn.query_row(
                "SELECT count(*) FROM outbox WHERE id = ?1",
                [effect],
                |row| row.get(0),
            )?)
        })
        .await?;
    assert_eq!(queued, 1);
    Ok(())
}

#[tokio::test]
async fn an_instance_is_working_while_one_of_its_turns_runs() -> Outcome {
    let setup = setup(Script::Hang, Duration::from_secs(600)).await?;
    let instance = std::slice::from_ref(&setup.instance_id);
    setup.open().await?;
    assert!(!setup.sessions.are_working(instance).await);
    setup.detached.store(true, Ordering::SeqCst);
    assert!(setup.sessions.are_working(instance).await);
    setup.detached.store(false, Ordering::SeqCst);
    let [(session_id, thread_id)] = &setup.sessions.open_sessions()[..] else {
        return Err("one session is open".into());
    };
    let close = async || {
        let sessions = &setup.sessions;
        sessions
            .close_if_idle(session_id, thread_id, "A sign-in.")
            .await
    };
    assert!(close().await);
    assert!(setup.sessions.open_sessions().is_empty());
    setup.open().await?;
    setup.start().await?;
    assert!(!close().await, "a running turn is left alone");
    assert!(setup.sessions.are_working(instance).await);
    assert!(!setup.sessions.are_working(&[]).await);
    setup
        .sessions
        .close_instances(instance, "Provider sign-in changed.")
        .await;
    assert!(!setup.sessions.are_working(instance).await);
    assert_eq!(setup.run_status().await?, OrchestrationV2RunStatus::Failed);
    Ok(())
}

#[tokio::test]
async fn detaching_and_shutting_down_close_the_session() -> Outcome {
    let setup = setup(Script::Answer, Duration::from_secs(600)).await?;
    setup.open().await?;
    let thread_id = setup.turn.app_thread.id.clone();
    setup
        .sessions
        .detach(&setup.session_id, &thread_id, None)
        .await?;
    assert!(!setup.sessions.is_live(&setup.session_id));
    assert_eq!(setup.session_status().await?, Value::Null);
    setup.open().await?;
    setup.sessions.shutdown().await;
    assert!(!setup.sessions.is_live(&setup.session_id));
    assert_eq!(setup.closed.load(Ordering::SeqCst), 2);

    setup.open().await?;
    setup
        .sessions
        .close_instances(
            std::slice::from_ref(&setup.instance_id),
            "Provider sign-in changed.",
        )
        .await;
    assert!(!setup.sessions.is_live(&setup.session_id));
    assert_eq!(setup.closed.load(Ordering::SeqCst), 3);
    assert_eq!(setup.session_status().await?["status"], "stopped");

    setup.sessions.use_adapters(Vec::new());
    let error = setup.open().await.err().ok_or("opened")?;
    assert!(error.to_string().contains("is not available."), "{error}");
    Ok(())
}

/// The events of one write, all under the same id: each side hands out its own.
fn without_ids(mut events: Vec<Value>) -> Value {
    for event in &mut events {
        event["id"] = json!("event:any");
    }
    Value::Array(events)
}

/// Every run ending the original wrote in its replays: the provider reports the same end of turn on
/// the same state, and the store gets the same events.
#[tokio::test]
async fn recorded_run_endings_are_written_as_today() -> Outcome {
    let fixture = Fixture::load("writes")?;
    let (mut checked, mut failures) = (0, Vec::new());
    for (index, case) in fixture.cases.iter().enumerate() {
        let from = case["from"]["file"].as_str().unwrap_or_default();
        if !from.ends_with("RunExecutionService.ts") {
            continue;
        }
        let mut expected = case["events"].as_array().ok_or("events")?.clone();
        for rewritten in case["rewritten"].as_array().into_iter().flatten() {
            let at = usize::try_from(rewritten["index"].as_u64().ok_or("index")?)?;
            expected[at] = rewritten["event"].clone();
        }
        let Some(status) = expected
            .iter()
            .find(|event| event["type"] == "run.updated")
            .map(|event| event["payload"]["status"].clone())
        else {
            continue;
        };
        let status: TerminalStatus = serde_json::from_value(status)?;
        if std::env::var("CASE").is_ok_and(|only| only != index.to_string()) {
            continue;
        }
        checked += 1;
        let mut records = fixture.state(&case["state"])?;
        // The stored thread names the run of each background task; the provider's own does not.
        for thread in &mut records.provider_threads {
            let mut value = serde_json::to_value(&thread.pending_background_tasks)?;
            for task in value.as_array_mut().into_iter().flatten() {
                task.as_object_mut().and_then(|task| task.remove("runId"));
            }
            thread.pending_background_tasks = serde_json::from_value(value)?;
        }
        let run_id: RunId = serde_json::from_value(case["guard"]["runId"].clone())?;
        let settings = fixture.settings(case)?;
        // The write's own time: with a real clock it is later than the case's.
        let now = time(&expected[0]["occurredAt"])?;
        let idle = Duration::from_secs(600);
        let root_node_id = records
            .runs
            .iter()
            .find(|run| run.id == run_id)
            .and_then(|run| run.root_node_id.clone())
            .ok_or("root node")?;
        let turn = records
            .provider_turns
            .iter()
            .find(|turn| turn.node_id == root_node_id)
            .ok_or("provider turn")?;
        let mut turn = serde_json::to_value(turn)?;
        turn["status"] = json!("running");
        turn["completedAt"] = Value::Null;
        let driver = records.provider_threads.first().ok_or("provider thread")?;
        let running = json!({
            "type": "provider_turn.updated",
            "driver": driver.driver,
            "providerTurn": turn,
        });
        let script = Script::End(status);
        let setup = drive(records, &run_id, script, running, settings, now, idle).await?;
        setup.open().await?;
        let mut published = setup.store.subscribe();
        setup.start().await?;
        let mut seen = Vec::new();
        let written = tokio::time::timeout(Duration::from_secs(60), async {
            loop {
                let publication = published.recv().await?;
                let events: Vec<Value> = publication
                    .events
                    .iter()
                    .map(|stored| {
                        serde_json::to_value(stored).map(|mut value| value["event"].take())
                    })
                    .collect::<Result<_, _>>()?;
                seen.extend(events.iter().map(|event| event["type"].to_string()));
                if events.iter().any(|event| {
                    event["type"] == "run.updated" && event["payload"]["status"] != "running"
                }) {
                    return Ok::<_, Box<dyn std::error::Error>>(events);
                }
            }
        })
        .await;
        let difference = match written {
            Ok(written) => {
                let written: Vec<DomainEvent> = serde_json::from_value(without_ids(written?))?;
                compare(&without_ids(expected), &written, &[])
            }
            Err(_) => Some(format!(
                "the run did not end: {:?}, live {}, stored {seen:?}",
                setup.run_status().await?,
                setup.sessions.is_live(&setup.session_id),
            )),
        };
        if let Some(difference) = difference {
            let test = case["test"].as_str().unwrap_or_default();
            failures.push(format!("case {index} ({test}):\n{difference}"));
        }
        setup.sessions.shutdown().await;
    }
    println!("{checked} recorded run endings");
    assert!(checked > 0);
    assert!(
        failures.is_empty(),
        "{} of {checked} differ\n{}",
        failures.len(),
        failures.join("\n")
    );
    Ok(())
}

/// The kind of a recorded write about a provider session, with its threads and session.
fn recorded_session(events: &[Value]) -> Option<(&'static str, Vec<String>, Value)> {
    let kind = ["provider-session.attached", "provider-session.updated"]
        .into_iter()
        .find(|kind| events.iter().any(|event| event["type"] == *kind))?;
    let mut of_session = events.iter().filter(|event| event["type"] == kind);
    let first = of_session.next()?;
    let threads = std::iter::once(first)
        .chain(of_session)
        .filter_map(|event| event["threadId"].as_str().map(str::to_owned))
        .collect();
    Some((kind, threads, first["payload"].clone()))
}

/// What the original wrote when a session opened, reported itself or ended: the same on our
/// session, from the same state, writes the same events.
#[tokio::test]
async fn recorded_session_writes_are_written_as_today() -> Outcome {
    let fixture = Fixture::load("writes")?;
    let (mut checked, mut failures) = (0, Vec::new());
    for (index, case) in fixture.cases.iter().enumerate() {
        let from = case["from"]["file"].as_str().unwrap_or_default();
        if !from.ends_with("ProviderSessionManager.ts") {
            continue;
        }
        let mut expected = case["events"].as_array().ok_or("events")?.clone();
        let Some((kind, threads, payload)) = recorded_session(&expected) else {
            continue;
        };
        checked += 1;
        // With a real clock the original reads it twice for one release.
        if payload["status"] != "ready" {
            for event in &mut expected {
                if event["type"] == kind {
                    event["payload"]["updatedAt"] = event["occurredAt"].clone();
                }
            }
        }
        match replay_session_write(&fixture, case, &expected, kind, &threads, &payload).await {
            Ok(None) => {}
            Ok(Some(difference)) => failures.push(format!("case {index}:\n{difference}")),
            Err(error) => failures.push(format!("case {index}: {error}")),
        }
    }
    println!("{checked} recorded session writes");
    assert!(checked > 0);
    assert!(
        failures.is_empty(),
        "{} of {checked} differ\n{}",
        failures.len(),
        failures.join("\n")
    );
    Ok(())
}

async fn replay_session_write(
    fixture: &Fixture,
    case: &Value,
    expected: &[Value],
    kind: &str,
    threads: &[String],
    payload: &Value,
) -> Result<Option<String>, Box<dyn std::error::Error>> {
    let records = fixture.state(&case["state"])?;
    let recorded: OrchestrationV2ProviderSession = serde_json::from_value(payload.clone())?;
    let mut session = recorded.clone();
    if kind == "provider-session.updated" {
        session.status = serde_json::from_value(json!("ready"))?;
        session.last_error = None;
    }
    let detached = expected
        .iter()
        .any(|event| event["type"] == "provider-session.detached");
    let mut thread: OrchestrationV2ProviderThread = serde_json::from_value(json!({
        "id": "provider-thread:fake",
        "driver": session.driver,
        "providerInstanceId": session.provider_instance_id,
        "providerSessionId": session.id,
        "appThreadId": threads[0],
        "ownerNodeId": null,
        "nativeThreadRef": null,
        "nativeConversationHeadRef": null,
        "status": "idle",
        "firstRunOrdinal": null,
        "lastRunOrdinal": null,
        "handoffIds": [],
        "forkedFrom": null,
        "createdAt": payload["updatedAt"],
        "updatedAt": payload["updatedAt"],
    }))?;
    if let Some(stored) = records.provider_threads.first() {
        thread = stored.clone();
    }
    let session_id = session.id.clone();
    let instance_id = session.provider_instance_id.clone();
    let error = payload["lastError"].as_str().map(str::to_owned);
    let closed = Arc::new(AtomicUsize::new(0));
    let crash = Arc::new(Mutex::new(None));
    let adapter = Fake {
        script: Script::Hang,
        running: Value::Null,
        thread,
        driver: session.driver.clone(),
        session,
        instance_id: instance_id.clone(),
        idle: Some(Duration::from_secs(600)),
        signed_in: Arc::default(),
        detached: Arc::default(),
        checks: Arc::default(),
        closed,
        failure: None,
        stream: Arc::clone(&crash),
    };
    let dir = folder()?;
    let database = Database::open(dir.join("core.sqlite"))?;
    let store = Store::open(database).await?;
    store.transact(move |tx| tx.load(&records)).await?;
    let clock = Arc::new(FixedClock(time(&expected[0]["occurredAt"])?));
    let env = Env {
        store: store.clone(),
        ids: Arc::new(vanish_core::ids::RandomIds::new(Arc::clone(&clock) as _)),
        clock,
        settings: Arc::new(FixedSettings(fixture.settings(case)?)),
    };
    let sessions = Sessions::new(env, Arc::new(Live::default()), vec![Arc::new(adapter)]);
    let mut published = store.subscribe();
    for thread_id in threads {
        let model = json!({ "instanceId": instance_id, "model": payload["model"] });
        let request = OpenSession {
            thread_id: ThreadId::new(thread_id.as_str())?,
            provider_session_id: session_id.clone(),
            model_selection: serde_json::from_value(model)?,
            runtime_policy: RuntimePolicy {
                runtime_mode: serde_json::from_value(json!("full-access"))?,
                interaction_mode: serde_json::from_value(json!("default"))?,
                cwd: None,
                workspace: None,
                environment: Default::default(),
            },
            provider_thread: None,
            resume_from_session: None,
            initial_native_thread_id: None,
            imported_native_session: false,
            fork_native_session: false,
            restart_continuation_run_id: None,
        };
        sessions.open(&instance_id, request).await?;
    }
    let stream = crash.lock().map_err(|_| "poisoned")?.clone();
    let stream: Sender = stream.ok_or("no stream")?;
    if kind == "provider-session.updated" {
        // What opening wrote is not part of the case.
        while published.try_recv().is_ok() {}
        if payload["status"] == "ready" {
            let driver = recorded.driver.clone();
            let update = Update::ProviderSessionUpdated {
                driver,
                provider_session: Box::new(recorded),
            };
            stream.send(Ok(update)).await?;
        } else if let Some(error) = error {
            let lost = ProviderError::new(ProviderErrorKind::EventStream, error);
            stream.send(Err(lost)).await?;
        } else if detached {
            let thread_id = ThreadId::new(threads[0].as_str())?;
            sessions.detach(&session_id, &thread_id, None).await?;
        } else {
            sessions.shutdown().await;
        }
    }
    let wanted = expected
        .iter()
        .filter(|event| event["type"] == kind)
        .count();
    let written = tokio::time::timeout(Duration::from_secs(60), async {
        // One write per thread when the provider reports itself, else one write.
        let mut written: Vec<Value> = Vec::new();
        loop {
            let publication = published.recv().await?;
            for stored in &publication.events {
                let event = serde_json::to_value(stored)?["event"].take();
                if event["type"] == kind || event["type"] == "provider-session.detached" {
                    written.push(event);
                }
            }
            if written.iter().filter(|event| event["type"] == kind).count() >= wanted {
                return Ok::<_, Box<dyn std::error::Error>>(written);
            }
        }
    })
    .await??;
    let written: Vec<DomainEvent> = serde_json::from_value(without_ids(written))?;
    Ok(compare(&without_ids(expected.to_vec()), &written, &[]))
}

/// The recorded promotion of a queued message to a steer: the open session says whether the
/// message can join its turn.
#[tokio::test]
async fn a_queued_message_that_calls_a_skill_stays_queued() -> Outcome {
    let fixture = Fixture::load("decisions")?;
    let case = fixture
        .cases
        .iter()
        .find(|case| case["command"]["commandId"] == "promote-steer")
        .ok_or("the recorded promotion")?;
    for (text, by, refusal) in [
        (
            "$ship the lights",
            OrchestrationV2Actor::User,
            Some("Skills can't join a running turn; this message will run when the turn ends."),
        ),
        // An agent only speaks of a skill.
        ("$ship the lights", OrchestrationV2Actor::Agent, None),
        (
            "after this, check the lights",
            OrchestrationV2Actor::User,
            None,
        ),
    ] {
        let mut decision = fixture.decision(case)?;
        let queued = decision
            .state
            .messages
            .iter_mut()
            .find(|message| message.id.as_str() == "message:queued")
            .ok_or("the queued message")?;
        text.clone_into(&mut queued.text);
        queued.created_by = by;
        let setup = drive(
            decision.state,
            &RunId::new("run:secret-steer-dismiss")?,
            Script::Hang,
            Value::Null,
            decision.facts.settings,
            decision.now,
            Duration::from_secs(600),
        )
        .await?;
        setup.open().await?;
        let dispatcher = Dispatcher::new(setup.env.clone(), Arc::clone(&setup.sessions));
        let answer = dispatcher.dispatch(decision.command).await;
        match (refusal, answer) {
            (None, Ok(_)) => {}
            (Some(refusal), Err(error)) => {
                assert!(error.receipt_message().contains(refusal), "{error}");
            }
            (_, answer) => return Err(format!("{text}: {answer:?}").into()),
        }
    }
    Ok(())
}
