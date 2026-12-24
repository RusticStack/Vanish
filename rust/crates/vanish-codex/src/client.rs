//! The connection to one `codex app-server` process.
//!
//! [`Codex`] sends requests; [`Events`] yields what happens. Keep draining [`Events`] while
//! calls are in flight: it also answers the server and unblocks a resume that waits for a
//! thread to close. Dropping every [`Codex`] handle stops the process.

use std::collections::{BTreeMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::Duration;

use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value, json};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::sync::{Notify, mpsc};
use tokio::task::JoinSet;
use vanish_terminal::process::OwnedChild;

use crate::error::Error;
use crate::event::{Decision, Event, Tool, ToolStatus};
use crate::launch::{Launch, at_least};
use crate::models::{self, Model};
use crate::permissions::Permissions;
use crate::protocol as p;
use crate::rpc::{Incoming, Process, Rpc};
use crate::session::{Output, Reply, Session};
use crate::skill;
use crate::usage::{self, AccountUsage};

const INITIALIZE_DEADLINE: Duration = Duration::from_secs(30);
/// Session setup and turn start answer promptly; silence this long means a wedged server.
const REQUEST_DEADLINE: Duration = Duration::from_secs(120);
/// Bound on calls whose outcome the user waits on in a dialog, such as stopping a command.
const SHORT_DEADLINE: Duration = Duration::from_secs(10);
const CLOSING_DEADLINE: Duration = Duration::from_secs(10);
const RESET_CREDIT_DEADLINE: Duration = Duration::from_secs(20);
/// Pages of one list before giving up.
const MAX_PAGES: usize = 1_000;
/// Only the defaults of the model list depend on the config.
const CONFIG_LIMIT: Duration = Duration::from_secs(3);
/// Codex answers this for requests it rejects, including a thread it does not have.
const INVALID_REQUEST: i64 = -32600;

/// The answer to `thread/start`, `thread/resume` and `thread/fork`.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Loaded {
    thread: LoadedThread,
    model: String,
    cwd: String,
    reasoning_effort: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct LoadedThread {
    id: String,
    created_at: Option<i64>,
    updated_at: Option<i64>,
    forked_from_id: Option<String>,
}

/// The answer to `turn/start`.
#[derive(Deserialize)]
struct Started {
    turn: StartedTurn,
}

/// The turn Codex accepted.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StartedTurn {
    pub id: String,
    /// Unix seconds; `None` while the turn waits behind another.
    #[serde(default)]
    pub started_at: Option<i64>,
}

struct State {
    session: Mutex<Session>,
    thread_closed: Notify,
}

impl State {
    fn session(&self) -> MutexGuard<'_, Session> {
        self.session.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

struct Shared {
    rpc: Rpc,
    state: Arc<State>,
    version: Option<String>,
}

/// A client of one app-server process. Clones share the process.
#[derive(Clone)]
pub struct Codex(Arc<Shared>);

/// One part of a message to the model.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Input {
    Text(String),
    /// A URL, including `data:` URLs.
    Image(String),
    LocalImage(String),
    Audio(String),
    LocalAudio(String),
    Skill {
        name: String,
        path: String,
    },
    Mention {
        name: String,
        path: String,
    },
}

impl Input {
    fn into_wire(self) -> Value {
        match self {
            Self::Text(text) => json!({ "type": "text", "text": skill::mentions(&text) }),
            Self::Image(url) => json!({ "type": "image", "url": url }),
            Self::LocalImage(path) => json!({ "type": "localImage", "path": path }),
            Self::Audio(url) => json!({ "type": "audio", "url": url }),
            Self::LocalAudio(path) => json!({ "type": "localAudio", "path": path }),
            Self::Skill { name, path } => json!({ "type": "skill", "name": name, "path": path }),
            Self::Mention { name, path } => {
                json!({ "type": "mention", "name": name, "path": path })
            }
        }
    }
}

/// Settings Codex takes when it starts or loads a thread.
#[derive(Debug, Clone, Default)]
pub struct ThreadOptions {
    pub cwd: Option<String>,
    pub model: Option<String>,
    pub reasoning_effort: Option<String>,
    /// Compact the conversation beside the turn instead of stopping it.
    pub background_compaction: bool,
    /// The user set `model_auto_compact_token_limit`; see [`Config::auto_compact_limit_set`].
    pub auto_compact_limit_set: bool,
    /// Further entries of the thread's `config`, such as MCP servers.
    pub config: Map<String, Value>,
    /// Permissions to load with, for a thread whose goal Codex continues on load.
    pub load_permissions: Option<Permissions>,
    /// `user` or `subagent`, for a new thread.
    pub thread_source: Option<String>,
}

/// A thread Codex has loaded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Thread {
    pub id: String,
    pub model: String,
    pub cwd: String,
    pub reasoning_effort: Option<String>,
    /// Unix seconds, when the server says.
    pub created_at: Option<i64>,
    pub updated_at: Option<i64>,
    /// The thread this one was forked from.
    pub forked_from_id: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Mode {
    #[default]
    Default,
    Plan,
}

/// Who asked for the turn, when it is a new submission.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trigger {
    User,
    Automation,
    Agent,
}

/// One `turn/start`.
#[derive(Debug, Clone)]
pub struct TurnOptions {
    pub thread_id: String,
    pub input: Vec<Input>,
    pub model: String,
    pub cwd: Option<String>,
    pub permissions: Permissions,
    pub mode: Mode,
    pub reasoning_effort: Option<String>,
    pub service_tier: Option<String>,
    pub cyber_access_program: Option<String>,
    /// The user's `model_reasoning_summary`; `auto` otherwise.
    pub reasoning_summary: Option<String>,
    pub additional_context: Option<Value>,
    pub trigger: Option<Trigger>,
    pub message_id: Option<String>,
}

impl TurnOptions {
    pub fn new(
        thread_id: impl Into<String>,
        model: impl Into<String>,
        permissions: Permissions,
        input: Vec<Input>,
    ) -> Self {
        Self {
            thread_id: thread_id.into(),
            input,
            model: model.into(),
            cwd: None,
            permissions,
            mode: Mode::Default,
            reasoning_effort: None,
            service_tier: None,
            cyber_access_program: None,
            reasoning_summary: None,
            additional_context: None,
            trigger: None,
            message_id: None,
        }
    }
}

/// The parts of the user's Codex config this client acts on.
#[derive(Debug, Clone, Default)]
pub struct Config {
    pub reasoning_summary: Option<String>,
    pub service_tier: Option<String>,
    pub auto_compact_limit_set: bool,
    /// The whole `config` object, for settings read elsewhere.
    pub raw: Value,
}

/// How to sign in with ChatGPT. Codex runs the flow and keeps the tokens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoginFlow {
    Browser,
    DeviceCode,
}

/// A sign-in Codex started. Its end arrives as [`crate::EventKind::LoginCompleted`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Login {
    pub login_id: String,
    /// The page the user opens.
    pub url: String,
    /// The code to enter there, for a device code sign-in.
    pub user_code: Option<String>,
}

fn optional(params: &mut Map<String, Value>, key: &str, value: Option<impl Into<Value>>) {
    if let Some(value) = value {
        params.insert(key.to_owned(), value.into());
    }
}

fn request_error(error: &Error) -> Option<(i64, &str)> {
    match error {
        Error::Request { code, message, .. } => Some((*code, message)),
        _ => None,
    }
}

/// Words of `message`, lowercased, to find phrases such as "thread <id> is closing".
fn has_phrase(message: &str, first: &str, rest: &[&str]) -> bool {
    let words: Vec<String> = message
        .split_whitespace()
        .map(|word| {
            word.trim_matches(|c: char| !c.is_alphanumeric() && c != '-')
                .to_ascii_lowercase()
        })
        .collect();
    words.windows(rest.len() + 2).any(|window| {
        window[0] == first
            && window[2..]
                .iter()
                .zip(rest)
                .all(|(word, rest)| word == rest)
    })
}

fn is_archived(message: &str) -> bool {
    has_phrase(message, "session", &["is", "archived"])
        || message.to_ascii_lowercase().contains("codex unarchive")
}

fn is_closing(message: &str) -> bool {
    has_phrase(message, "thread", &["is", "closing"])
}

fn supports_compaction_threshold(version: &str) -> bool {
    version == "0.163.0" || at_least(version, (0, 164, 0))
}

impl Codex {
    /// Starts the app-server and completes the handshake.
    ///
    /// # Errors
    ///
    /// Fails when the program cannot start, exits, or does not answer within 30 seconds.
    pub async fn spawn(launch: &Launch) -> Result<(Self, Events), Error> {
        let mut command = launch.command();
        let spawn_error = |source| Error::Spawn {
            command: format!("{} {}", launch.binary, launch.arguments().join(" ")),
            source: Arc::new(source),
        };
        let mut program = OwnedChild::spawn(&mut command).map_err(spawn_error)?;
        let child = &mut program.child;
        let missing = || spawn_error(std::io::Error::other("a standard stream is not piped"));
        let stdin = child.stdin.take().ok_or_else(missing)?;
        let stdout = child.stdout.take().ok_or_else(missing)?;
        let stderr = child.stderr.take().ok_or_else(missing)?;
        let process = Process::new(program, stderr);
        Self::start(stdout, stdin, Some(process)).await
    }

    /// Completes the handshake over streams the caller owns.
    ///
    /// # Errors
    ///
    /// Fails when the peer closes or does not answer within 30 seconds.
    pub async fn connect<R, W>(reader: R, writer: W) -> Result<(Self, Events), Error>
    where
        R: AsyncRead + Send + Unpin + 'static,
        W: AsyncWrite + Send + Unpin + 'static,
    {
        Self::start(reader, writer, None).await
    }

    async fn start<R, W>(
        reader: R,
        writer: W,
        process: Option<Process>,
    ) -> Result<(Self, Events), Error>
    where
        R: AsyncRead + Send + Unpin + 'static,
        W: AsyncWrite + Send + Unpin + 'static,
    {
        let (rpc, incoming) = Rpc::start(reader, writer, process);
        let params = json!({
            "capabilities": {
                "experimentalApi": true,
                "optOutNotificationMethods": ["turn/diff/updated"],
                "extensions": {
                    "io.modelcontextprotocol/ui": {
                        "mimeTypes": ["text/html;profile=mcp-app"],
                    },
                },
            },
            "clientInfo": {
                "name": "vanish",
                "title": "Vanish",
                "version": env!("CARGO_PKG_VERSION"),
            },
        });
        let answer =
            tokio::time::timeout(INITIALIZE_DEADLINE, rpc.call("initialize", Some(params)))
                .await
                .map_err(|_| Error::InitializeTimeout)??;
        rpc.notify("initialized").await?;
        // The user agent reads `client/<codex version> (...)`.
        let version = answer["userAgent"]
            .as_str()
            .and_then(|agent| agent.split_once('/'))
            .and_then(|(_, rest)| rest.split_whitespace().next())
            .map(str::to_owned);
        let zone = usage::codex_time_zone(std::env::var("TZ").ok().as_deref());
        let state = Arc::new(State {
            session: Mutex::new(Session::new(zone)),
            thread_closed: Notify::new(),
        });
        let shared = Arc::new(Shared {
            rpc,
            state: Arc::clone(&state),
            version,
        });
        let events = Events {
            incoming,
            state,
            client: Arc::downgrade(&shared),
            queue: VecDeque::new(),
            replies: VecDeque::new(),
            settling: JoinSet::new(),
            open: true,
            tap: false,
        };
        Ok((Self(shared), events))
    }

    /// The version the server reported.
    pub fn version(&self) -> Option<&str> {
        self.0.version.as_deref()
    }

    async fn call<T: DeserializeOwned>(
        &self,
        method: &str,
        params: Option<Value>,
    ) -> Result<T, Error> {
        let answer = self.0.rpc.call(method, params).await?;
        serde_json::from_value(answer).map_err(|_| Error::decode(method))
    }

    /// Sends a request this client has no method for and returns its raw result. A server that
    /// stays silent for two minutes is retired.
    ///
    /// # Errors
    ///
    /// Fails like every request: the server rejects it, stays silent or is gone.
    pub async fn request(&self, method: &str, params: Value) -> Result<Value, Error> {
        self.prompt(method, params).await
    }

    /// Like [`Self::call`], but gives up on a silent server and retires it.
    async fn prompt<T: DeserializeOwned>(&self, method: &str, params: Value) -> Result<T, Error> {
        match tokio::time::timeout(REQUEST_DEADLINE, self.call(method, Some(params))).await {
            Ok(answer) => answer,
            Err(_) => {
                self.0.rpc.retire();
                Err(Error::Timeout {
                    method: method.to_owned(),
                })
            }
        }
    }

    async fn bounded<T: DeserializeOwned>(
        &self,
        method: &str,
        params: Option<Value>,
        deadline: Duration,
    ) -> Result<T, Error> {
        tokio::time::timeout(deadline, self.call(method, params))
            .await
            .map_err(|_| Error::Timeout {
                method: method.to_owned(),
            })?
    }

    /// The user's config as it applies in `cwd`.
    ///
    /// # Errors
    ///
    /// Fails like every request: the server rejects it, stays silent or is gone.
    pub async fn read_config(&self, cwd: Option<&str>) -> Result<Config, Error> {
        let mut params = Map::new();
        optional(&mut params, "cwd", cwd);
        params.insert("includeLayers".to_owned(), false.into());
        let mut answer: Value = self.prompt("config/read", params.into()).await?;
        let raw = answer["config"].take();
        let text = |key: &str| raw[key].as_str().map(str::to_owned);
        Ok(Config {
            reasoning_summary: text("model_reasoning_summary"),
            service_tier: text("service_tier"),
            auto_compact_limit_set: !raw["model_auto_compact_token_limit"].is_null(),
            raw,
        })
    }

    fn thread_params(&self, options: &ThreadOptions) -> Map<String, Value> {
        // A cold npx or uvx MCP server misses the first model request with the 1 s default,
        // and tool calls should not wait for the detailed reasoning summary.
        let mut config = Map::new();
        config.insert("tools.update_plan.enabled".to_owned(), true.into());
        config.insert("mcp_optional_startup_grace_ms".to_owned(), 10_000.into());
        config.insert(
            "features.concurrent_reasoning_summaries".to_owned(),
            true.into(),
        );
        if options.background_compaction {
            let late = !options.auto_compact_limit_set
                && self.version().is_some_and(supports_compaction_threshold);
            // Starting at 85% compacts about as rarely as the 90% limit and still finishes
            // beside the turn.
            let feature = if late {
                json!({ "enabled": true, "model_async_compact_threshold_percent": 85 })
            } else {
                true.into()
            };
            config.insert("features.async_compaction".to_owned(), feature);
            config.insert("suppress_unstable_features_warning".to_owned(), true.into());
        }
        optional(
            &mut config,
            "model_reasoning_effort",
            options.reasoning_effort.clone(),
        );
        config.extend(options.config.clone());
        let mut params = Map::new();
        optional(&mut params, "cwd", options.cwd.clone());
        optional(&mut params, "model", options.model.clone());
        params.insert("config".to_owned(), config.into());
        params
    }

    fn loaded(&self, answer: Loaded) -> Thread {
        let thread = Thread {
            id: answer.thread.id,
            model: answer.model,
            cwd: answer.cwd,
            reasoning_effort: answer.reasoning_effort,
            created_at: answer.thread.created_at,
            updated_at: answer.thread.updated_at,
            forked_from_id: answer.thread.forked_from_id,
        };
        self.0.state.session().closed_threads.remove(&thread.id);
        thread
    }

    /// Creates a thread.
    ///
    /// # Errors
    ///
    /// Fails like every request: the server rejects it, stays silent or is gone.
    pub async fn start_thread(&self, options: &ThreadOptions) -> Result<Thread, Error> {
        let mut params = self.thread_params(options);
        optional(&mut params, "threadSource", options.thread_source.clone());
        let answer = self.prompt("thread/start", params.into()).await?;
        Ok(self.loaded(answer))
    }

    /// Loads a stored thread, unarchiving it or waiting for its unload to finish if needed.
    ///
    /// # Errors
    ///
    /// Fails like every request: the server rejects it, stays silent or is gone.
    pub async fn resume_thread(
        &self,
        thread_id: &str,
        options: &ThreadOptions,
    ) -> Result<Thread, Error> {
        let mut params = self.thread_params(options);
        params.insert("threadId".to_owned(), thread_id.into());
        params.insert("excludeTurns".to_owned(), true.into());
        if let Some(permissions) = &options.load_permissions {
            permissions.load_params(&mut params);
        }
        self.load("thread/resume", thread_id, params).await
    }

    /// Copies a thread, up to and including `last_turn_id` when given.
    ///
    /// # Errors
    ///
    /// Fails like every request: the server rejects it, stays silent or is gone.
    pub async fn fork_thread(
        &self,
        thread_id: &str,
        last_turn_id: Option<&str>,
        options: &ThreadOptions,
    ) -> Result<Thread, Error> {
        let mut params = self.thread_params(options);
        params.insert("threadId".to_owned(), thread_id.into());
        params.insert("excludeTurns".to_owned(), true.into());
        optional(&mut params, "lastTurnId", last_turn_id);
        self.load("thread/fork", thread_id, params).await
    }

    async fn load(
        &self,
        method: &str,
        thread_id: &str,
        params: Map<String, Value>,
    ) -> Result<Thread, Error> {
        let params = Value::from(params);
        let mut unarchived = false;
        let mut waited = false;
        loop {
            // Registered before the call so a close during it is not missed.
            let closed = self.0.state.thread_closed.notified();
            let error = match self.prompt(method, params.clone()).await {
                Ok(answer) => return Ok(self.loaded(answer)),
                Err(error) => error,
            };
            let Some((_, message)) = request_error(&error) else {
                return Err(error);
            };
            if !unarchived && is_archived(message) {
                unarchived = true;
                self.unarchive_thread(thread_id).await?;
            } else if !waited && is_closing(message) {
                waited = true;
                self.wait_closed(thread_id, closed).await;
            } else {
                return Err(error);
            }
        }
    }

    async fn wait_closed(&self, thread_id: &str, closed: tokio::sync::futures::Notified<'_>) {
        let wait = async {
            let mut closed = std::pin::pin!(closed);
            loop {
                closed.as_mut().enable();
                if self.0.state.session().closed_threads.contains(thread_id) {
                    return;
                }
                closed.as_mut().await;
                closed.set(self.0.state.thread_closed.notified());
            }
        };
        // Retrying after the deadline still reports Codex's own error.
        let _ = tokio::time::timeout(CLOSING_DEADLINE, wait).await;
    }

    async fn thread_call(&self, method: &str, params: Value) -> Result<(), Error> {
        self.0.rpc.call(method, Some(params)).await.map(drop)
    }

    /// `turn/interrupt` alone: unlike [`Self::interrupt`] it ends no command and needs no
    /// turn this client has seen. For a caller that tracks both itself.
    ///
    /// # Errors
    ///
    /// Fails like every request.
    pub async fn request_interrupt(&self, thread_id: &str, turn_id: &str) -> Result<(), Error> {
        let params = json!({ "threadId": thread_id, "turnId": turn_id });
        self.thread_call("turn/interrupt", params).await
    }

    /// # Errors
    ///
    /// Fails when the server rejects the name or does not answer in 10 seconds.
    pub async fn set_thread_name(&self, thread_id: &str, name: &str) -> Result<(), Error> {
        let params = json!({ "threadId": thread_id, "name": name });
        let _: Value = self
            .bounded("thread/name/set", Some(params), SHORT_DEADLINE)
            .await?;
        Ok(())
    }

    /// # Errors
    ///
    /// Fails like every request.
    pub async fn archive_thread(&self, thread_id: &str) -> Result<(), Error> {
        self.thread_call("thread/archive", json!({ "threadId": thread_id }))
            .await
    }

    /// # Errors
    ///
    /// Fails like every request.
    pub async fn unarchive_thread(&self, thread_id: &str) -> Result<(), Error> {
        self.thread_call("thread/unarchive", json!({ "threadId": thread_id }))
            .await
    }

    /// Stops receiving a thread's events so Codex may unload it.
    ///
    /// # Errors
    ///
    /// Fails like every request.
    pub async fn unsubscribe_thread(&self, thread_id: &str) -> Result<(), Error> {
        self.thread_call("thread/unsubscribe", json!({ "threadId": thread_id }))
            .await
    }

    /// Summarises the conversation now.
    ///
    /// # Errors
    ///
    /// Fails like every request.
    pub async fn compact_thread(&self, thread_id: &str) -> Result<(), Error> {
        self.thread_call("thread/compact/start", json!({ "threadId": thread_id }))
            .await
    }

    /// What Codex stores about a thread, without its turns.
    ///
    /// # Errors
    ///
    /// Fails like every request.
    pub async fn read_thread(&self, thread_id: &str) -> Result<p::Thread, Error> {
        let params = json!({ "threadId": thread_id, "includeTurns": false });
        let answer: p::ThreadReadResponse = self.call("thread/read", Some(params)).await?;
        Ok(answer.thread)
    }

    /// Ids of a thread's turns, newest first. `visit` returns how many more are wanted, which
    /// sizes the next page; zero stops.
    async fn walk_turns(
        &self,
        thread_id: &str,
        mut limit: usize,
        mut visit: impl FnMut(&str) -> usize,
    ) -> Result<(), Error> {
        let mut cursor: Option<String> = None;
        let mut visited = HashSet::new();
        loop {
            if !visited.insert(cursor.clone()) || visited.len() > MAX_PAGES {
                return Err(Error::RepeatedCursor);
            }
            let params = json!({
                "threadId": thread_id,
                "cursor": cursor,
                "limit": limit.min(100),
                "sortDirection": "desc",
                "itemsView": "summary",
            });
            let page: p::ThreadTurnsListResponse =
                self.call("thread/turns/list", Some(params)).await?;
            for turn in &page.data {
                limit = visit(&turn.id);
                if limit == 0 {
                    return Ok(());
                }
            }
            cursor = page.next_cursor;
            if cursor.is_none() {
                return Ok(());
            }
        }
    }

    /// Returns when Codex says the thread last changed.
    async fn revert_before(
        &self,
        thread_id: &str,
        turn_id: Option<String>,
    ) -> Result<Option<i64>, Error> {
        let (method, params) = match turn_id {
            Some(turn_id) => (
                "thread/revert",
                json!({ "threadId": thread_id, "beforeTurnId": turn_id }),
            ),
            None => (
                "thread/read",
                json!({ "threadId": thread_id, "includeTurns": false }),
            ),
        };
        let answer: Value = self.0.rpc.call(method, Some(params)).await?;
        Ok(answer["thread"]["updatedAt"].as_i64())
    }

    /// Drops the newest `count` turns.
    ///
    /// # Errors
    ///
    /// Fails like every request, or when the history pages never end.
    pub async fn revert_turns(&self, thread_id: &str, count: usize) -> Result<(), Error> {
        let mut remaining = count;
        let mut oldest = None;
        if remaining > 0 {
            self.walk_turns(thread_id, remaining, |id| {
                oldest = Some(id.to_owned());
                remaining -= 1;
                remaining
            })
            .await?;
        }
        self.revert_before(thread_id, oldest).await.map(drop)
    }

    /// Drops every turn newer than `kept`. Safe to retry, unlike a count.
    ///
    /// # Errors
    ///
    /// Fails like every request, or when `kept` is not in the thread.
    pub async fn revert_after(
        &self,
        thread_id: &str,
        kept: &str,
        expected_reverted: usize,
    ) -> Result<Option<i64>, Error> {
        let mut oldest = None;
        let mut found = false;
        let wanted = expected_reverted.saturating_add(1);
        self.walk_turns(thread_id, wanted, |id| {
            found = id == kept;
            if found {
                return 0;
            }
            oldest = Some(id.to_owned());
            wanted
        })
        .await?;
        if !found {
            return Err(Error::UnknownTurn {
                thread_id: thread_id.to_owned(),
                turn_id: kept.to_owned(),
            });
        }
        self.revert_before(thread_id, oldest).await
    }

    /// Drops everything from the oldest of `turn_ids` that Codex still has.
    ///
    /// # Errors
    ///
    /// Fails like every request, or when the history pages never end.
    pub async fn revert_known(
        &self,
        thread_id: &str,
        turn_ids: &[String],
    ) -> Result<Option<i64>, Error> {
        let mut remaining: HashSet<&str> = turn_ids.iter().map(String::as_str).collect();
        let mut oldest = None;
        if !remaining.is_empty() {
            self.walk_turns(thread_id, 100, |id| {
                if remaining.remove(id) {
                    oldest = Some(id.to_owned());
                }
                if remaining.is_empty() { 0 } else { 100 }
            })
            .await?;
        }
        self.revert_before(thread_id, oldest).await
    }

    /// Starts a turn and returns its id.
    ///
    /// # Errors
    ///
    /// Fails like every request: the server rejects it, stays silent or is gone.
    pub async fn start_turn(&self, turn: TurnOptions) -> Result<String, Error> {
        Ok(self.start_turn_reported(turn).await?.id)
    }

    /// [`Codex::start_turn`], with what Codex said about the turn.
    ///
    /// # Errors
    ///
    /// Fails like [`Codex::start_turn`].
    pub async fn start_turn_reported(&self, turn: TurnOptions) -> Result<StartedTurn, Error> {
        let mut params = Map::new();
        params.insert("threadId".to_owned(), turn.thread_id.clone().into());
        let input: Vec<Value> = turn.input.into_iter().map(Input::into_wire).collect();
        params.insert("input".to_owned(), input.into());
        optional(&mut params, "additionalContext", turn.additional_context);
        optional(&mut params, "cwd", turn.cwd);
        params.insert("model".to_owned(), turn.model.clone().into());
        let summary = turn.reasoning_summary.unwrap_or_else(|| "auto".to_owned());
        params.insert("summary".to_owned(), summary.into());
        turn.permissions.turn_params(&mut params);
        optional(&mut params, "effort", turn.reasoning_effort.clone());
        optional(&mut params, "serviceTier", turn.service_tier);
        optional(&mut params, "cyberAccessProgram", turn.cyber_access_program);
        let mut settings = Map::new();
        settings.insert("model".to_owned(), turn.model.into());
        optional(&mut settings, "reasoning_effort", turn.reasoning_effort);
        let mode = match turn.mode {
            Mode::Default => "default",
            Mode::Plan => "plan",
        };
        params.insert(
            "collaborationMode".to_owned(),
            json!({ "mode": mode, "settings": settings }),
        );
        let trigger = turn.trigger.map(|trigger| match trigger {
            Trigger::User => "user",
            Trigger::Automation => "automation",
            Trigger::Agent => "agent",
        });
        optional(&mut params, "turnTrigger", trigger);
        optional(&mut params, "clientUserMessageId", turn.message_id);

        // Approvals may arrive before the response does.
        {
            let mut session = self.0.state.session();
            // What the user allowed for the session ends with the access it was allowed under.
            if session
                .permissions_of(&turn.thread_id)
                .is_some_and(|old| old.access != turn.permissions.access)
            {
                session.allowances.remove(&turn.thread_id);
            }
            session
                .permissions
                .insert(turn.thread_id.clone(), turn.permissions);
        }
        let answer: Started = self.prompt("turn/start", params.into()).await?;
        self.0
            .state
            .session()
            .open_turn(&turn.thread_id, &answer.turn.id);
        Ok(answer.turn)
    }

    /// Adds a message to a running turn.
    ///
    /// # Errors
    ///
    /// Fails when the turn is no longer the active one, and like every request.
    pub async fn steer(
        &self,
        thread_id: &str,
        turn_id: &str,
        input: Vec<Input>,
        message_id: &str,
    ) -> Result<(), Error> {
        let input: Vec<Value> = input.into_iter().map(Input::into_wire).collect();
        let params = json!({
            "threadId": thread_id,
            "expectedTurnId": turn_id,
            "input": input,
            "clientUserMessageId": message_id,
        });
        self.thread_call("turn/steer", params).await
    }

    /// Stops a turn and the commands it left running.
    ///
    /// # Errors
    ///
    /// Fails when the turn is unknown, the server rejects the stop, or a command survives it.
    pub async fn interrupt(&self, thread_id: &str, turn_id: &str) -> Result<(), Error> {
        let (active, processes) = {
            let mut session = self.0.state.session();
            let processes: Vec<String> = session
                .running
                .iter()
                .filter(|running| running.thread_id == thread_id && running.turn_id == turn_id)
                .filter_map(|running| running.process_id.clone())
                .collect();
            let active = session.turns.get_mut(turn_id).map(|turn| {
                turn.interrupting = true;
            });
            (active.is_some(), processes)
        };
        if !active && processes.is_empty() {
            return Err(Error::UnknownTurn {
                thread_id: thread_id.to_owned(),
                turn_id: turn_id.to_owned(),
            });
        }
        if active {
            let params = json!({ "threadId": thread_id, "turnId": turn_id });
            self.thread_call("turn/interrupt", params).await?;
        }
        for process_id in processes {
            tokio::time::timeout(SHORT_DEADLINE, self.terminate(thread_id, &process_id))
                .await
                .map_err(|_| Error::Timeout {
                    method: "thread/backgroundTerminals/terminate".to_owned(),
                })??;
        }
        Ok(())
    }

    /// Kills one background command.
    ///
    /// # Errors
    ///
    /// Fails when the command is still running afterwards, and like every request.
    pub async fn terminate(&self, thread_id: &str, process_id: &str) -> Result<(), Error> {
        let params = json!({ "threadId": thread_id, "processId": process_id });
        let answer: Value = match self
            .call("thread/backgroundTerminals/terminate", Some(params))
            .await
        {
            Ok(answer) => answer,
            // Unloading kills terminals, so nothing is left to stop.
            Err(Error::Exited { .. } | Error::InputEnded) => return Ok(()),
            Err(error) => match request_error(&error) {
                Some((INVALID_REQUEST, message)) if message.starts_with("thread not found:") => {
                    return Ok(());
                }
                _ => return Err(error),
            },
        };
        if answer["terminated"] != false {
            return Ok(());
        }
        if self.live_terminals(thread_id).await?.contains(process_id) {
            return Err(Error::Terminal {
                process_id: process_id.to_owned(),
            });
        }
        Ok(())
    }

    /// Process ids of the commands still running in a thread's background terminals.
    ///
    /// # Errors
    ///
    /// Fails like every request, or when the pages never end.
    pub async fn live_terminals(&self, thread_id: &str) -> Result<HashSet<String>, Error> {
        let mut live = HashSet::new();
        let mut cursor: Option<String> = None;
        for _ in 0..MAX_PAGES {
            let mut params = Map::new();
            params.insert("threadId".to_owned(), thread_id.into());
            optional(&mut params, "cursor", cursor.take());
            let page: Value = self
                .call("thread/backgroundTerminals/list", Some(params.into()))
                .await?;
            let terminals = page["data"].as_array().into_iter().flatten();
            live.extend(
                terminals.filter_map(|terminal| terminal["processId"].as_str().map(str::to_owned)),
            );
            cursor = page["nextCursor"].as_str().map(str::to_owned);
            if cursor.is_none() {
                return Ok(live);
            }
        }
        Err(Error::RepeatedCursor)
    }

    /// Keeps confirmations of these MCP servers for the user, whatever the access mode. For a
    /// server that asks only when a person has to answer.
    pub fn always_ask(&self, servers: &[&str]) {
        self.0.state.session().ask_servers =
            servers.iter().map(|name| (*name).to_owned()).collect();
    }

    /// Answers an [`crate::EventKind::ApprovalRequested`].
    ///
    /// # Errors
    ///
    /// Fails when Codex no longer waits for this request.
    pub async fn resolve_approval(
        &self,
        request_id: &str,
        decision: Decision,
    ) -> Result<(), Error> {
        let (id, response) = self.0.state.session().resolve(request_id, decision)?;
        self.0.rpc.respond(id, response).await
    }

    /// Answers an [`crate::EventKind::QuestionsAsked`] by question id. Values are strings or lists.
    ///
    /// # Errors
    ///
    /// Fails when Codex no longer waits for this request.
    pub async fn answer_questions(
        &self,
        request_id: &str,
        answers: BTreeMap<String, Value>,
    ) -> Result<(), Error> {
        let (id, response) = self.0.state.session().answer(request_id, answers)?;
        self.0.rpc.respond(id, response).await
    }

    /// The signed-in account, without refreshing its token.
    ///
    /// # Errors
    ///
    /// Fails like every request.
    pub async fn account(&self) -> Result<p::GetAccountResponse, Error> {
        self.call("account/read", Some(json!({ "refreshToken": false })))
            .await
    }

    /// Has Codex start a ChatGPT sign-in.
    ///
    /// # Errors
    ///
    /// Fails when Codex refuses, with a hint when device codes are turned off.
    pub async fn login(&self, flow: LoginFlow) -> Result<Login, Error> {
        let kind = match flow {
            LoginFlow::Browser => "chatgpt",
            LoginFlow::DeviceCode => "chatgptDeviceCode",
        };
        let method = "account/login/start";
        let answer = self
            .call(method, Some(json!({ "type": kind })))
            .await
            .map_err(device_code_hint)?;
        match answer {
            p::LoginAccountResponse::Chatgpt { auth_url, login_id } => Ok(Login {
                login_id,
                url: auth_url,
                user_code: None,
            }),
            p::LoginAccountResponse::ChatgptDeviceCode {
                login_id,
                user_code,
                verification_url,
            } => Ok(Login {
                login_id,
                url: verification_url,
                user_code: Some(user_code),
            }),
            _ => Err(Error::decode(method)),
        }
    }

    /// Signs in with an API key the user typed in for this app. Codex stores it; no copy is
    /// kept here.
    ///
    /// # Errors
    ///
    /// [`Error::ApiKeyRejected`] when Codex refuses the key, else like every request.
    pub async fn login_with_api_key(&self, api_key: &str) -> Result<(), Error> {
        let method = "account/login/start";
        let params = json!({ "type": "apiKey", "apiKey": api_key });
        match self.call(method, Some(params)).await {
            Ok(p::LoginAccountResponse::ApiKey) => Ok(()),
            Ok(_) => Err(Error::decode(method)),
            // Codex's answer may repeat the key, so nothing of it is kept.
            Err(Error::Request { .. }) => Err(Error::ApiKeyRejected),
            Err(error) => Err(error),
        }
    }

    /// # Errors
    ///
    /// Fails like every request.
    pub async fn cancel_login(&self, login_id: &str) -> Result<(), Error> {
        self.thread_call("account/login/cancel", json!({ "loginId": login_id }))
            .await
    }

    /// Signs out; Codex removes its own tokens.
    ///
    /// # Errors
    ///
    /// Fails like every request.
    pub async fn logout(&self) -> Result<(), Error> {
        self.0.rpc.call("account/logout", None).await.map(drop)
    }

    /// The account's usage windows as Codex reports them.
    ///
    /// # Errors
    ///
    /// Fails when Codex cannot read them in 10 seconds.
    pub async fn usage(&self) -> Result<AccountUsage, Error> {
        let answer: Value = self
            .bounded("account/rateLimits/read", Some(Value::Null), SHORT_DEADLINE)
            .await?;
        let usage = usage::account_usage(&answer);
        let by_id = &answer["rateLimitsByLimitId"]["codex"];
        let snapshot = if by_id.is_null() {
            &answer["rateLimits"]
        } else {
            by_id
        };
        self.0.state.session().rate_limits = snapshot.clone();
        Ok(usage)
    }

    /// The sandbox modes an organization's requirements allow; `None` when it sets none.
    ///
    /// # Errors
    ///
    /// Fails when Codex refuses or does not answer in 10 seconds.
    pub async fn allowed_sandbox_modes(&self) -> Result<Option<Vec<String>>, Error> {
        let answer: Value = self
            .bounded("configRequirements/read", None, SHORT_DEADLINE)
            .await?;
        let modes = answer["requirements"]["allowedSandboxModes"].as_array();
        Ok(modes.map(|modes| {
            let modes = modes.iter().filter_map(Value::as_str);
            modes.map(str::to_owned).collect()
        }))
    }

    /// Spends one rate limit reset credit and returns Codex's outcome.
    ///
    /// # Errors
    ///
    /// Fails like every request, or without an answer in 20 seconds.
    pub async fn consume_reset_credit(&self, idempotency_key: &str) -> Result<String, Error> {
        let params = json!({ "idempotencyKey": idempotency_key });
        let answer: p::ConsumeAccountRateLimitResetCreditResponse = self
            .bounded(
                "account/rateLimitResetCredit/consume",
                Some(params),
                RESET_CREDIT_DEADLINE,
            )
            .await?;
        Ok(answer.outcome.as_str().to_owned())
    }

    /// The models on offer, with the defaults the user's config asks for.
    ///
    /// # Errors
    ///
    /// Fails like every request, or when the pages never end.
    pub async fn models(&self) -> Result<Vec<Model>, Error> {
        let mut listed = Vec::new();
        let mut params = json!({});
        let mut pages = 0;
        loop {
            let page: p::ModelListResponse = self.call("model/list", Some(params)).await?;
            listed.extend(page.data);
            let Some(cursor) = page.next_cursor else {
                break;
            };
            pages += 1;
            if pages >= MAX_PAGES {
                return Err(Error::RepeatedCursor);
            }
            params = json!({ "cursor": cursor });
        }
        // An unreadable config only loses the user's defaults.
        let (config, account) = tokio::join!(
            tokio::time::timeout(CONFIG_LIMIT, self.read_config(None)),
            self.account()
        );
        let config = config.ok().and_then(Result::ok);
        let api_key = matches!(
            account.map(|answer| answer.account),
            Ok(Some(p::Account::ApiKey))
        );
        let configured = models::Configured {
            service_tier: config.as_ref().and_then(|c| c.service_tier.clone()),
            daybreak: config.as_ref().map(|c| c.raw["daybreak"] == true),
            no_cyber_access: api_key
                && config
                    .as_ref()
                    .is_none_or(|c| c.raw["features"]["api_key_cyber_access_programs"] == false),
        };
        Ok(models::map(listed, &configured))
    }

    /// The skills Codex finds for `cwd`.
    ///
    /// # Errors
    ///
    /// Fails like every request.
    pub async fn skills(&self, cwd: &str) -> Result<Vec<p::SkillMetadata>, Error> {
        self.list_skills(cwd, json!({ "cwds": [cwd] })).await
    }

    /// Like [`Self::skills`], but reads them from disk again.
    ///
    /// # Errors
    ///
    /// Fails like every request.
    pub async fn reload_skills(&self, cwd: &str) -> Result<Vec<p::SkillMetadata>, Error> {
        self.list_skills(cwd, json!({ "cwds": [cwd], "forceReload": true }))
            .await
    }

    async fn list_skills(&self, cwd: &str, params: Value) -> Result<Vec<p::SkillMetadata>, Error> {
        let mut answer: p::SkillsListResponse = self.call("skills/list", Some(params)).await?;
        if let Some(index) = answer.data.iter().position(|entry| entry.cwd == cwd) {
            return Ok(answer.data.swap_remove(index).skills);
        }
        Ok(answer
            .data
            .into_iter()
            .flat_map(|entry| entry.skills)
            .collect())
    }
}

fn device_code_hint(error: Error) -> Error {
    let Error::Request {
        method,
        code,
        message,
        data,
    } = error
    else {
        return error;
    };
    let lower = message.to_ascii_lowercase();
    let off = lower.contains("device code login is not enabled")
        || lower.contains("device code request failed with status 403")
        || lower.contains("device code request failed with status 404");
    let message = if off {
        "ChatGPT refused device code sign-in. Turn on device code sign-in for Codex in ChatGPT \
         security settings, or use an API key."
            .to_owned()
    } else {
        message
    };
    Error::Request {
        method,
        code,
        message,
        data,
    }
}

/// What happens on a connection, in order.
pub struct Events {
    incoming: mpsc::Receiver<Incoming>,
    state: Arc<State>,
    client: Weak<Shared>,
    queue: VecDeque<Received>,
    replies: VecDeque<Reply>,
    /// Checks of which commands a completed turn left alive.
    settling: JoinSet<(String, String, Option<HashSet<String>>)>,
    open: bool,
    /// Keep the server's messages as well, for [`Events::next_received`].
    tap: bool,
}

/// What [`Events::next_received`] yields.
#[derive(Debug)]
pub enum Received {
    Event(Event),
    /// A notification as the server sent it, ahead of the events made from it.
    Notification {
        method: String,
        params: Value,
    },
    /// A request from the server as it was sent, ahead of the events made from it.
    Request {
        method: String,
        params: Value,
    },
    /// The connection ended.
    Closed(Error),
}

impl Events {
    /// The next event, or `None` once the connection is closed and drained.
    ///
    /// Cancel safe: dropping the future loses neither events nor replies.
    pub async fn next(&mut self) -> Option<Event> {
        loop {
            if let Received::Event(event) = self.pop().await? {
                return Some(event);
            }
        }
    }

    /// Makes [`Events::next_received`] yield the server's own messages too, for a caller that
    /// reads more from them than the events carry.
    #[must_use]
    pub fn with_messages(mut self) -> Self {
        self.tap = true;
        self
    }

    /// The next event or server message, or `None` once the connection is closed and drained.
    /// Cancel safe like [`Events::next`].
    pub async fn next_received(&mut self) -> Option<Received> {
        self.pop().await
    }

    async fn pop(&mut self) -> Option<Received> {
        loop {
            self.send_replies().await;
            if let Some(received) = self.queue.pop_front() {
                return Some(received);
            }
            tokio::select! {
                Some(settled) = self.settling.join_next() => {
                    if let Ok((thread_id, turn_id, Some(live))) = settled {
                        self.settle(&thread_id, &turn_id, &live);
                    }
                }
                incoming = self.incoming.recv(), if self.open => match incoming {
                    Some(incoming) => self.receive(incoming),
                    None => self.open = false,
                },
                else => return None,
            }
        }
    }

    async fn send_replies(&mut self) {
        let Some(client) = self.client.upgrade() else {
            self.replies.clear();
            return;
        };
        // A reply leaves the queue only once it is on its way.
        while let Some((id, reply)) = self.replies.front() {
            let sent = match reply {
                Ok(result) => client.rpc.respond(id.clone(), result.clone()).await,
                Err((code, message)) => {
                    client
                        .rpc
                        .respond_error(id.clone(), *code, message.clone())
                        .await
                }
            };
            if sent.is_err() {
                // The connection is gone; `Closed` reports it.
                self.replies.clear();
                return;
            }
            self.replies.pop_front();
        }
    }

    fn receive(&mut self, incoming: Incoming) {
        if self.tap {
            self.queue.push_back(match &incoming {
                Incoming::Notification { method, params } => Received::Notification {
                    method: method.clone(),
                    params: params.clone(),
                },
                Incoming::Request { method, params, .. } => Received::Request {
                    method: method.clone(),
                    params: params.clone(),
                },
                Incoming::Closed(error) => Received::Closed(error.clone()),
            });
        }
        let closes_thread = matches!(
            &incoming,
            Incoming::Notification { method, .. } if method == "thread/closed"
        );
        let out = self.state.session().handle(incoming);
        if closes_thread {
            self.state.thread_closed.notify_waiters();
        }
        self.apply(out);
    }

    fn apply(&mut self, out: Output) {
        self.queue
            .extend(out.events.into_iter().map(Received::Event));
        self.replies.extend(out.replies);
        // A caller that reads the server's messages follows its commands itself.
        if let Some((thread_id, turn_id)) = out.settle
            && !self.tap
            && let Some(client) = self.client.upgrade()
        {
            let client = Codex(client);
            self.settling.spawn(async move {
                let live = tokio::time::timeout(SHORT_DEADLINE, client.live_terminals(&thread_id))
                    .await
                    .ok()
                    .and_then(Result::ok);
                (thread_id, turn_id, live)
            });
        }
    }

    /// Cancels the commands of a completed turn that no terminal is running any more.
    fn settle(&mut self, thread_id: &str, turn_id: &str, live: &HashSet<String>) {
        let mut out = Output::default();
        self.state
            .session()
            .finish_tools(&mut out, ToolStatus::Cancelled, |running| {
                running.thread_id == thread_id
                    && running.turn_id == turn_id
                    && matches!(running.call.tool, Tool::Command { .. })
                    && running
                        .process_id
                        .as_ref()
                        .is_none_or(|process| !live.contains(process))
            });
        self.apply(out);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognises_the_errors_a_load_recovers_from() {
        assert!(is_archived("session 019a is archived"));
        assert!(is_archived("Run `codex unarchive 019a` first"));
        assert!(is_closing("thread 019a-bc is closing; retry"));
        assert!(!is_closing("thread 019a is not closing"));
        assert!(supports_compaction_threshold("0.163.0"));
        assert!(supports_compaction_threshold("0.179.0"));
        assert!(!supports_compaction_threshold("0.163.0-alpha.1"));
        assert!(!supports_compaction_threshold("0.162.9"));
    }
}
