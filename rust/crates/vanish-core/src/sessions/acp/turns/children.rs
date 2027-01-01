//! Native workers reported by the CLI. Keep them attached to the launching
//! turn until their own completion, even if the parent prompt finished first.

use serde_json::Value;
use vanish_acp::Cli;
use vanish_contracts::{
    DateTimeUtc, ModelSelection, OrchestrationV2LatestVisibleMessageSummaryRole as Role,
    OrchestrationV2TurnItemStatus as Status,
};

use super::{Turn, Update, ids};
use crate::sessions::bridge::{
    ChildMessage, ChildThread, NativeSubagent, SubagentCard, child_message, child_thread,
    is_active, subagent_title,
};

pub(super) struct Child {
    card: SubagentCard,
    task_id: String,
    launch_call: Option<String>,
    attempts: Vec<Option<String>>,
    last_reply: String,
    message: Option<String>,
}

struct Started<'a> {
    session: &'a str,
    task: &'a str,
    launch_call: Option<&'a str>,
    attempt: Option<&'a str>,
    prompt: &'a str,
    title: Option<&'a str>,
    model: Option<&'a str>,
    kind: Option<&'a str>,
}

fn text(value: &Value) -> Option<&str> {
    value.as_str().map(str::trim).filter(|s| !s.is_empty())
}

fn key(value: &Value) -> Option<&str> {
    text(value).filter(|s| s.len() <= 512 && !s.chars().any(char::is_control))
}

impl Child {
    fn publish(&self, out: &mut Vec<Update>) {
        out.push(self.card.node_update());
        out.push(self.card.task_update());
        out.extend(self.card.child_root_update());
        out.push(self.card.item_update());
    }

    fn message(&self, role: Role, text: &str, now: DateTimeUtc, out: &mut Vec<Update>) {
        let task = &self.card.task;
        let Some(thread) = task.child_thread_id.as_ref() else {
            return;
        };
        if text.is_empty() {
            return;
        }
        let prompt = role == Role::User;
        let previous = self.attempts.len().saturating_sub(1) as u64;
        let ordinal = 100 + 2 * previous + u64::from(!prompt);
        out.extend(child_message(
            &task.driver,
            ChildMessage {
                thread_id: thread,
                root_node_id: &self.card.child_root_node_id,
                provider_thread_id: None,
                provider_turn_id: None,
                native_item_id: &format!("{}:{ordinal}", task.id.as_str()),
                native_item_ref: None,
                sender_thread_id: prompt.then_some(&task.thread_id),
                workflow_script: None,
                role,
                text,
                ordinal,
            },
            now,
        ));
    }

    fn end(
        &mut self,
        status: Status,
        result: Option<&str>,
        now: DateTimeUtc,
        out: &mut Vec<Update>,
    ) {
        if !is_active(self.card.task.status) {
            return;
        }
        self.card.set_status(status, now);
        self.card.task.progress = None;
        let reply = std::mem::take(&mut self.last_reply);
        let result = result.or_else(|| (!reply.trim().is_empty()).then_some(reply.trim()));
        if let Some(result) = result {
            self.card.task.result = Some(result.to_owned());
            self.message(Role::Assistant, result, now, out);
        }
        self.publish(out);
    }
}

impl Turn {
    pub(super) fn working_children(&self) -> bool {
        self.children
            .values()
            .any(|child| is_active(child.card.task.status))
    }

    pub(super) fn end_children(&mut self, status: Status, now: DateTimeUtc) {
        for child in self.children.values_mut() {
            child.end(status, None, now, &mut self.out);
        }
    }

    fn launch_child(&mut self, start: Started<'_>, now: DateTimeUtc) {
        if start.session == self.session_id {
            return;
        }
        if let Some(child) = self.children.get_mut(start.session) {
            // A retry can reuse a child session and its task id. Keep both
            // messages in the same child, without replaying an older attempt.
            let Some(attempt) = start.attempt else { return };
            if child.task_id != start.task
                || is_active(child.card.task.status)
                || child.attempts.iter().flatten().any(|id| id == attempt)
            {
                return;
            }
            child.attempts.push(Some(attempt.to_owned()));
            child.card.set_status(Status::Running, now);
            let task = &mut child.card.task;
            task.result = None;
            task.total_tokens = None;
            task.tool_calls = None;
            if let Some(model) = start.model {
                task.model = Some(model.to_owned());
                task.model_selection = Some(ModelSelection {
                    instance_id: self.records.instance.clone(),
                    model: model.to_owned(),
                    options: None,
                });
            }
            child.publish(&mut self.out);
            child.message(Role::User, start.prompt, now, &mut self.out);
            return;
        }
        let scope = &self.records.scope;
        let instance = &self.records.instance;
        let native = format!("{}:child:{}", self.native_id, start.session);
        let id = ids::subagent_thread(&scope.driver, Some(instance), &native);
        let position = self.positions.get(&native, now);
        let selection = start.model.map(|model| ModelSelection {
            instance_id: instance.clone(),
            model: model.to_owned(),
            options: None,
        });
        let mut card = SubagentCard::new(
            scope,
            NativeSubagent {
                provider_instance_id: instance.clone(),
                native_task_id: start.task,
                child_thread_id: id.clone(),
                child_provider_thread_id: None,
                node_id: self.records.node_id(&native),
                child_root_node_id: self.records.node_id(&format!("{native}:thread-root")),
                prompt: start.prompt.to_owned(),
                title: start.title.map(str::to_owned),
                model: start.model.map(str::to_owned),
                model_selection: selection.clone(),
            },
            self.records.item_id(&native),
            position.ordinal,
            now,
        );
        card.task.agent_type = start.kind.map(str::to_owned);
        let parent = &self.input.app_thread;
        self.out.push(Update::AppThreadCreated {
            driver: scope.driver.clone(),
            app_thread: Box::new(child_thread(
                parent,
                ChildThread {
                    id,
                    parent_node_id: card.task.id.clone(),
                    active_provider_thread_id: None,
                    provider_instance_id: instance.clone(),
                    model_selection: selection
                        .unwrap_or_else(|| self.input.model_selection.clone()),
                    title: subagent_title(
                        &parent.title,
                        start.title,
                        start.prompt,
                        self.children.len() as u64 + 1,
                    ),
                },
                now,
            )),
            create_only: None,
        });
        let child = Child {
            card,
            task_id: start.task.to_owned(),
            launch_call: start.launch_call.map(str::to_owned),
            attempts: vec![start.attempt.map(str::to_owned)],
            last_reply: String::new(),
            message: None,
        };
        child.publish(&mut self.out);
        child.message(Role::User, start.prompt, now, &mut self.out);
        self.children.insert(start.session.to_owned(), child);
    }

    /// Devin routes an agent's own stream to its parent id. Don't append a
    /// worker's draft to the parent or let it alter the root session's choices.
    pub(in super::super) fn devin_child_chunk(&mut self, session: &str, update: &Value) {
        let Some(child) = self.children.get_mut(session) else {
            return;
        };
        if !is_active(child.card.task.status) || update["sessionUpdate"] != "agent_message_chunk" {
            return;
        }
        let Some(chunk) = update["content"]["text"].as_str() else {
            return;
        };
        let message = key(&update["messageId"]);
        if message != child.message.as_deref() {
            child.message = message.map(str::to_owned);
            child.last_reply.clear();
        }
        child.last_reply.push_str(chunk);
    }

    pub(super) fn child_update(&mut self, update: &Value, now: DateTimeUtc) -> bool {
        match Cli::from_driver(self.records.scope.driver.as_str()) {
            Some(Cli::Devin) => self.devin_update(update, now),
            Some(Cli::Grok) => self.grok_update(update, now),
            None => false,
        }
    }

    fn devin_update(&mut self, update: &Value, now: DateTimeUtc) -> bool {
        if !matches!(
            text(&update["sessionUpdate"]),
            Some("tool_call" | "tool_call_update")
        ) {
            return false;
        }
        let meta = &update["_meta"];
        let start = &meta["cognition.ai/subagent_started"];
        let end = &meta["cognition.ai/subagent_completed"];
        if let Some(session) = key(&start["agentId"]) {
            self.launch_child(
                Started {
                    session,
                    task: session,
                    launch_call: key(&update["toolCallId"]),
                    attempt: None,
                    title: text(&start["title"]),
                    prompt: text(&start["task"]).unwrap_or_default(),
                    model: text(&start["model"]),
                    kind: None,
                },
                now,
            );
        }
        if let Some(session) = key(&end["agentId"])
            && let Some(child) = self.children.get_mut(session)
        {
            let status = if end["success"] == false {
                Status::Failed
            } else {
                Status::Completed
            };
            child.end(status, text(&end["summary"]), now, &mut self.out);
            return true;
        }
        key(&start["agentId"]).is_some()
            || key(&update["toolCallId"]).is_some_and(|id| {
                self.children
                    .values()
                    .any(|child| child.launch_call.as_deref() == Some(id))
            })
    }

    fn grok_update(&mut self, update: &Value, now: DateTimeUtc) -> bool {
        let Some(session) = key(&update["child_session_id"]) else {
            return false;
        };
        if key(&update["parent_session_id"]).is_some_and(|id| id != self.session_id) {
            return false;
        }
        let task = key(&update["subagent_id"]);
        let attempt = key(&update["attempt_id"]);
        let kind = text(&update["sessionUpdate"]);
        if kind == Some("subagent_spawned") {
            self.launch_child(
                Started {
                    session,
                    task: task.unwrap_or(session),
                    launch_call: None,
                    attempt,
                    title: text(&update["description"]).or_else(|| text(&update["role"])),
                    prompt: text(&update["prompt"]).unwrap_or_default(),
                    model: text(&update["model"]),
                    kind: text(&update["subagent_type"]),
                },
                now,
            );
            return true;
        }
        let Some(child) = self.children.get_mut(session) else {
            return false;
        };
        if !is_active(child.card.task.status)
            || task.is_some_and(|id| id != child.task_id)
            || attempt
                .zip(child.attempts.last().and_then(Option::as_deref))
                .is_some_and(|(a, b)| a != b)
            || (child.attempts.len() > 1 && attempt.is_none() && kind == Some("subagent_finished"))
        {
            return false;
        }
        let record = &mut child.card.task;
        match kind {
            Some("subagent_progress") => {
                record.total_tokens = update["tokens_used"].as_u64().or(record.total_tokens);
                record.tool_calls = update["tool_call_count"].as_u64().or(record.tool_calls);
                record.updated_at = now;
                self.out.push(child.card.task_update());
            }
            Some("subagent_finished") => {
                let (status, result) = match text(&update["status"]) {
                    Some("completed") => (Status::Completed, text(&update["output"])),
                    Some("failed") => (Status::Failed, text(&update["error"])),
                    Some("cancelled") => (Status::Interrupted, text(&update["error"])),
                    _ => return false,
                };
                record.total_tokens = update["tokens_used"].as_u64().or(record.total_tokens);
                record.tool_calls = update["tool_calls"].as_u64().or(record.tool_calls);
                child.end(status, result, now, &mut self.out);
            }
            _ => return false,
        }
        true
    }
}
