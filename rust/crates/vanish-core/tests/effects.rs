//! Effects run for real: a recorded first message, a scripted provider, a real git repository.
//! The crash tests run one effect in a child process, abort it at each point of its life, start
//! again from the database file and check what was done, and how often.

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};
use tokio::sync::{Notify, mpsc};
use vanish_contracts::{
    DateTimeUtc, OrchestrationV2ProviderCapabilities, OrchestrationV2ProviderSession,
    OrchestrationV2ProviderThread, OrchestrationV2ProviderTurn, ProviderDriverKind,
    ProviderInstanceId, ProviderTurnId, ThreadId,
};
use vanish_core::Env;
use vanish_core::decide::policy::LiveRuntimePolicy;
use vanish_core::dispatch::CommandSink;
use vanish_core::effects::launches::{AccountFacts, Accounts};
use vanish_core::effects::worker::{Execute, Worker};
use vanish_core::effects::{
    Effects, Failure, Hold, Host, LaneLimits, LaunchSlot, Launches, PromptCommandResult,
    RepositoryFolder, TitleRequest, WorkspaceFailure, lane_limits,
};
use vanish_core::model::{
    BoxFuture, ClaimOptions, Clock, Command, Commit, DispatchResult, DomainEvent, Effect,
    EffectLane, EffectRequest, Error, ForkInput, OpenSession, Opened, PendingEffect, Plan,
    ProjectRecord, ProviderAdapter, ProviderError, ProviderErrorKind, ProviderResult,
    ProviderSession, Records, RequestAnswer, RollbackTarget, SteerInput, TerminalStatus,
    ThreadDisposition, TitleKind, TurnInput, TurnTerminal, Update,
};
use vanish_core::sessions::Sessions;
use vanish_core::store::{Store, reads};
use vanish_core::streams::Live;
use vanish_core::testing::{FixedSettings, Fixture, decode, folder, on_all_cores};
use vanish_db::Database;
use vanish_git::checkpoint::{CHECKPOINT_REFS_PREFIX, Checkpoints};
use vanish_git::{Git, GitOptions};

type Outcome = Failed<()>;
type Failed<T> = Result<T, Box<dyn std::error::Error + Send + Sync>>;

struct Now;

impl Clock for Now {
    fn now(&self) -> DateTimeUtc {
        let millis = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_millis() as i64);
        DateTimeUtc::from_epoch_millis(millis).unwrap_or_else(|_| DateTimeUtc::default())
    }
}

/// What the doubles were asked to do, in a file that survives the process; `crash` names the
/// call at which the process ends.
struct Trace {
    file: PathBuf,
    crash: Option<String>,
    remove_on_rollback: Mutex<Option<PathBuf>>,
}

impl Trace {
    fn at(&self, point: &str) {
        let written = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.file)
            .and_then(|mut file| writeln!(file, "{point}"));
        assert!(written.is_ok(), "the trace cannot be written");
        if self.crash.as_deref() == Some(point) {
            std::process::abort();
        }
    }

    fn lines(&self) -> Vec<String> {
        std::fs::read_to_string(&self.file)
            .unwrap_or_default()
            .lines()
            .map(str::to_owned)
            .collect()
    }

    fn count(&self, point: &str) -> usize {
        self.lines().iter().filter(|line| *line == point).count()
    }
}

struct Double {
    trace: Arc<Trace>,
    store: Store,
    before_rollback_lease: Mutex<Option<BoxFuture<'static, ()>>>,
    title: Mutex<Result<String, String>>,
    takes_checkpoints: AtomicBool,
    repositories: Mutex<Vec<RepositoryFolder>>,
}

impl Double {
    fn called<'a, T: Send + 'a>(&'a self, call: &'static str, value: T) -> BoxFuture<'a, T> {
        Box::pin(async move {
            self.trace.at(&format!("{call}:before"));
            self.trace.at(&format!("{call}:after"));
            value
        })
    }
}

impl Host for Double {
    fn generate_title<'a>(
        &'a self,
        request: &'a TitleRequest,
    ) -> BoxFuture<'a, Result<String, String>> {
        let answer = self
            .title
            .lock()
            .map_or_else(|_| Err("poisoned".to_owned()), |held| held.clone());
        assert!(!request.cwd.is_empty());
        self.called("title", answer)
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

    fn takes_checkpoints(&self) -> bool {
        self.takes_checkpoints.load(Ordering::Relaxed)
    }

    fn lease_rollback<'a>(&'a self, _: &'a str, _: bool) -> BoxFuture<'a, Hold> {
        let before = self
            .before_rollback_lease
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        Box::pin(async move {
            if let Some(before) = before {
                before.await;
            }
            Box::new(()) as Hold
        })
    }

    fn prepare_workspace<'a>(
        &'a self,
        _: &'a vanish_contracts::OrchestrationV2AppThread,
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

    fn repository_folders<'a>(
        &'a self,
        _: &'a vanish_contracts::OrchestrationV2AppThread,
    ) -> BoxFuture<'a, Option<Vec<RepositoryFolder>>> {
        let repositories = self
            .repositories
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        Box::pin(std::future::ready(Some(repositories.clone())))
    }

    fn workspace_changed<'a>(&'a self, _: Vec<String>) -> BoxFuture<'a, ()> {
        Box::pin(async {})
    }

    fn cleanup_scheduled_tasks<'a>(&'a self, _: &'a ThreadId) -> BoxFuture<'a, Result<(), Error>> {
        self.called("scheduled-tasks", Ok(()))
    }

    fn cleanup_terminals<'a>(&'a self, _: &'a ThreadId) -> BoxFuture<'a, Result<(), Error>> {
        self.called("terminals", Ok(()))
    }

    fn cleanup_previews<'a>(&'a self, _: &'a ThreadId) -> BoxFuture<'a, Result<(), Error>> {
        self.called("previews", Ok(()))
    }

    fn cleanup_attachments<'a>(&'a self, ids: &'a [String]) -> BoxFuture<'a, Result<(), Error>> {
        assert!(!ids.is_empty());
        self.called("attachments", Ok(()))
    }
}

/// The dispatcher as far as these effects need it: commands are traced, and a finished title
/// request is closed as the real decision closes it.
impl CommandSink for Double {
    fn dispatch(&self, command: Command) -> BoxFuture<'_, Result<DispatchResult, Error>> {
        Box::pin(async move {
            let value = serde_json::to_value(&command).unwrap_or_default();
            if value["type"] == "checkpoint.rollback.fail" {
                self.trace
                    .at(&format!("rewind failed: {}", value["message"]));
            }
            self.trace.at(&format!(
                "command:{}",
                value["type"].as_str().unwrap_or_default()
            ));
            if value["type"] == "thread.title.regeneration.complete" {
                let id: ThreadId = decode(&value["threadId"], "thread id")
                    .map_err(|_| Error::DomainEventStream)?;
                let result = value["outcome"]["status"].as_str().unwrap_or("none");
                self.trace.at(&format!("title-result:{result}"));
                self.store
                    .transact(move |tx| {
                        let thread = reads::thread(tx.conn(), &id)?;
                        let threads = thread
                            .into_iter()
                            .map(|mut thread| {
                                thread.title_regeneration = None;
                                thread
                            })
                            .collect();
                        tx.load(&Records {
                            threads,
                            ..Records::default()
                        })
                    })
                    .await?;
            }
            Ok(DispatchResult {
                sequence: 0,
                stored_events: Vec::new(),
                replayed: false,
            })
        })
    }
}

struct Agent {
    trace: Arc<Trace>,
    instance_id: ProviderInstanceId,
    driver: ProviderDriverKind,
    thread: OrchestrationV2ProviderThread,
    session: OrchestrationV2ProviderSession,
    running: Value,
}

struct Conversation {
    trace: Arc<Trace>,
    thread: OrchestrationV2ProviderThread,
    running: Value,
    cwd: Option<String>,
    updates: mpsc::Sender<ProviderResult<Update>>,
}

impl ProviderAdapter for Agent {
    fn instance_id(&self) -> &ProviderInstanceId {
        &self.instance_id
    }

    fn driver(&self) -> &ProviderDriverKind {
        &self.driver
    }

    fn capabilities(&self) -> OrchestrationV2ProviderCapabilities {
        self.session.capabilities.clone()
    }

    fn open(&self, request: OpenSession) -> BoxFuture<'_, ProviderResult<Opened>> {
        Box::pin(async move {
            self.trace.at("open:before");
            let (updates, receiver) = mpsc::channel(16);
            let mut thread = request
                .provider_thread
                .map_or_else(|| self.thread.clone(), |thread| *thread);
            thread.app_thread_id = Some(request.thread_id.clone());
            thread.provider_session_id = Some(request.provider_session_id.clone());
            if thread.native_thread_ref.is_none() {
                thread.native_thread_ref = self.thread.native_thread_ref.clone();
            }
            let mut record = self.session.clone();
            record.id = request.provider_session_id;
            let conversation = Conversation {
                trace: Arc::clone(&self.trace),
                thread: thread.clone(),
                running: self.running.clone(),
                cwd: request.runtime_policy.cwd.clone(),
                updates,
            };
            self.trace.at("open:after");
            Ok(Opened {
                session: Arc::new(conversation),
                provider_thread: Box::new(thread),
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

impl ProviderSession for Conversation {
    fn start_turn(&self, turn: TurnInput) -> BoxFuture<'_, ProviderResult<()>> {
        Box::pin(async move {
            self.trace.at("start_turn:before");
            // The agent edits a file, as a turn does.
            if let Some(cwd) = &self.cwd {
                let _ = std::fs::write(Path::new(cwd).join("made-by-the-turn.txt"), "new\n");
            }
            let mut running = self.running.clone();
            let turn_id = format!("provider-turn:scripted:{}", turn.run_ordinal);
            let record = &mut running["providerTurn"];
            record["id"] = json!(turn_id);
            record["providerThreadId"] = json!(turn.provider_thread.id);
            record["nodeId"] = json!(turn.root_node_id);
            record["runAttemptId"] = json!(turn.attempt_id);
            record["ordinal"] = json!(turn.provider_turn_ordinal);
            running["threadId"] = json!(turn.app_thread.id);
            let protocol = |error: serde_json::Error| {
                ProviderError::new(ProviderErrorKind::Protocol, error.to_string())
            };
            let running: Update = serde_json::from_value(running).map_err(protocol)?;
            let terminal = TurnTerminal {
                driver: turn.provider_thread.driver.clone(),
                provider_thread_id: turn.provider_thread.id.clone(),
                provider_turn_id: decode(&json!(turn_id), "turn id").map_err(|error| {
                    ProviderError::new(ProviderErrorKind::Protocol, error.to_string())
                })?,
                run_ordinal: turn.run_ordinal,
                status: TerminalStatus::Completed,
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
            };
            let updates = self.updates.clone();
            tokio::spawn(async move {
                if updates.send(Ok(running)).await.is_ok() {
                    let _ = updates
                        .send(Ok(Update::TurnTerminal(Box::new(terminal))))
                        .await;
                }
            });
            self.trace.at("start_turn:after");
            Ok(())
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
        _: Vec<OrchestrationV2ProviderTurn>,
    ) -> BoxFuture<'_, ProviderResult<OrchestrationV2ProviderThread>> {
        Box::pin(async move {
            self.trace.at("rollback:before");
            if let Some(path) = self
                .trace
                .remove_on_rollback
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .take()
            {
                assert!(std::fs::remove_file(path).is_ok());
            }
            self.trace.at("rollback:after");
            Ok(self.thread.clone())
        })
    }

    fn close(&self) -> BoxFuture<'_, ProviderResult<()>> {
        Box::pin(async { Ok(()) })
    }

    fn idle_timeout(&self) -> Option<Duration> {
        Some(Duration::from_secs(600))
    }
}

/// A provider list with nothing in it: no turn here is delegated.
#[derive(Default)]
struct NoAccounts(tokio::sync::watch::Sender<()>);

impl Accounts for NoAccounts {
    fn list(&self) -> Vec<AccountFacts> {
        Vec::new()
    }

    fn changes(&self) -> tokio::sync::watch::Receiver<()> {
        self.0.subscribe()
    }
}

/// The server as far as effects reach it, over the database of `dir`.
struct Server {
    effects: Effects,
    store: Store,
    trace: Arc<Trace>,
    double: Arc<Double>,
    thread_id: ThreadId,
}

struct Recorded {
    case: Value,
    fixture: Fixture,
}

/// The first recorded message of a new thread that starts a turn.
fn first_message() -> Failed<Recorded> {
    let fixture = Fixture::load("decisions")?;
    let case = fixture
        .cases
        .iter()
        .find(|case| {
            case["command"]["type"] == "message.dispatch"
                && case["out"]["effects"][0]["request"]["type"] == "provider-turn.start"
                && fixture
                    .state(&case["state"])
                    .is_ok_and(|state| state.runs.is_empty() && state.provider_sessions.is_empty())
        })
        .cloned()
        .ok_or("no recorded first message")?;
    Ok(Recorded { case, fixture })
}

/// Templates of the provider's records, from a recorded ingestion.
fn provider_records() -> Failed<(
    Value,
    OrchestrationV2ProviderThread,
    OrchestrationV2ProviderSession,
)> {
    let fixture = Fixture::load("ingest")?;
    for case in &fixture.cases {
        let event = &case["input"]["event"];
        if event["type"] != "provider_turn.updated" || event["providerTurn"]["status"] != "running"
        {
            continue;
        }
        let state = fixture.state(&case["state"])?;
        if let (Some(thread), Some(session)) = (
            state.provider_threads.first(),
            state.provider_sessions.first(),
        ) {
            return Ok((event.clone(), thread.clone(), session.clone()));
        }
    }
    Err("no recorded provider turn".into())
}

// Git for Windows can require an LFS process filter even in a brand new repository.
// The setup commands and checkpoint worker must see the same local filters.
const EMPTY_CONFIG: &str = if cfg!(windows) { "NUL" } else { "/dev/null" };
const GIT_CONFIG: [(&str, &str); 2] = [
    ("GIT_CONFIG_SYSTEM", EMPTY_CONFIG),
    ("GIT_CONFIG_GLOBAL", EMPTY_CONFIG),
];

fn git(cwd: &Path, args: &[&str]) -> Failed<String> {
    let output = std::process::Command::new("git")
        .envs(GIT_CONFIG)
        .args([
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.invalid",
        ])
        .args(["-c", "core.autocrlf=false"])
        .args(args)
        .current_dir(cwd)
        .output()?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).into_owned().into());
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// A repository with one commit and a database with one thread whose turn is to start.
async fn prepare(dir: &Path) -> Outcome {
    let repository = dir.join("repository");
    std::fs::create_dir_all(&repository)?;
    git(&repository, &["init", "-q"])?;
    std::fs::write(repository.join("kept.txt"), "kept\n")?;
    git(&repository, &["add", "-A"])?;
    git(&repository, &["commit", "-qm", "first"])?;

    let recorded = first_message()?;
    let case = &recorded.case;
    let mut state = recorded.fixture.state(&case["state"])?;
    for id in case["asked"].as_array().into_iter().flatten() {
        let (_, asked) = recorded.fixture.row(id)?;
        if asked["ask"] == "projects.get" && !asked["result"].is_null() {
            let project: ProjectRecord = decode(&asked["result"], "project")?;
            if state
                .projects
                .iter()
                .all(|known| known.project_id != project.project_id)
            {
                state.projects.push(project);
            }
        }
    }
    let root = repository.to_string_lossy().into_owned();
    // A worktree of its own: a rewind restores files nowhere else.
    for thread in &mut state.threads {
        thread.worktree_path = Some(root.clone());
    }
    let thread = state.threads.first().ok_or("thread")?.clone();
    if state
        .projects
        .iter()
        .all(|project| project.project_id != thread.project_id)
    {
        state.projects.push(decode(
            &json!({
                "projectId": thread.project_id, "title": "Project", "hasCustomTitle": false,
                "workspaceRoot": root, "defaultModelSelection": null, "defaultThreadEnvMode": null,
                "autoPull": false, "faviconPath": null, "projectIcon": null, "scripts": [],
                "trackedFolders": [], "pinnedAt": null, "archivedAt": null,
                "createdAt": "1970-01-01T00:00:00.000Z", "updatedAt": "1970-01-01T00:00:00.000Z",
                "deletedAt": null,
            }),
            "project",
        )?);
    }
    for project in &mut state.projects {
        project.workspace_root = root.clone();
    }
    let mut recorded_events = case["out"]["events"].clone();
    for event in recorded_events.as_array_mut().into_iter().flatten() {
        if event["type"] == "checkpoint-scope.created" {
            event["payload"]["cwd"] = json!(root);
        }
        if event["type"] == "thread.metadata-updated" {
            event["payload"]["worktreePath"] = json!(root);
        }
    }
    let events: Vec<DomainEvent> = decode(&recorded_events, "events")?;
    let effects: Vec<PendingEffect> = decode(&case["out"]["effects"], "effects")?;
    let commit = Commit {
        command_id: effects.first().ok_or("effect")?.command_id.clone(),
        thread_id: thread.id.clone(),
        command_type: "message.dispatch".to_owned(),
        accepted_at: Now.now(),
        plan: Plan {
            events,
            effects,
            ..Plan::default()
        },
    };
    let store = Store::open(Database::open(dir.join("core.sqlite"))?).await?;
    store
        .transact(move |tx| {
            tx.load(&state)?;
            tx.commit(commit)?;
            Ok(())
        })
        .await?;
    let (running, provider_thread, session) = provider_records()?;
    let instance = case["out"]["events"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|event| event["type"] == "run.created")
        .ok_or("run")?["payload"]["providerInstanceId"]
        .clone();
    let settings = recorded.fixture.settings(case)?;
    std::fs::write(
        dir.join("server.json"),
        serde_json::to_vec(&json!({
            "threadId": thread.id,
            "instanceId": instance,
            "running": running,
            "providerThread": provider_thread,
            "session": session,
            "settings": *settings,
        }))?,
    )?;
    Ok(())
}

/// Starts the server over an already prepared folder.
async fn serve(dir: &Path, crash: Option<String>) -> Failed<Server> {
    let store = Store::open(Database::open(dir.join("core.sqlite"))?).await?;
    let trace = Arc::new(Trace {
        file: dir.join("trace"),
        crash,
        remove_on_rollback: Mutex::default(),
    });
    let prepared: Value = serde_json::from_slice(&std::fs::read(dir.join("server.json"))?)?;
    let settings = Arc::new(FixedSettings(Arc::new(decode(
        &prepared["settings"],
        "settings",
    )?)));
    let clock: Arc<dyn Clock> = Arc::new(Now);
    let env = Env {
        store: store.clone(),
        ids: Arc::new(vanish_core::ids::RandomIds::new(Arc::clone(&clock))),
        clock,
        settings: settings.clone(),
    };
    let instance: ProviderInstanceId = decode(&prepared["instanceId"], "instance")?;
    let mut thread: OrchestrationV2ProviderThread =
        decode(&prepared["providerThread"], "provider thread")?;
    thread.provider_instance_id = instance.clone();
    let mut session: OrchestrationV2ProviderSession = decode(&prepared["session"], "session")?;
    session.provider_instance_id = instance.clone();
    session.cwd = dir.join("repository").to_string_lossy().into_owned();
    let agent = Agent {
        trace: Arc::clone(&trace),
        instance_id: instance,
        driver: session.driver.clone(),
        thread,
        session,
        running: prepared["running"].clone(),
    };
    let sessions = Sessions::new(
        env.clone(),
        Arc::new(Live::default()),
        vec![Arc::new(agent)],
    );
    let double = Arc::new(Double {
        trace: Arc::clone(&trace),
        store: store.clone(),
        before_rollback_lease: Mutex::default(),
        title: Mutex::new(Ok("A new title".to_owned())),
        takes_checkpoints: AtomicBool::new(true),
        repositories: Mutex::default(),
    });
    let git = Git::new(GitOptions {
        ceiling_directory: Some(dir.to_path_buf()),
        env: GIT_CONFIG
            .into_iter()
            .map(|(key, value)| (key.into(), Some(value.into())))
            .collect(),
    });
    let effects = Effects::new(
        env,
        sessions,
        double.clone(),
        double.clone(),
        Arc::new(LiveRuntimePolicy::new()),
        Checkpoints::new(git.clone()),
        git,
        Launches::new(Arc::new(NoAccounts::default()), Arc::new(Now)),
    );
    let thread_id = decode(&prepared["threadId"], "thread id")?;
    Ok(Server {
        effects,
        store,
        trace,
        double,
        thread_id,
    })
}

/// Looks this often without seeing anything move before it gives up. Counted in looks and not in
/// seconds: each one reads the database, so on a busy computer they take longer too.
const STILL: u32 = 3000;

impl Server {
    /// `type status` of every effect, oldest first.
    async fn outbox(&self) -> Failed<Vec<String>> {
        Ok(self
            .store
            .read(|conn| {
                let mut statement =
                    conn.prepare("SELECT type || ' ' || status FROM outbox ORDER BY rowid")?;
                let rows = statement.query_map([], |row| row.get::<_, String>(0))?;
                Ok(rows.collect::<Result<Vec<_>, _>>()?)
            })
            .await?)
    }

    /// Waits as long as effects or the doubles still move, however slowly.
    async fn until<F: Future<Output = bool>>(&self, mut condition: impl FnMut() -> F) -> Outcome {
        let (mut seen, mut still) = (None, 0);
        while !condition().await {
            let now = Some((self.outbox().await?, self.trace.lines().len()));
            still = if now == seen { still + 1 } else { 0 };
            seen = now;
            if still == STILL {
                return Err(format!("the condition did not come true: {seen:?}").into());
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        Ok(())
    }

    async fn idle(&self) -> bool {
        self.outbox().await.is_ok_and(|rows| {
            !rows
                .iter()
                .any(|row| row.ends_with(" pending") || row.ends_with(" running"))
        })
    }

    async fn run_status(&self) -> Failed<Value> {
        let id = self.thread_id.clone();
        let runs = self.store.read(move |conn| reads::runs(conn, &id)).await?;
        Ok(serde_json::to_value(runs.first().map(|run| &run.status))?)
    }

    /// `ordinal status` of the thread's checkpoints.
    async fn checkpoints(&self) -> Failed<Vec<Value>> {
        let id = self.thread_id.clone();
        let checkpoints = self
            .store
            .read(move |conn| reads::checkpoints(conn, &id))
            .await?;
        checkpoints
            .iter()
            .map(|checkpoint| Ok(serde_json::to_value(checkpoint)?))
            .collect()
    }

    async fn claim(&self) -> Failed<Option<vanish_core::model::Effect>> {
        let now = Now.now();
        Ok(self
            .store
            .transact(move |tx| tx.claim_next(&ClaimOptions::default(), now))
            .await?)
    }

    /// Claims the oldest effect, runs it and marks it, as a lane does.
    async fn step(&self) -> Outcome {
        let effect = self.claim().await?.ok_or("nothing to claim")?;
        self.effects
            .execute(&effect, true)
            .await
            .map_err(|failure| format!("{failure:?}"))?;
        let now = Now.now();
        self.store
            .transact(move |tx| tx.succeed(&effect.id, now))
            .await?;
        Ok(())
    }

    // Subscribe before starting. An empty outbox just before completion says nothing
    // about the checkpoint enqueued in the transaction that finishes the turn.
    fn turn_completed(&self) -> impl Future<Output = Outcome> {
        let mut commits = self.store.subscribe();
        async move {
            loop {
                let publication =
                    tokio::time::timeout(Duration::from_secs(30), commits.recv()).await??;
                if publication.events.iter().any(|stored| {
                    matches!(
                        &stored.event,
                        DomainEvent::RunUpdated(event)
                            if event.payload.status == vanish_contracts::OrchestrationV2RunStatus::Completed
                    )
                }) {
                    return Ok(());
                }
            }
        }
    }

    async fn first_turn(&self) -> Failed<tokio::task::JoinHandle<()>> {
        let completed = self.turn_completed();
        let effects = self.effects.clone();
        let workers = tokio::spawn(async move { effects.run().await });
        completed.await?;
        self.store.thread_effects_settled(&self.thread_id).await?;
        Ok(workers)
    }

    /// Runs the lanes until nothing waits.
    async fn settle(&self) -> Outcome {
        let effects = self.effects.clone();
        let workers = tokio::spawn(async move { effects.run().await });
        let settled = self.until(async || self.idle().await).await;
        workers.abort();
        settled
    }

    /// Marks the prepared turn start done without running it.
    async fn skip(&self) -> Outcome {
        let turn = self.claim().await?.ok_or("no turn start")?;
        let now = Now.now();
        self.store
            .transact(move |tx| tx.succeed(&turn.id, now))
            .await?;
        Ok(())
    }

    async fn enqueue(&self, id: &str, request: EffectRequest) -> Outcome {
        let effect = PendingEffect {
            id: id.to_owned(),
            command_id: decode(&json!(format!("command:{id}")), "command id")?,
            thread_id: self.thread_id.clone(),
            request,
            available_at: None,
        };
        let now = Now.now();
        self.store
            .transact(move |tx| tx.enqueue(&[effect], now))
            .await?;
        Ok(())
    }
}

#[tokio::test]
async fn a_first_message_runs_to_a_checkpoint_and_then_nothing_wakes() -> Outcome {
    let dir = folder()?;
    prepare(&dir).await?;
    let server = serve(&dir, None).await?;
    let workers = server
        .first_turn()
        .await
        .map_err(|error| format!("{error}: {:?}", server.trace.lines()))?;
    assert_eq!(server.trace.count("start_turn:after"), 1);
    let checkpoints = server.checkpoints().await?;
    assert!(
        checkpoints
            .iter()
            .any(|checkpoint| checkpoint["status"] == "ready"
                && checkpoint["files"][0]["path"] == "made-by-the-turn.txt"),
        "{checkpoints:?}"
    );

    // What the turn left behind: the last snapshot batch and the release of its run.
    tokio::time::sleep(Duration::from_millis(500)).await;
    let passes = server.effects.passes();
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
    assert_eq!(
        server.effects.passes(),
        passes,
        "a lane looked for work while idle"
    );
    assert!(parks <= 6, "the runtime was woken {parks} times");
    workers.abort();
    Ok(())
}

/// The thread and its deletion are stored, its content was not cleared, and its row cannot be read.
#[tokio::test]
async fn a_deleted_chat_that_cannot_be_cleared_holds_up_no_message() -> Outcome {
    let dir = folder()?;
    prepare(&dir).await?;
    let server = serve(&dir, None).await?;
    server
        .store
        .transact(|tx| {
            tx.conn().execute(
                "INSERT INTO threads (id, project_id, root_id, deleted_at, updated_at, body)
                 VALUES ('', 'project', '', 1, 1, '{\"title\": \"A chat without a name\"}')",
                [],
            )?;
            Ok(())
        })
        .await?;
    let left_over = server.store.read(reads::unpurged_thread_ids).await;
    assert!(left_over.is_err(), "{left_over:?}");
    let effects = server.effects.clone();
    let workers = tokio::spawn(async move { effects.run().await });
    server
        .until(async || {
            server
                .run_status()
                .await
                .is_ok_and(|run| run == "completed")
        })
        .await?;
    assert!(!workers.is_finished());
    workers.abort();
    Ok(())
}

/// A clock that panics as often as it is told to.
struct Broken(Arc<AtomicUsize>);

impl Clock for Broken {
    fn now(&self) -> DateTimeUtc {
        let left = |left: usize| left.checked_sub(1);
        let broken = self.0.try_update(Ordering::SeqCst, Ordering::SeqCst, left);
        assert!(broken.is_err(), "the clock is broken");
        Now.now()
    }
}

/// Its first effect never ends, so that the lane dies while it runs.
struct Slow {
    started: Mutex<Vec<String>>,
    first: Arc<Notify>,
}

impl Execute for Slow {
    fn execute<'a>(
        &'a self,
        effect: &'a Effect,
        _: bool,
        _: Option<LaunchSlot>,
    ) -> BoxFuture<'a, Result<(), Failure>> {
        Box::pin(async move {
            let is_first = {
                let mut started = self.started.lock().unwrap_or_else(PoisonError::into_inner);
                started.push(effect.id.clone());
                started.len() == 1
            };
            if is_first {
                self.first.notify_one();
                std::future::pending::<()>().await;
            }
            Ok(())
        })
    }

    fn fail_starting_run<'a>(&'a self, _: &'a Effect) -> BoxFuture<'a, Result<(), Failure>> {
        Box::pin(async { Ok(()) })
    }
}

#[tokio::test]
async fn a_lane_that_panics_goes_on_with_what_it_ran_and_what_waits() -> Outcome {
    let dir = folder()?;
    prepare(&dir).await?;
    let server = serve(&dir, None).await?;
    server.skip().await?;
    let slow = Arc::new(Slow {
        started: Mutex::default(),
        first: Arc::default(),
    });
    let panics = Arc::new(AtomicUsize::new(0));
    let worker = Worker {
        store: server.store.clone(),
        clock: Arc::new(Broken(Arc::clone(&panics))),
        execute: Arc::clone(&slow) as _,
        passes: Arc::default(),
    };
    // The other lanes stand still, or one that still looks around after the start could take the
    // panic, and nothing would end the first effect.
    let only_this = |lane| match lane {
        EffectLane::Housekeeping => lane_limits(lane),
        _ => LaneLimits {
            running: 0,
            hard_cap: 0,
            slot_wait: Duration::ZERO,
        },
    };
    let running = tokio::spawn(async move { worker.run(only_this).await });
    server
        .enqueue("one", EffectRequest::TerminalCleanup {})
        .await?;
    slow.first.notified().await;
    panics.store(1, Ordering::SeqCst);
    // The first holds it back: they are of one thread.
    server
        .enqueue("two", EffectRequest::PreviewCleanup {})
        .await?;
    server.until(async || server.idle().await).await?;
    assert_eq!(panics.load(Ordering::SeqCst), 0, "no lane panicked");
    let started = slow.started.lock().map_err(|_| "poisoned")?.clone();
    assert_eq!(started, ["one", "one", "two"]);
    assert!(!running.is_finished());
    running.abort();
    Ok(())
}

/// A thread that waits for a new title, and the effect that asks for it.
async fn ask_for_title(server: &Server) -> Outcome {
    let id = server.thread_id.clone();
    server
        .store
        .transact(move |tx| {
            let mut thread = reads::thread(tx.conn(), &id)?.ok_or(Error::ThreadNotFound {
                thread_id: id.clone(),
            })?;
            thread.title_regeneration = serde_json::from_value(json!({
                "requestId": "command:title",
                "startedAt": "1970-01-01T00:00:00.000Z",
            }))
            .ok();
            tx.load(&Records {
                threads: vec![thread],
                ..Records::default()
            })
        })
        .await?;
    server
        .enqueue(
            "title",
            EffectRequest::ThreadTitleGenerate {
                kind: TitleKind::Regenerate,
            },
        )
        .await
}

#[tokio::test]
async fn a_title_is_asked_once_and_reported() -> Outcome {
    for (answer, result, calls) in [
        (Ok("A new title".to_owned()), "renamed", 1),
        (Ok("New thread".to_owned()), "unchanged", 1),
        (Err("HTTP 429: quota".to_owned()), "failed", 1),
    ] {
        let dir = folder()?;
        prepare(&dir).await?;
        let server = serve(&dir, None).await?;
        // Only the title is to run.
        server.skip().await?;
        if let Ok(mut title) = server.double.title.lock() {
            *title = answer;
        }
        ask_for_title(&server).await?;
        server.step().await?;
        assert_eq!(server.trace.count("title:before"), calls);
        assert_eq!(server.trace.count(&format!("title-result:{result}")), 1);
    }
    Ok(())
}

/// The child of the crash tests: claims one effect and runs it; the process ends where
/// `VANISH_CRASH_AT` says.
#[tokio::test]
#[ignore = "run by the crash tests in a process of its own"]
async fn crash_child() -> Outcome {
    let (Ok(dir), Ok(point)) = (
        std::env::var("VANISH_CRASH_DIR"),
        std::env::var("VANISH_CRASH_AT"),
    ) else {
        return Ok(());
    };
    let server = serve(Path::new(&dir), Some(point)).await?;
    let effect = server.claim().await?.ok_or("nothing to claim")?;
    server.trace.at("claimed");
    server
        .effects
        .execute(&effect, true)
        .await
        .map_err(|failure| format!("{failure:?}"))?;
    server.trace.at("executed");
    Err("the process was to end before this".into())
}

fn crash(dir: &Path, point: &str) -> Outcome {
    let child = std::process::Command::new(std::env::current_exe()?)
        .args(["crash_child", "--exact", "--ignored", "--nocapture"])
        .env("VANISH_CRASH_DIR", dir)
        .env("VANISH_CRASH_AT", point)
        .output()?;
    let trace = std::fs::read_to_string(dir.join("trace")).unwrap_or_default();
    assert!(
        !child.status.success() && trace.lines().any(|line| line == point),
        "the child did not end at {point}: {trace}\n{}",
        String::from_utf8_lossy(&child.stdout)
    );
    Ok(())
}

/// What a server does at start: reconcile the outbox, then run the lanes.
async fn restart(dir: &Path) -> Failed<Server> {
    let server = serve(dir, None).await?;
    let now = Now.now();
    server
        .store
        .transact(move |tx| tx.reconcile_after_process_loss(now))
        .await?;
    server.settle().await?;
    Ok(server)
}

#[test]
fn a_turn_start_cut_at_any_point_is_never_sent_twice() -> Outcome {
    let points = [
        "claimed",
        "open:before",
        "open:after",
        "start_turn:before",
        "start_turn:after",
        "executed",
    ];
    let ended = on_all_cores(&points, async |point| -> Outcome {
        let dir = folder()?;
        prepare(&dir).await?;
        crash(&dir, point)?;
        let server = restart(&dir).await?;
        assert!(
            server.trace.count("start_turn:before") <= 1,
            "{point}: {:?}",
            server.trace.lines()
        );
        assert_eq!(
            server.outbox().await?.first().map(String::as_str),
            Some("provider-turn.start cancelled"),
            "{point}"
        );
        // The run is still there for the start recovery to settle.
        let status = server.run_status().await?;
        assert!(
            ["starting", "running", "completed"]
                .iter()
                .any(|kept| status == *kept),
            "{point}: {status}"
        );
        Ok(())
    })?;
    ended.into_iter().collect()
}

#[test]
fn a_cleanup_cut_at_any_point_is_done_after_the_restart() -> Outcome {
    let cleanups = [
        ("terminals", EffectRequest::TerminalCleanup {}),
        ("previews", EffectRequest::PreviewCleanup {}),
        ("scheduled-tasks", EffectRequest::ScheduledTasksCleanup {}),
        (
            "attachments",
            EffectRequest::AttachmentCleanup {
                attachment_ids: vec!["attachment:unused".to_owned()],
                skip_referenced: Some(true),
            },
        ),
    ];
    let mut cuts = Vec::new();
    for (call, request) in &cleanups {
        let [before, after] = ["before", "after"].map(|side| format!("{call}:{side}"));
        for point in ["claimed", &before, &after, "executed"] {
            cuts.push((*call, request, point.to_owned(), after.clone()));
        }
    }
    let ended = on_all_cores(&cuts, async |(call, request, point, after)| -> Outcome {
        let dir = folder()?;
        prepare(&dir).await?;
        let server = serve(&dir, None).await?;
        server.skip().await?;
        server.enqueue("cleanup", (*request).clone()).await?;
        crash(&dir, point)?;
        let server = restart(&dir).await?;
        assert!(server.trace.count(after) >= 1, "{call} {point}");
        let outbox = server.outbox().await?;
        assert!(
            outbox.last().is_some_and(|row| row.ends_with(" succeeded")),
            "{call} {point}: {outbox:?}"
        );
        Ok(())
    })?;
    ended.into_iter().collect()
}

#[test]
fn a_purge_cut_short_is_finished_after_the_restart() -> Outcome {
    let ended = on_all_cores(&["claimed", "executed"], async |point| -> Outcome {
        let dir = folder()?;
        prepare(&dir).await?;
        let server = serve(&dir, None).await?;
        server.skip().await?;
        let id = server.thread_id.clone();
        let deleted_at = Now.now();
        server
            .store
            .transact(move |tx| {
                let mut thread = reads::thread(tx.conn(), &id)?.ok_or(Error::ThreadNotFound {
                    thread_id: id.clone(),
                })?;
                thread.deleted_at = Some(deleted_at);
                tx.load(&Records {
                    threads: vec![thread],
                    ..Records::default()
                })
            })
            .await?;
        server
            .enqueue("purge", EffectRequest::ThreadContentPurge {})
            .await?;
        crash(&dir, point)?;
        let server = restart(&dir).await?;
        let id = server.thread_id.clone();
        let left = server
            .store
            .read(move |conn| reads::turn_items(conn, &id))
            .await?;
        assert!(left.is_empty(), "{point}: {left:?}");
        Ok(())
    })?;
    ended.into_iter().collect()
}

/// A title is replay safe, as it was: a crash after the program answered and before the answer
/// was stored asks again, which is a second model call. Once stored, it is never asked again.
#[test]
fn a_title_cut_at_any_point_is_reported_once() -> Outcome {
    let points = [
        ("claimed", 1),
        ("title:before", 2),
        ("title:after", 2),
        ("executed", 1),
    ];
    let ended = on_all_cores(&points, async |&(point, calls)| -> Outcome {
        let dir = folder()?;
        prepare(&dir).await?;
        let server = serve(&dir, None).await?;
        server.skip().await?;
        ask_for_title(&server).await?;
        crash(&dir, point)?;
        let server = restart(&dir).await?;
        assert_eq!(server.trace.count("title:before"), calls, "{point}");
        assert_eq!(server.trace.count("title-result:renamed"), 1, "{point}");
        Ok(())
    })?;
    ended.into_iter().collect()
}

/// The state after the first turn ended, its checkpoint capture still waiting.
async fn after_the_turn(dir: &Path, checkpoints: bool) -> Failed<Server> {
    prepare(dir).await?;
    let server = serve(dir, None).await?;
    server
        .double
        .takes_checkpoints
        .store(checkpoints, Ordering::Relaxed);
    let completed = server.turn_completed();
    server.step().await?;
    completed.await?;
    assert!(
        server
            .outbox()
            .await?
            .iter()
            .any(|row| row == "checkpoint.capture pending")
    );
    Ok(server)
}

fn ready(checkpoints: &[Value]) -> usize {
    checkpoints
        .iter()
        .filter(|checkpoint| checkpoint["status"] == "ready")
        .count()
}

#[tokio::test]
#[ignore = "checkpoints are off by default"]
async fn a_capture_cut_at_any_point_leaves_one_checkpoint() -> Outcome {
    for point in ["claimed", "executed"] {
        let dir = folder()?;
        after_the_turn(&dir, true).await?;
        crash(&dir, point)?;
        let server = restart(&dir).await?;
        let checkpoints = server.checkpoints().await?;
        // The one from before the turn and the one after it.
        assert_eq!(ready(&checkpoints), 2, "{point}: {checkpoints:?}");
    }
    Ok(())
}

#[tokio::test]
async fn with_checkpoints_off_a_turn_saves_no_files_and_the_chat_still_goes_back() -> Outcome {
    let dir = folder()?;
    prepare(&dir).await?;
    let server = serve(&dir, None).await?;
    server
        .double
        .takes_checkpoints
        .store(false, Ordering::Relaxed);
    let repository = dir.join("repository");
    let nested = repository.join("nested").to_string_lossy().into_owned();
    std::fs::create_dir(&nested)?;
    git(Path::new(&nested), &["init", "-q"])?;
    server
        .double
        .repositories
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .push(RepositoryFolder {
            path: nested.clone(),
            name: "nested".to_owned(),
            repository_path: None,
        });
    server.first_turn().await?.abort();
    let checkpoints = server.checkpoints().await?;
    // One of the folder before the turn, one after it, and one of the repository in it: a snapshot
    // of a later turn must not pass for how that was before this one.
    assert_eq!(checkpoints.len(), 3, "{checkpoints:?}");
    assert!(
        checkpoints
            .iter()
            .all(|checkpoint| checkpoint["status"] == "missing"),
        "{checkpoints:?}"
    );
    for folder in [&repository, Path::new(&nested)] {
        let refs = git(folder, &["for-each-ref", CHECKPOINT_REFS_PREFIX])?;
        assert_eq!(refs, "");
    }

    let start = checkpoints
        .iter()
        .find(|checkpoint| checkpoint["ordinalWithinScope"] == 0)
        .ok_or("nothing to go back to")?;
    let id = server.thread_id.clone();
    let threads = server
        .store
        .read(move |conn| reads::provider_threads(conn, &id))
        .await?;
    server
        .enqueue(
            "rewind",
            EffectRequest::ProviderThreadRollback {
                provider_thread_id: threads.first().ok_or("provider thread")?.id.clone(),
                checkpoint_id: decode(&start["id"], "checkpoint")?,
                scope_id: decode(&start["scopeId"], "scope")?,
                restore_files: Some(false),
            },
        )
        .await?;
    server.settle().await?;
    assert_eq!(server.run_status().await?, "rolled_back");
    assert!(repository.join("made-by-the-turn.txt").exists());
    Ok(())
}

#[test]
fn a_rewind_cut_at_any_point_is_finished_after_the_restart() -> Outcome {
    rewind_cut_at_any_point(false)
}

#[tokio::test]
async fn unavailable_lfs_objects_stop_the_rewind_before_the_provider() -> Outcome {
    rewind_without_object(false, false).await?;
    rewind_without_object(true, false).await
}

#[tokio::test]
async fn a_late_lfs_failure_preserves_staging_and_records_the_provider_rewind() -> Outcome {
    rewind_without_object(true, true).await
}

async fn rewind_without_object(submodule: bool, late: bool) -> Outcome {
    let dir = folder()?;
    prepare(&dir).await?;
    let repo = dir.join("repository");
    git(&repo, &["config", "core.autocrlf", "false"])?;
    let files = if submodule {
        let seed = dir.join("module");
        std::fs::create_dir(&seed)?;
        git(&seed, &["init", "-q"])?;
        std::fs::write(seed.join("kept.txt"), "kept\n")?;
        git(&seed, &["add", "-A"])?;
        git(&seed, &["commit", "-qm", "module"])?;
        git(
            &repo,
            &[
                "-c",
                "protocol.file.allow=always",
                "submodule",
                "add",
                "-q",
                "../module",
                "vendor",
            ],
        )?;
        let vendor = repo.join("vendor");
        git(&vendor, &["config", "core.autocrlf", "false"])?;
        vendor
    } else {
        repo.clone()
    };
    // Local stand-ins retain pointer text and record every attempted checkout.
    for (key, value) in [
        ("filter.lfs.required", "true"),
        ("filter.lfs.clean", "cat"),
        (
            "filter.lfs.smudge",
            r#"echo ran > "$(git rev-parse --git-path smudged)" && cat"#,
        ),
    ] {
        git(&files, &["config", key, value])?;
    }
    let pointer = |oid: &str| {
        format!("version https://git-lfs.github.com/spec/v1\noid sha256:{oid}\nsize 3\n")
    };
    let old = "a".repeat(64);
    let new = "b".repeat(64);
    std::fs::write(files.join(".gitattributes"), "*.bin filter=lfs -text\n")?;
    std::fs::write(files.join("model.bin"), pointer(&old))?;
    git(&files, &["add", "-A"])?;
    git(&files, &["commit", "-qm", "large file"])?;
    if submodule {
        git(&repo, &["add", "-A"])?;
        git(&repo, &["commit", "-qm", "submodule"])?;
    }
    let server = serve(&dir, None).await?;
    let completed = server.turn_completed();
    server.step().await?;
    completed.await?;
    server.step().await?;
    let checkpoints = server.checkpoints().await?;
    let before = checkpoints
        .iter()
        .find(|c| c["ordinalWithinScope"] == 0)
        .ok_or("no baseline")?;
    assert_eq!(before["status"], "ready");
    let common = git(
        &files,
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
    )?;
    let objects = Path::new(common.trim()).join("lfs/objects");
    std::fs::create_dir_all(objects.join("bb/bb"))?;
    std::fs::write(objects.join("bb/bb").join(&new), "new")?;
    std::fs::write(files.join("model.bin"), pointer(&new))?;
    if late {
        let old_path = objects.join("aa/aa").join(&old);
        std::fs::create_dir_all(objects.join("aa/aa"))?;
        std::fs::write(&old_path, "old")?;
        git(&repo, &["config", "submodule.recurse", "true"])?;
        *server
            .trace
            .remove_on_rollback
            .lock()
            .map_err(|_| "poisoned")? = Some(old_path);
    }
    let mut indexes = Vec::new();
    for cwd in std::iter::once(&repo).chain(submodule.then_some(&files)) {
        std::fs::write(cwd.join("kept.txt"), "staged\n")?;
        git(cwd, &["add", "kept.txt"])?;
        std::fs::write(cwd.join("kept.txt"), "unstaged\n")?;
        let index = git(
            cwd,
            &["rev-parse", "--path-format=absolute", "--git-path", "index"],
        )?;
        indexes.push((cwd, index.clone(), std::fs::read(index.trim())?));
    }
    let id = server.thread_id.clone();
    let threads = server
        .store
        .read(move |conn| reads::provider_threads(conn, &id))
        .await?;
    server
        .enqueue(
            "rewind",
            EffectRequest::ProviderThreadRollback {
                provider_thread_id: threads.first().ok_or("provider thread")?.id.clone(),
                checkpoint_id: decode(&before["id"], "checkpoint")?,
                scope_id: decode(&before["scopeId"], "scope")?,
                restore_files: Some(true),
            },
        )
        .await?;
    let effect = server.claim().await?.ok_or("missing rewind")?;
    let result = server.effects.execute(&effect, false).await;
    assert_eq!(
        server.trace.count("rollback:before"),
        usize::from(late),
        "{result:?}"
    );
    if late {
        assert!(result.is_ok(), "{result:?}");
        assert_eq!(server.run_status().await?, "rolled_back");
        let id = server.thread_id.clone();
        let thread = server
            .store
            .read(move |conn| reads::thread(conn, &id))
            .await?
            .ok_or("thread")?;
        let left = thread
            .rollback_unrestored
            .flatten()
            .ok_or("missing partial rewind")?;
        assert_eq!(left.request_id, effect.command_id);
        assert_eq!(left.repositories.len(), 1);
        // The outcome was committed but the worker's success receipt was lost.
        assert!(server.effects.execute(&effect, false).await.is_ok());
        assert_eq!(server.trace.count("rollback:before"), 1);
        assert_eq!(server.trace.count("command:checkpoint.rollback.fail"), 0);
    } else {
        assert!(result.is_err());
        assert_eq!(server.run_status().await?, "completed");
        assert_eq!(server.checkpoints().await?, checkpoints);
        assert!(
            server
                .trace
                .lines()
                .iter()
                .any(|line| line.contains("Git LFS"))
        );
    }
    for (cwd, path, original) in indexes {
        assert_eq!(std::fs::read(path.trim())?, original, "{}", cwd.display());
        assert_eq!(std::fs::read_to_string(cwd.join("kept.txt"))?, "unstaged\n");
        assert_eq!(git(cwd, &["show", ":kept.txt"])?, "staged\n");
    }
    assert_eq!(
        std::fs::read_to_string(files.join("model.bin"))?,
        pointer(&new)
    );
    assert!(repo.join("made-by-the-turn.txt").exists());
    let smudged = Path::new(common.trim()).join("smudged");
    assert!(!smudged.exists());
    // Prove the stand-in would have detected a checkout.
    git(&files, &["cat-file", "--filters", "HEAD:model.bin"])?;
    assert!(smudged.exists());
    Ok(())
}

#[test]
#[ignore = "checkpoints are off by default"]
fn a_rewind_with_its_files_cut_at_any_point_is_finished_after_the_restart() -> Outcome {
    rewind_cut_at_any_point(true)
}

async fn enqueue_rewind(server: &Server, files: bool) -> Outcome {
    let before = server
        .checkpoints()
        .await?
        .into_iter()
        .find(|checkpoint| checkpoint["ordinalWithinScope"] == 0)
        .ok_or("no checkpoint from before the turn")?;
    let id = server.thread_id.clone();
    let threads = server
        .store
        .read(move |conn| reads::provider_threads(conn, &id))
        .await?;
    let provider_thread = threads.first().ok_or("provider thread")?.id.clone();
    server
        .enqueue(
            "rewind",
            EffectRequest::ProviderThreadRollback {
                provider_thread_id: provider_thread,
                checkpoint_id: decode(&before["id"], "checkpoint")?,
                scope_id: decode(&before["scopeId"], "scope")?,
                restore_files: Some(files),
            },
        )
        .await
}

#[tokio::test]
async fn a_move_confirmed_before_the_rewind_lease_protects_the_source() -> Outcome {
    let dir = folder()?;
    let server = after_the_turn(&dir, true).await?;
    server.step().await?;
    enqueue_rewind(&server, true).await?;
    let effect = server.claim().await?.ok_or("no rewind")?;
    let store = server.store.clone();
    let id = server.thread_id.clone();
    let handoff = decode(
        &json!({
            "state": "departed", "handoffId": "move-one", "label": "Laptop",
            "environmentId": "laptop", "threadId": "destination",
        }),
        "departure",
    )?;
    *server
        .double
        .before_rollback_lease
        .lock()
        .unwrap_or_else(PoisonError::into_inner) = Some(Box::pin(async move {
        let result = store
            .transact(move |tx| {
                let mut thread = reads::thread(tx.conn(), &id)?
                    .ok_or(Error::ThreadNotFound { thread_id: id })?;
                thread.handoff = Some(handoff);
                tx.load(&Records {
                    threads: vec![thread],
                    ..Records::default()
                })
            })
            .await;
        assert!(result.is_ok(), "{result:?}");
    }));
    let outcome = server.effects.execute(&effect, true).await;
    assert!(
        matches!(
            outcome,
            Err(Failure::Error(Error::ThreadMoved { departed: true, .. }))
        ),
        "{outcome:?}"
    );
    assert_eq!(server.trace.count("rollback:before"), 0);
    assert!(dir.join("repository/made-by-the-turn.txt").exists());
    Ok(())
}

fn rewind_cut_at_any_point(files: bool) -> Outcome {
    let points = ["claimed", "rollback:before", "rollback:after", "executed"];
    let ended = on_all_cores(&points, async |point| -> Outcome {
        let dir = folder()?;
        let server = after_the_turn(&dir, files).await?;
        server.step().await?;
        enqueue_rewind(&server, files).await?;
        let made = dir.join("repository/made-by-the-turn.txt");
        assert!(made.exists());
        crash(&dir, point)?;
        let server = restart(&dir).await?;
        let mut trace = server.trace.lines();
        trace.extend(
            server
                .store
                .read(|conn| {
                    let mut statement = conn
                        .prepare("SELECT type || ': ' || COALESCE(last_error, '') FROM outbox")?;
                    let rows = statement.query_map([], |row| row.get::<_, String>(0))?;
                    Ok(rows.collect::<Result<Vec<_>, _>>()?)
                })
                .await?,
        );
        assert_eq!(made.exists(), !files, "{point}: {trace:?}");
        assert!(dir.join("repository/kept.txt").exists(), "{point}");
        assert_eq!(
            server.run_status().await?,
            "rolled_back",
            "{point}: {trace:?}"
        );
        let outbox = server.outbox().await?;
        assert!(
            outbox.contains(&"provider-thread.rollback succeeded".to_owned()),
            "{point}: {outbox:?}"
        );
        // Recorded for the report: how often the provider was asked to rewind.
        println!(
            "rewind cut at {point}: {} native rollbacks",
            server.trace.count("rollback:before")
        );
        Ok(())
    })?;
    ended.into_iter().collect()
}

#[tokio::test]
async fn an_interrupt_does_not_outlive_its_process() -> Outcome {
    let dir = folder()?;
    prepare(&dir).await?;
    let server = serve(&dir, None).await?;
    server.skip().await?;
    server
        .enqueue(
            "interrupt",
            decode(
                &json!({
                    "type": "provider-turn.interrupt",
                    "providerSessionId": "provider-session:gone",
                    "providerThreadId": "provider-thread:gone",
                    "providerTurnId": "provider-turn:gone",
                }),
                "interrupt",
            )?,
        )
        .await?;
    crash(&dir, "claimed")?;
    let server = restart(&dir).await?;
    assert_eq!(
        server.outbox().await?.last().map(String::as_str),
        Some("provider-turn.interrupt cancelled")
    );
    Ok(())
}
