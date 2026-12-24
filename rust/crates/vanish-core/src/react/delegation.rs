//! Delegated tasks after a commit: the child's result goes to its parent, the wake is offered,
//! the finished delegate's process is let go, and a stop or a lost continuation is carried
//! through the tasks.

use std::collections::BTreeSet;

use serde_json::json;
use vanish_contracts::{
    CommandId, OrchestrationV2AppThread, OrchestrationV2Command, OrchestrationV2ContextTransfer,
    OrchestrationV2ContextTransferType, OrchestrationV2ConversationMessage,
    OrchestrationV2DelegatedCompletionCohortDisposition, OrchestrationV2ProviderSession,
    OrchestrationV2Run, OrchestrationV2RunStatus as RunStatus, OrchestrationV2RuntimeRequest,
    OrchestrationV2RuntimeRequestResponseCapability as Capability, OrchestrationV2Subagent,
    OrchestrationV2SubagentOrigin, OrchestrationV2TurnItem,
    OrchestrationV2TurnItemStatus as ItemStatus, RunId, ThreadId,
};

use super::{Reactors, Timer, Waited, Waiting, command_id, read_view, warned};
use crate::Env;
use crate::decide::items::TurnItemExt as _;
use crate::decide::messages::is_undelivered_mailbox_steer;
use crate::decide::task_result::is_terminal_run;
use crate::decide::view::View;
use crate::dispatch::CommandSink;
use crate::effects::delegated_completion_text;
use crate::model::{Command, DomainEvent, Error, IdRequest, ServerCommand};
use crate::recovery::notes::delegated_delivery_start_retry;
use crate::sessions::Sessions;

/// The task is not over.
pub(super) fn is_working(status: ItemStatus) -> bool {
    matches!(
        status,
        ItemStatus::Pending | ItemStatus::Running | ItemStatus::Waiting
    )
}

/// What the parent's wake needs.
struct Offer {
    parent: ThreadId,
    parent_run: RunId,
    generation: u64,
    message_id: vanish_contracts::MessageId,
    task_ids: Vec<vanish_contracts::NodeId>,
    instance: vanish_contracts::ProviderInstanceId,
    /// When the last start failed, the earliest next one.
    not_before: Option<vanish_contracts::DateTimeUtc>,
}

impl Reactors {
    /// Gives the tasks of `child_id` their results when they have them.
    pub(super) async fn finalize_child(
        &self,
        child_id: &ThreadId,
        sync_run_id: Option<&RunId>,
    ) -> Result<(), Error> {
        let id = child_id.clone();
        let parent = self
            .view(move |view| {
                let parents: Vec<String> = {
                    let mut statement = view.conn().prepare_cached(
                        "SELECT thread_id FROM subagents
                         WHERE child_thread_id = ?1 AND owes = 1 LIMIT 1",
                    )?;
                    statement
                        .query_map([id.as_str()], |row| row.get(0))?
                        .collect::<Result<_, _>>()?
                };
                Ok(parents
                    .into_iter()
                    .next()
                    .and_then(|id| ThreadId::new(id).ok()))
            })
            .await?;
        let Some(parent_id) = parent else {
            return Ok(());
        };
        let done = self
            .dispatch_server(ServerCommand::DelegatedTaskFinalize {
                command_id: self.command_id("finalize")?,
                parent_thread_id: parent_id,
                child_thread_id: child_id.clone(),
                sync_run_id: sync_run_id.cloned(),
                settled_continuation_of: None,
            })
            .await?;
        // What the finished tasks no longer need.
        let mut finished = Vec::new();
        let mut result_run = None;
        for stored in done.stored_events {
            match stored.event {
                DomainEvent::SubagentUpdated(event) if event.payload.result.is_some() => {
                    finished.push(event.payload);
                }
                DomainEvent::ContextTransferCreated(event) => {
                    result_run = transfer_run(&event.payload).or(result_run);
                }
                _ => {}
            }
        }
        let Some(result_run) = result_run else {
            return Ok(());
        };
        if finished
            .iter()
            .any(|task| matches!(task.status, ItemStatus::Interrupted | ItemStatus::Cancelled))
        {
            warned(
                "dismissing a task's question",
                self.dismiss_questions(child_id, &result_run).await,
            );
        }
        warned(
            "releasing a delegate's session",
            self.release_sessions(child_id, &result_run).await,
        );
        Ok(())
    }

    /// Questions of the run a task ended with that only a next turn could answer.
    pub(super) async fn dismiss_questions(
        &self,
        child_id: &ThreadId,
        result_run: &RunId,
    ) -> Result<(), Error> {
        let id = child_id.clone();
        let result_run = result_run.clone();
        let questions = self
            .view(move |view| {
                let requests: Vec<OrchestrationV2RuntimeRequest> = view.bodies(
                    "records",
                    "SELECT body FROM records
                     WHERE thread_id = ?1 AND kind = 'request' AND status = 'pending'",
                    [id.as_str()],
                )?;
                let runs = view.runs(&id)?;
                let mut chain = BTreeSet::new();
                let mut current = runs.iter().find(|run| run.id == result_run);
                while let Some(run) = current
                    && chain.insert(run.id.clone())
                {
                    current = runs.iter().find(|other| {
                        Some(&other.id) == run.restart_continuation_of_run_id.as_ref()
                    });
                }
                let mut questions = Vec::new();
                for request in requests {
                    if request.kind.as_str() != "user_input"
                        || !matches!(request.response_capability, Capability::Message(_))
                    {
                        continue;
                    }
                    let node = view.record::<vanish_contracts::OrchestrationV2ExecutionNode>(
                        "node",
                        request.node_id.as_str(),
                    )?;
                    if node
                        .and_then(|node| node.run_id)
                        .is_some_and(|run| chain.contains(&run))
                    {
                        questions.push(request.id);
                    }
                }
                Ok(questions)
            })
            .await?;
        for request_id in questions {
            self.client(json!({
                "type": "thread.user-input.dismiss",
                "commandId": format!("command:system:delegated-task-question:{}", request_id.as_str()),
                "threadId": child_id,
                "requestId": request_id,
            }))
            .await?;
        }
        Ok(())
    }

    /// A finished delegate otherwise keeps its provider process until the idle timeout.
    async fn release_sessions(&self, child_id: &ThreadId, result_run: &RunId) -> Result<(), Error> {
        let id = child_id.clone();
        let sessions = self
            .view(move |view| {
                // Background tasks nobody awaits still die with the process.
                if view
                    .provider_threads(&id)?
                    .iter()
                    .any(|thread| !thread.pending_background_tasks.is_empty())
                    || view.run_window(&id, &[])?.iter().any(|run| {
                        matches!(
                            run.status,
                            RunStatus::Queued
                                | RunStatus::Preparing
                                | RunStatus::Starting
                                | RunStatus::Running
                                | RunStatus::Waiting
                        )
                    })
                {
                    return Ok(Vec::new());
                }
                Ok(view.provider_sessions(&id)?.to_vec())
            })
            .await?;
        // Shared processes unload their threads themselves; only a per-thread process lingers.
        let lingering: Vec<OrchestrationV2ProviderSession> = sessions
            .into_iter()
            .filter(|session| {
                !matches!(session.status.as_str(), "stopped" | "error")
                    && !session
                        .capabilities
                        .sessions
                        .supports_multiple_provider_threads_per_session
            })
            .collect();
        if lingering.is_empty() {
            return Ok(());
        }
        // A resumed subagent or a command past its wait limit can still report.
        let (_, facts) = self.sessions.facts().await;
        for session in lingering {
            if facts.get(&session.id).is_some_and(|facts| {
                facts.has_background_work || facts.running_detached_command == Some(true)
            }) {
                continue;
            }
            self.client(json!({
                "type": "provider-session.detach",
                "commandId": format!(
                    "command:system:delegated-task-release:{}:{}",
                    result_run.as_str(),
                    session.id.as_str()
                ),
                "threadId": child_id,
                "providerSessionId": session.id,
                "reason": "Delegated task finished.",
            }))
            .await?;
        }
        Ok(())
    }

    /// Offers the wake of every open delivery of the thread.
    pub(super) async fn offer_thread(
        &self,
        thread_id: &ThreadId,
        waiting: &mut Waiting,
    ) -> Result<(), Error> {
        let id = thread_id.clone();
        let runs = self
            .view(move |view| {
                let mut statement = view
                    .conn()
                    .prepare_cached("SELECT id FROM runs WHERE thread_id = ?1 AND owes = 1")?;
                let ids = statement
                    .query_map([id.as_str()], |row| row.get::<_, String>(0))?
                    .collect::<Result<Vec<_>, _>>()?;
                Ok(ids)
            })
            .await?;
        for run_id in runs.into_iter().filter_map(|id| RunId::new(id).ok()) {
            self.offer(thread_id, &run_id, waiting).await?;
        }
        Ok(())
    }

    /// Sends the wake a delivery reserved, unless it is already on its way.
    pub(super) async fn offer(
        &self,
        thread_id: &ThreadId,
        parent_run_id: &RunId,
        waiting: &mut Waiting,
    ) -> Result<(), Error> {
        let thread = thread_id.clone();
        let run = parent_run_id.clone();
        let Some(offer) = self
            .view(move |view| read_offer(view, &thread, &run))
            .await?
        else {
            return Ok(());
        };
        if let Some(at) = offer.not_before
            && at > self.env.clock.now()
        {
            waiting
                .timers
                .insert((at, Timer::Offer(offer.parent, offer.parent_run)));
            return Ok(());
        }
        // The interrupted turn is already cancelled: a result sent now would start in its place.
        let thread = offer.parent.clone();
        let unsettled: Vec<String> = self
            .view(move |view| {
                let mut statement = view.conn().prepare_cached(
                    "SELECT id FROM outbox WHERE thread_id = ?1
                       AND status IN ('pending', 'running') AND type = 'provider-runtime.continue'",
                )?;
                Ok(statement
                    .query_map([thread.as_str()], |row| row.get(0))?
                    .collect::<Result<_, _>>()?)
            })
            .await?;
        if !unsettled.is_empty() {
            let store = self.env.store.clone();
            let thread = offer.parent.clone();
            waiting.waits.spawn(async move {
                let settled = store.restart_continuations_settled(&thread).await;
                warned("waiting for a restart continuation", settled);
                Waited::Offer(thread, offer.parent_run)
            });
            return Ok(());
        }
        let enabled = self
            .sessions
            .adapter(&offer.instance)
            .is_some_and(|adapter| adapter.enabled());
        if !enabled {
            // Nothing can run the wake: the results wait for `task_status`.
            for task_id in offer.task_ids {
                self.client(json!({
                    "type": "delegated_task.completion-delivery.dispose",
                    "commandId": self.command_id("dispose-disabled")?,
                    "parentThreadId": offer.parent,
                    "taskId": task_id,
                }))
                .await?;
            }
            return Ok(());
        }
        let ids: Vec<&str> = offer.task_ids.iter().map(|id| id.as_str()).collect();
        self.client(json!({
            "type": "message.dispatch",
            "commandId": self.command_id("delegated-completion")?,
            "threadId": offer.parent,
            "messageId": offer.message_id,
            "text": delegated_completion_text(&ids),
            "attachments": [],
            "dispatchMode": { "type": "queue_after_active" },
            "createdBy": "agent",
            "creationSource": "server",
            "delegatedCompletion": {
                "parentRunId": offer.parent_run,
                "generation": offer.generation,
                "taskIds": offer.task_ids,
            },
        }))
        .await
    }
}

fn transfer_run(transfer: &OrchestrationV2ContextTransfer) -> Option<RunId> {
    (transfer.r#type == OrchestrationV2ContextTransferType::SubagentResult)
        .then(|| transfer.source_point.run_id.clone())
        .flatten()
}

fn read_offer(
    view: &View<'_>,
    thread_id: &ThreadId,
    parent_run_id: &RunId,
) -> Result<Option<Offer>, Error> {
    let Some(thread) = view.thread(thread_id)? else {
        return Ok(None);
    };
    let Some(parent_run) = view.run(thread_id, parent_run_id)? else {
        return Ok(None);
    };
    let Some(cohort) = &parent_run.delegated_completion else {
        return Ok(None);
    };
    let Some(delivery) = cohort.delivery.clone().filter(|delivery| {
        cohort.disposition == OrchestrationV2DelegatedCompletionCohortDisposition::Open
            && !delivery.task_ids.is_empty()
    }) else {
        return Ok(None);
    };
    if thread.archived_at.is_some() || thread.deleted_at.is_some() {
        return Ok(None);
    }
    // A wake already sent is only sent again when its run ended without reading it.
    if let Some(message) = view.message(&delivery.message_id)?
        && !is_undelivered_mailbox_steer(view, thread_id, &message)?
    {
        return Ok(None);
    }
    let Some(provider_thread) = &parent_run.provider_thread_id else {
        return Ok(None);
    };
    if view
        .provider_threads(thread_id)?
        .iter()
        .all(|thread| &thread.id != provider_thread)
    {
        return Ok(None);
    }
    let not_before = retry_time(view, thread_id, parent_run_id, &delivery.task_ids)?;
    Ok(Some(Offer {
        parent: thread_id.clone(),
        parent_run: parent_run_id.clone(),
        generation: delivery.generation,
        message_id: delivery.message_id,
        task_ids: delivery.task_ids,
        instance: parent_run.provider_instance_id,
        not_before,
    }))
}

/// A wake that failed to start before is tried again after a pause.
fn retry_time(
    view: &View<'_>,
    thread_id: &ThreadId,
    parent_run_id: &RunId,
    task_ids: &[vanish_contracts::NodeId],
) -> Result<Option<vanish_contracts::DateTimeUtc>, Error> {
    let messages: Vec<OrchestrationV2ConversationMessage> = view.bodies(
        "messages",
        "SELECT body FROM messages WHERE thread_id = ?1
           AND json_extract(body, '$.delegatedCompletion.parentRunId') = ?2",
        [thread_id.as_str(), parent_run_id.as_str()],
    )?;
    let mut runs: Vec<OrchestrationV2Run> = Vec::new();
    let mut turns = Vec::new();
    for message in &messages {
        let Some(run_id) = &message.run_id else {
            continue;
        };
        let Some(run) = view.run(thread_id, run_id)? else {
            continue;
        };
        if run.user_message_id == message.id {
            turns.extend(view.run_records(thread_id, "provider_turn", &run.id)?);
            runs.push(run);
        }
    }
    let Some(last) = runs
        .iter()
        .filter(|run| is_terminal_run(run.status))
        .max_by_key(|run| run.ordinal)
    else {
        return Ok(None);
    };
    let items = view.run_items_of_type(thread_id, &last.id, "error")?;
    let retry = delegated_delivery_start_retry(
        last,
        parent_run_id,
        task_ids,
        &runs,
        &messages,
        &turns,
        &items,
    );
    Ok(retry
        .zip(last.completed_at)
        .and_then(|((_, delay), ended)| {
            let at = ended
                .epoch_millis()
                .saturating_add(i64::try_from(delay).unwrap_or(i64::MAX));
            vanish_contracts::DateTimeUtc::from_epoch_millis(at).ok()
        }))
}

/// Whether a finished delegate still has something a stop would end (`childNeedsStop`).
fn child_needs_stop(view: &View<'_>, child: &OrchestrationV2AppThread) -> Result<bool, Error> {
    if child.deleted_at.is_some() {
        return Ok(false);
    }
    let runs = view.runs(&child.id)?;
    let stoppable = runs.iter().any(|run| {
        matches!(
            run.status,
            RunStatus::Preparing | RunStatus::Starting | RunStatus::Running | RunStatus::Queued
        ) || run
            .delegated_completion
            .as_ref()
            .is_some_and(|cohort| cohort.delivery.is_some())
    });
    let armed = child.limit_recovery.as_ref().and_then(Option::as_ref);
    let recovering = runs
        .iter()
        .rev()
        .find(|run| run.status != RunStatus::Queued)
        .is_some_and(|latest| {
            latest.status == RunStatus::Cancelled
                || (latest.status == RunStatus::Failed
                    && (latest.restart_continuation_of_run_id.is_some()
                        || armed
                            .is_none_or(|armed| armed.run_id != latest.id || armed.auto_resume)))
        });
    if stoppable
        || recovering
        || armed.is_some_and(|armed| armed.auto_resume)
        || child
            .pull_requests
            .iter()
            .flatten()
            .any(|link| link.watch.is_some())
    {
        return Ok(true);
    }
    let subagents = view.subagents(&child.id)?;
    let tasks_pending = subagents.iter().any(|task| match task.origin {
        OrchestrationV2SubagentOrigin::ProviderNative => {
            task.run_id.is_some() && is_working(task.status)
        }
        OrchestrationV2SubagentOrigin::AppOwned => {
            is_working(task.status)
                || (task.run_id.is_some()
                    && !task.completion_delivery.as_ref().is_some_and(|delivery| {
                        matches!(
                            delivery.state.as_str(),
                            "acknowledged" | "delivered" | "disposed"
                        )
                    }))
        }
    });
    if tasks_pending
        || view
            .provider_threads(&child.id)?
            .iter()
            .any(|thread| !thread.pending_background_tasks.is_empty())
    {
        return Ok(true);
    }
    Ok(view
        .open_turn_items(&child.id)?
        .iter()
        .any(|item| match item {
            OrchestrationV2TurnItem::LinkRequest(item) => item.link_status.as_str() == "pending",
            _ => crate::decide::background::BACKGROUND_ITEM_TYPES.contains(&item.item_type()),
        }))
}

/// What to do with one delegated task when its parent stops.
enum StopStep {
    Remote(ServerCommand),
    Child {
        thread_id: ThreadId,
        stop: bool,
        has_tasks: bool,
    },
}

/// Stops the delegated tasks of a thread and theirs, for the `delegated-tasks.stop` effect
/// (`stopDelegatedTasks`). Every task is tried; the first failure is returned.
pub async fn stop_delegated_tasks(
    env: &Env,
    commands: &dyn CommandSink,
    thread_id: &ThreadId,
    command_id_of_stop: &CommandId,
    reason: Option<&str>,
) -> Result<(), Error> {
    let mut failure = None;
    let mut threads = vec![thread_id.clone()];
    let mut stopped = BTreeSet::new();
    while let Some(parent_id) = threads.pop() {
        let parent = parent_id.clone();
        let stop_id = command_id_of_stop.clone();
        let why = reason.map(str::to_owned);
        let steps = read_view(env, move |view| {
            stop_steps(view, &parent, &stop_id, why.as_deref())
        })
        .await?;
        for step in steps {
            let sent = match step {
                StopStep::Remote(command) => commands
                    .dispatch(Command::Server(Box::new(command)))
                    .await
                    .map(drop),
                StopStep::Child {
                    thread_id,
                    stop,
                    has_tasks,
                } => {
                    // Follow-up tasks reuse a child thread: its subtree is walked once.
                    if !stopped.insert(thread_id.clone()) {
                        continue;
                    }
                    if has_tasks {
                        threads.push(thread_id.clone());
                    }
                    if !stop {
                        continue;
                    }
                    let mut command = json!({
                        "type": "thread.stop",
                        "commandId": format!(
                            "{}:stop:{}",
                            command_id_of_stop.as_str(),
                            thread_id.as_str()
                        ),
                        "threadId": thread_id,
                        "stopDelegatedTasks": false,
                    });
                    if let Some(reason) = reason {
                        command["reason"] = json!(reason);
                    }
                    send_client(commands, command).await
                }
            };
            if let Err(error) = sent {
                tracing::warn!(%error, thread = parent_id.as_str(), "unable to stop a delegated task");
                failure.get_or_insert(error);
            }
        }
    }
    failure.map_or(Ok(()), Err)
}

fn stop_steps(
    view: &View<'_>,
    parent_id: &ThreadId,
    stop_id: &CommandId,
    reason: Option<&str>,
) -> Result<Vec<StopStep>, Error> {
    let subagents = view.subagents(parent_id)?;
    let active: BTreeSet<&ThreadId> = subagents
        .iter()
        .filter(|task| {
            task.origin == OrchestrationV2SubagentOrigin::AppOwned && is_working(task.status)
        })
        .filter_map(|task| task.child_thread_id.as_ref())
        .collect();
    let mut steps = Vec::new();
    for task in subagents.iter() {
        if task.origin != OrchestrationV2SubagentOrigin::AppOwned {
            continue;
        }
        let Some(child_id) = &task.child_thread_id else {
            if let Some(command) = stop_remote(parent_id, task, stop_id, reason)? {
                steps.push(StopStep::Remote(command));
            }
            continue;
        };
        let Some(child) = view.thread(child_id)? else {
            continue;
        };
        let (stop, has_tasks) = if active.contains(child_id) {
            (true, true)
        } else {
            (
                child_needs_stop(view, &child)?,
                view.subagents(child_id)?
                    .iter()
                    .any(|task| task.origin == OrchestrationV2SubagentOrigin::AppOwned),
            )
        };
        steps.push(StopStep::Child {
            thread_id: child_id.clone(),
            stop,
            has_tasks,
        });
    }
    Ok(steps)
}

/// A task on another server ends here; its follower then stops it there. One with its result
/// keeps it, but its thread there may run follow-up work.
fn stop_remote(
    parent_id: &ThreadId,
    task: &OrchestrationV2Subagent,
    stop_id: &CommandId,
    reason: Option<&str>,
) -> Result<Option<ServerCommand>, Error> {
    if task.remote_child.is_none() {
        return Ok(None);
    }
    let command_id = command_id(format!("{}:stop:{}", stop_id.as_str(), task.id.as_str()))?;
    Ok(Some(if task.result.is_none() {
        ServerCommand::DelegatedTaskRemoteComplete {
            command_id,
            parent_thread_id: parent_id.clone(),
            task_id: task.id.clone(),
            status: "interrupted".to_owned(),
            result: reason.map_or_else(
                || "Stopped with its parent.".to_owned(),
                |reason| format!("Stopped with its parent: {reason}"),
            ),
            executed_model: None,
            remote_result_run_id: None,
            stopped_there: None,
            stop_count: None,
        }
    } else {
        ServerCommand::DelegatedTaskRemoteStop {
            command_id,
            parent_thread_id: parent_id.clone(),
            task_id: task.id.clone(),
        }
    }))
}

async fn send_client(commands: &dyn CommandSink, command: serde_json::Value) -> Result<(), Error> {
    let command: OrchestrationV2Command =
        serde_json::from_value(command).map_err(|error| Error::StoredRecord {
            table: "outbox",
            cause: error.to_string(),
        })?;
    commands
        .dispatch(Command::Client(Box::new(command)))
        .await
        .map(drop)
}

/// Catches a delegated task up after a continuation was declined or its run's capture settled
/// (`recoverDelegatedTask`). The completion wake itself follows from the committed rows.
pub async fn recover_delegated_task(
    env: &Env,
    sessions: &Sessions,
    commands: &dyn CommandSink,
    thread_id: &ThreadId,
    source_run_id: Option<&RunId>,
    completed_run_id: Option<&RunId>,
) -> Result<(), Error> {
    let fresh = |name: &str| {
        command_id(env.ids.allocate(IdRequest::Command {
            fixture_name: "reaction",
            command_name: name,
        }))
    };
    let thread = thread_id.clone();
    let source = source_run_id.cloned();
    let completed = completed_run_id.cloned();
    let (parent, wake, abandoned) = read_view(env, move |view| {
        let parent = view.thread(&thread)?.and_then(|child| {
            let lineage = &child.lineage;
            (lineage.relationship_to_parent.map(|kind| kind.as_str()) == Some("subagent"))
                .then(|| lineage.parent_thread_id.clone())
                .flatten()
        });
        // A continuation that made no run leaves no retry to take over its source's load.
        let abandoned = match &source {
            Some(source) => {
                let runs = view.runs(&thread)?;
                runs.iter()
                    .find(|run| run.id == *source)
                    .filter(|_| {
                        runs.iter()
                            .all(|run| run.restart_continuation_of_run_id.as_ref() != Some(source))
                    })
                    .cloned()
            }
            None => None,
        };
        let wake = match &completed {
            Some(run_id) => view
                .run(&thread, run_id)?
                .map(|run| view.message(&run.user_message_id))
                .transpose()?
                .flatten()
                .is_some_and(|message| message.delegated_completion.is_some()),
            None => false,
        };
        Ok((parent, wake, abandoned))
    })
    .await?;
    if let Some(run_id) = completed_run_id.filter(|_| wake) {
        commands
            .dispatch(Command::Server(Box::new(
                ServerCommand::DelegatedTaskDeliverySettle {
                    command_id: fresh("settle-delivery")?,
                    parent_thread_id: thread_id.clone(),
                    run_id: run_id.clone(),
                },
            )))
            .await?;
    }
    if let Some(run) = abandoned {
        end_restart_load(env, sessions, &run).await?;
    }
    if let Some(parent_thread_id) = parent {
        commands
            .dispatch(Command::Server(Box::new(
                ServerCommand::DelegatedTaskFinalize {
                    command_id: fresh("finalize")?,
                    parent_thread_id,
                    child_thread_id: thread_id.clone(),
                    sync_run_id: None,
                    settled_continuation_of: source_run_id.cloned(),
                },
            )))
            .await?;
    }
    Ok(())
}

/// Ends the work a restart continuation's load kept running, once its run is over with no retry.
pub(super) async fn end_restart_load(
    env: &Env,
    sessions: &Sessions,
    run: &OrchestrationV2Run,
) -> Result<(), Error> {
    let Some(provider_thread_id) = run.provider_thread_id.clone() else {
        return Ok(());
    };
    let thread = run.thread_id.clone();
    let session_id = read_view(env, move |view| {
        Ok(view
            .provider_threads(&thread)?
            .iter()
            .find(|thread| thread.id == provider_thread_id)
            .and_then(|thread| thread.provider_session_id.clone()))
    })
    .await?;
    if let Some(session_id) = session_id
        && let Some(session) = sessions.get(&session_id, &run.thread_id).await
    {
        // A retry that ended before its start left the load with the run it retries.
        if let Some(source) = &run.restart_continuation_of_run_id {
            session
                .retry_restart_load(source.clone(), run.id.clone())
                .await;
        }
        session.end_restart_load(run.id.clone()).await;
    }
    Ok(())
}
