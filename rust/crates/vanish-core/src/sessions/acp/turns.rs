//! One turn: what the agent sends from the prompt until nothing more belongs to it.

mod children;

use std::collections::HashMap;
use std::path::Path;
use std::time::Duration;

use indexmap::IndexMap;
use serde_json::{Value, json};
use tokio::sync::oneshot;
use tokio::time::Instant;
use vanish_acp::{Steps, UpdateSteps, display_text, is_forwarded_child_call};
use vanish_contracts::{
    DateTimeUtc, MessageId, OrchestrationV2ProviderFailure, OrchestrationV2ProviderFailureClass,
    OrchestrationV2ProviderTurn, OrchestrationV2TurnItemStatus as Status, RuntimeRequestId,
    TurnTokenUsage,
};

use super::AcpHost;
use super::background::Detached;
use super::failure::{self, Aftermath, Cut};
use super::input::{Delivery, is_compaction};
use super::plans::{self, Change, Plans};
use super::records::{Records, read};
use super::requests::Pending;
use super::steer::{self, Action, Output, Queued, Steering};
use super::text::{Ink, Kind, Texts};
use super::tools::{self, COMPACTION, Call, Waits};
use super::usage::TurnUsage;
use crate::ids;
use crate::model::{
    IdSource, SteerStatus, TerminalStatus, ThreadDisposition, TurnInput, TurnTerminal, Update,
};
use crate::sessions::bridge::{
    Failure, ItemPositions, TurnScope, item_update, provider_failure, terminal, turn_item,
};

/// A settled turn may still get the end of a reply.
const DEBOUNCE: Duration = Duration::from_secs(3);
/// A reply that began must end with a `usage_update`. This long without a word, it will not.
const REPLY_QUIET: Duration = Duration::from_secs(2 * 60);
/// The agent cancelled the prompt itself: it may be about to exit, which is the better reason.
const CANCEL_GRACE: Duration = Duration::from_secs(3);
/// Silence after which a prompt is given up.
const INACTIVITY: Duration = Duration::from_secs(15 * 60);
/// Silence after which work the turn or the thread waits for is given up.
pub(super) const HOLD: Duration = Duration::from_secs(30 * 60);
/// A deadline seen this late passed while the computer slept, which is no silence of the agent.
pub(super) const OVERSLEPT: Duration = Duration::from_secs(60);
/// `agy` answers a prompt only once its background commands ended. A reply that ended in text
/// and is followed by nothing for this long is complete.
const REPLY_COMPLETE: Duration = Duration::from_secs(10);

macro_rules! ink {
    ($turn:ident, $now:expr) => {
        Ink {
            records: &$turn.records,
            positions: &mut $turn.positions,
            now: $now,
        }
    };
}

/// What a turn needs from the session around it.
pub(super) struct Around<'a> {
    pub now: DateTimeUtc,
    pub cwd: &'a Path,
    pub host: &'a dyn AcpHost,
    pub ids: &'a dyn IdSource,
    /// Plans with an id, which outlive the turn.
    pub plans: &'a mut Plans,
    /// The fill of the context window before this update.
    pub used_tokens: Option<u64>,
}

/// A prompt the agent has not answered.
pub(super) struct Sent {
    sequence: u64,
    pub delivery: Delivery,
    /// The message that steered the turn with it.
    steer: Option<MessageId>,
}

/// How a turn ends.
pub(super) struct End {
    pub status: TerminalStatus,
    pub failure: Option<OrchestrationV2ProviderFailure>,
    /// What is left of the conversation.
    pub aftermath: Aftermath,
}

impl End {
    pub(super) fn of(status: TerminalStatus) -> Self {
        Self {
            status,
            failure: None,
            aftermath: Aftermath::Reusable,
        }
    }

    pub(super) fn failed(failure: &Failure<'_>) -> Self {
        Self {
            status: TerminalStatus::Failed,
            failure: Some(provider_failure(failure)),
            aftermath: Aftermath::Reusable,
        }
    }

    pub(super) fn cut(cut: Cut) -> Self {
        Self {
            status: TerminalStatus::Failed,
            failure: Some(cut.failure),
            aftermath: cut.aftermath,
        }
    }
}

pub(super) struct Turn {
    pub records: Records,
    pub input: Box<TurnInput>,
    native_id: String,
    session_id: String,
    started_at: DateTimeUtc,
    positions: ItemPositions,
    texts: Texts,
    calls: IndexMap<String, Call>,
    children: IndexMap<String, children::Child>,
    todos: UpdateSteps,
    /// The plan without an id.
    plan: Plans,
    pub pending: IndexMap<RuntimeRequestId, Pending>,
    steering: Steering,
    prompts: HashMap<i64, Sent>,
    sent: u64,
    usage: TurnUsage,
    /// A reply began and its end was not reported.
    reply_open: bool,
    /// The last output was text.
    ends_in_text: bool,
    /// When a reply ended in text, until something follows it.
    replied: Option<Instant>,
    /// How the turn ends once nothing more is expected: the prompt was answered.
    settled: Option<TerminalStatus>,
    finish_at: Option<Instant>,
    last_word: Instant,
    /// The user stopped it.
    pub interrupted: bool,
    /// Who waits for the end.
    pub waiters: Vec<oneshot::Sender<()>>,
    elicitations: u64,
    /// The agent replaced its history since the session last asked.
    pub compacted: bool,
    pub out: Vec<Update>,
}

impl Turn {
    pub(super) fn new(
        input: TurnInput,
        records: &dyn Fn(TurnScope) -> Records,
        driver: &vanish_contracts::ProviderDriverKind,
        session_id: &str,
        now: DateTimeUtc,
    ) -> Self {
        let native_id = format!("{session_id}:turn:{}", input.provider_turn_ordinal);
        let mut records = records(TurnScope {
            driver: driver.clone(),
            thread_id: input.app_thread.id.clone(),
            run_id: Some(input.run_id.clone()),
            provider_thread_id: input.provider_thread.id.clone(),
            // Replaced below: the id also names the instance.
            provider_turn_id: ids::provider_turn(driver, &native_id),
            parent_node_id: input.root_node_id.clone(),
            root_node_id: input.root_node_id.clone(),
        });
        records.scope.provider_turn_id =
            ids::provider_turn(driver, &ids::instance_scoped(&records.instance, &native_id));
        Self {
            positions: ItemPositions::new(input.provider_turn_ordinal),
            texts: Texts::new(native_id.clone()),
            records,
            input: Box::new(input),
            native_id,
            session_id: session_id.to_owned(),
            started_at: now,
            calls: IndexMap::new(),
            children: IndexMap::new(),
            todos: UpdateSteps::default(),
            plan: Plans::new(),
            pending: IndexMap::new(),
            steering: Steering::default(),
            prompts: HashMap::new(),
            sent: 0,
            usage: TurnUsage::default(),
            reply_open: false,
            ends_in_text: false,
            replied: None,
            settled: None,
            finish_at: None,
            last_word: Instant::now(),
            interrupted: false,
            waiters: Vec::new(),
            elicitations: 0,
            compacted: false,
            out: Vec::new(),
        }
    }

    pub(super) fn native_id(&self) -> &str {
        &self.native_id
    }

    /// The turn as it is stored.
    pub(super) fn record(
        &self,
        ended: Option<(TerminalStatus, DateTimeUtc)>,
    ) -> Option<OrchestrationV2ProviderTurn> {
        let scope = &self.records.scope;
        let mut record: OrchestrationV2ProviderTurn = read(json!({
            "id": scope.provider_turn_id,
            "providerThreadId": scope.provider_thread_id,
            "nodeId": self.input.root_node_id,
            "runAttemptId": self.input.attempt_id,
            "nativeTurnRef": self.records.weak(&self.native_id),
            "ordinal": self.input.provider_turn_ordinal,
            "status": match ended {
                None => json!("running"),
                Some((status, _)) => json!(status),
            },
            "startedAt": self.started_at,
            "completedAt": ended.map(|(_, at)| at),
        }))?;
        record.turn_token_usage = ended.and_then(|(status, _)| self.token_usage(status));
        Some(record)
    }

    fn token_usage(&self, status: TerminalStatus) -> Option<TurnTokenUsage> {
        self.usage.total(
            status == TerminalStatus::Completed,
            self.sent,
            !self.children.is_empty(),
        )
    }

    // Prompts

    /// A prompt went out; its answer ends the turn unless another one follows.
    pub(super) fn prompted(&mut self, rpc: i64, delivery: Delivery, steer: Option<MessageId>) {
        self.sent += 1;
        self.settled = None;
        self.finish_at = None;
        self.replied = None;
        self.last_word = Instant::now();
        self.prompts.insert(
            rpc,
            Sent {
                sequence: self.sent,
                delivery,
                steer,
            },
        );
    }

    /// A Grok turn has just one prompt. Consuming it through the ordinary
    /// response path also makes any later reply to the same RPC a no-op.
    pub(super) fn grok_completion(&self, method: &str, params: &Value) -> Option<(i64, Value)> {
        let id = *self.prompts.keys().next()?;
        let reply = vanish_acp::grok_completion(
            method,
            params,
            &self.session_id,
            self.input.attempt_id.as_str(),
        )?;
        Some((id, reply))
    }

    /// Whether the last prompt was answered.
    fn is_answered(&self) -> bool {
        self.settled.is_some() || !self.prompts.values().any(|sent| sent.sequence == self.sent)
    }

    /// A message is about to be sent into the turn. True when it waits for the reply to end.
    pub(super) fn steered(&mut self, message_id: &MessageId, now: DateTimeUtc) -> bool {
        let answered = self.is_answered();
        match self.steering.queued(answered, self.texts.has_open_reply()) {
            Queued::FinishReply => self.texts.finish_reply(ink!(self, now), &mut self.out),
            Queued::Next => {}
            Queued::Wait => {
                self.steering.pending.push(steer::Pending {
                    message_id: message_id.clone(),
                });
                return true;
            }
        }
        false
    }

    pub(super) fn steer_status(
        &mut self,
        message_id: MessageId,
        status: SteerStatus,
        at_prompt_start: bool,
    ) {
        let scope = &self.records.scope;
        self.out.push(Update::SteerUpdated {
            driver: scope.driver.clone(),
            thread_id: scope.thread_id.clone(),
            run_id: self.input.run_id.clone(),
            message_id,
            status,
            at_prompt_start: at_prompt_start.then_some(true),
        });
    }

    /// The agent answered the prompt `rpc`: what it knows from now on, and the end of the turn
    /// when that is it.
    pub(super) fn answered(
        &mut self,
        rpc: i64,
        response: &Value,
        around: &mut Around<'_>,
    ) -> (Option<Delivery>, Option<End>) {
        let Some(sent) = self.prompts.remove(&rpc) else {
            return (None, None);
        };
        let cli = vanish_acp::Cli::from_driver(self.records.scope.driver.as_str());
        self.usage
            .add(&response["usage"], cli == Some(vanish_acp::Cli::Grok));
        self.last_word = Instant::now();
        let reason = response["stopReason"].as_str().unwrap_or_default();
        // A cancelled prompt may not have landed, and a refused one is dropped from the history.
        let delivered = (!matches!(reason, "cancelled" | "refusal" | "error" | "rate_limit"))
            .then_some(sent.delivery);
        if sent.sequence != self.sent {
            return (delivered, None);
        }
        if self.interrupted {
            return (delivered, Some(End::of(TerminalStatus::Interrupted)));
        }
        let failed = match reason {
            "rate_limit" if cli.is_some() => Some(End::failed(&Failure {
                class: Some(OrchestrationV2ProviderFailureClass::UsageLimit),
                message: Some("The agent reached its usage limit. Try again later."),
                retryable: Some(true),
                code: Some(reason),
                ..Failure::default()
            })),
            "refusal" | "error" if cli.is_some() => Some(End::failed(&Failure {
                class: Some(OrchestrationV2ProviderFailureClass::ProviderError),
                message: Some(if reason == "refusal" {
                    "The agent declined this request."
                } else {
                    "The agent reported an error and stopped the turn."
                }),
                code: Some(reason),
                ..Failure::default()
            })),
            // The only reason `agy` refuses a prompt for.
            "refusal" => Some(End::cut(failure::quota(
                self.texts.last_words(),
                around.now,
            ))),
            "end_turn" if cli.is_none() => {
                failure::of_message(self.texts.last_words(), self.has_worked(), around.now)
                    .map(End::cut)
            }
            _ => unfinished(reason).map(|message| {
                End::failed(&Failure {
                    class: Some(OrchestrationV2ProviderFailureClass::ProviderError),
                    message: Some(message),
                    code: Some(reason),
                    ..Failure::default()
                })
            }),
        };
        if failed.is_some() {
            self.end_calls(Status::Failed, false, around);
            return (delivered, failed);
        }
        if reason == "cancelled" {
            self.settled = Some(TerminalStatus::Cancelled);
            self.finish_at = Some(Instant::now() + CANCEL_GRACE);
            return (delivered, None);
        }
        if !self.is_held() {
            return (delivered, Some(End::of(TerminalStatus::Completed)));
        }
        self.settled = Some(TerminalStatus::Completed);
        self.settle_steers(TerminalStatus::Completed);
        self.texts.close(&mut ink!(self, around.now), &mut self.out);
        (delivered, None)
    }

    /// The agent refused the prompt `rpc`. True when that ends the turn.
    pub(super) fn refused(&mut self, rpc: i64) -> bool {
        let Some(sent) = self.prompts.remove(&rpc) else {
            return false;
        };
        let last = sent.sequence == self.sent;
        if let Some(message_id) = sent.steer {
            let waiting = self.steering.pending.len();
            self.steering
                .pending
                .retain(|pending| pending.message_id != message_id);
            // An earlier reply was taken for its answer. The core sends what is pending again.
            if waiting == self.steering.pending.len() {
                self.steer_status(message_id, SteerStatus::Pending, false);
            }
        }
        last
    }

    /// A continuation run has no prompt: it shows what came by itself.
    pub(super) fn continues(&mut self, reply_expected: bool) {
        self.settled = Some(TerminalStatus::Completed);
        self.reply_open |= reply_expected;
        self.arm();
    }

    // Time

    /// Work the agent goes on from by itself, or a question it waits for.
    fn is_held(&self) -> bool {
        let waits = |call: &Call| call.waits == Waits::Turn && call.wakes_agent();
        !self.pending.is_empty() || self.calls.values().any(waits) || self.working_children()
    }

    /// When the turn ends although its prompt is open, because only background commands are
    /// left: its own, or with `background` those of an earlier turn.
    fn outrun(&self, background: bool) -> Option<Instant> {
        let mut open = self.calls.values().filter(|call| call.is_open()).peekable();
        let only_commands = (background || open.peek().is_some())
            && open.all(Call::is_background_command)
            && self.pending.is_empty()
            && !self.working_children();
        let replied = self.replied.filter(|_| only_commands)?;
        (self.settled.is_none() && !self.interrupted).then(|| replied + REPLY_COMPLETE)
    }

    /// The turn no longer waits for what the agent goes on from.
    fn release(&mut self, waits: Waits) {
        for call in self.calls.values_mut() {
            if call.waits == Waits::Turn && call.wakes_agent() {
                call.waits = waits;
            }
        }
    }

    /// Sets when a settled turn ends, after anything that may keep it open.
    fn arm(&mut self) {
        if self.settled.is_none() || self.interrupted {
            return;
        }
        self.finish_at = (!self.is_held()).then(|| {
            let wait = if self.reply_open && self.children.is_empty() {
                REPLY_QUIET
            } else {
                DEBOUNCE
            };
            Instant::now() + wait
        });
    }

    /// When the silence of the agent ends the turn.
    fn silence_ends(&self) -> Option<Instant> {
        if self.interrupted || self.finish_at.is_some() {
            return None;
        }
        if self.settled.is_some() {
            return Some(self.last_word + HOLD);
        }
        let busy = !self.pending.is_empty() || self.calls.values().any(Call::is_open);
        (!busy).then(|| self.last_word + INACTIVITY)
    }

    /// `background`: commands of an earlier turn still run.
    pub(super) fn deadline(&self, background: bool) -> Option<Instant> {
        [
            self.texts.due(),
            self.finish_at,
            self.outrun(background),
            self.silence_ends(),
        ]
        .into_iter()
        .flatten()
        .min()
    }

    /// Writes text that is due. Some when the turn is over; the agent is then given up when it
    /// said nothing.
    pub(super) fn on_timer(
        &mut self,
        at: Instant,
        now: DateTimeUtc,
        background: bool,
    ) -> Option<Expired> {
        self.texts.flush(at, ink!(self, now), &mut self.out);
        if self.finish_at.is_some_and(|finish| finish <= at) {
            return self.settled.map(Expired::Settled);
        }
        if self.outrun(background).is_some_and(|due| due <= at) {
            self.release(Waits::Thread);
            return Some(Expired::Settled(TerminalStatus::Completed));
        }
        let due = self.silence_ends().filter(|due| *due <= at)?;
        if at.duration_since(due) > OVERSLEPT {
            self.last_word = at;
            return None;
        }
        self.release(Waits::Nobody);
        Some(self.settled.map_or(Expired::Silent, Expired::Settled))
    }

    // Updates

    /// Shows an update of this session.
    pub(super) fn update(&mut self, update: &Value, around: &mut Around<'_>) {
        self.last_word = Instant::now();
        if self.child_update(update, around.now) {
            self.arm();
            return;
        }
        let kind = update["sessionUpdate"].as_str().unwrap_or_default();
        match kind {
            "usage_update" => {
                self.reply_open = false;
                self.replied = self.ends_in_text.then(Instant::now);
                let action = self.steering.reply_ended();
                self.act(action, around.now);
            }
            "agent_message_chunk" | "agent_thought_chunk" => {
                let text = display_text(&update["content"]).filter(|text| !text.is_empty());
                let Some(text) = text else { return };
                let (kind, output) = if kind == "agent_message_chunk" {
                    (Kind::Assistant, Output::Message)
                } else {
                    (Kind::Reasoning, Output::Thought)
                };
                self.output(output, around.now);
                self.texts.append(
                    kind,
                    &text,
                    update["messageId"].as_str(),
                    ink!(self, around.now),
                    &mut self.out,
                );
            }
            "tool_call" | "tool_call_update" => {
                let id = update["toolCallId"].as_str().unwrap_or_default().trim();
                // What a subagent does is not this turn's work.
                if id.is_empty() || is_forwarded_child_call(id, &self.session_id) {
                    return;
                }
                self.call(id, update, around);
            }
            "tool_call_content_chunk" => {
                let id = update["toolCallId"].as_str().unwrap_or_default().trim();
                let text = display_text(&update["content"]).unwrap_or_default();
                if !text.is_empty() && self.calls.contains_key(id) {
                    self.append_output(id, &text, around);
                }
            }
            "plan" | "plan_update" | "plan_removed" => {
                let Some((id, change)) = plans::parse(update) else {
                    return;
                };
                self.output(Output::Other, around.now);
                self.plan(&id, change, around);
            }
            "compaction_update" | "compaction_summary_chunk" => {
                let Some(id) = update["compactionId"].as_str() else {
                    return;
                };
                self.output(Output::Other, around.now);
                self.compaction(&format!("{COMPACTION}{id}"), update, around);
            }
            "notice" => self.notice(update, around.now),
            "user_message_chunk"
            | "session_info_update"
            | "current_mode_update"
            | "config_option_update"
            | "available_commands_update" => return,
            other => self.unsupported(other, around.now),
        }
        self.arm();
    }

    fn output(&mut self, output: Output, now: DateTimeUtc) {
        self.goes_on(output == Output::Message);
        let action = self.steering.output(output);
        self.act(action, now);
    }

    /// The agent is in the middle of a reply.
    fn goes_on(&mut self, with_text: bool) {
        self.reply_open = true;
        self.ends_in_text = with_text;
        self.replied = None;
    }

    fn act(&mut self, action: Action, now: DateTimeUtc) {
        match action {
            Action::None => {}
            Action::MarkReply => {
                self.steering.reply_before = Some(self.texts.has_reply_text());
            }
            Action::Release => self.release_steers(now),
            Action::FinishReply => self.texts.finish_reply(ink!(self, now), &mut self.out),
            Action::FinishSubstantive => {
                if self.texts.has_substantive_reply() {
                    self.texts.finish_reply(ink!(self, now), &mut self.out);
                }
            }
        }
    }

    /// The reply to the waiting messages begins: they go behind the answer before them.
    fn release_steers(&mut self, now: DateTimeUtc) {
        let Some(has_text) = self.steering.reply_before.take() else {
            return;
        };
        if has_text {
            self.texts.finish_reply(ink!(self, now), &mut self.out);
        } else {
            self.texts.close(&mut ink!(self, now), &mut self.out);
        }
        for pending in std::mem::take(&mut self.steering.pending) {
            self.steer_status(pending.message_id, SteerStatus::Completed, true);
        }
    }

    /// The turn ends: messages the agent took in are read, others go back to the queue.
    fn settle_steers(&mut self, status: TerminalStatus) {
        self.steering.reply_before = None;
        let pending = std::mem::take(&mut self.steering.pending);
        if status == TerminalStatus::Completed {
            for pending in pending {
                self.steer_status(pending.message_id, SteerStatus::Completed, false);
            }
        }
    }

    fn call(&mut self, id: &str, update: &Value, around: &mut Around<'_>) {
        let known = self.calls.get(id);
        // Progress of a background command says nothing about the reply.
        let silent = !self.reply_open
            && update["sessionUpdate"] == "tool_call_update"
            && matches!(update["status"].as_str(), None | Some("in_progress"))
            && known.is_some_and(Call::is_background_command);
        let known = known.is_some();
        if !silent {
            if known {
                self.goes_on(false);
            } else {
                self.output(Output::Tool, around.now);
            }
        }
        match self.todos.read(update) {
            Steps::Other => {}
            Steps::Silent => return,
            Steps::List(steps) => {
                self.plan(plans::UNNAMED, Change::Steps(steps), around);
                return;
            }
        }
        let call = self.calls.entry(id.to_owned()).or_insert_with(Call::new);
        call.stopped = self.interrupted;
        let shown = call.update(update);
        let thread = &self.records.scope.thread_id;
        call.complete(|tool, same| around.host.own_result(thread, tool, same));
        if shown {
            self.show(id, around);
        }
    }

    fn append_output(&mut self, id: &str, text: &str, around: &mut Around<'_>) {
        if let Some(call) = self.calls.get_mut(id) {
            call.state.append_text(text);
            if call.update(&json!({})) {
                self.show(id, around);
            }
        }
    }

    /// A compaction is shown like a call, until a summary takes the history's place.
    fn compaction(&mut self, id: &str, update: &Value, around: &mut Around<'_>) {
        let call = self.calls.entry(id.to_owned()).or_insert_with(Call::new);
        if update["sessionUpdate"] == "compaction_summary_chunk" {
            call.update(&json!({"status": "in_progress"}));
            let text = display_text(&update["content"]).unwrap_or_default();
            call.state.append_text(&text);
        } else {
            let mut change = json!({
                "title": "Compact context",
                "kind": "think",
                "status": match update["status"].as_str() {
                    Some("completed") => "completed",
                    Some("failed" | "cancelled") => "failed",
                    _ => "in_progress",
                },
            });
            if let Some(summary) = update.get("summary") {
                let parts: Vec<String> = summary
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(display_text)
                    .filter(|text| !text.is_empty())
                    .collect();
                change["rawOutput"] = match parts.join("\n") {
                    text if text.is_empty() => Value::Null,
                    text => text.into(),
                };
            }
            if let Some(error) = update["error"].as_str() {
                change["rawOutput"] = error.into();
            }
            call.update(&change);
        }
        if call.status() == Status::Completed {
            self.compacted = true;
        }
        self.show(id, around);
    }

    /// Writes a call. A new one ends the text before it.
    fn show(&mut self, id: &str, around: &mut Around<'_>) {
        let Some(call) = self.calls.get(id) else {
            return;
        };
        let now = around.now;
        let native_id = format!("{}:tool:{id}", self.session_id);
        if self.positions.existing(&native_id).is_none() {
            self.texts.tool_started(ink!(self, now), &mut self.out);
        }
        let position = self.positions.get(&native_id, now);
        if !id.starts_with(COMPACTION) {
            let place = (native_id.as_str(), id, position);
            let rows = tools::rows(&self.records, place, call, around.cwd, now);
            self.out.extend(rows);
            return;
        }
        let (node, mut base) = self
            .records
            .tool(&native_id, id, position, call.status(), now);
        base.title = call.state.text_field("title").map(str::to_owned);
        let driver = Some(self.records.scope.driver.clone());
        let item = turn_item!(base, Compaction(OrchestrationV2TurnItemCompaction) {
            driver: driver,
            summary: call.state.output().and_then(vanish_acp::output_text),
            before_token_count: around.used_tokens,
            after_token_count: None,
        });
        self.out.push(node);
        self.out.push(self.records.scope.item_update(item));
    }

    /// Gives calls the agent will not finish a last state. After a completed turn, commands
    /// nobody waits for run on.
    fn end_calls(&mut self, status: Status, only_unstarted: bool, around: &mut Around<'_>) {
        let run_on = status == Status::Completed;
        let open: Vec<String> = self
            .calls
            .iter()
            .filter(|(_, call)| match call.status() {
                Status::Pending => true,
                Status::Running => !only_unstarted && !(run_on && call.waits != Waits::Turn),
                _ => false,
            })
            .map(|(id, _)| id.clone())
            .collect();
        for id in open {
            if let Some(call) = self.calls.get_mut(&id) {
                call.ended = Some(status);
            }
            self.show(&id, around);
        }
    }

    /// The agent's process is gone, or it refused the prompt: then only what never began ends.
    pub(super) fn fail_calls(&mut self, only_unstarted: bool, around: &mut Around<'_>) {
        self.end_calls(Status::Failed, only_unstarted, around);
    }

    fn plan(&mut self, id: &str, change: Change, around: &mut Around<'_>) {
        self.texts.close(&mut ink!(self, around.now), &mut self.out);
        let plans = if id == plans::UNNAMED {
            &mut self.plan
        } else {
            &mut *around.plans
        };
        let turn = (&self.records, self.native_id.as_str(), &mut self.positions);
        self.out.extend(plans::write(
            plans, id, change, turn, around.ids, around.now,
        ));
    }

    /// Something of the turn itself, complete at once. It is no part of the conversation, so
    /// open text goes on.
    fn own_item(
        &mut self,
        native_id: &str,
        started_at: DateTimeUtc,
        now: DateTimeUtc,
    ) -> crate::sessions::bridge::ItemBase {
        let mut position = self.positions.get(native_id, now);
        position.started_at = started_at;
        self.records.scope.base(
            self.records.item_id(native_id),
            Some(self.input.root_node_id.clone()),
            self.records.weak(native_id),
            position,
            Status::Completed,
            now,
        )
    }

    fn notice(&mut self, update: &Value, now: DateTimeUtc) {
        let text = |name: &str, limit: usize| {
            let text = update[name].as_str()?.trim();
            (!text.is_empty()).then(|| text.chars().take(limit).collect::<String>())
        };
        let Some(title) = text("title", 1_024) else {
            return;
        };
        let native_id = format!("{}:notice:{}", self.native_id, self.positions.len());
        let level = update["severity"]
            .as_str()
            .filter(|level| matches!(*level, "warning" | "error"))
            .unwrap_or("info");
        let Some(level) = read(json!(level)) else {
            return;
        };
        let message = match text("description", 4_096) {
            Some(description) => format!("{title}\n\n{description}"),
            None => title.clone(),
        };
        let mut base = self.own_item(&native_id, now, now);
        base.title = Some(title);
        let item = turn_item!(base, SystemNotice(OrchestrationV2TurnItemSystemNotice) {
            message: message,
            level: level,
            mcp_sign_in: None,
        });
        self.out.push(self.records.scope.item_update(item));
    }

    fn unsupported(&mut self, kind: &str, now: DateTimeUtc) {
        if kind.is_empty() {
            return;
        }
        let kind: String = kind.chars().take(256).collect();
        let native_id = format!("{}:unsupported:{kind}", self.native_id);
        if self.positions.existing(&native_id).is_some() {
            return;
        }
        let title = format!("Unsupported ACP update: {kind}");
        let mut base = self.own_item(&native_id, now, now);
        base.title = Some(title.clone());
        let item = turn_item!(base, DynamicTool(OrchestrationV2TurnItemDynamicTool) {
            tool_name: Some(title),
            viewed_image_path: None,
            viewed_image_dimensions: None,
            input: json!({}),
            output: Some(json!({ "updateType": kind })),
            output_omitted: None,
            output_expired: None,
        });
        self.out.push(self.records.scope.item_update(item));
    }

    // Requests

    /// What the call of a permission request is known as, with what the request adds.
    pub(super) fn known_call(&self, id: &str) -> Option<&vanish_acp::ToolState> {
        self.calls.get(id).map(|call| &call.state)
    }

    /// The agent asks the user something about `call`. The place of the request `key` names.
    pub(super) fn asked(&mut self, call: Option<&str>, key: &str, now: DateTimeUtc) -> u64 {
        self.last_word = Instant::now();
        let known = call.is_some_and(|id| self.calls.contains_key(id));
        let child = call.is_some_and(|id| is_forwarded_child_call(id, &self.session_id));
        self.goes_on(false);
        if !known && !child && self.steering.asked() {
            self.release_steers(now);
        }
        self.texts.close(&mut ink!(self, now), &mut self.out);
        self.positions.get(key, now).ordinal
    }

    /// The model used a tool, so it is there and may answer again.
    pub(super) fn has_worked(&self) -> bool {
        !self.calls.is_empty()
    }

    /// The id of the next form.
    pub(super) fn next_elicitation(&mut self) -> String {
        let id = format!("{}:elicitation:{}", self.native_id, self.elicitations);
        self.elicitations += 1;
        id
    }

    /// The user answered, so the agent goes on.
    pub(super) fn resumed(&mut self) {
        self.last_word = Instant::now();
        self.goes_on(false);
        self.steering.resumed();
        self.arm();
    }

    /// The user stops the turn: calls that fail now were stopped.
    pub(super) fn stop(&mut self) {
        self.interrupted = true;
        self.finish_at = None;
    }

    pub(super) fn is_waiting(&self) -> bool {
        !self.pending.is_empty()
    }

    /// Withdraws what waits for the user: the JSON-RPC answers for the agent.
    pub(super) fn withdraw(&mut self, now: DateTimeUtc) -> Vec<(Value, Value)> {
        std::mem::take(&mut self.pending)
            .into_values()
            .map(|pending| {
                let rpc = pending.rpc.clone();
                let (answer, updates) = pending.withdraw(&self.records, now);
                self.out.extend(updates);
                (rpc, answer)
            })
            .collect()
    }

    /// Marks whether the turn waits for background commands. True when there are any.
    pub(super) fn await_background(&mut self, awaited: bool) -> bool {
        let mut matched = false;
        for call in self.calls.values_mut().filter(|call| call.wakes_agent()) {
            matched |= awaited || call.waits == Waits::Turn;
            call.waits = if awaited { Waits::Turn } else { Waits::Nobody };
        }
        self.arm();
        matched
    }

    // The end

    /// Everything before the turn's own last records.
    pub(super) fn wind_up(&mut self, end: &End, around: &mut Around<'_>) {
        let now = around.now;
        let completed = end.status == TerminalStatus::Completed;
        match end.status {
            TerminalStatus::Completed => self.end_calls(Status::Completed, false, around),
            TerminalStatus::Interrupted | TerminalStatus::Cancelled => {
                self.end_calls(Status::Interrupted, false, around);
            }
            TerminalStatus::Failed => {}
        }
        // A timeout or a lost transport is not evidence that a worker finished.
        self.end_children(
            if end.status == TerminalStatus::Failed {
                Status::Failed
            } else {
                Status::Interrupted
            },
            now,
        );
        self.settle_steers(end.status);
        self.texts.close(&mut ink!(self, now), &mut self.out);
        if completed {
            self.texts.mark_answers(ink!(self, now), &mut self.out);
        }
        let message = &self.input.message;
        if completed && is_compaction(&message.text, &message.attachments) {
            self.compacted = true;
            if !self.calls.keys().any(|id| id.starts_with(COMPACTION)) {
                self.show_compaction(now);
            }
        }
    }

    /// The commands that run on after the turn completed.
    pub(super) fn detach(&mut self, now: DateTimeUtc) -> Vec<(String, Detached)> {
        let mut detached = Vec::new();
        for (id, call) in std::mem::take(&mut self.calls) {
            if call.is_open() {
                let native_id = format!("{}:tool:{id}", self.session_id);
                let command = Detached {
                    awaited: (call.waits == Waits::Thread).then(Instant::now),
                    records: self.records.clone(),
                    position: self.positions.get(&native_id, now),
                    native_id,
                    call,
                };
                detached.push((id, command));
            }
        }
        detached
    }

    /// The prompts the agent may still answer.
    pub(super) fn take_prompts(&mut self) -> HashMap<i64, Sent> {
        std::mem::take(&mut self.prompts)
    }

    /// The row of a `/compact` whose compaction the agent did not report.
    fn show_compaction(&mut self, now: DateTimeUtc) {
        let native_id = format!("{}:compaction", self.native_id);
        let driver = self.records.scope.driver.clone();
        let mut base = self.own_item(&native_id, self.started_at, now);
        // Without the instance, as this row always was.
        base.id = ids::turn_item_from_provider_item(&driver, &native_id);
        base.title = Some("Context compacted".into());
        let item = turn_item!(base, Compaction(OrchestrationV2TurnItemCompaction) {
            driver: Some(driver.clone()),
            summary: None,
            before_token_count: None,
            after_token_count: None,
        });
        self.out.push(item_update(&driver, item));
    }

    pub(super) fn terminal(&mut self, end: End, now: DateTimeUtc) -> TurnTerminal {
        let failed = end.status == TerminalStatus::Failed;
        let failure = end.failure.or_else(|| {
            failed.then(|| {
                provider_failure(&Failure {
                    class: Some(OrchestrationV2ProviderFailureClass::ProviderError),
                    ..Failure::default()
                })
            })
        });
        let scope = &self.records.scope;
        let mut terminal = terminal(scope, self.input.run_ordinal, end.status, failure);
        if end.aftermath == Aftermath::Broken {
            terminal.thread_disposition = ThreadDisposition::Broken;
        }
        if failed {
            let key = format!("terminal-failure:{}", scope.provider_turn_id.as_str());
            terminal.failure_item_ordinal = Some(self.positions.get(&key, now).ordinal);
        }
        terminal
    }

    /// Whether the turn still counted on the agent after its prompt was answered.
    pub(super) fn needs_agent(&self) -> bool {
        match self.settled {
            Some(TerminalStatus::Completed) => self.is_held() || self.reply_open,
            _ => true,
        }
    }

    /// Whether the prompt was answered and the turn stays open for other work.
    pub(super) fn is_settled(&self) -> bool {
        self.settled.is_some()
    }
}

/// Why a turn's deadline passed.
pub(super) enum Expired {
    Settled(TerminalStatus),
    /// The agent said nothing for [`INACTIVITY`].
    Silent,
}

/// Why a turn is not complete although the agent answered.
fn unfinished(stop_reason: &str) -> Option<&'static str> {
    Some(match stop_reason {
        "max_tokens" => "The agent stopped because its reply reached the output token limit.",
        "max_turn_requests" => {
            "The agent stopped because it reached its request limit for this turn."
        }
        _ => return None,
    })
}
