//! The reactions found again from rows: what a committed event still owed when the server
//! stopped, or when a publication was lost. Each repeats safely: the decisions look at the rows
//! again, and the commands that have fixed ids leave a receipt.

use vanish_contracts::{
    MessageId, OrchestrationV2RuntimeRequest,
    OrchestrationV2RuntimeRequestResponseCapability as Capability,
    OrchestrationV2TurnItemStatus as ItemStatus, RunId, RuntimeRequestId, ThreadId,
};
use vanish_db::rusqlite::Connection;

use super::delegation::dismiss_questions;
use super::{Reactors, Waiting, warned};
use crate::decide::task_result::is_terminal_run;
use crate::dispatch::StartQueued;
use crate::model::{Error, ServerCommand};

/// Each query reads rows that stand for something still to do, through a partial index.
pub(super) const UNREAD_STEERS: &str =
    "SELECT DISTINCT item.thread_id, item.run_id FROM items AS item INDEXED BY items_open
     JOIN runs AS run ON run.id = item.run_id
     WHERE item.status IN ('pending', 'running', 'waiting') AND item.status = 'pending'
       AND item.type IN ('user_message', 'notification')
       AND run.status IN ('completed', 'interrupted', 'failed', 'cancelled')";
pub(super) const OWING_CHILDREN: &str =
    "SELECT DISTINCT child_thread_id, '' FROM subagents WHERE owes = 1";
pub(super) const OWING_RUNS: &str = "SELECT thread_id, id FROM runs WHERE owes = 1";
pub(super) const FAILED_CONTINUATIONS: &str = "SELECT thread_id, id FROM runs AS failed
     WHERE status = 'failed' AND json_extract(body, '$.restartContinuationOfRunId') IS NOT NULL
       AND NOT EXISTS (SELECT 1 FROM runs AS later
         WHERE later.thread_id = failed.thread_id AND later.ordinal > failed.ordinal)";
/// A hold that a later completed run moved past: every held message was queued before that run
/// started.
pub(super) const PASSED_HOLDS: &str = "SELECT run.thread_id, ended.id
     FROM (SELECT thread_id, MAX(json_extract(body, '$.requestedAt')) AS asked
           FROM runs INDEXED BY runs_live
           WHERE status IN ('queued', 'preparing', 'starting', 'running', 'waiting')
             AND status = 'queued' AND json_extract(body, '$.queueHeld') = 1
           GROUP BY thread_id) AS run
     JOIN runs AS ended ON ended.id = (SELECT id FROM runs
           WHERE thread_id = run.thread_id AND status <> 'queued'
             AND NOT (status = 'cancelled' AND json_extract(body, '$.startedAt') IS NULL)
           ORDER BY completed_at IS NULL DESC, completed_at DESC, ordinal DESC LIMIT 1)
     WHERE ended.status = 'completed'
       AND julianday(json_extract(ended.body, '$.startedAt')) >= julianday(run.asked)";
pub(super) const QUEUED_THREADS: &str = "SELECT DISTINCT run.thread_id, ''
     FROM runs AS run INDEXED BY runs_live
     JOIN threads AS thread ON thread.id = run.thread_id
     WHERE run.status IN ('queued', 'preparing', 'starting', 'running', 'waiting')
       AND run.status = 'queued' AND json_extract(run.body, '$.queueHeld') IS NOT 1
       AND thread.archived_at IS NULL AND thread.deleted_at IS NULL
       AND NOT EXISTS (SELECT 1 FROM runs AS active WHERE active.thread_id = run.thread_id
         AND active.status IN ('preparing', 'starting', 'running', 'waiting'))";
pub(super) const PENDING_QUESTIONS: &str = "SELECT thread_id, id
     FROM records INDEXED BY records_asking WHERE kind = 'request' AND status = 'pending'";
pub(super) const QUESTION_WAKES: &str =
    "SELECT thread_id, json_extract(body, '$.userMessageId') FROM runs INDEXED BY runs_live
     WHERE status IN ('queued', 'preparing', 'starting', 'running', 'waiting')
       AND status = 'queued'
       AND json_extract(body, '$.userMessageId') LIKE 'message:delegated-task-question:%'";
pub(super) const DROPPED_STEERS: &str =
    "SELECT DISTINCT item.thread_id, item.run_id FROM items AS item
     JOIN runs AS run ON run.id = item.run_id
     WHERE item.type = 'user_message' AND item.status = 'cancelled' AND item.run_id IS NOT NULL
       AND run.status IN ('completed', 'interrupted', 'failed', 'cancelled')
       AND json_extract(item.body, '$.inputIntent') IN ('steer', 'promoted_queued_to_steer')";

fn pairs(conn: &Connection, sql: &str) -> Result<Vec<(String, String)>, Error> {
    let mut statement = conn.prepare_cached(sql)?;
    let rows = statement
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<Result<_, _>>()?;
    Ok(rows)
}

impl Reactors {
    async fn rows(&self, sql: &'static str) -> Vec<(ThreadId, String)> {
        let found = self.env.store.read(move |conn| pairs(conn, sql)).await;
        warned("startup", found)
            .unwrap_or_default()
            .into_iter()
            .filter_map(|(thread, other)| ThreadId::new(thread).ok().map(|id| (id, other)))
            .collect()
    }

    pub(super) async fn startup(&self, waiting: &mut Waiting) {
        waiting.limits.look_again();
        // Unread steers first: a discarded one has no other run update to tell the parent.
        for (thread_id, _) in self.rows(UNREAD_STEERS).await {
            warned(
                "unread steers",
                self.dispatcher.requeue_unread_steers(&thread_id).await,
            );
        }
        for (child_id, _) in self.rows(OWING_CHILDREN).await {
            self.update_parent(&child_id, None, waiting).await;
        }
        for (thread_id, run_id) in self.rows(OWING_RUNS).await {
            if let Ok(run_id) = RunId::new(run_id) {
                warned(
                    "completion delivery",
                    self.recover_delivery(&thread_id, &run_id, waiting).await,
                );
            }
        }
        for (thread_id, run_id) in self.rows(FAILED_CONTINUATIONS).await {
            if let Ok(run_id) = RunId::new(run_id) {
                warned(
                    "restart continuation retry",
                    self.retry_continuation(&thread_id, &run_id).await,
                );
            }
        }
        for (thread_id, run_id) in self.rows(PASSED_HOLDS).await {
            if let Ok(run_id) = RunId::new(run_id) {
                warned(
                    "releasing held messages",
                    self.release_holds(&thread_id, &run_id).await,
                );
            }
        }
        for (thread_id, _) in self.rows(QUEUED_THREADS).await {
            warned(
                "queued run",
                self.dispatcher
                    .start_next_queued_run(&thread_id, StartQueued::default())
                    .await,
            );
        }
        for (thread_id, run_id) in self.rows(DROPPED_STEERS).await {
            if let Ok(run_id) = RunId::new(run_id) {
                warned(
                    "dropped steer",
                    self.tell_dropped_steers(&thread_id, &run_id).await,
                );
            }
        }
        for (thread_id, request_id) in self.rows(PENDING_QUESTIONS).await {
            if let Ok(request_id) = RuntimeRequestId::new(request_id) {
                warned(
                    "delegated task question",
                    self.recover_question(&thread_id, &request_id).await,
                );
            }
        }
        for (parent_id, message_id) in self.rows(QUESTION_WAKES).await {
            if let Ok(message_id) = MessageId::new(message_id) {
                warned(
                    "delegated task question",
                    self.recover_wake(&parent_id, &message_id).await,
                );
            }
        }
    }

    /// A delivery whose wake run ended is settled, then an open one is offered again.
    async fn recover_delivery(
        &self,
        thread_id: &ThreadId,
        parent_run_id: &RunId,
        waiting: &mut Waiting,
    ) -> Result<(), Error> {
        let thread = thread_id.clone();
        let parent_run = parent_run_id.clone();
        let ended = self
            .view(move |view| {
                let Some(run) = view.run(&thread, &parent_run)? else {
                    return Ok(None);
                };
                let Some(delivery) = run.delegated_completion.and_then(|cohort| cohort.delivery)
                else {
                    return Ok(None);
                };
                let Some(run_id) = view
                    .message(&delivery.message_id)?
                    .and_then(|message| message.run_id)
                else {
                    return Ok(None);
                };
                Ok(view
                    .run(&thread, &run_id)?
                    .filter(|run| {
                        run.user_message_id == delivery.message_id && is_terminal_run(run.status)
                    })
                    .map(|run| run.id))
            })
            .await?;
        if let Some(run_id) = ended {
            self.dispatch_server(ServerCommand::DelegatedTaskDeliverySettle {
                command_id: self.command_id("settle-delivery")?,
                parent_thread_id: thread_id.clone(),
                run_id,
            })
            .await?;
        }
        self.offer(thread_id, parent_run_id, waiting).await
    }

    async fn recover_question(
        &self,
        thread_id: &ThreadId,
        request_id: &RuntimeRequestId,
    ) -> Result<(), Error> {
        let thread = thread_id.clone();
        let id = request_id.clone();
        let found = self
            .view(move |view| {
                let request =
                    view.record::<OrchestrationV2RuntimeRequest>("request", id.as_str())?;
                // A task that was stopped no longer waits for the answer.
                let stopped = view
                    .thread(&thread)?
                    .and_then(|child| child.lineage.parent_thread_id.clone());
                let Some(parent) = stopped else {
                    return Ok((request, None));
                };
                let ended = view
                    .subagents(&parent)?
                    .iter()
                    .filter(|task| {
                        task.child_thread_id.as_ref() == Some(&thread)
                            && matches!(
                                task.status,
                                ItemStatus::Cancelled | ItemStatus::Interrupted
                            )
                    })
                    .count()
                    > 0;
                let result_run = view
                    .context_transfers(&thread)?
                    .iter()
                    .filter(|transfer| transfer.source_thread_id == thread)
                    .filter_map(|transfer| transfer.source_point.run_id.clone())
                    .next_back();
                Ok((request, result_run.filter(|_| ended)))
            })
            .await?;
        let (Some(request), stopped_run) = found else {
            return Ok(());
        };
        match stopped_run {
            Some(run_id) if matches!(request.response_capability, Capability::Message(_)) => {
                dismiss_questions(&self.env, self.dispatcher.as_ref(), thread_id, &run_id).await
            }
            _ => self.question_changed(thread_id, &request).await,
        }
    }

    /// A queued wake whose question closed is withdrawn.
    async fn recover_wake(
        &self,
        parent_id: &ThreadId,
        message_id: &MessageId,
    ) -> Result<(), Error> {
        let prefix = format!("message:delegated-task-question:{}:", parent_id.as_str());
        let Some(request_id) = message_id
            .as_str()
            .strip_prefix(&prefix)
            .and_then(|id| RuntimeRequestId::new(id).ok())
        else {
            return Ok(());
        };
        let id = request_id.clone();
        let open = self
            .view(move |view| {
                Ok(view
                    .record::<OrchestrationV2RuntimeRequest>("request", id.as_str())?
                    .is_some_and(|request| request.status.as_str() == "pending"))
            })
            .await?;
        if open {
            return Ok(());
        }
        self.withdraw(parent_id, [request_id].into_iter().collect())
            .await
    }
}
