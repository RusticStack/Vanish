//! The turn items, nodes, plans and streamed text of a turn, and the notifications about items.

use std::collections::HashSet;
use std::sync::LazyLock;

use indexmap::IndexMap;
use regex::Regex;
use serde_json::{Value, json};
use tokio::time::Instant;
use vanish_contracts::{
    DateTimeUtc, MonitorNotificationSourcePullRequestSectionOutcome as Outcome,
    OrchestrationV2ExecutionNodeKind as NodeKind, OrchestrationV2FileChangeDetail,
    OrchestrationV2LatestVisibleMessageSummaryRole as Role, OrchestrationV2PlanArtifact,
    OrchestrationV2PlanArtifactProposedPlan,
    OrchestrationV2PlanArtifactProposedPlanStatus as PlanStatus,
    OrchestrationV2PlanArtifactTodoList, OrchestrationV2PlanStep, OrchestrationV2PlanStepStatus,
    OrchestrationV2TurnItemAssistantMessagePhase as Phase, OrchestrationV2TurnItemStatus as Status,
    OrchestrationV2TurnItemSystemNoticeLevel as Level, PlanId, lit,
};

use super::images;
use super::state::State;
use super::tools;
use super::turns::{Command, Turn};
use crate::ids;
use crate::model::{ContinuationRequest, IdRequest, IdSource, Update};
use crate::sessions::bridge::{agent_message, strong_ref, turn_item, weak_ref};
use crate::sessions::notification::{Report, Work, background_work};

/// The images a turn is generating or has saved for its answer.
#[derive(Default)]
pub(super) struct Images {
    /// Started `imageGeneration` items.
    pub running: IndexMap<String, Value>,
    pub saved: IndexMap<String, String>,
    /// The run was told that image work goes on.
    pub pending: bool,
    pub answer: Option<Answer>,
}

#[derive(Debug, Clone)]
pub(super) struct Answer {
    pub id: String,
    pub text: String,
    pub interrupted: bool,
}

pub(super) fn str_of<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value.get(key).and_then(Value::as_str)
}

fn owned(value: &Value, key: &str) -> Option<String> {
    str_of(value, key).map(str::to_owned)
}

/// The status of an item as Codex names it.
pub(super) fn item_status(item: &Value) -> Status {
    match str_of(item, "status") {
        Some("completed") => Status::Completed,
        Some("failed") => Status::Failed,
        Some("declined") => Status::Cancelled,
        _ => Status::Running,
    }
}

fn is_finished(item: &Value) -> bool {
    item_status(item) != Status::Running
}

/// A dynamic tool that goes on after its turn.
pub(super) fn is_persistent(item: &Value) -> bool {
    item.get("arguments")
        .and_then(|arguments| arguments.get("persistent"))
        == Some(&Value::Bool(true))
}

pub(super) fn millis(params: &Value, key: &str) -> Option<DateTimeUtc> {
    params
        .get(key)
        .and_then(Value::as_i64)
        .and_then(|millis| DateTimeUtc::from_epoch_millis(millis).ok())
}

impl Turn {
    fn node(
        &self,
        native_item_id: &str,
        kind: NodeKind,
        status: Status,
        started_at: DateTimeUtc,
        now: DateTimeUtc,
    ) -> Update {
        let scope = &self.scope;
        scope.node_update(scope.node(
            ids::node_from_provider_item(&scope.driver, native_item_id),
            kind,
            status,
            Some(strong_ref(&scope.driver, native_item_id)),
            started_at,
            now,
        ))
    }

    /// The node and item base of a tool call, at the item's position.
    fn tool(
        &mut self,
        item_id: &str,
        status: Status,
        now: DateTimeUtc,
    ) -> (Update, crate::sessions::bridge::ItemBase) {
        let position = self.positions.get(item_id, now);
        self.scope.tool(item_id, position, status, now)
    }

    fn base(
        &mut self,
        item_id: &str,
        status: Status,
        now: DateTimeUtc,
    ) -> crate::sessions::bridge::ItemBase {
        let position = self.positions.get(item_id, now);
        let scope = &self.scope;
        scope.base(
            ids::turn_item_from_provider_item(&scope.driver, item_id),
            Some(ids::node_from_provider_item(&scope.driver, item_id)),
            Some(strong_ref(&scope.driver, item_id)),
            position,
            status,
            now,
        )
    }

    /// A `commandExecution` item.
    pub(super) fn command(&mut self, item: &Value, now: DateTimeUtc) -> Vec<Update> {
        let id = str_of(item, "id").unwrap_or_default();
        let status = item_status(item);
        let declined = str_of(item, "status") == Some("declined");
        let denial = if declined {
            self.work.auto_review_denials.remove(id)
        } else {
            None
        };
        let output = owned(item, "aggregatedOutput");
        let output = match denial {
            Some(denial) if output.as_deref().is_none_or(str::is_empty) => Some(denial),
            _ => output,
        };
        // Matches the continuation offered when it completes after the turn.
        let wakes = self.subagent.is_none();
        let (node, mut base) = self.tool(id, status, now);
        base.tool_non_execution_kind = declined.then(|| "declined".to_owned());
        let command = turn_item!(base, CommandExecution(OrchestrationV2TurnItemCommandExecution) {
            input: owned(item, "command").unwrap_or_default(),
            description: None,
            output: output,
            output_omitted: None,
            output_indicates_failure: None,
            exit_code: item.get("exitCode").and_then(Value::as_i64),
            monitor: None,
            completion_wake: wakes.then_some(lit::Always),
        });
        vec![node, self.scope.item_update(command)]
    }

    /// A `fileChange` item; `ended` overrides the status of one Codex never completed.
    pub(super) fn file_change(
        &mut self,
        item: &Value,
        ended: Option<Status>,
        now: DateTimeUtc,
    ) -> Vec<Update> {
        let Some(changes) = item.get("changes").and_then(Value::as_array) else {
            return Vec::new();
        };
        let Some(first) = changes.first() else {
            return Vec::new();
        };
        let id = str_of(item, "id").unwrap_or_default();
        let status = ended.unwrap_or_else(|| item_status(item));
        let kind = tools::change_kind(first);
        let diff = str_of(first, "diff").unwrap_or_default();
        // A lone added or deleted file's contents can themselves look like a patch.
        let needs_patch = changes.len() > 1
            || (kind != "update" && !diff.is_empty())
            || tools::move_path(first).is_some();
        let diff = if needs_patch {
            tools::file_change_patch(changes)
        } else {
            diff.to_owned()
        };
        let details: Vec<OrchestrationV2FileChangeDetail> = changes
            .iter()
            .map(|change| {
                let path = owned(change, "path").unwrap_or_default();
                let moved = tools::move_path(change);
                OrchestrationV2FileChangeDetail {
                    operation: tools::change_kind(change).to_owned(),
                    old_path: moved.map(|_| path.clone()),
                    path: moved.map_or(path, str::to_owned),
                    file_type: None,
                    mime_type: None,
                }
            })
            .collect();
        let (node, mut base) = self.tool(id, status, now);
        base.tool_non_execution_kind =
            (str_of(item, "status") == Some("declined")).then(|| "declined".to_owned());
        let change = turn_item!(base, FileChange(OrchestrationV2TurnItemFileChange) {
            file_name: owned(first, "path").unwrap_or_default(),
            additions: None,
            deletions: None,
            diff_str: Some(diff),
            old_str: None,
            new_str: None,
            operation: None,
            changes: Some(details),
        });
        vec![node, self.scope.item_update(change)]
    }

    pub(super) fn web_search(
        &mut self,
        item: &Value,
        status: Status,
        now: DateTimeUtc,
    ) -> Vec<Update> {
        let id = str_of(item, "id").unwrap_or_default();
        let patterns = tools::search_patterns(item);
        let (node, base) = self.tool(id, status, now);
        let search = turn_item!(base, WebSearch(OrchestrationV2TurnItemWebSearch) {
            patterns: (!patterns.is_empty()).then_some(patterns),
            results: None,
        });
        vec![node, self.scope.item_update(search)]
    }

    /// An `mcpToolCall` or `dynamicToolCall` item, as node and item.
    fn dynamic_parts(
        &mut self,
        item: &Value,
        status: Status,
        now: DateTimeUtc,
    ) -> (
        Update,
        crate::sessions::bridge::ItemBase,
        tools::ToolProjection,
    ) {
        let id = str_of(item, "id").unwrap_or_default();
        let projection = tools::project(item);
        let (node, mut base) = self.tool(id, status, now);
        base.title.clone_from(&projection.presentation.title);
        base.tool_surface = projection.presentation.surface;
        base.tool_icon.clone_from(&projection.presentation.icon);
        base.tool_source.clone_from(&projection.presentation.source);
        (node, base, projection)
    }

    /// An `mcpToolCall` or `dynamicToolCall` item. Returns the line a subagent shows while
    /// it runs.
    pub(super) fn dynamic_tool(
        &mut self,
        item: &Value,
        ended: Option<Status>,
        now: DateTimeUtc,
    ) -> (Vec<Update>, String) {
        let status = ended.unwrap_or_else(|| item_status(item));
        let (node, base, projection) = self.dynamic_parts(item, status, now);
        let line = base
            .title
            .clone()
            .unwrap_or_else(|| projection.name.clone());
        let tool = turn_item!(base, DynamicTool(OrchestrationV2TurnItemDynamicTool) {
            tool_name: Some(projection.name),
            viewed_image_path: None,
            viewed_image_dimensions: None,
            input: projection.input,
            output: projection.output,
            output_omitted: None,
            output_expired: None,
        });
        (vec![node, self.scope.item_update(tool)], line)
    }

    /// An image Codex looked at, as a `view_image` tool call.
    fn image_view(&mut self, item: &Value, now: DateTimeUtc) -> Vec<Update> {
        let path = owned(item, "path").unwrap_or_default();
        let call = json!({
            "type": "dynamicToolCall",
            "id": item.get("id"),
            "tool": "view_image",
            "arguments": {"path": path},
            "status": "completed",
        });
        let (node, base, projection) = self.dynamic_parts(&call, Status::Completed, now);
        let tool = turn_item!(base, DynamicTool(OrchestrationV2TurnItemDynamicTool) {
            tool_name: Some(projection.name),
            viewed_image_path: Some(path),
            viewed_image_dimensions: None,
            input: projection.input,
            output: projection.output,
            output_omitted: None,
            output_expired: None,
        });
        vec![node, self.scope.item_update(tool)]
    }

    /// An `imageGeneration` item, shown as the `image_gen.imagegen` tool.
    pub(super) fn image_generation(
        &mut self,
        item: &Value,
        completed: bool,
        now: DateTimeUtc,
    ) -> Vec<Update> {
        let cancelled = completed && str_of(item, "status") == Some("cancelled");
        let failed = str_of(item, "status") == Some("failed")
            || item
                .get("failure")
                .is_some_and(|failure| !failure.is_null());
        let status = if cancelled {
            Status::Cancelled
        } else if !completed {
            Status::Running
        } else if failed {
            Status::Failed
        } else {
            Status::Completed
        };
        let mut arguments = serde_json::Map::new();
        for (from, to) in [
            ("revisedPrompt", "prompt"),
            ("transparentBackground", "transparent_background"),
        ] {
            if let Some(value) = item.get(from).filter(|value| !value.is_null()) {
                arguments.insert(to.to_owned(), value.clone());
            }
        }
        let output = completed.then(|| {
            let mut output = serde_json::Map::new();
            output.insert(
                "status".to_owned(),
                item.get("status").cloned().unwrap_or_default(),
            );
            for key in ["savedPath", "failure"] {
                if let Some(value) = item.get(key).filter(|value| !value.is_null()) {
                    output.insert(key.to_owned(), value.clone());
                }
            }
            Value::Object(output)
        });
        let call = json!({
            "type": "dynamicToolCall",
            "id": item.get("id"),
            "namespace": "image_gen",
            "tool": "imagegen",
            "arguments": arguments,
        });
        let (node, mut base, projection) = self.dynamic_parts(&call, status, now);
        base.title = Some("Generate image".to_owned());
        let tool = turn_item!(base, DynamicTool(OrchestrationV2TurnItemDynamicTool) {
            tool_name: Some(projection.name),
            viewed_image_path: None,
            viewed_image_dimensions: None,
            input: projection.input,
            output: output,
            output_omitted: None,
            output_expired: None,
        });
        vec![node, self.scope.item_update(tool)]
    }

    /// The row of a context compaction.
    pub(super) fn compaction(&mut self, item_id: &str, status: Status, at: DateTimeUtc) -> Update {
        let position = self.positions.get(item_id, at);
        // Codex reports the compacted size in a usage update just before `item/completed`.
        let latest = self
            .context_usage
            .as_ref()
            .map(|usage| (usage.used_tokens, self.usage_updates));
        let before = if status == Status::Running {
            let before = latest.or_else(|| {
                let usage = self.provider_thread.context_usage.as_ref()?;
                Some((usage.used_tokens, 0))
            });
            self.work.compactions.insert(item_id.to_owned(), before);
            before
        } else {
            self.work.compactions.shift_remove(item_id).flatten()
        };
        let counts = (status == Status::Completed)
            .then(|| before.zip(latest))
            .flatten()
            .filter(|(before, latest)| before.1 != latest.1);
        let title = match status {
            Status::Running => "Compacting context",
            Status::Completed => "Context compacted",
            Status::Failed => "Context compaction failed",
            _ => "Context compaction stopped",
        };
        let scope = &self.scope;
        let mut base = scope.base(
            ids::turn_item_from_provider_item(&scope.driver, item_id),
            Some(self.node_id.clone()),
            Some(strong_ref(&scope.driver, item_id)),
            position,
            status,
            at,
        );
        base.title = Some(title.to_owned());
        let compaction = turn_item!(base, Compaction(OrchestrationV2TurnItemCompaction) {
            driver: Some(scope.driver.clone()),
            summary: None,
            before_token_count: counts.map(|(before, _)| before.0),
            after_token_count: counts.map(|(_, latest)| latest.0),
        });
        scope.item_update(compaction)
    }

    /// A line of the harness itself, such as a hook's warning.
    pub(super) fn notice(
        &mut self,
        native_item_id: &str,
        title: String,
        message: String,
        level: Option<Level>,
        now: DateTimeUtc,
    ) -> Update {
        let position = self.positions.get(native_item_id, now);
        let scope = &self.scope;
        let mut base = scope.base(
            ids::turn_item_from_provider_item(&scope.driver, native_item_id),
            Some(self.node_id.clone()),
            Some(weak_ref(&scope.driver, native_item_id)),
            position,
            Status::Completed,
            position.started_at,
        );
        base.title = Some(title);
        let notice = turn_item!(base, SystemNotice(OrchestrationV2TurnItemSystemNotice) {
            message: message,
            level: level,
            mcp_sign_in: None,
        });
        scope.item_update(notice)
    }

    fn plan_id(&mut self, native_item_id: &str, ids_source: &dyn IdSource) -> Option<PlanId> {
        if let Some(id) = self.work.plan_ids.get(native_item_id) {
            return Some(id.clone());
        }
        let allocated = ids_source.allocate(IdRequest::Plan {
            thread_id: &self.scope.thread_id,
            run_id: self.scope.run_id.as_ref(),
            driver: &self.scope.driver,
        });
        match PlanId::new(allocated) {
            Ok(id) => {
                self.work
                    .plan_ids
                    .insert(native_item_id.to_owned(), id.clone());
                Some(id)
            }
            Err(error) => {
                tracing::warn!(%error, "no plan id");
                None
            }
        }
    }

    /// The plan Codex proposes, as streamed so far.
    fn proposed_plan(
        &mut self,
        item_id: &str,
        markdown: &str,
        completed: bool,
        ids_source: &dyn IdSource,
        now: DateTimeUtc,
    ) -> Vec<Update> {
        let Some(plan_id) = self.plan_id(item_id, ids_source) else {
            return Vec::new();
        };
        let status = match (completed, self.unsuccessful) {
            (false, _) => Status::Running,
            (true, false) => Status::Completed,
            (true, true) => Status::Interrupted,
        };
        let base = self.base(item_id, status, now);
        let node = self.node(
            item_id,
            NodeKind::Plan,
            status,
            base.started_at.unwrap_or(now),
            now,
        );
        let plan =
            OrchestrationV2PlanArtifact::ProposedPlan(OrchestrationV2PlanArtifactProposedPlan {
                id: plan_id.clone(),
                thread_id: self.scope.thread_id.clone(),
                run_id: self.scope.run_id.clone(),
                node_id: ids::node_from_provider_item(&self.scope.driver, item_id),
                // A finished proposal stays active until Implement consumes it.
                status: PlanStatus::Active,
                detail_in_turn_item: None,
                kind: Default::default(),
                markdown: markdown.to_owned(),
            });
        let item = turn_item!(base, ProposedPlan(OrchestrationV2TurnItemProposedPlan) {
            plan_id: plan_id,
            markdown: markdown.to_owned(),
            streaming: !completed,
        });
        vec![node, self.plan_update(plan), self.scope.item_update(item)]
    }

    fn plan_update(&self, plan: OrchestrationV2PlanArtifact) -> Update {
        Update::PlanUpdated {
            driver: self.scope.driver.clone(),
            plan: Box::new(plan),
        }
    }

    /// The todo list of `turn/plan/updated`: each update is a complete snapshot.
    fn todo_list(
        &mut self,
        steps: Vec<OrchestrationV2PlanStep>,
        explanation: Option<String>,
        ids_source: &dyn IdSource,
        now: DateTimeUtc,
    ) -> Vec<Update> {
        let item_id = format!("turn-plan:{}", self.native_id);
        let Some(plan_id) = self.plan_id(&item_id, ids_source) else {
            return Vec::new();
        };
        let base = self.base(&item_id, Status::Completed, now);
        let node = self.node(
            &item_id,
            NodeKind::TodoList,
            Status::Completed,
            base.started_at.unwrap_or(now),
            now,
        );
        let plan = OrchestrationV2PlanArtifact::TodoList(OrchestrationV2PlanArtifactTodoList {
            id: plan_id.clone(),
            thread_id: self.scope.thread_id.clone(),
            run_id: self.scope.run_id.clone(),
            node_id: ids::node_from_provider_item(&self.scope.driver, &item_id),
            status: PlanStatus::Active,
            detail_in_turn_item: None,
            kind: Default::default(),
            steps: steps.clone(),
            explanation: explanation.clone(),
            reported_by_run_id: None,
        });
        let item = turn_item!(base, TodoList(OrchestrationV2TurnItemTodoList) {
            plan_id: plan_id,
            steps: steps,
            explanation: explanation,
        });
        vec![node, self.plan_update(plan), self.scope.item_update(item)]
    }

    /// Assistant text: node, message once it is complete, and item.
    pub(super) fn answer(
        &mut self,
        item_id: &str,
        text: &str,
        completed: bool,
        interrupted: bool,
        discarded: bool,
        now: DateTimeUtc,
    ) -> Vec<Update> {
        let status = if discarded {
            Status::Cancelled
        } else if interrupted {
            Status::Interrupted
        } else if completed {
            Status::Completed
        } else {
            Status::Running
        };
        let base = self.base(item_id, status, now);
        let started_at = base.started_at.unwrap_or(now);
        let node = self.node(item_id, NodeKind::AssistantMessage, status, started_at, now);
        let message_id = ids::message_from_provider_item(&self.scope.driver, item_id);
        let mut updates = vec![node];
        if completed && !discarded {
            let mut message = agent_message(
                message_id.clone(),
                self.scope.thread_id.clone(),
                Role::Assistant,
                text,
                now,
            );
            message.run_id = self.scope.run_id.clone();
            message.node_id = base.node_id.clone();
            message.created_at = started_at;
            updates.push(Update::MessageUpdated {
                driver: self.scope.driver.clone(),
                message: Box::new(message),
            });
        }
        let phase = self.text.phases.get(item_id).copied();
        let delivery = self.text.async_ids.contains(item_id).then_some(lit::Async);
        let item = turn_item!(base, AssistantMessage(OrchestrationV2TurnItemAssistantMessage) {
            phase: phase,
            delivery: delivery,
            message_id: message_id,
            text: text.to_owned(),
            text_omitted: None,
            attachments: None,
            media_sizes: None,
            streaming: !completed,
        });
        updates.push(self.scope.item_update(item));
        updates
    }

    /// Writes a streamed or completed reply, leaving out repeats of a final answer.
    fn reply(
        &mut self,
        item_id: &str,
        text: &str,
        completed: bool,
        discarded: bool,
        now: DateTimeUtc,
    ) -> Vec<Update> {
        let final_answer = self.text.final_answers.contains(item_id);
        if final_answer && !discarded {
            // Models of other vendors leave every message untagged; only a tagged final
            // answer can be a retry.
            let tagged = self.text.phases.get(item_id) == Some(&Phase::FinalAnswer);
            let earlier = !self.text.completed_finals.is_empty();
            let duplicate = completed
                && earlier
                && (text.is_empty() || (tagged && self.text.completed_finals.contains(text)));
            let deferred = tagged
                && !completed
                && (earlier
                    || self.text.final_answers.first().map(String::as_str) != Some(item_id));
            if duplicate || deferred {
                return Vec::new();
            }
        }
        let interrupted = completed && self.unsuccessful;
        let updates = self.answer(item_id, text, completed, interrupted, discarded, now);
        if final_answer && completed && !discarded {
            self.work.images.answer = Some(Answer {
                id: item_id.to_owned(),
                text: text.to_owned(),
                interrupted,
            });
            self.text.completed_finals.insert(text.to_owned());
        }
        updates
    }

    /// One part of the reasoning, under its buffer key.
    fn reasoning(
        &mut self,
        key: &str,
        text: &str,
        completed: bool,
        now: DateTimeUtc,
    ) -> Vec<Update> {
        let Some(part) = self.text.reasoning_parts.get(key) else {
            return Vec::new();
        };
        let native = strong_ref(&self.scope.driver, &part.item_id);
        let status = if completed {
            Status::Completed
        } else {
            Status::Running
        };
        let mut base = self.base(key, status, now);
        base.native_item_ref = Some(native.clone());
        let started_at = base.started_at.unwrap_or(now);
        let scope = &self.scope;
        let mut node = scope.node(
            ids::node_from_provider_item(&scope.driver, key),
            NodeKind::Reasoning,
            status,
            Some(native),
            started_at,
            now,
        );
        if self.unsuccessful {
            base.status = Status::Interrupted;
            node.status = crate::sessions::bridge::node_status(Status::Interrupted);
        }
        let item = turn_item!(base, Reasoning(OrchestrationV2TurnItemReasoning) {
            text: text.to_owned(),
            text_omitted: None,
            streaming: !completed,
        });
        vec![scope.node_update(node), scope.item_update(item)]
    }

    /// The buffer key of a part of an item's reasoning.
    fn reasoning_key(&mut self, item_id: &str, summary: bool, index: u64) -> String {
        let key = json!([
            self.native_id,
            item_id,
            if summary { "summary" } else { "content" },
            index
        ])
        .to_string();
        self.text
            .reasoning_parts
            .entry(key.clone())
            .or_insert_with(|| super::turns::ReasoningPart {
                item_id: item_id.to_owned(),
                summary,
                index,
            });
        key
    }

    /// Ends the reasoning of a completed item with the whole text of each part.
    fn complete_reasoning(&mut self, item: &Value, now: DateTimeUtc) -> Vec<Update> {
        let item_id = str_of(item, "id").unwrap_or_default();
        let parts_of = |summary: bool| {
            item.get(if summary { "summary" } else { "content" })
                .and_then(Value::as_array)
        };
        for summary in [true, false] {
            for index in 0..parts_of(summary).map_or(0, Vec::len) {
                self.reasoning_key(item_id, summary, index as u64);
            }
        }
        let keys: Vec<(String, bool, u64)> = self
            .text
            .reasoning_parts
            .iter()
            .filter(|(_, part)| part.item_id == item_id)
            .map(|(key, part)| (key.clone(), part.summary, part.index))
            .collect();
        let mut updates = Vec::new();
        for (key, summary, index) in keys {
            let whole = parts_of(summary)
                .and_then(|parts| parts.get(usize::try_from(index).ok()?))
                .and_then(Value::as_str)
                .filter(|text| !text.is_empty());
            let text = self.text.reasoning.finish(&key, whole).unwrap_or_default();
            if !text.is_empty() {
                updates.extend(self.reasoning(&key, &text, true, now));
            }
            self.text.reasoning_parts.shift_remove(&key);
        }
        updates
    }

    /// When streamed text is next to be written.
    pub(super) fn text_deadline(&self) -> Option<Instant> {
        [
            self.text.answers.due(),
            self.text.reasoning.due(),
            self.text.plans.due(),
        ]
        .into_iter()
        .flatten()
        .min()
    }

    /// Writes the streamed text that is due.
    pub(super) fn write_due_text(
        &mut self,
        due: Instant,
        ids_source: &dyn IdSource,
        now: DateTimeUtc,
    ) -> Vec<Update> {
        let mut updates = Vec::new();
        for (id, text) in self.text.answers.take_due(due) {
            updates.extend(self.reply(&id, &text, false, false, now));
        }
        for (key, text) in self.text.reasoning.take_due(due) {
            updates.extend(self.reasoning(&key, &text, false, now));
        }
        for (id, text) in self.text.plans.take_due(due) {
            updates.extend(self.proposed_plan(&id, &text, false, ids_source, now));
        }
        updates
    }

    /// Completes what still streams at the end of the turn. Replies that never completed and
    /// that a later reply superseded (as after a silent stream retry) are dropped.
    pub(super) fn end_text(
        &mut self,
        reported: &HashSet<String>,
        ids_source: &dyn IdSource,
        now: DateTimeUtc,
    ) -> Vec<Update> {
        let mut updates = Vec::new();
        for (id, text) in self.text.answers.finish_all() {
            let discarded = !reported.contains(&id)
                && self
                    .text
                    .latest_reply
                    .as_ref()
                    .is_some_and(|latest| *latest != id)
                && !self.text.async_ids.contains(&id);
            let text = if discarded { "" } else { &text };
            updates.extend(self.reply(&id, text, true, discarded, now));
        }
        for (key, text) in self.text.reasoning.finish_all() {
            updates.extend(self.reasoning(&key, &text, true, now));
        }
        for (id, text) in self.text.plans.finish_all() {
            updates.extend(self.proposed_plan(&id, &text, true, ids_source, now));
        }
        self.text.reasoning_parts.clear();
        updates
    }

    /// The reply that carries the embeds of the images this turn saved.
    pub(super) fn project_images(&mut self, now: DateTimeUtc) -> Vec<Update> {
        let Some(first) = self.work.images.saved.keys().next() else {
            return Vec::new();
        };
        let answer = self.work.images.answer.clone();
        let shown = answer.as_ref().map_or("", |answer| answer.text.as_str());
        let text =
            images::append_embeds(shown, self.work.images.saved.values().map(String::as_str));
        if text == shown {
            self.work.images.saved.clear();
            return Vec::new();
        }
        let message = Answer {
            id: answer.as_ref().map_or_else(
                || format!("generated-image-message:{first}"),
                |a| a.id.clone(),
            ),
            text,
            interrupted: answer.is_some_and(|answer| answer.interrupted),
        };
        let updates = self.answer(
            &message.id,
            &message.text,
            true,
            message.interrupted,
            false,
            now,
        );
        self.work.images.answer = Some(message);
        self.work.images.saved.clear();
        updates
    }

    /// Tells the run whether image work goes on.
    pub(super) fn image_work(&mut self, pending: bool) -> Option<Update> {
        if self.work.images.pending == pending {
            return None;
        }
        self.work.images.pending = pending;
        Some(Update::BackgroundWorkUpdated {
            driver: self.scope.driver.clone(),
            provider_turn_id: self.scope.provider_turn_id.clone(),
            pending,
        })
    }

    /// Ends the images still being generated: their turn did not complete.
    pub(super) fn end_images(&mut self, now: DateTimeUtc) -> Vec<Update> {
        let mut updates = Vec::new();
        for (_, mut item) in std::mem::take(&mut self.work.images.running) {
            if let Some(item) = item.as_object_mut() {
                item.insert("status".to_owned(), "cancelled".into());
            }
            updates.extend(self.image_generation(&item, true, now));
        }
        updates.extend(self.image_work(false));
        self.work.images = Images::default();
        updates
    }

    /// Commands Codex left without `item/completed`, ended so that no card runs forever.
    pub(super) fn end_commands(
        &mut self,
        status: Status,
        at: DateTimeUtc,
        only: Option<&HashSet<String>>,
    ) -> Vec<Update> {
        let ids_of: Vec<(String, Command)> = self
            .work
            .commands
            .iter()
            .filter(|(id, _)| only.is_none_or(|only| only.contains(*id)))
            .map(|(id, command)| (id.clone(), command.clone()))
            .collect();
        let mut updates = Vec::new();
        for (id, command) in ids_of {
            let (node, base) = self.tool(&id, status, at);
            let item = turn_item!(base, CommandExecution(OrchestrationV2TurnItemCommandExecution) {
                input: command.command,
                description: None,
                output: command.output,
                output_omitted: None,
                output_indicates_failure: None,
                exit_code: None,
                monitor: None,
                completion_wake: None,
            });
            updates.push(node);
            updates.push(self.scope.item_update(item));
        }
        updates
    }

    /// Tool calls Codex left without a result. A persistent one outlives a completed turn.
    pub(super) fn end_tools(
        &mut self,
        status: Status,
        at: DateTimeUtc,
        include_persistent: bool,
    ) -> Vec<Update> {
        let ended: Vec<Value> = self
            .work
            .tools
            .values()
            .filter(|item| include_persistent || !is_persistent(item))
            .cloned()
            .collect();
        let mut updates = Vec::new();
        for item in ended {
            updates.extend(self.dynamic_tool(&item, Some(status), at).0);
        }
        self.work
            .tools
            .retain(|_, item| !include_persistent && is_persistent(item));
        updates
    }

    /// Searches and file changes still open end with the turn.
    pub(super) fn end_searches_and_changes(
        &mut self,
        status: Status,
        at: DateTimeUtc,
    ) -> Vec<Update> {
        let mut updates = Vec::new();
        for (_, item) in std::mem::take(&mut self.work.web_searches) {
            updates.extend(self.web_search(&item, status, at));
        }
        for (_, item) in std::mem::take(&mut self.work.file_changes) {
            updates.extend(self.file_change(&item, Some(status), at));
        }
        updates
    }

    /// Whether commands, tools or images still run for this turn.
    pub(super) fn has_background_work(&self) -> bool {
        !self.work.commands.is_empty()
            || !self.work.images.running.is_empty()
            || !self.work.images.saved.is_empty()
            || self.work.tools.values().any(is_persistent)
    }
}

/// Whether an item shows that the model produced output again.
fn is_output(item: &Value) -> bool {
    let has_text = |key: &str| str_of(item, key).is_some_and(|text| !text.is_empty());
    match str_of(item, "type").unwrap_or_default() {
        "commandExecution"
        | "fileChange"
        | "mcpToolCall"
        | "dynamicToolCall"
        | "collabAgentToolCall"
        | "webSearch"
        | "imageView"
        | "imageGeneration"
        | "sleep" => true,
        "agentMessage" | "plan" => has_text("text"),
        "reasoning" => ["summary", "content"].iter().any(|key| {
            item.get(*key)
                .and_then(Value::as_array)
                .is_some_and(|parts| {
                    parts
                        .iter()
                        .any(|part| part.as_str().is_some_and(|text| !text.is_empty()))
                })
        }),
        _ => false,
    }
}

/// How much of a background command a woken turn is told.
const WAKE_COMMAND_CHARS: usize = 200;
const WAKE_OUTPUT_CHARS: usize = 1000;

/// What a turn woken by a background command reads. The limits are UTF-16 units.
fn background_command_detail(command: &str, exit_code: Option<i64>, output: &str) -> String {
    let mut units = 0;
    let cut = command.char_indices().find(|(_, c)| {
        units += c.len_utf16();
        units > WAKE_COMMAND_CHARS
    });
    let command = match cut {
        Some((end, _)) => format!("{}...", &command[..end]),
        None => command.to_owned(),
    };
    let exit = exit_code.map_or_else(String::new, |code| format!(" (exit {code})"));
    let output = output.trim_end();
    let mut units = 0;
    let start = output
        .char_indices()
        .rev()
        .take_while(|(_, c)| {
            units += c.len_utf16();
            units <= WAKE_OUTPUT_CHARS
        })
        .last()
        .map_or(output.len(), |(start, _)| start);
    let header = format!("Background command completed{exit}: {command}");
    match &output[start..] {
        "" => header,
        tail if start > 0 => format!("{header}\n\nOutput tail:\n...{tail}"),
        tail => format!("{header}\n\nOutput tail:\n{tail}"),
    }
}

impl Turn {
    /// Asks for a turn to tell the agent that a command left behind has ended.
    fn command_wake(&self, item: &Value) -> Update {
        let command = owned(item, "command").unwrap_or_default();
        let exit_code = item.get("exitCode").and_then(Value::as_i64);
        let outcome = match exit_code {
            Some(0) => Outcome::Completed,
            None => Outcome::Unknown,
            Some(_) => Outcome::Failed,
        };
        let mut notification = background_work(&[Report {
            work: Work::Command { exit_code },
            label: Some(command.clone()),
            outcome,
        }]);
        if let Some(notification) = &mut notification {
            notification.detail = Some(command.clone());
        }
        let output = str_of(item, "aggregatedOutput").unwrap_or_default();
        Update::ContinuationRequested {
            driver: self.scope.driver.clone(),
            request: Box::new(ContinuationRequest {
                thread_id: self.scope.thread_id.clone(),
                provider_thread_id: self.scope.provider_thread_id.clone(),
                detail: Some(background_command_detail(&command, exit_code, output)),
                notification,
            }),
        }
    }
}

impl State {
    /// The active turn a notification names.
    fn running_turn(&mut self, params: &Value) -> Option<String> {
        let turn_id = str_of(params, "turnId")?;
        self.turns
            .get(turn_id)
            .is_some_and(Turn::is_active)
            .then(|| turn_id.to_owned())
    }

    /// Runs `change` on a turn and sends what it gives to its session.
    pub(super) fn on_turn(&mut self, turn_id: &str, change: impl FnOnce(&mut Turn) -> Vec<Update>) {
        let Some(turn) = self.turns.get_mut(turn_id) else {
            return;
        };
        let session = turn.session;
        let updates = change(turn);
        self.emit_all(session, updates);
    }

    pub(super) fn item_started(&mut self, params: &Value) {
        let Some(turn_id) = self.running_turn(params) else {
            return;
        };
        let item = &params["item"];
        let now = self.now();
        let started_at = millis(params, "startedAtMs").unwrap_or(now);
        let kind = str_of(item, "type").unwrap_or_default();
        let Some(id) = str_of(item, "id").map(str::to_owned) else {
            return;
        };
        match kind {
            "contextCompaction" => {
                self.on_turn(&turn_id, |turn| {
                    vec![turn.compaction(&id, Status::Running, started_at)]
                });
                return;
            }
            "userMessage" => {
                self.message_recorded(&turn_id, str_of(item, "clientId"));
                self.subagent_user_message(&turn_id, item, started_at);
                return;
            }
            "subAgentActivity" => {
                self.mark_subagent_usage(&turn_id);
                self.subagent_activity(Some(&turn_id), item);
                return;
            }
            _ => {}
        }
        // Codex opens text streams with an empty item before the first delta.
        if is_output(item) {
            self.complete_retry(&turn_id);
        }
        if kind != "reasoning"
            && let Some(turn) = self.turns.get_mut(&turn_id)
        {
            turn.positions.get(&id, started_at);
            if kind != "agentMessage" {
                turn.work.awaited = None;
            }
        }
        match kind {
            "fileChange" => self.on_turn(&turn_id, |turn| {
                let kinds = item
                    .get("changes")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(|change| {
                        Some((owned(change, "path")?, change.get("kind")?.clone()))
                    })
                    .collect();
                turn.work.file_change_kinds.insert(id.clone(), kinds);
                if !is_finished(item) {
                    turn.work.file_changes.insert(id, item.clone());
                }
                turn.file_change(item, None, now)
            }),
            "agentMessage" => {
                if let Some(turn) = self.turns.get_mut(&turn_id) {
                    let phase = turn.record_phase(&id, item);
                    if matches!(phase, None | Some(Phase::FinalAnswer)) {
                        turn.text.final_answers.insert(id);
                    }
                }
            }
            "imageGeneration" => self.on_turn(&turn_id, |turn| {
                if turn.interrupting {
                    return Vec::new();
                }
                turn.work.images.running.insert(id, item.clone());
                let mut updates = turn.image_generation(item, false, now);
                updates.extend(turn.image_work(true));
                updates
            }),
            "commandExecution" => {
                self.on_turn(&turn_id, |turn| {
                    if !is_finished(item) {
                        turn.awaits(&id);
                        turn.work.commands.insert(
                            id,
                            Command {
                                command: owned(item, "command").unwrap_or_default(),
                                output: owned(item, "aggregatedOutput"),
                                process_id: owned(item, "processId"),
                            },
                        );
                    }
                    turn.command(item, now)
                });
                self.subagent_progress(&turn_id, str_of(item, "command").unwrap_or_default());
            }
            "mcpToolCall" | "dynamicToolCall" => {
                let mut line = String::new();
                self.on_turn(&turn_id, |turn| {
                    if !is_finished(item) {
                        turn.work.tools.insert(id, item.clone());
                    }
                    let (updates, title) = turn.dynamic_tool(item, None, now);
                    line = title;
                    updates
                });
                self.subagent_progress(&turn_id, &line);
            }
            "webSearch" => self.on_turn(&turn_id, |turn| {
                turn.work.web_searches.insert(id, item.clone());
                turn.web_search(item, Status::Running, now)
            }),
            _ => {}
        }
    }

    pub(super) fn item_completed(&mut self, params: &Value) {
        let item = &params["item"];
        let kind = str_of(item, "type").unwrap_or_default();
        let turn_id = str_of(params, "turnId").unwrap_or_default().to_owned();
        if kind == "contextCompaction"
            && let Some(thread_id) = str_of(params, "threadId")
        {
            self.compacted.insert(thread_id.to_owned());
        }
        if matches!(kind, "subAgentActivity" | "collabAgentToolCall")
            && self
                .turns
                .get(&turn_id)
                .is_some_and(|turn| turn.unsuccessful)
        {
            return;
        }
        // Child lifecycle notifications outlive the parent's turn. An unknown child that was
        // interacted with still needs it, to register on this session.
        if kind == "subAgentActivity" {
            let activity = str_of(item, "kind");
            let child = str_of(item, "agentThreadId").unwrap_or_default();
            if activity != Some("started")
                && (activity != Some("interacted") || self.subagents.knows(child))
            {
                self.subagent_activity(None, item);
                return;
            }
        }
        if kind == "collabAgentToolCall" && str_of(item, "tool") != Some("spawnAgent") {
            self.subagent_states(item);
            return;
        }
        let Some(turn) = self
            .turns
            .get_mut(&turn_id)
            .filter(|turn| turn.is_routable())
        else {
            return;
        };
        let settled = !turn.is_active();
        let now = self.shared.env.clock.now();
        let completed_at = millis(params, "completedAtMs").unwrap_or(now);
        let Some(id) = str_of(item, "id").map(str::to_owned) else {
            return;
        };
        // A reply that does not stream carries its first text only on completion.
        if !settled && matches!(kind, "agentMessage" | "plan" | "reasoning") && is_output(item) {
            self.complete_retry(&turn_id);
        }
        match kind {
            "reasoning" => self.on_turn(&turn_id, |turn| turn.complete_reasoning(item, now)),
            "contextCompaction" => self.on_turn(&turn_id, |turn| {
                vec![turn.compaction(&id, Status::Completed, completed_at)]
            }),
            "userMessage" => {
                self.message_recorded(&turn_id, str_of(item, "clientId"));
                self.subagent_user_message(&turn_id, item, now);
            }
            "commandExecution" => self.command_completed(&turn_id, &id, item),
            "mcpToolCall" | "dynamicToolCall" => {
                self.on_turn(&turn_id, |turn| {
                    turn.work.tools.shift_remove(&id);
                    turn.dynamic_tool(item, None, now).0
                });
                if settled {
                    self.release_if_idle(&turn_id);
                }
            }
            "fileChange" => self.on_turn(&turn_id, |turn| {
                turn.work.file_change_kinds.remove(&id);
                turn.work.file_changes.shift_remove(&id);
                turn.file_change(item, None, now)
            }),
            "webSearch" => self.on_turn(&turn_id, |turn| {
                turn.work.web_searches.shift_remove(&id);
                turn.web_search(item, Status::Completed, now)
            }),
            "plan" => {
                let ids_source = self.shared.env.ids.clone();
                self.on_turn(&turn_id, |turn| {
                    let whole = str_of(item, "text").filter(|text| !text.is_empty());
                    let text = turn.text.plans.finish(&id, whole).unwrap_or_default();
                    turn.proposed_plan(&id, &text, true, ids_source.as_ref(), now)
                });
            }
            "collabAgentToolCall" => {
                self.mark_subagent_usage(&turn_id);
                self.subagent_spawned(&turn_id, item);
                self.subagent_states(item);
            }
            "subAgentActivity" => {
                self.mark_subagent_usage(&turn_id);
                self.subagent_activity(Some(&turn_id), item);
            }
            "imageGeneration" => {
                self.on_turn(&turn_id, |turn| {
                    if turn.interrupting {
                        return Vec::new();
                    }
                    let mut updates = turn.image_generation(item, true, now);
                    let saved = str_of(item, "savedPath").filter(|path| !path.trim().is_empty());
                    let failed = item
                        .get("failure")
                        .is_some_and(|failure| !failure.is_null());
                    if let Some(saved) = saved
                        && str_of(item, "status") == Some("completed")
                        && !failed
                    {
                        turn.work.images.saved.insert(id.clone(), saved.to_owned());
                    }
                    if settled {
                        updates.extend(turn.project_images(now));
                    }
                    turn.work.images.running.shift_remove(&id);
                    let pending =
                        !turn.work.images.running.is_empty() || !turn.work.images.saved.is_empty();
                    updates.extend(turn.image_work(pending));
                    updates
                });
                if settled {
                    self.release_if_idle(&turn_id);
                }
            }
            "imageView" => self.on_turn(&turn_id, |turn| turn.image_view(item, now)),
            "agentMessage" => {
                if str_of(item, "delivery") == Some("async")
                    && item
                        .get("questions")
                        .and_then(Value::as_array)
                        .is_some_and(|questions| !questions.is_empty())
                {
                    self.ask_by_message(&turn_id, &id, item);
                    if let Some(turn) = self.turns.get_mut(&turn_id) {
                        turn.text.final_answers.shift_remove(&id);
                    }
                    return;
                }
                let mut result = None;
                self.on_turn(&turn_id, |turn| {
                    let (updates, shown) = turn.complete_reply(&id, item, now);
                    result = shown;
                    updates
                });
                if let Some(text) = result {
                    self.subagent_result(&turn_id, text);
                }
            }
            _ => {}
        }
    }

    fn command_completed(&mut self, turn_id: &str, id: &str, item: &Value) {
        let now = self.now();
        let user_stopped = self.user_stopped.remove(id);
        let Some(turn) = self.turns.get_mut(turn_id) else {
            return;
        };
        if turn.work.closed_commands.contains(id) {
            return;
        }
        let settled = !turn.is_active();
        let session = turn.session;
        // Its run stopped listening once the command settled, so the result is the session's.
        let session_scoped = turn.work.unknown_commands.remove(id);
        let mut updates = turn.command(item, now);
        if session_scoped {
            for update in &mut updates {
                if let Update::TurnItemUpdated { session_scoped, .. } = update {
                    *session_scoped = Some(true);
                }
            }
        }
        turn.work.commands.shift_remove(id);
        let awaited = turn.work.awaited.take_if(|awaited| awaited.command == id);
        // Another one that runs beside it.
        if awaited.is_some()
            && let Some(other) = turn.work.commands.keys().last().cloned()
        {
            turn.awaits(&other);
        }
        let drained = turn.work.commands.is_empty();
        let wake = settled
            && turn.subagent.is_none()
            && !user_stopped
            && !turn.interrupting
            && turn.work.offered.insert(id.to_owned());
        let request = wake.then(|| turn.command_wake(item));
        self.emit_all(session, updates);
        if let Some(request) = request {
            self.emit(session, request);
        }
        if settled && drained {
            self.release_if_idle(turn_id);
        }
    }

    pub(super) fn agent_delta(&mut self, params: &Value) {
        let (Some(turn_id), Some(item_id), Some(delta)) = (
            str_of(params, "turnId"),
            str_of(params, "itemId"),
            str_of(params, "delta"),
        ) else {
            return;
        };
        if delta.is_empty() || !self.turns.get(turn_id).is_some_and(Turn::is_active) {
            return;
        }
        self.complete_retry(turn_id);
        if let Some(turn) = self.turns.get_mut(turn_id) {
            // Whitespace alone shows nothing, so it must not supersede a reply that did.
            if !turn.text.async_ids.contains(item_id) && !delta.trim().is_empty() {
                turn.text.latest_reply = Some(item_id.to_owned());
            }
            turn.text.answers.append(item_id, delta, Instant::now());
        }
    }

    pub(super) fn reasoning_delta(&mut self, params: &Value, summary: bool) {
        let Some(turn_id) = self.running_turn(params) else {
            return;
        };
        let index = if summary {
            "summaryIndex"
        } else {
            "contentIndex"
        };
        let (Some(item_id), Some(delta)) = (str_of(params, "itemId"), str_of(params, "delta"))
        else {
            return;
        };
        if delta.is_empty() {
            return;
        }
        let index = params.get(index).and_then(Value::as_u64).unwrap_or(0);
        self.complete_retry(&turn_id);
        let now = self.now();
        if let Some(turn) = self.turns.get_mut(&turn_id) {
            let key = turn.reasoning_key(item_id, summary, index);
            // Reserves the position, so that later tools stay after it.
            turn.positions.get(&key, now);
            turn.text.reasoning.append(&key, delta, Instant::now());
        }
    }

    pub(super) fn plan_delta(&mut self, params: &Value) {
        let Some(turn_id) = self.running_turn(params) else {
            return;
        };
        let (Some(item_id), Some(delta)) = (str_of(params, "itemId"), str_of(params, "delta"))
        else {
            return;
        };
        if delta.is_empty() {
            return;
        }
        self.complete_retry(&turn_id);
        if let Some(turn) = self.turns.get_mut(&turn_id) {
            turn.text.plans.append(item_id, delta, Instant::now());
        }
    }

    pub(super) fn output_delta(&mut self, params: &Value) {
        let (Some(turn_id), Some(item_id), Some(chunk)) = (
            str_of(params, "turnId"),
            str_of(params, "itemId"),
            str_of(params, "delta"),
        ) else {
            return;
        };
        // Background commands write after their turn settled.
        let turn = self.turns.get_mut(turn_id);
        let Some(turn) = turn.filter(|turn| turn.is_routable()) else {
            return;
        };
        if let Some(awaited) = &mut turn.work.awaited
            && awaited.command == item_id
        {
            awaited.quiet_since = Some(Instant::now());
        }
        let update = Update::CommandOutputDelta {
            driver: turn.scope.driver.clone(),
            thread_id: turn.scope.thread_id.clone(),
            item_id: ids::turn_item_from_provider_item(&turn.scope.driver, item_id),
            chunk: chunk.to_owned(),
            replace: None,
        };
        let session = turn.session;
        self.emit(session, update);
    }

    /// Codex looks again at a command it left running.
    pub(super) fn command_looked_at(&mut self, params: &Value) {
        let Some(turn_id) = self.running_turn(params) else {
            return;
        };
        if let Some(turn) = self.turns.get_mut(&turn_id)
            && let Some(id) = str_of(params, "itemId")
            && turn.work.commands.contains_key(id)
        {
            turn.awaits(id);
        }
    }

    pub(super) fn plan_updated(&mut self, params: &Value) {
        let Some(turn_id) = self.running_turn(params) else {
            return;
        };
        let explanation = str_of(params, "explanation")
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .map(str::to_owned);
        let plan = params
            .get("plan")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or_default();
        if !plan.is_empty() || explanation.is_some() {
            self.complete_retry(&turn_id);
        }
        let steps: Vec<OrchestrationV2PlanStep> = plan
            .iter()
            .enumerate()
            .map(|(index, step)| {
                let number = index + 1;
                OrchestrationV2PlanStep {
                    id: format!("step-{number}"),
                    text: str_of(step, "step")
                        .map(str::trim)
                        .filter(|text| !text.is_empty())
                        .map_or_else(|| format!("Step {number}"), str::to_owned),
                    status: match str_of(step, "status") {
                        Some("completed") => OrchestrationV2PlanStepStatus::Completed,
                        Some("inProgress") => OrchestrationV2PlanStepStatus::Running,
                        _ => OrchestrationV2PlanStepStatus::Pending,
                    },
                    duration_anchor_at: None,
                    duration_ms: None,
                }
            })
            .collect();
        let now = self.now();
        let ids_source = self.shared.env.ids.clone();
        self.on_turn(&turn_id, |turn| {
            turn.todo_list(steps, explanation, ids_source.as_ref(), now)
        });
    }

    /// Why Codex's own review denied a command, shown as that command's output.
    pub(super) fn review_completed(&mut self, params: &Value) {
        let review = &params["review"];
        let rationale = str_of(review, "rationale").map(str::trim);
        let (Some("denied"), Some(rationale), Some(target), Some(turn_id)) = (
            str_of(review, "status"),
            rationale.filter(|text| !text.is_empty()),
            str_of(params, "targetItemId"),
            str_of(params, "turnId"),
        ) else {
            return;
        };
        if let Some(turn) = self
            .turns
            .get_mut(turn_id)
            .filter(|turn| turn.is_routable())
        {
            turn.work.auto_review_denials.insert(
                target.to_owned(),
                format!("Auto-review denied this command: {rationale}"),
            );
        }
    }

    /// A hook's warnings, and the reason a hook stopped the turn.
    pub(super) fn hook_completed(&mut self, params: &Value) {
        let Some(turn_id) = self.running_turn(params) else {
            return;
        };
        let run = &params["run"];
        let thread_id = str_of(params, "threadId");
        let now = self.now();
        self.on_turn(&turn_id, |turn| {
            if Some(turn.native_thread_id.as_str()) != thread_id {
                return Vec::new();
            }
            let event = str_of(run, "eventName").unwrap_or_default();
            let source = str_of(run, "source").unwrap_or_default();
            let label = if source.is_empty() {
                format!("{event} hook")
            } else {
                format!("{event} hook ({source})")
            };
            let entries = run
                .get("entries")
                .and_then(Value::as_array)
                .map(Vec::as_slice)
                .unwrap_or_default();
            let text_of = |kind: &str| {
                entries
                    .iter()
                    .filter(|entry| str_of(entry, "kind") == Some(kind))
                    .filter_map(|entry| str_of(entry, "text"))
                    .map(|text| plain_text(text).trim().to_owned())
                    .filter(|text| !text.is_empty())
                    .collect::<Vec<_>>()
                    .join("\n")
            };
            let mut updates = Vec::new();
            let warning = text_of("warning");
            if !warning.is_empty() {
                // The run id names the handler, not the run: a hook firing twice needs two items.
                let id = format!(
                    "hook-warning:{}:{}:{}",
                    turn.scope.provider_turn_id,
                    str_of(run, "id").unwrap_or_default(),
                    turn.positions.len(),
                );
                updates.push(turn.notice(&id, label.clone(), warning, None, now));
            }
            let reason = text_of("stop");
            if str_of(run, "status") == Some("stopped") && !reason.is_empty() {
                turn.hook_stop_reason = Some(format!("{label}: {reason}"));
            }
            updates
        });
    }
}

/// Colours and the cursor, erase and mode controls a saved transcript cannot replay, plus charset
/// designations and cursor save/restore and keypad modes.
static ESCAPES: LazyLock<Regex> = LazyLock::new(|| {
    #[allow(clippy::expect_used)]
    Regex::new(r"\x1b(?:\[[0-?]*[ -/]*[@-~]|[ -/]+[0-~]|[78=>])").expect("constant pattern")
});

fn plain_text(text: &str) -> std::borrow::Cow<'_, str> {
    ESCAPES.replace_all(text, "")
}

impl Turn {
    /// Notes the phase and delivery of a reply, and returns its phase.
    fn record_phase(&mut self, id: &str, item: &Value) -> Option<Phase> {
        let phase = match str_of(item, "phase") {
            Some("commentary") => Some(Phase::Commentary),
            Some("partial_answer") => Some(Phase::PartialAnswer),
            Some("final_answer") => Some(Phase::FinalAnswer),
            _ => None,
        };
        if let Some(phase) = phase {
            self.text.phases.insert(id.to_owned(), phase);
        }
        if str_of(item, "delivery") == Some("async") {
            self.text.async_ids.insert(id.to_owned());
        }
        phase
    }

    /// A completed reply. Also returns the text to show as a subagent's result, if this is
    /// its answer.
    fn complete_reply(
        &mut self,
        id: &str,
        item: &Value,
        now: DateTimeUtc,
    ) -> (Vec<Update>, Option<String>) {
        let text = owned(item, "text").unwrap_or_default();
        let phase = self.record_phase(id, item);
        // An empty completion replaces nothing, so it must not supersede a reply that showed.
        if !self.text.async_ids.contains(id) && !text.trim().is_empty() {
            self.text.latest_reply = Some(id.to_owned());
        }
        let final_answer = matches!(phase, None | Some(Phase::FinalAnswer));
        if final_answer {
            self.text.final_answers.insert(id.to_owned());
        }
        let first = self.text.completed_finals.is_empty();
        let repeated =
            phase == Some(Phase::FinalAnswer) && self.text.completed_finals.contains(&text);
        let updates = self.reply(id, &text, true, false, now);
        self.text.answers.finish(id, None);
        self.text.final_answers.shift_remove(id);
        let shown = !final_answer || first || (!text.is_empty() && !repeated);
        let result = (shown && final_answer && self.subagent.is_some()).then_some(text);
        (updates, result)
    }
}
