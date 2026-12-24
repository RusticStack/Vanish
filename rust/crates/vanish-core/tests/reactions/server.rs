//! The whole core over one database, as the server puts it together: commands, effects, sessions
//! and reactions. The test plays the agent: it gets each turn and says how it goes on.

use std::collections::BTreeSet;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;

use serde_json::{Value, json};
use tokio::sync::OwnedMutexGuard;
use tokio::sync::mpsc;
use tokio::task::{AbortHandle, JoinSet};
use vanish_contracts::{
    DateTimeUtc, MessageId, OrchestrationV2AppThread, OrchestrationV2ProviderCapabilities,
    OrchestrationV2ProviderThread, OrchestrationV2Run, ProviderDriverKind, ProviderInstanceId,
    ProviderTurnId, ServerSettings, ThreadId,
};
use vanish_core::decide::policy::LiveRuntimePolicy;
use vanish_core::dispatch::{CommandSink as _, Completions, Dispatcher};
use vanish_core::effects::launches::{AccountFacts, Accounts, Launches};
use vanish_core::effects::{
    Effects, Hold, Host, PromptCommandResult, RepositoryFolder, TitleRequest, WorkspaceFailure,
};
use vanish_core::model::{
    AppContextNote, BoxFuture, Clock, Command, DispatchResult, Error, ForkInput, OpenSession,
    Opened, ProjectCommand, ProjectRecord, ProviderAdapter, ProviderError, ProviderErrorKind,
    ProviderResult, ProviderSession, RequestAnswer, RollbackTarget, SettingsSource, SteerInput,
    StoredEvent, TerminalStatus, TurnInput, Update,
};
use vanish_core::react::Reactors;
use vanish_core::sessions::Sessions;
use vanish_core::store::{Store, reads};
use vanish_core::streams::Live;
use vanish_core::testing::{Fixture, decode};
use vanish_core::{Env, ids, recovery};
use vanish_db::Database;
use vanish_git::checkpoint::Checkpoints;
use vanish_git::{Git, GitOptions};

pub type Failed<T> = Result<T, Box<dyn std::error::Error>>;
pub type Outcome = Failed<()>;

/// The account chats run on, and another one of the same provider.
pub const ACCOUNT: &str = "claudeAgent";
pub const OTHER_ACCOUNT: &str = "claude-work";
const DRIVER: &str = "claudeAgent";
const PROJECT: &str = "project";
/// How long the core must stay silent to count as done.
const SILENCE: Duration = Duration::from_millis(600);
const PATIENCE: Duration = Duration::from_secs(120);

/// The real time, moved by what a test skips.
pub struct Time(AtomicI64);

impl Clock for Time {
    fn now(&self) -> DateTimeUtc {
        let real = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| i64::try_from(since.as_millis()).unwrap_or(0));
        DateTimeUtc::from_epoch_millis(real + self.0.load(Ordering::SeqCst)).unwrap_or_default()
    }
}

/// The user's settings, changed while the server runs.
pub struct Settings(RwLock<Arc<ServerSettings>>);

impl SettingsSource for Settings {
    fn settings(&self) -> Arc<ServerSettings> {
        self.0
            .read()
            .map(|held| Arc::clone(&held))
            .expect("settings")
    }
}

/// The parts of the server that these tests do not need.
struct Rest;

impl Host for Rest {
    fn generate_title<'a>(&'a self, _: &'a TitleRequest) -> BoxFuture<'a, Result<String, String>> {
        Box::pin(async { Ok("A title".to_owned()) })
    }

    fn lease_turn_start<'a>(
        &'a self,
        _: &'a str,
        _: Option<&'a ProjectRecord>,
    ) -> BoxFuture<'a, Hold> {
        Box::pin(async { Box::new(()) as Hold })
    }

    fn is_managed_worktree(&self, _: &str) -> bool {
        false
    }

    fn lease_rollback<'a>(&'a self, _: &'a str, _: bool) -> BoxFuture<'a, Hold> {
        Box::pin(async { Box::new(()) as Hold })
    }

    fn prepare_workspace<'a>(
        &'a self,
        _: &'a OrchestrationV2AppThread,
        _: bool,
    ) -> BoxFuture<'a, Result<(), WorkspaceFailure>> {
        Box::pin(async { Ok(()) })
    }

    fn prompt_command<'a>(
        &'a self,
        _: &'a ProviderInstanceId,
        _: &'a str,
        _: bool,
    ) -> BoxFuture<'a, Option<PromptCommandResult>> {
        Box::pin(async { None })
    }

    fn app_context<'a>(&'a self, _: &'a ThreadId) -> BoxFuture<'a, Vec<AppContextNote>> {
        Box::pin(async { Vec::new() })
    }

    fn repository_folders<'a>(
        &'a self,
        _: &'a OrchestrationV2AppThread,
    ) -> BoxFuture<'a, Option<Vec<RepositoryFolder>>> {
        Box::pin(async { Some(Vec::new()) })
    }

    fn workspace_changed<'a>(&'a self, _: Vec<String>) -> BoxFuture<'a, ()> {
        Box::pin(async {})
    }

    fn cleanup_scheduled_tasks<'a>(&'a self, _: &'a ThreadId) -> BoxFuture<'a, Result<(), Error>> {
        Box::pin(async { Ok(()) })
    }

    fn cleanup_terminals<'a>(&'a self, _: &'a ThreadId) -> BoxFuture<'a, Result<(), Error>> {
        Box::pin(async { Ok(()) })
    }

    fn cleanup_previews<'a>(&'a self, _: &'a ThreadId) -> BoxFuture<'a, Result<(), Error>> {
        Box::pin(async { Ok(()) })
    }

    fn cleanup_attachments<'a>(&'a self, _: &'a [String]) -> BoxFuture<'a, Result<(), Error>> {
        Box::pin(async { Ok(()) })
    }
}

// --- the agent -------------------------------------------------------------------------------

/// What the core asked of the agent's sessions, besides turns.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Call {
    Interrupt(ThreadId),
    Close(ThreadId),
    /// Closed, and taken off the list of the provider's own programs.
    Archive(ThreadId),
    ReleaseContinuation(ThreadId),
    Limit(ProviderInstanceId),
}

/// The accounts as the provider list knows them: signed in, with nothing known of their usage.
struct Known(tokio::sync::watch::Sender<()>);

impl Accounts for Known {
    fn list(&self) -> Vec<AccountFacts> {
        let account = |id: &str| AccountFacts {
            provider: decode(
                &json!({
                    "instanceId": id, "driver": DRIVER, "auth": { "status": "authenticated" },
                    "models": [], "enabled": true, "installed": true, "version": null,
                    "status": "ready", "checkedAt": "2026-01-01T00:00:00.000Z",
                    "slashCommands": [], "skills": [],
                }),
                "provider",
            )
            .expect("provider"),
            sign_in: Some(id.to_owned()),
            checked: true,
            login_checked_at: DateTimeUtc::default(),
            usage: Vec::new(),
        };
        [ACCOUNT, OTHER_ACCOUNT].map(account).into()
    }

    fn changes(&self) -> tokio::sync::watch::Receiver<()> {
        self.0.subscribe()
    }
}

/// How the provider keeps its conversations.
#[derive(Clone, Copy)]
struct Process {
    /// All conversations of an account live in one process.
    shared: bool,
    idle: Duration,
}

struct Account {
    process: Arc<Mutex<Process>>,
    instance_id: ProviderInstanceId,
    driver: ProviderDriverKind,
    capabilities: OrchestrationV2ProviderCapabilities,
    turns: mpsc::UnboundedSender<Turn>,
    steers: mpsc::UnboundedSender<Steer>,
    calls: Arc<Mutex<Vec<Call>>>,
    /// Held while the agent is slow to take a turn.
    starts: Arc<tokio::sync::Mutex<()>>,
}

impl ProviderAdapter for Account {
    fn instance_id(&self) -> &ProviderInstanceId {
        &self.instance_id
    }

    fn driver(&self) -> &ProviderDriverKind {
        &self.driver
    }

    fn capabilities(&self) -> OrchestrationV2ProviderCapabilities {
        let mut capabilities = self.capabilities.clone();
        capabilities
            .sessions
            .supports_multiple_provider_threads_per_session = self.process().shared;
        capabilities
    }

    fn open(&self, request: OpenSession) -> BoxFuture<'_, ProviderResult<Opened>> {
        Box::pin(async move {
            let (updates, receiver) = mpsc::channel(64);
            let native_id = format!("native-{}-{}", self.instance_id, request.thread_id);
            let id = ids::provider_thread(&self.driver, Some(&self.instance_id), &native_id);
            let new = json!({
                "id": id, "driver": self.driver, "providerInstanceId": self.instance_id,
                "providerSessionId": request.provider_session_id, "appThreadId": request.thread_id,
                "ownerNodeId": null,
                "nativeThreadRef": { "driver": self.driver, "nativeId": native_id, "strength": "strong" },
                "nativeConversationHeadRef": null, "status": "active", "firstRunOrdinal": null,
                "lastRunOrdinal": null, "handoffIds": [], "forkedFrom": null,
                "pendingBackgroundTasks": [], "contextUsage": null,
                "createdAt": "2026-01-01T00:00:00.000Z", "updatedAt": "2026-01-01T00:00:00.000Z",
            });
            let mut thread: OrchestrationV2ProviderThread = match request.provider_thread {
                Some(known) if known.native_thread_ref.is_some() => *known,
                _ => from_json(new)?,
            };
            thread.provider_session_id = Some(request.provider_session_id.clone());
            let record = from_json(json!({
                "id": request.provider_session_id, "driver": self.driver,
                "providerInstanceId": self.instance_id, "status": "ready",
                "cwd": request.runtime_policy.cwd.clone().unwrap_or_default(),
                "model": request.model_selection.model, "capabilities": self.capabilities(),
                "createdAt": "2026-01-01T00:00:00.000Z", "updatedAt": "2026-01-01T00:00:00.000Z",
                "lastError": null,
            }))?;
            let conversation = Conversation {
                account: Arc::new(Account {
                    process: Arc::clone(&self.process),
                    instance_id: self.instance_id.clone(),
                    driver: self.driver.clone(),
                    capabilities: self.capabilities.clone(),
                    turns: self.turns.clone(),
                    steers: self.steers.clone(),
                    calls: Arc::clone(&self.calls),
                    starts: Arc::clone(&self.starts),
                }),
                thread: thread.clone(),
                thread_id: request.thread_id,
                current: Mutex::new(None),
                updates,
            };
            Ok(Opened {
                session: Arc::new(conversation),
                provider_thread: Box::new(thread),
                provider_session: Box::new(record),
                updates: receiver,
            })
        })
    }

    fn limit_reached(&self) {
        self.note(Call::Limit(self.instance_id.clone()));
    }
}

impl Account {
    fn process(&self) -> Process {
        *self.process.lock().expect("process")
    }

    fn note(&self, call: Call) {
        self.calls.lock().expect("calls").push(call);
    }
}

struct Conversation {
    account: Arc<Account>,
    thread: OrchestrationV2ProviderThread,
    thread_id: ThreadId,
    /// The turn an interrupt ends.
    current: Mutex<Option<Turn>>,
    updates: mpsc::Sender<ProviderResult<Update>>,
}

fn from_json<T: serde::de::DeserializeOwned>(value: Value) -> ProviderResult<T> {
    serde_json::from_value(value)
        .map_err(|error| ProviderError::new(ProviderErrorKind::Protocol, error.to_string()))
}

fn unsupported<'a, T: Send + 'a>() -> BoxFuture<'a, ProviderResult<T>> {
    Box::pin(async {
        Err(ProviderError::new(
            ProviderErrorKind::Protocol,
            "not scripted",
        ))
    })
}

impl ProviderSession for Conversation {
    fn start_turn(&self, input: TurnInput) -> BoxFuture<'_, ProviderResult<()>> {
        Box::pin(async move {
            drop(self.account.starts.lock().await);
            let driver = self.account.driver.clone();
            let native_turn = format!("{}:{}", self.thread.id, input.attempt_id);
            let turn = Turn {
                turn_id: ids::provider_turn(&driver, &native_turn),
                instance_id: self.account.instance_id.clone(),
                driver,
                input,
                updates: self.updates.clone(),
                fails_when_stopped: Arc::default(),
                asked: Arc::default(),
            };
            turn.report(json!({
                "type": "provider_turn.updated",
                "threadId": turn.input.app_thread.id,
                "providerTurn": {
                    "id": turn.turn_id, "providerThreadId": turn.input.provider_thread.id,
                    "nodeId": turn.input.root_node_id, "runAttemptId": turn.input.attempt_id,
                    "nativeTurnRef": { "driver": turn.driver, "nativeId": native_turn, "strength": "weak" },
                    "ordinal": turn.input.provider_turn_ordinal, "status": "running",
                    "startedAt": "2026-01-01T00:00:00.000Z", "completedAt": null,
                },
            }))
            .await;
            *self.current.lock().expect("turn") = Some(turn.clone());
            let _ = self.account.turns.send(turn);
            Ok(())
        })
    }

    fn steer(&self, input: SteerInput) -> BoxFuture<'_, ProviderResult<()>> {
        let turn = self.current.lock().expect("turn").clone();
        Box::pin(async move {
            let Some(turn) = turn else {
                return unsupported().await;
            };
            let _ = self.account.steers.send(Steer { input, turn });
            Ok(())
        })
    }

    fn interrupt(&self, _: ProviderTurnId, _: bool) -> BoxFuture<'_, ProviderResult<()>> {
        self.account.note(Call::Interrupt(self.thread_id.clone()));
        let turn = self.current.lock().expect("turn").take();
        Box::pin(async move {
            if let Some(turn) = turn {
                let failure = turn.fails_when_stopped.lock().expect("failure").clone();
                let status = if failure.is_null() {
                    TerminalStatus::Interrupted
                } else {
                    TerminalStatus::Failed
                };
                turn.end(status, failure).await;
            }
            Ok(())
        })
    }

    fn respond(&self, answer: RequestAnswer) -> BoxFuture<'_, ProviderResult<()>> {
        let turn = self.current.lock().expect("turn").clone();
        Box::pin(async move {
            let Some(turn) = turn else {
                return unsupported().await;
            };
            let asked = turn
                .asked
                .lock()
                .expect("asked")
                .iter()
                .cloned()
                .find(|request| request["id"] == answer.request_id.as_str());
            if let Some(mut request) = asked {
                request["status"] = json!("resolved");
                request["resolvedAt"] = json!("2026-01-01T00:00:01.000Z");
                turn.report(json!({
                    "type": "runtime_request.updated", "threadId": turn.thread_id(),
                    "runtimeRequest": request,
                }))
                .await;
            }
            Ok(())
        })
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
        self.account.note(Call::Close(self.thread_id.clone()));
        Box::pin(async { Ok(()) })
    }

    fn can_archive(&self) -> bool {
        self.account.process().shared
    }

    fn close_and_archive(&self) -> BoxFuture<'_, ProviderResult<()>> {
        self.account.note(Call::Archive(self.thread_id.clone()));
        Box::pin(async { Ok(()) })
    }

    fn compact(&self, turn: TurnInput) -> BoxFuture<'_, ProviderResult<()>> {
        self.start_turn(turn)
    }

    fn release_continuation(&self, _: vanish_contracts::ProviderThreadId) -> BoxFuture<'_, ()> {
        self.account
            .note(Call::ReleaseContinuation(self.thread_id.clone()));
        Box::pin(async {})
    }

    fn idle_timeout(&self) -> Option<Duration> {
        Some(self.account.process().idle)
    }
}

/// A turn the agent was given.
#[derive(Clone)]
pub struct Turn {
    pub input: TurnInput,
    pub instance_id: ProviderInstanceId,
    driver: ProviderDriverKind,
    turn_id: ProviderTurnId,
    updates: mpsc::Sender<ProviderResult<Update>>,
    /// The failure an interrupt meets, instead of ending the turn as interrupted.
    fails_when_stopped: Arc<Mutex<Value>>,
    asked: Arc<Mutex<Vec<Value>>>,
}

/// A message the agent got while it worked.
pub struct Steer {
    pub input: SteerInput,
    turn: Turn,
}

impl Steer {
    pub fn text(&self) -> &str {
        &self.input.message.text
    }

    /// The agent read it.
    pub async fn read(&self) {
        self.turn
            .report(json!({
                "type": "steer.updated",
                "threadId": self.turn.input.app_thread.id,
                "runId": self.input.run_id,
                "messageId": self.input.message.message_id,
                "status": "completed",
            }))
            .await;
    }
}

fn limit(reset_at: Option<DateTimeUtc>) -> Value {
    let mut failure = json!({
        "class": "usage_limit", "message": "You've hit your limit.", "code": "rate_limit",
        "retryable": false,
    });
    if let Some(reset_at) = reset_at {
        failure["resetAt"] = json!(reset_at);
    }
    failure
}

impl Turn {
    pub fn text(&self) -> &str {
        &self.input.message.text
    }

    pub fn thread_id(&self) -> &ThreadId {
        &self.input.app_thread.id
    }

    pub async fn report(&self, mut update: Value) {
        update["driver"] = json!(self.driver);
        let update = decode(&update, "update").expect("update");
        let _ = self.updates.send(Ok(update)).await;
    }

    /// Reports an item of the turn; `fields` are the ones of its type.
    pub async fn item(&self, id: &str, ordinal: u64, fields: Value) {
        let at = "2026-01-01T00:00:00.000Z";
        let mut item = json!({
            "id": format!("turn-item:{}:{id}", self.input.run_id),
            "threadId": self.thread_id(), "runId": self.input.run_id,
            "nodeId": self.input.root_node_id,
            "providerThreadId": self.input.provider_thread.id, "providerTurnId": self.turn_id,
            "nativeItemRef": null, "parentItemId": null,
            "ordinal": self.input.provider_turn_ordinal * 100 + ordinal,
            "status": "completed", "title": null,
            "startedAt": at, "completedAt": at, "updatedAt": at,
        });
        for (name, value) in fields.as_object().into_iter().flatten() {
            item[name] = value.clone();
        }
        self.report(json!({ "type": "turn_item.updated", "turnItem": item }))
            .await;
    }

    /// The conversation fills `tokens` of the context, cached until `expires_at`.
    pub async fn fill_context(&self, tokens: u64, expires_at: DateTimeUtc) {
        self.report(json!({
            "type": "provider_turn.updated", "threadId": self.thread_id(),
            "providerTurn": {
                "id": self.turn_id, "providerThreadId": self.input.provider_thread.id,
                "nodeId": self.input.root_node_id, "runAttemptId": self.input.attempt_id,
                "nativeTurnRef": null, "ordinal": self.input.provider_turn_ordinal,
                "status": "running", "startedAt": "2026-01-01T00:00:00.000Z",
                "completedAt": null,
                "tokenUsage": {
                    "usedTokens": tokens, "promptCacheExpiresAt": expires_at,
                    "updatedAt": "2026-01-01T00:00:00.000Z",
                },
            },
        }))
        .await;
    }

    pub async fn say(&self, text: &str) {
        let message = format!("message:{}:answer", self.input.run_id);
        let fields = json!({
            "type": "assistant_message", "messageId": message, "text": text, "streaming": false,
        });
        self.item("answer", 1, fields).await;
    }

    /// Asks the user. A `live` question blocks the agent; the other kind is answered with a
    /// later message, and outlives the process.
    pub async fn ask(&self, name: &str, live: bool) -> String {
        let id = format!("request:{}:{name}", self.input.run_id);
        let capability = if live {
            json!({
                "type": "live",
                "providerSessionId": self.input.provider_thread.provider_session_id,
            })
        } else {
            json!({ "type": "message" })
        };
        let request = json!({
            "id": id, "nodeId": self.input.root_node_id, "providerTurnId": self.turn_id,
            "nativeRequestRef": null, "kind": "user_input", "status": "pending",
            "responseCapability": capability, "createdAt": "2026-01-01T00:00:00.000Z",
            "resolvedAt": null,
        });
        self.asked.lock().expect("asked").push(request.clone());
        self.report(json!({
            "type": "runtime_request.updated", "threadId": self.thread_id(),
            "runtimeRequest": request,
        }))
        .await;
        id
    }

    /// Goes on by itself after its turn, with something that finished in the background.
    pub async fn go_on(&self, detail: &str) {
        self.report(json!({
            "type": "continuation.requested",
            "request": {
                "threadId": self.thread_id(), "providerThreadId": self.input.provider_thread.id,
                "detail": detail,
            },
        }))
        .await;
    }

    /// The provider timed out before it took the prompt.
    pub async fn drop_prompt(&self) {
        let failure = json!({
            "class": "transport_error", "message": "The provider did not answer.", "code": null,
            "retryable": true,
        });
        let at = "2026-01-01T00:00:00.000Z";
        self.report(json!({
            "type": "provider_turn.updated", "threadId": self.thread_id(),
            "providerTurn": {
                "id": self.turn_id, "providerThreadId": self.input.provider_thread.id,
                "nodeId": self.input.root_node_id, "runAttemptId": self.input.attempt_id,
                "nativeTurnRef": null, "ordinal": self.input.provider_turn_ordinal,
                "status": "failed", "startedAt": at, "completedAt": at, "promptDropped": true,
            },
        }))
        .await;
        self.report(json!({
            "type": "turn.terminal", "providerThreadId": self.input.provider_thread.id,
            "providerTurnId": self.turn_id, "runOrdinal": self.input.run_ordinal,
            "status": "failed", "failure": failure, "threadDisposition": "reusable",
            "promptDropped": true,
        }))
        .await;
    }

    pub async fn complete(&self) {
        self.end(TerminalStatus::Completed, Value::Null).await;
    }

    /// The account has nothing left until `reset_at`.
    pub async fn reach_limit(&self, reset_at: Option<DateTimeUtc>) {
        self.end(TerminalStatus::Failed, limit(reset_at)).await;
    }

    /// The limit arrives while the agent is being stopped.
    pub fn reach_limit_when_stopped(&self, reset_at: DateTimeUtc) {
        *self.fails_when_stopped.lock().expect("failure") = limit(Some(reset_at));
    }

    pub async fn end(&self, status: TerminalStatus, failure: Value) {
        self.report(json!({
            "type": "turn.terminal", "providerThreadId": self.input.provider_thread.id,
            "providerTurnId": self.turn_id, "runOrdinal": self.input.run_ordinal,
            "status": status, "failure": failure, "threadDisposition": "reusable",
        }))
        .await;
    }
}

// --- the server ------------------------------------------------------------------------------

/// Wakes a parent with its finished tasks, as the server connects it.
struct Offers(Arc<Reactors>);

impl Completions for Offers {
    fn offer<'a>(&'a self, parent_thread_id: &'a ThreadId) -> BoxFuture<'a, Result<(), Error>> {
        Box::pin(self.0.offer_delegated_completions(parent_thread_id))
    }
}

/// What outlives a process.
pub struct Disk {
    store: Store,
    clock: Arc<Time>,
    settings: Arc<Settings>,
    dir: tempfile::TempDir,
    calls: Arc<Mutex<Vec<Call>>>,
    process: Arc<Mutex<Process>>,
}

pub struct Server {
    pub env: Env,
    pub dispatcher: Arc<Dispatcher>,
    pub sessions: Arc<Sessions>,
    pub reactors: Arc<Reactors>,
    turns: mpsc::UnboundedReceiver<Turn>,
    /// Turns that came while the test waited for one on another thread.
    came: Vec<Turn>,
    steers: mpsc::UnboundedReceiver<Steer>,
    starts: Arc<tokio::sync::Mutex<()>>,
    running: JoinSet<()>,
    reacting: AbortHandle,
    executing: AbortHandle,
    disk: Disk,
    _offers: Arc<Offers>,
}

fn capabilities() -> OrchestrationV2ProviderCapabilities {
    let fixture = Fixture::load("ingest").expect("fixture");
    fixture
        .cases
        .iter()
        .filter_map(|case| fixture.state(&case["state"]).ok())
        .flat_map(|state| state.provider_sessions)
        .find(|session| session.driver.as_str() == DRIVER)
        .expect("a recorded session")
        .capabilities
}

pub fn thread_id(name: &str) -> ThreadId {
    ThreadId::new(format!("thread:{name}")).expect("thread id")
}

impl Disk {
    /// An empty database with one project.
    pub async fn new(settings: Value) -> Failed<Self> {
        let dir = tempfile::tempdir()?;
        let store = Store::open(Database::open(dir.path().join("core.sqlite"))?).await?;
        Ok(Self {
            store,
            clock: Arc::new(Time(AtomicI64::new(0))),
            settings: Arc::new(Settings(RwLock::new(Arc::new(decode(
                &settings, "settings",
            )?)))),
            dir,
            calls: Arc::default(),
            process: Arc::new(Mutex::new(Process {
                shared: false,
                idle: Duration::from_secs(600),
            })),
        })
    }

    pub fn skip(&self, time: Duration) {
        let millis = i64::try_from(time.as_millis()).unwrap_or(i64::MAX);
        self.clock.0.fetch_add(millis, Ordering::SeqCst);
    }

    /// Starts the server over what is stored, in the order the real one does.
    pub async fn start(self) -> Failed<Server> {
        let env = Env {
            store: self.store.clone(),
            ids: Arc::new(ids::RandomIds::new(Arc::clone(&self.clock) as _)),
            clock: Arc::clone(&self.clock) as _,
            settings: Arc::clone(&self.settings) as _,
        };
        let (turn_sender, turns) = mpsc::unbounded_channel();
        let (steer_sender, steers) = mpsc::unbounded_channel();
        let capabilities = capabilities();
        let starts = Arc::default();
        let accounts = [ACCOUNT, OTHER_ACCOUNT].map(|id| {
            Arc::new(Account {
                process: Arc::clone(&self.process),
                instance_id: ProviderInstanceId::new(id).expect("instance id"),
                driver: ProviderDriverKind::new(DRIVER).expect("driver"),
                capabilities: capabilities.clone(),
                turns: turn_sender.clone(),
                steers: steer_sender.clone(),
                calls: Arc::clone(&self.calls),
                starts: Arc::clone(&starts),
            }) as Arc<dyn ProviderAdapter>
        });
        let sessions = Sessions::new(env.clone(), Arc::new(Live::default()), accounts.to_vec());
        let dispatcher = Arc::new(Dispatcher::new(env.clone(), Arc::clone(&sessions)));
        let reactors = Arc::new(Reactors::new(
            env.clone(),
            Arc::clone(&sessions),
            Arc::clone(&dispatcher),
        ));
        let offers = Arc::new(Offers(Arc::clone(&reactors)));
        let offering: Arc<dyn Completions> = Arc::clone(&offers) as _;
        dispatcher.use_completions(Arc::downgrade(&offering));
        let git = Git::new(GitOptions {
            ceiling_directory: Some(self.dir.path().to_path_buf()),
            env: Vec::new(),
        });
        let known = Arc::new(Known(tokio::sync::watch::Sender::new(())));
        let launches = Launches::new(known, Arc::clone(&self.clock) as _);
        sessions.use_launches(Arc::clone(&launches));
        let effects = Effects::new(
            env.clone(),
            Arc::clone(&sessions),
            Arc::clone(&dispatcher) as _,
            Arc::new(Rest),
            Arc::new(LiveRuntimePolicy::new(Arc::clone(&self.settings) as _)),
            Checkpoints::new(git.clone()),
            git,
            launches,
        );
        recovery::at_start(&env).await?;
        let mut running = JoinSet::new();
        let executing = running.spawn(async move { effects.run().await.expect("effects") });
        let run = Arc::clone(&reactors);
        let reacting = running.spawn(async move { run.run().await.expect("reactions") });
        Ok(Server {
            env,
            dispatcher,
            sessions,
            reactors,
            turns,
            came: Vec::new(),
            steers,
            starts,
            running,
            reacting,
            executing,
            disk: self,
            _offers: offers,
        })
    }
}

impl Server {
    pub async fn new(settings: Value) -> Failed<Self> {
        let server = Disk::new(settings).await?.start().await?;
        let command: ProjectCommand = decode(
            &json!({
                "type": "project.create", "commandId": "create-project", "projectId": PROJECT,
                "title": "Project", "workspaceRoot": server.disk.dir.path().to_string_lossy(),
            }),
            "project command",
        )?;
        server.dispatcher.dispatch_project(command).await?;
        Ok(server)
    }

    /// Ends the process at once: nothing is closed or written.
    pub async fn crash(mut self) -> Disk {
        self.running.shutdown().await;
        self.disk
    }

    /// Ends the server in order, as at an update.
    pub async fn stop(mut self) -> Failed<Disk> {
        self.running.shutdown().await;
        recovery::prepare_for_shutdown(&self.env).await?;
        self.sessions.shutdown().await;
        recovery::after_shutdown(&self.env).await?;
        Ok(self.disk)
    }

    /// From here on nothing reacts, as when the server ends right after a commit.
    pub fn stop_reacting(&self) {
        self.reacting.abort();
    }

    /// From here on no effect runs.
    pub fn stop_executing(&self) {
        self.executing.abort();
    }

    /// All conversations live in one process, which lets one go after `idle`.
    pub fn share_process(&self, idle: Duration) {
        *self.disk.process.lock().expect("process") = Process { shared: true, idle };
    }

    /// The agent takes no turn until the guard is dropped.
    pub async fn hold_starts(&self) -> OwnedMutexGuard<()> {
        Arc::clone(&self.starts).lock_owned().await
    }

    pub fn now(&self) -> DateTimeUtc {
        self.env.clock.now()
    }

    pub fn in_time(&self, time: Duration) -> DateTimeUtc {
        let millis = i64::try_from(time.as_millis()).unwrap_or(i64::MAX);
        DateTimeUtc::from_epoch_millis(self.now().epoch_millis() + millis).unwrap_or_default()
    }

    /// Lets time pass that nobody waits for. A sleeping timer does not see it, as after the
    /// computer slept, so the reactions are told to look.
    pub fn skip(&self, time: Duration) {
        self.disk.skip(time);
        self.reactors.settings_changed();
    }

    pub fn change_settings(&self, settings: &Value) -> Outcome {
        *self.disk.settings.0.write().expect("settings") = Arc::new(decode(settings, "settings")?);
        self.reactors.settings_changed();
        Ok(())
    }

    /// Sends a command as a client does.
    pub async fn send(&self, mut command: Value) -> Result<DispatchResult, Error> {
        if command["commandId"].is_null() {
            let id = self.env.ids.allocate(vanish_core::model::IdRequest::Event);
            command["commandId"] = json!(format!("command:{id}"));
        }
        let command: Command = decode(&command, "command").expect("command");
        self.dispatcher.dispatch(command).await
    }

    pub async fn create_thread(&self, name: &str) -> Failed<ThreadId> {
        let id = thread_id(name);
        self.send(json!({
            "type": "thread.create", "threadId": id, "projectId": PROJECT, "title": name,
            "modelSelection": { "instanceId": ACCOUNT, "model": "claude-sonnet-4-6" },
            "runtimeMode": "full-access", "interactionMode": "default", "branch": null,
            "worktreePath": null, "createdBy": "user", "creationSource": "web",
        }))
        .await?;
        Ok(id)
    }

    /// The user writes a message. `fields` are added to the command.
    pub async fn write(
        &self,
        thread_id: &ThreadId,
        text: &str,
        fields: Value,
    ) -> Failed<MessageId> {
        let id = self.env.ids.allocate(vanish_core::model::IdRequest::Event);
        let message_id = MessageId::new(format!("message:{id}"))?;
        let mut command = json!({
            "type": "message.dispatch", "threadId": thread_id, "messageId": message_id,
            "text": text, "attachments": [], "createdBy": "user", "creationSource": "web",
            "dispatchMode": { "type": "start_immediately" },
        });
        for (name, value) in fields.as_object().into_iter().flatten() {
            command[name] = value.clone();
        }
        self.send(command).await?;
        Ok(message_id)
    }

    /// The next turn the agent gets.
    pub async fn turn(&mut self) -> Turn {
        if !self.came.is_empty() {
            return self.came.remove(0);
        }
        self.next_turn().await
    }

    /// The next turn of one thread.
    pub async fn turn_on(&mut self, thread: &ThreadId) -> Turn {
        if let Some(at) = self.came.iter().position(|turn| turn.thread_id() == thread) {
            return self.came.remove(at);
        }
        loop {
            let turn = self.next_turn().await;
            if turn.thread_id() == thread {
                return turn;
            }
            self.came.push(turn);
        }
    }

    async fn next_turn(&mut self) -> Turn {
        match tokio::time::timeout(PATIENCE, self.turns.recv()).await {
            Ok(Some(turn)) => turn,
            _ => panic!("no turn started\n{}", self.state().await),
        }
    }

    /// The next message the agent gets while it works.
    pub async fn steer(&mut self) -> Steer {
        match tokio::time::timeout(PATIENCE, self.steers.recv()).await {
            Ok(Some(steer)) => steer,
            _ => panic!("no steer came\n{}", self.state().await),
        }
    }

    /// The agent of a turn gives a task to another agent.
    pub async fn delegate(&mut self, from: &Turn, task: &str, wake: &str) -> Failed<Turn> {
        self.send(json!({
            "type": "delegated_task.request", "commandId": format!("delegate:{task}"),
            "parentThreadId": from.thread_id(), "parentRunId": from.input.run_id,
            "parentNodeId": from.input.root_node_id, "task": task, "completionWake": wake,
            "modelSelection": { "instanceId": ACCOUNT, "model": "claude-sonnet-4-6" },
            "runtimeMode": "full-access", "interactionMode": "default",
            "createdBy": "agent", "creationSource": "mcp",
        }))
        .await?;
        let turn = self.turn().await;
        assert_eq!(turn.text(), task);
        Ok(turn)
    }

    pub fn steer_that_came(&mut self) -> Option<Steer> {
        self.steers.try_recv().ok()
    }

    /// Creates a thread whose first turn runs.
    pub async fn working(&mut self, name: &str) -> Failed<(ThreadId, Turn)> {
        let id = self.create_thread(name).await?;
        self.write(&id, "Do the work.", json!({})).await?;
        Ok((id, self.turn().await))
    }

    /// Waits until nothing happens any more, and checks that no turn and no steer came.
    pub async fn stays_quiet(&mut self) {
        self.settled().await;
        let came = (!self.came.is_empty()).then(|| self.came.remove(0));
        if let Some(turn) = came.or_else(|| self.turns.try_recv().ok()) {
            panic!(
                "a turn started: {:?} on {}\n{}",
                turn.text(),
                turn.instance_id,
                self.state().await
            );
        }
        if let Ok(steer) = self.steers.try_recv() {
            panic!("a steer came: {:?}", steer.text());
        }
    }

    /// Waits until nothing is written and no effect is open for a while.
    pub async fn settled(&self) {
        let mut published = self.env.store.subscribe();
        let waited = tokio::time::timeout(PATIENCE, async {
            loop {
                let quiet = tokio::time::timeout(SILENCE, published.recv())
                    .await
                    .is_err();
                if quiet && self.open_effects().await == 0 {
                    return;
                }
            }
        });
        assert!(waited.await.is_ok(), "never quiet\n{}", self.state().await);
    }

    async fn open_effects(&self) -> i64 {
        self.read(|conn| {
            Ok(conn.query_row(
                "SELECT count(*) FROM outbox WHERE status IN ('pending', 'running')
                   AND available_at <= (SELECT max(created_at) + 60000 FROM outbox)",
                [],
                |row| row.get(0),
            )?)
        })
        .await
    }

    pub async fn read<T: Send + 'static>(
        &self,
        work: impl FnOnce(&vanish_db::rusqlite::Connection) -> Result<T, Error> + Send + 'static,
    ) -> T {
        self.env
            .store
            .read(move |conn| work(conn))
            .await
            .expect("read")
    }

    /// Waits until `what` is so for the stored thread.
    pub async fn until(&self, what: &str, holds: impl Fn(&Stored) -> bool) -> Stored {
        let mut published = self.env.store.subscribe();
        let waited = tokio::time::timeout(PATIENCE, async {
            loop {
                let stored = self.stored().await;
                if holds(&stored) {
                    return stored;
                }
                let _ = tokio::time::timeout(Duration::from_secs(1), published.recv()).await;
            }
        });
        match waited.await {
            Ok(stored) => stored,
            Err(_) => panic!("never came true: {what}\n{}", self.state().await),
        }
    }

    pub async fn stored(&self) -> Stored {
        self.read(|conn| {
            let bodies = |sql: &str| -> Result<Vec<Value>, Error> {
                let mut statement = conn.prepare(sql)?;
                let rows = statement.query_map([], |row| row.get::<_, String>(0))?;
                Ok(rows
                    .collect::<Result<Vec<_>, _>>()?
                    .iter()
                    .map(|body| serde_json::from_str(body).expect("json"))
                    .collect())
            };
            Ok(Stored {
                threads: bodies("SELECT body FROM threads ORDER BY rowid")?,
                runs: bodies("SELECT body FROM runs ORDER BY thread_id, ordinal")?,
                messages: bodies("SELECT body FROM messages ORDER BY row")?,
                items: bodies("SELECT body FROM items ORDER BY thread_id, ordinal")?,
                subagents: bodies("SELECT body FROM subagents ORDER BY rowid")?,
                requests: bodies("SELECT body FROM records WHERE kind = 'request' ORDER BY rowid")?,
            })
        })
        .await
    }

    /// What is stored, for a failed test.
    async fn state(&self) -> String {
        let stored = self.stored().await;
        let effects: Vec<String> = self
            .read(|conn| {
                let mut statement = conn.prepare(
                    "SELECT type || ' ' || status || ' ' || coalesce(last_error, '') FROM outbox",
                )?;
                let rows = statement.query_map([], |row| row.get(0))?;
                Ok(rows.collect::<Result<_, _>>()?)
            })
            .await;
        let mut text = String::new();
        for run in &stored.runs {
            text.push_str(&format!(
                "run {} {} {}\n",
                run["threadId"], run["ordinal"], run["status"]
            ));
        }
        for message in &stored.messages {
            text.push_str(&format!(
                "message {} {} {}\n",
                message["threadId"], message["role"], message["text"]
            ));
        }
        for item in stored.items.iter().filter(|item| item["type"] == "error") {
            text.push_str(&format!("error {}\n", item["failure"]));
        }
        for effect in effects {
            text.push_str(&format!("effect {effect}\n"));
        }
        text
    }

    pub fn calls(&self) -> Vec<Call> {
        self.disk.calls.lock().expect("calls").clone()
    }

    pub async fn thread(&self, id: &ThreadId) -> OrchestrationV2AppThread {
        let id = id.clone();
        self.read(move |conn| reads::thread(conn, &id))
            .await
            .expect("thread")
    }

    pub async fn runs(&self, id: &ThreadId) -> Vec<OrchestrationV2Run> {
        let id = id.clone();
        self.read(move |conn| reads::runs(conn, &id)).await
    }

    /// The events stored for a thread, by type.
    pub async fn events(&self, id: &ThreadId) -> Vec<StoredEvent> {
        let id = id.clone();
        self.read(move |conn| {
            let mut statement =
                conn.prepare("SELECT DISTINCT command_id FROM events WHERE thread_id = ?1")?;
            let commands = statement
                .query_map([id.as_str()], |row| row.get::<_, Option<String>>(0))?
                .collect::<Result<BTreeSet<_>, _>>()?;
            let mut events = Vec::new();
            for command in commands.into_iter().flatten() {
                if let Ok(command) = vanish_contracts::CommandId::new(command) {
                    events.extend(reads::events_by_command(conn, &command)?);
                }
            }
            Ok(events)
        })
        .await
    }
}

/// The records as stored, in JSON.
pub struct Stored {
    pub threads: Vec<Value>,
    pub runs: Vec<Value>,
    pub messages: Vec<Value>,
    pub items: Vec<Value>,
    pub subagents: Vec<Value>,
    pub requests: Vec<Value>,
}

impl Stored {
    pub fn thread(&self, id: &ThreadId) -> &Value {
        self.threads
            .iter()
            .find(|thread| thread["id"] == id.as_str())
            .unwrap_or(&Value::Null)
    }

    /// The texts of the user's side of a thread, oldest first.
    pub fn sent(&self, id: &ThreadId) -> Vec<&str> {
        self.messages
            .iter()
            .filter(|message| message["threadId"] == id.as_str() && message["role"] == "user")
            .filter_map(|message| message["text"].as_str())
            .collect()
    }

    pub fn statuses(&self, id: &ThreadId) -> Vec<&str> {
        self.runs
            .iter()
            .filter(|run| run["threadId"] == id.as_str())
            .filter_map(|run| run["status"].as_str())
            .collect()
    }
}
