//! Stops that go past a chat's own Stop button: its agent's process, and one workflow of it.

use std::sync::Arc;
use std::time::Duration;

use vanish_contracts::{
    CommandId, OrchestrationV2CommandRunInterrupt, OrchestrationV2ForceStopThreadError,
    OrchestrationV2ForceStopThreadInput, OrchestrationV2ForceStopThreadResult,
    OrchestrationV2ForceStopThreadResultOutcome as Outcome, OrchestrationV2ProviderTurn,
    OrchestrationV2ProviderTurnStatus, OrchestrationV2Run, OrchestrationV2RunStatus,
    OrchestrationV2StopWorkflowError, OrchestrationV2StopWorkflowErrorReason as Reason,
    OrchestrationV2StopWorkflowInput, OrchestrationV2SubagentOrigin, OrchestrationV2TurnItemStatus,
    ProviderSessionId, ThreadId,
};
use vanish_core::Env;
use vanish_core::decide::thread_state::is_active_run;
use vanish_core::dispatch::CommandSink;
use vanish_core::model::{Command, Error, ServerCommand};
use vanish_core::sessions::Sessions;
use vanish_core::store::reads;

const FORCED: &str = "Force stopped by user";
const RELEASED_WITHIN: Duration = Duration::from_secs(10);
const TASK_ENDS_WITHIN: Duration = Duration::from_secs(15);

#[derive(Clone)]
pub(crate) struct Stopping {
    pub(crate) env: Env,
    pub(crate) sessions: Arc<Sessions>,
    pub(crate) commands: Arc<dyn CommandSink>,
}

/// What a forced stop acts on.
struct Target {
    run: Option<OrchestrationV2Run>,
    turn: Option<OrchestrationV2ProviderTurn>,
    sessions: Vec<ProviderSessionId>,
}

/// The active run, else the latest that started. Queued ones never ran.
fn target_run(runs: Vec<OrchestrationV2Run>) -> Option<OrchestrationV2Run> {
    let active = runs.iter().rposition(is_active_run);
    let started = || {
        runs.iter()
            .rposition(|run| run.status != OrchestrationV2RunStatus::Queued)
    };
    let at = active.or_else(started)?;
    runs.into_iter().nth(at)
}

impl Stopping {
    async fn target(&self, thread_id: &ThreadId) -> Result<Target, Error> {
        let thread_id = thread_id.clone();
        self.env
            .store
            .read(move |conn| {
                if reads::thread(conn, &thread_id)?.is_none() {
                    return Err(Error::ThreadNotFound { thread_id });
                }
                let run = target_run(reads::runs(conn, &thread_id)?);
                let turn = match &run {
                    None => None,
                    Some(run) => {
                        reads::provider_turns(conn, &thread_id)?
                            .into_iter()
                            .rfind(|turn| {
                                run.active_attempt_id.is_some()
                                    && turn.run_attempt_id == run.active_attempt_id
                                    && (!is_active_run(run)
                                        || turn.status
                                            == OrchestrationV2ProviderTurnStatus::Running)
                            })
                    }
                };
                let mut sessions: Vec<ProviderSessionId> = Vec::new();
                for thread in reads::provider_threads(conn, &thread_id)? {
                    if thread.app_thread_id.as_ref() == Some(&thread_id)
                        && let Some(session) = thread.provider_session_id
                        && !sessions.contains(&session)
                    {
                        sessions.push(session);
                    }
                }
                Ok(Target {
                    run,
                    turn,
                    sessions,
                })
            })
            .await
    }

    /// Whether a message that waited has started on the session meanwhile; that run is not this
    /// stop's to end. When it cannot be told, the session is kept.
    async fn went_on(
        &self,
        thread_id: &ThreadId,
        session: &ProviderSessionId,
        through: u64,
    ) -> bool {
        let (thread_id, session) = (thread_id.clone(), session.clone());
        self.env
            .store
            .read(move |conn| {
                let on_session: Vec<_> = reads::provider_threads(conn, &thread_id)?
                    .into_iter()
                    .filter(|thread| thread.provider_session_id.as_ref() == Some(&session))
                    .map(|thread| thread.id)
                    .collect();
                Ok(reads::runs(conn, &thread_id)?.iter().any(|run| {
                    run.ordinal > through
                        && is_active_run(run)
                        && run
                            .provider_thread_id
                            .as_ref()
                            .is_some_and(|thread| on_session.contains(thread))
                }))
            })
            .await
            .unwrap_or(true)
    }

    pub(crate) async fn force(
        &self,
        input: OrchestrationV2ForceStopThreadInput,
    ) -> Result<OrchestrationV2ForceStopThreadResult, OrchestrationV2ForceStopThreadError> {
        let failed = |error: Error| OrchestrationV2ForceStopThreadError {
            tag: Default::default(),
            thread_id: input.thread_id.clone(),
            reason: None,
            cause: Some(error.receipt_message().into()),
        };
        let target = self.target(&input.thread_id).await.map_err(failed)?;
        if input.run_id.is_some() && input.run_id != target.run.as_ref().map(|run| run.id.clone()) {
            return Err(OrchestrationV2ForceStopThreadError {
                tag: Default::default(),
                thread_id: input.thread_id,
                reason: Some(Default::default()),
                cause: None,
            });
        }
        let through = target.run.as_ref().map_or(0, |run| run.ordinal);
        if let Some(command) = self.ending(&input.thread_id, &target).map_err(failed)? {
            self.commands.dispatch(command).await.map_err(failed)?;
        }
        let mut outcome = Outcome::Released;
        for session in target.sessions {
            if !self.sessions.is_live(&session)
                || self.went_on(&input.thread_id, &session, through).await
            {
                continue;
            }
            let (sessions, thread_id) = (Arc::clone(&self.sessions), input.thread_id.clone());
            // Goes on by itself when the program takes longer to end than the caller waits.
            let release = tokio::spawn(async move {
                let detail = Some(FORCED.to_owned());
                let released = sessions.detach(&session, &thread_id, detail).await;
                if let Err(error) = released {
                    tracing::warn!(%error, thread = %thread_id, "could not end a session");
                }
            });
            if tokio::time::timeout(RELEASED_WITHIN, release)
                .await
                .is_err()
            {
                outcome = Outcome::Releasing;
            }
        }
        Ok(OrchestrationV2ForceStopThreadResult {
            outcome,
            shared_with_thread_ids: Vec::new(),
        })
    }

    /// The command that ends what the target still has on record. A run that has ended may hold
    /// background work.
    fn ending(&self, thread_id: &ThreadId, target: &Target) -> Result<Option<Command>, Error> {
        let Some(run) = &target.run else {
            return Ok(None);
        };
        let command_id = CommandId::new(format!(
            "server:force-stop:{}:{}",
            run.id,
            self.env.clock.now().epoch_millis()
        ))
        .map_err(|error| Error::StoredRecord {
            table: "commands",
            cause: error.to_string(),
        })?;
        Ok(match &target.turn {
            Some(turn) => Some(
                ServerCommand::ThreadBackgroundWorkSettle {
                    command_id,
                    thread_id: thread_id.clone(),
                    provider_thread_id: turn.provider_thread_id.clone(),
                    provider_turn_id: turn.id.clone(),
                    reason: Some(FORCED.to_owned()),
                    subagent: None,
                }
                .into(),
            ),
            None if is_active_run(run) => Some(
                ServerCommand::InterruptIfRunning(Box::new(OrchestrationV2CommandRunInterrupt {
                    r#type: Default::default(),
                    command_id,
                    thread_id: thread_id.clone(),
                    run_id: run.id.clone(),
                    reason: Some(FORCED.to_owned()),
                    stopped_by: None,
                    hold_queue: None,
                }))
                .into(),
            ),
            None => None,
        })
    }

    pub(crate) async fn workflow(
        &self,
        input: OrchestrationV2StopWorkflowInput,
    ) -> Result<(), OrchestrationV2StopWorkflowError> {
        let refused = |reason: Reason, cause: Option<String>| OrchestrationV2StopWorkflowError {
            tag: Default::default(),
            thread_id: input.thread_id.clone(),
            subagent_id: input.subagent_id.clone(),
            reason,
            cause: cause.map(Into::into),
        };
        let (session, task_id) = self
            .workflow_task(&input)
            .await
            .map_err(|error| match error {
                NoTask::Unknown(error) => refused(Reason::Unavailable, Some(error.to_string())),
                NoTask::Refused(reason) => refused(reason, None),
            })?;
        let session = self
            .sessions
            .get(&session, &input.thread_id)
            .await
            .ok_or_else(|| refused(Reason::Unavailable, None))?;
        match tokio::time::timeout(TASK_ENDS_WITHIN, session.stop_task(task_id)).await {
            Ok(Ok(())) => Ok(()),
            Ok(Err(error)) => Err(refused(Reason::StopFailed, Some(error.to_string()))),
            Err(_) => Err(refused(Reason::StopFailed, None)),
        }
    }

    async fn workflow_task(
        &self,
        input: &OrchestrationV2StopWorkflowInput,
    ) -> Result<(ProviderSessionId, String), NoTask> {
        let (thread_id, subagent_id) = (input.thread_id.clone(), input.subagent_id.clone());
        self.env
            .store
            .read(move |conn| {
                let live = reads::thread(conn, &thread_id)?
                    .is_some_and(|thread| thread.deleted_at.is_none());
                if !live {
                    return Ok(Err(NoTask::Refused(Reason::Unavailable)));
                }
                let task = reads::subagent(conn, &subagent_id)?.filter(|task| {
                    task.thread_id == thread_id
                        && task.workflow.is_some()
                        && task.status == OrchestrationV2TurnItemStatus::Running
                });
                let Some(task) = task else {
                    return Ok(Err(NoTask::Refused(Reason::NotRunning)));
                };
                if task.origin != OrchestrationV2SubagentOrigin::ProviderNative
                    || task.driver.as_str() != "claudeAgent"
                {
                    return Ok(Err(NoTask::Refused(Reason::Unsupported)));
                }
                let provider_thread_id = match (task.provider_thread_id, task.run_id) {
                    (Some(id), _) => Some(id),
                    (None, Some(run_id)) => {
                        reads::run(conn, &run_id)?.and_then(|run| run.provider_thread_id)
                    }
                    (None, None) => None,
                };
                let session = reads::provider_threads(conn, &thread_id)?
                    .into_iter()
                    .find(|thread| {
                        Some(&thread.id) == provider_thread_id.as_ref()
                            && thread.app_thread_id.as_ref() == Some(&thread_id)
                            && thread.provider_instance_id == task.provider_instance_id
                            && thread.driver == task.driver
                    })
                    .and_then(|thread| thread.provider_session_id);
                let native = task
                    .native_task_ref
                    .and_then(|native| native.native_id)
                    .filter(|id| !id.is_empty());
                Ok(session
                    .zip(native)
                    .ok_or(NoTask::Refused(Reason::Unavailable)))
            })
            .await
            .unwrap_or_else(|error| Err(NoTask::Unknown(error)))
    }
}

enum NoTask {
    Unknown(Error),
    Refused(Reason),
}
