//! Work that runs later or in several steps: scheduled tasks and workflow runs.

use serde::Deserialize;
use serde_json::{Value, json};
use vanish_contracts::{
    CommandId, OrchestrationV2Actor as Actor, OrchestrationV2CreationSource as Source,
    OrchestratorMcpDeleteScheduledTaskInput, OrchestratorMcpFailureCode as Code,
    OrchestratorMcpListScheduledTasksInput, OrchestratorMcpSaveScheduledTaskInput,
    OrchestratorMcpScheduleTaskResultWebhookSignature as Signature, OrchestratorMcpScheduledTask,
    ProjectId, ScheduledTask, ScheduledTaskDeleteInput, ScheduledTaskId,
    ScheduledTaskRunStatus as RunStatus, ScheduledTaskSendMode as SendMode,
    ScheduledTaskThreadMode as ThreadMode, ScheduledTaskUpsertInput, ScheduledTaskUpsertSchedule,
    ThreadId, WorkflowRunStatus,
};
use vanish_workflows::tasks::TaskError;
use vanish_workflows::workflow::{self, Address, Filter, Signal, SignalResult, Start};

use super::{Answer, answer};
use crate::caller::{Acting, Call};
use crate::error::{Failure, ToolError};
use crate::ids::uuid;
use crate::modes::{resolve_interaction_mode, resolve_runtime_mode};
use crate::text::{first_line, prefix};

const TITLE: usize = 80;
/// Runs in a list nobody asked a page of.
const RUNS: usize = 500;
/// What an agent reads before it writes a workflow file: the skill that ships with Vanish.
const WORKFLOW_FORMAT: &str = include_str!("../../../../../skills/vanish-workflows/SKILL.md");

fn failed(what: &str, error: &TaskError) -> Failure {
    Failure::new(
        Code::OrchestrationError,
        format!("{what}: {}", error.message),
    )
}

fn thread_mode(task: &ScheduledTask) -> ThreadMode {
    task.thread_mode.unwrap_or(if task.thread_id.is_none() {
        ThreadMode::NewThread
    } else {
        ThreadMode::Continue
    })
}

/// A run that was started counts as running until its turn ends.
fn last_run(task: &ScheduledTask) -> RunStatus {
    let open = task.last_run_queued == Some(true) || task.last_run_in_progress == Some(true);
    if task.last_run_status == RunStatus::Succeeded && open {
        RunStatus::Running
    } else {
        task.last_run_status
    }
}

fn summary(task: ScheduledTask) -> OrchestratorMcpScheduledTask {
    let mode = thread_mode(&task);
    OrchestratorMcpScheduledTask {
        last_run_status: last_run(&task),
        scheduled_task_id: task.id,
        title: task.title,
        prompt: Some(task.prompt),
        enabled: task.enabled,
        project_id: task.project_id,
        bound_thread_id: task.thread_id,
        fresh_session: mode == ThreadMode::FreshSession,
        // Only a conversation that goes on has a turn to join.
        send_mode: if mode == ThreadMode::Continue {
            task.send_mode
        } else {
            SendMode::Queue
        },
        schedule: task.schedule,
        next_run_at: task.next_run_at,
        last_run_queued: task.last_run_queued.filter(|queued| *queued),
        webhook_signature: task.webhook.map(|webhook| {
            if webhook.has_secret {
                Signature::Set
            } else {
                Signature::None
            }
        }),
        blocked_by_policy: task.blocked_by_policy,
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct RunTaskInput {
    task_id: ScheduledTaskId,
}

#[derive(Deserialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum WorkflowAction {
    List,
    Read,
    Questions,
    Hooks,
    Start,
    Signal,
    Resume,
    Cancel,
    Withdraw,
    Format,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct WorkflowInput {
    action: WorkflowAction,
    workflow: Option<String>,
    input: Option<Value>,
    idempotency_key: Option<String>,
    run_id: Option<String>,
    status: Option<WorkflowRunStatus>,
    tag: Option<String>,
    subject: Option<String>,
    kind: Option<String>,
    wait: Option<String>,
    channel: Option<String>,
    #[serde(default, deserialize_with = "super::given")]
    value: Option<Value>,
    signal_id: Option<String>,
    reason: Option<String>,
    before: Option<String>,
    limit: Option<usize>,
}

impl From<workflow::Error> for ToolError {
    fn from(error: workflow::Error) -> Self {
        Failure::invalid(error.to_string()).into()
    }
}

impl Call<'_> {
    async fn tasks(&self, what: &str) -> Result<Vec<ScheduledTask>, Failure> {
        let listed = self.mcp.tasks.list().await;
        Ok(listed.map_err(|error| failed(what, &error))?.tasks)
    }

    /// The branch new worktrees of a task start from: the remote's default one while it exists.
    async fn task_base(&self, folder: &str) -> String {
        let usual = ["main", "master"];
        if let Some((remote, default)) = self.remote_default(folder).await {
            for branch in default.as_deref().into_iter().chain(usual) {
                let name = format!("refs/remotes/{remote}/{branch}");
                if self.commit(folder, &name).await.is_some() {
                    return format!("{remote}/{branch}");
                }
            }
        }
        for branch in usual {
            let name = format!("refs/heads/{branch}");
            if self.commit(folder, &name).await.is_some() {
                return branch.to_owned();
            }
        }
        "main".to_owned()
    }

    async fn task_workspace(&self, bound: bool, project: &ProjectId) -> Result<Value, Failure> {
        if bound {
            return Ok(json!({ "type": "root" }));
        }
        let folder = self.require_project(project).await?.workspace_root;
        Ok(json!({
            "type": "worktree",
            "baseRef": self.task_base(&folder).await,
            "startFromOrigin": true,
        }))
    }

    /// Refused for a task whose runs have more rights than the caller: a new prompt would run
    /// with them.
    async fn within_task(&self, caller: &Acting, task: &ScheduledTask) -> Result<(), Failure> {
        let mut modes = vec![(task.runtime_mode, task.interaction_mode)];
        if let Some(bound) = &task.thread_id
            && let Some(bound) = self.shell(bound).await?
        {
            modes.push((bound.runtime_mode, bound.interaction_mode));
        }
        for (runtime, interaction) in modes {
            resolve_runtime_mode(caller.runtime_mode, Some(runtime), None)?;
            resolve_interaction_mode(caller.interaction_mode, Some(interaction))?;
        }
        Ok(())
    }

    async fn changed_task(
        &self,
        caller: &Acting,
        id: &ScheduledTaskId,
    ) -> Result<ScheduledTask, Failure> {
        let tasks = self.tasks("Could not load scheduled task").await?;
        let task = tasks.into_iter().find(|task| task.id == *id);
        let task = task.ok_or_else(|| {
            Failure::new(
                Code::TaskNotFound,
                format!("Scheduled task {id} was not found."),
            )
        })?;
        self.within_task(caller, &task).await?;
        Ok(task)
    }

    pub(super) async fn save_task(
        &self,
        input: OrchestratorMcpSaveScheduledTaskInput,
    ) -> Result<OrchestratorMcpScheduledTask, Failure> {
        let caller = self.acts().await?;
        let (input, what) = match input.scheduled_task_id.clone() {
            Some(id) => (
                self.updated_task(&caller, &id, input).await?,
                "Could not update scheduled task",
            ),
            None => (
                self.new_task(&caller, input).await?,
                "Could not schedule task",
            ),
        };
        let saved = self.mcp.tasks.upsert(input).await;
        Ok(summary(saved.map_err(|error| failed(what, &error))?.task))
    }

    async fn new_task(
        &self,
        caller: &Acting,
        input: OrchestratorMcpSaveScheduledTaskInput,
    ) -> Result<ScheduledTaskUpsertInput, Failure> {
        let (Some(prompt), Some(schedule)) = (input.prompt, input.schedule) else {
            return Err(Failure::invalid(
                "A new scheduled task needs `prompt` and `schedule`.",
            ));
        };
        let project_id = self.project(caller, input.project_id.as_ref())?;
        let project = self.require_project(&project_id).await?;
        let own = caller.project_id() == Some(&project_id);
        let bound = input.bind_to_current_thread.unwrap_or(own);
        if bound && !own {
            return Err(cannot_bind(caller));
        }
        let model_selection = match caller.chat() {
            Some(chat) => chat.model_selection.clone(),
            None => self.default_model(&project).ok_or_else(|| {
                Failure::invalid(format!(
                    "Project {project_id} has no default model, so this caller cannot pick one for it."
                ))
            })?,
        };
        let command_id: Option<CommandId> = match &input.client_request_id {
            Some(key) => Some(self.keys(Some(key)).command("schedule-task")?),
            None => None,
        };
        // A repeated call edits the task it made, which the user may have raised since.
        if let Some(command_id) = &command_id {
            let made = format!("scheduled-task:{command_id}");
            let tasks = self.tasks("Could not load scheduled task").await?;
            if let Some(task) = tasks.iter().find(|task| task.id.as_str() == made) {
                self.within_task(caller, task).await?;
            }
        }
        let from_prompt = prefix(first_line(Some(&prompt)).unwrap_or_default(), TITLE);
        let title = first_line(input.title.as_deref()).unwrap_or(if from_prompt.is_empty() {
            "Scheduled task"
        } else {
            from_prompt
        });
        Ok(ScheduledTaskUpsertInput {
            id: None,
            require_existing: None,
            command_id,
            title: title.to_owned(),
            enabled: input.enabled.unwrap_or(true),
            schedule: schedule.0,
            thread_id: Some(self.own_id().filter(|_| bound).cloned()),
            unbind_thread: None,
            thread_mode: Some(if input.fresh_session == Some(true) {
                ThreadMode::FreshSession
            } else if bound {
                ThreadMode::Continue
            } else {
                ThreadMode::NewThread
            }),
            send_mode: input.send_mode,
            workspace_strategy: wire(self.task_workspace(bound, &project_id).await?)?,
            model_selection,
            runtime_mode: caller.runtime_mode,
            interaction_mode: caller.interaction_mode,
            gate_script: None,
            created_by: Some(Actor::Agent),
            creation_source: Some(Source::Mcp),
            created_from: self.reference(),
            prompt,
            project_id,
        })
    }

    async fn updated_task(
        &self,
        caller: &Acting,
        id: &ScheduledTaskId,
        input: OrchestratorMcpSaveScheduledTaskInput,
    ) -> Result<ScheduledTaskUpsertInput, Failure> {
        let task = self.changed_task(caller, id).await?;
        let (bind, fresh) = (input.bind_to_current_thread, input.fresh_session);
        if bind == Some(true) && caller.project_id() != Some(&task.project_id) {
            return Err(cannot_bind(caller));
        }
        // A save keeps a bound chat unless the task goes back to new ones, so these two together
        // would leave its runs in the old chat.
        if bind == Some(false) && fresh == Some(true) && task.thread_id.is_some() {
            return Err(Failure::invalid(
                "To move this task to a new thread with fresh sessions, first unbind it with bindToCurrentThread: false, then set freshSession: true in a second call.",
            ));
        }
        let thread_id: Option<ThreadId> = match bind {
            None => task.thread_id.clone(),
            Some(true) => self.own_id().cloned(),
            Some(false) => None,
        };
        let before = thread_mode(&task);
        let thread_mode = if bind.is_none() && fresh.is_none() {
            before
        } else if fresh.unwrap_or(bind != Some(false) && before == ThreadMode::FreshSession) {
            ThreadMode::FreshSession
        } else if thread_id.is_none() && (bind == Some(false) || before == ThreadMode::NewThread) {
            ThreadMode::NewThread
        } else {
            ThreadMode::Continue
        };
        // Runs that leave a chat must not go on in the project's own folder.
        let workspace_strategy = if thread_id.is_none() == task.thread_id.is_none() {
            task.workspace_strategy
        } else {
            wire(
                self.task_workspace(thread_id.is_some(), &task.project_id)
                    .await?,
            )?
        };
        let schedule = match input.schedule {
            Some(schedule) => schedule.0,
            None => kept_schedule(&json!(task.schedule))?,
        };
        Ok(ScheduledTaskUpsertInput {
            id: Some(task.id),
            require_existing: Some(true),
            command_id: None,
            title: first_line(input.title.as_deref()).map_or(task.title, str::to_owned),
            prompt: input.prompt.unwrap_or(task.prompt),
            enabled: input.enabled.unwrap_or(task.enabled),
            schedule,
            project_id: task.project_id,
            thread_id: Some(thread_id),
            unbind_thread: None,
            thread_mode: Some(thread_mode),
            // Left out, the stored one stays, also one only the settings offer.
            send_mode: input.send_mode,
            workspace_strategy,
            model_selection: task.model_selection,
            runtime_mode: task.runtime_mode,
            interaction_mode: task.interaction_mode,
            gate_script: None,
            created_by: Some(task.created_by),
            creation_source: Some(task.creation_source),
            created_from: None,
        })
    }

    pub(super) async fn list_tasks(&self, input: OrchestratorMcpListScheduledTasksInput) -> Answer {
        let caller = self.reads().await?;
        // A program from outside has no project of its own and sees all.
        let project = input.project_id.as_ref().or(caller.project_id());
        let one = input.scheduled_task_id;
        let tasks: Vec<OrchestratorMcpScheduledTask> = self
            .tasks("Could not list scheduled tasks")
            .await?
            .into_iter()
            .filter(|task| {
                project.is_none_or(|project| task.project_id == *project)
                    && one.as_ref().is_none_or(|id| task.id == *id)
            })
            .map(|task| {
                let mut row = summary(task);
                if one.is_none() {
                    row.prompt = None;
                }
                row
            })
            .collect();
        Ok(json!({ "tasks": tasks }))
    }

    pub(super) async fn delete_task(
        &self,
        input: OrchestratorMcpDeleteScheduledTaskInput,
    ) -> Answer {
        let caller = self.acts().await?;
        let id = self
            .changed_task(&caller, &input.scheduled_task_id)
            .await?
            .id;
        let deleted = self
            .mcp
            .tasks
            .delete(ScheduledTaskDeleteInput { id: id.clone() });
        deleted
            .await
            .map_err(|error| failed("Could not delete scheduled task", &error))?;
        Ok(json!({ "scheduledTaskId": id, "deleted": true }))
    }

    pub(super) async fn run_task(&self, input: RunTaskInput) -> Answer {
        self.acts_on_environment().await?;
        let tasks = self.mcp.tasks.list().await;
        let tasks = tasks.map_err(|error| Failure::internal(&error))?.tasks;
        if !tasks.iter().any(|task| task.id == input.task_id) {
            return Err(Failure::invalid("The scheduled task was not found.").into());
        }
        let id = input.task_id;
        let (ran, thread) = self
            .mcp
            .tasks
            .run_now(ScheduledTaskDeleteInput { id })
            .await
            .map_err(|error| Failure::new(Code::OrchestrationError, error.message))?;
        let task = ran.task;
        let mut result = json!({ "taskId": task.id, "threadId": thread });
        if let Some(thread) = &thread {
            result["link"] = self.link(thread, "").into();
        }
        result["lastRunStatus"] = json!(last_run(&task));
        if task.last_run_queued == Some(true) {
            result["lastRunQueued"] = true.into();
        }
        result["lastRunError"] = json!(task.last_run_error);
        result["runCount"] = json!(task.run_count);
        result["nextRunAt"] = json!(task.next_run_at);
        Ok(result)
    }

    pub(super) async fn workflow(&self, input: WorkflowInput) -> Answer {
        let workflows = &self.mcp.workflows;
        let needs = |value: Option<String>, name: &str| super::required(value, name);
        match input.action {
            WorkflowAction::Format => {
                self.reads().await?;
                // A file saved a moment ago may not be loaded yet.
                workflows.reload().await?;
                let files = workflows.definitions();
                let (mut loaded, mut problems) = (Vec::new(), files.problems);
                for file in files.files {
                    loaded.extend(file.workflows);
                    problems.extend(file.problems);
                }
                return Ok(json!({
                    "format": WORKFLOW_FORMAT,
                    "folder": files.directory,
                    "workflows": loaded,
                    "problems": problems,
                }));
            }
            WorkflowAction::Questions => {
                self.reads().await?;
                let mut questions = workflows.questions().await?;
                questions.retain(|question| {
                    input.kind.is_none() || question.kind.as_deref() == input.kind.as_deref()
                });
                return Ok(json!({ "questions": questions }));
            }
            WorkflowAction::List => {
                self.reads().await?;
                let paged = input.limit.is_some() || input.before.is_some();
                let limit = input.limit.unwrap_or(RUNS);
                let mut runs = workflows
                    .list(Filter {
                        status: input.status,
                        tag: input.tag,
                        subject: input.subject,
                        before: input.before,
                        // One more than asked tells whether more follow.
                        limit: paged.then_some(limit + 1),
                    })
                    .await?;
                if !paged {
                    return Ok(json!({ "runs": runs }));
                }
                let more = runs.len() > limit;
                runs.truncate(limit);
                return Ok(json!({ "runs": runs, "more": more }));
            }
            WorkflowAction::Read => {
                self.reads().await?;
                return answer(workflows.get(&needs(input.run_id, "runId")?).await?);
            }
            _ => {}
        }
        self.acts_for_owner("start or change workflow runs, or read hook paths")
            .await?;
        let run_id = match input.action {
            WorkflowAction::Hooks => {
                return Ok(json!({ "hooks": workflows.hooks().await? }));
            }
            WorkflowAction::Start => {
                let name = needs(input.workflow, "workflow")?;
                let start = Start {
                    key: Some(needs(input.idempotency_key, "idempotencyKey")?),
                    ..Start::default()
                };
                let values = input.input.unwrap_or_else(|| json!({}));
                workflows.reload().await?;
                match workflows.start(&name, values, start).await {
                    Err(
                        error
                        @ (workflow::Error::UnknownWorkflow(_) | workflow::Error::NoneDefined),
                    ) => return Err(self.no_workflow(&error).into()),
                    started => started?,
                }
            }
            WorkflowAction::Signal => return self.signal(input).await,
            WorkflowAction::Withdraw => {
                let run_id = needs(input.run_id, "runId")?;
                let wait = needs(input.wait, "wait")?;
                let by = self.signature();
                let reason = input.reason.unwrap_or_default();
                let withdrawn = workflows.withdraw(&run_id, &wait, &by, &reason).await?;
                let withdrawal = if withdrawn { "withdrawn" } else { "not_open" };
                let mut result = json!({ "withdrawal": withdrawal });
                let run = answer(workflows.get(&run_id).await?)?;
                if let (Value::Object(result), Value::Object(run)) = (&mut result, run) {
                    result.extend(run);
                }
                return Ok(result);
            }
            action => {
                let run_id = needs(input.run_id, "runId")?;
                if action == WorkflowAction::Resume {
                    workflows.resume(&run_id).await?;
                } else {
                    workflows.cancel(&run_id, input.reason).await?;
                }
                run_id
            }
        };
        answer(workflows.get(&run_id).await?)
    }

    /// Who answered a workflow's question, for its log.
    fn signature(&self) -> String {
        match self.own_id() {
            Some(id) => format!("thread {id}"),
            None => "an MCP client outside Vanish".to_owned(),
        }
    }

    /// A name nothing loaded may be that of a file with a mistake.
    fn no_workflow(&self, error: &workflow::Error) -> Failure {
        let broken = self.mcp.workflows.definition_state().problem;
        let broken = broken.map(|text| format!("\n{text}")).unwrap_or_default();
        Failure::invalid(format!(
            "{error}{broken}\nAction \"format\" tells how a workflow file looks and where it goes."
        ))
    }

    async fn signal(&self, input: WorkflowInput) -> Answer {
        let value = super::required(input.value, "value")?;
        let by_run = input.run_id.is_some() || input.wait.is_some();
        let by_channel = input.workflow.is_some() || input.channel.is_some();
        if by_run && by_channel {
            return Err(Failure::invalid(
                "Address a signal with `runId` and `wait`, or with `workflow` and `channel`, not both.",
            )
            .into());
        }
        let address = match (input.run_id, input.wait, input.workflow, input.channel) {
            (Some(run_id), Some(wait), _, _) => Address::Run { run_id, wait },
            (_, _, Some(workflow), Some(channel)) => Address::Channel { workflow, channel },
            _ => {
                return Err(Failure::invalid(
                    "Address a signal with `runId` and `wait`, or `workflow` and `channel`.",
                )
                .into());
            }
        };
        let signal = Signal {
            id: Some(input.signal_id.unwrap_or_else(uuid)),
            answered_by: Some(self.signature()),
            ..Signal::default()
        };
        let delivery = self.mcp.workflows.signal(address, value, signal).await?;
        Ok(if delivery == SignalResult::AlreadyDelivered {
            json!({ "delivery": SignalResult::Delivered, "alreadyDelivered": true })
        } else {
            json!({ "delivery": delivery })
        })
    }
}

fn cannot_bind(caller: &Acting) -> Failure {
    Failure::invalid(if caller.chat().is_none() {
        "bindToCurrentThread needs an agent running inside a Vanish thread."
    } else {
        "bindToCurrentThread binds to this thread, which belongs to a different project."
    })
}

fn wire<T: serde::de::DeserializeOwned>(value: Value) -> Result<T, Failure> {
    serde_json::from_value(value).map_err(|error| Failure::internal(&error))
}

/// A stored schedule as a save takes it. The secret of a webhook stays where it is.
fn kept_schedule(schedule: &Value) -> Result<ScheduledTaskUpsertSchedule, Failure> {
    wire(schedule.clone())
}
