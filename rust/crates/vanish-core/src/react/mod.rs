//! What follows from committed events: the reactors at the end of `Orchestrator.ts`, run
//! finalization, provider continuation, limit recovery and the delegated task reactors. Every
//! reaction is found again from rows after a restart (`startup`); the only memory is what is
//! being waited for. Package D.

mod compaction;
mod continuation;
mod delegation;
mod limits;
mod questions;
mod runs;
mod startup;
#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use tokio::sync::Notify;
use tokio::sync::broadcast::error::RecvError;
use tokio::task::JoinSet;
use vanish_contracts::{
    CommandId, DateTimeUtc, OrchestrationV2Run, OrchestrationV2RunStatus,
    OrchestrationV2ThreadHandoff, ProviderThreadId, RunId, ServerSettings, ThreadId,
};
use vanish_db::rusqlite::Connection;

pub use compaction::NextRun;
pub use delegation::{recover_delegated_task, stop_delegated_tasks};

use crate::Env;
use crate::decide::background::{task_holds_completion, task_id};
use crate::decide::view::View;
use crate::dispatch::{CommandSink, Dispatcher};
use crate::model::{
    Command, DispatchResult, DomainEvent, Error, IdRequest, Publication, ServerCommand,
};
use crate::sessions::Sessions;

pub struct Reactors {
    env: Env,
    sessions: Arc<Sessions>,
    dispatcher: Arc<Dispatcher>,
    settings_changed: Notify,
    next_run: OnceLock<NextRun>,
    /// Held by [`Self::run`]: there is only one receiver, and a run that panicked leaves it here.
    continuations: tokio::sync::Mutex<continuation::Requests>,
}

/// Timers stand still while the computer sleeps, but what is waited for is a time of day: a long
/// wait looks at the clock again this often.
const LONGEST_NAP: Duration = Duration::from_secs(5 * 60);

/// Something to do once a known time comes.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Timer {
    /// A completion wake whose last start failed.
    Offer(ThreadId, RunId),
    /// A delegated task update for the parent that failed, and how often it did.
    Parent(ThreadId, u32),
    /// The compaction of a thread that is idle since this run.
    Compact(ThreadId, RunId),
}

/// What a spawned wait waited for.
enum Waited {
    /// The turn-end capture of a run.
    Capture(ThreadId, RunId),
    /// The restart continuations of a parent, before its completion wake.
    Offer(ThreadId, RunId),
}

/// What the running reactor waits for. Everything here is found again from rows.
#[derive(Default)]
struct Waiting {
    timers: BTreeSet<(DateTimeUtc, Timer)>,
    waits: JoinSet<Waited>,
    /// The runs in `waits` for their capture.
    captures: BTreeSet<RunId>,
    /// The background tasks that held a provider thread's completion when last seen.
    holding: BTreeMap<ProviderThreadId, BTreeSet<String>>,
    limits: limits::Recovery,
}

impl Reactors {
    #[must_use]
    pub fn new(env: Env, sessions: Arc<Sessions>, dispatcher: Arc<Dispatcher>) -> Self {
        Self {
            env,
            sessions,
            dispatcher,
            settings_changed: Notify::new(),
            next_run: OnceLock::new(),
            continuations: tokio::sync::Mutex::new(None),
        }
    }

    /// Limit recovery reads the settings again.
    pub fn settings_changed(&self) {
        self.settings_changed.notify_one();
    }

    /// Reacts to publications until the future is dropped. Call it once recovery has run. It may
    /// be started again after a panic.
    pub async fn run(&self) -> Result<(), Error> {
        // Subscribed first, so nothing committed during the startup pass is missed.
        let mut published = self.env.store.subscribe();
        let mut continuations = self.continuations.lock().await;
        if continuations.is_none() {
            *continuations = self.sessions.continuation_requests();
        }
        let mut waiting = Waiting::default();
        self.startup(&mut waiting).await;
        loop {
            self.recover_limits(&mut waiting.limits).await;
            let now = self.env.clock.now();
            let wake = waiting
                .timers
                .first()
                .map(|(at, _)| *at)
                .into_iter()
                .chain(waiting.limits.due())
                .min();
            let sleep = wake.map(|at| {
                let millis = at.epoch_millis().saturating_sub(now.epoch_millis()).max(0);
                Duration::from_millis(millis.unsigned_abs()).min(LONGEST_NAP)
            });
            tokio::select! {
                publication = published.recv() => match publication {
                    Ok(publication) => self.publication(&publication, &mut waiting).await,
                    // The rows find everything again.
                    Err(RecvError::Lagged(_)) => self.startup(&mut waiting).await,
                    Err(RecvError::Closed) => return Ok(()),
                },
                request = continuation::next(&mut continuations) => {
                    let (driver, request) = request;
                    warned("provider continuation", self.continuation(driver, request).await);
                }
                Some(waited) = waiting.waits.join_next() => match waited {
                    Ok(Waited::Capture(thread_id, run_id)) => {
                        self.after_capture(&thread_id, &run_id, &mut waiting).await;
                    }
                    Ok(Waited::Offer(thread_id, run_id)) => {
                        warned(
                            "completion delivery",
                            self.offer(&thread_id, &run_id, &mut waiting).await,
                        );
                    }
                    Err(error) => tracing::warn!(%error, "a reaction's wait failed"),
                },
                () = self.settings_changed.notified() => waiting.limits.look_again(),
                () = sleep_for(sleep) => self.due(&mut waiting).await,
            }
        }
    }

    /// Delivers finished delegated tasks to their parent (`offerDelegatedCompletionDeliveries`).
    pub async fn offer_delegated_completions(
        &self,
        parent_thread_id: &ThreadId,
    ) -> Result<(), Error> {
        let mut waiting = Waiting::default();
        self.offer_thread(parent_thread_id, &mut waiting).await
    }

    async fn due(&self, waiting: &mut Waiting) {
        let now = self.env.clock.now();
        while waiting.timers.first().is_some_and(|(at, _)| *at <= now) {
            if let Some((_, timer)) = waiting.timers.pop_first() {
                match timer {
                    Timer::Offer(thread_id, run_id) => {
                        warned(
                            "completion delivery",
                            self.offer(&thread_id, &run_id, waiting).await,
                        );
                    }
                    Timer::Parent(child_id, failures) => {
                        self.retry_parent(&child_id, failures, waiting).await;
                    }
                    Timer::Compact(thread_id, run_id) => {
                        warned(
                            "idle compaction",
                            self.compact_idle(&thread_id, &run_id, waiting).await,
                        );
                    }
                }
            }
        }
    }

    async fn publication(&self, publication: &Publication, waiting: &mut Waiting) {
        // Only the newest state of a run in one commit matters.
        let mut runs: BTreeMap<RunId, (ThreadId, &OrchestrationV2Run)> = BTreeMap::new();
        for stored in &publication.events {
            waiting.limits.follow(&stored.event);
            match &stored.event {
                DomainEvent::RunUpdated(event) => {
                    runs.insert(
                        event.payload.id.clone(),
                        (event.thread_id.clone(), &event.payload),
                    );
                    if event
                        .payload
                        .delegated_completion
                        .as_ref()
                        .is_some_and(|cohort| cohort.delivery.is_some())
                    {
                        warned(
                            "completion delivery",
                            self.offer(&event.thread_id, &event.payload.id, waiting)
                                .await,
                        );
                    }
                }
                DomainEvent::RuntimeRequestUpdated(event) => {
                    warned(
                        "delegated task question",
                        self.question_changed(&event.thread_id, &event.payload)
                            .await,
                    );
                }
                DomainEvent::ProviderTurnUpdated(event) => {
                    if event.payload.status.as_str() == "running"
                        && let Some(attempt) = &event.payload.run_attempt_id
                    {
                        warned(
                            "deferred steer",
                            self.deferred_steers(&event.thread_id, attempt).await,
                        );
                    }
                }
                DomainEvent::SubagentUpdated(event) => {
                    let task = &event.payload;
                    warned(
                        "delegated task question",
                        self.task_changed(&event.thread_id, task).await,
                    );
                    if !delegation::is_working(task.status) {
                        self.update_parent(&event.thread_id, None, waiting).await;
                    }
                }
                // Work a child's turn left behind settles without a run update: a task seen
                // holding leaves the provider thread's roster.
                DomainEvent::ProviderThreadUpdated(event) => {
                    let holding: BTreeSet<String> = event
                        .payload
                        .pending_background_tasks
                        .iter()
                        .filter(|task| task_holds_completion(task))
                        .map(|task| task_id(task).to_owned())
                        .collect();
                    let id = event.payload.id.clone();
                    let previous = if holding.is_empty() {
                        waiting.holding.remove(&id)
                    } else {
                        waiting.holding.insert(id, holding.clone())
                    };
                    if previous.is_some_and(|previous| !previous.is_subset(&holding)) {
                        self.update_parent(&event.thread_id, None, waiting).await;
                    }
                }
                // A move that ended or failed frees the queue, and so does a pull request read,
                // a stopped watch or an unlink that releases a wake.
                DomainEvent::ThreadArchived(event)
                    if matches!(
                        event.r#type.as_str(),
                        "thread.metadata-updated" | "thread.pull-request-synced"
                    ) =>
                {
                    if matches!(
                        event.payload.handoff,
                        None | Some(OrchestrationV2ThreadHandoff::Failed(_))
                    ) {
                        warned(
                            "queued run",
                            self.start_queued_if_idle(&event.thread_id).await,
                        );
                    }
                }
                DomainEvent::ThreadPullRequestLinkUpdated(event) => {
                    warned(
                        "queued run",
                        self.start_queued_if_idle(&event.thread_id).await,
                    );
                }
                // A follow-up of a steer can be queued with nothing running.
                DomainEvent::RunCreated(event)
                    if event.payload.status == OrchestrationV2RunStatus::Queued =>
                {
                    warned(
                        "queued run",
                        self.start_queued_if_idle(&event.thread_id).await,
                    );
                }
                _ => {}
            }
        }
        for (thread_id, run) in runs.into_values() {
            // A restart reconciled these; only a held queue changes what a parent sees.
            let held =
                run.status == OrchestrationV2RunStatus::Queued && run.queue_held == Some(true);
            if publication.restart_reconcile && !held {
                continue;
            }
            self.run_changed(&thread_id, run, waiting).await;
            if run.status == OrchestrationV2RunStatus::Completed {
                warned(
                    "idle compaction",
                    self.compact_idle(&thread_id, &run.id, waiting).await,
                );
            }
        }
    }

    /// Only these reactions tell a parent about its child before a restart; a dropped one
    /// leaves its task running.
    async fn update_parent(
        &self,
        child_id: &ThreadId,
        sync_run_id: Option<&RunId>,
        waiting: &mut Waiting,
    ) {
        if warned(
            "delegated task",
            self.finalize_child(child_id, sync_run_id).await,
        )
        .is_none()
        {
            self.retry_later(child_id, 1, waiting);
        }
    }

    async fn retry_parent(&self, child_id: &ThreadId, failures: u32, waiting: &mut Waiting) {
        // A failed attempt may have committed the result before offering its wake.
        let parent = {
            let child_id = child_id.clone();
            self.view(move |view| {
                Ok(view
                    .thread(&child_id)?
                    .and_then(|child| child.lineage.parent_thread_id.clone()))
            })
            .await
        };
        if let Some(Some(parent_id)) = warned("delegated task", parent) {
            warned(
                "completion delivery",
                self.offer_thread(&parent_id, waiting).await,
            );
        }
        if warned("delegated task", self.finalize_child(child_id, None).await).is_none() {
            self.retry_later(child_id, failures.saturating_add(1), waiting);
        }
    }

    /// Doubling from one second to half a minute, for about an hour.
    fn retry_later(&self, child_id: &ThreadId, failures: u32, waiting: &mut Waiting) {
        if failures > 125 {
            return;
        }
        let seconds = 1_u64 << failures.saturating_sub(1).min(5);
        let at = after(self.env.clock.now(), Duration::from_secs(seconds.min(30)));
        waiting
            .timers
            .insert((at, Timer::Parent(child_id.clone(), failures)));
    }

    fn command_id(&self, name: &str) -> Result<CommandId, Error> {
        let id = self.env.ids.allocate(IdRequest::Command {
            fixture_name: "reaction",
            command_name: name,
        });
        command_id(id)
    }

    async fn dispatch_server(&self, command: ServerCommand) -> Result<DispatchResult, Error> {
        self.dispatcher
            .dispatch(Command::Server(Box::new(command)))
            .await
    }

    /// Reads through the views the decisions use.
    async fn view<T, F>(&self, work: F) -> Result<T, Error>
    where
        F: FnOnce(&View<'_>) -> Result<T, Error> + Send + 'static,
        T: Send + 'static,
    {
        read_view(&self.env, work).await
    }
}

async fn read_view<T, F>(env: &Env, work: F) -> Result<T, Error>
where
    F: FnOnce(&View<'_>) -> Result<T, Error> + Send + 'static,
    T: Send + 'static,
{
    env.store.read(|conn| work(&View::new(conn))).await
}

fn command_id(id: String) -> Result<CommandId, Error> {
    CommandId::new(id.as_str()).map_err(|error| Error::StoredRecord {
        table: "receipts",
        cause: error.to_string(),
    })
}

/// The time `wait` after `now`, or `now` where the calendar ends.
fn after(now: DateTimeUtc, wait: Duration) -> DateTimeUtc {
    let millis = i64::try_from(wait.as_millis()).unwrap_or(i64::MAX);
    DateTimeUtc::from_epoch_millis(now.epoch_millis().saturating_add(millis)).unwrap_or(now)
}

async fn sleep_for(duration: Option<Duration>) {
    match duration {
        Some(duration) => tokio::time::sleep(duration).await,
        None => std::future::pending().await,
    }
}

/// A reaction that fails is logged; the rows find it again at the next start.
fn warned<T>(reaction: &str, result: Result<T, Error>) -> Option<T> {
    match result {
        Ok(value) => Some(value),
        Err(error) => {
            tracing::warn!(reaction, %error, "a reaction failed");
            None
        }
    }
}

/// The threads of `thread_ids` with a run that waits for a usage limit to reset and will go on
/// by itself (`heldForLimitRecovery` in `storageCleanup.ts`). Fills
/// [`crate::model::Facts::held_for_limit_reset`] and the cleanup host's snapshot.
pub fn held_for_limit_reset(
    conn: &Connection,
    thread_ids: &[ThreadId],
    settings: &ServerSettings,
    now: DateTimeUtc,
) -> Result<BTreeSet<ThreadId>, Error> {
    let mut held = BTreeSet::new();
    for thread_id in thread_ids {
        if crate::decide::limit_recovery::held(conn, thread_id, settings, now)? {
            held.insert(thread_id.clone());
        }
    }
    Ok(held)
}
