//! Tools on the user's other computers, the tasks an agent has done there, and moving the chat to
//! one of them (`PeerForwarding.ts`, `RemoteDelegation.ts`).

use std::time::{Duration, Instant};

use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value, json};
use vanish_contracts::{
    CommandId, EnvironmentId, ModelSelection, NodeId,
    OrchestrationV2DelegatedCompletionTaskDeliveryState as DeliveryState,
    OrchestrationV2DomainEvent as Event, OrchestrationV2RemoteTaskChild as RemoteChild,
    OrchestrationV2Subagent as Task, OrchestrationV2ThreadShell as Shell,
    OrchestrationV2TurnItemStatus as TaskState, OrchestratorMcpDelegateTaskInput,
    OrchestratorMcpDelegateTaskInputIsolation as Isolation,
    OrchestratorMcpDelegateTaskInputMode as Mode, OrchestratorMcpDelegateTaskResult,
    OrchestratorMcpDelegateTaskResultRemoteChild, OrchestratorMcpFailureCode as Code,
    OrchestratorMcpProviderCapability, OrchestratorMcpTarget, OrchestratorMcpThreadHandoffInput,
    OrchestratorMcpThreadSendInput, OrchestratorMcpThreadSendResult,
    OrchestratorMcpThreadSendResultDelivery as Delivery, Project, ProjectId, ProviderDriverKind,
    ProviderInstanceId, ProviderOptionSelections, RunId, ThreadId,
};
use vanish_core::model::{DispatchResult, ServerCommand};

use super::Answer;
use super::tasks::{RUNNING_NEXT, task_prompt, wait_limit, wire};
use super::threads::wait_time;
use crate::caller::Call;
use crate::catalog::Tool;
use crate::elsewhere::{MoveRequest, NoReply, Others, Question, Reply, Visitor};
use crate::error::Failure;
use crate::ids::{Keys, encoded, uuid};
use crate::links::thread_link;
use crate::modes::{
    asked_interaction, asked_runtime, resolve_interaction_mode, resolve_runtime_mode,
};
use crate::text::first_line;

const TARGET: &str = "environmentId";
/// The tool whose `environmentId` says where to go, not where to run.
const MOVE: &str = "vanish_thread_handoff";
const WAIT: &str = "vanish_thread_wait";
const LAUNCH: &str = "vanish_thread_launch";
/// A clone or a new worktree may take this long.
const WITHIN: Duration = Duration::from_mins(10);
/// A wait goes in pieces, so that a computer that fell asleep is noticed.
const WAIT_PIECE: Duration = Duration::from_mins(2);
const REPLY_WITHIN: Duration = Duration::from_secs(20);
const PROJECTS_A_PAGE: usize = 100;

/// Takes the computer a call names out of its arguments; `None` when it is this one.
pub(crate) fn target(
    here: &EnvironmentId,
    tool: &Tool,
    arguments: &mut Map<String, Value>,
) -> Result<Option<EnvironmentId>, Failure> {
    if tool.name == MOVE {
        return Ok(None);
    }
    let Some(asked) = arguments.shift_remove(TARGET) else {
        return Ok(None);
    };
    let asked = asked.as_str().map(str::trim).unwrap_or_default();
    // Some models fill in every argument.
    if asked.is_empty() || asked == here.as_str() {
        return Ok(None);
    }
    if tool.needs_chat() {
        return Err(Failure::invalid(
            "This action acts as the calling thread, which is here. Omit environmentId.",
        ));
    }
    EnvironmentId::new(asked)
        .map(Some)
        .map_err(|error| Failure::invalid(error.to_string()))
}

fn no_reply(there: &EnvironmentId, why: NoReply) -> Failure {
    match why {
        NoReply::Unknown => Failure::invalid(format!(
            "None of the user's computers has the id {there}. vanish_environment_links lists them."
        )),
        NoReply::Off(label) => Failure::new(
            Code::OrchestrationError,
            format!(
                "{label} does not answer now. It may be asleep, turned off or not connected. Nothing was done there."
            ),
        ),
        NoReply::Lost(label) => Failure::new(
            Code::OrchestrationError,
            format!(
                "{label} stopped answering. What was asked may have happened there: look before you repeat it."
            ),
        ),
        NoReply::Refused(message) => Failure::new(Code::OrchestrationError, message),
    }
}

fn decoded<T: DeserializeOwned>(value: Value) -> Result<T, Failure> {
    serde_json::from_value(value).map_err(|error| {
        tracing::warn!(%error, "another computer answered in an unknown form");
        Failure::new(
            Code::OrchestrationError,
            "The other computer runs a version of Vanish that answers differently. Update Vanish on both.",
        )
    })
}

/// The projects of the other computer that have the repository `key`.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ProjectPage {
    projects: Vec<Project>,
    next_cursor: Option<usize>,
}

fn repository_key(project: &Project) -> Option<&str> {
    let identity = project.repository_identity.as_ref()?.as_ref()?;
    Some(&identity.canonical_key)
}

#[derive(Deserialize)]
struct Capabilities {
    providers: Vec<OrchestratorMcpProviderCapability>,
}

/// What a launch there answers with.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Launched {
    thread_id: ThreadId,
    model_selection: ModelSelection,
    run_id: Option<RunId>,
}

/// The task a command wrote down, unless it was a repeated one.
fn recorded_task(result: &DispatchResult) -> Option<&Task> {
    result
        .stored_events
        .iter()
        .find_map(|stored| match &stored.event {
            Event::SubagentUpdated(event) => Some(&event.payload),
            _ => None,
        })
}

impl Call<'_> {
    fn others(&self) -> Result<&dyn Others, Failure> {
        self.mcp.host.others().ok_or_else(|| {
            Failure::denied(
                "This server cannot reach other computers. Leave out environmentId to work here.",
            )
        })
    }

    /// The calling chat, as the other computer is told of it. Only one that still works may
    /// change something there.
    async fn visitor(&self) -> Result<Visitor, Failure> {
        let caller = if self.tool.read_only {
            self.reads().await?
        } else {
            self.acts().await?
        };
        Ok(Visitor {
            environment_id: self.mcp.host.environment_id(),
            thread_id: caller.chat().map(|chat| chat.id.clone()),
            title: caller.chat().map(|chat| chat.title.clone()),
            runtime_mode: caller.runtime_mode,
            interaction_mode: caller.interaction_mode,
            namespace: self.mcp.tokens.namespace(&self.caller.asker),
            delegates: false,
        })
    }

    async fn ask(
        &self,
        there: &EnvironmentId,
        question: &Question,
        within: Duration,
    ) -> Result<Value, crate::error::ToolError> {
        let others = self.others()?;
        // One that is told apart by a key, or only reads, can be asked again.
        let repeats = question.arguments.contains_key("clientRequestId")
            || self
                .mcp
                .catalog
                .get(&question.tool)
                .is_some_and(|tool| tool.read_only);
        let mut reply = others.ask(there, question, within).await;
        if repeats && matches!(reply, Err(NoReply::Lost(_))) {
            reply = others.ask(there, question, within).await;
        }
        reply.map_or_else(|why| Err(no_reply(there, why).into()), Reply::into)
    }

    /// Runs the tool there.
    pub(crate) async fn run_there(
        &self,
        there: &EnvironmentId,
        mut arguments: Map<String, Value>,
    ) -> Answer {
        let from = self.visitor().await?;
        // A pending upload is on this computer.
        let uploads = arguments.get("attachments").and_then(Value::as_array);
        if uploads.is_some_and(|uploads| !uploads.is_empty()) {
            return Err(Failure::invalid(
                "A launch on another computer cannot carry attachments yet.",
            )
            .into());
        }
        let takes_key = self
            .tool
            .properties()
            .is_some_and(|all| all.contains_key("clientRequestId"));
        let own_key = arguments.contains_key("clientRequestId");
        // A list takes the key as a filter.
        if takes_key && !own_key && !self.tool.read_only {
            arguments.insert("clientRequestId".to_owned(), uuid().into());
        }
        if self.tool.name == WAIT {
            return self.wait_there(there, arguments, from).await;
        }
        let tool = self.tool.name.clone();
        let question = Question {
            tool,
            arguments,
            from,
        };
        let value = self.ask(there, &question, WITHIN).await?;
        if self.tool.name != "vanish_thread_send" || self.own_id().is_none() {
            return Ok(value);
        }
        let mut sent: OrchestratorMcpThreadSendResult = decoded(value)?;
        let input: OrchestratorMcpThreadSendInput = self.input(question.arguments)?;
        if let Some(task) = self.follow_up(there, &input, &sent, own_key).await? {
            sent.task_id = Some(task);
        }
        super::answer(sent)
    }

    async fn wait_there(
        &self,
        there: &EnvironmentId,
        mut arguments: Map<String, Value>,
        from: Visitor,
    ) -> Answer {
        let asked = arguments.get("timeoutMs").and_then(Value::as_f64);
        let until = Instant::now() + wait_time(asked)?;
        loop {
            let left = until.saturating_duration_since(Instant::now());
            let piece = left.min(WAIT_PIECE).max(Duration::from_millis(1));
            let millis = u64::try_from(piece.as_millis()).unwrap_or(u64::MAX);
            arguments.insert("timeoutMs".to_owned(), millis.into());
            let question = Question {
                tool: WAIT.to_owned(),
                arguments: arguments.clone(),
                from: from.clone(),
            };
            let waited = tokio::select! {
                waited = self.ask(there, &question, piece + REPLY_WITHIN) => waited?,
                () = self.caller.cancel.cancelled() => return Err(Failure::unavailable().into()),
            };
            let timed_out = waited.get("timedOut").and_then(Value::as_bool) == Some(true);
            if !timed_out || left <= WAIT_PIECE {
                return Ok(waited);
            }
        }
    }

    /// `vanish_environment_links`.
    pub(super) async fn list_computers(&self) -> Answer {
        self.reads().await?;
        Ok(json!({
            "environmentId": self.mcp.host.environment_id(),
            "links": self.others()?.list().await?,
            "notListed": "Not listed: Vanish does not run there, or it is signed in to another Tailscale account.",
        }))
    }

    /// `vanish_thread_handoff`: only asks. The user decides in the chat and may pick another
    /// computer.
    pub(super) async fn propose_move(&self, input: OrchestratorMcpThreadHandoffInput) -> Answer {
        self.live_chat().await?;
        let Some(origin) = self.caller.asker.chat() else {
            return Err(Failure::unavailable().into());
        };
        let environment_id = input.environment_id;
        let request = MoveRequest {
            environment_id: environment_id.clone(),
            project_id: input.project_id,
            continuation_prompt: input.continuation_prompt,
        };
        let label = self.others()?.propose_move(origin, request).await?;
        let to = label
            .as_ref()
            .map(|label| format!(" to {label}"))
            .unwrap_or_default();
        Ok(json!({
            "state": "proposed",
            "environmentId": environment_id,
            "label": label,
            "message": format!("The user was asked to confirm the move{to} in a card. End your turn: the thread moves if they accept and stays here if they decline. Do not ask again."),
        }))
    }

    /// The project there that has the repository of this chat's project.
    async fn project_there(
        &self,
        there: &EnvironmentId,
        from: &Visitor,
        parent: &Shell,
    ) -> Result<ProjectId, crate::error::ToolError> {
        let own = self.known_project(&parent.project_id).await?;
        let Some(key) = repository_key(&own) else {
            return Err(Failure::new(
                Code::TargetRequired,
                "Pass target.projectId: this thread's project has no repository to match there.",
            )
            .into());
        };
        let mut matches: Vec<Project> = Vec::new();
        let mut cursor = Some(0);
        while let Some(at) = cursor {
            let question = Question {
                tool: "vanish_project_list".to_owned(),
                arguments: json!({ "cursor": at, "limit": PROJECTS_A_PAGE })
                    .as_object()
                    .cloned()
                    .unwrap_or_default(),
                from: from.clone(),
            };
            let page: ProjectPage = decoded(self.ask(there, &question, WITHIN).await?)?;
            matches.extend(
                page.projects
                    .into_iter()
                    .filter(|own| repository_key(own) == Some(key)),
            );
            cursor = page.next_cursor.filter(|next| *next > at);
        }
        let message = match matches.as_slice() {
            [project] => return Ok(project.id.clone()),
            [] => format!(
                "No project there has this repository ({key}). Pass target.projectId; vanish_project_list with this environmentId lists them. To bring the repository there, use vanish_project_clone and then vanish_project_create with this environmentId."
            ),
            several => {
                let named: Vec<String> = several
                    .iter()
                    .map(|project| format!("{} ({})", project.title, project.id))
                    .collect();
                format!(
                    "Several projects there have this repository: {}. Pass target.projectId.",
                    named.join(", ")
                )
            }
        };
        Err(Failure::invalid(message).into())
    }

    /// The account there that does the task: the one that was named, or the first of the
    /// program that can, and of these the one with the id this chat uses here.
    async fn account_there(
        &self,
        there: &EnvironmentId,
        from: &Visitor,
        driver: &ProviderDriverKind,
        named: Option<&ProviderInstanceId>,
        own: &ProviderInstanceId,
    ) -> Result<ProviderInstanceId, crate::error::ToolError> {
        let question = Question {
            tool: "orchestrator_capabilities".to_owned(),
            arguments: Map::new(),
            from: from.clone(),
        };
        let Capabilities { providers } = decoded(self.ask(there, &question, WITHIN).await?)?;
        if let Some(named) = named {
            let known = providers
                .iter()
                .find(|account| account.provider_instance_id == *named);
            if let Some(known) = known.filter(|known| known.driver_kind != *driver) {
                return Err(Failure::invalid(format!(
                    "Provider instance {named} there uses driver {}, not {driver}.",
                    known.driver_kind
                ))
                .into());
            }
            return Ok(named.clone());
        }
        let mut able: Vec<ProviderInstanceId> = providers
            .into_iter()
            .filter(|account| account.driver_kind == *driver && account.can_run_child_task)
            .map(|account| account.provider_instance_id)
            .collect();
        let at = able.iter().position(|id| id == own).unwrap_or_default();
        if able.is_empty() {
            return Err(Failure::new(
                Code::ProviderUnavailable,
                format!("No instance of driver {driver} there can run a child task. orchestrator_capabilities with this environmentId lists its providers."),
            )
            .into());
        }
        Ok(able.swap_remove(at))
    }

    /// The account and model there. The same program goes on with the model of this chat.
    async fn model_there(
        &self,
        there: &EnvironmentId,
        from: &Visitor,
        parent: &Shell,
        target: &OrchestratorMcpTarget,
    ) -> Result<ModelSelection, crate::error::ToolError> {
        let inherited = &parent.model_selection;
        let own_driver = self.mcp.host.driver(&inherited.instance_id);
        let named = target.provider_instance_id.as_ref();
        let driver = target
            .driver_kind
            .as_ref()
            .or(own_driver.as_ref().filter(|_| named.is_none()));
        let instance_id = match (driver, named) {
            (Some(driver), named) => {
                self.account_there(there, from, driver, named, &inherited.instance_id)
                    .await?
            }
            (None, Some(named)) => named.clone(),
            (None, None) => inherited.instance_id.clone(),
        };
        let same = instance_id == inherited.instance_id
            || (driver.is_some() && driver == own_driver.as_ref());
        let model = target
            .model
            .clone()
            .or_else(|| same.then(|| inherited.model.clone()));
        let model = model.ok_or_else(|| {
            Failure::new(
                Code::TargetRequired,
                "Pass target.model from orchestrator_capabilities with this environmentId.",
            )
        })?;
        let options = target
            .options
            .as_ref()
            .map(|options| ProviderOptionSelections(options.0.clone()))
            .or_else(|| {
                inherited
                    .options
                    .clone()
                    .filter(|_| same && model == inherited.model)
            });
        Ok(ModelSelection {
            instance_id,
            model,
            options,
        })
    }

    /// `delegate_task` with `target.environmentId`: a chat there does the task, and this chat keeps
    /// it as its own.
    pub(super) async fn delegate_there(
        &self,
        there: &EnvironmentId,
        target: &OrchestratorMcpTarget,
        parent: &Shell,
        input: OrchestratorMcpDelegateTaskInput,
    ) -> Result<OrchestratorMcpDelegateTaskResult, crate::error::ToolError> {
        let owner = self
            .parent_run(
                parent,
                "Delegated tasks require an active run owned by this MCP provider session.",
            )
            .await?;
        let runtime_mode =
            resolve_runtime_mode(parent.runtime_mode, asked_runtime(input.runtime_mode), None)?;
        let interaction_mode = resolve_interaction_mode(
            parent.interaction_mode,
            asked_interaction(input.interaction_mode),
        )?;
        let mut from = self.visitor().await?;
        let selection = self.model_there(there, &from, parent, target).await?;
        let project_id = match &target.project_id {
            Some(project) => project.clone(),
            None => self.project_there(there, &from, parent).await?,
        };
        let label = self.label_of(there).await?;
        let keys = self.keys(input.client_request_id.as_deref());
        let own_title = first_line(input.title.as_deref()).map(str::to_owned);
        let title = own_title.clone().unwrap_or_else(|| parent.title.clone());
        let task = task_prompt(input.task, input.role);
        // A worktree there starts at the default branch of its remote: the commits of this
        // computer are not there.
        let workspace = if input.isolation == Some(Isolation::Worktree) {
            json!({ "type": "worktree", "startFromOrigin": true })
        } else {
            json!({ "type": "root" })
        };
        let launch = json!({
            "projectId": project_id,
            "title": title,
            "modelSelection": selection,
            "runtimeMode": runtime_mode,
            "interactionMode": interaction_mode,
            "workspaceStrategy": workspace,
            "message": task,
            "clientRequestId": format!("delegate:{}:{}", parent.id, keys.key),
        });
        from.delegates = true;
        let question = Question {
            tool: LAUNCH.to_owned(),
            arguments: launch.as_object().cloned().unwrap_or_default(),
            from: from.clone(),
        };
        let launched: Launched = decoded(self.ask(there, &question, WITHIN).await?)?;
        let child = RemoteChild {
            environment_id: there.clone(),
            thread_id: launched.thread_id.clone(),
            label,
            title: Some(title),
            run_id: launched.run_id,
            stopped_there: None,
            stop_count: None,
        };
        let waits = input.mode == Some(Mode::Wait);
        let command = ServerCommand::DelegatedTaskRemoteRequest {
            command_id: keys.command("remote-delegate")?,
            parent_thread_id: parent.id.clone(),
            parent_run_id: owner.run.id,
            parent_node_id: owner.node,
            task,
            title: own_title,
            driver: ProviderDriverKind::new("remote").map_err(|error| Failure::internal(&error))?,
            model_selection: Box::new(launched.model_selection),
            remote_child: Box::new(child),
            completion_wake: Some(if waits { "settled_only" } else { "always" }.to_owned()),
            queued: None,
        };
        let recorded = match self.mcp.threads.dispatch(command).await {
            Ok(recorded) => recorded,
            Err(error) => {
                tracing::warn!(%error, thread = %parent.id, "a task on another computer was not recorded");
                // Nobody here would follow it.
                let mut stop = Map::new();
                stop.insert("threadId".to_owned(), json!(launched.thread_id));
                let tool = "vanish_thread_interrupt".to_owned();
                let question = Question {
                    tool,
                    arguments: stop,
                    from,
                };
                if let Err(error) = self.ask(there, &question, REPLY_WITHIN).await {
                    tracing::warn!(%error, "it could not be stopped there");
                }
                return Err(Failure::new(
                    Code::OrchestrationError,
                    "Unable to record the delegated task.",
                )
                .into());
            }
        };
        let id = match recorded_task(&recorded) {
            Some(task) => Some(task.id.clone()),
            None => self.task_there(there, &launched.thread_id, None).await?,
        };
        let id = id.ok_or_else(|| {
            Failure::new(
                Code::OrchestrationError,
                "The delegated task was not recorded.",
            )
        })?;
        let mut timed_out = false;
        if waits {
            timed_out = self.wait_task_there(&id, &keys, input.timeout_ms).await?;
        }
        Ok(self.show_task_there(&id, timed_out).await?)
    }

    /// Waits for the result of a task there, and has a later one wake this chat. Whether the time
    /// ran out.
    async fn wait_task_there(
        &self,
        id: &NodeId,
        keys: &Keys,
        timeout_ms: Option<f64>,
    ) -> Result<bool, Failure> {
        let waited = tokio::select! {
            waited = self.mcp.threads.wait_remote_task(id, wait_limit(timeout_ms)) => Some(waited),
            () = self.caller.cancel.cancelled() => None,
        };
        if let Some(Ok(false)) = waited {
            return Ok(false);
        }
        self.wake_later(id, keys).await?;
        match waited {
            // The client is gone: the result must not count as read.
            None => Err(Failure::unavailable()),
            Some(waited) => Ok(waited?),
        }
    }

    async fn label_of(&self, there: &EnvironmentId) -> Result<String, Failure> {
        let known = self.others()?.list().await?;
        let found = known.into_iter().find(|one| one.environment_id == *there);
        Ok(found.map_or_else(|| there.to_string(), |one| one.label))
    }

    /// The task of this chat that works in `thread` there, of one run of it when that is given.
    async fn task_there(
        &self,
        there: &EnvironmentId,
        thread: &ThreadId,
        run: Option<&RunId>,
    ) -> Result<Option<NodeId>, Failure> {
        let tasks = self.remote_tasks(there, thread).await?;
        let found = tasks.into_iter().find(|task| {
            let of = task
                .remote_child
                .as_ref()
                .and_then(|child| child.run_id.as_ref());
            run.is_none() || of == run
        });
        Ok(found.map(|task| task.id))
    }

    async fn remote_tasks(
        &self,
        there: &EnvironmentId,
        thread: &ThreadId,
    ) -> Result<Vec<Task>, Failure> {
        let (own, there, thread) = (self.thread_id()?.clone(), there.clone(), thread.clone());
        self.read(move |conn| {
            let mut tasks = vanish_core::decide::View::new(conn)
                .subagents(&own)?
                .to_vec();
            tasks.retain(|task| {
                task.remote_child
                    .as_ref()
                    .is_some_and(|child| child.environment_id == there && child.thread_id == thread)
            });
            Ok(tasks)
        })
        .await
    }

    /// A message to the finished chat of an own task there makes a new task, so that its answer
    /// comes back like the first.
    async fn follow_up(
        &self,
        there: &EnvironmentId,
        input: &OrchestratorMcpThreadSendInput,
        sent: &OrchestratorMcpThreadSendResult,
        own_key: bool,
    ) -> Result<Option<NodeId>, Failure> {
        if !matches!(sent.delivery, Delivery::Started | Delivery::Queued) {
            return Ok(None);
        }
        let tasks = self.remote_tasks(there, &sent.thread_id).await?;
        let Some(done) = tasks.into_iter().find(|task| task.result.is_some()) else {
            return Ok(None);
        };
        let (Some(child), Some(model)) = (done.remote_child, done.model) else {
            return Ok(None);
        };
        let parent = self.chat().await?;
        let Ok(owner) = self.parent_run(&parent, "").await else {
            return Ok(None);
        };
        // The id of the message there is the send's, so a repeated send is written down once.
        let command = CommandId::new(format!(
            "command:remote-followup:{}:{}:{}",
            encoded(parent.id.as_str()),
            encoded(there.as_str()),
            encoded(sent.message_id.as_str()),
        ));
        let command = ServerCommand::DelegatedTaskRemoteRequest {
            command_id: command.map_err(|error| Failure::internal(&error))?,
            parent_thread_id: parent.id,
            parent_run_id: owner.run.id,
            parent_node_id: owner.node,
            task: input.message.clone(),
            title: done.title,
            driver: done.driver,
            model_selection: Box::new(ModelSelection {
                instance_id: done.provider_instance_id,
                model,
                options: None,
            }),
            remote_child: Box::new(RemoteChild {
                run_id: Some(sent.run_id.clone()),
                stopped_there: None,
                stop_count: None,
                ..child
            }),
            completion_wake: Some("always".to_owned()),
            queued: (sent.delivery == Delivery::Queued).then_some(true),
        };
        match self.mcp.threads.dispatch(command).await {
            Ok(recorded) => match recorded_task(&recorded) {
                Some(task) => Ok(Some(task.id.clone())),
                None => {
                    self.task_there(there, &sent.thread_id, Some(&sent.run_id))
                        .await
                }
            },
            Err(error) => {
                tracing::warn!(%error, "a follow-up on another computer was not recorded");
                Err(Failure::new(
                    Code::OrchestrationError,
                    if own_key {
                        "The message was sent, but its task was not recorded; send it again with the same clientRequestId to record it."
                    } else {
                        "The message was sent, but its task was not recorded; read the thread for its answer instead of sending it again."
                    },
                ))
            }
        }
    }

    /// A task of this chat that a chat on another computer works on.
    pub(super) async fn remote_task(&self, id: &NodeId) -> Result<Option<Task>, Failure> {
        let (own, id) = (self.thread_id()?.clone(), id.clone());
        self.read(move |conn| {
            let task = vanish_core::decide::View::new(conn).subagent(&id)?;
            Ok(task.filter(|task| task.thread_id == own && task.remote_child.is_some()))
        })
        .await
    }

    /// The task as its row here has it: who follows it writes down the result once the chat
    /// there ends. Its questions come as messages of their own.
    pub(super) async fn show_task_there(
        &self,
        id: &NodeId,
        timed_out: bool,
    ) -> Result<OrchestratorMcpDelegateTaskResult, Failure> {
        let task = self.remote_task(id).await?;
        let task = task.ok_or_else(|| {
            Failure::new(
                Code::OrchestrationError,
                "The delegated task was not recorded.",
            )
        })?;
        let ended = task.result.is_some();
        let status = match task.status {
            _ if !ended => "running",
            TaskState::Failed => "failed",
            TaskState::Cancelled => "cancelled",
            TaskState::Interrupted => "interrupted",
            _ => "completed",
        };
        let is_new =
            task.completion_delivery
                .as_ref()
                .is_none_or(|delivery| match delivery.state {
                    DeliveryState::Acknowledged => false,
                    // It was told as part of another answer of that chat.
                    DeliveryState::Disposed => delivery.shared_remote_result.is_some(),
                    _ => true,
                });
        if ended && is_new {
            self.acknowledge(&task.id, "task-status-acknowledge")
                .await?;
        }
        let child = task.remote_child.ok_or_else(Failure::unavailable)?;
        let title = child.title.as_deref().unwrap_or(&child.label);
        Ok(OrchestratorMcpDelegateTaskResult {
            link: Some(thread_link(&child.environment_id, &child.thread_id, title)),
            remote_child: Some(OrchestratorMcpDelegateTaskResultRemoteChild {
                environment_id: child.environment_id,
                thread_id: child.thread_id,
                label: child.label,
            }),
            child_node_id: task.id.clone(),
            task_id: task.id,
            child_thread_id: None,
            child_run_id: None,
            status: wire(status)?,
            work_state: wire(if ended { "result_available" } else { "working" })?,
            has_pending_child_runs: false,
            latest_terminal_run_id: None,
            latest_terminal_status: if ended { Some(wire(status)?) } else { None },
            latest_terminal_summary: None,
            latest_terminal_result_context_transfer_id: None,
            provider_instance_id: task.provider_instance_id,
            model: task.model,
            executed_model: Some(task.executed_model),
            options: Some(
                task.model_selection
                    .and_then(|selection| selection.options)
                    .map(|options| options.0)
                    .unwrap_or_default(),
            ),
            summary: task.result,
            result_context_transfer_id: None,
            has_pending_question: false,
            pending_approval: None,
            wait_timed_out: timed_out,
            next: (!ended).then(|| RUNNING_NEXT.to_owned()),
        })
    }

    pub(super) async fn cancel_there(
        &self,
        task: &Task,
        reason: Option<&str>,
    ) -> Result<(), Failure> {
        self.others()?.cancel(task, reason.map(str::to_owned)).await
    }
}
