//! One run of a task, the timer's look at what is due, and recovery after a restart.

use std::path::PathBuf;
use std::time::Duration;

use jiff::{Timestamp, ZonedDateTime};
use vanish_contracts as wire;
use vanish_db::rusqlite::params;
use vanish_terminal::process::{self, OutputMode, RunError, RunInput, TimeoutBehavior};
use wire::ScheduledTaskRunStatus as Status;
use wire::ScheduledTaskThreadMode as ThreadMode;
use wire::{ScheduledTaskSendMode as SendMode, ThreadId};

use super::store::{self, Record, RunKey};
use super::{ScheduledTasks, TaskError, next_run_at, thread_mode, webhook};
use crate::host::{HostError, Launch, Message, Occurrence, TurnChange};
use crate::schedule::{self, When};
use crate::time;

const HELD_OCCURRENCE: &str = "A previous occurrence is held in the thread queue. Resume or remove it to run this task again.";
const INTERRUPTED: &str = "Run was interrupted by a server restart.";
const MISSED: &str = "Missed a scheduled run because the server was not running at that time.";
const RUNNING: &str = "Schedule task is already running.";
const GATE_TIMEOUT: Duration = Duration::from_secs(60);
const RECEIPT_RETRY: Duration = Duration::from_secs(60);

#[derive(Debug, Clone)]
pub(super) enum Trigger {
    /// `slot` is the time of day this is still on time for, after a missed one.
    Scheduled {
        slot: Option<Timestamp>,
    },
    Manual,
    Webhook {
        delivery_id: String,
        prompt: String,
    },
}

#[derive(Debug)]
pub(super) enum Ran {
    Done(Option<ThreadId>),
    /// The original command is still awaiting a readable receipt.
    Pending,
    /// A queued delivery the task no longer takes.
    Refused(&'static str),
}

const NOTHING: Ran = Ran::Done(None);

pub(super) fn command_id(task: &str, delivery_id: &str) -> String {
    format!("scheduled-task:{task}:webhook:{delivery_id}")
}

pub(super) fn message_id(task: &str, delivery_id: &str) -> String {
    format!("scheduled-task-message:{task}:webhook:{delivery_id}")
}

fn run_ids(id: &str, key: RunKey) -> (String, String) {
    let RunKey { millis, scheduled } = key;
    let kind = if scheduled { "scheduled" } else { "manual" };
    (
        format!("scheduled-task:{id}:{millis}:{kind}"),
        format!("scheduled-task-message:{id}:{millis}:{kind}"),
    )
}

/// Holds a task while a run of it is being started.
struct Starting<'a>(&'a ScheduledTasks, String);

impl Drop for Starting<'_> {
    fn drop(&mut self) {
        self.0.memory().starting.remove(&self.1);
        self.0.inner.wake.notify_one();
    }
}

/// The next time after the run that started at `task.last_run_at`.
fn next_after_run(
    task: &wire::ScheduledTask,
    now: &jiff::ZonedDateTime,
    interval_due: Option<&str>,
) -> Option<String> {
    let when = When::from(&task.schedule);
    let Some(started) = task.last_run_at.as_deref().and_then(time::parse) else {
        return next_run_at(task.enabled, &when, now, interval_due);
    };
    let from = match when {
        When::Once { .. } => started,
        _ => started.max(now.timestamp()),
    };
    next_run_at(
        task.enabled,
        &when,
        &from.to_zoned_datetime(now.time_zone().clone()),
        interval_due,
    )
}

/// What a finished dispatch writes on the task.
struct Finished {
    started: String,
    thread: Result<(ThreadId, bool), HostError>,
    message: String,
    scheduled: bool,
}

fn record_finished(
    record: &mut Record,
    finished: &Finished,
    active: &wire::ScheduledTask,
    now: &jiff::ZonedDateTime,
) -> bool {
    let task = &mut record.task;
    if task.last_run_status != Status::Running
        || task.last_run_at.as_deref() != Some(finished.started.as_str())
    {
        return false;
    }
    // An unscheduled run starts a fresh interval, unless an edit during it saved a new slot.
    let keep_slot = finished.scheduled
        || !schedule::same(&When::from(&active.schedule), &When::from(&task.schedule));
    let due = task.next_run_at.clone().filter(|_| keep_slot);
    task.next_run_at = next_after_run(task, now, due.as_deref());
    task.updated_at = time::iso(now.timestamp());
    task.run_count += 1;
    record.command = None;
    match &finished.thread {
        Ok((thread, queued)) => {
            task.last_run_status = Status::Succeeded;
            task.last_run_error = None;
            task.last_run_queued = Some(*queued);
            record.pending_outcome = Some((thread.clone(), finished.message.clone()));
        }
        Err(error) => {
            task.last_run_status = Status::Failed;
            task.last_run_error = Some(error.to_string());
            task.last_run_queued = Some(false);
            record.pending_outcome = None;
        }
    }
    true
}

impl ScheduledTasks {
    /// Starts everything that is due and says when to look again.
    pub async fn run_due(&self) -> Option<Timestamp> {
        self.run_due_at(&self.now()).await
    }

    pub(crate) async fn run_due_at(&self, cutoff: &ZonedDateTime) -> Option<Timestamp> {
        match self.try_run_due(cutoff).await {
            Ok(next) => next,
            Err(error) => {
                tracing::warn!(%error, "could not run scheduled tasks");
                Some(time::after(self.now().timestamp(), Duration::from_secs(60)))
            }
        }
    }

    async fn try_run_due(&self, now: &ZonedDateTime) -> Result<Option<Timestamp>, TaskError> {
        let at = now.timestamp();
        let (queued, mut next) = self.close_windows(at).await?;
        for task in queued {
            self.start_worker(&task);
        }
        let (records, scheduled) = self.inner.db.read(move |c| store::due(c, at)).await?;
        next = next.into_iter().chain(scheduled).min();
        for record in records {
            let task = &record.task;
            let id = task.id.as_str();
            if self.memory().starting.contains(id) {
                continue;
            }
            // A running row without a starter has an uncertain outcome. Never send
            // another occurrence while its original command is unresolved.
            if task.last_run_status == Status::Running {
                let retry = task
                    .last_run_at
                    .as_deref()
                    .and_then(time::parse)
                    .filter(|start| *start <= at)
                    .map_or(at, |start| time::after(start, RECEIPT_RETRY));
                if retry > at {
                    next = Some(next.map_or(retry, |n| n.min(retry)));
                } else if !self.recover_run(record).await? {
                    let retry = time::after(at, RECEIPT_RETRY);
                    next = Some(next.map_or(retry, |n| n.min(retry)));
                }
                continue;
            }
            let Some(due) = task.next_run_at.as_deref().and_then(time::parse) else {
                continue;
            };
            if !task.enabled {
                continue;
            }
            if due > at {
                next = Some(next.map_or(due, |n| n.min(due)));
                continue;
            }
            let when = When::from(&task.schedule);
            let mut slot = None;
            if schedule::is_missed(&when, due, at) {
                slot = schedule::current_slot(&when, now);
                if slot.is_none() {
                    self.reschedule(task, now, Some(MISSED)).await?;
                    continue;
                }
            }
            // Reserved here, so the next look does not start it again before the run does.
            let id = id.to_owned();
            if !self.memory().starting.insert(id.clone()) {
                continue;
            }
            let tasks = self.clone();
            tokio::spawn(async move {
                let held = Starting(&tasks, id.clone());
                let ran = tasks.run_held(&id, Trigger::Scheduled { slot }).await;
                if let Err(error) = ran {
                    tracing::warn!(%error, task = id, "scheduled run failed");
                }
                drop(held);
            });
        }
        Ok(next)
    }

    /// Skips a due run, moving the task to its next one.
    async fn reschedule(
        &self,
        seen: &wire::ScheduledTask,
        now: &jiff::ZonedDateTime,
        error: Option<&str>,
    ) -> Result<(), TaskError> {
        let next = next_run_at(
            seen.enabled,
            &When::from(&seen.schedule),
            now,
            seen.next_run_at.as_deref(),
        );
        let seen = seen.clone();
        let error = error.map(str::to_owned);
        let stamp = time::iso(now.timestamp());
        let id = seen.id.as_str().to_owned();
        self.update(&id, move |record| {
            let task = &mut record.task;
            // A run or edit since the look has already moved the task on.
            if task.next_run_at != seen.next_run_at || task.updated_at != seen.updated_at {
                return;
            }
            task.next_run_at = next;
            task.updated_at = stamp;
            if let Some(error) = error
                && task.last_run_status == seen.last_run_status
                && task.last_run_error == seen.last_run_error
            {
                task.last_run_status = Status::Failed;
                task.last_run_error = Some(error);
            }
        })
        .await?;
        self.changed();
        Ok(())
    }

    pub async fn run_now(
        &self,
        input: wire::ScheduledTaskRunNowInput,
    ) -> Result<(wire::ScheduledTaskRunNowResult, Option<ThreadId>), TaskError> {
        let id = input.id.as_str();
        let record = self.require(id).await?;
        if matches!(
            record.task.schedule,
            wire::ScheduledTaskSchedule::Webhook(_)
        ) {
            return Err(TaskError::new(
                "Webhook tasks run when their URL receives a request.",
                id,
            ));
        }
        if record.task.last_run_status == Status::Running
            || !self.memory().starting.insert(id.to_owned())
        {
            return Err(TaskError::new(RUNNING, id));
        }
        let held = Starting(self, id.to_owned());
        let ran = self.run_held(id, Trigger::Manual).await?;
        drop(held);
        let record = self
            .find(id)
            .await?
            .ok_or_else(|| TaskError::new("Schedule task was deleted or replaced.", id))?;
        let thread = match ran {
            Ran::Done(thread) => thread,
            Ran::Pending | Ran::Refused(_) => None,
        };
        Ok((
            wire::ScheduledTaskRunNowResult {
                task: record.present(),
            },
            thread,
        ))
    }

    /// Runs the gate script. `None` passes; `Some(None)` skips quietly.
    async fn gate(&self, task: &wire::ScheduledTask, script: &str) -> Option<Option<String>> {
        let refuse = |message: &str| Some(Some(message.to_owned()));
        let thread = match &task.thread_id {
            None => None,
            Some(id) => match self.inner.host.thread(id).await {
                Ok(Some(thread)) => Some(thread),
                _ => return refuse("Could not find the thread for the gate script."),
            },
        };
        let project = thread.as_ref().map_or(&task.project_id, |t| &t.project_id);
        let root = match self.inner.host.project(project.as_str()).await {
            Ok(Some(project)) => Some(project.root),
            _ => None,
        };
        let worktree = match (&thread, &task.workspace_strategy) {
            (Some(thread), _) => thread.worktree_path.clone(),
            (None, strategy) => existing_worktree(strategy),
        };
        let Some(cwd) = worktree.or_else(|| root.clone()) else {
            return refuse("Could not find the project folder for the gate script.");
        };
        let mut result = run_gate(script, cwd.clone()).await;
        // Storage cleanup removes a thread's worktree but keeps its path; the run recreates it.
        if matches!(result, Err(RunError::Spawn { .. }))
            && thread.is_some()
            && let Some(root) = root.filter(|root| *root != cwd)
        {
            result = run_gate(script, root).await;
        }
        match result {
            Err(error) => Some(Some(format!("Gate script could not run: {error}"))),
            Ok(out) if out.timed_out => refuse("Gate script timed out after 60 seconds."),
            Ok(out) if out.code == Some(0) => None,
            Ok(_) => Some(None),
        }
    }

    /// Whether a timed run should wait for an earlier one the thread has not got to. Says why
    /// by giving the error to record.
    async fn waits_for_earlier(&self, record: &Record, started: &str) -> Option<Option<String>> {
        let task = &record.task;
        let thread = task.thread_id.as_ref()?;
        let mode = thread_mode(task);
        let effective = if mode == ThreadMode::Continue {
            task.send_mode
        } else {
            SendMode::Queue
        };
        if let Some((_, message)) = &record.pending_outcome
            && effective == SendMode::Auto
            && self
                .inner
                .host
                .unread_steer(thread, message)
                .await
                .unwrap_or(false)
        {
            return Some(None);
        }
        let occurrence = self
            .inner
            .host
            .unfinished_occurrence(task.id.as_str(), thread, mode == ThreadMode::FreshSession)
            .await
            .ok()
            .flatten()?;
        // A steering task sends the waiting copy now instead of adding a second one.
        if let Occurrence::Queued {
            run_id,
            slash_command: false,
        } = &occurrence
            && mode == ThreadMode::Continue
            && task.send_mode == SendMode::Auto
        {
            let unchanged = self
                .find(task.id.as_str())
                .await
                .ok()
                .flatten()
                .is_some_and(|r| r.task.updated_at == task.updated_at);
            if unchanged {
                let command = format!("scheduled-task-steer-queued:{run_id}:{started}");
                if let Err(error) = self.inner.host.steer_queued(thread, &command, run_id).await {
                    tracing::warn!(%error, "could not steer queued scheduled task");
                }
            }
        }
        Some((occurrence == Occurrence::Held).then(|| HELD_OCCURRENCE.to_owned()))
    }

    /// Runs a task the caller has reserved.
    pub(super) async fn run_held(&self, id: &str, trigger: Trigger) -> Result<Ran, TaskError> {
        let now = self.now();
        let started_at = now.timestamp();
        let started = time::iso(started_at);
        let Some(record) = self.find(id).await? else {
            return Ok(match trigger {
                Trigger::Webhook { .. } => {
                    Ran::Refused("The task was deleted before this delivery ran.")
                }
                _ => NOTHING,
            });
        };
        let task = record.task.clone();
        let mut checked = false;
        if let Trigger::Scheduled { slot } = &trigger {
            let due = task.next_run_at.as_deref().and_then(time::parse);
            if !task.enabled
                || due.is_none_or(|due| due > started_at)
                || slot.is_some_and(|slot| slot > started_at)
            {
                return Ok(NOTHING);
            }
            if !matches!(task.schedule, wire::ScheduledTaskSchedule::Once(_))
                && task.thread_id.is_some()
            {
                checked = true;
                if let Some(error) = self.waits_for_earlier(&record, &started).await {
                    self.reschedule(&task, &now, error.as_deref()).await?;
                    return Ok(NOTHING);
                }
            }
            if let Some(script) = &task.gate_script {
                checked = true;
                if let Some(error) = self.gate(&task, script).await {
                    // A clock step back during the gate must not offer the skipped slot again.
                    let later = self.now();
                    let later = if later.timestamp() > started_at {
                        later
                    } else {
                        now.clone()
                    };
                    self.reschedule(&task, &later, error.as_deref()).await?;
                    return Ok(NOTHING);
                }
            }
        }

        let delivery = match &trigger {
            Trigger::Webhook { delivery_id, .. } => Some(delivery_id.clone()),
            _ => None,
        };
        let scheduled = matches!(trigger, Trigger::Scheduled { .. });
        let key = record
            .command
            .filter(|key| {
                scheduled
                    && key.scheduled
                    && task
                        .next_run_at
                        .as_deref()
                        .and_then(time::parse)
                        .is_some_and(|due| time::millis(due) <= key.millis)
            })
            .unwrap_or(RunKey {
                millis: time::millis(started_at),
                scheduled,
            });
        let (seen_at, mark, delivery_id) = (task.updated_at.clone(), started.clone(), delivery);
        let marked = self
            .inner
            .db
            .write(move |tx| {
                let Some(mut record) = store::load(tx, task.id.as_str())? else {
                    return Ok::<_, TaskError>(None);
                };
                // A pause or edit while the checks above waited wins.
                if checked && record.task.updated_at != seen_at {
                    return Ok(None);
                }
                record.task.last_run_status = Status::Running;
                record.task.last_run_at = Some(mark.clone());
                record.task.last_run_queued = Some(false);
                record.task.last_run_error = None;
                record.task.updated_at = mark;
                record.pending_outcome = None;
                record.command = delivery_id.is_none().then_some(key);
                record.delivery_id.clone_from(&delivery_id);
                if let Some(delivery) = &delivery_id {
                    tx.prepare_cached(
                        "UPDATE scheduled_task_queue SET state = 'running' WHERE delivery_id = ?1",
                    )?
                    .execute([delivery])?;
                }
                store::save(tx, &record)?;
                Ok(Some(record))
            })
            .await?;
        let Some(record) = marked else {
            return Ok(NOTHING);
        };
        self.changed();
        self.dispatch(record.task, trigger, started, key).await
    }

    /// Sends the prompt of a task marked running and records what came of it.
    async fn dispatch(
        &self,
        active: wire::ScheduledTask,
        trigger: Trigger,
        started: String,
        key: RunKey,
    ) -> Result<Ran, TaskError> {
        let id = active.id.as_str().to_owned();
        let (command, message, prompt) = match &trigger {
            Trigger::Webhook {
                delivery_id,
                prompt,
            } => (
                command_id(&id, delivery_id),
                message_id(&id, delivery_id),
                prompt.clone(),
            ),
            _ => {
                let (command, message) = run_ids(&id, key);
                (command, message, active.prompt.clone())
            }
        };
        let mode = thread_mode(&active);
        let host = &self.inner.host;
        let thread = match &active.thread_id {
            None => host
                .launch_thread(Launch {
                    command_id: command.clone(),
                    message_id: message.clone(),
                    task_id: id.clone(),
                    project_id: active.project_id.clone(),
                    title: active.title.clone(),
                    prompt,
                    model_selection: active.model_selection.clone(),
                    runtime_mode: active.runtime_mode,
                    interaction_mode: active.interaction_mode,
                    workspace_strategy: active.workspace_strategy.clone(),
                    created_by: active.created_by,
                    creation_source: active.creation_source,
                })
                .await
                .map(|thread| (thread, false)),
            Some(thread) => host
                .send_message(Message {
                    command_id: command.clone(),
                    message_id: message.clone(),
                    task_id: id.clone(),
                    thread_id: thread.clone(),
                    prompt,
                    mode: if mode == ThreadMode::Continue {
                        active.send_mode
                    } else {
                        SendMode::Queue
                    },
                    fresh_context: mode == ThreadMode::FreshSession,
                    created_by: active.created_by,
                    creation_source: active.creation_source,
                })
                .await
                .map(|queued| (thread.clone(), queued)),
        };
        // A lost reply can hide an accepted command.
        let thread = match thread {
            Err(error) => match host.command_thread(&command).await {
                Ok(Some(thread)) => Ok((thread, false)),
                Err(refusal @ HostError::Rejected(_)) => Err(refusal),
                Ok(None) if !matches!(error, HostError::Starting) => Err(error),
                // Leave both the task and any delivery marked running under this key.
                _ => return Ok(Ran::Pending),
            },
            ok => ok,
        };
        let launched = active.thread_id.is_none() && mode != ThreadMode::NewThread;
        let finished = Finished {
            started,
            thread,
            message,
            scheduled: key.scheduled,
        };
        let delivery = match trigger {
            Trigger::Webhook { delivery_id, .. } => Some(delivery_id),
            _ => None,
        };
        self.finish(active, finished, delivery, launched).await
    }

    async fn finish(
        &self,
        active: wire::ScheduledTask,
        finished: Finished,
        delivery: Option<String>,
        launched: bool,
    ) -> Result<Ran, TaskError> {
        let id = active.id.as_str().to_owned();
        let thread = finished
            .thread
            .as_ref()
            .ok()
            .map(|(thread, _)| thread.clone());
        let started = finished.started.clone();
        let message = finished.message.clone();
        let now = self.now();
        let task_id = id.clone();
        let written = self
            .inner
            .db
            .write(move |tx| {
                let Some(mut record) = store::load(tx, &task_id)? else {
                    return Ok::<_, TaskError>(false);
                };
                // The same id may have been deleted and created again meanwhile.
                if record.task.created_at != active.created_at
                    || record.delivery_id != delivery
                    || !record_finished(&mut record, &finished, &active, &now)
                {
                    return Ok(false);
                }
                if let Some(delivery) = &delivery {
                    if finished.thread.is_err() {
                        webhook::fail(tx, delivery, "The run failed to start.")?;
                    } else {
                        tx.prepare_cached(
                            "DELETE FROM scheduled_task_queue WHERE delivery_id = ?1",
                        )?
                        .execute(params![delivery])?;
                    }
                }
                if launched
                    && record.task.thread_id.is_none()
                    && thread_mode(&record.task) != ThreadMode::NewThread
                    && let Ok((thread, _)) = &finished.thread
                    && record.task.project_id == active.project_id
                {
                    record.task.thread_id = Some(thread.clone());
                }
                store::save(tx, &record)?;
                Ok(true)
            })
            .await?;
        self.changed();
        if written && let Some(thread) = &thread {
            // A thread deleted before the binding landed already ran its task cleanup.
            if launched
                && self
                    .inner
                    .host
                    .thread(thread)
                    .await
                    .is_ok_and(|t| t.is_none_or(|t| t.deleted))
            {
                self.delete_for_thread(thread).await?;
            } else {
                self.watch_turn(&id, thread.clone(), message, started);
            }
        }
        Ok(Ran::Done(thread))
    }

    /// Follows a sent prompt to the end of its turn.
    fn watch_turn(&self, id: &str, thread: ThreadId, message: String, started: String) {
        let tasks = self.clone();
        let task_id = id.to_owned();
        // A short-lived watch may finish on another worker before spawn returns.
        let mut memory = self.memory();
        let watch = tokio::spawn(async move {
            if let Err(error) = tasks.follow(&task_id, &thread, &message, &started).await {
                tracing::warn!(%error, task = task_id, "could not record a scheduled run's end");
            }
            tasks.memory().finish_watch(&task_id, tokio::task::id());
        });
        if let Some(old) = memory.watches.insert(id.to_owned(), watch.abort_handle()) {
            old.abort();
        }
    }

    async fn follow(
        &self,
        id: &str,
        thread: &ThreadId,
        message: &str,
        started: &str,
    ) -> Result<(), TaskError> {
        let mut queued = self
            .find(id)
            .await?
            .and_then(|r| r.task.last_run_queued)
            .unwrap_or(false);
        loop {
            let change = self.inner.host.turn_change(thread, message, queued).await;
            if let TurnChange::Queued(now_queued) = change {
                queued = now_queued;
            }
            let (task_id, message, started) =
                (id.to_owned(), message.to_owned(), started.to_owned());
            let now = self.now().timestamp();
            let done = self
                .inner
                .db
                .write(move |tx| {
                    let Some(mut record) = store::load(tx, &task_id)? else {
                        return Ok::<_, TaskError>(true);
                    };
                    let current = record.pending_outcome.as_ref().map(|(_, m)| m.as_str());
                    let task = &mut record.task;
                    if current != Some(&message) || task.last_run_at.as_deref() != Some(&started) {
                        return Ok(true);
                    }
                    let clear_hold = task.last_run_status == Status::Failed
                        && task.last_run_error.as_deref() == Some(HELD_OCCURRENCE)
                        && matches!(
                            change,
                            TurnChange::Queued(false) | TurnChange::Completed | TurnChange::Gone
                        );
                    let done = !matches!(change, TurnChange::Queued(_));
                    match change {
                        TurnChange::Queued(queued) => task.last_run_queued = Some(queued),
                        TurnChange::Completed | TurnChange::Gone => {
                            task.last_run_queued = Some(false);
                        }
                        TurnChange::Failed(error) => {
                            task.last_run_queued = Some(false);
                            task.last_run_status = Status::Failed;
                            task.last_run_error = Some(error);
                        }
                    }
                    if clear_hold {
                        task.last_run_status = Status::Succeeded;
                        task.last_run_error = None;
                    }
                    if done {
                        record.pending_outcome = None;
                    }
                    // A one-time task that ran has nothing left to do.
                    let spent = done
                        && record.task.last_run_status == Status::Succeeded
                        && record.task.next_run_at.is_none()
                        && matches!(&record.task.schedule,
                        wire::ScheduledTaskSchedule::Once(once)
                            if time::parse(&once.run_at).is_some_and(|at| {
                                time::parse(&started).is_some_and(|s| s >= at) && now >= at
                            }));
                    if spent {
                        store::delete(tx, &task_id)?;
                    } else {
                        store::save(tx, &record)?;
                    }
                    Ok(done)
                })
                .await?;
            self.changed();
            if done {
                return Ok(());
            }
        }
    }

    /// Restores state only. The first due pass is the server's signal that launches are ready.
    pub(super) async fn recover(&self) -> Result<(), TaskError> {
        for mut record in self.inner.db.read(store::all).await? {
            // Older servers marked the task interrupted before separately recovering
            // the queue. A crash between those writes still needs its receipt checked.
            if record.task.last_run_status == Status::Failed
                && record.task.last_run_error.as_deref() == Some(INTERRUPTED)
                && let Some(delivery) = record.delivery_id.clone()
            {
                record = self
                    .inner
                    .db
                    .write(move |tx| {
                        if tx
                            .prepare_cached(
                                "SELECT 1 FROM scheduled_task_queue
                        WHERE delivery_id = ?1 AND state = 'running'",
                            )?
                            .exists([delivery])?
                        {
                            record.task.last_run_status = Status::Running;
                            record.task.last_run_error = None;
                            store::save(tx, &record)?;
                        }
                        Ok::<_, TaskError>(record)
                    })
                    .await?;
            }
            if record.task.last_run_status == Status::Running {
                self.recover_run(record).await?;
            } else if let (Some((thread, message)), Some(started)) =
                (record.pending_outcome, record.task.last_run_at)
            {
                self.watch_turn(record.task.id.as_str(), thread, message, started);
            }
        }
        Ok(())
    }

    /// False while we cannot tell whether the command was committed.
    async fn recover_run(&self, record: Record) -> Result<bool, TaskError> {
        let task = &record.task;
        let id = task.id.as_str().to_owned();
        let now = self.now();
        let Some(stamp) = task.last_run_at.as_deref() else {
            return Ok(false);
        };
        let Some(at) = time::parse(stamp) else {
            return Ok(false);
        };
        for scheduled in [true, false] {
            let (command, message) = match &record.delivery_id {
                Some(_) if scheduled => continue,
                Some(delivery) => (command_id(&id, delivery), message_id(&id, delivery)),
                None if record.command.is_some_and(|key| key.scheduled != scheduled) => continue,
                None => run_ids(
                    &id,
                    record.command.unwrap_or(RunKey {
                        millis: time::millis(at),
                        scheduled,
                    }),
                ),
            };
            let thread = match self.inner.host.command_thread(&command).await {
                Ok(Some(thread)) => Ok((thread, false)),
                Ok(None) => continue,
                Err(refusal @ HostError::Rejected(_)) => Err(refusal),
                Err(error) => {
                    tracing::warn!(%error, task = id, "could not check a scheduled command");
                    return Ok(false);
                }
            };
            let launched = task.enabled
                && task.thread_id.is_none()
                && task.last_run_at.as_ref() == Some(&task.updated_at)
                && thread_mode(task) != ThreadMode::NewThread;
            let finished = Finished {
                started: stamp.to_owned(),
                thread,
                message,
                scheduled,
            };
            self.finish(record.task, finished, record.delivery_id, launched)
                .await?;
            return Ok(true);
        }
        // Only a missing receipt allows a retry.
        let when = When::from(&task.schedule);
        let recovery = at
            .max(now.timestamp())
            .to_zoned_datetime(now.time_zone().clone());
        let slot = task
            .enabled
            .then(|| schedule::current_slot(&when, &recovery))
            .flatten();
        let scheduled_next = task.next_run_at.as_deref().and_then(time::parse);
        let later = slot.and_then(|slot| {
            schedule::next_run(
                &when,
                &slot.to_zoned_datetime(now.time_zone().clone()),
                None,
            )
        });
        // A slot after the interrupted run started was never sent.
        let unsent_slot = slot.filter(|slot| {
            at < *slot && !later.is_some_and(|later| scheduled_next.is_some_and(|n| n >= later))
        });
        let next = unsent_slot
            .map(time::iso)
            .or_else(|| next_after_run(task, &now, None));
        let has_interval_slot =
            task.enabled && matches!(when, When::Interval { .. }) && scheduled_next.is_some();
        let retry_at = match &when {
            When::Once { run_at } if next.is_none() && task.enabled => time::parse(run_at),
            _ => slot
                .filter(|slot| at >= *slot && scheduled_next.is_some_and(|n| n <= *slot))
                .or_else(|| scheduled_next.filter(|due| has_interval_slot && *due <= at)),
        };
        let next = retry_at.map(time::iso).or(next);
        let counted = retry_at.is_none() && record.delivery_id.is_none();
        let stamp = time::iso(now.timestamp());
        self.inner
            .db
            .write(move |tx| {
                let Some(mut current) = store::load(tx, &id)? else {
                    return Ok::<_, TaskError>(());
                };
                let task = &mut current.task;
                if task.last_run_status != Status::Running
                    || task.created_at != record.task.created_at
                    || task.last_run_at != record.task.last_run_at
                    || current.delivery_id != record.delivery_id
                {
                    return Ok(());
                }
                if let Some(delivery) = &current.delivery_id {
                    tx.prepare_cached(
                        "UPDATE scheduled_task_queue SET state = 'dispatching'
                     WHERE delivery_id = ?1 AND state = 'running'",
                    )?
                    .execute([delivery])?;
                }
                task.last_run_status = Status::Failed;
                task.last_run_error = Some(INTERRUPTED.to_owned());
                if task.next_run_at == record.task.next_run_at {
                    task.next_run_at = next;
                }
                task.updated_at = stamp;
                task.run_count += u64::from(counted);
                current.command = record
                    .command
                    .filter(|key| key.scheduled && retry_at.is_some());
                store::save(tx, &current)
            })
            .await?;
        self.changed();
        Ok(true)
    }
}

fn existing_worktree(
    strategy: &wire::OrchestrationV2ThreadLaunchWorkspaceStrategy,
) -> Option<PathBuf> {
    let value = serde_json::to_value(strategy).ok()?;
    (value.get("type")?.as_str()? == "existing_worktree")
        .then(|| value.get("worktreePath")?.as_str().map(PathBuf::from))?
}

async fn run_gate(script: &str, cwd: PathBuf) -> Result<process::RunOutput, RunError> {
    process::run(RunInput {
        command: if cfg!(windows) { "cmd.exe" } else { "/bin/sh" }.to_owned(),
        args: vec![script.to_owned()],
        shell: true,
        cwd: Some(cwd),
        timeout: GATE_TIMEOUT,
        timeout_behavior: TimeoutBehavior::TimedOutResult,
        max_output_bytes: 4096,
        output_mode: OutputMode::Truncate,
        ..RunInput::default()
    })
    .await
}
