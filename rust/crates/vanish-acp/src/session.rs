//! One `agy acp` process and its session, driven by a task that owns both.
//!
//! Replaces `AcpSessionRuntime.ts` and the request handling of `adapter.ts`.

use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::time::Duration;

use serde_json::{Value, json};
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinSet;
use tokio::time::{Instant, sleep_until, timeout};

use crate::antigravity::{self, OwnMcpTools};
use crate::elicitation::{Answers, Form};
use crate::error::Error;
use crate::event::{
    ApprovalKind, ApprovalRequest, Decision, Event, EventKind, Failure, FailureClass,
    QuestionRequest, ToolStatus, TurnStatus,
};
use crate::files;
use crate::policy::{Disposition, RuntimePolicy};
use crate::process::{self, Launch, Process};
use crate::rpc::{self, Incoming, RpcError, Writer};
use crate::transcript::Transcript;

const EVENT_QUEUE: usize = 256;
const COMMAND_QUEUE: usize = 16;
/// Above this many undelivered events the agent's output is left unread.
const BACKLOG: usize = 256;
const MAX_PENDING_REQUESTS: usize = 64;
/// File reads served at once; further agent messages wait.
const MAX_READS: usize = 16;
const AUTH_REQUIRED: i64 = -32000;
const METHOD_NOT_FOUND: i64 = -32601;
const CANCEL_UNFINISHED: &str =
    "The ACP agent did not finish cancellation. Its process was stopped.";

/// Who the client says it is. It must be this app's own name.
#[derive(Debug, Clone)]
pub struct ClientInfo {
    pub name: String,
    pub title: String,
    pub version: String,
}

impl Default for ClientInfo {
    fn default() -> Self {
        Self {
            name: "vanish".into(),
            title: "Vanish".into(),
            version: env!("CARGO_PKG_VERSION").into(),
        }
    }
}

/// How long the client waits before giving up on the agent.
#[derive(Debug, Clone, Copy)]
pub struct Timeouts {
    /// Each request of the startup.
    pub startup: Duration,
    /// The end of a turn after a cancel; then the process is killed.
    pub cancel: Duration,
    /// Silence during a turn, not counting running tools and unanswered requests.
    pub inactivity: Duration,
}

impl Default for Timeouts {
    fn default() -> Self {
        Self {
            startup: Duration::from_secs(90),
            cancel: Duration::from_secs(15),
            inactivity: Duration::from_secs(15 * 60),
        }
    }
}

/// How to open a session.
#[derive(Debug, Clone)]
pub struct SessionOptions {
    pub launch: Launch,
    pub cwd: PathBuf,
    pub client: ClientInfo,
    /// The session to continue instead of starting one.
    pub resume: Option<String>,
    /// ACP `McpServer` objects, passed to the agent as they are.
    pub mcp_servers: Vec<Value>,
    pub own_mcp_tools: Option<OwnMcpTools>,
    pub system_prompt_append: Option<String>,
    pub policy: RuntimePolicy,
    /// Folders besides `cwd` the agent may read through the client, such as attachments.
    pub read_roots: Vec<PathBuf>,
    /// Whether the agent reads files through the client; else it is told that it cannot.
    pub serves_files: bool,
    pub timeouts: Timeouts,
}

impl SessionOptions {
    /// Defaults: a new session that asks before acting.
    #[must_use]
    pub fn new(launch: Launch, cwd: impl Into<PathBuf>) -> Self {
        let cwd = cwd.into();
        Self {
            launch,
            client: ClientInfo::default(),
            resume: None,
            mcp_servers: Vec::new(),
            own_mcp_tools: None,
            system_prompt_append: None,
            policy: RuntimePolicy {
                cwd: Some(cwd.clone()),
                ..RuntimePolicy::default()
            },
            read_roots: Vec::new(),
            serves_files: true,
            timeouts: Timeouts::default(),
            cwd,
        }
    }
}

/// A model the session offers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Model {
    pub id: String,
    pub name: String,
}

/// What the agent reported about itself and the session.
#[derive(Debug, Clone, Default)]
pub struct SessionInfo {
    pub session_id: String,
    /// The `initialize` response.
    pub agent: Value,
    /// `configOptions` of the session.
    pub config_options: Value,
    /// `modes` of the session.
    pub modes: Value,
    /// `availableCommands` of the session.
    pub commands: Value,
}

impl SessionInfo {
    fn option(&self, id_or_category: &str) -> Option<&Value> {
        let options = self.config_options.as_array()?;
        options
            .iter()
            .find(|option| option["id"] == id_or_category)
            .or_else(|| {
                options
                    .iter()
                    .find(|option| option["category"] == id_or_category)
            })
    }

    /// The models the session lists, and nothing the agent did not report.
    #[must_use]
    pub fn models(&self) -> Vec<Model> {
        let Some(option) = self.option("model") else {
            return Vec::new();
        };
        let mut models = Vec::<Model>::new();
        for (value, name) in select_values(option) {
            if value.trim().is_empty() || models.iter().any(|model| model.id == value) {
                continue;
            }
            let name = if name.trim().is_empty() { value } else { name };
            models.push(Model {
                id: value.to_owned(),
                name: name.to_owned(),
            });
        }
        models
    }

    /// The model the session runs on.
    #[must_use]
    pub fn current_model(&self) -> Option<&str> {
        self.option("model")?["currentValue"].as_str()
    }

    fn apply(&mut self, update: &Value) {
        match update["sessionUpdate"].as_str() {
            Some("config_option_update") => {
                self.config_options = update["configOptions"].clone();
            }
            Some("available_commands_update") => {
                self.commands = update["availableCommands"].clone();
            }
            Some("current_mode_update") => {
                let mode = update["currentModeId"].clone();
                if let Some(modes) = self.modes.as_object_mut() {
                    modes.insert("currentModeId".into(), mode);
                }
            }
            _ => {}
        }
    }

    /// The request that puts the session in `wanted` mode, or `default` where it has no such
    /// mode. `None` when it is already there.
    fn mode_request(&self, wanted: &str) -> Option<(&'static str, Value)> {
        let option = self.config_options.as_array().and_then(|options| {
            options
                .iter()
                .find(|option| option["category"] == "mode" && option["type"] == "select")
        });
        let available: Vec<&str> = match option {
            Some(option) => select_values(option).map(|(value, _)| value).collect(),
            None => self.modes["availableModes"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|mode| mode["id"].as_str())
                .collect(),
        };
        let target = [wanted, "default"]
            .into_iter()
            .find(|mode| available.contains(mode))?;
        match option {
            Some(option) => (option["currentValue"] != target).then(|| {
                (
                    "session/set_config_option",
                    json!({
                        "sessionId": self.session_id,
                        "configId": option["id"],
                        "value": target,
                    }),
                )
            }),
            None => (self.modes["currentModeId"] != target).then(|| {
                (
                    "session/set_mode",
                    json!({"sessionId": self.session_id, "modeId": target}),
                )
            }),
        }
    }
}

/// The `(value, name)` pairs of a select option, with groups flattened.
fn select_values(option: &Value) -> impl Iterator<Item = (&str, &str)> {
    option["options"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|entry| match entry["options"].as_array() {
            Some(group) => group.iter().collect(),
            None => vec![entry],
        })
        .filter_map(|entry| {
            let value = entry["value"].as_str()?;
            Some((value, entry["name"].as_str().unwrap_or_default()))
        })
}

type Reply = oneshot::Sender<Result<(), Error>>;

enum Command {
    Prompt(Vec<Value>, Reply),
    Interrupt(Reply),
    Approve(String, Decision, Reply),
    Answer(String, Option<Answers>, Reply),
    Policy(Box<RuntimePolicy>, Reply),
    ConfigOption(String, String, Reply),
    Info(oneshot::Sender<SessionInfo>),
    Close(oneshot::Sender<()>),
}

/// A handle to a running session. Dropping every handle stops the agent.
///
/// Events arrive on the receiver returned by [`Session::start`]. It is bounded: while it is not
/// read, the agent's output is not read either.
#[derive(Debug, Clone)]
pub struct Session {
    commands: mpsc::Sender<Command>,
    id: String,
}

fn stopped() -> Error {
    Error::Transport("The Antigravity session has stopped.".into())
}

impl Session {
    /// Starts the agent and opens or resumes a session.
    ///
    /// # Errors
    ///
    /// [`Error::AuthRequired`] when `agy` is not signed in; other variants when the process
    /// cannot start or does not complete the handshake.
    pub async fn start(options: SessionOptions) -> Result<(Self, mpsc::Receiver<Event>), Error> {
        let (events_tx, events_rx) = mpsc::channel(EVENT_QUEUE);
        let (commands_tx, commands_rx) = mpsc::channel(COMMAND_QUEUE);
        let actor = Actor::open(options, events_tx, commands_rx).await?;
        let id = actor.info.session_id.clone();
        tokio::spawn(actor.run());
        Ok((
            Self {
                commands: commands_tx,
                id,
            },
            events_rx,
        ))
    }

    /// The native session id, which [`SessionOptions::resume`] takes.
    #[must_use]
    pub fn id(&self) -> &str {
        &self.id
    }

    async fn ask(&self, command: impl FnOnce(Reply) -> Command) -> Result<(), Error> {
        let (reply, answer) = oneshot::channel();
        self.commands
            .send(command(reply))
            .await
            .map_err(|_| stopped())?;
        answer.await.map_err(|_| stopped())?
    }

    /// Starts a turn with ACP content blocks, see [`crate::prompt_blocks`]. The turn's outcome
    /// arrives as events, ending with [`EventKind::TurnEnded`].
    ///
    /// # Errors
    ///
    /// When a turn is already running or the session has stopped.
    pub async fn prompt(&self, blocks: Vec<Value>) -> Result<(), Error> {
        self.ask(|reply| Command::Prompt(blocks, reply)).await
    }

    /// Cancels the running turn; without one, stops what the agent still runs in the background.
    ///
    /// # Errors
    ///
    /// When the session has stopped.
    pub async fn interrupt(&self) -> Result<(), Error> {
        self.ask(Command::Interrupt).await
    }

    /// Answers an [`EventKind::ApprovalRequested`].
    ///
    /// # Errors
    ///
    /// When the request is no longer pending.
    pub async fn answer_approval(&self, request_id: &str, decision: Decision) -> Result<(), Error> {
        self.ask(|reply| Command::Approve(request_id.to_owned(), decision, reply))
            .await
    }

    /// Answers an [`EventKind::QuestionsAsked`]; `None` dismisses it.
    ///
    /// # Errors
    ///
    /// When the request is no longer pending.
    pub async fn answer_questions(
        &self,
        request_id: &str,
        answers: Option<Answers>,
    ) -> Result<(), Error> {
        self.ask(|reply| Command::Answer(request_id.to_owned(), answers, reply))
            .await
    }

    /// Replaces the rules for what the agent may do; the session mode follows at the next turn.
    ///
    /// # Errors
    ///
    /// When the session has stopped.
    pub async fn set_policy(&self, policy: RuntimePolicy) -> Result<(), Error> {
        self.ask(|reply| Command::Policy(Box::new(policy), reply))
            .await
    }

    /// Sets a session option such as `model`.
    ///
    /// # Errors
    ///
    /// When the value is not one the session lists or the agent refuses it.
    pub async fn set_config_option(&self, id: &str, value: &str) -> Result<(), Error> {
        self.ask(|reply| Command::ConfigOption(id.to_owned(), value.to_owned(), reply))
            .await
    }

    /// What the agent reported.
    ///
    /// # Errors
    ///
    /// When the session has stopped.
    pub async fn info(&self) -> Result<SessionInfo, Error> {
        let (reply, answer) = oneshot::channel();
        self.commands
            .send(Command::Info(reply))
            .await
            .map_err(|_| stopped())?;
        answer.await.map_err(|_| stopped())
    }

    /// Stops the agent and waits until its process is gone.
    pub async fn close(self) {
        let (reply, done) = oneshot::channel();
        if self.commands.send(Command::Close(reply)).await.is_ok() {
            // An error means the task ended, which is what was asked for.
            let _ = done.await;
        }
    }
}

/// A request of this client whose response is awaited.
enum Waiting {
    Prompt,
    /// The mode must be set before the prompt can go out.
    Mode {
        method: &'static str,
        params: Value,
        blocks: Vec<Value>,
        reply: Reply,
    },
    Config {
        id: String,
        value: String,
        reply: Reply,
    },
}

/// A request of the agent that waits for the user.
enum Asked {
    Approval {
        params: Value,
    },
    /// A question sent as a permission request.
    Choice {
        params: Value,
        question_id: String,
    },
    Form(Form),
}

/// A served `fs/read_text_file`: the request id, the path and the answer.
type Read = (Value, String, Result<Value, (i64, String)>);

struct Turn {
    cancel_deadline: Option<Instant>,
}

struct Actor {
    options: SessionOptions,
    process: Process,
    writer: Writer,
    incoming: mpsc::Receiver<Incoming>,
    commands: mpsc::Receiver<Command>,
    events: mpsc::Sender<Event>,
    info: SessionInfo,
    transcript: Transcript,
    out: Vec<EventKind>,
    backlog: VecDeque<Event>,
    waiting: HashMap<i64, Waiting>,
    asked: HashMap<String, (Value, Asked)>,
    next_request: u64,
    turn: Option<Turn>,
    last_activity: Instant,
    reads: JoinSet<Read>,
}

/// What ends the task.
enum Stop {
    Closed(Option<oneshot::Sender<()>>),
    /// The agent is gone or unusable; the text explains it to the user.
    Failed(String),
}

pub(crate) fn initialize_params(client: &ClientInfo, serves_files: bool) -> Value {
    let info = json!({"name": client.name, "title": client.title, "version": client.version});
    // `info` and `capabilities` are how a protocol 2 agent reads the same request.
    json!({
        "protocolVersion": 2,
        "info": info,
        "capabilities": {"elicitation": {"form": {}}},
        "clientCapabilities": {
            "fs": {"readTextFile": serves_files, "writeTextFile": false},
            "terminal": false,
            "session": {"notices": {}, "compaction": {}},
            "elicitation": {"form": {}},
        },
        "clientInfo": info,
    })
}

fn startup_error(error: RpcError) -> Error {
    if error.code == AUTH_REQUIRED {
        Error::AuthRequired(error.message)
    } else {
        error.into()
    }
}

/// Sends a request and reads until its response, handling what arrives in between.
async fn call(
    writer: &mut Writer,
    incoming: &mut mpsc::Receiver<Incoming>,
    held: &mut VecDeque<Value>,
    method: &'static str,
    params: Value,
    limit: Duration,
) -> Result<Value, Error> {
    let id = writer.request(method, params).await?;
    let response = async {
        loop {
            match incoming.recv().await {
                Some(Incoming::Response { id: got, result }) if got == id => {
                    return result.map_err(startup_error);
                }
                Some(Incoming::Notification { method, params }) => {
                    // Settings reported before the session exists are applied once it does.
                    let setting = matches!(
                        params["update"]["sessionUpdate"].as_str(),
                        Some(
                            "current_mode_update"
                                | "config_option_update"
                                | "available_commands_update"
                        )
                    );
                    if method == "session/update" && setting {
                        if held.len() == 32 {
                            held.pop_front();
                        }
                        held.push_back(params);
                    }
                }
                Some(Incoming::Request { id, method, .. }) => {
                    if method == "session/request_permission" {
                        writer
                            .respond(&id, json!({"outcome": {"outcome": "cancelled"}}))
                            .await?;
                    } else {
                        writer
                            .respond_error(&id, METHOD_NOT_FOUND, "Method not found")
                            .await?;
                    }
                }
                Some(Incoming::Response { .. }) => {}
                Some(Incoming::Closed(Some(reason))) => return Err(Error::Protocol(reason)),
                Some(Incoming::Closed(None)) | None => {
                    return Err(Error::Transport(
                        "Antigravity stopped before the session was ready.".into(),
                    ));
                }
            }
        }
    };
    timeout(limit, response)
        .await
        .map_err(|_| Error::Timeout(method))?
}

impl Actor {
    async fn open(
        options: SessionOptions,
        events: mpsc::Sender<Event>,
        commands: mpsc::Receiver<Command>,
    ) -> Result<Self, Error> {
        let mut launch = options.launch.clone();
        launch.cwd = Some(options.cwd.clone());
        let spawned = process::spawn(&launch)?;
        let (mut writer, mut incoming) = rpc::connect(spawned.stdout, spawned.stdin);
        let mut held = VecDeque::new();
        let limit = options.timeouts.startup;
        let agent = call(
            &mut writer,
            &mut incoming,
            &mut held,
            "initialize",
            initialize_params(&options.client, options.serves_files),
            limit,
        )
        .await?;

        if let Some(method) = launch.auth_method {
            let params = json!({ "methodId": method });
            call(
                &mut writer,
                &mut incoming,
                &mut held,
                "authenticate",
                params,
                limit,
            )
            .await
            .map_err(|error| match error {
                Error::Transport(_) | Error::Timeout(_) => error,
                // The agent's own message could repeat the key, so it is dropped.
                _ => Error::Invalid(
                    "Antigravity did not accept the sign-in. Check the API key or project in \
                     the provider settings."
                        .into(),
                ),
            })?;
        }

        let eager: Vec<String> = options
            .own_mcp_tools
            .iter()
            .map(|own| own.server.clone())
            .collect();
        let mut params = json!({
            "cwd": options.cwd.to_string_lossy(),
            "mcpServers": options.mcp_servers,
        });
        if let Some(meta) =
            antigravity::session_meta(&agent, options.system_prompt_append.as_deref(), &eager)
        {
            params["_meta"] = meta;
        }
        let capabilities = &agent["agentCapabilities"];
        let method = match &options.resume {
            None => "session/new",
            Some(session) => {
                params["sessionId"] = session.as_str().into();
                // Loading replays the history; resuming does not.
                if !capabilities["sessionCapabilities"]["resume"].is_null() {
                    "session/resume"
                } else if capabilities["loadSession"] == true {
                    "session/load"
                } else {
                    return Err(Error::Invalid(
                        "ACP agent does not advertise session/load or session/resume support"
                            .into(),
                    ));
                }
            }
        };
        let setup = call(&mut writer, &mut incoming, &mut held, method, params, limit).await?;
        let session_id = setup["sessionId"]
            .as_str()
            .or(options.resume.as_deref())
            .ok_or_else(|| Error::Protocol("The agent did not name the session.".into()))?
            .to_owned();
        let mut info = SessionInfo {
            session_id,
            agent,
            config_options: setup["configOptions"].clone(),
            modes: setup["modes"].clone(),
            commands: Value::Null,
        };
        for params in held {
            if params["sessionId"] == info.session_id.as_str() {
                info.apply(&params["update"]);
            }
        }
        Ok(Self {
            options,
            process: spawned.process,
            writer,
            incoming,
            commands,
            events,
            info,
            transcript: Transcript::default(),
            out: Vec::new(),
            backlog: VecDeque::new(),
            waiting: HashMap::new(),
            asked: HashMap::new(),
            next_request: 0,
            turn: None,
            last_activity: Instant::now(),
            reads: JoinSet::new(),
        })
    }

    /// When the running turn is given up, if silence can end it now.
    fn deadline(&self) -> Option<Instant> {
        let turn = self.turn.as_ref()?;
        if turn.cancel_deadline.is_some() {
            return turn.cancel_deadline;
        }
        (self.asked.is_empty() && self.reads.is_empty() && !self.transcript.has_running_tool())
            .then(|| self.last_activity + self.options.timeouts.inactivity)
    }

    async fn run(mut self) {
        // A second handle, so that waiting for room does not borrow the actor.
        let events = self.events.clone();
        let stop = loop {
            self.queue();
            let deadline = self.deadline();
            let step = tokio::select! {
                permit = events.reserve(), if !self.backlog.is_empty() => {
                    match (permit, self.backlog.pop_front()) {
                        (Ok(permit), Some(event)) => {
                            permit.send(event);
                            Ok(())
                        }
                        _ => Err(Stop::Closed(None)),
                    }
                }
                command = self.commands.recv() => match command {
                    Some(command) => self.command(command).await,
                    None => Err(Stop::Closed(None)),
                },
                message = self.incoming.recv(), if self.backlog.len() < BACKLOG && self.reads.len() < MAX_READS => {
                    self.last_activity = Instant::now();
                    match message {
                        Some(message) => self.receive(message).await,
                        None => Err(Stop::Failed("Antigravity stopped unexpectedly.".into())),
                    }
                }
                Some(read) = self.reads.join_next(), if !self.reads.is_empty() => {
                    self.last_activity = Instant::now();
                    match read {
                        Ok((id, path, result)) => self.read_done(id, &path, result).await,
                        Err(_) => Ok(()),
                    }
                }
                () = sleep_until(deadline.unwrap_or_else(Instant::now)), if deadline.is_some() => {
                    Err(self.timed_out())
                }
            };
            if let Err(stop) = step {
                break stop;
            }
        };
        self.stop(stop).await;
    }

    fn timed_out(&self) -> Stop {
        let cancelling = self
            .turn
            .as_ref()
            .is_some_and(|turn| turn.cancel_deadline.is_some());
        if cancelling {
            return Stop::Failed(CANCEL_UNFINISHED.into());
        }
        let minutes = (self.options.timeouts.inactivity.as_secs() + 30) / 60;
        let minutes = minutes.max(1);
        let unit = if minutes == 1 { "minute" } else { "minutes" };
        Stop::Failed(format!(
            "Antigravity sent nothing for {minutes} {unit}, so Vanish stopped the turn and restarted the agent. Send a message to continue."
        ))
    }

    async fn stop(mut self, stop: Stop) {
        self.process.kill().await;
        match stop {
            Stop::Closed(done) => {
                if let Some(done) = done {
                    // The caller may have given up waiting.
                    let _ = done.send(());
                }
            }
            Stop::Failed(message) => {
                // No command is served any more; dropping the queued ones releases their senders.
                self.commands.close();
                while self.commands.try_recv().is_ok() {}
                if let Some(turn) = self.turn.take() {
                    let cancelled = turn.cancel_deadline.is_some();
                    let failure = Failure {
                        class: FailureClass::TransportError,
                        ..failure(message)
                    };
                    let (status, tools) = if cancelled {
                        (TurnStatus::Interrupted, ToolStatus::Interrupted)
                    } else {
                        (TurnStatus::Failed, ToolStatus::Failed)
                    };
                    self.resolve_requests();
                    self.transcript.end_turn(tools, &Value::Null, &mut self.out);
                    self.out.push(ended(status, Some(failure)));
                } else {
                    self.out.push(EventKind::Error {
                        failure: Failure {
                            class: FailureClass::TransportError,
                            ..failure(message)
                        },
                        will_retry: false,
                        attempt: None,
                        max_attempts: None,
                    });
                }
                self.queue();
                for event in std::mem::take(&mut self.backlog) {
                    if self.events.send(event).await.is_err() {
                        break;
                    }
                }
            }
        }
    }

    /// Stamps the collected events and lines them up for delivery.
    fn queue(&mut self) {
        let thread_id = &self.info.session_id;
        self.backlog.extend(self.out.drain(..).map(|kind| Event {
            thread_id: Some(thread_id.clone()),
            turn_id: None,
            kind,
        }));
    }

    async fn command(&mut self, command: Command) -> Result<(), Stop> {
        match command {
            Command::Prompt(blocks, reply) => self.prompt(blocks, reply).await,
            Command::Interrupt(reply) => {
                let result = self.interrupt().await;
                answer(reply, Ok(()));
                result
            }
            Command::Approve(request, decision, reply) => {
                self.approve(&request, decision, reply).await
            }
            Command::Answer(request, answers, reply) => {
                self.answer_questions(&request, answers, reply).await
            }
            Command::Policy(policy, reply) => {
                self.options.policy = *policy;
                answer(reply, Ok(()));
                Ok(())
            }
            Command::ConfigOption(id, value, reply) => self.config_option(id, value, reply).await,
            Command::Info(reply) => {
                // A caller that stopped waiting needs no answer.
                let _ = reply.send(self.info.clone());
                Ok(())
            }
            Command::Close(done) => Err(Stop::Closed(Some(done))),
        }
    }

    async fn prompt(&mut self, blocks: Vec<Value>, reply: Reply) -> Result<(), Stop> {
        if self.turn.is_some() {
            answer(
                reply,
                Err(Error::Invalid("A turn is already running.".into())),
            );
            return Ok(());
        }
        self.turn = Some(Turn {
            cancel_deadline: None,
        });
        self.last_activity = Instant::now();
        self.transcript.begin_turn(&mut self.out);
        self.out.push(EventKind::TurnStarted);
        let wanted = antigravity::session_mode(self.options.policy.runtime_mode);
        match self.info.mode_request(wanted) {
            Some((method, params)) => {
                let id = self.request(method, params.clone()).await?;
                self.waiting.insert(
                    id,
                    Waiting::Mode {
                        method,
                        params,
                        blocks,
                        reply,
                    },
                );
                Ok(())
            }
            None => self.send_prompt(blocks, reply).await,
        }
    }

    async fn send_prompt(&mut self, blocks: Vec<Value>, reply: Reply) -> Result<(), Stop> {
        let params = json!({"sessionId": self.info.session_id, "prompt": blocks});
        let id = self.request("session/prompt", params).await?;
        self.waiting.insert(id, Waiting::Prompt);
        answer(reply, Ok(()));
        Ok(())
    }

    async fn request(&mut self, method: &str, params: Value) -> Result<i64, Stop> {
        self.writer
            .request(method, params)
            .await
            .map_err(broken_pipe)
    }

    async fn respond(&mut self, id: &Value, result: Value) -> Result<(), Stop> {
        self.writer.respond(id, result).await.map_err(broken_pipe)
    }

    async fn config_option(&mut self, id: String, value: String, reply: Reply) -> Result<(), Stop> {
        if let Some(option) = self
            .info
            .config_options
            .as_array()
            .and_then(|options| options.iter().find(|option| option["id"] == id.as_str()))
        {
            if option["currentValue"] == value.as_str() {
                answer(reply, Ok(()));
                return Ok(());
            }
            let listed: Vec<&str> = select_values(option).map(|(value, _)| value).collect();
            if option["type"] == "select" && !listed.contains(&value.as_str()) {
                let message = if id == "model" {
                    format!(
                        "Antigravity model '{value}' is unavailable for this Google account. Select an available model."
                    )
                } else {
                    format!(
                        "Invalid value \"{value}\" for session config option \"{id}\": expected one of {}",
                        listed.join(", ")
                    )
                };
                answer(reply, Err(Error::Invalid(message)));
                return Ok(());
            }
        }
        let params = json!({"sessionId": self.info.session_id, "configId": id, "value": value});
        let request = self.request("session/set_config_option", params).await?;
        self.waiting
            .insert(request, Waiting::Config { id, value, reply });
        Ok(())
    }

    async fn interrupt(&mut self) -> Result<(), Stop> {
        let sent = self
            .waiting
            .values()
            .any(|waiting| matches!(waiting, Waiting::Prompt));
        if self.turn.is_some() && !sent {
            // The prompt has not gone out: end the turn here.
            let pending = self
                .waiting
                .iter()
                .find(|(_, waiting)| matches!(waiting, Waiting::Mode { .. }))
                .map(|(id, _)| *id);
            if let Some(Waiting::Mode { reply, .. }) =
                pending.and_then(|id| self.waiting.remove(&id))
            {
                // The turn was accepted; its events say it was interrupted.
                answer(reply, Ok(()));
            }
            self.finish_turn(TurnStatus::Interrupted, None, &Value::Null)
                .await?;
            if let Some(EventKind::TurnEnded { prompt_dropped, .. }) = self.out.last_mut() {
                *prompt_dropped = true;
            }
            return Ok(());
        }
        self.cancel_requests().await?;
        let cancel = json!({"sessionId": self.info.session_id});
        self.writer
            .notify("session/cancel", cancel)
            .await
            .map_err(broken_pipe)?;
        let limit = self.options.timeouts.cancel;
        if let Some(turn) = &mut self.turn {
            turn.cancel_deadline
                .get_or_insert_with(|| Instant::now() + limit);
        }
        Ok(())
    }

    /// Drops every pending request of the agent, telling the user's side they are gone.
    fn resolve_requests(&mut self) -> Vec<(Value, Asked)> {
        self.asked
            .drain()
            .map(|(request_id, asked)| {
                self.out.push(EventKind::RequestResolved { request_id });
                asked
            })
            .collect()
    }

    async fn cancel_requests(&mut self) -> Result<(), Stop> {
        for (id, asked) in self.resolve_requests() {
            let response = match asked {
                Asked::Form(_) => json!({"action": "cancel"}),
                Asked::Approval { .. } | Asked::Choice { .. } => cancelled(),
            };
            self.respond(&id, response).await?;
        }
        Ok(())
    }

    async fn approve(
        &mut self,
        request_id: &str,
        decision: Decision,
        reply: Reply,
    ) -> Result<(), Stop> {
        let Some((id, Asked::Approval { params })) = self.asked.get(request_id) else {
            answer(reply, Err(not_pending(request_id)));
            return Ok(());
        };
        let kinds: &[&str] = match decision {
            Decision::Accept => &["allow_once"],
            // An agent may offer only `allow_once`; cancelling would stop an approved turn.
            Decision::AcceptForSession | Decision::AcceptAlways => &["allow_always", "allow_once"],
            Decision::Decline => &["reject_once"],
            Decision::Cancel => &[],
        };
        let response = selected(params, kinds);
        let id = id.clone();
        self.asked.remove(request_id);
        self.last_activity = Instant::now();
        self.respond(&id, response).await?;
        self.out.push(EventKind::RequestResolved {
            request_id: request_id.to_owned(),
        });
        answer(reply, Ok(()));
        Ok(())
    }

    async fn answer_questions(
        &mut self,
        request_id: &str,
        answers: Option<Answers>,
        reply: Reply,
    ) -> Result<(), Stop> {
        let (id, response) = match self.asked.get(request_id) {
            Some((id, Asked::Form(form))) => {
                let response = answers.map_or_else(
                    || json!({"action": "cancel"}),
                    |answers| form.respond(&answers),
                );
                (id.clone(), response)
            }
            Some((
                id,
                Asked::Choice {
                    params,
                    question_id,
                },
            )) => {
                let option = answers
                    .as_ref()
                    .and_then(|answers| answers.get(question_id))
                    .and_then(|answer| antigravity::answered_option(params, answer));
                let response = option.map_or_else(
                    cancelled,
                    |option| json!({"outcome": {"outcome": "selected", "optionId": option}}),
                );
                (id.clone(), response)
            }
            _ => {
                answer(reply, Err(not_pending(request_id)));
                return Ok(());
            }
        };
        self.asked.remove(request_id);
        self.last_activity = Instant::now();
        self.respond(&id, response).await?;
        self.out.push(EventKind::RequestResolved {
            request_id: request_id.to_owned(),
        });
        answer(reply, Ok(()));
        Ok(())
    }

    async fn receive(&mut self, message: Incoming) -> Result<(), Stop> {
        match message {
            Incoming::Notification { method, params } => {
                if method == "session/update"
                    && params["sessionId"] == self.info.session_id.as_str()
                    && params["_meta"]["isReplay"] != true
                {
                    self.info.apply(&params["update"]);
                    self.transcript
                        .update(&self.info.session_id, &params["update"], &mut self.out);
                }
                Ok(())
            }
            Incoming::Request { id, method, params } => {
                self.agent_request(id, &method, params).await
            }
            Incoming::Response { id, result } => self.response(id, result).await,
            Incoming::Closed(Some(reason)) => Err(Stop::Failed(reason)),
            Incoming::Closed(None) => {
                let code = timeout(Duration::from_secs(1), self.process.wait())
                    .await
                    .ok()
                    .flatten();
                Err(Stop::Failed(match code {
                    Some(code) => format!("Antigravity's process exited with code {code}."),
                    None => "Antigravity stopped unexpectedly.".into(),
                }))
            }
        }
    }

    async fn agent_request(&mut self, id: Value, method: &str, params: Value) -> Result<(), Stop> {
        let ours = params["sessionId"] == self.info.session_id.as_str();
        match method {
            "session/request_permission" => {
                if !ours || self.asked.len() >= MAX_PENDING_REQUESTS {
                    return self.respond(&id, cancelled()).await;
                }
                self.permission(id, params).await
            }
            "elicitation/create" | "session/elicitation" => {
                let form = (params["mode"] == "form" && self.asked.len() < MAX_PENDING_REQUESTS)
                    .then(|| {
                        Form::parse_antigravity(
                            &params["requestedSchema"],
                            params["message"].as_str().unwrap_or_default(),
                        )
                    })
                    .flatten();
                match form {
                    Some(form) => {
                        let questions = form.questions.clone();
                        let request_id = self.hold(id, Asked::Form(form));
                        self.out.push(EventKind::QuestionsAsked(QuestionRequest {
                            request_id,
                            item_id: params["toolCallId"].as_str().map(str::to_owned),
                            questions,
                            reply_by_message: false,
                        }));
                        Ok(())
                    }
                    None => self.respond(&id, json!({"action": "decline"})).await,
                }
            }
            "fs/read_text_file" if ours && self.options.serves_files => {
                let cwd = self.options.cwd.clone();
                let mut roots = self.options.policy.extra_roots.clone();
                roots.extend(self.options.read_roots.iter().cloned());
                self.reads.spawn(async move {
                    let path = params["path"].as_str().unwrap_or_default().to_owned();
                    (id, path, files::read_text_file(params, cwd, roots).await)
                });
                Ok(())
            }
            _ => self
                .writer
                .respond_error(&id, METHOD_NOT_FOUND, "Method not found")
                .await
                .map_err(broken_pipe),
        }
    }

    async fn read_done(
        &mut self,
        id: Value,
        path: &str,
        result: Result<Value, (i64, String)>,
    ) -> Result<(), Stop> {
        match result {
            Ok(content) => {
                self.transcript.served_read(path, &mut self.out);
                self.respond(&id, content).await
            }
            Err((code, message)) => self
                .writer
                .respond_error(&id, code, &message)
                .await
                .map_err(broken_pipe),
        }
    }

    /// Keeps an agent request until the user answers; returns the id to answer it with.
    fn hold(&mut self, id: Value, asked: Asked) -> String {
        self.transcript.close_text(&mut self.out);
        self.next_request += 1;
        let request_id = format!("request-{}", self.next_request);
        self.asked.insert(request_id.clone(), (id, asked));
        request_id
    }

    async fn permission(&mut self, id: Value, params: Value) -> Result<(), Stop> {
        let tool_call = &params["toolCall"];
        let tool_call_id = tool_call["toolCallId"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        if let Some(question) = antigravity::question(&params) {
            let question_id = question.id.clone();
            let request_id = self.hold(
                id,
                Asked::Choice {
                    params,
                    question_id,
                },
            );
            self.out.push(EventKind::QuestionsAsked(QuestionRequest {
                request_id,
                item_id: Some(tool_call_id),
                questions: vec![question],
                reply_by_message: false,
            }));
            return Ok(());
        }
        // What the call was announced with fills in what the request leaves out.
        let mut state = self
            .transcript
            .tool(&tool_call_id)
            .cloned()
            .unwrap_or_default();
        state.apply(tool_call);
        let kind = if params["subject"]["type"] == "command" {
            "execute".to_owned()
        } else {
            state.kind().unwrap_or("unknown").to_owned()
        };
        let merged = Value::Object(state.fields.clone());
        let base = self.options.policy.disposition(Some(&kind), &state.changed);
        let disposition = antigravity::permission_disposition(
            &self.options.policy,
            base,
            &merged,
            self.options.own_mcp_tools.as_ref(),
        );
        match disposition {
            Disposition::Allow => {
                let response = selected(&params, &["allow_once", "allow_always"]);
                self.respond(&id, response).await
            }
            Disposition::Deny => {
                let response = selected(&params, &["reject_once"]);
                self.respond(&id, response).await
            }
            Disposition::Ask => {
                let approval = match kind.as_str() {
                    "read" | "search" | "fetch" => ApprovalKind::FileRead,
                    "edit" | "delete" | "move" => ApprovalKind::FileChange,
                    _ => ApprovalKind::Command,
                };
                let prompt = params["subject"]["command"]
                    .as_str()
                    .filter(|command| !command.trim().is_empty())
                    .map(str::to_owned)
                    .or_else(|| state.approval_prompt(&kind));
                let options = antigravity::approval_options(&params);
                let request_id = self.hold(id, Asked::Approval { params });
                self.out.push(EventKind::ApprovalRequested(ApprovalRequest {
                    request_id,
                    item_id: Some(tool_call_id),
                    kind: approval,
                    prompt,
                    reason: None,
                    app_name: None,
                    mcp: None,
                    options,
                }));
                Ok(())
            }
        }
    }

    async fn response(&mut self, id: i64, result: Result<Value, RpcError>) -> Result<(), Stop> {
        match self.waiting.remove(&id) {
            None => Ok(()),
            Some(Waiting::Prompt) => {
                let cancelled = self
                    .turn
                    .as_ref()
                    .is_some_and(|turn| turn.cancel_deadline.is_some());
                let (status, failure, usage) = turn_outcome(cancelled, result);
                self.finish_turn(status, failure, &usage).await
            }
            Some(Waiting::Mode {
                method,
                params,
                blocks,
                reply,
            }) => match result {
                Ok(response) => {
                    if method == "session/set_mode" {
                        self.info.apply(&json!({
                            "sessionUpdate": "current_mode_update",
                            "currentModeId": params["modeId"],
                        }));
                    } else if response["configOptions"].is_array() {
                        self.info.config_options = response["configOptions"].clone();
                    }
                    self.send_prompt(blocks, reply).await
                }
                Err(error) => {
                    let error = Error::from(error);
                    let ended = Some(failure(error.to_string()));
                    answer(reply, Err(error));
                    self.finish_turn(TurnStatus::Failed, ended, &Value::Null)
                        .await
                }
            },
            Some(Waiting::Config {
                id: option,
                value,
                reply,
            }) => {
                let result = result.map(|response| {
                    if response["configOptions"].is_array() {
                        self.info.config_options = response["configOptions"].clone();
                    } else if let Some(options) = self.info.config_options.as_array_mut() {
                        for entry in options.iter_mut().filter(|o| o["id"] == option.as_str()) {
                            entry["currentValue"] = value.as_str().into();
                        }
                    }
                });
                answer(reply, result.map_err(Error::from));
                Ok(())
            }
        }
    }

    async fn finish_turn(
        &mut self,
        status: TurnStatus,
        failure: Option<Failure>,
        usage: &Value,
    ) -> Result<(), Stop> {
        self.cancel_requests().await?;
        let tools = match status {
            TurnStatus::Completed => ToolStatus::Completed,
            TurnStatus::Interrupted => ToolStatus::Interrupted,
            TurnStatus::Failed => ToolStatus::Failed,
        };
        self.transcript.end_turn(tools, usage, &mut self.out);
        self.out.push(ended(status, failure));
        self.turn = None;
        Ok(())
    }
}

fn answer(reply: Reply, result: Result<(), Error>) {
    // A caller that stopped waiting needs no answer.
    let _ = reply.send(result);
}

fn broken_pipe(error: Error) -> Stop {
    Stop::Failed(error.to_string())
}

fn not_pending(request_id: &str) -> Error {
    Error::Invalid(format!("Request '{request_id}' is no longer pending."))
}

fn cancelled() -> Value {
    json!({"outcome": {"outcome": "cancelled"}})
}

/// The response choosing the first offered option of one of `kinds`.
fn selected(params: &Value, kinds: &[&str]) -> Value {
    kinds
        .iter()
        .find_map(|kind| antigravity::option_of_kind(params, kind))
        .map_or_else(
            cancelled,
            |option| json!({"outcome": {"outcome": "selected", "optionId": option["optionId"]}}),
        )
}

fn failure(message: String) -> Failure {
    Failure {
        message,
        details: None,
        code: None,
        http_status: None,
        class: FailureClass::ProviderError,
        reset_at: None,
    }
}

fn ended(status: TurnStatus, failure: Option<Failure>) -> EventKind {
    EventKind::TurnEnded {
        status,
        failure,
        prompt_dropped: false,
    }
}

/// How a turn ended, from the response to `session/prompt`.
fn turn_outcome(
    cancelled: bool,
    result: Result<Value, RpcError>,
) -> (TurnStatus, Option<Failure>, Value) {
    match result {
        Ok(response) => {
            let usage = response["usage"].clone();
            let stop = response["stopReason"].as_str().unwrap_or_default();
            let unfinished = match stop {
                "refusal" => Some(
                    "The agent refused this request. The agent's next turn won't include this message or its reply.",
                ),
                "max_tokens" => {
                    Some("The agent stopped because its reply reached the output token limit.")
                }
                "max_turn_requests" => {
                    Some("The agent stopped because it reached its request limit for this turn.")
                }
                _ => None,
            };
            if cancelled || stop == "cancelled" {
                (TurnStatus::Interrupted, None, usage)
            } else if let Some(message) = unfinished {
                let failure = Failure {
                    code: Some(stop.to_owned()),
                    ..failure(message.to_owned())
                };
                (TurnStatus::Failed, Some(failure), usage)
            } else {
                (TurnStatus::Completed, None, usage)
            }
        }
        Err(_) if cancelled => (TurnStatus::Interrupted, None, Value::Null),
        Err(error) => {
            let class = if error.code == AUTH_REQUIRED {
                FailureClass::PermissionError
            } else {
                FailureClass::ProviderError
            };
            let failure = Failure {
                code: Some(error.code.to_string()),
                class,
                details: error
                    .data
                    .filter(|data| !data.is_null())
                    .map(|data| crate::tool::keep_tail(&data.to_string(), 2_000)),
                ..failure(error.message)
            };
            (TurnStatus::Failed, Some(failure), Value::Null)
        }
    }
}
