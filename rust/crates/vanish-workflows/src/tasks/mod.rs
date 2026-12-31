//! Prompts that run on a schedule, once, or when a webhook URL is called.

mod run;
mod store;
mod webhook;

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use jiff::Timestamp;
use tokio::sync::{Notify, watch};
use tokio::task::AbortHandle;
use vanish_contracts as wire;
use vanish_db::{Database, rusqlite};
use wire::ScheduledTaskSchedule as Schedule;
use wire::ScheduledTaskThreadMode as ThreadMode;

pub use store::SCHEMA;
pub use webhook::{Delivered, HookCall};

use crate::host::Host;
use crate::schedule::When;
use crate::time::{self, Clock};
use crate::{hook, schedule};
use store::Record;

#[derive(Debug, thiserror::Error)]
#[error("{message}")]
pub struct TaskError {
    pub message: String,
    pub task_id: Option<String>,
}

impl TaskError {
    fn new(message: impl Into<String>, task_id: &str) -> Self {
        Self {
            message: message.into(),
            task_id: Some(task_id.to_owned()),
        }
    }
}

impl From<vanish_db::Error> for TaskError {
    fn from(error: vanish_db::Error) -> Self {
        Self {
            message: error.to_string(),
            task_id: None,
        }
    }
}

impl From<rusqlite::Error> for TaskError {
    fn from(error: rusqlite::Error) -> Self {
        vanish_db::Error::from(error).into()
    }
}

#[derive(Clone)]
pub struct ScheduledTasks {
    inner: Arc<Inner>,
}

struct Inner {
    db: Database,
    host: Arc<dyn Host>,
    clock: Arc<dyn Clock>,
    /// Wakes the timer when something became due or a due time changed.
    wake: Arc<Notify>,
    changes: watch::Sender<u64>,
    memory: Mutex<Memory>,
}

/// What a restart may forget.
#[derive(Default)]
struct Memory {
    /// Tasks with a run being started right now.
    starting: std::collections::HashSet<String>,
    /// The watch on each task's last turn.
    watches: HashMap<String, AbortHandle>,
    /// Tasks with a delivery worker, and whether it has to look again.
    workers: HashMap<String, bool>,
    rates: webhook::Rates,
}

impl Memory {
    fn finish_watch(&mut self, task: &str, watch: tokio::task::Id) {
        if self
            .watches
            .get(task)
            .is_some_and(|handle| handle.id() == watch)
        {
            self.watches.remove(task);
        }
    }
}

#[tokio::test]
async fn a_finished_watch_only_releases_its_own_handle() {
    let mut memory = Memory::default();
    let previous = tokio::spawn(async {});
    let current = tokio::spawn(async {});
    memory
        .watches
        .insert("task".to_owned(), previous.abort_handle());
    memory
        .watches
        .insert("task".to_owned(), current.abort_handle());
    memory.finish_watch("task", previous.id());
    assert_eq!(
        memory.watches.get("task").map(AbortHandle::id),
        Some(current.id())
    );
    memory.finish_watch("task", current.id());
    assert!(memory.watches.is_empty());
}

impl ScheduledTasks {
    /// Creates the tables and picks up what a stopped server left unfinished.
    pub async fn open(
        db: Database,
        host: Arc<dyn Host>,
        clock: Arc<dyn Clock>,
        wake: Arc<Notify>,
    ) -> Result<Self, TaskError> {
        db.migrate(store::SCHEMA).await?;
        let tasks = Self {
            inner: Arc::new(Inner {
                db,
                host,
                clock,
                wake,
                changes: watch::Sender::new(0),
                memory: Mutex::default(),
            }),
        };
        tasks.recover().await?;
        Ok(tasks)
    }

    fn memory(&self) -> std::sync::MutexGuard<'_, Memory> {
        self.inner
            .memory
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    fn now(&self) -> jiff::ZonedDateTime {
        self.inner.clock.now()
    }

    /// Changes whenever a task or its last run does.
    #[must_use]
    pub fn subscribe(&self) -> watch::Receiver<u64> {
        self.inner.changes.subscribe()
    }

    fn changed(&self) {
        self.inner.changes.send_modify(|revision| *revision += 1);
        self.inner.wake.notify_one();
    }

    pub async fn list(&self) -> Result<wire::ScheduledTaskListResult, TaskError> {
        let records = self.inner.db.read(store::all).await?;
        Ok(wire::ScheduledTaskListResult {
            tasks: records.into_iter().map(Record::present).collect(),
            time_zone: self.now().time_zone().iana_name().map(str::to_owned),
        })
    }

    async fn find(&self, id: &str) -> Result<Option<Record>, TaskError> {
        let id = id.to_owned();
        self.inner.db.read(move |c| store::load(c, &id)).await
    }

    async fn require(&self, id: &str) -> Result<Record, TaskError> {
        self.find(id)
            .await?
            .ok_or_else(|| TaskError::new("Schedule task not found.", id))
    }

    /// Changes one task in one transaction. `None` if it is gone.
    async fn update<T: std::marker::Send + 'static>(
        &self,
        id: &str,
        change: impl FnOnce(&mut Record) -> T + std::marker::Send + 'static,
    ) -> Result<Option<T>, TaskError> {
        let id = id.to_owned();
        self.inner
            .db
            .write(move |tx| {
                let Some(mut record) = store::load(tx, &id)? else {
                    return Ok::<_, TaskError>(None);
                };
                let value = change(&mut record);
                store::save(tx, &record)?;
                Ok(Some(value))
            })
            .await
    }

    async fn check_destination(
        &self,
        thread: &wire::ThreadId,
        project: &wire::ProjectId,
        id: &str,
    ) -> Result<(), TaskError> {
        let found = self
            .inner
            .host
            .thread(thread)
            .await
            .map_err(|_| TaskError::new("Could not read the destination thread.", id))?;
        let refused = match found {
            None => "That thread no longer exists.",
            Some(t) if t.deleted => "That thread no longer exists.",
            Some(t) if t.archived => {
                "That thread is archived. Unarchive it or pick another destination."
            }
            Some(t) if t.project_id != *project => "That thread belongs to a different project.",
            Some(_) => return Ok(()),
        };
        Err(TaskError::new(refused, id))
    }

    pub async fn upsert(
        &self,
        input: wire::ScheduledTaskUpsertInput,
    ) -> Result<wire::ScheduledTaskMutationResult, TaskError> {
        let id = match (&input.id, &input.command_id) {
            (Some(id), _) => id.as_str().to_owned(),
            (None, Some(command)) => format!("scheduled-task:{command}"),
            (None, None) => format!("scheduled-task:{}", uuid::Uuid::new_v4()),
        };
        let initial = self.find(&id).await?;
        let requested = input.thread_id.clone().flatten();
        let previous = initial.as_ref().and_then(|r| r.task.thread_id.as_ref());
        if let Some(thread) = &requested
            && Some(thread) != previous
            && input.thread_mode != Some(ThreadMode::NewThread)
        {
            self.check_destination(thread, &input.project_id, &id)
                .await?;
        }
        let secret = self.take_secret(&input, &id).await?;
        let now = self.now();
        let task_id = id.clone();
        let record = self
            .inner
            .db
            .write(move |tx| {
                let existing = store::load(tx, &task_id)?;
                let record = merge(&task_id, input, initial, existing, secret, &now)?;
                store::save(tx, &record)?;
                Ok::<_, TaskError>(record)
            })
            .await?;
        self.changed();
        Ok(wire::ScheduledTaskMutationResult {
            task: record.present(),
        })
    }

    /// The signing secret this save brings, if it brings one.
    async fn take_secret(
        &self,
        input: &wire::ScheduledTaskUpsertInput,
        id: &str,
    ) -> Result<Option<String>, TaskError> {
        let wire::ScheduledTaskUpsertSchedule::Webhook(webhook) = &input.schedule else {
            return Ok(None);
        };
        let Some(Some(signature)) = &webhook.signature else {
            return Ok(None);
        };
        let Some(secret_ref) = &signature.secret_ref else {
            return Ok(signature.secret.clone());
        };
        match self
            .inner
            .host
            .consume_secret(secret_ref.as_str(), &input.project_id)
            .await
        {
            Ok(secret) => Ok(Some(secret)),
            // A replayed save: the first one used the reference up and kept the secret.
            Err(error) => {
                let replay = input.command_id.is_some()
                    && self.find(id).await?.is_some_and(|r| r.secret.is_some());
                if replay {
                    Ok(None)
                } else {
                    Err(TaskError::new(error.to_string(), id))
                }
            }
        }
    }

    pub async fn set_enabled(
        &self,
        input: wire::ScheduledTaskSetEnabledInput,
    ) -> Result<wire::ScheduledTaskMutationResult, TaskError> {
        let id = input.id.as_str().to_owned();
        let now = self.now();
        let record = self
            .inner
            .db
            .write(move |tx| {
                let mut record = store::load(tx, &id)?
                    .ok_or_else(|| TaskError::new("Schedule task not found.", &id))?;
                if record.task.enabled == input.enabled {
                    return Ok::<_, TaskError>(record);
                }
                let when = When::from(&record.task.schedule);
                require_future_once(input.enabled, &when, now.timestamp(), &id)?;
                record.task.enabled = input.enabled;
                record.task.next_run_at = next_run_at(input.enabled, &when, &now, None);
                record.task.updated_at = time::iso(now.timestamp());
                store::save(tx, &record)?;
                Ok(record)
            })
            .await?;
        self.changed();
        Ok(wire::ScheduledTaskMutationResult {
            task: record.present(),
        })
    }

    pub async fn delete(
        &self,
        input: wire::ScheduledTaskDeleteInput,
    ) -> Result<wire::ScheduledTaskDeleteResult, TaskError> {
        let id = input.id.as_str().to_owned();
        self.inner
            .db
            .write(move |tx| store::delete(tx, &id))
            .await?;
        self.forget(input.id.as_str());
        self.changed();
        Ok(wire::ScheduledTaskDeleteResult { id: input.id })
    }

    fn forget(&self, id: &str) {
        let mut memory = self.memory();
        if let Some(watch) = memory.watches.remove(id) {
            watch.abort();
        }
        memory.rates.forget(id);
    }

    /// Removes the tasks that post into a deleted thread.
    pub async fn delete_for_thread(&self, thread: &wire::ThreadId) -> Result<(), TaskError> {
        let thread = thread.clone();
        let gone = self
            .inner
            .db
            .write(move |tx| {
                let mut gone = Vec::new();
                for record in store::all(tx)? {
                    if record.task.thread_id.as_ref() == Some(&thread) {
                        store::delete(tx, record.task.id.as_str())?;
                        gone.push(record.task.id.as_str().to_owned());
                    }
                }
                Ok::<_, TaskError>(gone)
            })
            .await?;
        if !gone.is_empty() {
            gone.iter().for_each(|id| self.forget(id));
            self.changed();
        }
        Ok(())
    }

    /// Keeps tasks with their threads when those move to another project.
    pub async fn move_thread_tasks(
        &self,
        threads: &[wire::ThreadId],
        project: &wire::ProjectId,
    ) -> Result<(), TaskError> {
        let (threads, project) = (threads.to_vec(), project.clone());
        let now = time::iso(self.now().timestamp());
        self.inner
            .db
            .write(move |tx| {
                for mut record in store::all(tx)? {
                    let bound = record.task.thread_id.as_ref();
                    if bound.is_some_and(|t| threads.contains(t)) {
                        record.task.project_id = project.clone();
                        record.task.updated_at.clone_from(&now);
                        store::save(tx, &record)?;
                    }
                }
                Ok::<_, TaskError>(())
            })
            .await?;
        self.changed();
        Ok(())
    }

    pub async fn rotate_webhook_token(
        &self,
        input: wire::ScheduledTaskRotateWebhookTokenInput,
    ) -> Result<wire::ScheduledTaskMutationResult, TaskError> {
        let id = input.id.as_str();
        let record = self.require(id).await?;
        if !matches!(record.task.schedule, Schedule::Webhook(_)) {
            return Err(TaskError::new("Only webhook tasks have a URL token.", id));
        }
        let now = time::iso(self.now().timestamp());
        let record = self
            .update(id, move |record| {
                record.token = Some(hook::new_token());
                record.task.updated_at = now;
                record.clone()
            })
            .await?
            .ok_or_else(|| TaskError::new("Schedule task not found.", id))?;
        self.changed();
        Ok(wire::ScheduledTaskMutationResult {
            task: record.present(),
        })
    }
}

fn require_future_once(
    enabled: bool,
    when: &When,
    now: Timestamp,
    id: &str,
) -> Result<(), TaskError> {
    if let When::Once { run_at } = when
        && enabled
        && time::parse(run_at).is_none_or(|at| at <= now)
    {
        return Err(TaskError::new(
            "The run time has passed. Pick a time in the future.",
            id,
        ));
    }
    Ok(())
}

fn next_run_at(
    enabled: bool,
    when: &When,
    from: &jiff::ZonedDateTime,
    interval_due: Option<&str>,
) -> Option<String> {
    if !enabled {
        return None;
    }
    let due = interval_due.and_then(time::parse);
    schedule::next_run(when, from, due).map(time::iso)
}

fn saved_schedule(
    input: &wire::ScheduledTaskUpsertSchedule,
    existing: Option<&Schedule>,
) -> Result<Schedule, String> {
    use wire::ScheduledTaskUpsertSchedule as In;
    Ok(match input {
        In::Interval(s) => Schedule::Interval(wire::ScheduledTaskScheduleInterval {
            r#type: Default::default(),
            every_ms: s.every_ms,
        }),
        In::FixedTime(s) => Schedule::FixedTime(s.clone()),
        In::Once(s) => {
            let mut s = s.clone();
            s.run_at = time::iso(time::parse(&s.run_at).ok_or("The run time is not a date.")?);
            Schedule::Once(s)
        }
        In::Webhook(s) => {
            let kept = match existing {
                Some(Schedule::Webhook(w)) => Some(w),
                _ => None,
            };
            let filters = match &s.filters {
                // The two filter types differ only in name.
                Some(filters) => Some(
                    serde_json::to_value(filters)
                        .and_then(serde_json::from_value::<Vec<wire::ScheduledTaskWebhookFilter>>)
                        .map_err(|e| e.to_string())?,
                ),
                None => kept.and_then(|w| w.filters.clone()),
            };
            Schedule::Webhook(wire::ScheduledTaskScheduleWebhook {
                r#type: Default::default(),
                signature: s.signature.clone().flatten().map(|signature| {
                    wire::ScheduledTaskWebhookSignature {
                        header: signature.header.to_lowercase(),
                        encoding: signature.encoding,
                        prefix: signature.prefix,
                    }
                }),
                dedupe: s
                    .dedupe
                    .clone()
                    .or_else(|| kept.and_then(|w| w.dedupe.clone())),
                filters: filters.filter(|f| !f.is_empty()),
            })
        }
    })
}

/// The saved task: what the input says over what is stored.
fn merge(
    id: &str,
    input: wire::ScheduledTaskUpsertInput,
    initial: Option<Record>,
    existing: Option<Record>,
    secret: Option<String>,
    now: &jiff::ZonedDateTime,
) -> Result<Record, TaskError> {
    let refuse = |message: &str| TaskError::new(message, id);
    if input.require_existing == Some(true) && existing.is_none() {
        return Err(refuse("Schedule task not found."));
    }
    let old = existing.as_ref().map(|r| &r.task);
    let initial = initial.as_ref().map(|r| &r.task);
    // A form saved with the switch as it was must not undo a pause made meanwhile.
    let enabled = match (initial, old) {
        (Some(initial), Some(old)) if initial.enabled == input.enabled => old.enabled,
        _ => input.enabled,
    };
    let requested = input
        .thread_id
        .clone()
        .flatten()
        .filter(|t| initial.and_then(|i| i.thread_id.as_ref()) != Some(t));
    let stored = old.or(initial);
    let mut mode = input.thread_mode.unwrap_or_else(|| {
        stored.map_or(
            if input.thread_id.clone().flatten().is_some() {
                ThreadMode::Continue
            } else {
                ThreadMode::NewThread
            },
            thread_mode,
        )
    });
    if input.thread_mode.is_none() && mode == ThreadMode::NewThread && requested.is_some() {
        mode = ThreadMode::Continue;
    }
    let kept = requested.or_else(|| {
        if input.unbind_thread == Some(true) {
            None
        } else {
            old.and_then(|o| o.thread_id.clone())
        }
    });
    let moved_off = old.is_some_and(|o| o.project_id != input.project_id && kept == o.thread_id);
    let thread_id = if mode == ThreadMode::NewThread || moved_off {
        None
    } else {
        kept
    };
    let schedule = saved_schedule(&input.schedule, old.map(|o| &o.schedule))
        .map_err(|message| refuse(&message))?;
    let when = When::from(&schedule);
    let unchanged =
        old.filter(|o| o.enabled == enabled && schedule::same(&When::from(&o.schedule), &when));
    if unchanged.is_none() {
        require_future_once(enabled, &when, now.timestamp(), id)?;
    }
    let (token, secret) = match &input.schedule {
        wire::ScheduledTaskUpsertSchedule::Webhook(webhook) => {
            let token = existing
                .as_ref()
                .and_then(|r| r.token.clone())
                .unwrap_or_else(hook::new_token);
            let secret = if webhook.signature.clone().flatten().is_some() {
                let secret = secret.or_else(|| existing.as_ref().and_then(|r| r.secret.clone()));
                Some(
                    secret.ok_or_else(|| {
                        refuse("A webhook signature check needs a signing secret.")
                    })?,
                )
            } else {
                None
            };
            (Some(token), secret)
        }
        _ => (None, None),
    };
    let stamp = time::iso(now.timestamp());
    let task = wire::ScheduledTask {
        id: wire::ScheduledTaskId::new(id).map_err(|e| refuse(&e.to_string()))?,
        title: input.title,
        prompt: input.prompt,
        enabled,
        next_run_at: match unchanged {
            Some(old) => old.next_run_at.clone(),
            None => next_run_at(enabled, &when, now, None),
        },
        schedule,
        project_id: input.project_id,
        thread_id,
        thread_mode: Some(mode),
        send_mode: input
            .send_mode
            .or_else(|| old.map(|o| o.send_mode))
            .unwrap_or(wire::ScheduledTaskSendMode::Queue),
        workspace_strategy: input.workspace_strategy,
        model_selection: input.model_selection,
        runtime_mode: input.runtime_mode,
        interaction_mode: input.interaction_mode,
        created_by: stored
            .map(|s| s.created_by)
            .or(input.created_by)
            .unwrap_or(wire::OrchestrationV2Actor::User),
        creation_source: input
            .creation_source
            .unwrap_or(wire::OrchestrationV2CreationSource::Web),
        created_from: stored
            .and_then(|s| s.created_from.clone())
            .or(input.created_from),
        created_at: old.map_or_else(|| stamp.clone(), |o| o.created_at.clone()),
        updated_at: stamp,
        last_run_at: old.and_then(|o| o.last_run_at.clone()),
        last_run_status: old.map_or(wire::ScheduledTaskRunStatus::Never, |o| o.last_run_status),
        last_run_error: old.and_then(|o| o.last_run_error.clone()),
        last_run_queued: old.and_then(|o| o.last_run_queued),
        last_run_in_progress: None,
        run_count: old.map_or(0, |o| o.run_count),
        gate_script: match input.gate_script {
            Some(script) => script,
            None => old.and_then(|o| o.gate_script.clone()),
        },
        webhook: None,
        blocked_by_policy: None,
    };
    Ok(Record {
        task,
        token,
        secret,
        pending_outcome: existing.as_ref().and_then(|r| r.pending_outcome.clone()),
        command: existing.as_ref().and_then(|r| r.command),
        delivery_id: existing.and_then(|r| r.delivery_id),
    })
}

/// How runs use threads; old tasks do not say.
fn thread_mode(task: &wire::ScheduledTask) -> ThreadMode {
    task.thread_mode.unwrap_or(if task.thread_id.is_none() {
        ThreadMode::NewThread
    } else {
        ThreadMode::Continue
    })
}
