//! One run of a task, the timer's look at what is due, and recovery after a restart.

use std::path::PathBuf;
use std::time::Duration;

use jiff::Timestamp;
use vanish_contracts as wire;
use vanish_db::rusqlite::params;
use vanish_terminal::process::{self, OutputMode, RunError, RunInput, TimeoutBehavior};
use wire::ScheduledTaskRunStatus as Status;
use wire::ScheduledTaskThreadMode as ThreadMode;
use wire::{ScheduledTaskSendMode as SendMode, ThreadId};

use super::store::{self, Record};
use super::{ScheduledTasks, TaskError, next_run_at, thread_mode};
use crate::host::{HostError, Launch, Message, Occurrence, TurnChange};
use crate::schedule::{self, When};
use crate::time;

const HELD_OCCURRENCE: &str = "A previous occurrence is held in the thread queue. Resume or remove it to run this task again.";
const INTERRUPTED: &str = "Run was interrupted by a server restart.";
const MISSED: &str = "Missed a scheduled run because the server was not running at that time.";
const RUNNING: &str = "Schedule task is already running.";
const GATE_TIMEOUT: Duration = Duration::from_secs(60);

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
    Done {
        thread: Option<ThreadId>,
        failed: bool,
    },
    /// A queued delivery the task no longer takes.
    Refused(&'static str),
}

const NOTHING: Ran = Ran::Done {
    thread: None,
    failed: false,
};

pub(super) fn command_id(task: &str, delivery_id: &str) -> String {
    format!("scheduled-task:{task}:webhook:{delivery_id}")
}

pub(super) fn message_id(task: &str, delivery_id: &str) -> String {
    format!("scheduled-task-message:{task}:webhook:{delivery_id}")
}

/// Holds a task while a run of it is being started.
struct Starting<'a>(&'a ScheduledTasks, String);

impl Drop for Starting<'_> {
    fn drop(&mut self) {
        self.0.memory().starting.remove(&self.1);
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
    let moved = matches!(finished.thread, Err(HostError::ThreadMoved(_)))
        && task.thread_id == active.thread_id;
    // An unscheduled run starts a fresh interval, unless an edit during it saved a new slot.
    let keep_slot = finished.scheduled
        || !schedule::same(&When::from(&active.schedule), &When::from(&task.schedule));
    let due = task.next_run_at.clone().filter(|_| keep_slot);
    task.enabled &= !moved;
    task.next_run_at = if moved {
        None
    } else {
        next_after_run(task, now, due.as_deref())
    };
    task.updated_at = time::iso(now.timestamp());
    task.run_count += 1;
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
        match self.try_run_due().await {
            Ok(next) => next,
            Err(error) => {
                tracing::warn!(%error, "could not run scheduled tasks");
                Some(time::after(self.now().timestamp(), Duration::from_secs(60)))
            }
        }
    }

    async fn try_run_due(&self) -> Result<Option<Timestamp>, TaskError> {
        let now = self.now();
        let at = now.timestamp();
        for task in self.close_windows(at).await? {
            self.start_worker(&task);
        }
        let records = self.inner.db.read(store::all).await?;
        let mut next: Option<Timestamp> = self.next_window().await?;
        for record in records {
            let task = &record.task;
            let Some(due) = task.next_run_at.as_deref().and_then(time::parse) else {
                continue;
            };
            let id = task.id.as_str().to_owned();
            if !task.enabled
                || task.last_run_status == Status::Running
                || self.memory().starting.contains(&id)
            {
                continue;
            }
            if due > at {
                next = Some(next.map_or(due, |n| n.min(due)));
                continue;
            }
            let when = When::from(&task.schedule);
            let mut slot = None;
            if schedule::is_missed(&when, due, at) {
                slot = schedule::current_slot(&when, &now);
                if slot.is_none() {
                    self.reschedule(task, &now, Some(MISSED)).await?;
                    continue;
                }
            }
            // Reserved here, so the next look does not start it again before the run does.
            self.memory().starting.insert(id.clone());
            let tasks = self.clone();
            tokio::spawn(async move {
                let held = Starting(&tasks, id.clone());
                let ran = tasks.run_held(&id, Trigger::Scheduled { slot }).await;
                if let Err(error) = ran {
                    tracing::warn!(%error, task = id, "scheduled run failed");
                }
                drop(held);
                tasks.inner.wake.notify_one();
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
            Ran::Done { thread, .. } => thread,
            Ran::Refused(_) => None,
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
        self.dispatch(record.task, trigger, started, started_at)
            .await
    }

    /// Sends the prompt of a task marked running and records what came of it.
    async fn dispatch(
        &self,
        active: wire::ScheduledTask,
        trigger: Trigger,
        started: String,
        started_at: Timestamp,
    ) -> Result<Ran, TaskError> {
        let id = active.id.as_str().to_owned();
        let millis = time::millis(started_at);
        let (command, message, prompt) = match &trigger {
            Trigger::Webhook {
                delivery_id,
                prompt,
            } => (
                command_id(&id, delivery_id),
                message_id(&id, delivery_id),
                prompt.clone(),
            ),
            other => {
                let kind = match other {
                    Trigger::Manual => "manual",
                    _ => "scheduled",
                };
                (
                    format!("scheduled-task:{id}:{millis}:{kind}"),
                    format!("scheduled-task-message:{id}:{millis}:{kind}"),
                    active.prompt.clone(),
                )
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
                _ => Err(error),
            },
            ok => ok,
        };
        let failed = thread.is_err();
        let launched = active.thread_id.is_none() && mode != ThreadMode::NewThread;
        let finished = Finished {
            started: started.clone(),
            thread: thread.clone(),
            message: message.clone(),
            scheduled: matches!(trigger, Trigger::Scheduled { .. }),
        };
        let delivery = match trigger {
            Trigger::Webhook { delivery_id, .. } => Some(delivery_id),
            _ => None,
        };
        let now = self.now();
        let task_id = id.clone();
        let written = self
            .inner
            .db
            .write(move |tx| {
                if let Some(delivery) = &delivery {
                    tx.prepare_cached("DELETE FROM scheduled_task_queue WHERE delivery_id = ?1")?
                        .execute(params![delivery])?;
                }
                let Some(mut record) = store::load(tx, &task_id)? else {
                    return Ok::<_, TaskError>(false);
                };
                // The same id may have been deleted and created again meanwhile.
                if record.task.created_at != active.created_at {
                    return Ok(false);
                }
                if launched
                    && record.task.thread_id.is_none()
                    && let Ok((thread, _)) = &finished.thread
                    && record.task.project_id == active.project_id
                {
                    record.task.thread_id = Some(thread.clone());
                }
                let written = record_finished(&mut record, &finished, &active, &now);
                store::save(tx, &record)?;
                Ok(written)
            })
            .await?;
        self.changed();
        let thread = thread.ok().map(|(thread, _)| thread);
        if let Some(thread) = &thread {
            // A thread deleted before the binding landed already ran its task cleanup.
            if launched
                && host
                    .thread(thread)
                    .await
                    .is_ok_and(|t| t.is_none_or(|t| t.deleted))
            {
                self.delete_for_thread(thread).await?;
            } else if written {
                self.watch_turn(&id, thread.clone(), message, started);
            }
        }
        Ok(Ran::Done { thread, failed })
    }

    /// Follows a sent prompt to the end of its turn.
    fn watch_turn(&self, id: &str, thread: ThreadId, message: String, started: String) {
        let tasks = self.clone();
        let task_id = id.to_owned();
        let watch = tokio::spawn(async move {
            if let Err(error) = tasks.follow(&task_id, &thread, &message, &started).await {
                tracing::warn!(%error, task = task_id, "could not record a scheduled run's end");
            }
        });
        if let Some(old) = self
            .memory()
            .watches
            .insert(id.to_owned(), watch.abort_handle())
        {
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
                    let held = task.last_run_status == Status::Failed
                        && task.last_run_error.as_deref() == Some(HELD_OCCURRENCE);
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
                    if held && task.last_run_queued == Some(false) {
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

    /// Picks up runs, deliveries and watches a stopped server left.
    pub(super) async fn recover(&self) -> Result<(), TaskError> {
        for record in self.inner.db.read(store::all).await? {
            if record.task.last_run_status == Status::Running {
                self.recover_run(record).await?;
            }
        }
        self.recover_queue().await?;
        for record in self.inner.db.read(store::all).await? {
            if let (Some((thread, message)), Some(started)) =
                (record.pending_outcome, record.task.last_run_at)
            {
                self.watch_turn(record.task.id.as_str(), thread, message, started);
            }
        }
        self.inner.wake.notify_one();
        Ok(())
    }

    /// A run the server stopped in the middle of. It is run again only if nothing was sent.
    async fn recover_run(&self, record: Record) -> Result<(), TaskError> {
        let task = &record.task;
        let id = task.id.as_str().to_owned();
        let now = self.now();
        let started = task.last_run_at.as_deref().and_then(time::parse);
        let when = When::from(&task.schedule);
        let recovery = started
            .map_or(now.timestamp(), |s| s.max(now.timestamp()))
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
            started.is_some_and(|s| s < *slot)
                && !later.is_some_and(|later| scheduled_next.is_some_and(|n| n >= later))
        });
        let next = unsent_slot
            .map(time::iso)
            .or_else(|| next_after_run(task, &now, None));
        let has_interval_slot =
            task.enabled && matches!(when, When::Interval { .. }) && scheduled_next.is_some();
        let retry_at = match &when {
            When::Once { run_at } if next.is_none() && task.enabled => time::parse(run_at),
            _ => slot
                .filter(|slot| {
                    started.is_some_and(|s| s >= *slot)
                        && scheduled_next.is_some_and(|n| n <= *slot)
                })
                .or_else(|| {
                    scheduled_next
                        .filter(|due| has_interval_slot && started.is_some_and(|s| *due <= s))
                }),
        };
        // The thread a send of this run went to, and whether it was the timer's.
        let mut sent: Option<(ThreadId, String, bool)> = None;
        if record.delivery_id.is_none()
            && let Some(started) = started
        {
            let millis = time::millis(started);
            for (kind, scheduled) in [("scheduled", true), ("manual", false)] {
                let command = format!("scheduled-task:{id}:{millis}:{kind}");
                if let Ok(Some(thread)) = self.inner.host.command_thread(&command).await {
                    let message = format!("scheduled-task-message:{id}:{millis}:{kind}");
                    sent = Some((thread, message, scheduled));
                    break;
                }
            }
        }
        let retry = retry_at.filter(|_| sent.is_none());
        let keep_cadence = sent.as_ref().is_some_and(|(_, _, scheduled)| *scheduled);
        let next = match retry {
            Some(at) => Some(time::iso(at)),
            None if keep_cadence => next_after_run(task, &now, task.next_run_at.as_deref()),
            None => next,
        };
        // Bind the thread the run started, unless the task was edited while it ran.
        let unedited = task.enabled && task.last_run_at.as_ref() == Some(&task.updated_at);
        let bind = sent
            .filter(|_| unedited && thread_mode(task) != ThreadMode::NewThread)
            .map(|(thread, ..)| thread);
        let counted = retry.is_none() && record.delivery_id.is_none();
        let stamp = time::iso(now.timestamp());
        self.update(&id, move |record| {
            let task = &mut record.task;
            task.last_run_status = Status::Failed;
            task.last_run_error = Some(INTERRUPTED.to_owned());
            task.next_run_at = next;
            task.updated_at = stamp;
            task.thread_id = task.thread_id.take().or(bind);
            task.run_count += u64::from(counted);
        })
        .await?;
        self.changed();
        Ok(())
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
