use std::time::Duration;

use vanish_contracts::{
    CommandId, DateTimeUtc, OrchestrationV2AppThreadSettledOverride as Override,
    OrchestrationV2Command, OrchestrationV2CommandThreadSettle, OrchestrationV2ConversationMessage,
    OrchestrationV2DomainEventThreadArchivedType as ThreadEvent, OrchestrationV2Run,
    OrchestrationV2RunStatus as RunStatus, OrchestrationV2TurnItem,
    OrchestrationV2UserMessageInputIntent as InputIntent, RunId, ThreadId, lit,
};
use vanish_db::rusqlite::Connection;

use super::wait::next_change;
use super::{ThreadError, Threads, Wait, live};
use crate::decide::View;
use crate::decide::task_result::is_terminal_run;
use crate::decide::thread_state::is_active_run;
use crate::model::{DomainEvent, Error};
use crate::recovery::notes::cancelled_before_start;
use crate::store::reads;

/// How long a chat may still work before a request to settle it lapses.
const PATIENCE: Duration = Duration::from_secs(24 * 60 * 60);

/// What a request to settle did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Settled {
    Now { sequence: u64 },
    WhenTurnEnds,
}

/// The request to settle a chat once `run_id` has ended.
#[derive(Clone)]
struct Request {
    thread_id: ThreadId,
    run_id: RunId,
    at: DateTimeUtc,
    sequence: u64,
}

enum Next {
    /// Something later than the request decides about the chat.
    Superseded,
    Later,
    Settle {
        latest: RunId,
        sequence: u64,
    },
}

/// Whether the user took the chat back after the request, or its agent started a new watch.
fn superseded(conn: &Connection, request: &Request) -> Result<bool, Error> {
    let mut after = request.sequence;
    loop {
        let events = reads::events_after(conn, Some(&request.thread_id), after, None, 256)?;
        let Some(last) = events.last() else {
            break;
        };
        after = last.sequence;
        // A new turn also unsettles, but clears the override instead of keeping the chat active.
        let kept_active = events.iter().any(|stored| {
            matches!(&stored.event, DomainEvent::ThreadArchived(event)
                if event.r#type == ThreadEvent::ThreadUnsettled
                    && event.payload.settled_override == Some(Override::Active))
        });
        if kept_active {
            return Ok(true);
        }
    }
    let thread = reads::thread(conn, &request.thread_id)?;
    Ok(thread
        .iter()
        .flat_map(|thread| thread.pull_requests.iter().flatten())
        .filter_map(|link| link.watch.as_ref())
        .any(|watch| DateTimeUtc::parse(&watch.started_at).is_some_and(|at| at >= request.at)))
}

fn next(conn: &Connection, request: &Request, run: &OrchestrationV2Run) -> Result<Next, Error> {
    let view = View::new(conn);
    if view
        .thread(&request.thread_id)?
        .is_none_or(|thread| thread.deleted_at.is_some())
        || superseded(conn, request)?
    {
        return Ok(Next::Superseded);
    }
    let sequence = reads::latest_sequence(conn, Some(&request.thread_id))?;
    let later: Vec<OrchestrationV2Run> = view.bodies(
        "runs",
        "SELECT body FROM runs WHERE thread_id = ?1 AND ordinal > ?2 ORDER BY ordinal",
        (
            request.thread_id.as_str(),
            i64::try_from(run.ordinal).unwrap_or(i64::MAX),
        ),
    )?;
    let mut latest = run.id.clone();
    for following in &later {
        latest = following.id.clone();
        let own: Vec<OrchestrationV2ConversationMessage> = view.bodies(
            "messages",
            "SELECT body FROM messages WHERE run_id = ?1
               AND json_extract(body, '$.role') = 'user'",
            [following.id.as_str()],
        )?;
        // Send now cancels a queued run and moves its message into the running turn.
        if following.status == RunStatus::Cancelled
            && view
                .message(&following.user_message_id)?
                .is_some_and(|message| message.run_id.as_ref() == Some(&run.id))
        {
            continue;
        }
        let automatic = |message: &OrchestrationV2ConversationMessage| {
            message.notification.is_some() || message.delegated_completion.is_some()
        };
        if !own.iter().all(automatic)
            || !own
                .iter()
                .any(|message| message.id == following.user_message_id)
        {
            return Ok(Next::Superseded);
        }
        if following.status != RunStatus::Queued && !is_terminal_run(following.status) {
            return Ok(Next::Later);
        }
        // A wake cancelled before it started did nothing.
        if !matches!(following.status, RunStatus::Queued | RunStatus::Completed)
            && !cancelled_before_start(following)
        {
            return Ok(Next::Superseded);
        }
    }
    Ok(Next::Settle { latest, sequence })
}

impl Threads {
    /// Settles a chat. Asked by the chat's own agent while it works, it settles when that turn
    /// has ended, unless the user or new work gets in between.
    pub async fn settle(
        &self,
        thread_id: &ThreadId,
        command_id: CommandId,
        by_own_agent: bool,
    ) -> Result<Settled, ThreadError> {
        if by_own_agent {
            let id = thread_id.clone();
            let working = self
                .env
                .store
                .read(move |conn| {
                    let mut live = View::new(conn).live_runs(&id)?;
                    live.retain(is_active_run);
                    let sequence = reads::latest_sequence(conn, Some(&id))?;
                    Ok(live.pop().map(|run| (run.id, sequence)))
                })
                .await?;
            if let Some((run_id, sequence)) = working {
                let request = Request {
                    thread_id: thread_id.clone(),
                    run_id,
                    at: self.env.clock.now(),
                    sequence,
                };
                let threads = self.clone();
                tokio::spawn(async move {
                    let settled = tokio::time::timeout(PATIENCE, threads.settle_after(&request));
                    if let Ok(Err(error)) = settled.await {
                        tracing::warn!(thread = %request.thread_id, %error, "Unable to settle the thread after its turn");
                    }
                });
                return Ok(Settled::WhenTurnEnds);
            }
        }
        let result = self
            .dispatch(settle_command(command_id, thread_id.clone(), None))
            .await?;
        Ok(Settled::Now {
            sequence: result.sequence,
        })
    }

    async fn settle_after(&self, request: &Request) -> Result<(), ThreadError> {
        let waited = self
            .wait(Wait::for_run(
                request.thread_id.clone(),
                Some(request.run_id.clone()),
                PATIENCE,
            ))
            .await?;
        let Some(run) = waited.run.filter(|run| run.status == RunStatus::Completed) else {
            return Ok(());
        };
        let store = &self.env.store;
        let mut published = store.subscribe();
        let (read, of) = (request.clone(), run.clone());
        // A message steered into the turn and read after the request supersedes it.
        let steered = store
            .read(move |conn| {
                let items =
                    View::new(conn).run_items_of_type(&read.thread_id, &of.id, "user_message")?;
                Ok(items.iter().any(|item| {
                    matches!(item, OrchestrationV2TurnItem::UserMessage(item)
                        if matches!(item.input_intent,
                            InputIntent::Steer | InputIntent::PromotedQueuedToSteer)
                            && item.completed_at.is_some_and(|at| at >= read.at))
                }))
            })
            .await?;
        if steered {
            return Ok(());
        }
        loop {
            let (read, of) = (request.clone(), run.clone());
            let step = store
                .read(move |conn| {
                    if live(conn, &read.thread_id).is_err() {
                        return Ok(Next::Superseded);
                    }
                    next(conn, &read, &of)
                })
                .await?;
            match step {
                Next::Superseded => return Ok(()),
                Next::Later => {}
                Next::Settle { latest, sequence } => {
                    let command_id = CommandId::new(format!(
                        "server:settle-after-run:{}:{sequence}",
                        request.run_id
                    ));
                    let Ok(command_id) = command_id else {
                        return Ok(());
                    };
                    let command =
                        settle_command(command_id, request.thread_id.clone(), Some(latest));
                    match self.dispatch(command).await {
                        Ok(_) => return Ok(()),
                        // A wake can start between the read and the command, which checks again.
                        Err(Error::Dispatch { .. } | Error::CommandPreviouslyRejected { .. }) => {}
                        Err(error) => return Err(error.into()),
                    }
                }
            }
            next_change(&mut published, |publication| {
                publication.events.iter().any(|stored| {
                    matches!(&stored.event, DomainEvent::RunUpdated(event)
                        if event.thread_id == request.thread_id)
                })
            })
            .await?;
        }
    }
}

fn settle_command(
    command_id: CommandId,
    thread_id: ThreadId,
    expected_latest_run_id: Option<RunId>,
) -> OrchestrationV2Command {
    OrchestrationV2Command::ThreadSettle(OrchestrationV2CommandThreadSettle {
        r#type: lit::ThreadSettle,
        command_id,
        thread_id,
        expected_latest_run_id,
        expected_no_runs: None,
        settled_at: None,
    })
}
