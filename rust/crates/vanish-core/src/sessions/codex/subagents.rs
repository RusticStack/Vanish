//! Codex's own subagents: each child native thread gets an app thread, a card in its parent's
//! turn and turns of its own.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use indexmap::IndexMap;
use serde_json::{Value, json};
use vanish_contracts::{
    DateTimeUtc, ModelSelection, MonitorNotificationSourcePullRequestSectionOutcome as Outcome,
    OrchestrationV2AppThread, OrchestrationV2ExecutionNodeKind as NodeKind,
    OrchestrationV2LatestVisibleMessageSummaryRole as Role, OrchestrationV2ProviderThread,
    OrchestrationV2ProviderTurnStatus as TurnStatus, OrchestrationV2TurnItemStatus as Status,
};

use super::items::str_of;
use super::state::{Job, State};
use super::turns::{Phase, Turn, item_status};
use crate::ids;
use crate::model::{ContinuationRequest, Update};
use crate::sessions::bridge::{
    ChildMessage, ChildThread, NativeSubagent, SubagentCard, TurnScope, child_message,
    child_thread, is_active, node_status, strong_ref, subagent_title,
};
use crate::sessions::notification::{Report, Work, background_work};

/// What a child native thread is.
pub(super) struct Child {
    pub session: u64,
    /// The native turn of the parent it currently belongs to.
    pub parent_turn: String,
    pub parent_native_thread: String,
    provider_thread: OrchestrationV2ProviderThread,
    app_thread: Arc<OrchestrationV2AppThread>,
    card: SubagentCard,
    turns: HashSet<String>,
    last_ordinal: u64,
    /// Turn starts wait for the ordinals of the turns stored before this session.
    loading: bool,
    waiting: Vec<(String, DateTimeUtc)>,
}

/// The model and options Codex reports for a child thread.
#[derive(Debug, Clone, PartialEq)]
struct Selection {
    model: String,
    effort: Option<String>,
    tier: Option<String>,
}

#[derive(Default)]
pub(super) struct Subagents {
    children: IndexMap<String, Child>,
    /// Turns that started before their thread was known to be a child.
    pending: HashMap<String, Vec<(String, DateTimeUtc)>>,
    selections: HashMap<String, Selection>,
    /// Threads Codex moved to another model than the one their settings name.
    pub(super) rerouted: HashSet<String>,
}

/// Turn starts kept for threads not yet known as children.
const MAX_PENDING_THREADS: usize = 64;

impl Subagents {
    pub(super) fn knows(&self, thread_id: &str) -> bool {
        self.children.contains_key(thread_id)
    }

    /// Whether a subagent of the session is still running.
    pub(super) fn has_running(&self, token: u64) -> bool {
        self.children
            .values()
            .any(|child| child.session == token && child.card.task.status == Status::Running)
    }

    pub(super) fn parent_turn(&self, thread_id: &str) -> Option<&str> {
        self.children
            .get(thread_id)
            .map(|child| child.parent_turn.as_str())
    }

    pub(super) fn is_parent(&self, turn_id: &str) -> bool {
        self.children
            .values()
            .any(|child| child.parent_turn == turn_id)
    }

    pub(super) fn node_of(&self, thread_id: &str) -> Option<vanish_contracts::NodeId> {
        self.children
            .get(thread_id)
            .map(|child| child.card.task.id.clone())
    }

    pub(super) fn model_of(&self, thread_id: &str) -> Option<&str> {
        self.selections
            .get(thread_id)
            .map(|selection| selection.model.as_str())
    }

    pub(super) fn remove_session(&mut self, token: u64) {
        self.children.retain(|_, child| child.session != token);
    }
}

/// A change of a subagent's card.
#[derive(Default)]
struct TaskChange {
    result: Option<String>,
    progress: Option<String>,
    completed_at: Option<DateTimeUtc>,
    started_at: Option<DateTimeUtc>,
    /// A new turn of a finished child.
    reopen: bool,
}

fn label(card: &SubagentCard) -> Option<&str> {
    let task = &card.task;
    task.title
        .as_deref()
        .map(str::trim)
        .filter(|title| !title.is_empty())
        .or_else(|| Some(task.prompt.trim()).filter(|prompt| !prompt.is_empty()))
}

/// The text a child's result wakes its parent with.
fn wake_detail(card: &SubagentCard) -> String {
    let status = serde_json::to_value(card.task.status)
        .ok()
        .and_then(|value| value.as_str().map(str::to_owned))
        .unwrap_or_default();
    let header = format!(
        "Subagent {status}: {}",
        label(card).unwrap_or(card.task.id.as_str())
    );
    match card.task.result.as_deref().filter(|r| !r.is_empty()) {
        Some(result) => format!("{header}\n\nResult:\n{result}"),
        None => header,
    }
}

/// What one `spawnAgent` or `subAgentActivity` says about a new child.
struct Spawn {
    native_thread_id: String,
    native_item_id: String,
    tool_call_id: String,
    prompt: String,
    title: Option<String>,
    model: Option<String>,
    effort: Option<String>,
    ordinal: u64,
    emit_prompt: bool,
    /// The child existed before this session.
    resumed: bool,
}

impl State {
    /// Changes a child's card and writes it. Late snapshots do not reopen a finished child.
    fn change_task(&mut self, child_id: &str, status: Status, change: TaskChange) {
        let now = self.now();
        let parent_scope = self
            .subagents
            .children
            .get(child_id)
            .and_then(|child| self.turns.get(&child.parent_turn))
            .map(|turn| turn.scope.clone());
        let Some(child) = self.subagents.children.get_mut(child_id) else {
            return;
        };
        let card = &mut child.card;
        let settled = !is_active(card.task.status);
        if settled && is_active(status) && !change.reopen {
            return;
        }
        let status = if settled && !change.reopen {
            card.task.status
        } else {
            status
        };
        if change.reopen {
            card.task.progress = None;
            card.task.completed_at = None;
            if let Some(scope) = &parent_scope {
                card.task.run_id.clone_from(&scope.run_id);
                card.task.parent_node_id = scope.parent_node_id.clone();
            }
        }
        card.task.status = status;
        card.task.completed_at = if is_active(status) {
            None
        } else {
            card.task.completed_at.or(change.completed_at).or(Some(now))
        };
        if let Some(started_at) = change.started_at {
            card.task.started_at = Some(started_at);
        }
        if change.progress.is_some() {
            card.task.progress = change.progress;
        }
        if change.result.is_some() || change.reopen {
            card.task.result = change.result;
        }
        card.task.updated_at = now;
        let updates = [card.task_update(), card.item_update()];
        let token = child.session;
        self.emit_all(token, updates);
    }

    /// The running item of a child is the line its card shows.
    pub(super) fn subagent_progress(&mut self, turn_id: &str, line: &str) {
        let line = line.trim();
        let Some(thread) = self.turns.get(turn_id).and_then(|t| t.subagent.clone()) else {
            return;
        };
        let Some(child) = self.subagents.children.get(&thread) else {
            return;
        };
        let task = &child.card.task;
        if line.is_empty() || !is_active(task.status) || task.progress.as_deref() == Some(line) {
            return;
        }
        let status = task.status;
        self.change_task(
            &thread,
            status,
            TaskChange {
                progress: Some(line.to_owned()),
                ..TaskChange::default()
            },
        );
    }

    /// A child's answer is the result its card shows.
    pub(super) fn subagent_result(&mut self, turn_id: &str, text: String) {
        let Some(thread) = self.turns.get(turn_id).and_then(|t| t.subagent.clone()) else {
            return;
        };
        let Some(status) = self
            .subagents
            .children
            .get(&thread)
            .map(|child| child.card.task.status)
        else {
            return;
        };
        self.change_task(
            &thread,
            status,
            TaskChange {
                result: Some(text),
                ..TaskChange::default()
            },
        );
    }

    /// A later message of the parent to the child, shown in the child's thread.
    pub(super) fn subagent_user_message(&mut self, turn_id: &str, item: &Value, at: DateTimeUtc) {
        let Some(turn) = self.turns.get_mut(turn_id) else {
            return;
        };
        let Some(thread) = turn.subagent.clone() else {
            return;
        };
        if turn.ordinal == 1 {
            return;
        }
        let text = item["content"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|part| part["type"] == "text")
            .filter_map(|part| part["text"].as_str())
            .collect::<Vec<_>>()
            .join("\n");
        let text = text.trim();
        let Some(id) = str_of(item, "id").filter(|_| !text.is_empty()) else {
            return;
        };
        let position = turn.positions.get(id, at);
        let Some(sender) = self
            .subagents
            .children
            .get(&thread)
            .map(|child| child.card.task.thread_id.clone())
        else {
            return;
        };
        let scope = &turn.scope;
        let updates = child_message(
            &scope.driver,
            ChildMessage {
                thread_id: &scope.thread_id,
                root_node_id: &scope.root_node_id,
                provider_thread_id: Some(&scope.provider_thread_id),
                provider_turn_id: Some(&scope.provider_turn_id),
                native_item_id: id,
                native_item_ref: Some(strong_ref(&scope.driver, id)),
                sender_thread_id: Some(&sender),
                workflow_script: None,
                role: Role::User,
                text,
                ordinal: position.ordinal,
            },
            position.started_at,
        );
        let session = turn.session;
        self.emit_all(session, updates);
    }

    pub(super) fn mark_subagent_usage(&mut self, turn_id: &str) {
        let Some(turn) = self.turns.get(turn_id) else {
            return;
        };
        self.usage
            .entry(turn.native_thread_id.clone())
            .or_default()
            .mark_subagents(turn_id);
    }

    /// A completed `spawnAgent` call names its children.
    pub(super) fn subagent_spawned(&mut self, turn_id: &str, item: &Value) {
        if str_of(item, "tool") != Some("spawnAgent") {
            return;
        }
        let Some(receivers) = item["receiverThreadIds"].as_array() else {
            return;
        };
        let item_id = str_of(item, "id").unwrap_or_default();
        for (index, thread) in receivers.iter().filter_map(Value::as_str).enumerate() {
            let spawn = Spawn {
                native_thread_id: thread.to_owned(),
                native_item_id: format!("{item_id}:{thread}"),
                tool_call_id: item_id.to_owned(),
                prompt: str_of(item, "prompt").unwrap_or_default().to_owned(),
                title: None,
                model: str_of(item, "model")
                    .filter(|model| !model.is_empty())
                    .map(str::to_owned),
                effort: str_of(item, "reasoningEffort").map(str::to_owned),
                ordinal: index as u64 + 1,
                emit_prompt: true,
                resumed: false,
            };
            self.register_child(turn_id, spawn);
        }
    }

    /// A `subAgentActivity` item. Without the parent's turn it only changes a known child.
    pub(super) fn subagent_activity(&mut self, turn_id: Option<&str>, item: &Value) {
        let thread = str_of(item, "agentThreadId").unwrap_or_default().to_owned();
        let kind = str_of(item, "kind").unwrap_or_default();
        // A new session sees an existing child only as interacted with.
        let resumed = kind == "interacted" && !self.subagents.knows(&thread);
        if kind == "started" || resumed {
            let Some(turn_id) = turn_id else {
                return;
            };
            let Some(turn) = self.turns.get(turn_id) else {
                return;
            };
            // A child can message its root, which is never one of its subagents.
            if resumed
                && turn
                    .input
                    .provider_thread
                    .native_thread_ref
                    .as_ref()
                    .and_then(|r| r.native_id.as_deref())
                    == Some(thread.as_str())
            {
                return;
            }
            let root = turn.scope.root_node_id.clone();
            let ordinal = self
                .subagents
                .children
                .values()
                .filter(|child| child.card.root_node_id == root)
                .count() as u64
                + 1;
            let item_id = str_of(item, "id").unwrap_or_default();
            let spawn = Spawn {
                native_item_id: format!("{item_id}:{thread}"),
                native_thread_id: thread,
                tool_call_id: item_id.to_owned(),
                prompt: String::new(),
                title: str_of(item, "agentPath").map(str::to_owned),
                model: None,
                effort: None,
                ordinal,
                emit_prompt: false,
                resumed,
            };
            self.register_child(turn_id, spawn);
            return;
        }
        let status = match kind {
            "interrupted" => Status::Interrupted,
            "completed" => Status::Completed,
            _ => return,
        };
        self.change_task(&thread, status, TaskChange::default());
    }

    /// The states a collaboration call reports for its children.
    pub(super) fn subagent_states(&mut self, item: &Value) {
        let Some(states) = item["agentsStates"].as_object() else {
            return;
        };
        for (thread, state) in states {
            let status = match str_of(state, "status") {
                Some("pendingInit") => Status::Pending,
                Some("running") => Status::Running,
                Some("interrupted") => Status::Interrupted,
                Some("completed") => Status::Completed,
                Some("errored" | "notFound") => Status::Failed,
                Some("shutdown") => Status::Cancelled,
                _ => continue,
            };
            self.change_task(
                thread,
                status,
                TaskChange {
                    result: str_of(state, "message").map(str::to_owned),
                    ..TaskChange::default()
                },
            );
        }
    }

    /// Keeps the model Codex reports for a child, and shows it on its card.
    pub(super) fn update_subagent_selection(
        &mut self,
        thread_id: &str,
        model: Option<&str>,
        effort: Option<Option<&str>>,
        tier: Option<Option<&str>>,
    ) {
        let Some(model) = model.map(str::trim).filter(|model| !model.is_empty()) else {
            return;
        };
        let previous = self.subagents.selections.get(thread_id);
        let option = |given: Option<Option<&str>>, previous: Option<String>| match given {
            Some(value) => value
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_owned),
            None => previous,
        };
        let selection = Selection {
            model: model.to_owned(),
            effort: option(effort, previous.and_then(|p| p.effort.clone())),
            tier: option(tier, previous.and_then(|p| p.tier.clone())),
        };
        self.subagents
            .selections
            .insert(thread_id.to_owned(), selection.clone());
        let Some(child) = self.subagents.children.get_mut(thread_id) else {
            return;
        };
        let instance = child.card.task.provider_instance_id.clone();
        let Some(model_selection) = model_selection(&instance, &selection) else {
            return;
        };
        if child.card.task.model_selection.as_ref() == Some(&model_selection) {
            return;
        }
        child.card.task.model = Some(selection.model);
        child.card.task.model_selection = Some(model_selection);
        child.card.task.updated_at = self.shared.env.clock.now();
        let update = child.card.task_update();
        let token = child.session;
        self.emit(token, update);
    }

    /// A resume applies new settings without a `thread/settings/updated`.
    pub(super) fn thread_resumed(&mut self, thread: &vanish_codex::Thread) {
        self.subagents.rerouted.remove(&thread.id);
        self.update_subagent_selection(
            &thread.id,
            Some(&thread.model),
            Some(thread.reasoning_effort.as_deref()),
            None,
        );
    }

    fn register_child(&mut self, turn_id: &str, spawn: Spawn) {
        let thread_id = spawn.native_thread_id.clone();
        if spawn.model.is_some() && !self.subagents.selections.contains_key(&thread_id) {
            self.update_subagent_selection(
                &thread_id,
                spawn.model.as_deref(),
                Some(spawn.effort.as_deref()),
                Some(None),
            );
        }
        if self.subagents.knows(&thread_id) {
            return;
        }
        let now = self.now();
        let driver = self.shared.driver.clone();
        let Some(turn) = self.turns.get_mut(turn_id) else {
            return;
        };
        let session = turn.session;
        let ordinal = turn.positions.get(&spawn.native_item_id, now).ordinal;
        let scope = turn.scope.clone();
        let input = Arc::clone(&turn.input);
        let parent_thread = Arc::clone(&turn.app_thread);
        let parent_provider_thread = turn.provider_thread.clone();
        let parent_native_thread = turn.native_thread_id.clone();
        let node_id = ids::node_from_provider_item(&driver, &spawn.native_item_id);
        let child_root =
            ids::node_from_provider_item(&driver, &format!("{}:thread-root", spawn.native_item_id));
        let child_thread_id = ids::subagent_thread(&driver, None, &thread_id);
        let instance = input.model_selection.instance_id.clone();
        let provider_thread = OrchestrationV2ProviderThread {
            id: ids::provider_thread(&driver, None, &thread_id),
            driver: driver.clone(),
            provider_instance_id: instance.clone(),
            provider_session_id: parent_provider_thread.provider_session_id.clone(),
            app_thread_id: Some(child_thread_id.clone()),
            owner_node_id: None,
            native_thread_ref: Some(strong_ref(&driver, &thread_id)),
            native_conversation_head_ref: None,
            status: vanish_contracts::OrchestrationV2ProviderThreadStatus::Idle,
            first_run_ordinal: None,
            last_run_ordinal: None,
            handoff_ids: Vec::new(),
            forked_from: serde_json::from_value(json!({
                "providerThreadId": parent_provider_thread.id,
                "providerTurnId": scope.provider_turn_id,
            }))
            .ok(),
            pending_background_tasks: Vec::new(),
            context_usage: None,
            native_metadata: None,
            goal: None,
            created_at: now,
            updated_at: now,
        };
        let reported = self
            .subagents
            .selections
            .get(&thread_id)
            .and_then(|selection| model_selection(&instance, selection));
        let model = self
            .subagents
            .model_of(&thread_id)
            .map(str::to_owned)
            .or_else(|| spawn.model.clone());
        // A child's effort can differ from the parent's: until Codex reports it, show none.
        let thread_selection = reported.clone().unwrap_or_else(|| {
            let mut selection = input.model_selection.clone();
            if let Some(model) = &model {
                selection.model.clone_from(model);
            }
            if let Some(options) = &mut selection.options {
                options.0.retain(|option| option.id != "reasoningEffort");
            }
            selection
        });
        let mut card = SubagentCard::new(
            &scope,
            NativeSubagent {
                provider_instance_id: instance.clone(),
                native_task_id: &spawn.native_item_id,
                child_thread_id: child_thread_id.clone(),
                child_provider_thread_id: Some(provider_thread.id.clone()),
                node_id: node_id.clone(),
                child_root_node_id: child_root,
                prompt: spawn.prompt.clone(),
                title: spawn.title.clone(),
                model,
                model_selection: reported,
            },
            ids::turn_item_from_provider_item(&driver, &spawn.native_item_id),
            ordinal,
            now,
        );
        card.provider_thread_id = provider_thread.id.clone();
        let app_thread = child_thread(
            &parent_thread,
            ChildThread {
                id: child_thread_id.clone(),
                parent_node_id: node_id,
                active_provider_thread_id: Some(provider_thread.id.clone()),
                provider_instance_id: instance,
                model_selection: thread_selection,
                title: subagent_title(
                    &parent_thread.title,
                    spawn.title.as_deref(),
                    &spawn.prompt,
                    spawn.ordinal,
                ),
            },
            now,
        );
        let mut updates = vec![Update::AppThreadCreated {
            driver: driver.clone(),
            app_thread: Box::new(app_thread.clone()),
            create_only: spawn.resumed.then_some(true),
        }];
        let mut node = card.node_update();
        if let Update::NodeUpdated { node, .. } = &mut node {
            node.native_item_ref = Some(strong_ref(&driver, &spawn.tool_call_id));
        }
        updates.push(node);
        // A resumed child's next turn gets its own root node.
        if !spawn.resumed {
            updates.extend(card.child_root_update());
        }
        updates.push(Update::ProviderThreadUpdated {
            driver: driver.clone(),
            provider_thread: Box::new(provider_thread.clone()),
            pending_background_work: None,
            session_scoped: None,
            retained_native_turn_ids: None,
        });
        if spawn.emit_prompt && !spawn.prompt.is_empty() {
            let native = format!("{}:prompt", spawn.native_item_id);
            updates.extend(child_message(
                &driver,
                ChildMessage {
                    thread_id: &child_thread_id,
                    root_node_id: &card.child_root_node_id,
                    provider_thread_id: Some(&provider_thread.id),
                    provider_turn_id: None,
                    native_item_id: &native,
                    native_item_ref: Some(strong_ref(&driver, &native)),
                    sender_thread_id: Some(&scope.thread_id),
                    workflow_script: None,
                    role: Role::User,
                    text: &spawn.prompt,
                    ordinal: 100,
                },
                now,
            ));
        }
        let resumed_key = spawn
            .resumed
            .then(|| (child_thread_id.clone(), provider_thread.id.clone()));
        self.subagents.children.insert(
            thread_id.clone(),
            Child {
                session,
                parent_turn: turn_id.to_owned(),
                parent_native_thread,
                provider_thread,
                app_thread: Arc::new(app_thread),
                card,
                turns: HashSet::new(),
                last_ordinal: 0,
                loading: spawn.resumed,
                waiting: self
                    .subagents
                    .pending
                    .remove(&thread_id)
                    .unwrap_or_default(),
            },
        );
        self.threads.insert(thread_id.clone(), session);
        self.emit_all(session, updates);
        self.change_task(&thread_id, Status::Running, TaskChange::default());
        match resumed_key {
            Some((app_thread_id, provider_thread_id)) => {
                self.load_child_ordinal(thread_id.clone(), app_thread_id, provider_thread_id);
            }
            None => self.start_waiting_turns(&thread_id),
        }
        self.replay_early(&thread_id);
        let known = self
            .subagents
            .children
            .get(&thread_id)
            .is_some_and(|child| child.card.task.model.is_some());
        if !known {
            self.read_child_selection(thread_id);
        }
    }

    /// A resumed child goes on after the turns stored before: ordinals are unique per thread.
    fn load_child_ordinal(
        &mut self,
        thread_id: String,
        app_thread: vanish_contracts::ThreadId,
        provider_thread: vanish_contracts::ProviderThreadId,
    ) {
        let store = self.shared.env.store.clone();
        self.spawn(async move {
            let latest = store
                .read(move |conn| {
                    Ok(crate::store::reads::provider_turns(conn, &app_thread)?
                        .iter()
                        .filter(|turn| turn.provider_thread_id == provider_thread)
                        .map(|turn| turn.ordinal)
                        .max()
                        .unwrap_or(0))
                })
                .await;
            Box::new(move |state: &mut State| {
                if let Some(child) = state.subagents.children.get_mut(&thread_id) {
                    child.loading = false;
                    match latest {
                        Ok(latest) => child.last_ordinal = child.last_ordinal.max(latest),
                        Err(error) => tracing::warn!(%error, "no turns of a resumed subagent"),
                    }
                    state.start_waiting_turns(&thread_id);
                }
            }) as Job
        });
    }

    fn start_waiting_turns(&mut self, thread_id: &str) {
        let Some(child) = self.subagents.children.get_mut(thread_id) else {
            return;
        };
        for (turn_id, started_at) in std::mem::take(&mut child.waiting) {
            self.subagent_turn_started(thread_id, &turn_id, started_at);
        }
    }

    /// Asks Codex which model a child runs, when the spawn did not say.
    fn read_child_selection(&mut self, thread_id: String) {
        let codex = self.codex.clone();
        self.spawn(async move {
            let read = async {
                let params = json!({ "threadId": thread_id, "includeTurns": false });
                let answer = codex.request("thread/read", params).await.ok();
                let found = answer.filter(|answer| {
                    answer["thread"]["id"] == thread_id.as_str()
                        && answer["thread"]["model"]
                            .as_str()
                            .is_some_and(|model| !model.trim().is_empty())
                });
                match found {
                    Some(answer) => Some(json!({
                        "model": answer["thread"]["model"],
                        "reasoningEffort": answer["thread"]["reasoningEffort"],
                    })),
                    None => {
                        let params = json!({ "threadId": thread_id, "excludeTurns": true });
                        let answer = codex.request("thread/resume", params).await.ok()?;
                        (answer["thread"]["id"] == thread_id.as_str()).then_some(answer)
                    }
                }
            };
            let read = tokio::time::timeout(std::time::Duration::from_secs(5), read)
                .await
                .ok()
                .flatten();
            Box::new(move |state: &mut State| {
                if let Some(read) = read
                    && !state.subagents.selections.contains_key(&thread_id)
                {
                    let given = |key: &str| read.get(key).map(Value::as_str);
                    state.update_subagent_selection(
                        &thread_id,
                        read["model"].as_str(),
                        given("reasoningEffort"),
                        given("serviceTier"),
                    );
                }
            }) as Job
        });
    }

    /// `turn/started` of a thread that is, or may turn out to be, a child.
    pub(super) fn subagent_turn_started(
        &mut self,
        thread_id: &str,
        turn_id: &str,
        started_at: DateTimeUtc,
    ) {
        let Some(child) = self.subagents.children.get_mut(thread_id) else {
            if self.subagents.pending.len() >= MAX_PENDING_THREADS {
                self.subagents.pending.clear();
            }
            let pending = self
                .subagents
                .pending
                .entry(thread_id.to_owned())
                .or_default();
            pending.push((turn_id.to_owned(), started_at));
            return;
        };
        if child.loading {
            child.waiting.push((turn_id.to_owned(), started_at));
            return;
        }
        if !child.turns.insert(turn_id.to_owned()) {
            return;
        }
        let token = child.session;
        let parent_native = child.parent_native_thread.clone();
        let current = self
            .turns
            .values()
            .find(|turn| turn.is_active() && turn.native_thread_id == parent_native)
            .map(|turn| (turn.native_id.clone(), turn.scope.clone()));
        if let Some((current, scope)) = current {
            child.parent_turn = current;
            child.card.provider_turn_id = scope.provider_turn_id;
            child.card.root_node_id = scope.root_node_id;
        }
        let parent_turn = child.parent_turn.clone();
        if self.run_ended_unsuccessfully(token, &parent_turn) {
            self.interrupt_orphan(thread_id, turn_id);
            return;
        }
        let Some(child) = self.subagents.children.get_mut(thread_id) else {
            return;
        };
        let Some(parent) = self.turns.get(&parent_turn) else {
            return;
        };
        let driver = parent.scope.driver.clone();
        let input = Arc::clone(&parent.input);
        child.last_ordinal += 1;
        let ordinal = child.last_ordinal;
        let node_id = if ordinal == 1 {
            child.card.child_root_node_id.clone()
        } else {
            ids::node_from_provider_item(&driver, &format!("{turn_id}:thread-root"))
        };
        let Some(app_thread_id) = child.card.task.child_thread_id.clone() else {
            return;
        };
        let scope = TurnScope {
            driver: driver.clone(),
            thread_id: app_thread_id,
            run_id: None,
            provider_thread_id: child.provider_thread.id.clone(),
            provider_turn_id: ids::provider_turn(&driver, turn_id),
            parent_node_id: node_id.clone(),
            root_node_id: node_id.clone(),
        };
        let mut turn = Turn::new(
            token,
            thread_id.to_owned(),
            turn_id.to_owned(),
            scope,
            input,
            Arc::clone(&child.app_thread),
            child.provider_thread.clone(),
            ordinal,
            node_id,
            started_at,
        );
        turn.subagent = Some(thread_id.to_owned());
        let mut provider_thread = turn.provider_thread.clone();
        provider_thread.status = vanish_contracts::OrchestrationV2ProviderThreadStatus::Active;
        provider_thread.updated_at = self.shared.env.clock.now();
        let running = turn.record_update(turn.record(TurnStatus::Running));
        let native = child.card.task.native_task_ref.clone();
        let mut node = turn.scope.node(
            turn.node_id.clone(),
            NodeKind::RootTurn,
            Status::Running,
            native,
            started_at,
            started_at,
        );
        node.parent_node_id = None;
        let node = turn.scope.node_update(node);
        let mode = turn.input.runtime_policy.runtime_mode;
        self.usage
            .entry(thread_id.to_owned())
            .or_default()
            .begin(turn_id);
        if let Some(session) = self.sessions.get_mut(&token)
            && session
                .approvals
                .as_ref()
                .is_some_and(|(allowed, _)| *allowed != mode)
        {
            session.approvals = None;
        }
        self.turns.insert(turn_id.to_owned(), turn);
        self.change_task(
            thread_id,
            Status::Running,
            TaskChange {
                started_at: Some(started_at),
                reopen: ordinal > 1,
                ..TaskChange::default()
            },
        );
        self.emit(
            token,
            Update::ProviderThreadUpdated {
                driver,
                provider_thread: Box::new(provider_thread),
                pending_background_work: None,
                session_scoped: None,
                retained_native_turn_ids: None,
            },
        );
        self.emit_all(token, [running, node]);
    }

    /// Whether this turn, or one above it, belongs to a run that did not complete.
    fn run_ended_unsuccessfully(&self, token: u64, turn_id: &str) -> bool {
        let ended = self
            .sessions
            .get(&token)
            .map(|session| &session.turns.unsuccessful);
        let mut current = Some(turn_id);
        for _ in 0..32 {
            let Some(id) = current else {
                break;
            };
            let turn = self.turns.get(id);
            if ended.is_some_and(|ended| ended.contains(id))
                || turn.is_some_and(|turn| turn.unsuccessful)
            {
                return true;
            }
            current = turn
                .and_then(|turn| turn.subagent.as_deref())
                .and_then(|thread| self.subagents.parent_turn(thread));
        }
        false
    }

    /// Writes the records of a child's finished turn, and wakes an idle parent with the result.
    pub(super) fn subagent_turn_finished(
        &mut self,
        turn: &Turn,
        status: TurnStatus,
        completed_at: DateTimeUtc,
    ) {
        let Some(thread) = turn.subagent.as_deref() else {
            return;
        };
        let now = self.now();
        let Some(child) = self.subagents.children.get(thread) else {
            return;
        };
        let task_status = item_status(status);
        let native = child.card.task.native_task_ref.clone();
        let mut root = self.subagent_turn_node(turn, task_status, Some(completed_at), now);
        root.native_item_ref = native;
        root.status = node_status(task_status);
        let mut provider_thread = turn.provider_thread.clone();
        provider_thread.status = vanish_contracts::OrchestrationV2ProviderThreadStatus::Idle;
        provider_thread.updated_at = completed_at;
        let mut card = child.card.clone();
        card.set_status(task_status, completed_at);
        let token = child.session;
        let updates = [
            turn.scope.node_update(root),
            Update::ProviderThreadUpdated {
                driver: turn.scope.driver.clone(),
                provider_thread: Box::new(provider_thread),
                pending_background_work: None,
                session_scoped: None,
                retained_native_turn_ids: None,
            },
            card.node_update(),
        ];
        self.emit_all(token, updates);
        self.change_task(
            thread,
            task_status,
            TaskChange {
                completed_at: Some(completed_at),
                ..TaskChange::default()
            },
        );
        if matches!(status, TurnStatus::Completed | TurnStatus::Failed) {
            self.wake_parent(token, thread, status);
        }
    }

    /// Codex does not wake a completed parent turn, which would leave a child's result unread.
    /// Only direct children wake an idle root turn.
    fn wake_parent(&mut self, token: u64, thread: &str, status: TurnStatus) {
        let Some(child) = self.subagents.children.get(thread) else {
            return;
        };
        let Some(parent) = self.turns.get(&child.parent_turn) else {
            return;
        };
        let Some(session) = self.sessions.get(&token) else {
            return;
        };
        let busy = self.turns.values().any(|turn| {
            turn.phase == Phase::Active
                && turn.subagent.is_none()
                && turn.scope.provider_thread_id == parent.scope.provider_thread_id
        });
        if parent.subagent.is_some()
            || session.turns.unsuccessful.contains(&child.parent_turn)
            || session.turns.continuation.is_some()
            || busy
        {
            return;
        }
        let outcome = if status == TurnStatus::Completed {
            Outcome::Completed
        } else {
            Outcome::Failed
        };
        let notification = background_work(&[Report {
            work: Work::Subagent {
                child_thread_id: child.card.task.child_thread_id.clone(),
            },
            label: label(&child.card).map(str::to_owned),
            outcome,
        }]);
        let update = Update::ContinuationRequested {
            driver: parent.scope.driver.clone(),
            request: Box::new(ContinuationRequest {
                thread_id: parent.scope.thread_id.clone(),
                provider_thread_id: parent.scope.provider_thread_id.clone(),
                detail: Some(wake_detail(&child.card)),
                notification,
            }),
        };
        self.emit(token, update);
    }
}

fn model_selection(
    instance: &vanish_contracts::ProviderInstanceId,
    selection: &Selection,
) -> Option<ModelSelection> {
    let options: Vec<Value> = [
        ("reasoningEffort", &selection.effort),
        ("serviceTier", &selection.tier),
    ]
    .into_iter()
    .filter_map(|(id, value)| Some(json!({ "id": id, "value": value.as_ref()? })))
    .collect();
    let mut value = json!({ "instanceId": instance, "model": selection.model });
    if !options.is_empty() {
        value["options"] = options.into();
    }
    serde_json::from_value(value)
        .inspect_err(|error| tracing::warn!(%error, "unreadable subagent model"))
        .ok()
}
