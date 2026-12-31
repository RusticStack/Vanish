//! What workflows and scheduled tasks ask of the rest of the server.

use std::path::PathBuf;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use tokio::sync::mpsc::UnboundedReceiver;
use vanish_contracts::{
    CommandId, DateTimeUtc, EnvironmentId, MessageId, ModelSelection, OrchestrationV2Actor,
    OrchestrationV2CreationSource, OrchestrationV2ThreadLaunchInput,
    OrchestrationV2ThreadLaunchWorkspaceStrategyRoot, OrchestrationV2WorkflowOrigin, ProjectId,
    ProviderInteractionMode, RunId, RuntimeMode, ScheduledTaskId, ScheduledTaskSendMode,
    ScheduledTaskThreadMode, SecretRequestError, ThreadId,
};
use vanish_core::dispatch::launch::{InitialMessage, LaunchInput, Launches, WorkspaceStrategy};
use vanish_core::model::{CommandReceipt, ReceiptStatus, SettingsSource as _};
use vanish_core::pulls::{PullRequests, Reading};
use vanish_core::react::NextRun;
use vanish_core::store::reads;
use vanish_core::threads::{Delivery, Send, SendMode, Threads};
use vanish_github::pull::PullRef;
use vanish_github::repo;
use vanish_peers::Directory;
use vanish_workflows::host::{
    AgentEnd, AgentLaunch, AgentStart, AgentTurn, Host, HostError, HostFuture, HostResult, Launch,
    Message, Occurrence, Project, Repository, RunEvent, Settings, Thread, TurnChange,
};
use vanish_workflows::tasks::ScheduledTasks;
use vanish_workspace::paths;

use super::agents::{self, Chats};
use super::records::{Records, project_settings};
use super::secret_requests::SecretRequests;
use super::source::GitHost;
use super::steps_elsewhere::There;
use super::turns;

pub(crate) struct WorkflowHost {
    pub(crate) records: Records,
    pub(crate) source: Arc<GitHost>,
    pub(crate) pulls: PullRequests,
    pub(crate) secrets: Arc<SecretRequests>,
    pub(crate) threads: Threads,
    pub(crate) environment_id: EnvironmentId,
    /// Set as soon as it exists, before anything is due.
    pub(crate) launches: OnceLock<Launches>,
    /// The other computers, set as early.
    pub(crate) directory: OnceLock<Directory>,
}

/// When a task writes into the same conversation of its thread again.
pub(crate) fn next_run(scheduled: ScheduledTasks) -> NextRun {
    Arc::new(move |task_id, thread_id| {
        let scheduled = scheduled.clone();
        Box::pin(async move {
            let tasks = scheduled.list().await.ok()?.tasks;
            let task = tasks.into_iter().find(|task| task.id == task_id)?;
            let goes_on = matches!(
                task.thread_mode,
                None | Some(ScheduledTaskThreadMode::Continue)
            );
            if !task.enabled || !goes_on || task.thread_id.as_ref() != Some(&thread_id) {
                return None;
            }
            DateTimeUtc::parse(task.next_run_at.as_deref()?)
        })
    })
}

fn starting() -> HostError {
    HostError::Starting
}

fn failed(error: impl std::fmt::Display) -> HostError {
    HostError::Failed(error.to_string())
}

fn accepted_thread(receipt: CommandReceipt) -> Result<ThreadId, HostError> {
    match receipt.status {
        ReceiptStatus::Accepted => receipt
            .thread_id
            .ok_or_else(|| failed("The command receipt has no thread.")),
        ReceiptStatus::Rejected => Err(HostError::Rejected(
            receipt
                .error
                .unwrap_or_else(|| "The command was rejected.".to_owned()),
        )),
    }
}

/// A plain folder without a repository cannot hold a worktree. Looked at when the task is due,
/// since the folder can have changed. One that holds repositories gets a task folder.
async fn workspace(launches: &Launches, launch: &Launch) -> WorkspaceStrategy {
    let wanted = launch.workspace_strategy.clone();
    let WorkspaceStrategy::Worktree(new) = &wanted else {
        return wanted;
    };
    let chosen = new.repositories.as_ref();
    if chosen.is_some_and(|chosen| !chosen.is_empty())
        || !launches.is_non_git_project(&launch.project_id).await
    {
        return wanted;
    }
    let asked = serde_json::to_value(&wanted)
        .and_then(serde_json::from_value)
        .and_then(|strategy| {
            Ok(OrchestrationV2ThreadLaunchInput {
                command_id: serde_json::from_value(launch.command_id.as_str().into())?,
                creation_source: None,
                thread_id: None,
                reuse_existing_thread: None,
                project_id: launch.project_id.clone(),
                title: launch.title.clone(),
                generate_title: None,
                model_selection: launch.model_selection.clone(),
                runtime_mode: launch.runtime_mode,
                interaction_mode: launch.interaction_mode,
                workspace_strategy: strategy,
                group: None,
                initial_message: None,
            })
        });
    let Ok(asked) = asked else { return wanted };
    match launches.resolve_client_workspace_strategy(&asked).await {
        Ok(WorkspaceStrategy::Root(root)) => WorkspaceStrategy::Root(root),
        _ => wanted,
    }
}

fn root() -> WorkspaceStrategy {
    WorkspaceStrategy::Root(OrchestrationV2ThreadLaunchWorkspaceStrategyRoot {
        r#type: Default::default(),
        branch: None,
    })
}

fn first_message(text: String) -> InitialMessage {
    InitialMessage {
        message_id: None,
        scheduled_task_id: None,
        sender_thread_id: None,
        linked_sender: None,
        text,
        attachments: Vec::new(),
        context: None,
        output_schema: None,
    }
}

/// A chat the server starts by itself, under the title it was given.
fn new_chat(
    command_id: CommandId,
    project_id: ProjectId,
    title: String,
    model_selection: ModelSelection,
    workspace_strategy: WorkspaceStrategy,
    message: InitialMessage,
) -> LaunchInput {
    LaunchInput {
        command_id,
        thread_id: None,
        reuse_existing_thread: false,
        project_check_started_at: None,
        project_id,
        title,
        review_pull_request: None,
        generate_title: false,
        title_renamed: true,
        model_selection,
        runtime_mode: RuntimeMode::ApprovalRequired,
        interaction_mode: ProviderInteractionMode::Default,
        group: None,
        workspace_strategy,
        initial_message: Some(message),
        created_by: OrchestrationV2Actor::System,
        creation_source: OrchestrationV2CreationSource::Server,
        delegated_from: None,
        launched_from: None,
        workflow_run: None,
    }
}

impl WorkflowHost {
    /// Starts a step in a chat of this computer. Its run is on `run_on`.
    pub(super) async fn start_step(
        &self,
        start: AgentStart,
        run_on: EnvironmentId,
    ) -> Result<AgentTurn, HostError> {
        match start.thread_id.clone() {
            Some(thread) => agents::go_on(&self.threads, thread, start).await,
            None => self.begin(start, run_on).await,
        }
    }

    /// The computer a step or a turn names.
    fn chats(&self, environment: Option<&str>) -> Result<Chats<'_>, HostError> {
        let here = self.environment_id.as_str();
        let named = environment.map(str::trim);
        let Some(id) = named.filter(|id| !id.is_empty() && *id != here) else {
            return Ok(Chats::Here(&self.threads));
        };
        let directory = self.directory.get().ok_or_else(starting)?;
        There::new(directory, id).map(Chats::There)
    }

    fn launches(&self) -> Result<&Launches, HostError> {
        self.launches.get().ok_or_else(starting)
    }

    /// An agent step in a chat of its own.
    async fn begin(
        &self,
        start: AgentStart,
        run_on: EnvironmentId,
    ) -> Result<AgentTurn, HostError> {
        let Some(reference) = &start.project else {
            return Err(failed(
                "An agent step needs a `project` to start in, or a `thread` to continue.",
            ));
        };
        let project = match self.find(reference).await? {
            Some(project) => project.id,
            None if paths::is_absolute(reference) => {
                return Err(failed(format!("No project is registered at {reference}.")));
            }
            None => return Err(failed(format!("Project {reference} was not found."))),
        };
        let settings = self.records.settings.settings();
        let own = project_settings(&settings, &project);
        let of_project = own.and_then(|own| own.default_model_selection.clone());
        let model = match &start.model {
            Some(model) => Some(serde_json::from_value(model.clone()).map_err(failed)?),
            None => of_project.unwrap_or_else(|| settings.default_model_selection.clone()),
        };
        let Some(model_selection) = model else {
            return Err(failed(format!(
                "Project {reference} has no default model. Give the agent step a `model`."
            )));
        };
        let runtime_mode = match &start.runtime_mode {
            Some(mode) => serde_json::from_value(mode.as_str().into()).map_err(failed)?,
            None => own
                .and_then(|own| own.default_runtime_mode)
                .unwrap_or(settings.default_runtime_mode),
        };
        let interaction_mode = start.interaction_mode.as_deref().unwrap_or("default");
        let workspace_strategy = match start.workspace {
            Some(workspace) => serde_json::from_value(workspace).map_err(failed)?,
            None => root(),
        };
        let id = agents::id_of(&start.key);
        let output_schema = start.returns.map(serde_json::from_value).transpose();
        let launched = self
            .launches()?
            .launch(LaunchInput {
                thread_id: Some(ThreadId::new(id.as_str()).map_err(failed)?),
                runtime_mode,
                interaction_mode: serde_json::from_value(interaction_mode.into())
                    .map_err(failed)?,
                workflow_run: start.origin.map(|origin| OrchestrationV2WorkflowOrigin {
                    environment_id: run_on,
                    run_id: origin.run_id,
                    workflow: origin.workflow,
                    step: origin.step,
                }),
                ..new_chat(
                    CommandId::new(id.as_str()).map_err(failed)?,
                    project,
                    start.title,
                    model_selection,
                    workspace_strategy,
                    InitialMessage {
                        message_id: Some(MessageId::new(id).map_err(failed)?),
                        output_schema: output_schema.map_err(failed)?,
                        ..first_message(start.brief)
                    },
                )
            })
            .await
            .map_err(|error| failed(format!("Could not start the thread: {error}")))?;
        let Some(run) = launched.run_id else {
            return Err(failed(format!(
                "Thread {} started without a turn for its first message.",
                launched.thread_id
            )));
        };
        Ok(AgentTurn {
            thread_id: launched.thread_id.to_string(),
            turn_id: run.to_string(),
            environment_id: None,
        })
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

    fn follow_pull_request(&self, pull: PullRef) -> UnboundedReceiver<Reading> {
        self.pulls.follow(pull)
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

    fn launch_thread(&self, launch: Launch) -> HostResult<'_, ThreadId> {
        Box::pin(async move {
            let launches = self.launches()?;
            let workspace = workspace(launches, &launch).await;
            let launched = launches
                .launch(LaunchInput {
                    runtime_mode: launch.runtime_mode,
                    interaction_mode: launch.interaction_mode,
                    created_by: launch.created_by,
                    creation_source: launch.creation_source,
                    ..new_chat(
                        CommandId::new(launch.command_id).map_err(failed)?,
                        launch.project_id,
                        launch.title,
                        launch.model_selection,
                        workspace,
                        InitialMessage {
                            message_id: Some(MessageId::new(launch.message_id).map_err(failed)?),
                            scheduled_task_id: Some(
                                ScheduledTaskId::new(launch.task_id).map_err(failed)?,
                            ),
                            ..first_message(launch.prompt)
                        },
                    )
                })
                .await
                .map_err(failed)?;
            Ok(launched.thread_id)
        })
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
                    scheduled_task_id: Some(ScheduledTaskId::new(message.task_id).map_err(failed)?),
                    sender_thread_id: None,
                    linked_sender: None,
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
            let command = CommandId::new(command_id).map_err(failed)?;
            let read = move |conn: &_| reads::receipt(conn, &command);
            let receipt = self.records.store.read(read).await.map_err(failed)?;
            receipt.map(accepted_thread).transpose()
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
            let (task, thread) = (
                ScheduledTaskId::new(task_id).map_err(failed)?,
                thread.clone(),
            );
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
        Box::pin(async move {
            let here = self.environment_id.clone();
            match self.chats(start.environment.as_deref())? {
                Chats::Here(_) => self.start_step(start, here).await,
                Chats::There(there) => there.start(start, here).await,
            }
        })
    }

    fn agent_end<'a>(
        &'a self,
        turn: &'a AgentTurn,
        quiet: Option<Duration>,
    ) -> HostFuture<'a, AgentEnd> {
        Box::pin(async move {
            let ended = async {
                let chats = self.chats(turn.environment_id.as_deref())?;
                agents::end(&chats, turn, quiet).await
            };
            ended
                .await
                .unwrap_or_else(|error| AgentEnd::Failed(error.to_string()))
        })
    }

    fn interrupt_agent<'a>(&'a self, turn: &'a AgentTurn) -> HostResult<'a, ()> {
        Box::pin(async move {
            match self.chats(turn.environment_id.as_deref())? {
                Chats::Here(threads) => agents::interrupt(threads, turn).await,
                Chats::There(there) => there.stop(turn).await,
            }
        })
    }

    fn cancel_launch<'a>(&'a self, launch: &'a AgentLaunch) -> HostResult<'a, ()> {
        Box::pin(async move {
            match self.chats(launch.environment.as_deref())? {
                Chats::Here(threads) => agents::cancel_launch(threads, launch).await,
                Chats::There(there) => there.cancel_launch(launch).await,
            }
        })
    }

    fn notify(&self, event: RunEvent) {
        tracing::debug!(?event, "a workflow has news");
    }
}

#[test]
#[allow(clippy::expect_used)]
fn a_rejected_receipt_names_the_thread_that_refused_the_send() {
    let receipt = CommandReceipt {
        command_id: CommandId::new("send").expect("command"),
        thread_id: Some(ThreadId::new("old-chat").expect("thread")),
        project_id: None,
        command_type: "message.dispatch".to_owned(),
        accepted_at: DateTimeUtc::default(),
        result_sequence: 0,
        status: ReceiptStatus::Rejected,
        error: Some("This thread is moving to B.".to_owned()),
    };
    assert!(matches!(
        accepted_thread(receipt.clone()),
        Err(HostError::Rejected(reason)) if reason == "This thread is moving to B."
    ));
    let mut accepted = receipt;
    accepted.status = ReceiptStatus::Accepted;
    accepted.error = None;
    assert_eq!(accepted_thread(accepted.clone()).ok(), accepted.thread_id);
    accepted.thread_id = None;
    assert!(matches!(
        accepted_thread(accepted),
        Err(HostError::Failed(_))
    ));
}
