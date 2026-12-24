//! What becomes of a prompt that was sent into a chat, for scheduled tasks and workflow steps.

use std::sync::Arc;
use std::time::Duration;

use tokio::sync::broadcast;
use tokio::sync::broadcast::error::RecvError;
use vanish_contracts::{
    MessageId, OrchestrationV2DomainEvent as Event, OrchestrationV2Run,
    OrchestrationV2RunStatus as RunStatus, OrchestrationV2TurnItem,
    OrchestrationV2TurnItemStatus as ItemStatus, RunId, ScheduledTaskId, ThreadId,
};
use vanish_core::decide::background::{task_holds_completion, task_run_id};
use vanish_core::decide::thread_state::latest_root_provider_failure;
use vanish_core::model::{Error, Publication};
use vanish_core::store::reads;
use vanish_core::threads::{ThreadError, Threads, Wait};
use vanish_db::rusqlite::Connection;
use vanish_workflows::host::{Occurrence, TurnChange};

/// A turn can run for hours. Each look is bounded, so a wait that lost its event is asked again.
pub(super) const LOOK: Duration = Duration::from_secs(10 * 60);
/// The delivery and checkpoint have settled; what follows from the turn's end may still commit.
const UNREAD_WITHIN: Duration = Duration::from_secs(30);

pub(super) fn is_ended(status: RunStatus) -> bool {
    matches!(
        status,
        RunStatus::Completed
            | RunStatus::Interrupted
            | RunStatus::Failed
            | RunStatus::Cancelled
            | RunStatus::RolledBack
    )
}

/// Why a run that did not complete ended, for a person.
fn unsuccessful(status: RunStatus) -> &'static str {
    match status {
        RunStatus::Interrupted => "The run was stopped.",
        RunStatus::Cancelled => "The run was cancelled.",
        RunStatus::RolledBack => "The run was rolled back.",
        _ => "The run failed.",
    }
}

/// The provider's own words for the failure that ended a run.
pub(super) fn failure_of(
    conn: &Connection,
    run: &OrchestrationV2Run,
) -> Result<Option<String>, Error> {
    let mut errors = reads::turn_items(conn, &run.thread_id)?;
    errors.retain(|item| {
        matches!(item, OrchestrationV2TurnItem::Error(item)
            if item.run_id.as_ref() == Some(&run.id) && item.status == ItemStatus::Failed)
    });
    Ok(latest_root_provider_failure(run, &errors).map(|failure| failure.message.clone()))
}

/// The run a message is in now, and that run.
struct Place {
    run_id: RunId,
    run: OrchestrationV2Run,
}

fn place(conn: &Connection, message: &MessageId) -> Result<Option<Place>, Error> {
    let Some(run_id) = reads::message(conn, message)?.and_then(|message| message.run_id) else {
        return Ok(None);
    };
    Ok(reads::run(conn, &run_id)?.map(|run| Place { run_id, run }))
}

/// A declined steer, or one the turn ended without reading, becomes a run of its own; Send now
/// moves a queued message into the running turn.
fn moves(publication: &Publication, message: &MessageId, from: &RunId) -> bool {
    publication.events.iter().any(|stored| {
        let run = match &stored.event {
            Event::RunCreated(event) => &event.payload,
            Event::RunUpdated(event) => &event.payload,
            _ => return false,
        };
        run.user_message_id == *message && run.id != *from
    })
}

fn settles(publication: &Publication, message: &MessageId) -> bool {
    publication.events.iter().any(|stored| {
        matches!(&stored.event, Event::TurnItemUpdated(event)
            if matches!(&event.payload, OrchestrationV2TurnItem::UserMessage(item)
                if item.message_id == *message && item.status != ItemStatus::Pending))
    })
}

async fn until(
    published: &mut broadcast::Receiver<Arc<Publication>>,
    concerns: impl Fn(&Publication) -> bool,
) {
    loop {
        match published.recv().await {
            Ok(publication) if concerns(&publication) => return,
            Ok(_) => {}
            // Some were missed: the rows are read again.
            Err(RecvError::Lagged(_)) => return,
            // The server stops.
            Err(RecvError::Closed) => std::future::pending().await,
        }
    }
}

/// Waits until the prompt's state is not `queued` any more, or its turn has ended.
pub(super) async fn change(
    threads: &Threads,
    thread: &ThreadId,
    message: &MessageId,
    queued: bool,
) -> Result<TurnChange, ThreadError> {
    let store = &threads.env().store;
    let look = |message: MessageId| store.read(move |conn| place(conn, &message));
    loop {
        // Taken before the reads, so nothing between them and the wait is missed.
        let mut published = store.subscribe();
        let Some(now) = look(message.clone()).await? else {
            return Ok(TurnChange::Gone);
        };
        let is_queued = now.run.status == RunStatus::Queued;
        if !is_ended(now.run.status) && is_queued != queued {
            return Ok(TurnChange::Queued(is_queued));
        }
        let mut wait = Wait::for_run(thread.clone(), Some(now.run_id.clone()), LOOK);
        wait.until_started = is_queued;
        let run = tokio::select! {
            waited = threads.wait(wait) => waited?.run,
            () = until(&mut published, |news| moves(news, message, &now.run_id)) => None,
        };
        let Some(run) = run.filter(|run| !is_queued && is_ended(run.status)) else {
            continue;
        };
        if look(message.clone())
            .await?
            .is_none_or(|place| place.run_id != now.run_id)
        {
            continue;
        }
        let mut unread = false;
        // A message steered into another run's turn has ended only once it was delivered.
        if now.run.user_message_id != *message {
            let mut published = store.subscribe();
            if is_unread(threads, thread, message).await? {
                let settled = until(&mut published, |news| {
                    settles(news, message) || moves(news, message, &now.run_id)
                });
                if tokio::time::timeout(UNREAD_WITHIN, settled).await.is_ok() {
                    continue;
                }
                unread = true;
            }
        }
        if run.status == RunStatus::Completed && !unread {
            return Ok(TurnChange::Completed);
        }
        let failure = store
            .read({
                let run = run.clone();
                move |conn| failure_of(conn, &run)
            })
            .await?;
        return Ok(TurnChange::Failed(failure.unwrap_or_else(|| {
            if run.status == RunStatus::Completed {
                "The turn ended without reading this prompt.".to_owned()
            } else {
                unsuccessful(run.status).to_owned()
            }
        })));
    }
}

/// Whether the message was steered into a turn that has not read it.
pub(super) async fn is_unread(
    threads: &Threads,
    thread: &ThreadId,
    message: &MessageId,
) -> Result<bool, Error> {
    let (thread, message) = (thread.clone(), message.clone());
    let waiting = threads
        .env()
        .store
        .read(move |conn| reads::unsettled_steer_ids(conn, &thread, Some(&message)))
        .await?;
    Ok(!waiting.is_empty())
}

/// As the core tells them: such a message starts a turn of its own.
fn is_slash_command(text: &str) -> bool {
    let Some(rest) = text.trim().strip_prefix('/') else {
        return false;
    };
    let name = |c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | ':' | '-');
    let after = rest.trim_start_matches(name);
    after.len() < rest.len() && after.chars().next().is_none_or(char::is_whitespace)
}

/// An earlier prompt of a task that its chat has not got to. A fresh session leaves the one
/// before alive, so a run that still waits for its background work would go on beside the next.
pub(super) fn unfinished_occurrence(
    conn: &Connection,
    task: &ScheduledTaskId,
    thread: &ThreadId,
    fresh_session: bool,
) -> Result<Option<Occurrence>, Error> {
    let of_task = |run: &OrchestrationV2Run| -> Result<Option<String>, Error> {
        let message = reads::message(conn, &run.user_message_id)?;
        Ok(message
            .filter(|message| message.scheduled_task_id.as_ref() == Some(task))
            .map(|message| message.text))
    };
    let runs = reads::runs(conn, thread)?;
    let mut first = None;
    for run in runs.iter().filter(|run| run.status == RunStatus::Queued) {
        let Some(text) = of_task(run)? else {
            continue;
        };
        if run.queue_held == Some(true) {
            return Ok(Some(Occurrence::Held));
        }
        if first.is_none() {
            first = Some(Occurrence::Queued {
                run_id: run.id.to_string(),
                slash_command: is_slash_command(&text),
            });
        }
    }
    if first.is_some() || !fresh_session {
        return Ok(first);
    }
    for provider_thread in reads::provider_threads(conn, thread)? {
        for held in &provider_thread.pending_background_tasks {
            let Some(run_id) = task_run_id(held).filter(|_| task_holds_completion(held)) else {
                continue;
            };
            if let Some(run) = runs.iter().find(|run| run.id == *run_id)
                && of_task(run)?.is_some()
            {
                return Ok(Some(Occurrence::Awaiting));
            }
        }
    }
    Ok(None)
}
