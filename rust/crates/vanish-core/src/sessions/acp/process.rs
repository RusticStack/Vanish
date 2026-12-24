//! The task that owns a session's state and its agent. The session reaches the state by sending
//! it closures; whoever needs an answer of the agent waits for it outside.

use std::sync::Arc;

use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinSet;
use tokio::time::Instant;

use super::state::{Job, State};

/// Session calls waiting for the state.
const JOBS: usize = 64;
/// Updates held for a slow reader before the agent's messages are no longer read.
const MAX_BACKLOG: usize = 1024;

/// The session is over.
#[derive(Debug, Clone, Copy, thiserror::Error)]
#[error("The provider session is closed.")]
pub(super) struct Closed;

pub(super) struct Handle {
    jobs: mpsc::Sender<Job>,
    /// Held by what starts a turn or another agent process: one at a time.
    pub switch: tokio::sync::Mutex<()>,
}

impl Handle {
    pub(super) fn start(state: State) -> Arc<Self> {
        let (jobs, inbox) = mpsc::channel(JOBS);
        tokio::spawn(run(state, inbox));
        Arc::new(Self {
            jobs,
            switch: tokio::sync::Mutex::new(()),
        })
    }

    /// Runs `job` on the state and returns what it gives.
    pub(super) async fn with<R: Send + 'static>(
        &self,
        job: impl FnOnce(&mut State) -> R + Send + 'static,
    ) -> Result<R, Closed> {
        let (reply, answer) = oneshot::channel();
        self.jobs
            .send(Box::new(move |state| {
                // The caller may have been dropped; the job still ran.
                let _ = reply.send(job(state));
            }))
            .await
            .map_err(|_| Closed)?;
        answer.await.map_err(|_| Closed)
    }

    /// Returns once the task has ended, and with it the agent.
    pub(super) async fn closed(&self) {
        self.jobs.closed().await;
    }
}

/// Dropping every handle ends the session as well.
async fn run(mut state: State, mut inbox: mpsc::Receiver<Job>) {
    let mut tasks: JoinSet<Job> = JoinSet::new();
    loop {
        state.flush();
        for task in state.take_spawned() {
            tasks.spawn(task);
        }
        if state.finished() {
            break;
        }
        let deadline = state.next_deadline();
        let read = state.has_agent() && state.backlog() < MAX_BACKLOG;
        tokio::select! {
            job = inbox.recv() => match job {
                Some(job) => job(&mut state),
                None => break,
            },
            incoming = state.next(), if read => state.receive(incoming),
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
    if let Some(agent) = state.take_agent() {
        agent.stop().await;
    }
    // Programs that were being stopped before are gone too when this returns.
    while tasks.join_next().await.is_some() {}
}
