//! One native turn, from the prompt to its terminal: what the program says in it becomes the
//! provider turn's items.

use std::time::Duration;

use indexmap::IndexMap;
use serde_json::Value;
use tokio::time::Instant;
use vanish_claude::event::{Channel, Failure as ProgramFailure, FailureClass, Status, ToolCall};
use vanish_contracts::{
    DateTimeUtc, MessageId, MonitorNotificationSourcePullRequestSectionOutcome, NodeId,
    OrchestrationV2ExecutionNodeKind, OrchestrationV2ExecutionNodeStatus,
    OrchestrationV2NativeRefStrength, OrchestrationV2NotificationSource,
    OrchestrationV2PlanArtifact, OrchestrationV2PlanArtifactProposedPlan,
    OrchestrationV2PlanArtifactProposedPlanStatus, OrchestrationV2PlanArtifactTodoList,
    OrchestrationV2PlanStep, OrchestrationV2PlanStepStatus, OrchestrationV2ProviderFailure,
    OrchestrationV2ProviderFailureClass, OrchestrationV2ProviderRetry,
    OrchestrationV2ProviderThread, OrchestrationV2ProviderTurn, OrchestrationV2ProviderTurnStatus,
    OrchestrationV2TurnItem, OrchestrationV2TurnItemAssistantMessagePhase,
    OrchestrationV2TurnItemStatus, OrchestrationV2TurnItemSystemNoticeLevel, PlanId,
    ProviderDriverKind, ProviderTurnId, RunAttemptId, RunId, SystemNotificationSource, ThreadId,
    TurnTokenUsage, lit,
};

use super::{tools, usage};
use crate::ids;
use crate::model::{IdRequest, IdSource, SteerStatus, TerminalStatus, Update};
use crate::sessions::bridge::{
    ErrorItem, Failure, ItemPositions, Position, TextBuffer, TextItem, TextKind, TurnScope,
    provider_failure, strong_ref, terminal, turn_item, weak_ref,
};

/// How often streamed text is written.
const TEXT_INTERVAL: Duration = Duration::from_millis(50);
/// How long a command may run before a message waiting on it moves it to the background: the
/// program takes about this long to register a command as one it can move.
const MOVE_GRACE: Duration = Duration::from_secs(3);
/// A command the program has not registered yet is asked for again, this often and this long.
const MOVE_RETRY: Duration = Duration::from_secs(1);
const MOVE_WINDOW: Duration = Duration::from_secs(15);
const STOP_HOOK: &str = "Stop hook asked Claude to continue";
const BYPASS_DOWNGRADE: &str = "Vanish could not confirm Claude bypass permissions here, so Full access is running with approval checks.";

pub(super) struct TurnStart<'a> {
    pub driver: &'a ProviderDriverKind,
    pub thread_id: &'a ThreadId,
    pub run_id: &'a RunId,
    pub run_ordinal: u64,
    pub attempt_id: &'a RunAttemptId,
    pub root_node_id: &'a NodeId,
    pub provider_thread: &'a OrchestrationV2ProviderThread,
    pub provider_turn_ordinal: u64,
}

/// The message a user sent into the running turn.
pub(super) struct Steer {
    pub message_id: MessageId,
    pub text: String,
    /// The core sends it again if the program never reads it.
    pub requeued_if_unread: bool,
    /// A person typed it: commands move at once.
    pub direct: bool,
}

/// A running command or subagent that can be moved to the background.
struct Foreground {
    seen: Instant,
    retry: Option<Instant>,
    give_up: Option<Instant>,
}

/// The plans of the thread, of which each kind has one current.
#[derive(Default)]
pub(super) struct Plans {
    todo_list: Option<OrchestrationV2PlanArtifact>,
    proposed: Option<OrchestrationV2PlanArtifact>,
}

pub(super) enum PlanBody {
    Steps(Vec<OrchestrationV2PlanStep>),
    Markdown(String),
}

/// Calls that keep Claude's own notes: they do not show that it got past a refusal.
const NOTES: &[&str] = &[
    "TaskCreate",
    "TaskGet",
    "TaskList",
    "TaskUpdate",
    "TodoWrite",
    "ToolSearch",
];

/// The last call the program refused by itself, until Claude finds another way.
struct Blocked {
    tool_id: String,
    message: String,
    /// The request that made the call.
    request: u64,
}

struct OpenTool {
    call: ToolCall,
    request: u64,
}

struct Retry {
    info: OrchestrationV2ProviderRetry,
    failure: OrchestrationV2ProviderFailure,
    started_at: DateTimeUtc,
    running: bool,
}

/// How the program's turn ended.
pub(super) struct Ending {
    pub status: Status,
    pub failure: Option<OrchestrationV2ProviderFailure>,
    pub turn_usage: Option<TurnTokenUsage>,
    /// The program ended without keeping the prompt.
    pub prompt_dropped: bool,
}

/// Making room for a turn that no longer fits the model's context. It is tried once.
pub(super) enum Refit {
    NotTried,
    /// The conversation is being compacted.
    Compacting {
        /// What the turn ends with if that does not help.
        failure: ProgramFailure,
        /// Claude had begun to answer: it goes on instead of reading the message again.
        begun: bool,
    },
    Tried,
}

pub(super) struct Turn {
    pub scope: TurnScope,
    pub positions: ItemPositions,
    pub run_ordinal: u64,
    record: OrchestrationV2ProviderTurn,
    text: TextBuffer,
    streaming: IndexMap<String, Channel>,
    open_tools: IndexMap<String, OpenTool>,
    /// The requests the program has made in this turn.
    requests: u64,
    blocked: Option<Blocked>,
    foreground: IndexMap<String, Foreground>,
    /// A message of the program streams: more calls may follow the ones seen.
    mid_message: bool,
    pub steers: IndexMap<String, Steer>,
    /// Set once the program said it read any prompt: only then is an unread steer known.
    pub echoes: bool,
    /// The last message of the conversation: where a resume or fork continues.
    pub cursor: Option<String>,
    /// The usage of the request that streams now.
    usage: Value,
    requested_at: Option<DateTimeUtc>,
    pub max_tokens: Option<u64>,
    /// The `result` messages of this turn, one for each segment a steer cut.
    pub results: Vec<Value>,
    pub models: Vec<String>,
    retry: Option<Retry>,
    compaction: Option<(String, Option<u64>, Position)>,
    pub compacted: bool,
    pub refit: Refit,
    todo_tool: Option<String>,
    plan_ids: IndexMap<String, PlanId>,
    answer: Option<(String, String, Position)>,
}

pub(super) fn program_failure(
    failure: &ProgramFailure,
    reset_at: Option<&str>,
) -> OrchestrationV2ProviderFailure {
    let own = failure
        .resets_at
        .and_then(|seconds| rfc3339(seconds.saturating_mul(1000)));
    provider_failure(&Failure {
        class: Some(match failure.class {
            FailureClass::UsageLimit => OrchestrationV2ProviderFailureClass::UsageLimit,
            FailureClass::Provider => OrchestrationV2ProviderFailureClass::ProviderError,
            FailureClass::Transport => OrchestrationV2ProviderFailureClass::TransportError,
        }),
        message: Some(&failure.message),
        code: failure.code.as_deref(),
        retryable: failure.retryable,
        reset_at: reset_at.or(own.as_deref()),
    })
}

/// An instant as records write it.
pub(super) fn rfc3339(millis: i64) -> Option<String> {
    let at = DateTimeUtc::from_epoch_millis(millis).ok()?;
    match serde_json::to_value(at) {
        Ok(Value::String(text)) => Some(text),
        _ => None,
    }
}

fn interrupted(updates: &mut [Update], status: OrchestrationV2TurnItemStatus) {
    use OrchestrationV2ExecutionNodeStatus as Node;
    let node_status = match status {
        OrchestrationV2TurnItemStatus::Cancelled => Node::Cancelled,
        _ => Node::Interrupted,
    };
    for update in updates {
        match update {
            Update::NodeUpdated { node, .. } => node.status = node_status,
            Update::TurnItemUpdated { turn_item, .. } => match turn_item.as_mut() {
                OrchestrationV2TurnItem::AssistantMessage(item) => item.status = status,
                OrchestrationV2TurnItem::Reasoning(item) => item.status = status,
                _ => {}
            },
            _ => {}
        }
    }
}

impl Turn {
    pub(super) fn new(start: TurnStart<'_>, now: DateTimeUtc) -> Self {
        let driver = start.driver.clone();
        let native = format!("turn:{}", start.attempt_id.as_str());
        let id = ids::provider_turn(&driver, &native);
        let record = OrchestrationV2ProviderTurn {
            id: id.clone(),
            provider_thread_id: start.provider_thread.id.clone(),
            node_id: start.root_node_id.clone(),
            run_attempt_id: Some(start.attempt_id.clone()),
            native_turn_ref: Some(strong_ref(&driver, &native)),
            ordinal: start.provider_turn_ordinal,
            status: OrchestrationV2ProviderTurnStatus::Running,
            started_at: Some(now),
            completed_at: None,
            token_usage: None,
            turn_token_usage: None,
            model: None,
            prompt_dropped: None,
        };
        Self {
            scope: TurnScope {
                driver,
                thread_id: start.thread_id.clone(),
                run_id: Some(start.run_id.clone()),
                provider_thread_id: start.provider_thread.id.clone(),
                provider_turn_id: id,
                parent_node_id: start.root_node_id.clone(),
                root_node_id: start.root_node_id.clone(),
            },
            positions: ItemPositions::new(start.provider_turn_ordinal),
            run_ordinal: start.run_ordinal,
            record,
            text: TextBuffer::new(TEXT_INTERVAL),
            streaming: IndexMap::new(),
            open_tools: IndexMap::new(),
            requests: 0,
            blocked: None,
            foreground: IndexMap::new(),
            mid_message: false,
            steers: IndexMap::new(),
            echoes: false,
            cursor: None,
            usage: Value::Null,
            requested_at: None,
            max_tokens: None,
            results: Vec::new(),
            models: Vec::new(),
            retry: None,
            compaction: None,
            compacted: false,
            refit: Refit::NotTried,
            todo_tool: None,
            plan_ids: IndexMap::new(),
            answer: None,
        }
    }

    pub(super) fn id(&self) -> &ProviderTurnId {
        &self.record.id
    }

    pub(super) fn record_update(&self) -> Update {
        Update::ProviderTurnUpdated {
            driver: self.scope.driver.clone(),
            thread_id: Some(self.scope.thread_id.clone()),
            provider_turn: Box::new(self.record.clone()),
            retained_runtime_request_ids: None,
        }
    }

    /// When the streamed text is to be written next.
    pub(super) fn due(&self) -> Option<Instant> {
        self.text.due()
    }

    /// The commands to move while a message waits, and when. One that later calls of its
    /// message wait for stays: the program would start them as soon as it moved.
    fn movable(&self) -> impl Iterator<Item = (&String, Instant)> {
        let waiting = !self.steers.is_empty() && !self.mid_message;
        let direct = self.steers.values().any(|steer| steer.direct);
        let last = self.open_tools.keys().next_back();
        self.foreground
            .iter()
            .filter(move |(id, _)| waiting && Some(*id) == last)
            .map(move |(id, call)| {
                let grace = if direct { Duration::ZERO } else { MOVE_GRACE };
                (id, call.retry.unwrap_or(call.seen + grace))
            })
    }

    pub(super) fn move_due(&self) -> Option<Instant> {
        self.movable().map(|(_, at)| at).min()
    }

    /// The calls to move now.
    pub(super) fn moves(&self, instant: Instant) -> Vec<String> {
        self.movable()
            .filter(|(_, at)| *at <= instant)
            .map(|(id, _)| id.clone())
            .collect()
    }

    /// What the program answered to a move.
    pub(super) fn moved(&mut self, id: &str, moved: bool, instant: Instant) {
        let Some(call) = self.foreground.get_mut(id) else {
            return;
        };
        let give_up = *call.give_up.get_or_insert(instant + MOVE_WINDOW);
        if moved || instant >= give_up {
            self.foreground.shift_remove(id);
        } else {
            call.retry = Some(instant + MOVE_RETRY);
        }
    }

    fn emit_text(
        &mut self,
        native_id: &str,
        channel: Channel,
        text: &str,
        completed: bool,
        phase: Option<OrchestrationV2TurnItemAssistantMessagePhase>,
        now: DateTimeUtc,
    ) -> Vec<Update> {
        let position = self.positions.get(native_id, now);
        let mut updates = self.scope.text(
            &TextItem {
                native_item_id: native_id,
                strength: OrchestrationV2NativeRefStrength::Strong,
                position,
                text,
                completed,
                kind: match channel {
                    Channel::Text => TextKind::Assistant {
                        phase,
                        is_async: false,
                    },
                    Channel::Thinking => TextKind::Reasoning,
                },
            },
            now,
        );
        if channel == Channel::Thinking {
            for update in &mut updates {
                if let Update::TurnItemUpdated { turn_item, .. } = update
                    && let OrchestrationV2TurnItem::Reasoning(item) = turn_item.as_mut()
                {
                    item.title = Some("Thinking".to_owned());
                }
            }
        }
        updates
    }

    pub(super) fn delta(
        &mut self,
        id: &str,
        channel: Channel,
        text: &str,
        instant: Instant,
        now: DateTimeUtc,
        out: &mut Vec<Update>,
    ) {
        self.resumed(now, out);
        self.streaming.insert(id.to_owned(), channel);
        self.positions.get(id, now);
        self.text.append(id, text, instant);
    }

    pub(super) fn flush_due(&mut self, instant: Instant, now: DateTimeUtc, out: &mut Vec<Update>) {
        for (id, text) in self.text.take_due(instant) {
            if let Some(channel) = self.streaming.get(&id).copied() {
                out.extend(self.emit_text(&id, channel, &text, false, None, now));
            }
        }
    }

    /// A finished or cut-off block of the main agent.
    pub(super) fn block(
        &mut self,
        id: &str,
        channel: Channel,
        text: &str,
        status: Status,
        now: DateTimeUtc,
        out: &mut Vec<Update>,
    ) {
        self.resumed(now, out);
        self.text.finish(id, Some(text));
        let streamed = self.streaming.shift_remove(id).is_some();
        if text.is_empty() && !streamed {
            return;
        }
        let mut updates = self.emit_text(id, channel, text, true, None, now);
        match status {
            Status::Completed => {
                if channel == Channel::Text {
                    let position = self.positions.get(id, now);
                    self.answer = Some((id.to_owned(), text.to_owned(), position));
                }
            }
            Status::Cancelled => {
                interrupted(&mut updates, OrchestrationV2TurnItemStatus::Cancelled);
            }
            _ => interrupted(&mut updates, OrchestrationV2TurnItemStatus::Interrupted),
        }
        out.extend(updates);
    }

    /// Says again that the last answer is the one the user gets.
    pub(super) fn final_answer(&mut self, now: DateTimeUtc, out: &mut Vec<Update>) {
        if let Some((id, text, _)) = self.answer.clone() {
            out.extend(self.emit_text(
                &id,
                Channel::Text,
                &text,
                true,
                Some(OrchestrationV2TurnItemAssistantMessagePhase::FinalAnswer),
                now,
            ));
        }
    }

    pub(super) fn tool(&mut self, call: &ToolCall, now: DateTimeUtc, out: &mut Vec<Update>) {
        self.resumed(now, out);
        if call.name == "TodoWrite" {
            self.todo_tool = Some(call.id.clone());
        }
        let position = self.positions.get(&call.id, now);
        let status = tools::item_status(call.status);
        let (node, base) = self.scope.tool(&call.id, position, status, now);
        let open = self.open_tools.get(&call.id);
        let request = open.map_or(self.requests, |open| open.request);
        if call.status == Status::Running {
            let call = call.clone();
            self.open_tools
                .insert(call.id.clone(), OpenTool { call, request });
        } else {
            self.open_tools.shift_remove(&call.id);
        }
        // Calls made together with the refused one say nothing about what Claude did next.
        if call.status == Status::Completed
            && !NOTES.contains(&call.name.as_str())
            && self.blocked.as_ref().is_some_and(|b| request > b.request)
        {
            self.blocked = None;
        }
        let movable = matches!(call.name.as_str(), "Bash" | "PowerShell" | "Task" | "Agent")
            && call.input["run_in_background"] != true;
        if movable && call.status == Status::Running {
            self.foreground
                .entry(call.id.clone())
                .or_insert_with(|| Foreground {
                    seen: Instant::now(),
                    retry: None,
                    give_up: None,
                });
        } else {
            self.foreground.shift_remove(&call.id);
        }
        out.push(node);
        out.push(self.scope.item_update(tools::item(call, base)));
    }

    pub(super) fn is_compacting(&self) -> bool {
        matches!(self.refit, Refit::Compacting { .. })
    }

    /// Whether the program has asked the model for this turn.
    pub(super) fn has_begun(&self) -> bool {
        self.requests > 0
    }

    /// The program refused a call. The run needs the user if Claude ends it at that.
    pub(super) fn blocked(&mut self, tool_id: String, tool: &str, reason: &str) {
        self.blocked = Some(Blocked {
            tool_id,
            message: format!("Claude Code blocked {tool}: {reason}"),
            request: self.requests,
        });
    }

    /// The tool call that last wrote the to-do list.
    pub(super) fn todo_tool(&self) -> Option<&str> {
        self.todo_tool.as_deref()
    }

    /// A to-do list or a proposed plan: its artifact, node and item. `native` names what
    /// reported it; a later report under the same name updates the same plan.
    pub(super) fn plan(
        &mut self,
        plans: &mut Plans,
        source: &dyn IdSource,
        native: &str,
        body: PlanBody,
        now: DateTimeUtc,
        out: &mut Vec<Update>,
    ) -> Result<(), vanish_contracts::check::Invalid> {
        let kind = match body {
            PlanBody::Steps(_) => "todo_list",
            PlanBody::Markdown(_) => "proposed_plan",
        };
        // What Claude proposes is what the user answers.
        if matches!(body, PlanBody::Markdown(_)) {
            self.blocked = None;
        }
        let key = format!("{kind}:{native}");
        let plan_id = match self.plan_ids.get(&key) {
            Some(id) => id.clone(),
            None => {
                let id = PlanId::new(source.allocate(IdRequest::Plan {
                    thread_id: &self.scope.thread_id,
                    run_id: self.scope.run_id.as_ref(),
                    driver: &self.scope.driver,
                }))?;
                self.plan_ids.insert(key.clone(), id.clone());
                id
            }
        };
        let driver = self.scope.driver.clone();
        let node_id = ids::node_from_provider_item(&driver, &key);
        let reference = strong_ref(&driver, native);
        let position = self.positions.get(&key, now);
        let status = OrchestrationV2TurnItemStatus::Completed;
        let node = self.scope.node(
            node_id.clone(),
            match body {
                PlanBody::Steps(_) => OrchestrationV2ExecutionNodeKind::TodoList,
                PlanBody::Markdown(_) => OrchestrationV2ExecutionNodeKind::Plan,
            },
            status,
            Some(reference.clone()),
            now,
            now,
        );
        let mut base = self.scope.base(
            ids::turn_item_from_provider_item(&driver, &key),
            Some(node_id.clone()),
            Some(reference),
            position,
            status,
            now,
        );
        base.started_at = Some(now);
        let (artifact, item) = match body {
            PlanBody::Steps(steps) => {
                let done = steps
                    .iter()
                    .all(|s| s.status == OrchestrationV2PlanStepStatus::Completed);
                let artifact =
                    OrchestrationV2PlanArtifact::TodoList(OrchestrationV2PlanArtifactTodoList {
                        id: plan_id.clone(),
                        thread_id: self.scope.thread_id.clone(),
                        run_id: self.scope.run_id.clone(),
                        node_id: node_id.clone(),
                        status: if done {
                            OrchestrationV2PlanArtifactProposedPlanStatus::Completed
                        } else {
                            OrchestrationV2PlanArtifactProposedPlanStatus::Active
                        },
                        detail_in_turn_item: None,
                        kind: lit::TodoList,
                        steps: steps.clone(),
                        explanation: None,
                        reported_by_run_id: None,
                    });
                let item = turn_item!(base, TodoList(OrchestrationV2TurnItemTodoList) {
                    plan_id: plan_id.clone(),
                    steps: steps,
                    explanation: None,
                });
                (artifact, item)
            }
            PlanBody::Markdown(markdown) => {
                let artifact = OrchestrationV2PlanArtifact::ProposedPlan(
                    OrchestrationV2PlanArtifactProposedPlan {
                        id: plan_id.clone(),
                        thread_id: self.scope.thread_id.clone(),
                        run_id: self.scope.run_id.clone(),
                        node_id: node_id.clone(),
                        status: OrchestrationV2PlanArtifactProposedPlanStatus::Active,
                        detail_in_turn_item: None,
                        kind: lit::ProposedPlan,
                        markdown: markdown.clone(),
                    },
                );
                let item = turn_item!(base, ProposedPlan(OrchestrationV2TurnItemProposedPlan) {
                    plan_id: plan_id.clone(),
                    markdown: markdown,
                    streaming: false,
                });
                (artifact, item)
            }
        };
        let slot = match artifact {
            OrchestrationV2PlanArtifact::TodoList(_) => &mut plans.todo_list,
            OrchestrationV2PlanArtifact::ProposedPlan(_) => &mut plans.proposed,
        };
        if let Some(previous) = slot.replace(artifact.clone()) {
            let superseded = match previous {
                OrchestrationV2PlanArtifact::TodoList(mut plan) => {
                    (plan.id != plan_id).then(|| {
                        plan.status = OrchestrationV2PlanArtifactProposedPlanStatus::Superseded;
                        OrchestrationV2PlanArtifact::TodoList(plan)
                    })
                }
                OrchestrationV2PlanArtifact::ProposedPlan(mut plan) => (plan.id != plan_id
                    && plan.status != OrchestrationV2PlanArtifactProposedPlanStatus::Completed)
                    .then(|| {
                        plan.status = OrchestrationV2PlanArtifactProposedPlanStatus::Superseded;
                        OrchestrationV2PlanArtifact::ProposedPlan(plan)
                    }),
            };
            if let Some(plan) = superseded {
                out.push(Update::PlanUpdated {
                    driver: driver.clone(),
                    plan: Box::new(plan),
                });
            }
        }
        out.push(self.scope.node_update(node));
        out.push(Update::PlanUpdated {
            driver,
            plan: Box::new(artifact),
        });
        out.push(self.scope.item_update(item));
        Ok(())
    }

    pub(super) fn compaction(
        &mut self,
        id: &str,
        status: Status,
        before: Option<u64>,
        after: Option<u64>,
        now: DateTimeUtc,
        out: &mut Vec<Update>,
    ) {
        let (before, position) = match self.compaction.take() {
            Some((open, open_before, position)) if open == id => (before.or(open_before), position),
            _ => (before, self.positions.get(id, now)),
        };
        if status == Status::Running {
            self.compaction = Some((id.to_owned(), before, position));
        }
        let status = tools::item_status(status);
        let driver = self.scope.driver.clone();
        let mut base = self.scope.base(
            ids::turn_item_from_provider_item(&driver, id),
            Some(self.scope.root_node_id.clone()),
            Some(strong_ref(&driver, id)),
            position,
            status,
            now,
        );
        base.title = Some(
            match status {
                OrchestrationV2TurnItemStatus::Running => "Compacting context",
                OrchestrationV2TurnItemStatus::Completed => "Context compacted",
                OrchestrationV2TurnItemStatus::Failed => "Context compaction failed",
                _ => "Context compaction stopped",
            }
            .to_owned(),
        );
        let item = turn_item!(base, Compaction(OrchestrationV2TurnItemCompaction) {
            driver: Some(driver.clone()),
            summary: None,
            before_token_count: before,
            after_token_count: after,
        });
        out.push(self.scope.item_update(item));
        if status == OrchestrationV2TurnItemStatus::Completed {
            self.compacted = true;
            if let Some(after) = after {
                self.record.token_usage = usage::compacted_usage(after, self.max_tokens, now);
                out.push(self.record_update());
            }
        }
    }

    fn system_notice(
        &mut self,
        native: &str,
        title: Option<&str>,
        message: &str,
        level: Option<OrchestrationV2TurnItemSystemNoticeLevel>,
        now: DateTimeUtc,
        out: &mut Vec<Update>,
    ) {
        let driver = self.scope.driver.clone();
        let position = self.positions.get(native, now);
        // Names of ours have a colon, ids of the program have none.
        let reference = if native.contains(':') {
            weak_ref(&driver, native)
        } else {
            strong_ref(&driver, native)
        };
        let mut base = self.scope.base(
            ids::turn_item_from_provider_item(&driver, native),
            Some(self.scope.root_node_id.clone()),
            Some(reference),
            position,
            OrchestrationV2TurnItemStatus::Completed,
            now,
        );
        base.title = Some(title.unwrap_or(message).to_owned());
        let item = turn_item!(base, SystemNotice(OrchestrationV2TurnItemSystemNotice) {
            message: message.to_owned(),
            level: level,
            mcp_sign_in: None,
        });
        out.push(self.scope.item_update(item));
    }

    /// Full access that could not be confirmed, said once a thread.
    pub(super) fn bypass_notice(&mut self, now: DateTimeUtc, out: &mut Vec<Update>) {
        let native = format!("bypass-policy-downgrade:{}", self.scope.provider_turn_id);
        self.system_notice(&native, None, BYPASS_DOWNGRADE, None, now, out);
    }

    /// A message of the program for the user that is not part of the reply.
    pub(super) fn notice(
        &mut self,
        id: &str,
        message: &str,
        now: DateTimeUtc,
        out: &mut Vec<Update>,
    ) {
        if let Some(feedback) = message
            .strip_prefix(STOP_HOOK)
            .and_then(|rest| rest.strip_prefix(": "))
        {
            self.final_answer(now, out);
            self.stop_hook_notice(id, feedback, now, out);
            return;
        }
        let turn = &self.scope.provider_turn_id;
        let native = if id == "auto-mode-unavailable" {
            format!("auto-mode-unavailable:{turn}")
        } else if id.contains(':') {
            format!("usage-limit:{turn}:{id}")
        } else {
            id.to_owned()
        };
        self.system_notice(&native, None, message, None, now, out);
    }

    fn stop_hook_notice(
        &mut self,
        id: &str,
        feedback: &str,
        now: DateTimeUtc,
        out: &mut Vec<Update>,
    ) {
        let driver = self.scope.driver.clone();
        let position = self.positions.get(id, now);
        let mut base = self.scope.base(
            ids::turn_item_from_provider_item(&driver, id),
            Some(self.scope.root_node_id.clone()),
            Some(strong_ref(&driver, id)),
            position,
            OrchestrationV2TurnItemStatus::Completed,
            now,
        );
        base.title = Some(STOP_HOOK.to_owned());
        let item = turn_item!(base, Notification(OrchestrationV2TurnItemNotification) {
            source: OrchestrationV2NotificationSource::System(SystemNotificationSource {
                kind: lit::System,
                launched_thread_id: None,
            }),
            source_run_id: None,
            outcome: MonitorNotificationSourcePullRequestSectionOutcome::Updated,
            summary: STOP_HOOK.to_owned(),
            detail: Some(feedback.trim().to_owned()),
            threads: None,
            detail_truncated: None,
        });
        out.push(self.scope.item_update(item));
    }

    fn error_item(
        &mut self,
        failure: OrchestrationV2ProviderFailure,
        retry: Option<OrchestrationV2ProviderRetry>,
        status: OrchestrationV2TurnItemStatus,
        started_at: DateTimeUtc,
        now: DateTimeUtc,
    ) -> (Update, u64) {
        let key = format!("terminal-failure:{}", self.scope.provider_turn_id);
        let ordinal = self.positions.get(&key, now).ordinal;
        let item = self.scope.error_item(
            ErrorItem {
                id: None,
                ordinal,
                failure,
                retry,
                status,
                started_at,
            },
            now,
        );
        (self.scope.item_update(item), ordinal)
    }

    /// The program retries a request that failed.
    pub(super) fn retrying(
        &mut self,
        attempt: u32,
        max_attempts: u32,
        delay_ms: u64,
        failure: &ProgramFailure,
        now: DateTimeUtc,
        out: &mut Vec<Update>,
    ) {
        let info = OrchestrationV2ProviderRetry {
            attempt: u64::from(attempt.max(1)),
            max_attempts: Some(u64::from(max_attempts.max(1))),
            retry_delay_ms: Some(delay_ms),
        };
        let failure = program_failure(failure, None);
        let started_at = self
            .retry
            .as_ref()
            .filter(|r| r.running)
            .map_or(now, |r| r.started_at);
        self.retry = Some(Retry {
            info: info.clone(),
            failure: failure.clone(),
            started_at,
            running: true,
        });
        let (update, _) = self.error_item(
            failure,
            Some(info),
            OrchestrationV2TurnItemStatus::Running,
            started_at,
            now,
        );
        out.push(update);
    }

    /// The program went on: a running retry is over.
    fn resumed(&mut self, now: DateTimeUtc, out: &mut Vec<Update>) {
        let Some(retry) = self.retry.as_mut().filter(|r| r.running) else {
            return;
        };
        retry.running = false;
        let (failure, info, started_at) =
            (retry.failure.clone(), retry.info.clone(), retry.started_at);
        let (update, _) = self.error_item(
            failure,
            Some(info),
            OrchestrationV2TurnItemStatus::Completed,
            started_at,
            now,
        );
        out.push(update);
    }

    /// The usage object of the request that streams.
    pub(super) fn usage(
        &mut self,
        delta: &Value,
        start: bool,
        now: DateTimeUtc,
        out: &mut Vec<Update>,
    ) {
        // The first report of a request opens its message, the last closes it.
        self.mid_message = start;
        if start {
            self.requests += 1;
            self.usage = delta.clone();
            self.requested_at = Some(now);
        } else {
            usage::merge_usage(&mut self.usage, delta);
        }
        self.context_usage(now, out);
    }

    fn context_usage(&mut self, now: DateTimeUtc, out: &mut Vec<Update>) {
        if let Some(found) =
            usage::context_usage(&self.usage, self.max_tokens, self.requested_at, now)
        {
            self.record.token_usage = Some(found);
            out.push(self.record_update());
        }
    }

    /// A `result` message; `window` is the context window it names.
    pub(super) fn result(
        &mut self,
        result: Value,
        window: Option<u64>,
        now: DateTimeUtc,
        out: &mut Vec<Update>,
    ) {
        self.results.push(result);
        if window.is_some() && window != self.max_tokens {
            self.max_tokens = window;
            self.context_usage(now, out);
        }
    }

    /// The model the last whole message came from.
    pub(super) fn answered_by(&mut self, uuid: &str, model: Option<&str>) {
        self.cursor = Some(uuid.to_owned());
        if let Some(model) = model {
            self.record.model = Some(model.to_owned());
            if !self.models.iter().any(|m| m == model) {
                self.models.push(model.to_owned());
            }
        }
    }

    fn steer_status(&self, steer: &Steer, status: SteerStatus, before_result: bool) -> Update {
        Update::SteerUpdated {
            driver: self.scope.driver.clone(),
            thread_id: self.scope.thread_id.clone(),
            run_id: self
                .scope
                .run_id
                .clone()
                .unwrap_or_else(|| ids::run(&self.scope.thread_id, self.run_ordinal)),
            message_id: steer.message_id.clone(),
            status,
            at_prompt_start: before_result.then_some(true),
        }
    }

    pub(super) fn steer(&mut self, uuid: String, steer: Steer, out: &mut Vec<Update>) {
        if steer.direct {
            self.blocked = None;
        }
        out.push(self.steer_status(&steer, SteerStatus::Pending, false));
        self.steers.insert(uuid, steer);
    }

    /// The program started on a prompt, or dropped it.
    pub(super) fn prompt_state(
        &mut self,
        uuid: &str,
        read: bool,
        before_result: bool,
        out: &mut Vec<Update>,
    ) {
        self.echoes |= read;
        if let Some(steer) = self.steers.shift_remove(uuid) {
            let status = if read {
                SteerStatus::Completed
            } else {
                SteerStatus::Cancelled
            };
            out.push(self.steer_status(&steer, status, read && before_result));
        }
    }

    /// Ends the turn: everything still open, the turn's record and its failure row. The
    /// terminal goes out after the thread's record.
    pub(super) fn finish(
        &mut self,
        ending: Ending,
        now: DateTimeUtc,
        out: &mut Vec<Update>,
    ) -> Box<crate::model::TurnTerminal> {
        let completed = ending.status == Status::Completed;
        let cut = if completed {
            Status::Completed
        } else {
            Status::Interrupted
        };
        for (id, text) in self.text.finish_all() {
            if let Some(channel) = self.streaming.get(&id).copied() {
                self.block(&id, channel, &text, cut, now, out);
            }
        }
        self.streaming.clear();

        for (uuid, steer) in std::mem::take(&mut self.steers) {
            let status = if completed {
                SteerStatus::Completed
            } else {
                SteerStatus::Cancelled
            };
            out.push(self.steer_status(&steer, status, false));
            if ending.status == Status::Interrupted && !steer.requeued_if_unread {
                let message = format!(
                    "Claude did not confirm reading your steer before Stop. It may not have been delivered. Resend it if needed: \"{}\"",
                    steer.text
                );
                self.system_notice(
                    &format!("unread-steer:{uuid}"),
                    Some("Steer delivery not confirmed"),
                    &message,
                    None,
                    now,
                    out,
                );
            }
        }

        if let Some((id, before, position)) = self.compaction.clone() {
            let status = if ending.status == Status::Interrupted {
                Status::Cancelled
            } else {
                Status::Failed
            };
            self.compaction = Some((id.clone(), before, position));
            self.compaction(&id, status, before, None, now, out);
        }

        for (_, OpenTool { mut call, .. }) in std::mem::take(&mut self.open_tools) {
            call.status = if completed {
                Status::Failed
            } else {
                Status::Interrupted
            };
            self.tool(&call, now, out);
        }

        let status = match ending.status {
            Status::Completed => TerminalStatus::Completed,
            Status::Interrupted => TerminalStatus::Interrupted,
            Status::Cancelled => TerminalStatus::Cancelled,
            _ => TerminalStatus::Failed,
        };
        let mut retry = self.retry.take();
        if status != TerminalStatus::Failed
            && let Some(retry) = retry.take()
            && retry.running
        {
            let (update, _) = self.error_item(
                retry.failure,
                Some(retry.info),
                tools::item_status(ending.status),
                retry.started_at,
                now,
            );
            out.push(update);
        }

        self.record.status = match status {
            TerminalStatus::Completed => OrchestrationV2ProviderTurnStatus::Completed,
            TerminalStatus::Interrupted => OrchestrationV2ProviderTurnStatus::Interrupted,
            TerminalStatus::Cancelled => OrchestrationV2ProviderTurnStatus::Cancelled,
            TerminalStatus::Failed => OrchestrationV2ProviderTurnStatus::Failed,
        };
        self.record.completed_at = Some(now);
        let native = self.cursor.clone().unwrap_or_else(|| {
            self.record
                .run_attempt_id
                .as_ref()
                .map_or_else(String::new, |id| format!("turn:{}", id.as_str()))
        });
        self.record.native_turn_ref = Some(weak_ref(&self.scope.driver, &native));
        self.record.turn_token_usage = ending.turn_usage;
        self.record.prompt_dropped = ending.prompt_dropped.then_some(lit::True);

        let failure = (status == TerminalStatus::Failed).then(|| {
            ending.failure.unwrap_or_else(|| {
                provider_failure(&Failure {
                    class: Some(OrchestrationV2ProviderFailureClass::ProviderError),
                    ..Failure::default()
                })
            })
        });
        let mut end = terminal(&self.scope, self.run_ordinal, status, failure.clone());
        end.prompt_dropped = ending.prompt_dropped.then_some(true);
        if completed && let Some(blocked) = self.blocked.take() {
            end.permission_denied = Some(true);
            self.system_notice(
                &format!("permission-denied:{}", blocked.tool_id),
                None,
                &blocked.message,
                Some(OrchestrationV2TurnItemSystemNoticeLevel::Warning),
                now,
                out,
            );
        }
        if let Some(failure) = failure {
            let started_at = retry.as_ref().map_or(now, |r| r.started_at);
            let info = retry.as_ref().map(|r| r.info.clone());
            let (update, ordinal) = self.error_item(
                failure,
                info.clone(),
                OrchestrationV2TurnItemStatus::Failed,
                started_at,
                now,
            );
            out.push(update);
            end.failure_item_ordinal = Some(ordinal);
            end.failure_item_id = Some(self.scope.failure_item_id());
            end.retry = info.map(Box::new);
            end.retry_started_at = retry.map(|r| r.started_at);
        }
        out.push(self.record_update());
        Box::new(end)
    }
}
