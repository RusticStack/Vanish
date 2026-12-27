//! What one decision asks of folders and agents. Asked under the command's locks, before its
//! transaction, and only by the commands that need it.

use std::sync::Arc;
use std::time::Duration;

use vanish_contracts::{
    OrchestrationV2Actor, OrchestrationV2Checkpoint,
    OrchestrationV2CheckpointStatus as CheckpointStatus, OrchestrationV2Command as Client,
    OrchestrationV2CommandCheckpointRollback as Rollback,
    OrchestrationV2CommandQueuedMessagePromoteToSteer as Promote,
};

use super::Dispatcher;
use super::launch::blocking;
use crate::decide::View;
use crate::model::{Command, Error, ServerCommand};

/// How long an agent may take to say how it would take a message.
const ANSWER: Duration = Duration::from_secs(5);

#[derive(Debug, Default)]
pub(super) struct Outside {
    /// [`crate::model::DecideContext::needs_own_turn`].
    pub needs_own_turn: bool,
    /// [`crate::model::DecideContext::restores_task_repositories`].
    pub restores_task_repositories: bool,
    /// [`crate::model::Facts::missing_directories`], for the one folder a command names.
    pub missing_directory: Option<String>,
}

impl Dispatcher {
    pub(super) async fn outside(&self, command: &Command) -> Result<Outside, Error> {
        let mut outside = Outside::default();
        match command {
            Command::Client(command) => match command.as_ref() {
                Client::QueuedMessagePromoteToSteer(promote) => {
                    outside.needs_own_turn = self.needs_own_turn(promote).await?;
                }
                Client::CheckpointRollback(rollback) => {
                    outside.restores_task_repositories =
                        self.has_linked_project_folder(rollback).await?;
                }
                _ => {}
            },
            Command::Server(command) => {
                if let ServerCommand::ThreadWorkspaceMove {
                    project_id,
                    worktree_path,
                    ..
                } = command.as_ref()
                {
                    let (project_id, worktree) = (project_id.clone(), worktree_path.clone());
                    let cwd = match worktree {
                        Some(worktree) => Some(worktree),
                        None => self
                            .env
                            .store
                            .read(move |conn| View::new(conn).project(&project_id))
                            .await?
                            .map(|project| project.workspace_root),
                    };
                    if let Some(cwd) = cwd {
                        outside.missing_directory =
                            blocking(move || (!std::path::Path::new(&cwd).is_dir()).then_some(cwd))
                                .await;
                    }
                }
            }
        }
        Ok(outside)
    }

    /// Asks the session of the target turn. One that does not answer declines the steer itself.
    async fn needs_own_turn(&self, promote: &Promote) -> Result<bool, Error> {
        let (thread_id, queued, target) = (
            promote.thread_id.clone(),
            promote.queued_run_id.clone(),
            promote.target_run_id.clone(),
        );
        let asked = self
            .env
            .store
            .read(move |conn| {
                let view = View::new(conn);
                let (Some(queued), Some(target)) = (
                    view.run(&thread_id, &queued)?,
                    view.run(&thread_id, &target)?,
                ) else {
                    return Ok(None);
                };
                let session = view
                    .provider_threads(&thread_id)?
                    .iter()
                    .find(|thread| Some(&thread.id) == target.provider_thread_id.as_ref())
                    .and_then(|thread| thread.provider_session_id.clone());
                // Only what a person wrote runs a skill.
                let message = view
                    .message(&queued.user_message_id)?
                    .filter(|message| message.created_by == OrchestrationV2Actor::User);
                Ok(session.zip(message.map(|message| message.text)))
            })
            .await?;
        let Some((session_id, text)) = asked else {
            return Ok(false);
        };
        let Some(session) = self.sessions.get(&session_id, &promote.thread_id).await else {
            return Ok(false);
        };
        Ok(tokio::time::timeout(ANSWER, session.needs_own_turn(text))
            .await
            .unwrap_or(false))
    }

    /// Whether the thread works in a task folder whose project folder is no worktree. Only a
    /// rewind to a checkpoint without a snapshot asks.
    async fn has_linked_project_folder(&self, rollback: &Rollback) -> Result<bool, Error> {
        if rollback.restore_files == Some(false) {
            return Ok(false);
        }
        let Some(folders) = self.state.task_folders.get().map(Arc::clone) else {
            return Ok(false);
        };
        let (thread_id, checkpoint) = (rollback.thread_id.clone(), rollback.checkpoint_id.clone());
        let worktree = self
            .env
            .store
            .read(move |conn| {
                let view = View::new(conn);
                let target: Option<OrchestrationV2Checkpoint> =
                    view.record("checkpoint", checkpoint.as_str())?;
                if target.is_none_or(|target| target.status != CheckpointStatus::Missing) {
                    return Ok(None);
                }
                Ok(view
                    .thread(&thread_id)?
                    .and_then(|thread| thread.worktree_path.clone()))
            })
            .await?;
        let Some(worktree) = worktree else {
            return Ok(false);
        };
        let found = blocking(move || folders.find(&worktree))
            .await
            .map_err(|error| Error::Dispatch {
                command_id: rollback.command_id.clone(),
                command_type: "checkpoint.rollback".to_owned(),
                cause: Some(error.to_string()),
            })?;
        Ok(found.is_some_and(|folder| !folder.project_is_worktree))
    }
}
