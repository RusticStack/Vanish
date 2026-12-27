use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;

use vanish_contracts::{
    CommandId, NodeId, OrchestrationV2SubagentOrigin as Origin,
    OrchestrationV2TurnItemStatus as ItemStatus, ProviderSessionId, ThreadId,
};

use super::{BackgroundWaitProblem, StopWorkflowProblem, ThreadError, Threads};
use crate::decide::thread_state::turn_modes;
use crate::decide::{View, policy};
use crate::model::{BoxFuture, ProviderSession};
use crate::sessions::Sessions;
use crate::store::reads;

/// A program that never answers must not hold the caller.
const PATIENCE: Duration = Duration::from_secs(15);

/// The programs that run now: the [`Sessions`], or a double of them in tests.
pub trait Programs: std::marker::Send + Sync {
    fn session<'a>(
        &'a self,
        session: &'a ProviderSessionId,
        thread: &'a ThreadId,
    ) -> BoxFuture<'a, Option<Arc<dyn ProviderSession>>>;
}

impl Programs for Sessions {
    fn session<'a>(
        &'a self,
        session: &'a ProviderSessionId,
        thread: &'a ThreadId,
    ) -> BoxFuture<'a, Option<Arc<dyn ProviderSession>>> {
        Box::pin(self.get(session, thread))
    }
}

/// Background tasks the caller will go on from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Awaited {
    pub matched: Vec<String>,
    pub unmatched: Vec<String>,
}

impl Threads {
    /// Marks tasks of the thread's program as awaited, so the chat stays at work until they end,
    /// or takes the mark away.
    pub async fn await_background_tasks(
        &self,
        thread_id: &ThreadId,
        task_ids: Vec<String>,
        awaited: bool,
        needs_user_action: bool,
    ) -> Result<Awaited, ThreadError> {
        let problem = |problem| ThreadError::BackgroundWait {
            thread_id: thread_id.clone(),
            problem,
        };
        let id = thread_id.clone();
        let live = self
            .env
            .store
            .read(move |conn| {
                let Some(thread) = reads::thread(conn, &id)?.filter(|t| t.deleted_at.is_none())
                else {
                    return Ok(None);
                };
                let active = thread.active_provider_thread_id;
                let threads = View::new(conn).provider_threads(&id)?;
                Ok(threads
                    .iter()
                    .find(|candidate| Some(&candidate.id) == active.as_ref())
                    .and_then(|found| {
                        Some((found.provider_session_id.clone()?, found.driver.clone()))
                    }))
            })
            .await?;
        let Some((session_id, driver)) = live else {
            return Err(problem(BackgroundWaitProblem::Unavailable));
        };
        let Some(session) = self.programs.session(&session_id, thread_id).await else {
            return Err(problem(BackgroundWaitProblem::Unavailable));
        };
        let holds_turn = driver.as_str() == "antigravity";
        if !holds_turn && driver.as_str() != "claudeAgent" {
            return Err(problem(BackgroundWaitProblem::Unsupported));
        }
        let needs_user_action = awaited && needs_user_action;
        if needs_user_action && holds_turn {
            return Err(problem(BackgroundWaitProblem::UserActionUnsupported));
        }
        let marked = session.await_background_tasks(task_ids.clone(), awaited, needs_user_action);
        let matched = match tokio::time::timeout(PATIENCE, marked).await {
            Ok(Ok(matched)) => matched,
            Ok(Err(error)) => {
                tracing::warn!(thread = %thread_id, %error, "Unable to mark background work");
                return Err(problem(BackgroundWaitProblem::Failed));
            }
            Err(_) => return Err(problem(BackgroundWaitProblem::Failed)),
        };
        if awaited && matched.is_empty() {
            return Err(problem(BackgroundWaitProblem::Unmatched));
        }
        let known: HashSet<&String> = matched.iter().collect();
        let unmatched = task_ids
            .into_iter()
            .filter(|id| !known.contains(id))
            .collect();
        Ok(Awaited { matched, unmatched })
    }

    /// Stops a workflow Claude Code runs in the thread.
    pub async fn stop_workflow(
        &self,
        thread_id: &ThreadId,
        subagent_id: &NodeId,
        command_id: CommandId,
    ) -> Result<(), ThreadError> {
        let problem = |problem| ThreadError::StopWorkflow {
            thread_id: thread_id.clone(),
            problem,
        };
        let (id, task_id, limit) = (thread_id.clone(), subagent_id.clone(), self.limit);
        let found = self
            .env
            .store
            .read(move |conn| {
                let view = View::new(conn);
                let Some(thread) = view.thread(&id)?.filter(|t| t.deleted_at.is_none()) else {
                    return Ok(Err(StopWorkflowProblem::Unavailable));
                };
                if let Some(limit) = &limit {
                    let modes = turn_modes(&view, &thread)?;
                    policy::refuse_above(
                        limit,
                        &command_id,
                        &id,
                        &modes.runtime_mode,
                        &modes.interaction_mode,
                    )?;
                }
                let Some(task) = view.subagent(&task_id)?.filter(|task| {
                    task.thread_id == id
                        && task.workflow.is_some()
                        && task.status == ItemStatus::Running
                }) else {
                    return Ok(Err(StopWorkflowProblem::NotRunning));
                };
                if task.origin != Origin::ProviderNative || task.driver.as_str() != "claudeAgent" {
                    return Ok(Err(StopWorkflowProblem::Unsupported));
                }
                let provider_thread_id = match (&task.provider_thread_id, &task.run_id) {
                    (Some(id), _) => Some(id.clone()),
                    (None, Some(run)) => view.run(&id, run)?.and_then(|run| run.provider_thread_id),
                    (None, None) => None,
                };
                let session = view
                    .provider_threads(&id)?
                    .iter()
                    .find(|thread| {
                        Some(&thread.id) == provider_thread_id.as_ref()
                            && thread.provider_instance_id == task.provider_instance_id
                    })
                    .and_then(|thread| thread.provider_session_id.clone());
                let native = task
                    .native_task_ref
                    .and_then(|native| native.native_id)
                    .filter(|native| !native.is_empty());
                Ok(session.zip(native).ok_or(StopWorkflowProblem::Unavailable))
            })
            .await?;
        let (session_id, native) = found.map_err(problem)?;
        let Some(session) = self.programs.session(&session_id, thread_id).await else {
            return Err(problem(StopWorkflowProblem::Unavailable));
        };
        match tokio::time::timeout(PATIENCE, session.stop_task(native)).await {
            Ok(Ok(())) => Ok(()),
            Ok(Err(error)) => {
                tracing::warn!(thread = %thread_id, %error, "Unable to stop a workflow");
                Err(problem(StopWorkflowProblem::Failed))
            }
            Err(_) => Err(problem(StopWorkflowProblem::Failed)),
        }
    }
}
