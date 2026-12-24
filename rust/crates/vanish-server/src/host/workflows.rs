//! What workflows and scheduled tasks ask of the rest of the server.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use vanish_contracts::{
    CommandId, MessageId, ProjectId, RunId, ScheduledTaskId, ScheduledTaskSendMode, SecretRequestError,
    ThreadId,
};
use vanish_core::model::SettingsSource as _;
use vanish_core::store::reads;
use vanish_core::threads::{Delivery, Send, SendMode, Threads};
use vanish_github::repo;
use vanish_workflows::host::{
    AgentEnd, AgentStart, AgentTurn, Host, HostError, HostFuture, HostResult, Launch, Message,
    Occurrence, Project, Repository, RunEvent, Settings, Thread, TurnChange,
};
use vanish_workspace::paths;

use super::records::Records;
use super::secret_requests::SecretRequests;
use super::source::GitHost;
use super::{agents, turns};

pub(crate) struct WorkflowHost {
    pub(crate) records: Records,
    pub(crate) source: Arc<GitHost>,
    pub(crate) secrets: Arc<SecretRequests>,
    pub(crate) threads: Threads,
}

fn failed(error: impl std::fmt::Display) -> HostError {
    HostError::Failed(error.to_string())
}

fn later<'a, T: std::marker::Send + 'a>() -> HostResult<'a, T> {
    let refused = failed("Starting and messaging chats is not available yet in this server.");
    Box::pin(std::future::ready(Err(refused)))
}

impl WorkflowHost {
    async fn start_step(&self, start: AgentStart) -> Result<AgentTurn, HostError> {
        match start.thread_id.clone() {
            Some(thread) => agents::go_on(&self.threads, thread, start).await,
            None => Err(failed(
                "Starting chats is not available yet in this server.",
            )),
        }
    }

    async fn find(&self, reference: &str) -> Result<Option<Project>, HostError> {
        let projects = self.records.projects().await.map_err(failed)?;
        let folder = paths::is_absolute(reference).then(|| paths::resolve("", reference));
        Ok(projects
            .into_iter()
            .find(|project| {
                project.project_id.as_str() == reference
                    || folder.as_ref().is_some_and(|folder| {
                        paths::relative_within(&project.workspace_root, folder)
                            .is_some_and(|below| below.is_empty())
                    })
            })
            .map(|project| Project {
                root: PathBuf::from(project.workspace_root),
                id: project.project_id,
            }))
    }
}

impl Host for WorkflowHost {
    fn settings(&self) -> Settings {
        let settings = self.records.settings.settings();
        Settings {
            workflows_enabled: settings.workflows_enabled,
            skipped_runs_kept: settings.workflow_skipped_runs_kept,
        }
    }

    fn project<'a>(&'a self, reference: &'a str) -> HostResult<'a, Option<Project>> {
        Box::pin(self.find(reference))
    }

    fn repository<'a>(&'a self, project: &'a str) -> HostResult<'a, Option<Repository>> {
        Box::pin(async move {
            let Some(project) = self.find(project).await? else {
                return Ok(None);
            };
            let found = self.source.repository(&project.root).await;
            Ok(found.map(|locator: repo::Locator| Repository {
                name: locator.name_with_owner(),
                host: locator.host,
            }))
        })
    }

    fn thread<'a>(&'a self, id: &'a ThreadId) -> HostResult<'a, Option<Thread>> {
        Box::pin(async move {
            let id = id.clone();
            let read = move |conn: &_| reads::thread(conn, &id);
            let found = self.records.store.read(read).await.map_err(failed)?;
            Ok(found.map(|thread| Thread {
                project_id: thread.project_id,
                deleted: thread.deleted_at.is_some(),
                archived: thread.archived_at.is_some(),
                worktree_path: thread.worktree_path.map(PathBuf::from),
            }))
        })
    }

    fn launch_thread(&self, _launch: Launch) -> HostResult<'_, ThreadId> {
        later()
    }

    fn send_message(&self, message: Message) -> HostResult<'_, bool> {
        Box::pin(async move {
            let sent = self
                .threads
                .send(Send {
                    thread_id: message.thread_id,
                    command_id: CommandId::new(message.command_id).map_err(failed)?,
                    message_id: MessageId::new(message.message_id).map_err(failed)?,
                    text: message.prompt,
                    attachments: Vec::new(),
                    mode: match message.mode {
                        ScheduledTaskSendMode::Auto => SendMode::Auto,
                        ScheduledTaskSendMode::Queue => SendMode::Queue,
                    },
                    model_selection: None,
                    fresh_context: message.fresh_context,
                    output_schema: None,
                    scheduled_task_id: Some(
                        ScheduledTaskId::new(message.task_id).map_err(failed)?,
                    ),
                    sender_thread_id: None,
                    created_by: message.created_by,
                    creation_source: message.creation_source,
                })
                .await
                .map_err(failed)?;
            Ok(sent.delivery == Delivery::Queued)
        })
    }

    fn command_thread<'a>(&'a self, command_id: &'a str) -> HostResult<'a, Option<ThreadId>> {
        Box::pin(async move {
            let Ok(command) = CommandId::new(command_id) else {
                return Ok(None);
            };
            let read = move |conn: &_| reads::receipt(conn, &command);
            let receipt = self.records.store.read(read).await.map_err(failed)?;
            Ok(receipt.and_then(|receipt| receipt.thread_id))
        })
    }

    fn unread_steer<'a>(
        &'a self,
        thread: &'a ThreadId,
        message_id: &'a str,
    ) -> HostResult<'a, bool> {
        Box::pin(async move {
            let Ok(message) = MessageId::new(message_id) else {
                return Ok(false);
            };
            turns::is_unread(&self.threads, thread, &message)
                .await
                .map_err(failed)
        })
    }

    fn unfinished_occurrence<'a>(
        &'a self,
        task_id: &'a str,
        thread: &'a ThreadId,
        fresh_session: bool,
    ) -> HostResult<'a, Option<Occurrence>> {
        Box::pin(async move {
            let (task, thread) = (ScheduledTaskId::new(task_id).map_err(failed)?, thread.clone());
            self.records
                .store
                .read(move |conn| turns::unfinished_occurrence(conn, &task, &thread, fresh_session))
                .await
                .map_err(failed)
        })
    }

    fn steer_queued<'a>(
        &'a self,
        thread: &'a ThreadId,
        command_id: &'a str,
        run_id: &'a str,
    ) -> HostResult<'a, bool> {
        Box::pin(async move {
            let command = CommandId::new(command_id).map_err(failed)?;
            let run = RunId::new(run_id).map_err(failed)?;
            let steered = self.threads.steer_queued(thread, command, &run).await;
            steered.map_err(failed)
        })
    }

    fn turn_change<'a>(
        &'a self,
        thread: &'a ThreadId,
        message_id: &'a str,
        queued: bool,
    ) -> HostFuture<'a, TurnChange> {
        Box::pin(async move {
            let Ok(message) = MessageId::new(message_id) else {
                return TurnChange::Gone;
            };
            turns::change(&self.threads, thread, &message, queued)
                .await
                .unwrap_or_else(|error| {
                    tracing::warn!(%error, "could not follow the turn of a scheduled task");
                    TurnChange::Gone
                })
        })
    }

    fn consume_secret<'a>(
        &'a self,
        secret_ref: &'a str,
        project: &'a ProjectId,
    ) -> HostResult<'a, String> {
        Box::pin(async move {
            let used = self.secrets.consume(secret_ref, project).await;
            used.map_err(|error: SecretRequestError| failed(error))
        })
    }

    fn start_agent(&self, start: AgentStart) -> HostResult<'_, AgentTurn> {
        Box::pin(self.start_step(start))
    }

    fn agent_end<'a>(
        &'a self,
        turn: &'a AgentTurn,
        quiet: Option<Duration>,
    ) -> HostFuture<'a, AgentEnd> {
        Box::pin(async move {
            let ended = agents::end(&self.threads, turn, quiet).await;
            ended.unwrap_or_else(|error| AgentEnd::Failed(error.to_string()))
        })
    }

    fn interrupt_agent<'a>(&'a self, turn: &'a AgentTurn) -> HostResult<'a, ()> {
        Box::pin(async move { agents::interrupt(&self.threads, turn).await.map_err(failed) })
    }

    fn notify(&self, event: RunEvent) {
        tracing::debug!(?event, "a workflow has news");
    }
}
