//! Delegated tasks, chats started in a batch, and what a turn does with its own work.

use std::time::Duration;

use serde::Deserialize;
use serde_json::{Value, json};
use vanish_contracts::{
    CommandId, NodeId, OrchestrationV2DomainEvent as Event, OrchestrationV2Run,
    OrchestrationV2SubagentOrigin as Origin, OrchestrationV2ThreadShell as Shell,
    OrchestratorMcpCreateThreadRequest, OrchestratorMcpCreateThreadsInput,
    OrchestratorMcpCreateThreadsResult, OrchestratorMcpCreatedThread,
    OrchestratorMcpCreatedThreadStatus as CreatedStatus, OrchestratorMcpDelegateTaskInput,
    OrchestratorMcpDelegateTaskInputIsolation as Isolation,
    OrchestratorMcpDelegateTaskInputMode as Mode, OrchestratorMcpDelegateTaskResult,
    OrchestratorMcpDelegateTaskResultPendingApproval, OrchestratorMcpFailureCode as Code,
    OrchestratorMcpTaskCancelInput, OrchestratorMcpTaskCancelResult,
    OrchestratorMcpTaskCancelResultStatus as CancelStatus, OrchestratorMcpTaskRole as Role,
    OrchestratorMcpTaskStatusInput, RunId, ThreadId,
};
use vanish_core::decide::View;
use vanish_core::decide::thread_state::is_active_run;
use vanish_core::model::{Command, DispatchResult, Error};
use vanish_core::threads::{TaskRead, ThreadError, Threads};

use crate::caller::{Call, command};
use crate::error::{Failure, ToolError, above_limit, told};
use crate::ids::{Keys, uuid};
use crate::modes::{
    asked_interaction, asked_runtime, resolve_interaction_mode, resolve_runtime_mode,
};
use crate::providers::Asked;
use crate::text::{first_line, thread_title};

const DEFAULT_WAIT: f64 = 30_000.0;
const MAX_WAIT: f64 = 45_000.0;
const MAX_LISTED: usize = 10;
pub(super) const RUNNING_NEXT: &str = "Completion wakes this thread. Do not wait on it or poll it. Continue other work, and end your turn when none is left.";

pub(crate) fn stop_reason(reason: Option<&str>) -> String {
    reason.map_or_else(
        || "Stopped by an agent".to_owned(),
        |reason| format!("Stopped by an agent: {reason}"),
    )
}

/// The prompt of a task with a role says so first, unless it starts with a slash command.
pub(super) fn task_prompt(task: String, role: Option<Role>) -> String {
    let slash = task.strip_prefix('/').is_some_and(|rest| {
        let name = rest.split(char::is_whitespace).next().unwrap_or_default();
        !name.is_empty() && !name.contains('/')
    });
    match role {
        Some(role) if role != Role::General && !slash => {
            format!("Act as the {role} sub-agent for this task.\n\n{task}")
        }
        _ => task,
    }
}

pub(super) fn wire<T: std::str::FromStr>(text: &str) -> Result<T, Failure>
where
    T::Err: std::fmt::Display,
{
    text.parse()
        .map_err(|error: T::Err| Failure::internal(&error))
}

/// How long `mode: "wait"` waits.
pub(super) fn wait_limit(timeout_ms: Option<f64>) -> Duration {
    Duration::from_secs_f64(timeout_ms.unwrap_or(DEFAULT_WAIT).clamp(1.0, MAX_WAIT) / 1000.0)
}

fn failed(what: &str, error: &Error) -> Failure {
    Failure::new(Code::OrchestrationError, format!("{what}: {}", told(error)))
}

/// The newest run of the caller that works or whose background subagent calls.
pub(super) struct ParentRun {
    pub run: OrchestrationV2Run,
    pub node: NodeId,
}

impl ParentRun {
    /// Shows a thread that this run started in its timeline.
    pub fn record(
        &self,
        id: &CommandId,
        thread: &ThreadId,
        run: Option<&RunId>,
    ) -> Result<Command, Failure> {
        command(json!({
            "type": "thread.created.record",
            "commandId": id,
            "parentThreadId": self.run.thread_id,
            "parentRunId": self.run.id,
            "parentNodeId": self.node,
            "targetThreadId": thread,
            "targetRunId": run,
        }))
    }
}

impl Call<'_> {
    pub(super) async fn parent_run(
        &self,
        shell: &Shell,
        refusal: &str,
    ) -> Result<ParentRun, Failure> {
        let refused = || Failure::new(Code::ParentNotActive, refusal);
        let active = self.active_run().await?;
        let run = match active {
            Some(run) => Some(run),
            // Its turn has ended, and the caller lives by a subagent in the background.
            None => {
                let id = shell.id.clone();
                self.read(move |conn| View::new(conn).newest_run(&id))
                    .await?
            }
        };
        let run = run
            .filter(|run| Some(&run.provider_instance_id) == self.instance_id())
            .ok_or_else(refused)?;
        let node = run.root_node_id.clone().ok_or_else(refused)?;
        Ok(ParentRun { run, node })
    }

    async fn task_not_found(&self, task_id: &NodeId) -> Failure {
        let own = match self.thread_id() {
            Ok(own) => own.clone(),
            Err(failure) => return failure,
        };
        let id = task_id.clone();
        let (thread, asked) = (own.clone(), id.clone());
        let read = self
            .read(move |conn| {
                let view = View::new(conn);
                let owner = view
                    .subagent(&asked)?
                    .filter(|task| task.origin == Origin::AppOwned)
                    .map(|task| task.thread_id);
                let mut open = view.active_subagents(&thread)?.to_vec();
                open.retain(|task| {
                    task.origin == Origin::AppOwned
                        && (task.child_thread_id.is_some() || task.remote_child.is_some())
                });
                Ok((owner, open))
            })
            .await;
        let (owner, open) = match read {
            Ok(read) => read,
            Err(failure) => return failure,
        };
        if let Some(owner) = owner.filter(|owner| *owner != own) {
            return Failure::new(
                Code::TaskNotFound,
                format!(
                    "Delegated task {id} belongs to thread {owner}, not thread {own}. Only the thread that delegated a task can check or cancel it."
                ),
            );
        }
        let listed: Vec<String> = open
            .iter()
            .take(MAX_LISTED)
            .map(
                |task| match task.title.as_deref().filter(|title| !title.is_empty()) {
                    Some(title) => format!("{} ({title})", task.id),
                    None => task.id.to_string(),
                },
            )
            .collect();
        let more = match open.len().saturating_sub(MAX_LISTED) {
            0 => String::new(),
            more => format!(", and {more} more"),
        };
        Failure::new(
            Code::TaskNotFound,
            format!(
                "No delegated task with id {id} exists on thread {own}. {}",
                if open.is_empty() {
                    "This thread has no open delegated tasks.".to_owned()
                } else {
                    format!(
                        "Open delegated tasks on this thread: {}{more}.",
                        listed.join(", ")
                    )
                }
            ),
        )
    }

    async fn read_task(&self, task_id: &NodeId) -> Result<TaskRead, Failure> {
        match self
            .mcp
            .threads
            .read_task(self.thread_id()?, task_id)
            .await?
        {
            Some(task) => Ok(task),
            None => Err(self.task_not_found(task_id).await),
        }
    }

    /// The task as the caller sees it. A result it gets this way is not delivered once more.
    async fn show_task(
        &self,
        read: TaskRead,
        timed_out: bool,
    ) -> Result<OrchestratorMcpDelegateTaskResult, Failure> {
        if read.is_unacknowledged() {
            self.acknowledge(&read.task.id, "task-status-acknowledge")
                .await?;
        }
        let next = (!read.ends_wait() && !read.is_disposed()).then(|| RUNNING_NEXT.to_owned());
        let terminal_status = read.terminal_status();
        let selection = read
            .execution_run
            .as_ref()
            .map_or(&read.child.model_selection, |run| &run.model_selection);
        Ok(OrchestratorMcpDelegateTaskResult {
            task_id: read.task.id.clone(),
            child_thread_id: Some(read.child.id.clone()),
            remote_child: None,
            link: Some(self.link(&read.child.id, &read.child.title)),
            child_run_id: read.child_run.as_ref().map(|run| run.id.clone()),
            child_node_id: read.task.id.clone(),
            status: wire(read.status.as_str())?,
            work_state: wire(read.work_state)?,
            has_pending_child_runs: read.has_pending_child_runs,
            latest_terminal_run_id: read.terminal_run.as_ref().map(|run| run.id.clone()),
            latest_terminal_status: terminal_status
                .filter(|status| status.ended())
                .map(|status| wire(status.as_str()))
                .transpose()?,
            latest_terminal_summary: read.terminal_summary,
            latest_terminal_result_context_transfer_id: read.terminal_transfer_id,
            provider_instance_id: selection.instance_id.clone(),
            model: Some(selection.model.clone()),
            executed_model: Some(read.executed_model),
            options: Some(
                selection
                    .options
                    .as_ref()
                    .map(|options| options.0.clone())
                    .unwrap_or_default(),
            ),
            summary: read.summary,
            result_context_transfer_id: read.result_transfer_id,
            has_pending_question: read.has_pending_question,
            pending_approval: read.pending_approval.map(|approval| {
                OrchestratorMcpDelegateTaskResultPendingApproval {
                    request_id: approval.request_id,
                    kind: approval.kind,
                    run_id: approval.run_id,
                }
            }),
            wait_timed_out: timed_out,
            next,
        })
    }

    pub(super) async fn acknowledge(
        &self,
        task_id: &NodeId,
        operation: &str,
    ) -> Result<(), Failure> {
        let observer = self
            .active_run()
            .await?
            .filter(|run| Some(&run.provider_instance_id) == self.instance_id());
        let command = command(json!({
            "type": "delegated_task.completion-delivery.acknowledge",
            "commandId": self.keys(None).command(operation)?,
            "parentThreadId": self.thread_id()?,
            "taskId": task_id,
            "observedByRunId": observer.map(|run| run.id),
        }))?;
        match self.mcp.threads.dispatch(command).await {
            Ok(_) => Ok(()),
            Err(error) => Err(Failure::new(
                Code::OrchestrationError,
                format!("Unable to acknowledge delegated task {task_id}: {error}"),
            )),
        }
    }

    pub async fn task_status(
        &self,
        input: OrchestratorMcpTaskStatusInput,
    ) -> Result<OrchestratorMcpDelegateTaskResult, Failure> {
        self.live_chat().await?;
        if self.remote_task(&input.task_id).await?.is_some() {
            return self.show_task_there(&input.task_id, false).await;
        }
        let read = self.read_task(&input.task_id).await?;
        self.show_task(read, false).await
    }

    /// The result of the task wakes the caller, which does not wait for it any more.
    pub(super) async fn wake_later(&self, task_id: &NodeId, keys: &Keys) -> Result<(), Failure> {
        let command = command(json!({
            "type": "delegated_task.wake-policy",
            "commandId": keys.command("delegate-task-wake-policy")?,
            "parentThreadId": self.thread_id()?,
            "taskId": task_id,
            "completionWake": "always",
        }))?;
        if let Err(error) = self.mcp.threads.dispatch(command).await {
            tracing::warn!(task = %task_id, %error, "a delegated task may not wake its parent");
        }
        Ok(())
    }

    /// `mode: "wait"`. A wait that ends without a result, also one nobody waits for any more,
    /// makes the result wake the caller later.
    async fn await_task(
        &self,
        task_id: &NodeId,
        keys: &Keys,
        timeout_ms: Option<f64>,
    ) -> Result<OrchestratorMcpDelegateTaskResult, Failure> {
        let timeout = wait_limit(timeout_ms);
        let waited = tokio::select! {
            waited = self.mcp.threads.wait_task(self.thread_id()?, task_id, timeout) => {
                Some(waited)
            }
            () = self.caller.cancel.cancelled() => None,
        };
        if let Some(Ok(Some((read, _)))) = &waited
            && read.status.ended()
        {
            return self.show_task(read.clone(), false).await;
        }
        self.wake_later(task_id, keys).await?;
        match waited {
            // The client is gone: the result must not count as read.
            None => Err(Failure::unavailable()),
            Some(waited) => {
                let timed_out = matches!(waited?, Some((_, true)));
                let read = self.read_task(task_id).await?;
                self.show_task(read, timed_out).await
            }
        }
    }

    /// Where the worktree of a task starts: from the commit its parent has checked out.
    async fn task_worktree(&self, parent: &Shell) -> Result<Value, Failure> {
        let launches = &self.mcp.launches;
        let own_folder = parent.worktree_path.as_deref();
        let repositories = async || {
            let found = launches
                .child_worktree_repositories(&parent.project_id, own_folder)
                .await
                .map_err(|error| {
                    Failure::invalid(format!(
                        "{} Use isolation \"shared\" to work in the parent's folder.",
                        error.detail
                    ))
                })?;
            Ok::<_, Failure>(found.map(|found| {
                found
                    .into_iter()
                    .map(|path| json!({ "path": path }))
                    .collect::<Vec<_>>()
            }))
        };
        let with = |mut strategy: Value, repositories: Option<Vec<Value>>| {
            if let Some(repositories) = repositories {
                strategy["repositories"] = json!(repositories);
                // At the project's root these are all repositories, picked because the agent
                // cannot name them; a parent's own folder holds ones someone chose.
                if own_folder.is_none() {
                    strategy["discoveredOptional"] = json!(true);
                }
            }
            strategy
        };
        if launches.is_non_git_project(&parent.project_id).await {
            // No commit of its own: each repository starts from the parent's branch where it has
            // it, and `HEAD` leaves it on its default branch.
            let base = parent.branch.as_deref().unwrap_or("HEAD");
            let strategy = json!({ "type": "worktree", "baseRef": base });
            return Ok(with(strategy, repositories().await?));
        }
        let project = self.require_project(&parent.project_id).await?;
        let root = project.workspace_root.as_str();
        let base = self
            .commit(own_folder.unwrap_or(root), "HEAD")
            .await
            .ok_or_else(|| Failure::invalid("Unable to resolve the parent checkout commit."))?;
        // The worktree is made from the project's folder, which another repository's commit
        // is not in.
        if own_folder.is_some() && self.commit(root, &base).await.is_none() {
            return Err(Failure::invalid(format!(
                "Isolation \"worktree\" creates the child checkout in project \"{}\" ({root}), which does not contain the parent checkout's commit. Use isolation \"shared\" to work in the parent's checkout.",
                project.title,
            )));
        }
        // Other repositories in the project can only match the name of a branch.
        let branch = match &parent.branch {
            Some(branch) => {
                let at = self.commit(root, &format!("refs/heads/{branch}")).await;
                (at.as_ref() == Some(&base)).then(|| branch.clone())
            }
            None => None,
        };
        let strategy = json!({
            "type": "worktree",
            "baseRef": branch.unwrap_or(base),
            "startFromOrigin": false,
        });
        let repositories = if own_folder.is_none() {
            repositories().await?
        } else {
            None
        };
        Ok(with(strategy, repositories))
    }

    pub async fn delegate_task(
        &self,
        mut input: OrchestratorMcpDelegateTaskInput,
    ) -> Result<OrchestratorMcpDelegateTaskResult, ToolError> {
        let parent = self.live_chat().await?;
        let target = input.target.take().map(|target| target.0);
        let here = self.mcp.host.environment_id();
        if let Some(target) = &target
            && let Some(there) = target.environment_id.as_ref().filter(|id| **id != here)
        {
            return self.delegate_there(there, target, &parent, input).await;
        }
        if target
            .as_ref()
            .and_then(|target| target.project_id.as_ref())
            .is_some_and(|project| *project != parent.project_id)
        {
            return Err(Failure::invalid(
                "A local task runs in this thread's project. Omit target.projectId, or pass target.environmentId to run it in that environment's project.",
            )
            .into());
        }
        let owner = self
            .parent_run(
                &parent,
                "Delegated tasks require an active run owned by this MCP provider session.",
            )
            .await?;
        let keys = self.keys(input.client_request_id.as_deref());
        let command_id = keys.command("delegate-task")?;
        let threads = &self.mcp.threads;
        let again = threads.has_receipt(&command_id).await?;
        let asked = if again { Asked::Again } else { Asked::Now };
        let target = self.resolve_target(&parent, target.as_ref(), asked).await?;
        let runtime_mode = resolve_runtime_mode(
            parent.runtime_mode,
            asked_runtime(input.runtime_mode),
            target.program(),
        )?;
        let interaction_mode = resolve_interaction_mode(
            parent.interaction_mode,
            asked_interaction(input.interaction_mode),
        )?;
        let workspace = if input.isolation == Some(Isolation::Worktree) && !again {
            Some(self.task_worktree(&parent).await?)
        } else {
            None
        };
        if !again {
            threads.ensure_instance_enabled(&parent.project_id, &target.selection.instance_id)?;
        }
        let waits = input.mode == Some(Mode::Wait);
        let mut request = json!({
            "type": "delegated_task.request",
            "createdBy": "agent",
            "creationSource": "mcp",
            "commandId": command_id,
            "parentThreadId": parent.id,
            "parentRunId": owner.run.id,
            "parentNodeId": owner.node,
            "task": task_prompt(input.task, input.role),
            "modelSelection": target.selection,
            "runtimeMode": runtime_mode,
            "interactionMode": interaction_mode,
            // A result wakes the caller, unless it waits here for it.
            "completionWake": if waits { "settled_only" } else { "always" },
        });
        if let Some(title) = first_line(input.title.as_deref()) {
            request["title"] = json!(title);
        }
        if let Some(workspace) = workspace {
            request["workspaceStrategy"] = workspace;
        }
        let result = threads
            .dispatch(command(request)?)
            .await
            .map_err(|error| failed("Unable to create delegated task", &error))?;
        let task = result
            .stored_events
            .iter()
            .find_map(|stored| match &stored.event {
                Event::SubagentUpdated(event) if event.payload.origin == Origin::AppOwned => {
                    Some(&event.payload)
                }
                _ => None,
            });
        let Some(task) = task else {
            return Err(Failure::new(
                Code::OrchestrationError,
                "Delegated task command did not produce a task projection.",
            )
            .into());
        };
        if let Some(child) = &task.child_thread_id
            && let Some(run) = created_run(&result, child)
            && run.workspace_preparation.is_some()
        {
            let launches = &self.mcp.launches;
            launches
                .prepare_run(command_id, child.clone(), run.id.clone())
                .await;
        }
        if waits {
            return Ok(self.await_task(&task.id, &keys, input.timeout_ms).await?);
        }
        let read = self.read_task(&task.id).await?;
        Ok(self.show_task(read, false).await?)
    }

    /// Refuses when the task's chat or one below it runs in modes above the caller's.
    async fn ensure_stoppable(&self, parent: &Shell, child: &ThreadId) -> Result<(), Failure> {
        let mut open = vec![child.clone()];
        while let Some(thread) = open.pop() {
            let id = thread.clone();
            let (shell, children) = self
                .read(move |conn| {
                    let tasks = View::new(conn).subagents(&id)?;
                    let children: Vec<ThreadId> = tasks
                        .iter()
                        .filter(|task| task.origin == Origin::AppOwned)
                        .filter_map(|task| task.child_thread_id.clone())
                        .collect();
                    Ok((vanish_core::read::thread_shell(conn, &id)?, children))
                })
                .await?;
            if let Some(shell) = shell {
                resolve_runtime_mode(parent.runtime_mode, Some(shell.runtime_mode), None)?;
                resolve_interaction_mode(parent.interaction_mode, Some(shell.interaction_mode))?;
            }
            open.extend(children);
        }
        Ok(())
    }

    pub async fn cancel_task(
        &self,
        input: OrchestratorMcpTaskCancelInput,
    ) -> Result<OrchestratorMcpTaskCancelResult, Failure> {
        let parent = self.live_chat().await?;
        let task_id = &input.task_id;
        if let Some(task) = self.remote_task(task_id).await? {
            self.cancel_there(&task, input.reason.as_deref()).await?;
            return Ok(OrchestratorMcpTaskCancelResult {
                task_id: task_id.clone(),
                status: CancelStatus::CancelRequested,
            });
        }
        let current = self.read_task(task_id).await?;
        let child = &current.child.id;
        let keys = self.keys(input.client_request_id.as_deref());
        self.ensure_stoppable(&parent, child).await?;
        let threads = self
            .mcp
            .threads
            .within(parent.runtime_mode, parent.interaction_mode);
        let cancelled = |status| OrchestratorMcpTaskCancelResult {
            task_id: task_id.clone(),
            status,
        };
        if current.status.ended() {
            // Its chat may still work for another turn, so it is stopped either way.
            self.stop_child(&threads, &current, &keys, input.reason.as_deref())
                .await?;
            let orphan = self.cancel_orphan(&current, &keys).await?;
            self.dispose_delivery(&current, &keys).await?;
            return Ok(cancelled(if orphan {
                CancelStatus::Cancelled
            } else {
                wire(current.status.as_str())?
            }));
        }
        let (id, task, own_run) = (
            child.clone(),
            task_id.clone(),
            current.child_run.as_ref().map(|run| run.id.clone()),
        );
        let works = current.work_state == "waiting_for_children"
            || self
                .read(move |conn| {
                    Ok(View::new(conn).live_runs(&id)?.iter().any(|run| {
                        is_active_run(run)
                            || (run.status.as_str() == "queued"
                                && (run.delegated_task_id.as_ref() == Some(&task)
                                    || Some(&run.id) == own_run.as_ref()))
                    }))
                })
                .await?;
        if !works {
            if self.cancel_orphan(&current, &keys).await? {
                return Ok(cancelled(CancelStatus::Cancelled));
            }
            return Err(Failure::new(
                Code::TaskNotCancellable,
                format!("Delegated task {task_id} has no interruptible child run."),
            ));
        }
        self.stop_child(&threads, &current, &keys, input.reason.as_deref())
            .await?;
        if let Err(error) = self.dispose_delivery(&current, &keys).await {
            tracing::warn!(task = %task_id, %error, "a cancelled task may still report");
        }
        Ok(cancelled(CancelStatus::CancelRequested))
    }

    async fn dispose_delivery(&self, task: &TaskRead, keys: &Keys) -> Result<(), Failure> {
        if task.is_disposed() {
            return Ok(());
        }
        let task_id = &task.task.id;
        let command = command(json!({
            "type": "delegated_task.completion-delivery.dispose",
            "commandId": keys.command("cancel-task-completion-delivery")?,
            "parentThreadId": self.thread_id()?,
            "taskId": task_id,
        }))?;
        self.mcp
            .threads
            .dispatch(command)
            .await
            .map(|_| ())
            .map_err(|error| {
                let what =
                    format!("Unable to dispose delegated task {task_id} completion delivery");
                failed(&what, &error)
            })
    }

    async fn stop_child(
        &self,
        threads: &Threads,
        task: &TaskRead,
        keys: &Keys,
        reason: Option<&str>,
    ) -> Result<(), Failure> {
        const RAISED: &str =
            "above this thread's; its user changed it while the task was being cancelled.";
        let (task_id, child) = (&task.task.id, &task.child.id);
        threads
            .cancel_task(
                self.thread_id()?,
                task_id,
                child,
                keys.command("cancel-task")?,
                Some(stop_reason(reason)),
            )
            .await
            .map_err(|error| match error {
                ThreadError::Core(error @ Error::ThreadAboveModeLimit { .. }) => {
                    above_limit(&error, RAISED)
                }
                error => {
                    let cause = match &error {
                        ThreadError::Core(error) => told(error),
                        error => error.to_string(),
                    };
                    Failure::new(
                        Code::TaskNotCancellable,
                        format!("Unable to stop delegated task {task_id}: {cause}"),
                    )
                }
            })?;
        // Stop keeps the queue for the user. Cancelling a task also takes its queued turns away,
        // the caller's later messages and held ones included.
        let (id, parent, asked, own_run) = (
            child.clone(),
            self.thread_id()?.clone(),
            task_id.clone(),
            task.child_run.as_ref().map(|run| run.id.clone()),
        );
        let queued = self
            .read(move |conn| {
                let view = View::new(conn);
                let mut found = Vec::new();
                for run in view.live_runs(&id)? {
                    if run.status.as_str() != "queued" {
                        continue;
                    }
                    let of_task = run.delegated_task_id.as_ref() == Some(&asked)
                        || Some(&run.id) == own_run.as_ref()
                        || view.message(&run.user_message_id)?.is_some_and(|message| {
                            message.sender_thread_id.as_ref() == Some(&parent)
                        });
                    if of_task {
                        found.push(run.id);
                    }
                }
                Ok(found)
            })
            .await?;
        for run in queued {
            let command = command(json!({
                "type": "queued-run.cancel",
                "commandId": keys.command(&format!("cancel-task-queued-run:{run}"))?,
                "threadId": child,
                "runId": run,
            }))?;
            threads
                .dispatch(command)
                .await
                .map_err(|error| match error {
                    error @ Error::ThreadAboveModeLimit { .. } => above_limit(&error, RAISED),
                    error => ThreadError::Core(error).into(),
                })?;
        }
        Ok(())
    }

    /// A later turn of a task that lost its run in the child still runs on the parent, where a
    /// stop ends it.
    async fn cancel_orphan(&self, task: &TaskRead, keys: &Keys) -> Result<bool, Failure> {
        let task = &task.task;
        let Some(run) = &task.run_id else {
            return Ok(false);
        };
        if !matches!(task.status.as_str(), "pending" | "running" | "waiting") {
            return Ok(false);
        }
        let command = command(json!({
            "type": "subagent.stop",
            "commandId": keys.command("cancel-task-orphan")?,
            "threadId": self.thread_id()?,
            "runId": run,
            "subagentId": task.id,
        }))?;
        self.mcp
            .threads
            .dispatch(command)
            .await
            .map_err(ThreadError::Core)?;
        let id = task.id.clone();
        self.read(move |conn| {
            Ok(View::new(conn)
                .subagent(&id)?
                .is_some_and(|task| task.status.as_str() == "cancelled"))
        })
        .await
    }

    pub async fn create_threads(
        &self,
        input: OrchestratorMcpCreateThreadsInput,
    ) -> Result<OrchestratorMcpCreateThreadsResult, Failure> {
        let parent = self.live_chat().await?;
        let refusal = "Thread creation requires an active run owned by this MCP provider session.";
        if parent.active_run_id.is_none() {
            return Err(Failure::new(Code::ParentNotActive, refusal));
        }
        let owner = self.parent_run(&parent, refusal).await?;
        let keys = self.keys(input.client_request_id.as_deref());
        let mut threads = Vec::with_capacity(input.threads.len());
        for (index, request) in input.threads.into_iter().enumerate() {
            threads.push(
                self.create_thread(&parent, &owner, &keys, index, request)
                    .await?,
            );
        }
        Ok(OrchestratorMcpCreateThreadsResult { threads })
    }

    async fn create_thread(
        &self,
        parent: &Shell,
        owner: &ParentRun,
        keys: &Keys,
        index: usize,
        request: OrchestratorMcpCreateThreadRequest,
    ) -> Result<OrchestratorMcpCreatedThread, Failure> {
        let number = index + 1;
        let threads = &self.mcp.threads;
        let command_id = keys.command_at("create-thread", index)?;
        let thread_id = keys.thread_at(index)?;
        let again = threads.has_receipt(&command_id).await?;
        let mut target = request.target;
        if again && let Some(made) = self.shell(&thread_id).await? {
            let known = target.unwrap_or_default();
            target = Some(vanish_contracts::OrchestratorMcpTarget {
                provider_instance_id: Some(made.model_selection.instance_id),
                ..known
            });
        }
        let asked = if again { Asked::Again } else { Asked::Now };
        let target = self.resolve_target(parent, target.as_ref(), asked).await?;
        let runtime_mode = resolve_runtime_mode(
            parent.runtime_mode,
            asked_runtime(request.runtime_mode),
            target.program(),
        )?;
        let interaction_mode = resolve_interaction_mode(
            parent.interaction_mode,
            asked_interaction(request.interaction_mode),
        )?;
        if !again {
            threads.ensure_instance_enabled(&parent.project_id, &target.selection.instance_id)?;
        }
        let title = thread_title(
            &parent.title,
            request.prompt.as_deref(),
            request.title.as_deref(),
            index,
        );
        let message = match &request.prompt {
            Some(prompt) => Some(json!({
                "senderThreadId": parent.id,
                "messageId": keys.message_at(index)?,
                "text": prompt,
                "attachments": [],
            })),
            None => None,
        };
        let mut create = json!({
            "type": "thread.create",
            "createdBy": "agent",
            "creationSource": "mcp",
            "commandId": command_id,
            "threadId": thread_id,
            "projectId": parent.project_id,
            "title": title,
            "modelSelection": target.selection,
            "runtimeMode": runtime_mode,
            "interactionMode": interaction_mode,
            "branch": parent.branch,
            "worktreePath": parent.worktree_path,
            "launchedFrom": { "threadId": parent.id },
        });
        if request.title.is_some_and(|title| !title.trim().is_empty()) {
            create["titleRenamed"] = json!(true);
        }
        if let Some(message) = &message {
            create["initialMessage"] = message.clone();
        }
        let created = threads
            .dispatch(command(create)?)
            .await
            .map_err(|error| failed(&format!("Unable to create thread {number}"), &error))?;
        // A receipt can appear after the target was chosen: the chat's own selection counts.
        let made = self.target(Some(&thread_id)).await?;
        // A repeated creation that carried no prompt has no run yet.
        if let Some(message) = message
            && created_run(&created, &thread_id).is_none()
        {
            self.start_created(&made, keys, index, message).await?;
        }
        let id = thread_id.clone();
        let (run, shell) = self
            .read(move |conn| {
                Ok((
                    View::new(conn).newest_run(&id)?,
                    vanish_core::read::thread_shell(conn, &id)?,
                ))
            })
            .await?;
        let shell = shell.unwrap_or(made);
        let record = owner.record(
            &keys.command_at("record-created-thread", index)?,
            &thread_id,
            run.as_ref().map(|run| &run.id),
        )?;
        threads.dispatch(record).await.map_err(|error| {
            let what = format!("Unable to record thread {number} in the parent timeline");
            failed(&what, &error)
        })?;
        // A repeated call leaves the chat's group to the user.
        if !again && !created.replayed {
            self.mcp.group_spawned(&parent.id, &thread_id).await;
        }
        Ok(OrchestratorMcpCreatedThread {
            link: Some(self.link(&thread_id, &shell.title)),
            run_id: run.as_ref().map(|run| run.id.clone()),
            status: match &run {
                Some(run) => wire(run.status.as_str())?,
                None => CreatedStatus::Idle,
            },
            thread_id,
            title: shell.title,
            created_by: shell.created_by,
            creation_source: shell.creation_source,
            provider_instance_id: shell.model_selection.instance_id,
            model: shell.model_selection.model,
        })
    }

    async fn start_created(
        &self,
        made: &Shell,
        keys: &Keys,
        index: usize,
        mut message: Value,
    ) -> Result<(), Failure> {
        let parent = self.chat().await?;
        message["type"] = json!("message.dispatch");
        message["createdBy"] = json!("agent");
        message["creationSource"] = json!("mcp");
        message["commandId"] = json!(keys.command_at("dispatch-thread", index)?);
        message["threadId"] = json!(made.id);
        message["modelSelection"] = json!(made.model_selection);
        message["dispatchMode"] = json!({ "type": "start_immediately" });
        self.mcp
            .threads
            .within(parent.runtime_mode, parent.interaction_mode)
            .dispatch(command(message)?)
            .await
            .map(|_| ())
            .map_err(|error| match &error {
                Error::ThreadAboveModeLimit { .. } => above_limit(&error, "above this thread's."),
                _ => failed(&format!("Unable to start thread {}", index + 1), &error),
            })
    }

    pub async fn stop_workflow(&self, input: StopWorkflow) -> Result<Value, ToolError> {
        let (_, threads) = self.acts_on(&[&input.thread_id]).await?;
        let id = CommandId::new(format!("mcp:{}", uuid())).map_err(|e| Failure::internal(&e))?;
        threads
            .stop_workflow(&input.thread_id, &input.subagent_id, id)
            .await?;
        Ok(json!({}))
    }

    /// Claude Code can start a turn by itself before its run is known here, so a check for a
    /// live run would refuse the mark.
    pub async fn background_wait(&self, input: BackgroundWait) -> Result<Value, ToolError> {
        self.chat().await?;
        let marked = self
            .mcp
            .threads
            .await_background_tasks(
                self.thread_id()?,
                input.task_ids,
                input.waiting.unwrap_or(true),
                input.needs_user_action == Some(true),
            )
            .await?;
        Ok(json!({ "matched": marked.matched, "unmatched": marked.unmatched }))
    }

    pub async fn send_to_user(&self, input: ToUser) -> Result<Value, ToolError> {
        self.live_chat().await?;
        Ok(json!({
            "sentMessage": input.message,
            "message": "Shown to the user. Don't repeat it.",
        }))
    }

    pub async fn submit_output(&self, input: SubmitOutput) -> Result<Value, ToolError> {
        self.live_chat().await?;
        let id = CommandId::new(format!("mcp:{}", uuid())).map_err(|e| Failure::internal(&e))?;
        let run = self
            .mcp
            .threads
            .submit_output(self.thread_id()?, id, &input.json)
            .await?;
        Ok(json!({ "runId": run }))
    }
}

fn created_run<'r>(
    result: &'r DispatchResult,
    thread: &ThreadId,
) -> Option<&'r OrchestrationV2Run> {
    result
        .stored_events
        .iter()
        .find_map(|stored| match &stored.event {
            Event::RunCreated(event) if event.thread_id == *thread => Some(&event.payload),
            _ => None,
        })
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct StopWorkflow {
    thread_id: ThreadId,
    subagent_id: NodeId,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct BackgroundWait {
    task_ids: Vec<String>,
    waiting: Option<bool>,
    needs_user_action: Option<bool>,
}

#[derive(Deserialize)]
pub(crate) struct ToUser {
    message: String,
}

#[derive(Deserialize)]
pub(crate) struct SubmitOutput {
    json: String,
}
