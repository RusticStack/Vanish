use std::collections::HashSet;

use vanish_contracts::{
    CommandId, NodeId, OrchestrationV2Command, OrchestrationV2CommandQueuedRunCancel,
    OrchestrationV2CommandRunInterrupt, OrchestrationV2CommandThreadStop,
    OrchestrationV2DelegatedCompletionTaskDeliveryState as DeliveryState, OrchestrationV2Run,
    OrchestrationV2RunStatus as RunStatus, OrchestrationV2Subagent,
    OrchestrationV2SubagentOrigin as Origin, OrchestrationV2ThreadReference,
    OrchestrationV2TurnItem, OrchestrationV2TurnItemStatus as ItemStatus, RunId, ThreadId, lit,
};
use vanish_db::rusqlite::Connection;

use super::task::ChildRecords;
use super::wait::continuation_pending;
use super::{ThreadError, Threads, live};
use crate::decide::View;
use crate::decide::background::{BACKGROUND_ITEM_TYPES, task_id};
use crate::decide::items::TurnItemExt as _;
use crate::decide::task_result::is_terminal_run;
use crate::decide::thread_state::is_active_run;
use crate::model::{Command, DispatchOptions, DispatchResult, Error};
use crate::recovery::notes::{
    delegated_task_awaits_work, delegated_task_runs, latest_restart_continuation, run_outcome,
};
use crate::store::reads;

/// Stops the turn of a chat.
#[derive(Debug, Clone)]
pub struct Interrupt {
    pub thread_id: ThreadId,
    pub command_id: CommandId,
    /// Only this run: a newer one is left alone.
    pub run_id: Option<RunId>,
    pub reason: Option<String>,
    /// The chat whose agent asked.
    pub stopped_by: Option<OrchestrationV2ThreadReference>,
    /// Stops the run that continues the named one after a restart.
    pub follow_restart: bool,
}

#[derive(Debug, Clone)]
pub enum Interrupted {
    Requested {
        run: Box<OrchestrationV2Run>,
        dispatch: DispatchResult,
    },
    NoActiveRun,
    AlreadyEnded(Box<OrchestrationV2Run>),
}

/// Stops the tasks a chat delegated, and theirs.
#[derive(Debug, Clone)]
pub struct StopTasks {
    pub thread_id: ThreadId,
    /// Each stop is `{command_id}:stop:{thread}`.
    pub command_id: CommandId,
    pub reason: Option<String>,
    pub stopped_by: Option<OrchestrationV2ThreadReference>,
}

fn is_working(status: ItemStatus) -> bool {
    matches!(
        status,
        ItemStatus::Pending | ItemStatus::Running | ItemStatus::Waiting
    )
}

/// The run an interrupt is about, and whether it still owes a turn.
enum Aim {
    Cancel(OrchestrationV2Run),
    Interrupt(OrchestrationV2Run),
    Ended(OrchestrationV2Run),
    Refused(RunId),
    Nothing,
}

fn aim(conn: &Connection, input: &Interrupt) -> Result<Aim, ThreadError> {
    live(conn, &input.thread_id)?;
    let view = View::new(conn);
    let active = || -> Result<Option<OrchestrationV2Run>, Error> {
        let mut live = view.live_runs(&input.thread_id)?;
        live.retain(is_active_run);
        Ok(live.pop())
    };
    let Some(run_id) = &input.run_id else {
        return Ok(active()?.map_or(Aim::Nothing, Aim::Interrupt));
    };
    let named = view
        .run(&input.thread_id, run_id)?
        .ok_or_else(|| ThreadError::RunNotFound {
            thread_id: input.thread_id.clone(),
            run_id: run_id.clone(),
        })?;
    if input.follow_restart {
        let runs = view.runs(&input.thread_id)?;
        let run = latest_restart_continuation(&runs, &named).clone();
        if run.status == RunStatus::Queued {
            return Ok(Aim::Cancel(run));
        }
        if is_active_run(&run) {
            let newer = runs
                .iter()
                .any(|other| other.ordinal > run.ordinal && is_active_run(other));
            return Ok(if newer {
                Aim::Refused(run.id)
            } else {
                Aim::Interrupt(run)
            });
        }
        // The dispatcher knows a stop of a run whose continuation has not started.
        return Ok(if continuation_pending(&view, &run.id)? {
            Aim::Interrupt(run)
        } else {
            Aim::Ended(run)
        });
    }
    if is_terminal_run(named.status) {
        return Ok(Aim::Ended(named));
    }
    if named.status == RunStatus::Queued {
        return Ok(Aim::Cancel(named));
    }
    Ok(match active()? {
        Some(run) if run.id == named.id => Aim::Interrupt(run),
        _ => Aim::Refused(named.id),
    })
}

/// Whether `thread.stop` would change the child. A clause missing here leaves that work running.
fn needs_stop(conn: &Connection, thread_id: &ThreadId) -> Result<bool, Error> {
    let view = View::new(conn);
    let Some(thread) = view
        .thread(thread_id)?
        .filter(|thread| thread.deleted_at.is_none())
    else {
        return Ok(false);
    };
    let live = view.live_runs(thread_id)?;
    let recovery = thread.limit_recovery.as_ref().and_then(Option::as_ref);
    if live.iter().any(|run| run.status != RunStatus::Waiting)
        || !view.open_delivery_messages(thread_id)?.is_empty()
        || recovery.is_some_and(|recovery| recovery.auto_resume)
        || thread
            .pull_requests
            .iter()
            .flatten()
            .any(|link| link.watch.is_some())
    {
        return Ok(true);
    }
    let latest = view.latest_unqueued_run(thread_id)?;
    let recovers = latest.as_ref().is_some_and(|run| {
        run.status == RunStatus::Cancelled
            || (run.status == RunStatus::Failed
                && (run.restart_continuation_of_run_id.is_some()
                    || recovery
                        .is_none_or(|recovery| recovery.run_id != run.id || recovery.auto_resume)))
    });
    if recovers {
        return Ok(true);
    }
    let open_task = view.subagents(thread_id)?.iter().any(|task| {
        let undelivered = task.run_id.is_some()
            && !task.completion_delivery.as_ref().is_some_and(|delivery| {
                matches!(
                    delivery.state,
                    DeliveryState::Acknowledged
                        | DeliveryState::Delivered
                        | DeliveryState::Disposed
                )
            });
        match task.origin {
            Origin::ProviderNative => task.run_id.is_some() && is_working(task.status),
            Origin::AppOwned => is_working(task.status) || undelivered,
        }
    });
    if open_task {
        return Ok(true);
    }
    let items = view.open_turn_items(thread_id)?;
    let asks = items.iter().any(|item| {
        matches!(item, OrchestrationV2TurnItem::LinkRequest(item)
            if item.link_status.as_str() == "pending")
    });
    if asks {
        return Ok(true);
    }
    // Only an ended turn leaves work behind.
    let Some(latest) = latest else {
        return Ok(false);
    };
    if latest.status == RunStatus::RolledBack {
        return Ok(false);
    }
    let background = items.iter().any(|item| {
        BACKGROUND_ITEM_TYPES.contains(&item.item_type())
            && !matches!(item, OrchestrationV2TurnItem::DynamicTool(tool)
                if tool.input.get("persistent") == Some(&serde_json::Value::Bool(true)))
    });
    let tasks = view
        .provider_threads(thread_id)?
        .iter()
        .filter(|thread_of| {
            thread
                .active_provider_thread_id
                .as_ref()
                .is_none_or(|id| thread_of.id == *id)
        })
        .flat_map(|thread| &thread.pending_background_tasks)
        .any(|task| !task_id(task).is_empty());
    Ok(background || tasks)
}

fn app_tasks(conn: &Connection, thread_id: &ThreadId) -> Result<Vec<(ThreadId, bool)>, Error> {
    let mut children: Vec<(ThreadId, bool)> = Vec::new();
    for task in reads::subagents(conn, thread_id)? {
        let (Origin::AppOwned, Some(child)) = (task.origin, task.child_thread_id) else {
            continue;
        };
        let working = is_working(task.status);
        // Follow-up tasks reuse a child thread; its tree is walked once.
        match children.iter_mut().find(|(known, _)| *known == child) {
            Some((_, active)) => *active |= working,
            None => children.push((child, working)),
        }
    }
    Ok(children)
}

impl Threads {
    /// Asks the running turn to stop, or takes a queued one out of the queue.
    pub async fn interrupt(&self, input: Interrupt) -> Result<Interrupted, ThreadError> {
        let read = input.clone();
        let aim = self
            .env
            .store
            .read(move |conn| Ok(aim(conn, &read)))
            .await??;
        let (run, command) = match aim {
            Aim::Nothing => return Ok(Interrupted::NoActiveRun),
            Aim::Ended(run) => return Ok(Interrupted::AlreadyEnded(Box::new(run))),
            Aim::Refused(run_id) => {
                return Err(ThreadError::NotInterruptible {
                    thread_id: input.thread_id,
                    run_id,
                });
            }
            Aim::Cancel(run) => {
                let command = OrchestrationV2Command::QueuedRunCancel(
                    OrchestrationV2CommandQueuedRunCancel {
                        r#type: lit::QueuedRunCancel,
                        command_id: input.command_id,
                        thread_id: input.thread_id,
                        run_id: run.id.clone(),
                    },
                );
                (run, command)
            }
            Aim::Interrupt(run) => {
                let command =
                    OrchestrationV2Command::RunInterrupt(OrchestrationV2CommandRunInterrupt {
                        r#type: lit::RunInterrupt,
                        command_id: input.command_id,
                        thread_id: input.thread_id,
                        run_id: run.id.clone(),
                        reason: input.reason,
                        stopped_by: input.stopped_by,
                        hold_queue: None,
                    });
                (run, command)
            }
        };
        Ok(Interrupted::Requested {
            run: Box::new(run),
            dispatch: self.dispatch(command).await?,
        })
    }

    /// Stops every chat the thread delegated work to, and the ones below. A child that cannot be
    /// stopped does not keep the others running; the first error is returned at the end.
    pub async fn stop_tasks(&self, input: &StopTasks) -> Result<(), ThreadError> {
        let mut first_error = None;
        let mut stopped = HashSet::new();
        let mut parents = vec![input.thread_id.clone()];
        while let Some(parent) = parents.pop() {
            let id = parent.clone();
            let children = match self.env.store.read(move |conn| app_tasks(conn, &id)).await {
                Ok(children) => children,
                Err(error) if parent == input.thread_id => return Err(error.into()),
                Err(error) => {
                    tracing::warn!(thread = %parent, %error, "Unable to stop a delegated task");
                    first_error.get_or_insert(error);
                    continue;
                }
            };
            for (child, active) in children {
                if !stopped.insert(child.clone()) {
                    continue;
                }
                match self.stop_child(input, &child, active).await {
                    Ok(()) => parents.push(child),
                    Err(error) => {
                        tracing::warn!(%parent, thread = %child, %error, "Unable to stop a delegated task");
                        first_error.get_or_insert(error);
                    }
                }
            }
        }
        first_error.map_or(Ok(()), |error| Err(error.into()))
    }

    async fn stop_child(
        &self,
        input: &StopTasks,
        child: &ThreadId,
        active: bool,
    ) -> Result<(), Error> {
        let id = child.clone();
        if !active
            && !self
                .env
                .store
                .read(move |conn| needs_stop(conn, &id))
                .await?
        {
            return Ok(());
        }
        let command_id = CommandId::new(format!("{}:stop:{child}", input.command_id))
            .unwrap_or_else(|_| input.command_id.clone());
        self.dispatch(stop_command(
            command_id,
            child.clone(),
            input.reason.clone(),
            input.stopped_by.clone(),
        ))
        .await
        .map(|_| ())
    }

    /// Cancels the task `task_id` of `parent`: stops what it delegated, then its thread, and
    /// records on the task which run the cancel stopped, in the same commit as that Stop.
    pub async fn cancel_task(
        &self,
        parent: &ThreadId,
        task_id: &NodeId,
        child: &ThreadId,
        command_id: CommandId,
        reason: Option<String>,
    ) -> Result<(), ThreadError> {
        let stopped_by = Some(OrchestrationV2ThreadReference {
            thread_id: parent.clone(),
            environment_id: None,
            title: None,
        });
        self.stop_tasks(&StopTasks {
            thread_id: child.clone(),
            command_id: command_id.clone(),
            reason: reason.clone(),
            stopped_by: stopped_by.clone(),
        })
        .await?;
        let (parent, task, thread) = (parent.clone(), task_id.clone(), child.clone());
        let now = self.env.clock.now();
        let cancelled_task = self
            .env
            .store
            .read(move |conn| cancelled_task(conn, &parent, &task, &thread))
            .await?
            .map(|mut task| {
                task.updated_at = now;
                task
            });
        self.commands
            .dispatch_with(
                Command::from(stop_command(command_id, child.clone(), reason, stopped_by)),
                DispatchOptions {
                    mode_limit: self.limit,
                    cancelled_task,
                },
            )
            .await?;
        Ok(())
    }
}

/// Stops one thread and leaves its delegated tasks to the caller, who stops them first.
fn stop_command(
    command_id: CommandId,
    thread_id: ThreadId,
    reason: Option<String>,
    stopped_by: Option<OrchestrationV2ThreadReference>,
) -> OrchestrationV2Command {
    OrchestrationV2Command::ThreadStop(OrchestrationV2CommandThreadStop {
        r#type: lit::ThreadStop,
        command_id,
        thread_id,
        reason,
        stopped_by,
        stop_delegated_tasks: Some(false),
    })
}

/// The task with the run its cancel stops, while it is still open.
fn cancelled_task(
    conn: &Connection,
    parent: &ThreadId,
    task_id: &NodeId,
    child: &ThreadId,
) -> Result<Option<Box<OrchestrationV2Subagent>>, Error> {
    let Some(mut task) = reads::subagent(conn, task_id)?.filter(|task| {
        task.thread_id == *parent
            && task.origin == Origin::AppOwned
            && task.child_thread_id.as_ref() == Some(child)
            && is_working(task.status)
    }) else {
        return Ok(None);
    };
    let Some(records) = ChildRecords::read(&View::new(conn), child)? else {
        return Ok(None);
    };
    let runs: Vec<&OrchestrationV2Run> = records.runs.iter().collect();
    let progress = records.progress(false);
    let follow_up = runs
        .iter()
        .filter(|run| run.delegated_task_id.as_ref() == Some(task_id))
        .max_by_key(|run| run.ordinal);
    let unsettled = match follow_up {
        None => {
            records.task_that_started_it() == Some(task_id)
                && progress.state != crate::decide::task_result::ProgressState::ResultAvailable
        }
        Some(run) => {
            !is_terminal_run(run_outcome(run))
                || delegated_task_awaits_work(
                    &delegated_task_runs(&records.runs, &records.messages, task_id),
                    &records.subagents,
                    &records.provider_threads,
                )
        }
    };
    if !unsettled {
        return Ok(None);
    }
    let working = runs
        .iter()
        .filter(|run| !is_terminal_run(run.status))
        .max_by_key(|run| run.ordinal);
    let run = follow_up.or(working).copied().or(progress.result_run);
    Ok(run.map(|run| {
        task.cancelled_run_id = Some(run.id.clone());
        Box::new(task)
    }))
}
