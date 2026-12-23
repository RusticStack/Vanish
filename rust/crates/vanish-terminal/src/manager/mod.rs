//! The terminal sessions of all threads. Mirrors `terminal/Manager.ts`.
//!
//! Lock order: a thread's lock, then `state`, then a history or a terminal's input. Events are
//! published while `state` is held, so a snapshot and a subscription taken together miss
//! nothing and repeat nothing.

mod host;
mod persist;
mod poll;
mod process;
mod session;
mod stream;
mod terminal;
mod write;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use tokio::sync::{Notify, OwnedMutexGuard, oneshot};
use tokio::task::{AbortHandle, JoinHandle};

pub use host::{Host, HostFuture, Options, ProviderEnvironment};
pub use stream::{MetadataStream, OutputStream, Subscription};

use self::persist::{HistoryFile, Persist};
use self::session::{Key, Session, now};
use self::stream::{MetadataSender, Subscriber};
use crate::error::TerminalError;
use crate::history::{History, neutralize_inherited};
use crate::sanitize::{MAX_CLIENT_BUFFER_BYTES, Pending};
use crate::types::{
    CloseInput, Env, Event, EventBody, OpenInput, ResizeInput, SessionInput, Snapshot, Status,
    Summary,
};

const DEFAULT_COLS: u16 = 120;
const DEFAULT_ROWS: u16 = 30;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Grid {
    cols: u16,
    rows: u16,
}

/// Where a viewer's own output left off, so a later snapshot can resend queries it never got.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Delivered {
    sequence: u64,
    /// `None` after a clear, which starts a generation the client is never told.
    generation: Option<String>,
}

#[derive(Default)]
struct Viewer {
    streams: u32,
    grid: Option<Grid>,
    answers_queries: bool,
    behind_streams: u32,
    delivered: Option<Delivered>,
}

#[derive(Default)]
struct State {
    sessions: HashMap<Key, Session>,
    /// Closed or evicted: a client resuming one of these is told so instead of reopening it.
    closed_keys: HashSet<Key>,
    /// Sessions being reopened, which must not be evicted meanwhile.
    reserved: HashSet<u64>,
    viewers: HashMap<Key, HashMap<String, Viewer>>,
    subscribers: Vec<Subscriber>,
    metadata: Vec<MetadataSender>,
    next_id: u64,
}

impl State {
    fn id(&mut self) -> u64 {
        self.next_id += 1;
        self.next_id
    }

    /// The smallest attached viewer bounds each axis, so every viewer can draw the whole grid.
    fn shared_grid(&self, key: &Key) -> Option<Grid> {
        self.viewers
            .get(key)?
            .values()
            .filter_map(|v| v.grid)
            .reduce(|a, b| Grid {
                cols: a.cols.min(b.cols),
                rows: a.rows.min(b.rows),
            })
    }
}

/// What is asked of `open`, after the provider's environment has been added.
struct Launch {
    key: Key,
    cwd: String,
    worktree_path: Option<Option<String>>,
    cols: Option<u16>,
    rows: Option<u16>,
    env: Option<Env>,
    unset: Vec<String>,
    stop_on_settle: Option<bool>,
}

struct Inner {
    options: Options,
    /// Tells a client whether it talks to the manager it knew before.
    manager_id: String,
    generations: AtomicU64,
    state: Mutex<State>,
    persist: Arc<Persist>,
    thread_locks: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    /// Wakes the subprocess poll, which sleeps while nothing runs.
    started: Arc<Notify>,
    kills: Mutex<Vec<JoinHandle<()>>>,
    poll: Mutex<Option<AbortHandle>>,
}

impl Inner {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    async fn lock_thread(&self, thread_id: &str) -> OwnedMutexGuard<()> {
        let lock = {
            let mut locks = self
                .thread_locks
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            if locks.len() > 64 {
                locks.retain(|_, lock| Arc::strong_count(lock) > 1);
            }
            Arc::clone(locks.entry(thread_id.to_owned()).or_default())
        };
        lock.lock_owned().await
    }

    fn next_generation(&self) -> String {
        let number = self.generations.fetch_add(1, Ordering::Relaxed) + 1;
        format!("{}:{number}", self.manager_id)
    }

    fn evict_inactive(&self, state: &mut State) {
        let mut inactive: Vec<(&String, &Key)> = state
            .sessions
            .iter()
            .filter(|(_, s)| {
                matches!(s.status, Status::Exited | Status::Error)
                    && !state.reserved.contains(&s.uid)
            })
            .map(|(key, s)| (&s.updated_at, key))
            .collect();
        let excess = inactive
            .len()
            .saturating_sub(self.options.max_inactive_sessions);
        if excess == 0 {
            return;
        }
        inactive.sort();
        let evicted: Vec<Key> = inactive
            .iter()
            .take(excess)
            .map(|&(_, k)| k.clone())
            .collect();
        for key in evicted {
            state.sessions.remove(&key);
            state.removed(&key);
            state.closed_keys.insert(key);
        }
    }

    fn resize_session(
        &self,
        state: &mut State,
        key: &Key,
        grid: Grid,
    ) -> Result<(), TerminalError> {
        let Some(session) = state.sessions.get_mut(key) else {
            return Ok(());
        };
        let Some(terminal) = session.running().cloned() else {
            return Ok(());
        };
        if (session.cols, session.rows) == (grid.cols, grid.rows) {
            return Ok(());
        }
        terminal
            .pty
            .resize(grid.cols, grid.rows)
            .map_err(|source| TerminalError::Resize {
                thread_id: key.0.clone(),
                terminal_id: key.1.clone(),
                pid: terminal.pty.pid(),
                cols: grid.cols,
                rows: grid.rows,
                source,
            })?;
        session.cols = grid.cols;
        session.rows = grid.rows;
        session.advance();
        // Renderers draw the PTY grid, so every size change reaches them.
        let body = EventBody::Activity {
            has_running_subprocess: session.has_running_subprocess,
            label: session.label(),
            cols: Some(grid.cols),
            rows: Some(grid.rows),
        };
        let sequence = session.sequence;
        state.publish(event(key, Some(sequence), body));
        Ok(())
    }

    fn apply_shared_grid(&self, key: &Key) {
        let mut state = self.state();
        if let Some(grid) = state.shared_grid(key)
            && let Err(error) = self.resize_session(&mut state, key, grid)
        {
            tracing::warn!(%error, "failed to resize a shared terminal");
        }
    }

    async fn valid_cwd(&self, cwd: &str) -> Result<(), TerminalError> {
        let failed = |source: std::io::Error| TerminalError::CwdStat {
            cwd: cwd.to_owned(),
            source,
        };
        let missing = || TerminalError::CwdNotFound {
            cwd: cwd.to_owned(),
        };
        let metadata = match tokio::fs::metadata(cwd).await {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                if !self.options.host.recover_cwd(cwd).await {
                    return Err(missing());
                }
                match tokio::fs::metadata(cwd).await {
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                        return Err(missing());
                    }
                    again => again.map_err(failed)?,
                }
            }
            other => other.map_err(failed)?,
        };
        if !metadata.is_dir() {
            return Err(TerminalError::CwdNotDirectory {
                cwd: cwd.to_owned(),
            });
        }
        Ok(())
    }

    async fn launch(&self, key: Key, input: OpenInput) -> Result<Launch, TerminalError> {
        let (env, unset) = match &input.provider_instance_id {
            Some(id) => {
                let provided = self
                    .options
                    .host
                    .provider_environment(id, input.env)
                    .await?;
                (provided.env, provided.unset)
            }
            None => (input.env, Vec::new()),
        };
        let mut unset: Vec<String> = unset
            .into_iter()
            .map(|name| {
                if cfg!(windows) {
                    name.to_uppercase()
                } else {
                    name
                }
            })
            .collect();
        unset.sort();
        unset.dedup();
        Ok(Launch {
            key,
            cwd: input.cwd,
            worktree_path: input.worktree_path,
            cols: input.cols,
            rows: input.rows,
            env: env.filter(|e| !e.is_empty()),
            unset,
            stop_on_settle: input.stop_on_settle,
        })
    }

    async fn open_snapshot(
        self: &Arc<Self>,
        key: Key,
        input: OpenInput,
    ) -> Result<Snapshot, TerminalError> {
        let launch = self.launch(key.clone(), input).await?;
        self.open_locked(launch).await?;
        let state = self.state();
        let lookup = || TerminalError::SessionLookup {
            thread_id: key.0.clone(),
            terminal_id: key.1.clone(),
        };
        Ok(state.sessions.get(&key).ok_or_else(lookup)?.snapshot(false))
    }

    /// Opens or updates a session. The caller holds the thread's lock.
    async fn open_locked(self: &Arc<Self>, mut launch: Launch) -> Result<(), TerminalError> {
        let lease_path = match &launch.worktree_path {
            Some(Some(path)) => path.clone(),
            _ => launch.cwd.clone(),
        };
        let lease_path: PathBuf =
            std::path::absolute(&lease_path).unwrap_or_else(|_| Path::new(&lease_path).to_owned());
        let _lease = self.options.host.workspace_lease(&lease_path).await;
        self.valid_cwd(&launch.cwd).await?;

        let key = launch.key.clone();
        let reserved = {
            let mut state = self.state();
            if let Some(grid) = state.shared_grid(&key) {
                launch.cols = Some(grid.cols);
                launch.rows = Some(grid.rows);
            }
            let uid = state.sessions.get(&key).map(|s| s.uid);
            if let Some(uid) = uid {
                state.reserved.insert(uid);
            }
            uid
        };
        let result = match reserved {
            Some(_) => self.reopen(launch).await,
            None => self.create(launch).await,
        };
        if let Some(uid) = reserved {
            let mut state = self.state();
            state.reserved.remove(&uid);
            self.evict_inactive(&mut state);
        }
        result
    }

    async fn create(self: &Arc<Self>, launch: Launch) -> Result<(), TerminalError> {
        let key = launch.key.clone();
        let lines = self.options.history_line_limit;
        let bytes = self.options.history_byte_limit;
        let inherited = self
            .persist
            .load(&key, lines, bytes)
            .await
            .map_err(|source| TerminalError::History {
                thread_id: key.0.clone(),
                terminal_id: key.1.clone(),
                source,
            })?;
        let neutral = neutralize_inherited(
            &inherited.value(),
            lines,
            bytes.min(MAX_CLIENT_BUFFER_BYTES),
        );
        drop(inherited);
        let history = Arc::new(HistoryFile::new(
            self.persist.path(&key),
            History::new(lines, bytes, &neutral),
        ));
        {
            let mut state = self.state();
            let session = Session {
                uid: state.id(),
                thread_id: key.0.clone(),
                terminal_id: key.1.clone(),
                cwd: launch.cwd,
                worktree_path: launch.worktree_path.flatten(),
                status: Status::Starting,
                history,
                generation: self.next_generation(),
                deltas: Default::default(),
                pending: Pending::default(),
                omitted: Default::default(),
                exit_code: None,
                exit_signal: None,
                updated_at: now(),
                sequence: 0,
                input_count: 0,
                cols: launch.cols.unwrap_or(DEFAULT_COLS),
                rows: launch.rows.unwrap_or(DEFAULT_ROWS),
                terminal: None,
                shell: None,
                has_running_subprocess: false,
                child_label: None,
                runtime_env: launch.env,
                unset_env: launch.unset,
                stop_on_settle: launch.stop_on_settle.unwrap_or(false),
                startup_error: None,
                quiet: None,
            };
            state.closed_keys.remove(&key);
            state.sessions.insert(key.clone(), session);
        }
        self.start(&key).await;
        Ok(())
    }

    async fn reopen(self: &Arc<Self>, launch: Launch) -> Result<(), TerminalError> {
        let key = launch.key.clone();
        let (restart, stale) = {
            let mut state = self.state();
            let Some(session) = state.sessions.get_mut(&key) else {
                return Ok(());
            };
            if let Some(stop) = launch.stop_on_settle {
                session.stop_on_settle = stop;
            }
            let worktree_path = launch
                .worktree_path
                .unwrap_or_else(|| session.worktree_path.clone());
            let restart = session.cwd != launch.cwd
                || session.runtime_env != launch.env
                || session.unset_env != launch.unset
                || session.worktree_path != worktree_path;
            let stale = restart || matches!(session.status, Status::Exited | Status::Error);
            if stale {
                session.cwd = launch.cwd;
                session.worktree_path = worktree_path;
                session.runtime_env = launch.env;
                session.unset_env = launch.unset;
            }
            (restart, stale)
        };
        if restart {
            self.stop_process(&key);
        }
        if stale {
            let history = {
                let generation = self.next_generation();
                let mut state = self.state();
                let Some(session) = state.sessions.get_mut(&key) else {
                    return Ok(());
                };
                session.history.clear();
                session.pending = Pending::default();
                session.reset_generation(generation);
                Arc::clone(&session.history)
            };
            self.persist.save(&key, history).await;
        }
        let start = {
            let mut state = self.state();
            let Some(session) = state.sessions.get_mut(&key) else {
                return Ok(());
            };
            let grid = Grid {
                cols: launch.cols.unwrap_or(session.cols),
                rows: launch.rows.unwrap_or(session.rows),
            };
            if session.terminal.is_none() {
                session.cols = grid.cols;
                session.rows = grid.rows;
                true
            } else {
                self.resize_session(&mut state, &key, grid)?;
                false
            }
        };
        if start {
            self.start(&key).await;
        }
        Ok(())
    }

    /// Stops and forgets a session. The caller holds the thread's lock.
    async fn close_session(&self, key: &Key, delete_history: bool) {
        self.stop_process(key);
        let history = self
            .state()
            .sessions
            .get(key)
            .map(|s| Arc::clone(&s.history));
        if let Some(history) = &history {
            self.options.host.terminal_processes(&key.0, &key.1, None);
            self.persist.save(key, Arc::clone(history)).await;
        }
        self.persist.flush(key).await;
        {
            let mut state = self.state();
            state.closed_keys.insert(key.clone());
            if let Some(mut session) = state.sessions.remove(key) {
                session.history.close();
                let sequence = session.advance();
                state.removed(key);
                state.publish(event(key, Some(sequence), EventBody::Closed));
            }
        }
        if delete_history {
            self.persist.delete(key).await;
        }
    }

    async fn close(&self, input: CloseInput) {
        let _thread = self.lock_thread(&input.thread_id).await;
        if let Some(terminal_id) = &input.terminal_id {
            let key = key_of(&input.thread_id, terminal_id);
            if let Some(expected) = input.expected_pid
                && self.state().sessions.get(&key).and_then(Session::pid) != Some(expected)
            {
                return;
            }
            self.close_session(&key, input.delete_history).await;
            return;
        }
        for key in self.thread_keys(&input.thread_id) {
            self.close_session(&key, false).await;
        }
        if input.delete_history {
            // Evicted terminals may still have a save waiting.
            self.persist.flush_where(|k| k.0 == input.thread_id).await;
            self.persist.delete_thread(&input.thread_id).await;
        }
    }

    fn thread_keys(&self, thread_id: &str) -> Vec<Key> {
        self.state()
            .sessions
            .keys()
            .filter(|k| k.0 == thread_id)
            .cloned()
            .collect()
    }
}

/// Waits for work that goes on when the caller is dropped, so no session is left half made.
async fn joined<T>(task: JoinHandle<T>) -> T {
    match task.await {
        Ok(value) => value,
        Err(error) => match error.try_into_panic() {
            Ok(panic) => std::panic::resume_unwind(panic),
            // Cancelled only when the runtime is going away.
            Err(_) => std::future::pending().await,
        },
    }
}

fn event(key: &Key, sequence: Option<u64>, body: EventBody) -> Event {
    Event {
        thread_id: key.0.clone(),
        terminal_id: key.1.clone(),
        sequence,
        body,
    }
}

fn key_of(thread_id: &str, terminal_id: &str) -> Key {
    (thread_id.to_owned(), terminal_id.to_owned())
}

fn random_id() -> String {
    let mut bytes = [0; 16];
    let _ = getrandom::fill(&mut bytes);
    format!("{:032x}", u128::from_le_bytes(bytes))
}

/// The terminal service. Cloning shares it. Call `shutdown` before dropping the last clone.
#[derive(Clone)]
pub struct TerminalManager {
    inner: Arc<Inner>,
}

impl TerminalManager {
    /// Must be called inside a Tokio runtime.
    pub fn start(options: Options) -> std::io::Result<Self> {
        std::fs::create_dir_all(&options.logs_dir)?;
        let inner = Arc::new(Inner {
            persist: Arc::new(Persist::new(options.logs_dir.clone())),
            options,
            manager_id: random_id(),
            generations: AtomicU64::new(0),
            state: Mutex::default(),
            thread_locks: Mutex::default(),
            started: Arc::default(),
            kills: Mutex::default(),
            poll: Mutex::default(),
        });
        let poll = tokio::spawn(poll::run(Arc::downgrade(&inner))).abort_handle();
        *inner.poll.lock().unwrap_or_else(PoisonError::into_inner) = Some(poll);
        Ok(Self { inner })
    }

    pub fn manager_id(&self) -> &str {
        &self.inner.manager_id
    }

    /// Opens the terminal, or updates and restarts one whose folder or environment changed.
    pub async fn open(&self, input: OpenInput) -> Result<Snapshot, TerminalError> {
        self.open_detached(input, false).await
    }

    /// As `open`, but a caller that goes away gets the terminal closed again, before another
    /// open can reuse it.
    pub async fn open_closing_on_cancel(
        &self,
        input: OpenInput,
    ) -> Result<Snapshot, TerminalError> {
        self.open_detached(input, true).await
    }

    async fn open_detached(
        &self,
        input: OpenInput,
        close_on_cancel: bool,
    ) -> Result<Snapshot, TerminalError> {
        let inner = Arc::clone(&self.inner);
        let (reply, result) = oneshot::channel();
        let task = async move {
            let _thread = inner.lock_thread(&input.thread_id).await;
            let key = key_of(&input.thread_id, &input.terminal_id);
            let opened = inner.open_snapshot(key.clone(), input).await;
            if reply.send(opened).is_err() && close_on_cancel {
                inner.close_session(&key, false).await;
            }
        };
        joined(tokio::spawn(task)).await;
        match result.await {
            Ok(opened) => opened,
            // The task only ends without an answer when the runtime is going away.
            Err(_) => std::future::pending().await,
        }
    }

    /// The configured shell of a running terminal.
    pub fn shell(&self, input: &SessionInput) -> Result<String, TerminalError> {
        let state = self.inner.state();
        let session = state
            .sessions
            .get(&key_of(&input.thread_id, &input.terminal_id))
            .ok_or_else(|| TerminalError::lookup(input))?;
        session
            .running()
            .and(session.shell.clone())
            .ok_or_else(|| TerminalError::not_running(input))
    }

    /// Resizes the terminal. Attached viewers own the size: a viewer's call moves the shared
    /// grid, and others are ignored while there is one.
    pub async fn resize(
        &self,
        input: ResizeInput,
        viewer_id: Option<&str>,
    ) -> Result<(), TerminalError> {
        let _thread = self.inner.lock_thread(&input.thread_id).await;
        let key = key_of(&input.thread_id, &input.terminal_id);
        let grid = Grid {
            cols: input.cols,
            rows: input.rows,
        };
        let mut state = self.inner.state();
        let viewer = viewer_id.and_then(|id| state.viewers.get_mut(&key)?.get_mut(id));
        if let Some(viewer) = viewer {
            viewer.grid = Some(grid);
            drop(state);
            self.inner.apply_shared_grid(&key);
            return Ok(());
        }
        if state.shared_grid(&key).is_some() {
            return Ok(());
        }
        self.inner.resize_session(&mut state, &key, grid)
    }

    /// Empties the history; the process goes on.
    pub async fn clear(&self, input: SessionInput) -> Result<(), TerminalError> {
        let _thread = self.inner.lock_thread(&input.thread_id).await;
        let key = key_of(&input.thread_id, &input.terminal_id);
        let history = {
            let generation = self.inner.next_generation();
            let mut state = self.inner.state();
            let session = state
                .sessions
                .get_mut(&key)
                .ok_or_else(|| TerminalError::lookup(&input))?;
            // Controls embedded in an unfinished CSI have already run before the clear.
            session.pending.drop_executed_controls();
            session.history.clear();
            let sequence = session.advance();
            session.reset_generation(generation);
            let replay = session.pending.replay().into_owned();
            let history = Arc::clone(&session.history);
            let body = EventBody::Cleared {
                pending_control_sequence: (!replay.is_empty()).then_some(replay),
            };
            state.publish(event(&key, Some(sequence), body));
            history
        };
        self.inner.persist.save(&key, history).await;
        Ok(())
    }

    pub async fn close(&self, input: CloseInput) {
        let inner = Arc::clone(&self.inner);
        joined(tokio::spawn(async move { inner.close(input).await })).await;
    }
    /// Every session, the most recently changed first.
    pub fn list_metadata(&self) -> Vec<Summary> {
        let mut terminals: Vec<Summary> = self
            .inner
            .state()
            .sessions
            .values()
            .map(Session::summary)
            .collect();
        terminals.sort_by(|a, b| {
            (&b.updated_at, &a.thread_id, &a.terminal_id).cmp(&(
                &a.updated_at,
                &b.thread_id,
                &b.terminal_id,
            ))
        });
        terminals
    }

    /// Ends every process and saves every history.
    pub async fn shutdown(&self) {
        let inner = &self.inner;
        if let Some(poll) = inner
            .poll
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
        {
            poll.abort();
        }
        let sessions = {
            let mut state = inner.state();
            state.subscribers.clear();
            state.metadata.clear();
            std::mem::take(&mut state.sessions)
        };
        for (key, mut session) in sessions {
            if let Some(terminal) = session.detach() {
                inner.escalate(terminal);
            }
            inner.persist.save(&key, session.history).await;
        }
        let kills =
            std::mem::take(&mut *inner.kills.lock().unwrap_or_else(PoisonError::into_inner));
        for kill in kills {
            let _ = kill.await;
        }
        inner.persist.flush_where(|_| true).await;
    }
}
