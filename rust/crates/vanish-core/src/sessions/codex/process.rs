//! One `codex app-server` and the task that owns everything known about it. Sessions reach
//! the state by sending it closures; requests to Codex are made by whoever needs the answer.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinSet;
use tokio::time::Instant;
use vanish_codex::{Codex, Events, Received};

use super::Shared;
use super::state::{Job, State};

/// Session calls waiting for the state.
const JOBS: usize = 64;
/// Updates held for slow readers before Codex's messages are no longer read.
const MAX_BACKLOG: usize = 1024;

/// The process has ended; a new one is needed.
#[derive(Debug, Clone, Copy, thiserror::Error)]
#[error("The Codex app-server has stopped.")]
pub(super) struct Gone;

pub(super) struct Process {
    /// Taken when the process is closed: dropping the last clone ends the program.
    codex: Mutex<Option<Codex>>,
    jobs: mpsc::Sender<Job>,
    /// Sessions being opened: the process stays for them.
    pub opening: AtomicUsize,
    /// `thread/resume` requests Codex has not answered.
    resumes: AtomicUsize,
}

/// A `thread/resume` under way. Codex answers `thread/name/set` only after every one of them,
/// and queues the thread's later requests behind it, so renames wait until the last has ended.
pub(super) struct Resuming(Arc<Process>);

impl Drop for Resuming {
    fn drop(&mut self) {
        if self.0.resumes.fetch_sub(1, Ordering::SeqCst) == 1 {
            // A rename left behind by a full queue goes with the thread's next turn.
            let _ = self.0.jobs.try_send(Box::new(State::send_deferred_names));
        }
    }
}

impl Process {
    pub(super) async fn start(shared: &Arc<Shared>) -> Result<Arc<Self>, vanish_codex::Error> {
        let (codex, events) = shared.host.connect(&shared.config.launch).await?;
        // Vanish's server asks only when a person has to answer.
        codex.always_ask(&[
            super::config::VANISH_SERVER,
            super::config::VANISH_DIRECT_SERVER,
        ]);
        let (jobs, inbox) = mpsc::channel(JOBS);
        let process = Arc::new(Self {
            codex: Mutex::new(Some(codex.clone())),
            jobs,
            opening: AtomicUsize::new(0),
            resumes: AtomicUsize::new(0),
        });
        let state = State::new(Arc::clone(shared), codex, Arc::downgrade(&process));
        tokio::spawn(run(state, events.with_messages(), inbox));
        Ok(process)
    }

    pub(super) fn codex(&self) -> Result<Codex, Gone> {
        self.codex
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
            .ok_or(Gone)
    }

    /// Marks a `thread/resume` as under way until the guard is dropped.
    pub(super) fn resuming(self: &Arc<Self>) -> Resuming {
        self.resumes.fetch_add(1, Ordering::SeqCst);
        Resuming(Arc::clone(self))
    }

    pub(super) fn is_resuming(&self) -> bool {
        self.resumes.load(Ordering::SeqCst) > 0
    }

    pub(super) fn close(&self) {
        self.codex
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
    }

    pub(super) fn is_gone(&self) -> bool {
        self.jobs.is_closed() || self.codex().is_err()
    }

    /// Runs `job` on the state and returns what it gives.
    pub(super) async fn with<R: Send + 'static>(
        &self,
        job: impl FnOnce(&mut State) -> R + Send + 'static,
    ) -> Result<R, Gone> {
        let (reply, answer) = oneshot::channel();
        self.jobs
            .send(Box::new(move |state| {
                // The caller may have been dropped; the job still ran.
                let _ = reply.send(job(state));
            }))
            .await
            .map_err(|_| Gone)?;
        answer.await.map_err(|_| Gone)
    }
}

async fn run(mut state: State, mut events: Events, mut inbox: mpsc::Receiver<Job>) {
    let mut tasks: JoinSet<Job> = JoinSet::new();
    let mut open = true;
    loop {
        state.flush();
        for task in state.take_spawned() {
            tasks.spawn(task);
        }
        if state.finished() {
            break;
        }
        let deadline = state.next_deadline();
        let read = open && state.backlog() < MAX_BACKLOG;
        tokio::select! {
            job = inbox.recv() => match job {
                Some(job) => job(&mut state),
                None => break,
            },
            received = events.next_received(), if read => match received {
                Some(Received::Closed(error)) => state.closed(Some(&error)),
                Some(received) => state.receive(received),
                None => {
                    open = false;
                    state.closed(None);
                }
            },
            Some(done) = tasks.join_next() => {
                if let Ok(job) = done {
                    job(&mut state);
                }
            }
            () = tokio::time::sleep_until(deadline.unwrap_or_else(Instant::now)), if deadline.is_some() => {
                state.on_timer(Instant::now());
            }
        }
    }
    state.shut_down();
}
