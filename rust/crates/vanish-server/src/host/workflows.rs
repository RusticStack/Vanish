//! What workflows and scheduled tasks ask of the rest of the server.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use vanish_contracts::{CommandId, MessageId, ProjectId, SecretRequestError, ThreadId};
use vanish_core::model::SettingsSource as _;
use vanish_core::store::reads;
use vanish_github::repo;
use vanish_workflows::host::{
    AgentEnd, AgentStart, AgentTurn, Host, HostError, HostFuture, HostResult, Launch, Message,
    Occurrence, Project, Repository, RunEvent, Settings, Thread, TurnChange,
};
use vanish_workspace::paths;

use super::records::Records;
use super::secret_requests::SecretRequests;
use super::source::GitHost;

pub(crate) struct WorkflowHost {
    pub(crate) records: Records,
    pub(crate) source: Arc<GitHost>,
    pub(crate) secrets: Arc<SecretRequests>,
}

fn failed(error: impl std::fmt::Display) -> HostError {
    HostError::Failed(error.to_string())
}

fn later<'a, T: Send + 'a>() -> HostResult<'a, T> {
    let refused = failed("Starting and messaging chats is not available yet in this server.");
    Box::pin(std::future::ready(Err(refused)))
}

impl WorkflowHost {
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

    fn send_message(&self, _message: Message) -> HostResult<'_, bool> {
        later()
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
            let thread = thread.clone();
            let read = move |conn: &_| reads::unsettled_steer_ids(conn, &thread, Some(&message));
            let waiting = self.records.store.read(read).await.map_err(failed)?;
            Ok(!waiting.is_empty())
        })
    }

    fn unfinished_occurrence<'a>(
        &'a self,
        _task_id: &'a str,
        _thread: &'a ThreadId,
        _fresh_session: bool,
    ) -> HostResult<'a, Option<Occurrence>> {
        later()
    }

    fn steer_queued<'a>(
        &'a self,
        _thread: &'a ThreadId,
        _command_id: &'a str,
        _run_id: &'a str,
    ) -> HostResult<'a, bool> {
        later()
    }

    fn turn_change<'a>(
        &'a self,
        _thread: &'a ThreadId,
        _message_id: &'a str,
        _queued: bool,
    ) -> HostFuture<'a, TurnChange> {
        Box::pin(std::future::ready(TurnChange::Gone))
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

    fn start_agent(&self, _start: AgentStart) -> HostResult<'_, AgentTurn> {
        later()
    }

    fn agent_end<'a>(
        &'a self,
        _turn: &'a AgentTurn,
        _quiet: Option<Duration>,
    ) -> HostFuture<'a, AgentEnd> {
        let refused = "Chats of workflows are not available yet in this server.".to_owned();
        Box::pin(std::future::ready(AgentEnd::Stopped(refused)))
    }

    fn interrupt_agent<'a>(&'a self, _turn: &'a AgentTurn) -> HostResult<'a, ()> {
        later()
    }

    fn notify(&self, event: RunEvent) {
        tracing::debug!(?event, "a workflow has news");
    }
}
