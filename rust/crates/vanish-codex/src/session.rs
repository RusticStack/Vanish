//! Turns what the app-server sends into [`Event`]s and tracks what is still open.
//!
//! No I/O happens here: [`Session::handle`] returns the events, replies and follow-up work.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};

use jiff::Timestamp;
use jiff::tz::TimeZone;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::approval::{Allowances, Pending};
use crate::error::Error;
use crate::event::{
    Event, EventKind, Failure, FailureClass, NoticeLevel, Question, QuestionOption,
    QuestionRequest, StepStatus, TodoStep, TokenUsage, Tool, ToolCall, ToolStatus, TurnStatus,
};
use crate::items;
use crate::permissions::Permissions;
use crate::protocol as p;
use crate::rpc::Incoming;
use crate::usage;

/// Ended turns remembered so a late `turn/start` response does not reopen one.
const ENDED_TURNS: usize = 64;

/// The answer to one request of the server: its id, then a result or an error code and text.
pub(crate) type Reply = (Value, Result<Value, (i64, String)>);

/// What the connection does with one incoming message.
#[derive(Debug, Default)]
pub(crate) struct Output {
    pub(crate) events: Vec<Event>,
    /// Answers to the server: request id and result, or an error code and message.
    pub(crate) replies: Vec<Reply>,
    /// A completed turn left commands running; check which are still alive.
    pub(crate) settle: Option<(String, String)>,
}

impl Output {
    pub(crate) fn emit(&mut self, thread_id: &str, turn_id: Option<&str>, kind: EventKind) {
        self.events.push(Event {
            thread_id: Some(thread_id.to_owned()),
            turn_id: turn_id.map(str::to_owned),
            kind,
        });
    }

    fn account(&mut self, kind: EventKind) {
        self.events.push(Event {
            thread_id: None,
            turn_id: None,
            kind,
        });
    }
}

#[derive(Debug, Default)]
struct Message {
    item_id: String,
    text: String,
    /// The answer to a background task; kept even when a later reply follows.
    is_async: bool,
}

#[derive(Debug)]
struct Noted {
    native_message: String,
    native_code: Option<String>,
    needs_evidence: bool,
    failure: Failure,
}

#[derive(Debug)]
struct Retried {
    attempt: u32,
    details: String,
    class: FailureClass,
}

/// Kind and move target of each file of a change, by path.
pub(crate) type FileKinds = BTreeMap<String, (&'static str, Option<String>)>;

#[derive(Debug, Default)]
pub(crate) struct Turn {
    pub(crate) thread_id: String,
    pub(crate) interrupting: bool,
    prompt_recorded: bool,
    failure: Option<Noted>,
    retry: Option<Retried>,
    /// Replies that have streamed text and not completed, oldest first.
    messages: Vec<Message>,
    latest_message: Option<String>,
    phases: HashMap<String, String>,
    /// Items that could be the turn's final answer, in the order they started.
    final_answers: Vec<String>,
    completed_answers: HashSet<String>,
    plans: Vec<(String, String)>,
    reasoning: Vec<(String, String, String)>,
    steers: HashSet<String>,
    /// Kind and move target by path of each `fileChange` item, for its approval.
    pub(crate) file_changes: HashMap<String, FileKinds>,
    /// Auto-review rationale by the command it denied; the declined item arrives after it.
    denials: HashMap<String, String>,
}

/// A tool call that has not settled.
#[derive(Debug, Clone)]
pub(crate) struct Running {
    pub(crate) thread_id: String,
    pub(crate) turn_id: String,
    pub(crate) call: ToolCall,
    pub(crate) process_id: Option<String>,
}

#[derive(Debug)]
pub(crate) struct Session {
    pub(crate) turns: HashMap<String, Turn>,
    ended: VecDeque<(String, TurnStatus)>,
    pub(crate) running: Vec<Running>,
    pub(crate) pending: Vec<Pending>,
    pub(crate) allowances: Allowances,
    /// MCP servers whose confirmations reach the user even with full access.
    pub(crate) ask_servers: Vec<String>,
    /// Permissions of the latest turn or load of each thread.
    pub(crate) permissions: HashMap<String, Permissions>,
    /// Subagent threads and the thread that started them.
    parents: HashMap<String, String>,
    pub(crate) closed_threads: HashSet<String>,
    pub(crate) rate_limits: Value,
    unreadable: HashSet<String>,
    pub(crate) zone: TimeZone,
    pub(crate) now: fn() -> Timestamp,
}

impl Session {
    pub(crate) fn new(zone: TimeZone) -> Self {
        Self {
            turns: HashMap::new(),
            ended: VecDeque::new(),
            running: Vec::new(),
            pending: Vec::new(),
            allowances: Allowances::new(),
            ask_servers: Vec::new(),
            permissions: HashMap::new(),
            parents: HashMap::new(),
            closed_threads: HashSet::new(),
            rate_limits: Value::Null,
            unreadable: HashSet::new(),
            zone,
            now: Timestamp::now,
        }
    }

    /// Records a turn the server started for us.
    pub(crate) fn open_turn(&mut self, thread_id: &str, turn_id: &str) {
        if !self.ended.iter().any(|(ended, _)| ended == turn_id) {
            self.turns
                .entry(turn_id.to_owned())
                .or_insert_with(|| Turn {
                    thread_id: thread_id.to_owned(),
                    ..Turn::default()
                });
        }
    }

    /// Whether the turn was interrupted or failed. Its items were settled when it ended, so a
    /// late report about one changes nothing.
    fn stopped(&self, turn_id: &str) -> bool {
        self.ended
            .iter()
            .any(|(ended, status)| ended == turn_id && *status != TurnStatus::Completed)
    }

    /// The permissions that govern a thread: its own, else its parent's.
    pub(crate) fn permissions_of(&self, thread_id: &str) -> Option<&Permissions> {
        let mut current = thread_id;
        // Bounded: a cycle would be a server bug.
        for _ in 0..32 {
            if let Some(permissions) = self.permissions.get(current) {
                return Some(permissions);
            }
            current = self.parents.get(current)?;
        }
        None
    }

    pub(crate) fn handle(&mut self, incoming: Incoming) -> Output {
        let mut out = Output::default();
        match incoming {
            Incoming::Notification { method, params } => {
                self.notification(&method, params, &mut out);
            }
            Incoming::Request { id, method, params } => {
                self.request(id, &method, params, &mut out);
            }
            Incoming::Closed(error) => self.closed(&error, &mut out),
        }
        out
    }

    /// Decodes notification params, telling the user once per method when it cannot.
    fn decode<T: DeserializeOwned>(
        &mut self,
        method: &str,
        params: Value,
        out: &mut Output,
    ) -> Option<T> {
        let decoded = serde_json::from_value(params).ok();
        if decoded.is_none() && self.unreadable.insert(method.to_owned()) {
            out.account(EventKind::Notice {
                level: NoticeLevel::Warning,
                message: format!("Codex sent a {method} notification this version cannot read."),
            });
        }
        decoded
    }

    fn notification(&mut self, method: &str, params: Value, out: &mut Output) {
        macro_rules! read {
            ($type:ty) => {
                match self.decode::<$type>(method, params, out) {
                    Some(value) => value,
                    None => return,
                }
            };
        }
        match method {
            "turn/started" => {
                let n = read!(p::TurnStartedNotification);
                self.open_turn(&n.thread_id, &n.turn.id);
                out.emit(&n.thread_id, Some(&n.turn.id), EventKind::TurnStarted);
            }
            "turn/completed" => {
                let n = read!(p::TurnCompletedNotification);
                self.turn_completed(n, out);
            }
            "item/started" => {
                let n = read!(p::ItemStartedNotification);
                if self.stopped(&n.turn_id) {
                    return;
                }
                self.item_started(&n.thread_id, &n.turn_id, n.item, out);
            }
            "item/completed" => {
                let n = read!(p::ItemCompletedNotification);
                if self.stopped(&n.turn_id) {
                    return;
                }
                self.item_completed(&n.thread_id, &n.turn_id, n.item, out);
            }
            "item/agentMessage/delta" => {
                let n = read!(p::AgentMessageDeltaNotification);
                self.message_delta(n, out);
            }
            "item/reasoning/summaryTextDelta" => {
                let n = read!(p::ReasoningSummaryTextDeltaNotification);
                let part = format!("summary:{}", n.summary_index);
                self.reasoning_delta(&n.thread_id, &n.turn_id, n.item_id, part, n.delta, out);
            }
            "item/reasoning/textDelta" => {
                let n = read!(p::ReasoningTextDeltaNotification);
                let part = format!("content:{}", n.content_index);
                self.reasoning_delta(&n.thread_id, &n.turn_id, n.item_id, part, n.delta, out);
            }
            "item/plan/delta" => {
                let n = read!(p::PlanDeltaNotification);
                if n.delta.is_empty() {
                    return;
                }
                if let Some(turn) = self.turns.get_mut(&n.turn_id) {
                    match turn.plans.iter_mut().find(|(id, _)| *id == n.item_id) {
                        Some((_, text)) => text.push_str(&n.delta),
                        None => turn.plans.push((n.item_id.clone(), n.delta.clone())),
                    }
                }
                out.emit(
                    &n.thread_id,
                    Some(&n.turn_id),
                    EventKind::PlanDelta {
                        item_id: n.item_id,
                        delta: n.delta,
                    },
                );
            }
            "item/commandExecution/outputDelta" => {
                let n = read!(p::CommandExecutionOutputDeltaNotification);
                out.emit(
                    &n.thread_id,
                    Some(&n.turn_id),
                    EventKind::ToolOutputDelta {
                        item_id: n.item_id,
                        delta: n.delta,
                    },
                );
            }
            "turn/plan/updated" => {
                let n = read!(p::TurnPlanUpdatedNotification);
                let steps = n
                    .plan
                    .into_iter()
                    .enumerate()
                    .map(|(index, step)| TodoStep {
                        text: items::or_else(&step.step, || format!("Step {}", index + 1)),
                        status: match step.status {
                            p::TurnPlanStepStatus::Completed => StepStatus::Completed,
                            p::TurnPlanStepStatus::InProgress => StepStatus::Running,
                            _ => StepStatus::Pending,
                        },
                    })
                    .collect();
                let explanation = n
                    .explanation
                    .map(|text| text.trim().to_owned())
                    .filter(|text| !text.is_empty());
                out.emit(
                    &n.thread_id,
                    Some(&n.turn_id),
                    EventKind::TodoList { explanation, steps },
                );
            }
            "thread/tokenUsage/updated" => {
                let n = read!(p::ThreadTokenUsageUpdatedNotification);
                let usage = n.token_usage;
                let count = |value: i64| u64::try_from(value).unwrap_or(0);
                out.emit(
                    &n.thread_id,
                    Some(&n.turn_id),
                    EventKind::Usage(TokenUsage {
                        used_tokens: count(usage.last.total_tokens),
                        total_processed_tokens: Some(count(usage.total.total_tokens)),
                        max_tokens: usage.model_context_window.map(count),
                        input_tokens: Some(count(usage.last.input_tokens)),
                        cached_input_tokens: Some(count(usage.last.cached_input_tokens)),
                        output_tokens: Some(count(usage.last.output_tokens)),
                        reasoning_output_tokens: Some(count(usage.last.reasoning_output_tokens)),
                    }),
                );
            }
            "account/rateLimits/updated" => {
                let update = &params["rateLimits"];
                let windows = usage::changed_windows(update, &self.rate_limits);
                usage::merge(&mut self.rate_limits, update);
                if !windows.is_empty() {
                    out.account(EventKind::UsageLimits { windows });
                }
            }
            "account/login/completed" => {
                let n = read!(p::AccountLoginCompletedNotification);
                out.account(EventKind::LoginCompleted {
                    login_id: n.login_id,
                    success: n.success,
                    error: n.error,
                });
            }
            "model/rerouted" => {
                let n = read!(p::ModelReroutedNotification);
                out.emit(
                    &n.thread_id,
                    Some(&n.turn_id),
                    EventKind::ModelRerouted { model: n.to_model },
                );
            }
            "hook/completed" => {
                let n = read!(p::HookCompletedNotification);
                hook_notices(&n, out);
            }
            "error" => {
                let n = read!(p::ErrorNotification);
                self.turn_error(n, out);
            }
            "item/autoApprovalReview/completed" => {
                let n = read!(p::ItemGuardianApprovalReviewCompletedNotification);
                let rationale = n.review.rationale.as_deref().unwrap_or_default().trim();
                if matches!(n.review.status, p::GuardianApprovalReviewStatus::Denied)
                    && !rationale.is_empty()
                    && let Some(item) = n.target_item_id
                    && let Some(turn) = self.turns.get_mut(&n.turn_id)
                {
                    turn.denials.insert(
                        item,
                        format!("Auto-review denied this command: {rationale}"),
                    );
                }
            }
            "serverRequest/resolved" => {
                let id = &params["requestId"];
                if let Some(index) = self
                    .pending
                    .iter()
                    .position(|pending| pending.rpc_id == *id)
                {
                    let pending = self.pending.remove(index);
                    out.emit(
                        &pending.thread_id,
                        pending.turn_id.as_deref(),
                        EventKind::RequestResolved {
                            request_id: pending.request_id,
                        },
                    );
                }
            }
            "thread/closed" => {
                let n = read!(p::ThreadClosedNotification);
                // Unloading a thread kills its terminals without completing their items.
                self.finish_tools(out, ToolStatus::Interrupted, |running| {
                    running.thread_id == n.thread_id
                        && matches!(running.call.tool, Tool::Command { .. })
                });
                self.closed_threads.insert(n.thread_id);
            }
            _ => {}
        }
    }

    pub(crate) fn finish_tools(
        &mut self,
        out: &mut Output,
        status: ToolStatus,
        matches: impl Fn(&Running) -> bool,
    ) {
        self.running.retain(|running| {
            if !matches(running) {
                return true;
            }
            let mut call = running.call.clone();
            call.status = status;
            out.emit(
                &running.thread_id,
                Some(&running.turn_id),
                EventKind::ToolFinished(call),
            );
            false
        });
    }

    fn message_delta(&mut self, n: p::AgentMessageDeltaNotification, out: &mut Output) {
        if n.delta.is_empty() {
            return;
        }
        if let Some(turn) = self.turns.get_mut(&n.turn_id) {
            let index = turn.messages.iter().position(|m| m.item_id == n.item_id);
            match index {
                Some(index) => turn.messages[index].text.push_str(&n.delta),
                None => turn.messages.push(Message {
                    item_id: n.item_id.clone(),
                    text: n.delta.clone(),
                    is_async: false,
                }),
            }
            let is_async = turn
                .messages
                .iter()
                .any(|m| m.item_id == n.item_id && m.is_async);
            if !is_async {
                turn.latest_message = Some(n.item_id.clone());
            }
            // A second tagged final answer may be a silent retry of the first; hold it back.
            let tagged = turn.phases.get(&n.item_id).map(String::as_str) == Some("final_answer");
            if tagged
                && turn.final_answers.contains(&n.item_id)
                && (!turn.completed_answers.is_empty()
                    || turn.final_answers.first() != Some(&n.item_id))
            {
                return;
            }
        }
        out.emit(
            &n.thread_id,
            Some(&n.turn_id),
            EventKind::TextDelta {
                item_id: n.item_id,
                delta: n.delta,
            },
        );
    }

    fn reasoning_delta(
        &mut self,
        thread_id: &str,
        turn_id: &str,
        item_id: String,
        part: String,
        delta: String,
        out: &mut Output,
    ) {
        if delta.is_empty() {
            return;
        }
        if let Some(turn) = self.turns.get_mut(turn_id) {
            match turn
                .reasoning
                .iter_mut()
                .find(|(id, p, _)| *id == item_id && *p == part)
            {
                Some((_, _, text)) => text.push_str(&delta),
                None => turn
                    .reasoning
                    .push((item_id.clone(), part.clone(), delta.clone())),
            }
        }
        out.emit(
            thread_id,
            Some(turn_id),
            EventKind::ReasoningDelta {
                item_id,
                part,
                delta,
            },
        );
    }

    fn register_children(&mut self, parent: &str, children: &[String]) {
        for child in children {
            if child != parent {
                self.parents.insert(child.clone(), parent.to_owned());
            }
        }
    }

    fn record_steer(
        &mut self,
        thread_id: &str,
        turn_id: &str,
        client_id: Option<String>,
        out: &mut Output,
    ) {
        let Some(turn) = self.turns.get_mut(turn_id) else {
            return;
        };
        turn.prompt_recorded = true;
        if let Some(message_id) = client_id
            && turn.steers.insert(message_id.clone())
        {
            out.emit(
                thread_id,
                Some(turn_id),
                EventKind::SteerRecorded { message_id },
            );
        }
    }

    fn item_started(
        &mut self,
        thread_id: &str,
        turn_id: &str,
        item: p::ThreadItem,
        out: &mut Output,
    ) {
        match item {
            p::ThreadItem::UserMessage { client_id, .. } => {
                self.record_steer(thread_id, turn_id, client_id, out);
            }
            p::ThreadItem::AgentMessage {
                id,
                phase,
                delivery,
                ..
            } => {
                let Some(turn) = self.turns.get_mut(turn_id) else {
                    return;
                };
                let phase = phase.map(|phase| phase.as_str().to_owned());
                if phase.as_deref().is_none_or(|phase| phase == "final_answer") {
                    turn.final_answers.push(id.clone());
                }
                if delivery.is_some_and(|delivery| delivery.as_str() == "async") {
                    turn.messages.push(Message {
                        item_id: id.clone(),
                        text: String::new(),
                        is_async: true,
                    });
                }
                if let Some(phase) = phase {
                    turn.phases.insert(id, phase);
                }
            }
            item => {
                if let p::ThreadItem::CollabAgentToolCall {
                    receiver_thread_ids,
                    ..
                } = &item
                {
                    self.register_children(thread_id, receiver_thread_ids);
                }
                let Some((mut call, process_id)) = items::tool_call(item, false) else {
                    return;
                };
                self.note_file_change(turn_id, &call.item_id, &call.tool);
                if call.status == ToolStatus::Running {
                    self.running
                        .retain(|r| r.thread_id != thread_id || r.call.item_id != call.item_id);
                    self.running.push(Running {
                        thread_id: thread_id.to_owned(),
                        turn_id: turn_id.to_owned(),
                        call: call.clone(),
                        process_id,
                    });
                } else {
                    self.apply_denial(turn_id, &mut call);
                }
                out.emit(thread_id, Some(turn_id), EventKind::ToolStarted(call));
            }
        }
    }

    /// Shows why auto-review declined a command that printed nothing.
    fn apply_denial(&mut self, turn_id: &str, call: &mut ToolCall) {
        if call.status == ToolStatus::Declined
            && let Some(turn) = self.turns.get_mut(turn_id)
            && let Some(denial) = turn.denials.remove(&call.item_id)
            && let Tool::Command { output, .. } = &mut call.tool
            && output.as_deref().is_none_or(str::is_empty)
        {
            *output = Some(denial);
        }
    }

    fn item_completed(
        &mut self,
        thread_id: &str,
        turn_id: &str,
        item: p::ThreadItem,
        out: &mut Output,
    ) {
        match item {
            p::ThreadItem::UserMessage { client_id, .. } => {
                self.record_steer(thread_id, turn_id, client_id, out);
            }
            p::ThreadItem::AgentMessage {
                id,
                text,
                phase,
                delivery,
                questions,
                ..
            } => {
                let phase = phase.map(|phase| phase.as_str().to_owned());
                let mut text = text;
                if let Some(turn) = self.turns.get_mut(turn_id) {
                    if let Some(index) = turn.messages.iter().position(|m| m.item_id == id) {
                        let buffered = turn.messages.remove(index);
                        if text.is_empty() {
                            text = buffered.text;
                        }
                    }
                    if turn.final_answers.contains(&id) {
                        let tagged = turn.phases.get(&id).map(String::as_str)
                            == Some("final_answer")
                            || phase.as_deref() == Some("final_answer");
                        if !turn.completed_answers.is_empty()
                            && (text.is_empty()
                                || (tagged && turn.completed_answers.contains(&text)))
                        {
                            return;
                        }
                        turn.completed_answers.insert(text.clone());
                    }
                }
                let is_async = delivery.is_some_and(|delivery| delivery.as_str() == "async");
                if is_async && let Some(questions) = questions.filter(|q| !q.is_empty()) {
                    out.emit(
                        thread_id,
                        Some(turn_id),
                        EventKind::QuestionsAsked(message_questions(&id, questions)),
                    );
                } else if !text.is_empty() {
                    out.emit(
                        thread_id,
                        Some(turn_id),
                        EventKind::Text {
                            item_id: id,
                            text,
                            phase,
                        },
                    );
                }
            }
            p::ThreadItem::Reasoning {
                id,
                summary,
                content,
            } => {
                let mut parts = Vec::new();
                if let Some(turn) = self.turns.get_mut(turn_id) {
                    turn.reasoning.retain(|(item, part, text)| {
                        if *item != id {
                            return true;
                        }
                        parts.push((part.clone(), text.clone()));
                        false
                    });
                }
                for (stream, texts) in [("summary", summary), ("content", content)] {
                    for (index, text) in texts.into_iter().enumerate() {
                        let part = format!("{stream}:{index}");
                        match parts.iter_mut().find(|(p, _)| *p == part) {
                            Some((_, buffered)) if !text.is_empty() => *buffered = text,
                            Some(_) => {}
                            None => parts.push((part, text)),
                        }
                    }
                }
                for (part, text) in parts.into_iter().filter(|(_, text)| !text.is_empty()) {
                    out.emit(
                        thread_id,
                        Some(turn_id),
                        EventKind::Reasoning {
                            item_id: id.clone(),
                            part,
                            text,
                        },
                    );
                }
            }
            p::ThreadItem::Plan { id, text } => {
                let mut markdown = text;
                if let Some(turn) = self.turns.get_mut(turn_id)
                    && let Some(index) = turn.plans.iter().position(|(item, _)| *item == id)
                {
                    let (_, buffered) = turn.plans.remove(index);
                    if markdown.is_empty() {
                        markdown = buffered;
                    }
                }
                if !markdown.is_empty() {
                    out.emit(
                        thread_id,
                        Some(turn_id),
                        EventKind::Plan {
                            item_id: id,
                            markdown,
                        },
                    );
                }
            }
            item => {
                if let p::ThreadItem::CollabAgentToolCall {
                    receiver_thread_ids,
                    ..
                } = &item
                {
                    self.register_children(thread_id, receiver_thread_ids);
                }
                if let p::ThreadItem::SubAgentActivity {
                    agent_thread_id, ..
                } = &item
                {
                    self.register_children(thread_id, std::slice::from_ref(agent_thread_id));
                }
                let Some((mut call, process_id)) = items::tool_call(item, true) else {
                    return;
                };
                self.running
                    .retain(|r| r.thread_id != thread_id || r.call.item_id != call.item_id);
                if call.status == ToolStatus::Running {
                    self.running.push(Running {
                        thread_id: thread_id.to_owned(),
                        turn_id: turn_id.to_owned(),
                        call: call.clone(),
                        process_id,
                    });
                }
                self.apply_denial(turn_id, &mut call);
                out.emit(thread_id, Some(turn_id), EventKind::ToolFinished(call));
            }
        }
    }

    fn turn_error(&mut self, n: p::ErrorNotification, out: &mut Output) {
        let error = n.error;
        let info = error.codex_error_info;
        let code = items::error_code(&info);
        let details = error
            .additional_details
            .as_deref()
            .map(str::trim)
            .filter(|details| !details.is_empty());
        let class = if n.will_retry {
            let transport = code
                .is_some_and(|code| code.starts_with("http") || code.starts_with("responseStream"));
            if items::usage_limit(&info) {
                FailureClass::UsageLimit
            } else if transport {
                FailureClass::TransportError
            } else {
                FailureClass::ProviderError
            }
        } else {
            items::failure_class(&info)
        };
        let failure = Failure {
            message: details.unwrap_or(&error.message).to_owned(),
            details: None,
            code: code.map(str::to_owned),
            http_status: items::http_status(&info),
            class,
            reset_at: None,
        };
        if !n.will_retry {
            // Reported with the end of the turn.
            if let Some(turn) = self.turns.get_mut(&n.turn_id) {
                turn.failure = Some(Noted {
                    native_message: error.message,
                    native_code: failure.code.clone(),
                    needs_evidence: items::needs_evidence(&info),
                    failure,
                });
            } else {
                out.emit(
                    &n.thread_id,
                    Some(&n.turn_id),
                    EventKind::Error {
                        failure,
                        will_retry: false,
                        attempt: None,
                        max_attempts: None,
                    },
                );
            }
            return;
        }
        let progress = items::retry_progress(&error.message);
        let previous = self
            .turns
            .get(&n.turn_id)
            .and_then(|turn| turn.retry.as_ref())
            .map_or(0, |retry| retry.attempt);
        let attempt = progress.map_or(previous + 1, |(attempt, _)| attempt);
        if let Some(turn) = self.turns.get_mut(&n.turn_id) {
            turn.retry = Some(Retried {
                attempt,
                details: details.map_or_else(
                    || error.message.clone(),
                    |_| error.additional_details.clone().unwrap_or_default(),
                ),
                class: items::failure_class(&info),
            });
        }
        out.emit(
            &n.thread_id,
            Some(&n.turn_id),
            EventKind::Error {
                failure,
                will_retry: true,
                attempt: Some(attempt),
                // Codex drops the count once it waits for the network, which has no limit.
                max_attempts: progress.map(|(_, max)| max),
            },
        );
    }

    /// The failure of a failed turn, preferring what the `error` notification already said.
    fn terminal_failure(&self, turn: &mut Turn, error: Option<p::TurnError>) -> Failure {
        let noted = turn.failure.take();
        let (message, info) = match error {
            Some(error) => (Some(error.message), error.codex_error_info),
            None => (None, Value::Null),
        };
        let code = items::error_code(&info);
        let class = items::failure_class(&info);
        // Retry exhaustion without a status cannot replace the notification's evidence.
        let completion_has_class = code.is_some() && !items::needs_evidence(&info);
        let previous = noted.as_ref().map(|noted| &noted.failure);
        let reuse = noted.as_ref().filter(|noted| {
            message.as_ref().is_none_or(|m| *m == noted.native_message)
                && code.is_none_or(|code| Some(code) == noted.native_code.as_deref())
                && (!completion_has_class || noted.failure.class == class)
        });
        let mut failure = match reuse {
            Some(noted) => noted.failure.clone(),
            None => Failure {
                message: message
                    .clone()
                    .or_else(|| previous.map(|p| p.message.clone()))
                    .unwrap_or_else(|| "Codex could not finish the turn.".to_owned()),
                details: None,
                code: code.map(str::to_owned),
                http_status: items::http_status(&info),
                class,
                reset_at: None,
            },
        };
        // Codex 0.164 reports an exhausted stream error as `other` with the same details.
        let ambiguous = if info.is_null() {
            failure.code.as_deref() == Some("other")
        } else {
            items::needs_evidence(&info)
        };
        if ambiguous
            && failure.class == FailureClass::ProviderError
            && noted.as_ref().is_none_or(|noted| {
                noted.failure.class == FailureClass::TransportError || noted.needs_evidence
            })
        {
            let after_retry = turn.retry.as_ref().is_some_and(|retry| {
                message.as_deref() == Some(retry.details.as_str())
                    && retry.class == FailureClass::TransportError
            });
            let after_notification = noted.as_ref().is_some_and(|noted| {
                noted.failure.class == FailureClass::TransportError
                    && message.as_deref() == Some(noted.native_message.as_str())
            });
            if after_retry || after_notification {
                failure.class = FailureClass::TransportError;
            }
        }
        if failure.http_status.is_none() {
            failure.http_status = items::http_status(&info);
        }
        if failure.class == FailureClass::UsageLimit {
            let now = (self.now)();
            failure.reset_at = usage::exhausted_until(&self.rate_limits, now)
                .or_else(|| usage::message_reset_at(&failure.message, now, &self.zone));
        }
        failure
    }

    fn turn_completed(&mut self, n: p::TurnCompletedNotification, out: &mut Output) {
        let turn_id = n.turn.id;
        let thread_id = n.thread_id;
        let mut turn = self.turns.remove(&turn_id).unwrap_or_default();
        if self.ended.len() == ENDED_TURNS {
            self.ended.pop_front();
        }

        let native = match n.turn.status {
            p::TurnStatus::Interrupted => TurnStatus::Interrupted,
            p::TurnStatus::Failed => TurnStatus::Failed,
            _ => TurnStatus::Completed,
        };
        let status = if native == TurnStatus::Completed && turn.interrupting {
            TurnStatus::Interrupted
        } else {
            native
        };
        self.ended.push_back((turn_id.clone(), status));
        let prompt_dropped = native == TurnStatus::Interrupted
            && !turn.prompt_recorded
            && !n
                .turn
                .items
                .iter()
                .any(|item| matches!(item, p::ThreadItem::UserMessage { .. }));

        // Replies still buffered never completed: keep the latest and the async ones, and
        // drop those a later reply superseded, as after a silent stream retry.
        for message in std::mem::take(&mut turn.messages) {
            let reported = n.turn.items.iter().any(|item| {
                matches!(item, p::ThreadItem::AgentMessage { id, .. } if *id == message.item_id)
            });
            let superseded = !reported
                && !message.is_async
                && turn
                    .latest_message
                    .as_ref()
                    .is_some_and(|latest| *latest != message.item_id);
            if !superseded && !message.text.is_empty() {
                out.emit(
                    &thread_id,
                    Some(&turn_id),
                    EventKind::Text {
                        phase: turn.phases.get(&message.item_id).cloned(),
                        item_id: message.item_id,
                        text: message.text,
                    },
                );
            }
        }
        for (item_id, part, text) in std::mem::take(&mut turn.reasoning) {
            out.emit(
                &thread_id,
                Some(&turn_id),
                EventKind::Reasoning {
                    item_id,
                    part,
                    text,
                },
            );
        }
        for (item_id, markdown) in std::mem::take(&mut turn.plans) {
            out.emit(
                &thread_id,
                Some(&turn_id),
                EventKind::Plan { item_id, markdown },
            );
        }

        let unfinished = match status {
            TurnStatus::Interrupted => ToolStatus::Interrupted,
            TurnStatus::Failed => ToolStatus::Failed,
            TurnStatus::Completed => ToolStatus::Cancelled,
        };
        // A completed turn's commands may go on in the background.
        let keeps_commands = status == TurnStatus::Completed;
        self.finish_tools(out, unfinished, |running| {
            running.turn_id == turn_id
                && !(keeps_commands && matches!(running.call.tool, Tool::Command { .. }))
        });
        if keeps_commands && self.running.iter().any(|r| r.turn_id == turn_id) {
            out.settle = Some((thread_id.clone(), turn_id.clone()));
        }

        let failure =
            (status == TurnStatus::Failed).then(|| self.terminal_failure(&mut turn, n.turn.error));
        out.emit(
            &thread_id,
            Some(&turn_id),
            EventKind::TurnEnded {
                status,
                failure,
                prompt_dropped,
            },
        );
    }

    fn closed(&mut self, error: &Error, out: &mut Output) {
        let failure = Failure {
            message: error.to_string(),
            details: None,
            code: None,
            http_status: None,
            class: FailureClass::TransportError,
            reset_at: None,
        };
        self.pending.clear();
        self.finish_tools(out, ToolStatus::Failed, |_| true);
        for (turn_id, turn) in self.turns.drain() {
            out.emit(
                &turn.thread_id,
                Some(&turn_id),
                EventKind::TurnEnded {
                    status: TurnStatus::Failed,
                    failure: Some(failure.clone()),
                    prompt_dropped: false,
                },
            );
        }
        out.account(EventKind::Error {
            failure,
            will_retry: false,
            attempt: None,
            max_attempts: None,
        });
    }

    /// Answers of an approval request the server should get now, without asking anyone.
    pub(crate) fn reply(out: &mut Output, id: Value, result: Value) {
        out.replies.push((id, Ok(result)));
    }

    pub(crate) fn refuse(out: &mut Output, id: Value, code: i64, message: String) {
        out.replies.push((id, Err((code, message))));
    }

    pub(crate) fn failed_handler(out: &mut Output, id: Value, method: &str) {
        let message = format!("Codex App Server request handler failed for method '{method}'");
        out.replies.push((id, Err((-32603, message))));
    }

    pub(crate) fn decline(out: &mut Output, id: Value) {
        out.replies.push((id, Ok(json!({ "action": "cancel" }))));
    }
}

fn message_questions(item_id: &str, questions: Vec<p::AsyncUserInputQuestion>) -> QuestionRequest {
    QuestionRequest {
        request_id: format!("async:{item_id}"),
        item_id: Some(item_id.to_owned()),
        reply_by_message: true,
        questions: questions
            .into_iter()
            .enumerate()
            .map(|(index, question)| Question {
                id: index.to_string(),
                header: "Question".to_owned(),
                question: items::or_else(&question.title, || "Choose an answer.".to_owned()),
                options: question
                    .options
                    .unwrap_or_default()
                    .into_iter()
                    .map(|label| QuestionOption {
                        label,
                        description: String::new(),
                        value: None,
                    })
                    .collect(),
                multi_select: false,
            })
            .collect(),
    }
}

fn hook_notices(n: &p::HookCompletedNotification, out: &mut Output) {
    let Some(turn_id) = n.turn_id.as_deref() else {
        return;
    };
    let text = |kind: &str| {
        n.run
            .entries
            .iter()
            .filter(|entry| entry.kind.as_str() == kind)
            .map(|entry| entry.text.trim())
            .filter(|text| !text.is_empty())
            .collect::<Vec<_>>()
            .join("\n")
    };
    let source = n
        .run
        .source
        .as_ref()
        .map(|source| format!(" ({})", source.as_str()))
        .unwrap_or_default();
    let label = format!("{} hook{source}", n.run.event_name.as_str());
    let stopped = if n.run.status.as_str() == "stopped" {
        text("stop")
    } else {
        String::new()
    };
    for message in [text("warning"), stopped] {
        if !message.is_empty() {
            out.emit(
                &n.thread_id,
                Some(turn_id),
                EventKind::Notice {
                    level: NoticeLevel::Warning,
                    message: format!("{label}: {message}"),
                },
            );
        }
    }
}
