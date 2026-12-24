//! The computer the agent asks from: one follower for each task that works on another computer.
//!
//! What a follower has to do stands in the task itself, so it goes on after a restart: a task
//! without a result is asked after, and one that ended here first is stopped there.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use http::{Method, StatusCode};
use tokio::sync::broadcast;
use tokio::sync::broadcast::error::RecvError;
use tokio_util::sync::CancellationToken;
use tokio_util::task::TaskTracker;
use uuid::Uuid;
use vanish_contracts::{
    CommandId, DelegatedTaskNotificationSource, EnvironmentId, MessageId,
    MonitorNotificationSourcePullRequestSectionOutcome as Outcome, NodeId,
    OrchestrationV2AppThread, OrchestrationV2Command, OrchestrationV2CommandMessageDispatch,
    OrchestrationV2CommandMessageDispatchDispatchMode as DispatchMode,
    OrchestrationV2CommandMessageDispatchDispatchModeQueueAfterActive as QueueAfterActive,
    OrchestrationV2CommandQueuedRunCancel, OrchestrationV2Notification,
    OrchestrationV2NotificationSource, OrchestrationV2RemoteTaskChild as Child,
    OrchestrationV2RunStatus as RunStatus, OrchestrationV2Subagent as Task,
    OrchestrationV2ThreadReference, OrchestrationV2TurnItemStatus as ItemStatus, RunId,
    RuntimeRequestId, ThreadId, lit,
};
use vanish_core::decide::delegation::remote_question_prefix;
use vanish_core::model::{DomainEvent, Error, Publication, ServerCommand};
use vanish_core::store::reads;
use vanish_core::threads::Threads;

use super::{HOLD_SECONDS, Halt, LOOK, Look, PATH, Report, STOP, Seen, sender};
use crate::http::{CallError, call};
use crate::{Directory, invalid};

const LONGEST_PAUSE: Duration = Duration::from_secs(5 * 60);
const FIRST_PAUSE: Duration = Duration::from_secs(2);
/// A person or an agent waits for this answer, so it is not tried for long.
const CANCEL_WITHIN: Duration = Duration::from_secs(10);

struct Inner {
    here: EnvironmentId,
    threads: Threads,
    directory: Directory,
    /// The tasks being followed, and whether to look once more when their follower ends.
    following: Mutex<HashMap<NodeId, bool>>,
    tasks: TaskTracker,
    stop: CancellationToken,
}

/// The tasks that work on other computers. Clones share everything.
#[derive(Clone)]
pub struct Work(Arc<Inner>);

enum Trouble {
    /// Asking again cannot help. The text is for the agent.
    Final(String),
    Later(String),
}

impl From<Error> for Trouble {
    fn from(error: Error) -> Self {
        Self::Later(error.to_string())
    }
}

impl From<CallError> for Trouble {
    fn from(error: CallError) -> Self {
        match error {
            CallError::Refused {
                status: StatusCode::GONE,
                message,
            } => Self::Final(message),
            error => Self::Later(error.to_string()),
        }
    }
}

fn is_open(task: &Task) -> bool {
    task.result.is_none()
}

/// Whether its chat there may still work although the task has ended here.
fn owes_stop(task: &Task) -> bool {
    let stopped = task
        .remote_child
        .as_ref()
        .and_then(|child| child.stopped_there);
    let ended_here = matches!(task.status, ItemStatus::Cancelled | ItemStatus::Interrupted);
    !is_open(task) && (stopped == Some(false) || (ended_here && stopped != Some(true)))
}

fn status_text(status: RunStatus) -> &'static str {
    match status {
        RunStatus::Completed => "completed",
        RunStatus::Cancelled => "cancelled",
        RunStatus::Interrupted | RunStatus::RolledBack => "interrupted",
        _ => "failed",
    }
}

fn result_status(status: ItemStatus) -> &'static str {
    match status {
        ItemStatus::Completed => "completed",
        ItemStatus::Cancelled => "cancelled",
        ItemStatus::Interrupted => "interrupted",
        _ => "failed",
    }
}

/// How a task ends here.
struct End {
    status: &'static str,
    result: String,
    report: Option<(RunId, Option<String>)>,
    /// `ran-out` or `stopped`; `None` leaves the chat there to be stopped.
    there: Option<&'static str>,
}

fn next_pause(pause: Duration) -> Duration {
    (pause * 2).min(LONGEST_PAUSE)
}

impl Work {
    pub(crate) fn new(
        here: EnvironmentId,
        threads: Threads,
        directory: Directory,
        tasks: TaskTracker,
        stop: CancellationToken,
    ) -> Self {
        let following = Mutex::default();
        Self(Arc::new(Inner {
            here,
            threads,
            directory,
            following,
            tasks,
            stop,
        }))
    }

    async fn task(&self, id: &NodeId) -> Result<Option<(Task, Child)>, Error> {
        let id = id.clone();
        let store = &self.0.threads.env().store;
        let task = store.read(move |conn| reads::subagent(conn, &id)).await?;
        Ok(task.and_then(|task| {
            let child = task.remote_child.clone()?;
            Some((task, child))
        }))
    }

    async fn thread(&self, id: &ThreadId) -> Result<Option<OrchestrationV2AppThread>, Error> {
        let id = id.clone();
        self.0
            .threads
            .env()
            .store
            .read(move |conn| reads::thread(conn, &id))
            .await
    }

    async fn ask<T: serde::de::DeserializeOwned>(
        &self,
        child: &Child,
        what: &str,
        question: &(impl serde::Serialize + Sync),
        within: Duration,
    ) -> Result<T, Trouble> {
        let found = self.0.directory.find(&child.environment_id).await?;
        let Some(computer) = found else {
            let label = &child.label;
            return Err(Trouble::Final(format!(
                "{label} is no longer one of the user's computers."
            )));
        };
        let Some(address) = computer.address else {
            return Err(Trouble::Later(format!(
                "{} does not answer.",
                computer.label
            )));
        };
        let path = format!("{PATH}{what}");
        Ok(call(&address, Method::POST, &path, Some(question), within).await?)
    }

    async fn stop_there(
        &self,
        task: &Task,
        child: &Child,
        key: &str,
        reason: Option<String>,
        within: Duration,
    ) -> Result<(), Trouble> {
        let run = child.run_id.as_ref().map_or("", |id| id.as_str());
        let command_id = CommandId::new(format!("command:remote-task:{key}:{}:{run}", task.id));
        let title = self
            .thread(&task.thread_id)
            .await?
            .map(|thread| thread.title);
        let halt = Halt {
            command_id: command_id.map_err(invalid)?,
            thread_id: child.thread_id.clone(),
            run_id: child.run_id.clone(),
            reason,
            by: sender(&self.0.here, task.thread_id.clone(), title),
        };
        match self
            .ask::<serde_json::Value>(child, STOP, &halt, within)
            .await
        {
            // Nothing is left there to stop.
            Err(Trouble::Final(_)) => Ok(()),
            answer => answer.map(drop),
        }
    }

    /// Ends the task here. The first result stands, so a second end does no harm; every try is a
    /// command of its own, so one that was refused does not block the next.
    async fn end(&self, task: &Task, stops: Option<u64>, end: End) -> Result<(), Error> {
        let command_id = CommandId::new(format!(
            "command:remote-task-complete:{}:{}",
            task.id,
            Uuid::new_v4()
        ));
        let (remote_result_run_id, executed_model) = end.report.unzip();
        let command = ServerCommand::DelegatedTaskRemoteComplete {
            command_id: command_id.map_err(invalid)?,
            parent_thread_id: task.thread_id.clone(),
            task_id: task.id.clone(),
            status: end.status.to_owned(),
            result: end.result,
            executed_model: executed_model.flatten(),
            remote_result_run_id,
            stopped_there: end.there.map(str::to_owned),
            stop_count: stops,
        };
        match self.0.threads.dispatch(command).await {
            Ok(_) => Ok(()),
            Err(error) => match self.task(&task.id).await? {
                Some((task, _)) if is_open(&task) => Err(error),
                _ => Ok(()),
            },
        }
    }

    /// One look at the task. `true` once nothing is left to do for it.
    async fn step(
        &self,
        id: &NodeId,
        known: &mut HashSet<RuntimeRequestId>,
    ) -> Result<bool, Trouble> {
        let mut published = self.0.threads.env().store.subscribe();
        let Some((task, child)) = self.task(id).await? else {
            return Ok(true);
        };
        if owes_stop(&task) {
            let key = format!("stop-{}", child.stop_count.unwrap_or(0));
            self.stop_there(&task, &child, &key, None, CANCEL_WITHIN * 3)
                .await?;
            let end = End {
                status: result_status(task.status),
                result: task.result.clone().unwrap_or_default(),
                report: None,
                there: Some("stopped"),
            };
            self.end(&task, child.stop_count, end).await?;
        }
        if !is_open(&task) {
            return Ok(self
                .task(id)
                .await?
                .is_none_or(|(task, _)| !owes_stop(&task)));
        }
        let look = Look {
            thread_id: child.thread_id.clone(),
            run_id: child.run_id.clone(),
            until_started: task.status == ItemStatus::Pending,
            known: known.iter().cloned().collect(),
        };
        let within = Duration::from_secs(HOLD_SECONDS + 15);
        let seen = tokio::select! {
            seen = self.ask::<Seen>(&child, LOOK, &look, within) => seen?,
            () = ended_here(&mut published, id) => return Ok(false),
        };
        if let Some(open) = &seen.questions {
            self.tell_questions(&task, &child, known, open).await?;
        }
        if task.status == ItemStatus::Pending
            && seen.status.is_some_and(|now| now != RunStatus::Queued)
        {
            self.started(&task).await?;
        }
        let end = match (seen.status, seen.report) {
            (
                _,
                Some(Report {
                    run_id,
                    status,
                    text,
                    executed_model,
                }),
            ) => End {
                status: status_text(status),
                result: text,
                report: Some((run_id, executed_model)),
                there: Some("ran-out"),
            },
            (None, None) => End {
                status: "failed",
                result: format!("The thread on {} has no turn to follow.", child.label),
                report: None,
                there: Some("ran-out"),
            },
            (Some(_), None) => return Ok(false),
        };
        self.end(&task, child.stop_count, end).await?;
        // A cancel that came first keeps its result and still wants the chat there stopped.
        Ok(self
            .task(id)
            .await?
            .is_none_or(|(task, _)| !is_open(&task) && !owes_stop(&task)))
    }

    async fn started(&self, task: &Task) -> Result<(), Error> {
        let command_id = CommandId::new(format!("command:remote-task-start:{}", task.id));
        let command = ServerCommand::DelegatedTaskRemoteStart {
            command_id: command_id.map_err(invalid)?,
            parent_thread_id: task.thread_id.clone(),
            task_id: task.id.clone(),
        };
        match self.0.threads.dispatch(command).await {
            Ok(_) => Ok(()),
            Err(error) => match self.task(&task.id).await? {
                Some((task, _)) if task.status == ItemStatus::Pending => Err(error),
                _ => Ok(()),
            },
        }
    }

    /// Tells the chat here about questions its task has there, and takes back what it was told
    /// about answered ones as long as its agent has not read it.
    async fn tell_questions(
        &self,
        task: &Task,
        child: &Child,
        known: &mut HashSet<RuntimeRequestId>,
        open: &[RuntimeRequestId],
    ) -> Result<(), Error> {
        let prefix = remote_question_prefix(&task.id);
        let answered: Vec<_> = known
            .iter()
            .filter(|id| !open.contains(id))
            .cloned()
            .collect();
        for id in answered {
            self.take_back(&task.thread_id, &format!("{prefix}{id}"))
                .await?;
            known.remove(&id);
        }
        for id in open {
            if known.contains(id) {
                continue;
            }
            let thread = self.thread(&task.thread_id).await?;
            let listens = thread
                .is_some_and(|thread| thread.archived_at.is_none() && thread.deleted_at.is_none());
            if listens {
                let question = question(task, child, id, &prefix)?;
                self.0.threads.dispatch(question).await?;
            }
            known.insert(id.clone());
        }
        Ok(())
    }

    async fn take_back(&self, thread_id: &ThreadId, message_id: &str) -> Result<(), Error> {
        let queued = self.queued(thread_id).await?;
        let Some((run_id, _)) = queued
            .into_iter()
            .find(|(_, message)| message.as_str() == message_id)
        else {
            return Ok(());
        };
        let command_id = CommandId::new(format!("command:cancel:{message_id}")).map_err(invalid)?;
        let cancel = OrchestrationV2CommandQueuedRunCancel {
            r#type: lit::QueuedRunCancel,
            command_id,
            thread_id: thread_id.clone(),
            run_id,
        };
        let cancel = OrchestrationV2Command::QueuedRunCancel(cancel);
        match self.0.threads.dispatch(cancel).await {
            // It started in the meantime; the agent then reads that the question is answered.
            Err(error)
                if self
                    .queued(thread_id)
                    .await?
                    .iter()
                    .any(|(_, id)| id.as_str() == message_id) =>
            {
                Err(error)
            }
            _ => Ok(()),
        }
    }

    async fn queued(&self, thread_id: &ThreadId) -> Result<Vec<(RunId, MessageId)>, Error> {
        let id = thread_id.clone();
        let runs = self
            .0
            .threads
            .env()
            .store
            .read(move |conn| reads::live_runs(conn, &id))
            .await?;
        let queued = runs
            .into_iter()
            .filter(|run| run.status == RunStatus::Queued);
        Ok(queued.map(|run| (run.id, run.user_message_id)).collect())
    }

    /// The questions its chat was told about and has not read yet.
    async fn told(
        &self,
        thread_id: &ThreadId,
        task_id: &NodeId,
    ) -> Result<HashSet<RuntimeRequestId>, Error> {
        let prefix = remote_question_prefix(task_id);
        let queued = self.queued(thread_id).await?;
        let ids = queued
            .iter()
            .filter_map(|(_, id)| id.as_str().strip_prefix(&prefix));
        Ok(ids
            .filter_map(|id| RuntimeRequestId::new(id).ok())
            .collect())
    }

    async fn follow_to_end(&self, thread_id: &ThreadId, id: &NodeId) {
        let mut known = None;
        let mut pause = FIRST_PAUSE;
        let mut offers = self.0.directory.offers_changed();
        loop {
            let done = match &mut known {
                Some(known) => self.step(id, known).await,
                None => match self.told(thread_id, id).await {
                    Ok(told) => {
                        known = Some(told);
                        continue;
                    }
                    Err(error) => Err(error.into()),
                },
            };
            let why = match done {
                Ok(true) => return,
                Ok(false) => {
                    pause = FIRST_PAUSE;
                    continue;
                }
                Err(Trouble::Final(reason)) => match self.give_up(id, reason).await {
                    Ok(()) => return,
                    Err(error) => error.to_string(),
                },
                Err(Trouble::Later(why)) => why,
            };
            tracing::info!(
                task = id.as_str(),
                why,
                "a task on another computer is asked after later"
            );
            tokio::select! {
                () = tokio::time::sleep(pause) => pause = next_pause(pause),
                // The app that has the way to it is back.
                Ok(()) = offers.changed() => {}
            }
        }
    }

    async fn give_up(&self, id: &NodeId, reason: String) -> Result<(), Error> {
        let Some((task, child)) = self.task(id).await? else {
            return Ok(());
        };
        let end = End {
            status: "failed",
            result: reason,
            report: None,
            there: Some("stopped"),
        };
        self.end(&task, child.stop_count, end).await
    }

    /// Follows a task until it has ended on both sides. Asked again for one that is followed, it
    /// looks once more before it ends.
    fn follow(&self, thread_id: ThreadId, id: NodeId) {
        {
            let mut following = self
                .0
                .following
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            if let Some(again) = following.get_mut(&id) {
                *again = true;
                return;
            }
            following.insert(id.clone(), false);
        }
        let this = self.clone();
        self.0.tasks.spawn(async move {
            let stop = this.0.stop.clone();
            loop {
                tokio::select! {
                    () = this.follow_to_end(&thread_id, &id) => {}
                    () = stop.cancelled() => return,
                }
                let mut following = this
                    .0
                    .following
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner);
                match following.get_mut(&id) {
                    Some(again) if *again => *again = false,
                    _ => {
                        following.remove(&id);
                        return;
                    }
                }
            }
        });
    }

    /// What a commit changed about tasks on other computers.
    pub(crate) fn notice(&self, publication: &Publication) {
        for stored in &publication.events {
            if let DomainEvent::SubagentUpdated(event) = &stored.event
                && event.payload.remote_child.is_some()
                && (is_open(&event.payload) || owes_stop(&event.payload))
            {
                self.follow(event.payload.thread_id.clone(), event.payload.id.clone());
            }
        }
    }

    /// Follows every task that is not done, as after a start.
    pub(crate) async fn follow_all(&self) {
        match self
            .0
            .threads
            .env()
            .store
            .read(reads::open_remote_tasks)
            .await
        {
            Ok(open) => open
                .into_iter()
                .for_each(|(thread_id, id)| self.follow(thread_id, id)),
            Err(error) => tracing::error!(%error, "could not look for tasks on other computers"),
        }
    }

    /// Cancels a task: here at once, and there now or as soon as the computer answers. One that
    /// has its result keeps it, and only follow-up work there is stopped.
    ///
    /// # Errors
    /// When the end of the task cannot be written down.
    pub async fn cancel(&self, task: &Task, reason: Option<String>) -> Result<(), Error> {
        let Some(child) = &task.remote_child else {
            return Ok(());
        };
        let key = format!("cancel-{}", Uuid::new_v4());
        let stopped = self
            .stop_there(task, child, &key, reason.clone(), CANCEL_WITHIN)
            .await;
        let there = stopped.is_ok().then_some("stopped");
        if let Some(result) = &task.result {
            let status = result_status(task.status);
            let end = End {
                status,
                result: result.clone(),
                report: None,
                there,
            };
            return self.end(task, child.stop_count, end).await;
        }
        let mut result = reason.map_or_else(
            || "Cancelled.".to_owned(),
            |reason| format!("Cancelled: {reason}"),
        );
        if let Err(Trouble::Final(why) | Trouble::Later(why)) = stopped {
            let label = &child.label;
            result.push_str(&format!(
                " It could not be stopped on {label} yet and may still run there: {why}"
            ));
        }
        let end = End {
            status: "cancelled",
            result,
            report: None,
            there,
        };
        self.end(task, child.stop_count, end).await
    }
}

/// Resolves when a task has got its result here, or when commits were missed.
async fn ended_here(published: &mut broadcast::Receiver<Arc<Publication>>, id: &NodeId) {
    loop {
        match published.recv().await {
            Ok(publication) => {
                let ended = publication.events.iter().any(|stored| {
                    matches!(&stored.event, DomainEvent::SubagentUpdated(event)
                        if event.payload.id == *id && !is_open(&event.payload))
                });
                if ended {
                    return;
                }
            }
            Err(RecvError::Lagged(_)) => return,
            Err(RecvError::Closed) => std::future::pending().await,
        }
    }
}

fn question(
    task: &Task,
    child: &Child,
    id: &RuntimeRequestId,
    prefix: &str,
) -> Result<OrchestrationV2Command, Error> {
    let arguments = serde_json::json!({
        "environmentId": child.environment_id,
        "threadId": child.thread_id,
        "requestId": id,
    });
    let text = format!(
        "Delegated task {} is blocked on a question. Use vanish_pending_request with {arguments} for both actions. Read it with action read. If still pending, answer with action respond when the answer follows from the task or the user's instructions. Otherwise ask the user first.",
        task.id
    );
    let command_id = CommandId::new(format!("command:{prefix}{id}")).map_err(invalid)?;
    let message_id = MessageId::new(format!("{prefix}{id}")).map_err(invalid)?;
    let message = OrchestrationV2CommandMessageDispatch {
        notification: Some(OrchestrationV2Notification {
            source: OrchestrationV2NotificationSource::DelegatedTask(
                DelegatedTaskNotificationSource {
                    kind: lit::DelegatedTask,
                    task_ids: vec![task.id.clone()],
                    child_thread_id: None,
                },
            ),
            source_run_id: task.run_id.clone(),
            outcome: Outcome::Updated,
            summary: "Delegated task has a question".to_owned(),
            detail: None,
            threads: Some(vec![OrchestrationV2ThreadReference {
                environment_id: Some(child.environment_id.clone()),
                thread_id: child.thread_id.clone(),
                title: child.title.clone(),
            }]),
        }),
        dispatch_mode: DispatchMode::QueueAfterActive(QueueAfterActive {
            r#type: lit::QueueAfterActive,
        }),
        ..crate::plain_message(task.thread_id.clone(), command_id, message_id, text)
    };
    Ok(OrchestrationV2Command::MessageDispatch(Box::new(message)))
}
