//! What follows a run: its end, a failed checkpoint capture, and the steers that waited for a turn
//! to start.

use std::collections::BTreeSet;

use serde_json::json;
use vanish_contracts::{
    OrchestrationV2Run, OrchestrationV2RunStatus as RunStatus, OrchestrationV2TurnItem,
    RunAttemptId, RunId, ThreadId,
};

use super::{Reactors, Waited, Waiting, delegation, warned};
use crate::decide::items::TurnItemExt as _;
use crate::decide::task_result::is_terminal_run;
use crate::decide::view::View;
use crate::dispatch::StartQueued;
use crate::model::{EffectStatus, Error, ServerCommand};
use crate::recovery::notes::latest_started_run;

/// What the end of a run still has to set off, read once.
struct Ended {
    run: OrchestrationV2Run,
    /// The run carried a delegated completion's wake, or read one steered into it.
    delivery: bool,
    held: bool,
    pending_steers: bool,
    queued: bool,
    latest_started: bool,
}

impl Reactors {
    pub(super) async fn run_changed(
        &self,
        thread_id: &ThreadId,
        run: &OrchestrationV2Run,
        waiting: &mut Waiting,
    ) {
        if matches!(
            run.status,
            RunStatus::Completed | RunStatus::Failed | RunStatus::Waiting
        ) {
            warned(
                "delegated task question",
                self.catch_up_questions(thread_id, &run.id).await,
            );
        }
        let held = run.status == RunStatus::Queued && run.queue_held == Some(true);
        let delegated = run.delegated_task_id.is_some()
            && matches!(
                run.status,
                RunStatus::Queued | RunStatus::Starting | RunStatus::Waiting
            );
        let terminal = is_terminal_run(run.status);
        if !(held || delegated || terminal) {
            return;
        }
        if terminal {
            let checked = run.clone();
            let capturing = self
                .view(move |view| view.awaits_checkpoint_capture(&checked))
                .await;
            if warned("checkpoint capture", capturing) == Some(true) {
                self.wait_for_capture(thread_id, &run.id, waiting);
            } else {
                warned("run end", self.run_ended(thread_id, &run.id, false).await);
            }
        }
        self.update_parent(thread_id, Some(&run.id), waiting).await;
    }

    /// A failed capture writes no run update, so the end is handled once it gave up; one that
    /// succeeds repeats the update itself.
    pub(super) fn wait_for_capture(
        &self,
        thread_id: &ThreadId,
        run_id: &RunId,
        waiting: &mut Waiting,
    ) {
        if !waiting.captures.insert(run_id.clone()) {
            return;
        }
        let store = self.env.store.clone();
        let (thread_id, run_id) = (thread_id.clone(), run_id.clone());
        waiting.waits.spawn(async move {
            let capture = format!("effect:checkpoint.capture:{run_id}");
            warned(
                "waiting for a capture",
                store.effect_settled(&capture).await,
            );
            Waited::Capture(thread_id, run_id)
        });
    }

    pub(super) async fn after_capture(
        &self,
        thread_id: &ThreadId,
        run_id: &RunId,
        waiting: &mut Waiting,
    ) {
        waiting.captures.remove(run_id);
        let capture = format!("effect:checkpoint.capture:{run_id}");
        let failed = self
            .view(move |view| {
                Ok(view
                    .effect(&capture)?
                    .is_some_and(|effect| effect.status == EffectStatus::Failed))
            })
            .await;
        if warned("checkpoint capture", failed) == Some(true) {
            warned("run end", self.run_ended(thread_id, run_id, true).await);
            self.update_parent(thread_id, Some(run_id), waiting).await;
        }
    }

    pub(super) async fn run_ended(
        &self,
        thread_id: &ThreadId,
        run_id: &RunId,
        after_capture_failure: bool,
    ) -> Result<(), Error> {
        let thread = thread_id.clone();
        let id = run_id.clone();
        let Some(ended) = self
            .view(move |view| read_ended(view, &thread, &id))
            .await?
        else {
            return Ok(());
        };
        let run = &ended.run;
        if run.restart_continuation_of_run_id.is_some() {
            // Before the parent hears of the failure: a pending continuation keeps the task open.
            let retries = run.status == RunStatus::Failed
                && warned(
                    "restart continuation retry",
                    self.retry_continuation(thread_id, run_id).await,
                ) == Some(true);
            // The retry takes over what the run's load kept running.
            if !retries {
                warned(
                    "ending a restart load",
                    delegation::end_restart_load(&self.env, &self.sessions, run).await,
                );
            }
        }
        if ended.delivery {
            warned(
                "settling a completion delivery",
                self.settle_delivery(thread_id, run_id).await,
            );
        }
        let mut queued = ended.queued;
        if run.status == RunStatus::Completed && ended.held {
            queued |= warned(
                "releasing held messages",
                self.release_holds(thread_id, run_id).await,
            )
            .is_some();
        }
        if ended.pending_steers {
            // What it sends again queues behind the runs read above.
            queued = true;
            warned(
                "unread steers",
                self.dispatcher.requeue_unread_steers(thread_id).await,
            );
        }
        // A newer run that ended since has its own reaction decide on the queue.
        if queued && (!after_capture_failure || ended.latest_started) {
            warned(
                "queued run",
                self.dispatcher
                    .start_next_queued_run(
                        thread_id,
                        StartQueued {
                            latest_run_ended: true,
                            ..StartQueued::default()
                        },
                    )
                    .await,
            );
        }
        self.tell_dropped_steers(thread_id, run_id).await
    }

    /// Whether a retry is scheduled.
    pub(super) async fn retry_continuation(
        &self,
        thread_id: &ThreadId,
        run_id: &RunId,
    ) -> Result<bool, Error> {
        self.dispatch_server(ServerCommand::RestartContinuationRetry {
            command_id: super::command_id(format!(
                "command:restart-continuation-retry:{}",
                run_id.as_str()
            ))?,
            thread_id: thread_id.clone(),
            run_id: run_id.clone(),
        })
        .await?;
        let effect = format!("effect:restart-continuation:{run_id}");
        self.view(move |view| Ok(view.effect(&effect)?.is_some()))
            .await
    }

    async fn settle_delivery(&self, thread_id: &ThreadId, run_id: &RunId) -> Result<(), Error> {
        self.dispatch_server(ServerCommand::DelegatedTaskDeliverySettle {
            command_id: self.command_id("settle-delivery")?,
            parent_thread_id: thread_id.clone(),
            run_id: run_id.clone(),
        })
        .await?;
        self.dispatch_server(ServerCommand::DelegatedTaskDeliveryReopen {
            command_id: self.command_id("reopen-delivery")?,
            parent_thread_id: thread_id.clone(),
            run_id: run_id.clone(),
        })
        .await?;
        Ok(())
    }

    pub(super) async fn release_holds(
        &self,
        thread_id: &ThreadId,
        run_id: &RunId,
    ) -> Result<(), Error> {
        self.dispatch_server(ServerCommand::ThreadHoldsRelease {
            command_id: self.command_id("release-holds")?,
            thread_id: thread_id.clone(),
            completed_run_id: run_id.clone(),
        })
        .await?;
        Ok(())
    }

    /// The thread that sent a steer was told "steered" and moved on, so it hears when the run
    /// ended without confirming it read the steer. The ids come from the message, so a repeated
    /// reaction sends one notice.
    pub(super) async fn tell_dropped_steers(
        &self,
        thread_id: &ThreadId,
        run_id: &RunId,
    ) -> Result<(), Error> {
        let thread = thread_id.clone();
        let run = run_id.clone();
        let dropped = self
            .view(move |view| {
                let mut dropped = Vec::new();
                for item in view.run_items_of_type(&thread, &run, "user_message")? {
                    let OrchestrationV2TurnItem::UserMessage(sent) = &item else {
                        continue;
                    };
                    if item.item_status().as_str() != "cancelled"
                        || !matches!(
                            sent.input_intent.as_str(),
                            "steer" | "promoted_queued_to_steer"
                        )
                    {
                        continue;
                    }
                    let Some(message) = view.message(&sent.message_id)? else {
                        continue;
                    };
                    let Some(sender) = message
                        .sender_thread_id
                        .clone()
                        .filter(|sender| *sender != thread)
                    else {
                        continue;
                    };
                    if view
                        .thread(&sender)?
                        .is_some_and(|sender| sender.archived_at.is_none())
                    {
                        dropped.push((sender, message));
                    }
                }
                Ok(dropped)
            })
            .await?;
        for (sender, message) in dropped {
            let key = format!("{}:{}", thread_id.as_str(), message.id.as_str());
            self.client(json!({
                "type": "message.dispatch",
                "commandId": format!("server:dropped-steer:{key}"),
                "threadId": sender,
                "messageId": format!("message:dropped-steer:{key}"),
                "text": format!(
                    "Your steer to thread {} may not have been delivered: Stop ended its turn before the agent confirmed reading it, though the agent may already have acted on it. Read that thread with vanish_thread_read before you send it again with vanish_thread_send: \"{}\"",
                    thread_id.as_str(),
                    message.text
                ),
                "notification": {
                    "source": { "kind": "system" },
                    "outcome": "unknown",
                    "summary": "Steer delivery not confirmed",
                    "threads": [{ "threadId": thread_id }],
                },
                "attachments": [],
                "dispatchMode": { "type": "queue_after_active" },
                "createdBy": "agent",
                "creationSource": "server",
            }))
            .await?;
        }
        Ok(())
    }

    /// Messages queued to steer the run whose provider turn has now started.
    pub(super) async fn deferred_steers(
        &self,
        thread_id: &ThreadId,
        attempt_id: &RunAttemptId,
    ) -> Result<(), Error> {
        let thread = thread_id.clone();
        let attempt = attempt_id.clone();
        let (run_id, queued) = self
            .view(move |view| {
                let runs = view.run_window(&thread, &[])?;
                let Some(run) = runs.iter().find(|run| {
                    run.active_attempt_id.as_ref() == Some(&attempt)
                        && run.status == RunStatus::Running
                }) else {
                    return Ok((None, Vec::new()));
                };
                let mut queued: Vec<_> = runs
                    .iter()
                    .filter(|queued| {
                        queued.status == RunStatus::Queued
                            && queued.steer_when_ready_run_id.as_ref() == Some(&run.id)
                    })
                    .collect();
                queued.sort_by_key(|run| run.queue_position.flatten().unwrap_or(run.ordinal));
                Ok((
                    Some(run.id.clone()),
                    queued.iter().map(|run| run.id.clone()).collect(),
                ))
            })
            .await?;
        let Some(run_id) = run_id else {
            return Ok(());
        };
        for queued_id in queued {
            // It becomes the next turn instead.
            if self.dispatcher.is_edited(&queued_id) {
                continue;
            }
            let command = json!({
                "type": "queued-message.promote-to-steer",
                "commandId": format!(
                    "command:deferred-steer:{}:{}:{}",
                    queued_id.as_str(),
                    run_id.as_str(),
                    attempt_id.as_str()
                ),
                "threadId": thread_id,
                "queuedRunId": queued_id,
                "targetRunId": run_id,
            });
            warned("deferred steer", self.client(command).await);
        }
        Ok(())
    }

    /// Starts the queue once nothing else runs in the thread.
    pub(super) async fn start_queued_if_idle(&self, thread_id: &ThreadId) -> Result<(), Error> {
        let thread = thread_id.clone();
        let ready = self
            .view(move |view| {
                let runs = view.run_window(&thread, &[])?;
                Ok(runs
                    .iter()
                    .any(|run| run.status == RunStatus::Queued && run.queue_held != Some(true))
                    && !runs.iter().any(|run| {
                        matches!(
                            run.status,
                            RunStatus::Preparing
                                | RunStatus::Starting
                                | RunStatus::Running
                                | RunStatus::Waiting
                        )
                    }))
            })
            .await?;
        if ready {
            self.dispatcher
                .start_next_queued_run(thread_id, StartQueued::default())
                .await?;
        }
        Ok(())
    }
}

fn read_ended(
    view: &View<'_>,
    thread_id: &ThreadId,
    run_id: &RunId,
) -> Result<Option<Ended>, Error> {
    let Some(run) = view.run(thread_id, run_id)? else {
        return Ok(None);
    };
    if !is_terminal_run(run.status) {
        return Ok(None);
    }
    let delivery = view
        .conn()
        .prepare_cached(
            "SELECT 1 FROM messages WHERE run_id = ?1
               AND json_extract(body, '$.delegatedCompletion') IS NOT NULL LIMIT 1",
        )?
        .exists([run_id.as_str()])?;
    let window = view.run_window(thread_id, &[run_id])?;
    let queued: Vec<_> = window
        .iter()
        .filter(|run| run.status == RunStatus::Queued)
        .collect();
    let pending_steers = ["user_message", "notification"]
        .into_iter()
        .map(|kind| view.run_items_of_type(thread_id, run_id, kind))
        .collect::<Result<Vec<_>, _>>()?
        .iter()
        .flatten()
        .any(|item| item.item_status().as_str() == "pending");
    let held: BTreeSet<&RunId> = queued
        .iter()
        .filter(|run| run.queue_held == Some(true))
        .map(|run| &run.id)
        .collect();
    let latest_started = latest_started_run(&window, None).map(|run| &run.id) == Some(run_id);
    Ok(Some(Ended {
        delivery,
        held: !held.is_empty(),
        pending_steers,
        queued: queued.len() > held.len(),
        latest_started,
        run,
    }))
}
