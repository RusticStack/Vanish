//! An agent with an open session, for a caller that runs the turns itself.

use std::collections::VecDeque;
use std::time::Duration;

use serde_json::{Value, json};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::sync::mpsc;
use tokio::time::timeout;

use crate::antigravity;
use crate::error::Error;
use crate::gate::Gate;
use crate::process::{self, Process};
use crate::rpc::{self, Incoming, RpcError, Writer};
use crate::session::{ClientInfo, SessionInfo, SessionOptions};

const METHOD_NOT_FOUND: i64 = -32601;
const NO_RESUME: &str = "ACP agent does not advertise session/load or session/resume support";
const NO_FORK: &str = "ACP driver did not negotiate session/fork";

/// A connected agent. Requests go out in call order; their answers arrive between the agent's
/// own messages, in the order the agent sent them. Dropping it stops the program.
#[derive(Debug)]
pub struct Agent {
    /// `None` when the other end is in this process.
    process: Option<Process>,
    writer: Writer,
    incoming: mpsc::Receiver<Incoming>,
    /// After the process, which uses its folder.
    gate: Option<Gate>,
}

impl Agent {
    /// Starts the program and opens, resumes or forks a session.
    ///
    /// # Errors
    ///
    /// [`Error::AuthRequired`] when `agy` is not signed in; other variants when the process
    /// cannot start or does not complete the handshake.
    pub async fn start(options: &SessionOptions) -> Result<(Self, SessionInfo), Error> {
        let mut launch = options.launch.clone();
        launch.cwd = Some(options.cwd.clone());
        let spawned = process::spawn(&launch)?;
        let (writer, incoming) = rpc::connect(spawned.stdout, spawned.stdin);
        Self::open(Some(spawned.process), writer, incoming, options).await
    }

    /// The processes of the program, see [`vanish_terminal::process::Members::pids`].
    #[must_use]
    pub fn processes(&self) -> Option<Vec<u32>> {
        self.process
            .as_ref()
            .map_or_else(|| Some(Vec::new()), Process::pids)
    }

    /// Opens a session with an agent that is already there: one that lives in this process.
    ///
    /// # Errors
    ///
    /// When the agent does not complete the handshake.
    pub async fn connect(
        output: impl AsyncRead + Unpin + Send + 'static,
        input: impl AsyncWrite + Unpin + Send + 'static,
        options: &SessionOptions,
    ) -> Result<(Self, SessionInfo), Error> {
        let (writer, incoming) = rpc::connect(output, input);
        Self::open(None, writer, incoming, options).await
    }

    async fn open(
        process: Option<Process>,
        mut writer: Writer,
        mut incoming: mpsc::Receiver<Incoming>,
        options: &SessionOptions,
    ) -> Result<(Self, SessionInfo), Error> {
        let gate = options
            .launch
            .gates
            .as_deref()
            .map(Gate::create)
            .transpose()?;
        let info = handshake(&mut writer, &mut incoming, options, gate.as_ref()).await?;
        let agent = Self {
            process,
            writer,
            incoming,
            gate,
        };
        Ok((agent, info))
    }

    /// The next message. Safe to drop while it waits.
    pub async fn receive(&mut self) -> Incoming {
        self.incoming.recv().await.unwrap_or(Incoming::Closed(None))
    }

    /// Sends a request and returns the id of its [`Incoming::Response`].
    pub fn request(&mut self, method: &str, params: Value) -> Result<i64, Error> {
        self.writer.request(method, params)
    }

    pub fn notify(&self, method: &str, params: Value) -> Result<(), Error> {
        self.writer.notify(method, params)
    }

    /// Answers a request of the agent.
    pub fn respond(&self, id: &Value, result: Value) -> Result<(), Error> {
        self.writer.respond(id, result)
    }

    pub fn respond_error(&self, id: &Value, code: i64, message: &str) -> Result<(), Error> {
        self.writer.respond_error(id, code, message)
    }

    /// Whether the agent asks before each change, whatever its own settings allow. It does until
    /// this says otherwise, when [`Launch::gates`](crate::Launch::gates) is set.
    pub fn ask_first(&self, asks: bool) -> Result<(), Error> {
        match &self.gate {
            Some(gate) => Ok(gate.set(asks)?),
            None => Ok(()),
        }
    }

    /// Stops the program with everything it started, and waits until it is gone. Returns its
    /// exit code when it had already ended by itself.
    pub async fn stop(mut self) -> Option<i32> {
        let process = self.process.as_mut()?;
        let code = timeout(Duration::from_millis(1), process.wait())
            .await
            .ok()
            .flatten();
        process.kill().await;
        code
    }
}

pub(crate) fn initialize_params(client: &ClientInfo) -> Value {
    let info = json!({"name": client.name, "title": client.title, "version": client.version});
    // `info` and `capabilities` are how a protocol 2 agent reads the same request.
    json!({
        "protocolVersion": 2,
        "info": info,
        "capabilities": {"elicitation": {"form": {}}},
        "clientCapabilities": {
            "fs": {"readTextFile": true, "writeTextFile": false},
            "terminal": false,
            "session": {"notices": {}, "compaction": {}},
            "elicitation": {"form": {}},
        },
        "clientInfo": info,
    })
}

fn startup_error(error: RpcError) -> Error {
    if error.needs_login() {
        Error::AuthRequired(error.message)
    } else {
        error.into()
    }
}

/// The requests of the startup, one after the other.
struct Startup<'a> {
    writer: &'a mut Writer,
    incoming: &'a mut mpsc::Receiver<Incoming>,
    /// Settings reported before the session exists, applied once it does.
    held: VecDeque<Value>,
    limit: Duration,
}

impl Startup<'_> {
    /// Sends a request and reads until its response, handling what arrives in between.
    async fn call(&mut self, method: &'static str, params: Value) -> Result<Value, Error> {
        let id = self.writer.request(method, params)?;
        timeout(self.limit, self.response(id))
            .await
            .map_err(|_| Error::Timeout(method))?
    }

    async fn response(&mut self, id: i64) -> Result<Value, Error> {
        loop {
            match self.incoming.recv().await {
                Some(Incoming::Response { id: got, result }) if got == id => {
                    return result.map_err(startup_error);
                }
                Some(Incoming::Notification { method, params }) => {
                    let setting = matches!(
                        params["update"]["sessionUpdate"].as_str(),
                        Some(
                            "current_mode_update"
                                | "config_option_update"
                                | "available_commands_update"
                        )
                    );
                    if method == "session/update" && setting {
                        if self.held.len() == 32 {
                            self.held.pop_front();
                        }
                        self.held.push_back(params);
                    }
                }
                Some(Incoming::Request { id, method, .. }) => {
                    if method == "session/request_permission" {
                        let cancelled = json!({"outcome": {"outcome": "cancelled"}});
                        self.writer.respond(&id, cancelled)?;
                    } else {
                        self.writer
                            .respond_error(&id, METHOD_NOT_FOUND, "Method not found")?;
                    }
                }
                Some(Incoming::Response { .. }) => {}
                Some(Incoming::Closed(Some(reason))) => return Err(Error::Protocol(reason)),
                Some(Incoming::Closed(None)) | None => {
                    return Err(Error::Transport(
                        "The ACP agent stopped before the session was ready.".into(),
                    ));
                }
            }
        }
    }
}

/// Initializes the agent, signs in with a key when the profile has one, and opens the session.
pub(crate) async fn handshake(
    writer: &mut Writer,
    incoming: &mut mpsc::Receiver<Incoming>,
    options: &SessionOptions,
    gate: Option<&Gate>,
) -> Result<SessionInfo, Error> {
    let mut startup = Startup {
        writer,
        incoming,
        held: VecDeque::new(),
        limit: options.startup,
    };
    let mut initialize = initialize_params(&options.client);
    if options.cli == Some(crate::Cli::Devin) {
        initialize["clientCapabilities"]["terminal"] = options.client_terminal.into();
        initialize["clientCapabilities"]["_meta"] = json!({
            "cognition.ai/subagentSupport": true,
            "cognition.ai/messageGrouping": true,
        });
    }
    let agent = startup.call("initialize", initialize).await?;
    if let Some(method) = options.launch.auth_method {
        startup
            .call("authenticate", json!({ "methodId": method }))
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

    let mut params = session_params(options, &agent);
    let capabilities = &agent["agentCapabilities"];
    if let Some(gate) = gate {
        if capabilities["sessionCapabilities"]["additionalDirectories"].is_null() {
            tracing::warn!("this agent decides by its own settings what it asks for");
        } else {
            params["additionalDirectories"] = json!([gate.folder().to_string_lossy()]);
        }
    }
    let source = options.fork.as_deref().or(options.resume.as_deref());
    let method = match source {
        None => "session/new",
        Some(session) => {
            params["sessionId"] = session.into();
            let session = &capabilities["sessionCapabilities"];
            if options.fork.is_some() {
                if session["fork"].is_null() {
                    return Err(Error::Invalid(NO_FORK.into()));
                }
                "session/fork"
            } else if !session["resume"].is_null() {
                // Loading replays the history; resuming does not.
                "session/resume"
            } else if capabilities["loadSession"] == true {
                "session/load"
            } else {
                return Err(Error::Invalid(NO_RESUME.into()));
            }
        }
    };
    let setup = startup.call(method, params).await?;
    let session_id = setup["sessionId"]
        .as_str()
        .or(options.resume.as_deref())
        .ok_or_else(|| Error::Protocol("The agent did not name the session.".into()))?
        .to_owned();
    if session_id.trim().is_empty()
        || options.resume.as_ref().is_some_and(|id| id != &session_id)
        || options.fork.as_ref() == Some(&session_id)
    {
        return Err(Error::Protocol(
            "The agent returned an unexpected session id.".into(),
        ));
    }
    let mut info = SessionInfo {
        session_id,
        agent,
        config_options: setup["configOptions"].clone(),
        modes: setup["modes"].clone(),
        commands: Value::Null,
    };
    for params in startup.held {
        if params["sessionId"] == info.session_id.as_str() {
            info.apply(&params["update"]);
        }
    }
    Ok(info)
}

/// What `session/new` and its relatives have in common.
pub(crate) fn session_params(options: &SessionOptions, agent: &Value) -> Value {
    let eager: Vec<String> = options
        .own_mcp_tools
        .iter()
        .map(|own| own.server.clone())
        .collect();
    let mut params = json!({
        "cwd": options.cwd.to_string_lossy(),
        "mcpServers": options.mcp_servers,
    });
    let append = options.system_prompt_append.as_deref();
    if options.cli == Some(crate::Cli::Grok) {
        // Grok reads these on both new and resumed sessions, before it starts tools.
        params["_meta"] = json!({"autoMode": false, "yoloMode": false});
    } else if options.cli.is_none()
        && let Some(meta) = antigravity::session_meta(agent, append, &eager)
    {
        params["_meta"] = meta;
    }
    params
}
