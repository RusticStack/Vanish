//! Agent steps of workflows: a step's turn is an ordinary turn of a chat that was asked for a
//! result.

use std::fmt::Write as _;
use std::time::Duration;

use sha2::{Digest as _, Sha256};
use vanish_contracts::{
    CommandId, MessageId, OrchestrationV2Actor, OrchestrationV2CreationSource, OrchestrationV2Run,
    OrchestrationV2RunStatus as RunStatus, RunId, ThreadId,
};
use vanish_core::model::{ReceiptStatus, Rejection};
use vanish_core::recovery::end_before_cut;
use vanish_core::store::reads;
use vanish_core::threads::{Interrupt, Send, SendMode, ThreadError, Threads, Wait};
use vanish_workflows::host::{AgentEnd, AgentLaunch, AgentStart, AgentTurn, HostError};

use super::steps_elsewhere::{There, Waited};
use super::turns::{LOOK, failure_of};

/// Thread, message and command ids come from the step's key, so a start that is asked for again
/// after a crash finds the turn it already started.
pub(super) fn id_of(key: &str) -> String {
    let mut id = "workflow:".to_owned();
    for byte in Sha256::digest(key.as_bytes()) {
        let _ = write!(id, "{byte:02x}");
    }
    id
}

fn failed(what: &str, error: impl std::fmt::Display) -> HostError {
    HostError::Failed(format!("{what}: {error}"))
}

/// Sends the step's brief into a chat that exists.
pub(super) async fn go_on(
    threads: &Threads,
    thread_id: ThreadId,
    start: AgentStart,
) -> Result<AgentTurn, HostError> {
    let sending = "Could not send to the thread";
    let id = id_of(&start.key);
    let output_schema = start.returns.map(serde_json::from_value).transpose();
    let sent = threads
        .send(Send {
            thread_id: thread_id.clone(),
            command_id: CommandId::new(id.as_str()).map_err(|error| failed(sending, error))?,
            message_id: MessageId::new(id).map_err(|error| failed(sending, error))?,
            text: start.brief,
            attachments: Vec::new(),
            mode: SendMode::Queue,
            model_selection: None,
            fresh_context: false,
            output_schema: output_schema.map_err(|error| failed(sending, error))?,
            scheduled_task_id: None,
            sender_thread_id: None,
            linked_sender: None,
            created_by: OrchestrationV2Actor::System,
            creation_source: OrchestrationV2CreationSource::Server,
        })
        .await
        .map_err(|error| match error {
            ThreadError::NotFound { .. } => HostError::Failed(format!(
                "Thread {thread_id} no longer exists, so it cannot be continued."
            )),
            error => failed(sending, error),
        })?;
    Ok(AgentTurn {
        thread_id: thread_id.to_string(),
        turn_id: sent.run.id.to_string(),
        environment_id: None,
    })
}

/// Where the chat of a step is.
pub(super) enum Chats<'a> {
    Here(&'a Threads),
    There(There<'a>),
}

impl Chats<'_> {
    async fn wait(&self, wait: Wait) -> Result<Waited, HostError> {
        match self {
            Self::Here(threads) => {
                let waited = threads.wait(wait).await;
                let waited =
                    waited.map_err(|error| failed("Could not wait for the turn", error))?;
                Ok(Waited {
                    run: waited.run,
                    timed_out: waited.timed_out,
                })
            }
            Self::There(there) => there.wait(&wait).await,
        }
    }

    async fn end_of(&self, run: OrchestrationV2Run) -> Result<AgentEnd, HostError> {
        match self {
            Self::Here(threads) => end_of(threads, run).await,
            Self::There(there) => there.end_of(run.id).await,
        }
    }
}

/// Waits for the turn, and with `quiet` for the result a turn that ended without it still owes:
/// its agent may be waiting to be woken, and hands it in from a later turn.
pub(super) async fn end(
    chats: &Chats<'_>,
    turn: &AgentTurn,
    quiet: Option<Duration>,
) -> Result<AgentEnd, HostError> {
    let thread_id = ThreadId::new(turn.thread_id.as_str())
        .map_err(|error| failed("Could not read the thread", error))?;
    let run_id = RunId::new(turn.turn_id.as_str())
        .map_err(|error| failed("Could not wait for the turn", error))?;
    let mut run = loop {
        let wait = Wait::for_run(thread_id.clone(), Some(run_id.clone()), LOOK);
        let waited = chats.wait(wait).await?;
        if let Some(run) = waited.run.filter(|_| !waited.timed_out) {
            break run;
        }
    };
    // The newest turn already seen to end without the result, so quiet is not restarted by it.
    let mut seen = None;
    while let Some(quiet) = quiet.filter(|_| owes_result(&run)) {
        let mut wait = Wait::for_run(thread_id.clone(), Some(run.id.clone()), quiet);
        wait.until_output = true;
        let owed = chats.wait(wait).await?;
        let Some(later) = owed.run else { break };
        run = later;
        if !owed.timed_out {
            continue;
        }
        // Quiet is counted from the thread's last turn, so one under way is waited out first.
        let wait = Wait::for_run(thread_id.clone(), None, LOOK);
        let latest = chats.wait(wait).await?;
        let Some(newest) = latest.run.filter(|newest| newest.id != run.id) else {
            break;
        };
        if latest.timed_out {
            continue;
        }
        if seen.is_some_and(|seen| newest.ordinal <= seen) {
            break;
        }
        seen = Some(newest.ordinal);
    }
    chats.end_of(run).await
}

/// What came out of a turn that has ended.
pub(super) async fn end_of(
    threads: &Threads,
    mut run: OrchestrationV2Run,
) -> Result<AgentEnd, HostError> {
    let store = &threads.env().store;
    if run.status == RunStatus::Cancelled {
        let cut = run.clone();
        let ended = store.read(move |conn| end_before_cut(conn, &cut)).await;
        // What a finished turn did is not done again, and nobody has to look at it.
        if let Some(status) = ended.map_err(|error| failed("Could not read the turn", error))? {
            run.status = status;
        }
    }
    if run.status == RunStatus::Completed {
        let output = run.output.take().map(|output| output.value);
        let reply = threads.reply(&run).await;
        let reply = reply.map_err(|error| failed("Could not read the turn's reply", error))?;
        return Ok(AgentEnd::Completed { output, reply });
    }
    let status = run.status.as_str().to_owned();
    let died = run.status == RunStatus::Failed;
    let failure = store.read(move |conn| failure_of(conn, &run)).await;
    let detail = match failure.ok().flatten() {
        Some(failure) => format!("{status}: {failure}"),
        None => status,
    };
    // Interrupted or cancelled is someone stopping it; the rest is the turn dying.
    Ok(if died {
        AgentEnd::Failed(detail)
    } else {
        AgentEnd::Stopped(detail)
    })
}

fn owes_result(run: &OrchestrationV2Run) -> bool {
    run.status == RunStatus::Completed && run.output_schema.is_some() && run.output.is_none()
}

/// Claim the same command id as the start, on the same writer. Either the rejection wins and
/// even a delayed start cannot commit, or the original message names its exact turn.
pub(super) async fn cancel_launch(
    threads: &Threads,
    launch: &AgentLaunch,
) -> Result<(), HostError> {
    let stopping = "Could not cancel the agent start";
    let id = id_of(&launch.key);
    let message = MessageId::new(id.as_str()).map_err(|error| failed(stopping, error))?;
    let (thread_id, kind) = match &launch.thread_id {
        Some(thread) => (thread.clone(), "message.dispatch"),
        None => (
            ThreadId::new(id.as_str()).map_err(|error| failed(stopping, error))?,
            "thread.create",
        ),
    };
    let rejection = Rejection {
        command_id: CommandId::new(id.as_str()).map_err(|error| failed(stopping, error))?,
        thread_id: thread_id.clone(),
        command_type: kind.to_owned(),
        rejected_at: threads.env().clock.now(),
        error: "Its workflow run was cancelled.".to_owned(),
    };
    let turn = threads
        .env()
        .store
        .transact(move |tx| {
            let receipt = tx.reject(rejection)?;
            if receipt.status == ReceiptStatus::Rejected {
                return Ok(None);
            }
            // Events expire. A queued message can be moved into someone else's running turn.
            let Some(run_id) = reads::message(tx.conn(), &message)?.and_then(|m| m.run_id) else {
                return Ok(None);
            };
            Ok(reads::run(tx.conn(), &run_id)?
                .filter(|run| run.user_message_id == message && run.thread_id == thread_id)
                .map(|run| AgentTurn {
                    thread_id: thread_id.to_string(),
                    turn_id: run.id.to_string(),
                    environment_id: None,
                }))
        })
        .await
        .map_err(|error| failed(stopping, error))?;
    if let Some(turn) = turn {
        interrupt(threads, &turn).await?;
    }
    Ok(())
}

/// Stops the step's own turn. A turn of someone else's in the same chat is left alone.
pub(super) async fn interrupt(threads: &Threads, turn: &AgentTurn) -> Result<(), HostError> {
    let stopping = "Could not stop the thread";
    let at = threads.env().clock.now();
    let command = format!(
        "workflow:interrupt:{}:{}:{at}",
        turn.thread_id, turn.turn_id
    );
    let stopped = threads
        .interrupt(Interrupt {
            thread_id: ThreadId::new(turn.thread_id.as_str())
                .map_err(|error| failed(stopping, error))?,
            command_id: CommandId::new(command).map_err(|error| failed(stopping, error))?,
            run_id: Some(
                RunId::new(turn.turn_id.as_str()).map_err(|error| failed(stopping, error))?,
            ),
            reason: Some("Its workflow run was cancelled".to_owned()),
            stopped_by: None,
            follow_restart: true,
        })
        .await;
    match stopped {
        Ok(_) | Err(ThreadError::NotFound { .. } | ThreadError::RunNotFound { .. }) => Ok(()),
        Err(error) => Err(failed(stopping, error)),
    }
}
