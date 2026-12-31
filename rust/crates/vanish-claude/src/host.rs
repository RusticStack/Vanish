//! The one worker process shared by all sessions: started on demand, stopped when idle,
//! replaced after a crash.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::Duration;

use serde::Deserialize;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::{ChildStdout, Command};
use tokio::sync::{mpsc, oneshot};
use vanish_terminal::process::{Branch, Members, OwnedChild};

use crate::runtime;

/// Bytes of one session's messages and stderr that may be on their way or waiting here unread,
/// plus one line. The session hands this credit back as it takes them.
pub(crate) const CREDIT: usize = 1024 * 1024;
/// What the worker holds back for a session without credit before it gives the session up.
const BACKLOG_BYTES: u64 = 32 * 1024 * 1024;
const WRITE_QUEUE: usize = 64;
/// Largest line accepted from the worker; attachments are capped well below this.
const MAX_LINE_BYTES: u64 = 64 * 1024 * 1024;
const STDERR_TAIL_BYTES: usize = 4 * 1024;
/// How long what a `claude` started gets to end by itself after it, such as its MCP servers.
const CHILDREN_END_WITHIN: Duration = Duration::from_secs(2);
const CALL_TIMEOUT: Duration = Duration::from_secs(90);

#[derive(Debug, Clone)]
pub struct WorkerConfig {
    /// The JavaScript runtime, `node`.
    pub runtime: PathBuf,
    /// Arguments before the script.
    pub runtime_args: Vec<OsString>,
    /// `worker/worker.mjs`, with its `node_modules` beside it.
    pub script: PathBuf,
    /// How long the worker may stay without sessions before it is stopped.
    pub idle_timeout: Duration,
}

impl WorkerConfig {
    /// The worker and its Node.js in the folder `claude` beside this program, as
    /// `worker/ship.mjs` makes it. A package can have them as `claude.tar.zst` instead, which is
    /// unpacked below `data` when they are needed. A development build without both runs the
    /// worker of the source tree with the `node` on `PATH`.
    ///
    /// # Errors
    ///
    /// When the system does not say where this program is.
    pub fn installed(idle_timeout: Duration, data: &Path) -> io::Result<Self> {
        let program = std::env::current_exe()?;
        let name = format!("node{}", std::env::consts::EXE_SUFFIX);
        let mut folder = program.with_file_name("claude");
        let mut packed = None;
        if !folder.join(&name).is_file() {
            packed = runtime::unpacked(&program, data);
        }
        let is_packed = packed.is_some();
        folder = packed.unwrap_or(folder);
        let mut runtime = folder.join(&name);
        if cfg!(debug_assertions) && !is_packed && !runtime.is_file() {
            folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("worker");
            // This program's `PATH`: that of an account need not have it.
            let path = std::env::var_os("PATH").unwrap_or_default();
            runtime = std::env::split_paths(&path)
                .map(|folder| folder.join(&name))
                .find(|node| node.is_file())
                .unwrap_or_else(|| name.clone().into());
        }
        Ok(Self {
            runtime,
            runtime_args: Vec::new(),
            script: folder.join("worker.mjs"),
            idle_timeout,
        })
    }
}

/// Why the worker could not serve a request.
#[derive(Debug, thiserror::Error)]
pub enum HostError {
    #[error("could not start the Claude worker with {runtime}: {source}")]
    Spawn { runtime: PathBuf, source: io::Error },
    #[error("What Claude needs to run in Vanish is not on this computer yet.")]
    NotInstalled,
    #[error(
        "Claude cannot run in Vanish on this computer. Anthropic's Agent SDK runs in Node.js, and \
         Node.js needs the glibc library, which this Linux does not have (Alpine, for example). \
         Codex and Antigravity work here."
    )]
    NoGlibc,
    #[error("the Claude worker stopped: {0}")]
    WorkerExited(String),
    #[error("Claude did not answer within {} seconds", CALL_TIMEOUT.as_secs())]
    Timeout,
    #[error("{0}")]
    Sdk(String),
}

/// A line from the worker.
#[derive(Debug, Deserialize)]
#[serde(tag = "ev", rename_all = "camelCase")]
pub(crate) enum Frame {
    Message {
        session: u64,
        message: Value,
    },
    Ask {
        session: u64,
        id: u64,
        kind: String,
        payload: Value,
    },
    Cancel {
        session: u64,
        id: u64,
    },
    Stderr {
        session: u64,
        data: String,
    },
    End {
        session: u64,
        error: Option<String>,
    },
    Result {
        id: u64,
        value: Option<Value>,
        error: Option<String>,
    },
    /// The worker started a program, for a session or for a call without one.
    Started {
        pid: u32,
        session: Option<u64>,
    },
    /// A program of the worker ended.
    Exited {
        pid: u32,
    },
}

impl Frame {
    fn session(&self) -> Option<u64> {
        match *self {
            Self::Message { session, .. }
            | Self::Ask { session, .. }
            | Self::Cancel { session, .. }
            | Self::Stderr { session, .. }
            | Self::End { session, .. } => Some(session),
            Self::Result { .. } | Self::Started { .. } | Self::Exited { .. } => None,
        }
    }
}

type Reply = oneshot::Sender<Result<Value, HostError>>;

#[derive(Default)]
struct Routes {
    /// Unbounded so the reader never waits for one session; [`CREDIT`] bounds what can queue.
    sessions: HashMap<u64, (u64, mpsc::UnboundedSender<Inbound>)>,
    calls: HashMap<u64, (u64, Reply)>,
    /// The processes of each session's `claude`.
    programs: HashMap<u64, (u32, Option<Members>)>,
    /// Bumped by every use, so an idle timer knows whether it is stale.
    activity: u64,
}

struct Worker {
    tx: mpsc::Sender<String>,
    generation: u64,
}

struct Inner {
    config: WorkerConfig,
    /// Replaces the worker's inherited environment.
    env: Option<BTreeMap<String, String>>,
    worker: tokio::sync::Mutex<Option<Worker>>,
    routes: Arc<Mutex<Routes>>,
    next_id: AtomicU64,
}

/// Handle to the worker. Cloning is cheap; the worker stops when the last clone and session
/// are dropped.
#[derive(Clone)]
pub struct Claude {
    inner: Arc<Inner>,
}

/// Whether the loader is there that Node.js names; without it the system says that Node.js itself
/// is missing.
fn has_glibc() -> bool {
    let loader = if cfg!(target_arch = "aarch64") {
        "/lib/ld-linux-aarch64.so.1"
    } else {
        "/lib64/ld-linux-x86-64.so.2"
    };
    !cfg!(target_os = "linux") || Path::new(loader).exists()
}

fn lock(routes: &Mutex<Routes>) -> MutexGuard<'_, Routes> {
    // The maps stay consistent across a panic: every change is a single insert or remove.
    routes.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A frame on its way to one session.
pub(crate) struct Inbound {
    pub(crate) frame: Frame,
    /// The credit it used up.
    pub(crate) cost: usize,
}

pub(crate) struct Link {
    pub(crate) id: u64,
    pub(crate) tx: mpsc::Sender<String>,
    pub(crate) rx: mpsc::UnboundedReceiver<Inbound>,
}

impl Claude {
    #[must_use]
    pub fn new(config: WorkerConfig) -> Self {
        Self::build(config, None)
    }

    /// Node used by the SDK when the selected CLI is a JavaScript file.
    #[must_use]
    pub fn runtime(&self) -> &Path {
        &self.inner.config.runtime
    }

    /// A separate worker with its own environment, stopped when dropped.
    pub(crate) fn with_environment(&self, env: BTreeMap<String, String>) -> Self {
        Self::build(self.inner.config.clone(), Some(env))
    }

    fn build(config: WorkerConfig, env: Option<BTreeMap<String, String>>) -> Self {
        Self {
            inner: Arc::new(Inner {
                config,
                env,
                worker: tokio::sync::Mutex::new(None),
                routes: Arc::default(),
                next_id: AtomicU64::new(1),
            }),
        }
    }

    pub async fn is_running(&self) -> bool {
        self.inner
            .worker
            .lock()
            .await
            .as_ref()
            .is_some_and(|w| !w.tx.is_closed())
    }

    fn next_id(&self) -> u64 {
        self.inner.next_id.fetch_add(1, Ordering::Relaxed)
    }

    /// Registers a session with a running worker and sends its opening frame.
    pub(crate) async fn attach(&self, mut open: Value) -> Result<Link, HostError> {
        let id = self.next_id();
        open["session"] = json!(id);
        open["credit"] = json!(CREDIT);
        open["backlogBytes"] = json!(BACKLOG_BYTES);
        open["lineBytes"] = json!(MAX_LINE_BYTES);
        let (events, rx) = mpsc::unbounded_channel();
        let tx = {
            let mut worker = self.inner.worker.lock().await;
            let running = self.running(&mut worker).await?;
            let mut routes = lock(&self.inner.routes);
            routes.activity += 1;
            routes.sessions.insert(id, (running.generation, events));
            running.tx.clone()
        };
        if tx.send(open.to_string()).await.is_err() {
            self.detach(id);
            return Err(HostError::WorkerExited("it closed its input".into()));
        }
        Ok(Link { id, tx, rx })
    }

    /// Forgets a session and arms the idle timer.
    pub(crate) fn detach(&self, session: u64) {
        {
            let mut routes = lock(&self.inner.routes);
            routes.sessions.remove(&session);
            routes.programs.remove(&session);
        }
        self.arm_idle_timer();
    }

    pub(crate) fn processes(&self, session: u64) -> Option<Vec<u32>> {
        let routes = lock(&self.inner.routes);
        let Some((_, members)) = routes.programs.get(&session) else {
            return Some(Vec::new());
        };
        members.as_ref()?.pids()
    }

    /// Sends one call and returns the receiver of its result.
    pub(crate) async fn start_call(
        &self,
        session: Option<u64>,
        method: &str,
        args: Value,
    ) -> Result<oneshot::Receiver<Result<Value, HostError>>, HostError> {
        let id = self.next_id();
        let (reply, result) = oneshot::channel();
        let tx = {
            let mut worker = self.inner.worker.lock().await;
            let running = self.running(&mut worker).await?;
            let mut routes = lock(&self.inner.routes);
            routes.activity += 1;
            routes.calls.insert(id, (running.generation, reply));
            running.tx.clone()
        };
        let mut frame = json!({ "op": "call", "id": id, "method": method, "args": args });
        if let Some(session) = session {
            frame["session"] = json!(session);
        }
        if tx.send(frame.to_string()).await.is_err() {
            lock(&self.inner.routes).calls.remove(&id);
            return Err(HostError::WorkerExited("it closed its input".into()));
        }
        Ok(result)
    }

    /// Calls a function the SDK module exports, such as `forkSession`.
    pub(crate) async fn call_sdk(&self, method: &str, args: Value) -> Result<Value, HostError> {
        let result = self.start_call(None, method, args).await?;
        let value = finish_call(tokio::time::timeout(CALL_TIMEOUT, result).await);
        self.arm_idle_timer();
        value
    }

    pub(crate) fn call_timeout() -> Duration {
        CALL_TIMEOUT
    }

    async fn running<'a>(&self, slot: &'a mut Option<Worker>) -> Result<&'a Worker, HostError> {
        if slot.as_ref().is_some_and(|w| w.tx.is_closed()) {
            *slot = None;
        }
        match slot {
            Some(worker) => Ok(worker),
            None => {
                self.unpack().await?;
                Ok(slot.insert(self.spawn()?))
            }
        }
    }

    async fn unpack(&self) -> Result<(), HostError> {
        let runtime = self.inner.config.runtime.clone();
        if !runtime.is_absolute() || runtime.exists() || !has_glibc() {
            return Ok(());
        }
        let node = runtime.clone();
        let unpacking = tokio::task::spawn_blocking(move || match node.parent() {
            Some(folder) => runtime::unpack_once(&std::env::current_exe()?, folder),
            None => Ok(()),
        });
        let done = unpacking.await.map_err(io::Error::other);
        done.flatten()
            .map_err(|source| HostError::Spawn { runtime, source })
    }

    fn spawn(&self) -> Result<Worker, HostError> {
        let config = &self.inner.config;
        let mut command = Command::new(&config.runtime);
        command
            .args(&config.runtime_args)
            .arg(&config.script)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        hide_console(&mut command);
        if let Some(env) = &self.inner.env {
            command.env_clear().envs(env);
        }
        let spawn_error = |source: io::Error| {
            if source.kind() == io::ErrorKind::NotFound && config.runtime.is_absolute() {
                if !has_glibc() {
                    return HostError::NoGlibc;
                }
                if !config.runtime.exists() {
                    return HostError::NotInstalled;
                }
            }
            HostError::Spawn {
                runtime: config.runtime.clone(),
                source,
            }
        };
        let mut worker = OwnedChild::spawn(&mut command).map_err(spawn_error)?;
        let child = &mut worker.child;
        let (Some(mut stdin), Some(stdout), Some(stderr)) =
            (child.stdin.take(), child.stdout.take(), child.stderr.take())
        else {
            return Err(spawn_error(io::Error::other(
                "the worker has no stdio pipes",
            )));
        };
        let generation = self.next_id();
        let (tx, mut lines) = mpsc::channel::<String>(WRITE_QUEUE);
        tokio::spawn(async move {
            while let Some(mut line) = lines.recv().await {
                line.push('\n');
                if stdin.write_all(line.as_bytes()).await.is_err() {
                    break;
                }
            }
            // Dropping stdin tells the worker to close its sessions and exit.
        });
        let tail = tokio::spawn(stderr_tail(stderr));
        tokio::spawn(read(
            worker,
            stdout,
            tail,
            generation,
            Arc::clone(&self.inner.routes),
            Arc::downgrade(&self.inner),
        ));
        Ok(Worker { tx, generation })
    }

    fn arm_idle_timer(&self) {
        let activity = {
            let mut routes = lock(&self.inner.routes);
            if !routes.sessions.is_empty() || !routes.calls.is_empty() {
                return;
            }
            routes.activity += 1;
            routes.activity
        };
        let inner = Arc::downgrade(&self.inner);
        let timeout = self.inner.config.idle_timeout;
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            runtime.spawn(async move {
                tokio::time::sleep(timeout).await;
                let Some(inner) = Weak::upgrade(&inner) else {
                    return;
                };
                let mut worker = inner.worker.lock().await;
                if lock(&inner.routes).activity == activity {
                    *worker = None;
                }
            });
        }
    }
}

impl std::fmt::Debug for Claude {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Claude")
            .field("config", &self.inner.config)
            .finish_non_exhaustive()
    }
}

pub(crate) fn finish_call(
    outcome: Result<
        Result<Result<Value, HostError>, oneshot::error::RecvError>,
        tokio::time::error::Elapsed,
    >,
) -> Result<Value, HostError> {
    match outcome {
        Ok(Ok(result)) => result,
        Ok(Err(_)) => Err(HostError::WorkerExited("it dropped the call".into())),
        Err(_) => Err(HostError::Timeout),
    }
}

#[cfg(windows)]
pub(crate) fn hide_console(command: &mut Command) {
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    command.creation_flags(CREATE_NO_WINDOW);
}

#[cfg(not(windows))]
pub(crate) fn hide_console(_command: &mut Command) {}

/// Logs what the worker itself complains about and keeps the end of it for a crash report.
async fn stderr_tail(mut stderr: impl AsyncRead + Unpin) -> String {
    let mut tail = VecDeque::with_capacity(STDERR_TAIL_BYTES);
    let mut buffer = [0_u8; 1024];
    while let Ok(read @ 1..) = stderr.read(&mut buffer).await {
        tracing::warn!(target: "claude_worker", "{}", String::from_utf8_lossy(&buffer[..read]).trim_end());
        tail.extend(&buffer[..read]);
        let excess = tail.len().saturating_sub(STDERR_TAIL_BYTES);
        tail.drain(..excess);
    }
    String::from_utf8_lossy(tail.make_contiguous())
        .trim()
        .to_owned()
}

/// Routes the worker's lines until it exits, then fails everything that waited on it.
async fn read(
    mut worker: OwnedChild,
    stdout: ChildStdout,
    tail: tokio::task::JoinHandle<String>,
    generation: u64,
    routes: Arc<Mutex<Routes>>,
    inner: Weak<Inner>,
) {
    let mut reader = BufReader::new(stdout);
    let mut line = Vec::new();
    // A program of the worker is one session's, and what it started ends with it.
    let mut programs: HashMap<u32, Branch> = HashMap::new();
    loop {
        line.clear();
        match (&mut reader)
            .take(MAX_LINE_BYTES)
            .read_until(b'\n', &mut line)
            .await
        {
            Ok(0) | Err(_) => break,
            Ok(_) if !line.ends_with(b"\n") => break,
            Ok(_) => {}
        }
        let frame: Frame = match serde_json::from_slice(&line) {
            Ok(frame) => frame,
            Err(error) => {
                tracing::warn!(%error, "skipped an unreadable line from the Claude worker");
                continue;
            }
        };
        match frame {
            Frame::Started { pid, session } => {
                let program = worker.branch(pid);
                if let Some(session) = session {
                    let mut routes = lock(&routes);
                    if routes.sessions.contains_key(&session) {
                        #[cfg(windows)]
                        let members = program.as_ref().map(Branch::members);
                        #[cfg(unix)]
                        let members = Some(Members::launched(pid));
                        routes.programs.insert(session, (pid, members));
                    }
                }
                if let Some(program) = program {
                    programs.insert(pid, program);
                }
                continue;
            }
            Frame::Exited { pid } => {
                if let Some(program) = programs.remove(&pid) {
                    tokio::spawn(async move {
                        tokio::time::sleep(CHILDREN_END_WITHIN).await;
                        drop(program);
                    });
                } else {
                    lock(&routes)
                        .programs
                        .retain(|_, (running, _)| *running != pid);
                }
                continue;
            }
            _ => {}
        }
        if let Frame::Result { id, value, error } = frame {
            if let Some((_, reply)) = lock(&routes).calls.remove(&id) {
                let result = match error {
                    Some(error) => Err(HostError::Sdk(error)),
                    None => Ok(value.unwrap_or(Value::Null)),
                };
                // The caller may have given up.
                let _ = reply.send(result);
            }
            continue;
        }
        let route = frame.session().and_then(|session| {
            lock(&routes)
                .sessions
                .get(&session)
                .map(|(_, tx)| tx.clone())
        });
        if let Some(route) = route {
            let cost = match frame {
                Frame::Message { .. } | Frame::Stderr { .. } => line.len(),
                _ => 0,
            };
            // A dropped session just discards.
            let _ = route.send(Inbound { frame, cost });
        }
    }
    let _ = worker.child.start_kill();
    let status = worker
        .child
        .wait()
        .await
        .map_or_else(|e| e.to_string(), |s| s.to_string());
    drop(worker);
    let tail = tail.await.unwrap_or_default();
    let reason = if tail.is_empty() {
        status
    } else {
        format!("{status}: {tail}")
    };
    if let Some(inner) = inner.upgrade() {
        let mut worker = inner.worker.lock().await;
        if worker.as_ref().is_some_and(|w| w.generation == generation) {
            *worker = None;
        }
    }
    let (sessions, calls) = {
        let mut routes = lock(&routes);
        let sessions: Vec<_> = routes
            .sessions
            .extract_if(|_, (g, _)| *g == generation)
            .collect();
        let calls: Vec<_> = routes
            .calls
            .extract_if(|_, (g, _)| *g == generation)
            .collect();
        (sessions, calls)
    };
    for (session, (_, tx)) in sessions {
        let error = Some(format!("the Claude worker stopped: {reason}"));
        let frame = Frame::End { session, error };
        let _ = tx.send(Inbound { frame, cost: 0 });
    }
    for (_, (_, reply)) in calls {
        let _ = reply.send(Err(HostError::WorkerExited(reason.clone())));
    }
}
