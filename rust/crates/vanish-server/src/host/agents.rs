//! Agent steps of workflows: a step's turn is an ordinary turn of a chat that was asked for a
//! result.

use std::time::Duration;

use sha2::{Digest as _, Sha256};
use vanish_contracts::{
    CommandId, MessageId, OrchestrationV2Actor, OrchestrationV2CreationSource,
    OrchestrationV2LatestVisibleMessageSummaryRole as Role, OrchestrationV2Run,
    OrchestrationV2RunStatus as RunStatus, RunId, ThreadId,
};
use vanish_core::model::Error;
use vanish_core::store::reads;
use vanish_core::threads::{Interrupt, Send, SendMode, ThreadError, Threads, Wait};
use vanish_db::rusqlite::Connection;
use vanish_workflows::host::{AgentEnd, AgentStart, AgentTurn, HostError};

use super::turns::{LOOK, failure_of};

/// Thread, message and command ids come from the step's key, so a start that is asked for again
/// after a crash finds the turn it already started.
pub(super) fn id_of(key: &str) -> String {
    format!("workflow:{:x}", Sha256::digest(key.as_bytes()))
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

/// Waits for the turn, and with `quiet` for the result a turn that ended without it still owes:
/// its agent may be waiting to be woken, and hands it in from a later turn.
pub(super) async fn end(
    threads: &Threads,
    turn: &AgentTurn,
    quiet: Option<Duration>,
) -> Result<AgentEnd, HostError> {
    let waiting = |error: ThreadError| failed("Could not wait for the turn", error);
    let thread_id = ThreadId::new(turn.thread_id.as_str())
        .map_err(|error| failed("Could not read the thread", error))?;
    let run_id = RunId::new(turn.turn_id.as_str())
        .map_err(|error| failed("Could not wait for the turn", error))?;
    let mut run = loop {
        let wait = Wait::for_run(thread_id.clone(), Some(run_id.clone()), LOOK);
        let waited = threads.wait(wait).await.map_err(waiting)?;
        if let Some(run) = waited.run.filter(|_| !waited.timed_out) {
            break run;
        }
    };
    // The newest turn already seen to end without the result, so quiet is not restarted by it.
    let mut seen = None;
    while let Some(quiet) = quiet.filter(|_| owes_result(&run)) {
        let mut wait = Wait::for_run(thread_id.clone(), Some(run.id.clone()), quiet);
        wait.until_output = true;
        let owed = threads.wait(wait).await.map_err(waiting)?;
        let Some(later) = owed.run else { break };
        run = later;
        if !owed.timed_out {
            continue;
        }
        // Quiet is counted from the thread's last turn, so one under way is waited out first.
        let wait = Wait::for_run(thread_id.clone(), None, LOOK);
        let latest = threads.wait(wait).await.map_err(waiting)?;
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
    let store = &threads.env().store;
    if run.status == RunStatus::Completed {
        let output = run.output.take().map(|output| output.value);
        let reply = store
            .read(move |conn| last_reply(conn, &run))
            .await
            .map_err(|error| failed("Could not read the turn's reply", error))?;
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

fn last_reply(conn: &Connection, run: &OrchestrationV2Run) -> Result<String, Error> {
    let mut messages = reads::messages(conn, &run.thread_id)?;
    messages.retain(|message| {
        message.role == Role::Assistant
            && message.run_id.as_ref() == Some(&run.id)
            && !message.text.trim().is_empty()
    });
    messages.sort_by_key(|message| message.created_at);
    Ok(messages.pop().map(|message| message.text).unwrap_or_default())
}

/// Stops the step's own turn. A turn of someone else's in the same chat is left alone.
pub(super) async fn interrupt(threads: &Threads, turn: &AgentTurn) -> Result<(), HostError> {
    let stopping = "Could not stop the thread";
    let at = threads.env().clock.now();
    let command = format!("workflow:interrupt:{}:{}:{at}", turn.thread_id, turn.turn_id);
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
        Ok(_) | Err(ThreadError::NotFound { .. }) => Ok(()),
        Err(error) => Err(failed(stopping, error)),
    }
}
