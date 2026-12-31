//! Workflows: declarative files, run step by step with every finished step on disk.
//!
//! A run is driven by walking its file from the top. A step with a finished row is passed over
//! with its recorded output; the first unfinished ones are started. Driving never waits for
//! anything long, so one lock serializes every change.

mod agents;
mod commands;
pub mod def;
mod drive;
mod files;
mod hooks;
mod signals;
mod stops;
mod store;
mod timer;
mod view;

use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, RwLock};

use serde_json::Value;
use tokio::sync::{Notify, oneshot, watch};
use tokio::task::{AbortHandle, JoinHandle};
use vanish_contracts as wire;
use vanish_db::{Database, rusqlite};
use wire::WorkflowRunStatus as Status;

pub use files::FileWatch;
pub use hooks::{HookRequest, PREFIX as HOOK_PREFIX, Started};
pub use signals::{Address, Signal, SignalResult};
pub use store::SCHEMA;
pub use view::{Filter, Watcher};

use crate::host::{Host, RunEvent, RunEventKind};
use crate::schema;
use crate::time::{self, Clock};
use def::Definition;
use store::{Ending, Run, Step};

/// Longest reason kept with a paused or ended run.
const DETAIL_CHARS: usize = 2_000;
const OFF: &str = "Workflows are off on this server. Turn them on in its Settings → Labs → \
    Workflows, or without a desktop, set \"workflowsEnabled\": true in userdata/settings.json in \
    its Vanish home (~/.vanish by default).";

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{OFF}")]
    Off,
    #[error(
        "This server defines no workflows yet. Add a file to the workflows folder of its Vanish home."
    )]
    NoneDefined,
    #[error("No workflow named {0} is registered.")]
    UnknownWorkflow(String),
    #[error("Workflow run {0} was not found.")]
    RunNotFound(String),
    /// The input, value or request does not fit.
    #[error("{0}")]
    Invalid(String),
    #[error("Hook {0} has started as many runs as it may in a minute.")]
    HookBusy(String),
    #[error("The stored workflow state cannot be read: {0}")]
    Data(String),
    #[error(transparent)]
    Database(#[from] vanish_db::Error),
}

impl From<rusqlite::Error> for Error {
    fn from(error: rusqlite::Error) -> Self {
        vanish_db::Error::from(error).into()
    }
}

/// Where the workflow files are and what runs them.
pub struct Config {
    /// The `workflows` folder of the home, or what `VANISH_WORKFLOWS` names: a folder or one file.
    pub directory: PathBuf,
}

#[derive(Debug, Clone, Default)]
pub struct Start {
    /// A start with a key already used gives the run made then.
    pub key: Option<String>,
    /// The run and step that wait for this one.
    pub parent: Option<(String, String)>,
}

#[derive(Clone)]
pub struct Workflows {
    inner: Arc<Inner>,
}

struct Inner {
    db: Database,
    host: Arc<dyn Host>,
    clock: Arc<dyn Clock>,
    wake: Arc<Notify>,
    config: Config,
    changes: watch::Sender<u64>,
    /// Held for every change to a run.
    gate: tokio::sync::Mutex<()>,
    loaded: RwLock<Arc<files::Loaded>>,
    memory: Mutex<Memory>,
}

struct RunningCommand {
    stop: oneshot::Sender<()>,
    task: JoinHandle<()>,
}

struct RunningAgent {
    task: AbortHandle,
    cancelled: Arc<AtomicBool>,
}

/// What a restart may forget.
#[derive(Default)]
struct Memory {
    closed: bool,
    /// Commands whose results the server is still waiting for.
    commands: HashMap<(String, String), RunningCommand>,
    agents: HashMap<(String, String), RunningAgent>,
    stopping: HashMap<String, stops::Stopping>,
    stops_on_restart: Vec<stops::Stop>,
    /// Files kept for runs whose workflow has changed, by their hash.
    kept: HashMap<String, Arc<Definition>>,
    /// The tasks of open waits on a pull request, by run and step.
    following: HashMap<(String, String), AbortHandle>,
    hook_starts: HashMap<String, Vec<i64>>,
    recovered: bool,
}

/// Runs that a change left something to do for.
type Queue = VecDeque<String>;

impl Workflows {
    pub async fn open(
        db: Database,
        host: Arc<dyn Host>,
        clock: Arc<dyn Clock>,
        wake: Arc<Notify>,
        config: Config,
    ) -> Result<Self, Error> {
        db.migrate(store::SCHEMA).await?;
        let workflows = Self {
            inner: Arc::new(Inner {
                db,
                host,
                clock,
                wake,
                config,
                changes: watch::Sender::new(0),
                gate: tokio::sync::Mutex::new(()),
                loaded: RwLock::default(),
                memory: Mutex::default(),
            }),
        };
        let stamp = workflows.stamp();
        let (paused, stops) = workflows
            .write(move |tx| Ok((commands::recover(tx, &stamp)?, stops::pending(tx)?)))
            .await?;
        for (run, reason) in paused {
            workflows.notify(&run, RunEventKind::Paused { reason });
        }
        workflows.memory().stops_on_restart = stops;
        workflows.reload().await?;
        Ok(workflows)
    }

    fn memory(&self) -> MutexGuard<'_, Memory> {
        self.inner
            .memory
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    fn loaded(&self) -> Arc<files::Loaded> {
        Arc::clone(
            &self
                .inner
                .loaded
                .read()
                .unwrap_or_else(PoisonError::into_inner),
        )
    }

    fn now(&self) -> jiff::ZonedDateTime {
        self.inner.clock.now()
    }

    fn stamp(&self) -> String {
        time::iso(self.now().timestamp())
    }

    fn now_ms(&self) -> i64 {
        time::millis(self.now().timestamp())
    }

    /// Changes whenever a run, a step or the workflow files do.
    #[must_use]
    pub fn subscribe_changes(&self) -> watch::Receiver<u64> {
        self.inner.changes.subscribe()
    }

    /// Workflows were switched on or off.
    pub fn settings_changed(&self) {
        self.changed();
    }

    fn changed(&self) {
        self.inner.changes.send_modify(|revision| *revision += 1);
        self.inner.wake.notify_one();
    }

    fn enabled(&self) -> Result<(), Error> {
        if self.inner.host.settings().workflows_enabled {
            Ok(())
        } else {
            Err(Error::Off)
        }
    }

    fn notify(&self, run: &Run, kind: RunEventKind) {
        self.inner.host.notify(RunEvent {
            run_id: run.run_id.clone(),
            workflow: run.workflow.clone(),
            title: run.title.clone(),
            kind,
        });
    }

    async fn write<T: Send + 'static>(
        &self,
        work: impl FnOnce(&rusqlite::Transaction<'_>) -> Result<T, Error> + Send + 'static,
    ) -> Result<T, Error> {
        self.inner.db.write(work).await
    }

    async fn read<T: Send + 'static>(
        &self,
        work: impl FnOnce(&rusqlite::Connection) -> Result<T, Error> + Send + 'static,
    ) -> Result<T, Error> {
        self.inner.db.read(work).await
    }

    async fn save_run(&self, run: &Run) -> Result<(), Error> {
        let run = run.clone();
        self.write(move |tx| store::save_run(tx, &run)).await?;
        self.changed();
        Ok(())
    }

    async fn save_step(&self, run_id: &str, step: &mut Step) -> Result<(), Error> {
        let (run_id, mut row) = (run_id.to_owned(), step.clone());
        *step = self
            .write(move |tx| {
                store::save_step(tx, &run_id, &mut row)?;
                Ok(row)
            })
            .await?;
        self.changed();
        Ok(())
    }

    /// Starts a run of the newest version of a workflow.
    pub async fn start(&self, workflow: &str, input: Value, start: Start) -> Result<String, Error> {
        self.enabled()?;
        let _gate = self.inner.gate.lock().await;
        let mut queue = Queue::new();
        let run_id = self
            .start_locked(workflow, input, start, &mut queue)
            .await?;
        self.pump(queue).await;
        Ok(run_id)
    }

    async fn start_locked(
        &self,
        workflow: &str,
        input: Value,
        start: Start,
        queue: &mut Queue,
    ) -> Result<String, Error> {
        let loaded = self.loaded();
        let found = loaded.find(workflow, None).ok_or_else(|| {
            if loaded.is_empty() {
                Error::NoneDefined
            } else {
                Error::UnknownWorkflow(workflow.to_owned())
            }
        })?;
        let definition = Arc::clone(&found.definition);
        if let Some(input_schema) = &definition.input {
            schema::validate(input_schema, &input).map_err(|problem| {
                Error::Invalid(format!("The input of {workflow} does not fit: {problem}"))
            })?;
        }
        let run_id = uuid::Uuid::new_v4().to_string();
        let key = start.key.unwrap_or_else(|| run_id.clone());
        let stamp = self.stamp();
        let mut run = Run {
            run_id: run_id.clone(),
            workflow: definition.name.clone(),
            version: definition.version,
            key: key.clone(),
            source: found.hash.clone(),
            status: Status::Running,
            title: format!("{} {key}", definition.name),
            detail: None,
            preview: None,
            pauses: 0,
            resumes_at: None,
            parent_run_id: start.parent.as_ref().map(|p| p.0.clone()),
            parent_step: start.parent.as_ref().map(|p| p.1.clone()),
            tags: definition.tags.clone(),
            subject: None,
            ending: None,
            started_at: stamp.clone(),
            updated_at: stamp,
            ended_at: None,
        };
        let mut scope = serde_json::Map::new();
        scope.insert("input".to_owned(), input.clone());
        scope.insert("run".to_owned(), drive::run_value(&run));
        if let Some(title) = definition.title.as_ref().and_then(|t| t.text(&scope)) {
            run.title = title;
        }
        let (source, hash) = (found.source.clone(), found.hash.clone());
        let parent = start.parent;
        let (made, created) = self
            .write(move |tx| {
                use rusqlite::OptionalExtension as _;
                let existing: Option<String> = tx
                    .prepare_cached(
                        "SELECT run_id FROM workflow_runs WHERE workflow = ?1 AND key = ?2",
                    )?
                    .query_row([&run.workflow, &run.key], |row| row.get(0))
                    .optional()?;
                if let Some(existing) = existing {
                    let found = store::require(tx, &existing)?;
                    if let Some(parent) = parent
                        && (found.parent_run_id.as_deref(), found.parent_step.as_deref())
                            != (Some(parent.0.as_str()), Some(parent.1.as_str()))
                    {
                        return Err(Error::Invalid(format!(
                            "Run {existing} of {} was started by something else under this key, \
                             so it cannot be invoked. Give the invoke a key of its own.",
                            run.workflow
                        )));
                    }
                    return Ok((found, false));
                }
                let pruned = tx
                    .prepare_cached(
                        "SELECT 1 FROM workflow_pruned_keys WHERE workflow = ?1 AND key = ?2",
                    )?
                    .exists([&run.workflow, &run.key])?;
                if pruned {
                    return Err(Error::Invalid(format!(
                        "The run of {} under this key was skipped and has since been deleted, so \
                         it is not started again. Give the start a key of its own.",
                        run.workflow
                    )));
                }
                tx.prepare_cached(
                    "INSERT OR IGNORE INTO workflow_sources (hash, source) VALUES (?1, ?2)",
                )?
                .execute([&hash, &source])?;
                store::insert_run(tx, &run, &input)?;
                Ok((run, true))
            })
            .await?;
        if created {
            self.changed();
            self.notify(&made, RunEventKind::Started);
            queue.push_back(made.run_id.clone());
        }
        Ok(made.run_id)
    }

    /// Carries on with a paused run: the step that failed runs again.
    pub async fn resume(&self, run_id: &str) -> Result<(), Error> {
        self.enabled()?;
        let _gate = self.inner.gate.lock().await;
        self.resume_locked(run_id).await?;
        self.pump(Queue::from([run_id.to_owned()])).await;
        Ok(())
    }

    async fn resume_locked(&self, run_id: &str) -> Result<(), Error> {
        let id = run_id.to_owned();
        let now = self.now_ms();
        let resumed = self
            .write(move |tx| {
                let mut run = store::require(tx, &id)?;
                if run.status != Status::Paused {
                    return Ok(None);
                }
                let cancelled = run
                    .ending
                    .as_ref()
                    .is_some_and(|e| e.status == Status::Cancelled);
                run.status = if cancelled {
                    Status::Cancelled
                } else {
                    Status::Running
                };
                run.detail = None;
                run.resumes_at = None;
                for mut step in store::steps(tx, &id)? {
                    if step.status != wire::WorkflowStepStatus::Failed
                        || run.ending.is_some() && step.name != commands::END_STEP
                    {
                        continue;
                    }
                    match &mut step.state {
                        store::State::Command => {
                            // An allowed failure already counted as a finished step.
                            if step.detail.is_none() {
                                continue;
                            }
                            step.attempts = 1;
                            // Ready, but not yet handed to the operating system.
                            step.due_at = Some(now);
                        }
                        store::State::Agent {
                            round,
                            correction,
                            launch,
                            turn,
                            brief,
                            deadline,
                        } => {
                            *round += 1;
                            *correction = 0;
                            *launch = None;
                            *turn = None;
                            *brief = None;
                            *deadline = None;
                        }
                        _ => {
                            store::delete_step(tx, &id, &step.name)?;
                            continue;
                        }
                    }
                    step.status = wire::WorkflowStepStatus::Running;
                    step.error = None;
                    step.detail = None;
                    step.ended_at = None;
                    store::save_step(tx, &id, &mut step)?;
                }
                store::save_run(tx, &run)?;
                Ok(Some(run))
            })
            .await?;
        if let Some(run) = resumed {
            self.changed();
            self.notify(&run, RunEventKind::Resumed);
        }
        Ok(())
    }

    /// Ends a run. A command already running finishes; its agents' turns are stopped.
    pub async fn cancel(&self, run_id: &str, reason: Option<String>) -> Result<(), Error> {
        self.enabled()?;
        let _gate = self.inner.gate.lock().await;
        let mut queue = Queue::new();
        self.cancel_locked(run_id, reason, &mut queue).await?;
        self.pump(queue).await;
        Ok(())
    }

    async fn cancel_locked(
        &self,
        run_id: &str,
        reason: Option<String>,
        queue: &mut Queue,
    ) -> Result<(), Error> {
        let definition = {
            let id = run_id.to_owned();
            let run = self.read(move |c| store::require(c, &id)).await?;
            if run.ended() {
                return Ok(());
            }
            self.definition_of(&run).await
        };
        let has_end = definition.is_ok_and(|d| d.on_end.is_some());
        let (id, stamp) = (run_id.to_owned(), self.stamp());
        let (run, questions, stops, children, waiting) = self
            .write(move |tx| {
                let mut run = store::require(tx, &id)?;
                let mut questions = Vec::new();
                let mut stops = Vec::new();
                for mut step in store::steps(tx, &id)? {
                    // A command runs on to its end; everything else stops waiting.
                    if step.open() && !matches!(step.state, store::State::Command) {
                        if let Some(stop) = stops::request(tx, &id, &step)? {
                            stops.push((step.name.clone(), stop));
                        }
                        if matches!(step.state, store::State::Ask { .. }) {
                            questions.push(step.name.clone());
                        }
                        step.complete("cancelled", Value::Null, &stamp);
                        step.status = wire::WorkflowStepStatus::Failed;
                        store::save_step(tx, &id, &mut step)?;
                    }
                }
                run.status = Status::Cancelled;
                run.detail.clone_from(&reason);
                run.resumes_at = None;
                run.updated_at.clone_from(&stamp);
                run.ended_at = Some(stamp.clone());
                // Cancelling a paused cleanup abandons it, without launching it again.
                let cleaning = run.ending.as_ref().is_some_and(|e| e.status == Status::Cancelled);
                run.ending = (has_end && !cleaning).then(|| Ending {
                    status: Status::Cancelled,
                    detail: reason.clone(),
                });
                store::save_run(tx, &run)?;
                let children = store::strings(
                    tx,
                    "SELECT run_id FROM workflow_runs WHERE parent_run_id = ?1 AND ended_at IS NULL",
                    [&id],
                )?;
                let waiting = store::leave_places(tx, &id, None)?;
                Ok((run, questions, stops, children, waiting))
            })
            .await?;
        self.changed();
        for (name, stop) in stops {
            let follower = self.memory().agents.remove(&(run_id.to_owned(), name));
            let follower = follower.map(|agent| {
                agent.cancelled.store(true, Ordering::Release);
                agent.task
            });
            self.stop_agent(stop, follower);
        }
        for step in questions {
            self.notify(
                &run,
                RunEventKind::InputResolved {
                    step,
                    resolution: "cancelled",
                },
            );
        }
        self.notify(
            &run,
            RunEventKind::Ended {
                outcome: "cancelled".to_owned(),
                detail: run.detail.clone(),
            },
        );
        for child in children {
            Box::pin(self.cancel_locked(&child, run.detail.clone(), queue)).await?;
        }
        queue.extend(waiting);
        queue.extend(run.parent_run_id.clone());
        queue.push_back(run.run_id);
        Ok(())
    }

    /// Drives every queued run until nothing is left to do at once.
    async fn pump(&self, mut queue: Queue) {
        while let Some(run_id) = queue.pop_front() {
            if let Err(error) = self.drive(&run_id, &mut queue).await {
                tracing::warn!(%error, run = run_id, "could not drive a workflow run");
            }
        }
        self.inner.wake.notify_one();
    }

    /// Stops background work and waits for the command runners to finish.
    pub async fn close(&self) {
        let commands = {
            let mut memory = self.memory();
            memory.closed = true;
            memory.stopping.clear();
            for (_, agent) in memory.agents.drain() {
                agent.task.abort();
            }
            for (_, task) in memory.following.drain() {
                task.abort();
            }
            memory
                .commands
                .drain()
                .map(|(_, RunningCommand { stop, task })| {
                    let _ = stop.send(());
                    task
                })
                .collect::<Vec<_>>()
        };
        for task in commands {
            let _ = task.await;
        }
    }
}

fn cut(text: &str) -> String {
    match text.char_indices().nth(DETAIL_CHARS) {
        Some((at, _)) => format!("{}…", text.get(..at).unwrap_or_default()),
        None => text.to_owned(),
    }
}
