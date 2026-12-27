//! Claude's subagents and workflows: the card in the parent's timeline and the child thread
//! with what they say and run. A task outlives the turn that started it.

use indexmap::IndexMap;
use serde_json::json;
use vanish_claude::event::{Channel, Status, Subagent, ToolCall};
use vanish_claude::workflow::{AgentState, Workflow};
use vanish_contracts::{
    DateTimeUtc, ModelSelection, NodeId, OrchestrationV2AppThread, OrchestrationV2ExecutionNode,
    OrchestrationV2ExecutionNodeKind, OrchestrationV2LatestVisibleMessageSummaryRole,
    OrchestrationV2NativeRefStrength, OrchestrationV2SubagentWorkflow,
    OrchestrationV2TurnItemStatus, OrchestrationV2WorkflowAgent, OrchestrationV2WorkflowAgentState,
    OrchestrationV2WorkflowPhase, OrchestrationV2WorkflowRunHandles, ProviderDriverKind,
    ProviderInstanceId, ProviderOptionSelection, ProviderOptionSelectionValue, ThreadId,
};

use super::tools;
use crate::ids;
use crate::model::Update;
use crate::sessions::bridge::{
    ChildMessage, ChildOrdinals, ChildThread, ItemBase, ItemPositions, NativeSubagent, Position,
    SubagentCard, TurnScope, child_message, child_thread, is_active, item_update, node_status,
    strong_ref, subagent_title, turn_item,
};

/// What a subagent's records take from the turn that starts it.
pub(super) struct Parent<'a> {
    pub scope: &'a TurnScope,
    pub positions: &'a mut ItemPositions,
    pub app_thread: &'a OrchestrationV2AppThread,
    pub instance_id: &'a ProviderInstanceId,
    pub model_selection: &'a ModelSelection,
}

struct Task {
    card: SubagentCard,
    /// The `Agent` call that launched it last.
    tool_id: Option<String>,
    status: Status,
    /// It stopped and goes on when its own background work ends.
    waits: bool,
    /// The bridge ended it; the program may not know yet.
    stopped: bool,
    /// Times it was resumed.
    resumes: u32,
    ordinals: ChildOrdinals,
    positions: IndexMap<String, Position>,
    open_tools: IndexMap<String, ToolCall>,
}

impl Task {
    fn child_thread_id(&self) -> ThreadId {
        self.card
            .task
            .child_thread_id
            .clone()
            .unwrap_or_else(|| self.card.task.thread_id.clone())
    }

    fn position(&mut self, key: &str, now: DateTimeUtc) -> Position {
        if let Some(position) = self.positions.get(key) {
            return *position;
        }
        let position = Position {
            ordinal: self.ordinals.next(),
            started_at: now,
        };
        self.positions.insert(key.to_owned(), position);
        position
    }

    /// A node of the child thread, under its root.
    fn node(
        &self,
        id: NodeId,
        kind: OrchestrationV2ExecutionNodeKind,
        status: OrchestrationV2TurnItemStatus,
        native_id: &str,
        started_at: DateTimeUtc,
        now: DateTimeUtc,
    ) -> Update {
        Update::NodeUpdated {
            driver: self.card.task.driver.clone(),
            node: Box::new(OrchestrationV2ExecutionNode {
                id,
                thread_id: self.child_thread_id(),
                run_id: None,
                parent_node_id: Some(self.card.child_root_node_id.clone()),
                root_node_id: self.card.child_root_node_id.clone(),
                kind,
                status: node_status(status),
                counts_for_run: false,
                provider_thread_id: None,
                provider_turn_id: None,
                native_item_ref: Some(strong_ref(&self.card.task.driver, native_id)),
                runtime_request_id: None,
                checkpoint_scope_id: None,
                started_at: Some(started_at),
                completed_at: (!is_active(status)).then_some(now),
            }),
        }
    }

    fn base(
        &self,
        native_id: &str,
        node_id: NodeId,
        status: OrchestrationV2TurnItemStatus,
        position: Position,
        now: DateTimeUtc,
    ) -> ItemBase {
        let driver = &self.card.task.driver;
        ItemBase {
            id: ids::turn_item_from_provider_item(driver, native_id),
            thread_id: self.child_thread_id(),
            run_id: None,
            node_id: Some(node_id),
            provider_thread_id: None,
            provider_turn_id: None,
            native_item_ref: Some(strong_ref(driver, native_id)),
            parent_item_id: None,
            ordinal: position.ordinal,
            status,
            title: None,
            started_at: Some(position.started_at),
            completed_at: (!is_active(status)).then_some(now),
            updated_at: now,
            tool_non_execution_kind: None,
            tool_surface: None,
            tool_icon: None,
            tool_source: None,
        }
    }

    fn tool(&mut self, call: &ToolCall, now: DateTimeUtc, out: &mut Vec<Update>) {
        let position = self.position(&call.id, now);
        let status = tools::item_status(call.status);
        let node_id = ids::node_from_provider_item(&self.card.task.driver, &call.id);
        out.push(self.node(
            node_id.clone(),
            OrchestrationV2ExecutionNodeKind::ToolCall,
            status,
            &call.id,
            position.started_at,
            now,
        ));
        let base = self.base(&call.id, node_id, status, position, now);
        out.push(item_update(&self.card.task.driver, tools::item(call, base)));
    }

    fn end_tools(&mut self, status: Status, now: DateTimeUtc, out: &mut Vec<Update>) {
        let status = match status {
            Status::Cancelled | Status::Interrupted => Status::Interrupted,
            _ => Status::Failed,
        };
        for (_, mut call) in std::mem::take(&mut self.open_tools) {
            call.status = status;
            self.tool(&call, now, out);
        }
    }

    fn message(
        &mut self,
        native_id: &str,
        role: OrchestrationV2LatestVisibleMessageSummaryRole,
        text: &str,
        sender: Option<&ThreadId>,
        now: DateTimeUtc,
        out: &mut Vec<Update>,
    ) {
        let position = self.position(native_id, now);
        let thread_id = self.child_thread_id();
        let driver = self.card.task.driver.clone();
        out.extend(child_message(
            &driver,
            ChildMessage {
                thread_id: &thread_id,
                root_node_id: &self.card.child_root_node_id,
                provider_thread_id: None,
                provider_turn_id: None,
                native_item_id: native_id,
                native_item_ref: Some(strong_ref(&driver, native_id)),
                sender_thread_id: sender,
                workflow_script: self.card.task.workflow.as_ref().map(|_| true),
                role,
                text,
                ordinal: position.ordinal,
            },
            position.started_at,
        ));
    }

    fn publish(&self, out: &mut Vec<Update>) {
        out.push(self.card.task_update());
        out.push(self.card.item_update());
    }
}

fn workflow(value: &Workflow) -> OrchestrationV2SubagentWorkflow {
    OrchestrationV2SubagentWorkflow {
        name: value.name.clone(),
        run_handles: value
            .run_handles
            .as_ref()
            .map(|handles| OrchestrationV2WorkflowRunHandles {
                run_id: handles.run_id.clone(),
                transcript_dir: handles.transcript_dir.clone(),
                script_path: handles.script_path.clone(),
            }),
        phases: value
            .phases
            .iter()
            .map(|phase| OrchestrationV2WorkflowPhase {
                index: phase.index,
                title: phase.title.clone(),
            })
            .collect(),
        agents: value
            .agents
            .iter()
            .map(|agent| OrchestrationV2WorkflowAgent {
                index: agent.index,
                label: agent.label.clone(),
                agent_id: agent.agent_id.clone(),
                child_thread_id: None,
                state: match agent.state {
                    AgentState::Queued => OrchestrationV2WorkflowAgentState::Queued,
                    AgentState::Running => OrchestrationV2WorkflowAgentState::Running,
                    AgentState::Completed => OrchestrationV2WorkflowAgentState::Completed,
                    AgentState::Failed => OrchestrationV2WorkflowAgentState::Failed,
                },
                stopped: agent.stopped.then_some(true),
                cached: agent.cached.then_some(true),
                phase_index: agent.phase_index,
                phase_title: agent.phase_title.clone(),
                model: agent.model.clone(),
                effort: None,
                attempt: agent.attempt,
                total_tokens: agent.total_tokens,
                tool_calls: agent.tool_calls,
                duration_ms: agent.duration_ms,
                queued_at: agent.queued_at,
                started_at: agent.started_at,
                completed_at: agent.completed_at,
                prompt: agent.prompt.clone(),
                result: agent.result.clone(),
            })
            .collect(),
        total_tokens: value.total_tokens,
        tool_calls: value.tool_calls,
        duration_ms: value.duration_ms,
    }
}

fn selection(
    parent: &Parent<'_>,
    model: Option<&str>,
    effort: Option<&str>,
) -> Option<ModelSelection> {
    let mut value = json!({
        "instanceId": parent.instance_id,
        "model": model.unwrap_or(&parent.model_selection.model),
    });
    if let Some(effort) = effort {
        value["options"] = json!([{ "id": "effort", "value": effort }]);
    }
    serde_json::from_value(value).ok()
}

fn set_effort(selection: &mut ModelSelection, effort: &str) {
    let options = selection.options.get_or_insert_with(Default::default);
    options.0.retain(|option| option.id != "effort");
    options.0.push(ProviderOptionSelection {
        id: "effort".to_owned(),
        value: ProviderOptionSelectionValue::Text(effort.to_owned()),
    });
}

#[derive(Default)]
pub(super) struct Subagents {
    tasks: IndexMap<String, Task>,
}

impl Subagents {
    /// A task that started or changed. A new one needs the turn that starts it.
    pub(super) fn update(
        &mut self,
        subagent: &Subagent,
        parent: Option<Parent<'_>>,
        now: DateTimeUtc,
        out: &mut Vec<Update>,
    ) {
        if !self.tasks.contains_key(&subagent.task_id) {
            if let (Some(parent), Status::Running) = (parent, subagent.status) {
                self.create(subagent, parent, now, out);
            }
            return;
        }
        let owner = self.owner(subagent);
        let Some(task) = self.tasks.get_mut(&subagent.task_id) else {
            return;
        };
        // The program runs a finished task again only when it is resumed.
        let prompted = subagent
            .prompt
            .as_ref()
            .is_some_and(|prompt| *prompt != task.card.task.prompt);
        let relaunched = subagent.status == Status::Running
            && (subagent.tool_id.is_some() && subagent.tool_id != task.tool_id
                || task.status != Status::Running && (!task.stopped || prompted));
        if task.status != Status::Running && subagent.status == Status::Running && !relaunched {
            return;
        }
        let lifecycle = task.status != subagent.status || relaunched;
        let before = task.card.task.clone();
        task.status = subagent.status;
        if let Some(model) = &subagent.model {
            task.card.task.model = Some(model.clone());
        }
        let waited = std::mem::replace(&mut task.waits, subagent.waits);
        if waited || subagent.progress.is_some() {
            task.card.task.progress.clone_from(&subagent.progress);
        }
        if let Some(result) = &subagent.result {
            task.card.task.result = Some(result.clone());
        }
        if subagent.kind.is_some() {
            task.card.task.agent_type.clone_from(&subagent.kind);
        }
        // Its transcript tells the effort only after its first reply.
        if let (Some(effort), Some(selection)) =
            (&subagent.effort, &mut task.card.task.model_selection)
        {
            set_effort(selection, effort);
        }
        task.card.task.total_tokens = subagent.total_tokens;
        task.card.task.tool_calls = subagent.tool_calls;
        if let Some(found) = &subagent.workflow {
            task.card.task.workflow = Some(workflow(found));
        }
        if let Some(node) = owner {
            task.card.task.parent_node_id = node;
        }
        if relaunched {
            task.stopped = false;
            task.resumes += 1;
            task.tool_id.clone_from(&subagent.tool_id);
            task.card.task.result.clone_from(&subagent.result);
            task.card.task.progress.clone_from(&subagent.progress);
            if let Some(prompt) = &subagent.prompt {
                task.card.task.prompt.clone_from(prompt);
            }
            task.card.task.started_at = Some(now);
            task.card.task.completed_at = None;
            // It reports to the run that resumed it.
            if let Some(parent) = parent {
                task.card.task.run_id.clone_from(&parent.scope.run_id);
                task.card.provider_turn_id = parent.scope.provider_turn_id.clone();
                task.card.root_node_id = parent.scope.root_node_id.clone();
                task.card.turn_item_ordinal = parent
                    .positions
                    .get(&format!("task:{}:subagent", subagent.task_id), now)
                    .ordinal;
            }
            if let Some(prompt) = &subagent.prompt {
                let native = format!("task:{}:prompt:{}", subagent.task_id, task.resumes);
                let sender = task.card.task.thread_id.clone();
                task.message(
                    &native,
                    OrchestrationV2LatestVisibleMessageSummaryRole::User,
                    prompt,
                    Some(&sender),
                    now,
                    out,
                );
            }
        }
        task.card
            .set_status(tools::item_status(subagent.status), now);
        if subagent.status != Status::Running {
            task.end_tools(subagent.status, now, out);
        }
        task.card.task.updated_at = before.updated_at;
        if task.card.task == before && !lifecycle {
            return;
        }
        task.card.task.updated_at = now;
        if lifecycle {
            out.push(task.card.node_update());
        }
        task.publish(out);
        if lifecycle {
            out.extend(task.card.child_root_update());
        }
    }

    /// The node of the subagent that launched this one.
    fn owner(&self, subagent: &Subagent) -> Option<NodeId> {
        let parent = subagent.parent_tool_id.as_deref()?;
        self.node_of(parent)
    }

    fn create(
        &mut self,
        subagent: &Subagent,
        parent: Parent<'_>,
        now: DateTimeUtc,
        out: &mut Vec<Update>,
    ) {
        let driver: &ProviderDriverKind = &parent.scope.driver;
        let id = &subagent.task_id;
        let native = |suffix: &str| format!("task:{id}{suffix}");
        let node_id = ids::node_from_provider_item(driver, &native(""));
        let child_root = ids::node_from_provider_item(driver, &native(":thread-root"));
        let child_thread_id = ids::subagent_thread(
            driver,
            Some(parent.instance_id),
            &format!("{}:{id}", parent.scope.provider_thread_id.as_str()),
        );
        let prompt = subagent.prompt.clone().unwrap_or_default();
        let title = match &subagent.workflow {
            Some(found) => found
                .name
                .as_ref()
                .map(|name| format!("Workflow · {name}"))
                .or_else(|| Some(subagent.title.clone())),
            None => Some(subagent.title.clone()),
        };
        let ordinal = self.tasks.len() as u64 + 1;
        let thread_title =
            subagent_title(&parent.app_thread.title, title.as_deref(), &prompt, ordinal);
        let model_selection = selection(
            &parent,
            subagent.model.as_deref(),
            subagent.effort.as_deref(),
        );
        let card_item = native(":subagent");
        let position = parent.positions.get(&card_item, now);
        let mut card = SubagentCard::new(
            parent.scope,
            NativeSubagent {
                provider_instance_id: parent.instance_id.clone(),
                native_task_id: id,
                child_thread_id: child_thread_id.clone(),
                child_provider_thread_id: None,
                node_id,
                child_root_node_id: child_root,
                prompt: prompt.clone(),
                title: title.filter(|title| !title.is_empty()),
                model: subagent.model.clone(),
                model_selection: model_selection.clone(),
            },
            ids::turn_item_from_provider_item(driver, &card_item),
            position.ordinal,
            now,
        );
        if let Some(node) = self.owner(subagent) {
            card.task.parent_node_id = node;
        }
        card.task.progress.clone_from(&subagent.progress);
        card.task.agent_type.clone_from(&subagent.kind);
        card.task.total_tokens = subagent.total_tokens;
        card.task.tool_calls = subagent.tool_calls;
        card.task.workflow = subagent.workflow.as_ref().map(workflow);

        out.push(Update::AppThreadCreated {
            driver: driver.clone(),
            app_thread: Box::new(child_thread(
                parent.app_thread,
                ChildThread {
                    id: child_thread_id,
                    parent_node_id: card.task.id.clone(),
                    active_provider_thread_id: None,
                    provider_instance_id: parent.instance_id.clone(),
                    model_selection: model_selection
                        .unwrap_or_else(|| parent.model_selection.clone()),
                    title: thread_title,
                },
                now,
            )),
            create_only: None,
        });
        let sender = parent.scope.thread_id.clone();
        let mut task = Task {
            card,
            tool_id: subagent.tool_id.clone(),
            status: Status::Running,
            waits: false,
            stopped: false,
            resumes: 0,
            ordinals: ChildOrdinals::default(),
            positions: IndexMap::new(),
            open_tools: IndexMap::new(),
        };
        out.push(task.card.node_update());
        out.push(task.card.task_update());
        out.extend(task.card.child_root_update());
        if !prompt.is_empty() {
            task.message(
                &native(":prompt"),
                OrchestrationV2LatestVisibleMessageSummaryRole::User,
                &prompt,
                Some(&sender),
                now,
                out,
            );
        }
        out.push(task.card.item_update());
        self.tasks.insert(id.clone(), task);
    }

    fn by_tool(&mut self, tool_id: &str) -> Option<&mut Task> {
        self.tasks
            .values_mut()
            .find(|task| task.tool_id.as_deref() == Some(tool_id))
    }

    /// The node of the task that `tool_id` launched.
    pub(super) fn node_of(&self, tool_id: &str) -> Option<NodeId> {
        self.tasks
            .values()
            .find(|task| task.tool_id.as_deref() == Some(tool_id))
            .map(|task| task.card.task.id.clone())
    }

    /// The child thread, root node and title of the task `agent_id`.
    pub(super) fn asking(&self, agent_id: &str) -> Option<(ThreadId, NodeId, Option<String>)> {
        let task = self.tasks.get(agent_id)?;
        Some((
            task.child_thread_id(),
            task.card.task.id.clone(),
            task.card.task.title.clone(),
        ))
    }

    pub(super) fn child_tool(&mut self, call: &ToolCall, now: DateTimeUtc, out: &mut Vec<Update>) {
        let Some(task) = call.parent.as_deref().and_then(|p| self.by_tool(p)) else {
            return;
        };
        if call.status == Status::Running {
            task.open_tools.insert(call.id.clone(), call.clone());
        } else {
            task.open_tools.shift_remove(&call.id);
        }
        task.tool(call, now, out);
    }

    /// Text or thinking of a subagent: `id` ends in `:result` for its report.
    pub(super) fn child_block(
        &mut self,
        parent: &str,
        id: &str,
        channel: Channel,
        text: &str,
        now: DateTimeUtc,
        out: &mut Vec<Update>,
    ) {
        let Some(task) = self.by_tool(parent) else {
            return;
        };
        let native = if id.ends_with(":result") {
            format!("task:{id}")
        } else {
            id.to_owned()
        };
        if channel == Channel::Text {
            task.message(
                &native,
                OrchestrationV2LatestVisibleMessageSummaryRole::Assistant,
                text,
                None,
                now,
                out,
            );
            return;
        }
        let position = task.position(&native, now);
        let status = OrchestrationV2TurnItemStatus::Completed;
        let node_id = ids::node_from_provider_item(&task.card.task.driver, &native);
        out.push(task.node(
            node_id.clone(),
            OrchestrationV2ExecutionNodeKind::Reasoning,
            status,
            &native,
            position.started_at,
            now,
        ));
        let mut base = task.base(&native, node_id, status, position, now);
        base.title = Some("Thinking".to_owned());
        if let Some(native) = &mut base.native_item_ref {
            native.strength = OrchestrationV2NativeRefStrength::Strong;
        }
        let reasoning = turn_item!(base, Reasoning(OrchestrationV2TurnItemReasoning) {
            text: text.to_owned(),
            text_omitted: None,
            streaming: false,
        });
        out.push(item_update(&task.card.task.driver, reasoning));
    }

    /// Whether the program has let `task_id` go on and not said yet that it stopped.
    pub(super) fn is_working(&self, task_id: &str) -> bool {
        self.tasks
            .get(task_id)
            .is_some_and(|task| task.status == Status::Running && !task.waits)
    }

    pub(super) fn has_running(&self) -> bool {
        self.tasks
            .values()
            .any(|task| task.status == Status::Running)
    }

    /// The ids of the running tasks `filter` keeps.
    pub(super) fn running(
        &self,
        filter: impl Fn(Option<&vanish_contracts::RunId>, bool) -> bool,
    ) -> Vec<String> {
        self.tasks
            .iter()
            .filter(|(_, task)| {
                task.status == Status::Running
                    && filter(
                        task.card.task.run_id.as_ref(),
                        task.card.task.workflow.is_some(),
                    )
            })
            .map(|(id, _)| id.clone())
            .collect()
    }

    /// Ends `task_id` without a report of the program: it was stopped or its process is gone.
    pub(super) fn end(
        &mut self,
        task_id: &str,
        status: Status,
        now: DateTimeUtc,
        out: &mut Vec<Update>,
    ) {
        let Some(task) = self.tasks.get_mut(task_id) else {
            return;
        };
        if task.status != Status::Running {
            return;
        }
        task.status = status;
        task.stopped = true;
        task.end_tools(status, now, out);
        task.card.set_status(tools::item_status(status), now);
        out.push(task.card.node_update());
        task.publish(out);
        out.extend(task.card.child_root_update());
    }

    pub(super) fn started_at(&self, task_id: &str) -> Option<DateTimeUtc> {
        self.tasks.get(task_id)?.card.task.started_at
    }

    /// How a task ended, for who stopped it.
    pub(super) fn outcome(
        &self,
        task_id: &str,
    ) -> Option<(Status, Option<DateTimeUtc>, Option<String>)> {
        let task = self.tasks.get(task_id)?;
        Some((
            task.status,
            task.card.task.completed_at,
            task.card.task.result.clone(),
        ))
    }
}
