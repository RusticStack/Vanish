//! Codex's notifications of one thread, and what the process does by itself.

use std::sync::{Arc, LazyLock};

use regex::Regex;
use serde_json::{Value, json};
use tokio::time::Instant;
use vanish_contracts::{
    DateTimeUtc, OrchestrationV2ProviderTurnStatus as TurnStatus, OrchestrationV2TurnItem,
    OrchestrationV2TurnItemStatus as Status,
};

use super::SampleUsage;
use super::config::{VANISH_DIRECT_SERVER, VANISH_SERVER};
use super::items::str_of;
use super::state::{Job, State};
use super::turns::{Finish, Phase};
use super::usage::{ThreadTokenUsage, context_usage};
use crate::model::{SteerStatus, TurnInput, TurnMessage, Update};
use crate::sessions::mcp::McpStartupFailure;

/// Codex keeps the client's extra context across a compaction from this version on.
const CONTEXT_SURVIVES_COMPACTION: [u64; 3] = [0, 171, 0];

const SUGGESTION_PROMPT: &str = "Predict the human user's next message in their own words, under \
    20 words. Never mimic automatic notifications. If there's no clear follow-up, reply with \
    nothing. Output only the message. Do not use tools.";

#[allow(clippy::expect_used, reason = "constant patterns")]
static PULL_REQUEST_UPDATE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^Update on pull request #\d+(?: \(|[,:])").expect("constant pattern")
});
#[allow(clippy::expect_used, reason = "constant patterns")]
static ULTRATHINK: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^Ultrathink:\s*").expect("constant pattern"));

/// Whether `version` is older than `wanted`; an unknown version is not.
fn older(version: Option<&str>, wanted: [u64; 3]) -> bool {
    let Some(version) = version else {
        return false;
    };
    let mut parts = version
        .split(|c: char| !c.is_ascii_digit())
        .map(|part| part.parse().unwrap_or(0));
    let found: [u64; 3] = std::array::from_fn(|_| parts.next().unwrap_or(0));
    found < wanted
}

/// Codex's timestamps of a turn are in seconds.
fn seconds(value: &Value) -> Option<DateTimeUtc> {
    value
        .as_i64()
        .and_then(|seconds| DateTimeUtc::from_epoch_millis(seconds.saturating_mul(1000)).ok())
}

/// A message `Message` of the items that restore extra context after a compaction.
fn context_message(key: &str, entry: &Value) -> Value {
    let value = entry["value"].as_str().unwrap_or_default();
    let (role, tag) = if entry["kind"] == "untrusted" {
        ("user", format!("external_{key}"))
    } else {
        ("developer", key.to_owned())
    };
    json!({
        "type": "message",
        "role": role,
        "content": [{ "type": "input_text", "text": format!("<{tag}>{value}</{tag}>") }],
    })
}

impl State {
    pub(super) fn thread_notification(&mut self, thread_id: &str, method: &str, params: &Value) {
        match method {
            "turn/started" => self.turn_started(thread_id, params),
            "turn/completed" => self.turn_completed(thread_id, params),
            "item/started" => self.item_started(params),
            "item/completed" => self.item_completed(params),
            "item/agentMessage/delta" => self.agent_delta(params),
            "item/commandExecution/outputDelta" => self.output_delta(params),
            "item/reasoning/summaryTextDelta" => self.reasoning_delta(params, true),
            "item/reasoning/textDelta" => self.reasoning_delta(params, false),
            "item/plan/delta" => self.plan_delta(params),
            "turn/plan/updated" => self.plan_updated(params),
            "item/autoApprovalReview/completed" => self.review_completed(params),
            "hook/completed" => self.hook_completed(params),
            "error" => self.error_notification(params),
            "thread/tokenUsage/updated" => self.token_usage(thread_id, params),
            "thread/closed" => self.thread_closed(thread_id),
            "thread/settings/updated" => {
                self.subagents.rerouted.remove(thread_id);
                let settings = &params["threadSettings"];
                self.update_subagent_selection(
                    thread_id,
                    settings["model"].as_str(),
                    settings.get("effort").map(Value::as_str),
                    settings.get("serviceTier").map(Value::as_str),
                );
            }
            "model/rerouted" => {
                let model = params["toModel"].as_str();
                if let Some(turn) = str_of(params, "turnId").and_then(|id| self.turns.get_mut(id)) {
                    turn.rerouted_model = model.map(str::to_owned);
                }
                self.subagents.rerouted.insert(thread_id.to_owned());
                self.update_subagent_selection(thread_id, model, None, None);
            }
            "mcpServer/startupStatus/updated" => self.mcp_startup(thread_id, params),
            "thread/goal/updated" | "thread/goal/cleared" => {
                if let Some(token) = self.root_session(thread_id) {
                    self.goal_notification(token, params.get("goal"));
                }
            }
            _ => {}
        }
    }

    /// The session whose own thread this is, not one of a subagent.
    pub(super) fn root_session(&self, thread_id: &str) -> Option<u64> {
        self.threads.get(thread_id).copied().filter(|token| {
            self.sessions
                .get(token)
                .is_some_and(|session| session.native_id == thread_id)
        })
    }

    fn turn_started(&mut self, thread_id: &str, params: &Value) {
        let Some(turn_id) = str_of(&params["turn"], "id") else {
            return;
        };
        if let Some(turn) = self.turns.get_mut(turn_id) {
            turn.started = true;
            for waiter in turn.start_waiters.drain(..) {
                let _ = waiter.send(());
            }
            return;
        }
        let started_at = seconds(&params["turn"]["startedAt"]).unwrap_or_else(|| self.now());
        if let Some(token) = self.root_session(thread_id)
            && let Some(session) = self.sessions.get_mut(&token)
        {
            if let Some(orphan) = &mut session.turns.orphan
                && orphan.turn_id == turn_id
                && orphan.interrupt_on_start
            {
                orphan.interrupt_on_start = false;
                self.interrupt_native(thread_id, turn_id);
                return;
            }
            if session.turns.pending.as_ref().is_some_and(|p| p.start_sent) {
                self.register_root_turn(token, turn_id, started_at, true);
                return;
            }
            if session.turns.goals.hold.is_some()
                && self.adopt_goal_turn(token, turn_id, started_at)
            {
                return;
            }
            if self.stop_orphan_goal_turn(token, turn_id) {
                return;
            }
        }
        self.subagent_turn_started(thread_id, turn_id, started_at);
    }

    /// Interrupts a native turn without waiting for it.
    fn interrupt_native(&mut self, thread_id: &str, turn_id: &str) {
        let codex = self.codex.clone();
        let (thread_id, turn_id) = (thread_id.to_owned(), turn_id.to_owned());
        self.spawn(async move {
            if let Err(error) = codex.request_interrupt(&thread_id, &turn_id).await {
                tracing::warn!(%error, "could not interrupt a Codex turn");
            }
            Box::new(|_: &mut State| {}) as Job
        });
    }

    fn turn_completed(&mut self, thread_id: &str, params: &Value) {
        if self.compacted.remove(thread_id)
            && older(self.codex.version(), CONTEXT_SURVIVES_COMPACTION)
        {
            self.restore_context(thread_id);
        }
        let native = &params["turn"];
        let Some(turn_id) = str_of(native, "id").map(str::to_owned) else {
            return;
        };
        if let Some(turn) = self.turns.get(&turn_id).filter(|turn| turn.is_active()) {
            let reported_status = match str_of(native, "status") {
                Some("interrupted") => TurnStatus::Interrupted,
                Some("failed") => TurnStatus::Failed,
                _ => TurnStatus::Completed,
            };
            let status = if reported_status == TurnStatus::Completed && turn.interrupting {
                TurnStatus::Interrupted
            } else {
                reported_status
            };
            let completed_at = seconds(&native["completedAt"]).unwrap_or_else(|| self.now());
            let items = native["items"]
                .as_array()
                .map(Vec::as_slice)
                .unwrap_or_default();
            let mut finish = Finish::new(status, completed_at);
            // Codex can acknowledge turn/start before it records the user message.
            finish.prompt_dropped = reported_status == TurnStatus::Interrupted
                && turn.prompt_pending
                && !items.iter().any(|item| item["type"] == "userMessage");
            finish.reported = items
                .iter()
                .filter(|item| item["type"] == "agentMessage")
                .filter_map(|item| str_of(item, "id").map(str::to_owned))
                .collect();
            let error = &native["error"];
            if let Some(message) = str_of(error, "message") {
                finish.failure_message = Some(message.to_owned());
                finish.failure_info =
                    Some(error["codexErrorInfo"].clone()).filter(|info| !info.is_null());
            }
            if !self.retry_failed_turn(&turn_id, &finish) {
                self.finalize_turn(&turn_id, finish);
            }
        }
        self.end_orphan(thread_id, Some(&turn_id));
    }

    /// Codex reported the end of the turn no run owned, or its thread closed.
    pub(super) fn end_orphan(&mut self, thread_id: &str, turn_id: Option<&str>) {
        let Some(token) = self.root_session(thread_id) else {
            return;
        };
        let Some(session) = self.sessions.get_mut(&token) else {
            return;
        };
        if let Some(orphan) = &session.turns.orphan
            && turn_id.is_none_or(|id| id == orphan.turn_id)
        {
            for waiter in session
                .turns
                .orphan
                .take()
                .into_iter()
                .flat_map(|o| o.waiters)
            {
                let _ = waiter.send(());
            }
        }
    }

    /// Puts the extra context back that an older Codex loses in a compaction.
    fn restore_context(&mut self, thread_id: &str) {
        let context = self
            .root_session(thread_id)
            .and_then(|token| self.sessions.get(&token))
            .and_then(|session| session.context.as_ref());
        let Some(context) = context.filter(|context| !context.is_empty()) else {
            return;
        };
        let items: Vec<Value> = context
            .iter()
            .map(|(key, entry)| context_message(key, entry))
            .collect();
        let codex = self.codex.clone();
        let params = json!({ "threadId": thread_id, "items": items });
        self.spawn(async move {
            if let Err(error) = codex.request("thread/inject_items", params).await {
                tracing::warn!(%error, "could not restore context after a compaction");
            }
            Box::new(|_: &mut State| {}) as Job
        });
    }

    fn token_usage(&mut self, thread_id: &str, params: &Value) {
        let Some(turn_id) = str_of(params, "turnId") else {
            return;
        };
        let usage: ThreadTokenUsage = match serde_json::from_value(params["tokenUsage"].clone()) {
            Ok(usage) => usage,
            Err(error) => {
                tracing::warn!(%error, "unreadable Codex token usage");
                return;
            }
        };
        self.usage
            .entry(thread_id.to_owned())
            .or_default()
            .add(turn_id, &usage);
        let now = self.now();
        self.on_turn(turn_id, |turn| {
            if !turn.is_active() {
                return Vec::new();
            }
            turn.context_usage = context_usage(&usage, now);
            turn.usage_updates += 1;
            vec![turn.record_update(turn.record(TurnStatus::Running))]
        });
    }

    fn thread_closed(&mut self, thread_id: &str) {
        self.end_orphan(thread_id, None);
        let now = self.now();
        let settled: Vec<String> = self
            .turns
            .iter()
            .filter(|(_, turn)| turn.phase == Phase::Settled && turn.native_thread_id == thread_id)
            .map(|(id, _)| id.clone())
            .collect();
        for turn_id in settled {
            self.on_turn(&turn_id, |turn| {
                // Other work can keep the turn; a late result of these is dropped.
                turn.work.closed_commands = turn.work.commands.keys().cloned().collect();
                let updates = turn.end_commands(Status::Interrupted, now, None);
                turn.work.commands.clear();
                updates
            });
            self.release_if_idle(&turn_id);
        }
    }

    /// Drops a settled turn once nothing of it can report anymore.
    pub(super) fn release_if_idle(&mut self, turn_id: &str) {
        let Some(turn) = self.turns.get_mut(turn_id) else {
            return;
        };
        if turn.phase != Phase::Settled
            || turn.has_background_work()
            || !turn.work.unknown_commands.is_empty()
        {
            return;
        }
        turn.phase = Phase::Released;
        let token = turn.session;
        self.drop_released(token);
    }

    /// Codex can end a turn without the completion of a command whose shell already exited
    /// (openai/codex#53488). Only a live background terminal keeps a command running.
    pub(super) fn settle_exited_commands(&mut self, thread_id: &str, turn_id: &str) {
        let codex = self.codex.clone();
        let (thread_id, turn_id) = (thread_id.to_owned(), turn_id.to_owned());
        self.spawn(async move {
            let live = codex.live_terminals(&thread_id).await;
            Box::new(move |state: &mut State| match live {
                Ok(live) => state.settle_commands(&turn_id, &live),
                Err(error) => tracing::warn!(%error, "could not list Codex terminals"),
            }) as Job
        });
    }

    fn settle_commands(&mut self, turn_id: &str, live: &std::collections::HashSet<String>) {
        // A command whose process id Codex never sent may own any unclaimed terminal.
        let claimed: std::collections::HashSet<&String> = self
            .turns
            .values()
            .flat_map(|turn| turn.work.commands.values())
            .filter_map(|command| command.process_id.as_ref())
            .collect();
        let unclaimed_live = live.iter().any(|id| !claimed.contains(id));
        let Some(turn) = self.turns.get(turn_id) else {
            return;
        };
        if turn.phase != Phase::Settled || turn.interrupting {
            return;
        }
        let exited: std::collections::HashSet<String> = turn
            .work
            .commands
            .iter()
            .filter(|(_, command)| match &command.process_id {
                Some(process) => !live.contains(process),
                None => !unclaimed_live,
            })
            .map(|(id, _)| id.clone())
            .collect();
        if exited.is_empty() {
            return;
        }
        let now = self.now();
        self.on_turn(turn_id, |turn| {
            let updates = turn.end_commands(Status::Cancelled, now, Some(&exited));
            turn.work.commands.retain(|id, _| !exited.contains(id));
            // Keeps the turn: a late completion still delivers its result.
            turn.work.unknown_commands.extend(exited.iter().cloned());
            updates
        });
    }

    fn mcp_startup(&mut self, thread_id: &str, params: &Value) {
        let Some(token) = self.root_session(thread_id) else {
            return;
        };
        let Some(name) = str_of(params, "name") else {
            return;
        };
        let status = str_of(params, "status");
        let in_turn = self
            .turns
            .values()
            .any(|turn| turn.is_active() && turn.native_thread_id == thread_id);
        let Some(session) = self.sessions.get_mut(&token) else {
            return;
        };
        if status == Some("starting") {
            session.starting_servers.insert(name.to_owned());
        } else {
            session.starting_servers.remove(name);
        }
        // Once a turn runs Codex may answer without its servers: only a thread still starting
        // counts them.
        if in_turn {
            session.starting_servers.clear();
        }
        let thread = session.thread_id.clone();
        self.report_startup_phase(token);
        if name == VANISH_SERVER || name == VANISH_DIRECT_SERVER {
            return;
        }
        let failure = match status {
            Some("ready") => None,
            Some("failed") => {
                // A missing sign-in is only named in the text.
                let needs_sign_in = str_of(params, "failureReason")
                    == Some("reauthenticationRequired")
                    || str_of(params, "error").is_some_and(|e| e.contains("mcp login"));
                Some(McpStartupFailure {
                    // Codex splits config override keys on every dot.
                    can_disable: !name.contains('.'),
                    sign_in: self
                        .sessions
                        .get(&token)
                        .filter(|_| needs_sign_in)
                        .map(|session| session.provider_thread.id.clone()),
                })
            }
            _ => return,
        };
        self.shared.host.report_mcp_startup(
            &thread,
            &self.shared.config.instance_id,
            name,
            failure,
        );
    }

    /// Shows on the session that a thread's MCP servers are still starting.
    pub(super) fn report_startup_phase(&mut self, token: u64) {
        let now = self.now();
        let Some(session) = self.sessions.get_mut(&token) else {
            return;
        };
        let phase = (!session.starting_servers.is_empty()).then(|| "mcp".to_owned());
        if session.provider_session.startup_phase == phase {
            return;
        }
        session.provider_session.startup_phase_thread_id =
            phase.is_some().then(|| session.thread_id.clone());
        session.provider_session.startup_phase = phase;
        session.provider_session.updated_at = now;
        let update = Update::ProviderSessionUpdated {
            driver: self.shared.driver.clone(),
            provider_session: Box::new(session.provider_session.clone()),
        };
        self.emit(token, update);
    }

    /// Codex recorded a user message: the steer it carries was read.
    pub(super) fn message_recorded(&mut self, turn_id: &str, client_id: Option<&str>) {
        if let Some(turn) = self.turns.get_mut(turn_id) {
            turn.prompt_pending = false;
        }
        let Some(client_id) = client_id else {
            return;
        };
        let Some(turn) = self.turns.get_mut(turn_id) else {
            return;
        };
        let token = turn.session;
        let driver = turn.scope.driver.clone();
        let thread_id = turn.scope.thread_id.clone();
        let run_id = turn.input.run_id.clone();
        let steered = |message_id, at_prompt_start: bool| Update::SteerUpdated {
            driver: driver.clone(),
            thread_id: thread_id.clone(),
            run_id: run_id.clone(),
            message_id,
            status: SteerStatus::Completed,
            at_prompt_start: at_prompt_start.then_some(true),
        };
        if let Some(message) = turn.steers.shift_remove(client_id) {
            let update = steered(message.message_id.clone(), true);
            if let Some(session) = self.sessions.get_mut(&token) {
                session.turns.recorded_steer = Some(message);
            }
            self.emit(token, update);
            return;
        }
        // Both events of an item can report the prompt. A subagent shares its parent's input.
        let message = &turn.input.message;
        if turn.subagent.is_some()
            || turn.carried_steers_recorded
            || client_id != message.message_id.as_str()
            || message.carried_steer_message_ids.is_empty()
        {
            return;
        }
        turn.carried_steers_recorded = true;
        let updates: Vec<Update> = message
            .carried_steer_message_ids
            .iter()
            .map(|id| steered(id.clone(), false))
            .collect();
        self.emit_all(token, updates);
    }

    /// The host saw the user stop this command: its end asks for no new turn.
    pub(super) fn command_stopped(&mut self, item_id: &str) {
        let running = self
            .turns
            .values()
            .any(|turn| turn.work.commands.contains_key(item_id));
        if running {
            self.user_stopped.insert(item_id.to_owned());
        }
    }

    /// Offers what the user might say next. Best effort: older Codex has no `thread/sample`, and a
    /// sample fails once the user sends again.
    pub(super) fn sample_suggestion(
        &mut self,
        token: u64,
        native_thread_id: &str,
        turn_id: &str,
        input: Arc<TurnInput>,
        service_tier: Option<String>,
    ) {
        if !self
            .shared
            .env
            .settings
            .settings()
            .prompt_suggestions_enabled
        {
            return;
        }
        let steer = self
            .sessions
            .get(&token)
            .and_then(|session| session.turns.recorded_steer.clone());
        if !can_suggest(&input, steer.as_deref()) {
            return;
        }
        let codex = self.codex.clone();
        let (thread, turn) = (native_thread_id.to_owned(), turn_id.to_owned());
        let params = json!({
            "threadId": native_thread_id,
            "expectedTurnId": turn_id,
            "turnTrigger": "automation",
            "prompt": SUGGESTION_PROMPT,
            "effort": "low",
        });
        self.spawn(async move {
            let answer = codex.request("thread/sample", params).await;
            Box::new(move |state: &mut State| {
                let answer = match answer {
                    Ok(answer) => answer,
                    Err(error) => {
                        tracing::debug!(%error, "no prompt suggestion");
                        return;
                    }
                };
                state.shared.host.sample_usage(SampleUsage {
                    native_thread_id: &thread,
                    native_turn_id: &turn,
                    model: &input.model_selection.model,
                    service_tier: service_tier.as_deref(),
                    response: &answer,
                });
                let suggested = answer["text"].as_str().unwrap_or_default();
                let message = steer.as_deref().unwrap_or(&input.message);
                let inline = if steer.is_some() {
                    0
                } else {
                    input.inline_context_length
                };
                if let Some(text) = offerable(&input, message, inline, suggested) {
                    let update = Update::PromptSuggestionUpdated {
                        driver: state.shared.driver.clone(),
                        thread_id: input.app_thread.id.clone(),
                        run_id: input.run_id.clone(),
                        text,
                    };
                    state.emit(token, update);
                }
            }) as Job
        });
    }

    /// `account/*`: the allowance Codex pushes.
    pub(super) fn account_notification(&mut self, method: &str, params: &Value) {
        if method == "mcpServer/oauthLogin/completed" {
            let sign_in = str_of(params, "name").and_then(|name| self.mcp_sign_ins.get(name));
            if let Some(sign_in) = sign_in {
                sign_in.end.send_replace(Some(params["success"] == true));
            }
            return;
        }
        if method != "account/rateLimits/updated" {
            return;
        }
        let update = &params["rateLimits"];
        let previous = self.rate_limits.clone();
        vanish_codex::merge_rate_limits(&mut self.rate_limits, update);
        let now = self.now();
        let driver = self.shared.driver.clone();
        let mut updates = Vec::new();
        for (token, session) in &mut self.sessions {
            if let Some(OrchestrationV2TurnItem::Error(item)) = &mut session.turns.limited
                && item.failure.reset_at.as_ref().is_none_or(Option::is_none)
                && let Some(reset_at) =
                    super::errors::reset_at(&item.failure, &self.rate_limits, None, None)
            {
                item.failure.reset_at = Some(Some(reset_at));
                item.updated_at = now;
                updates.push((
                    *token,
                    crate::sessions::bridge::item_update(
                        &driver,
                        OrchestrationV2TurnItem::Error(item.clone()),
                    ),
                ));
            }
        }
        for (token, update) in updates {
            self.emit(token, update);
        }
        let windows = vanish_codex::changed_windows(update, &previous);
        if !windows.is_empty() {
            self.shared.host.usage_limits(&windows);
        }
    }
}

/// Whether a person sent this and might send more. Tasks inherit their author's identity.
fn can_suggest(input: &TurnInput, steer: Option<&TurnMessage>) -> bool {
    let message = steer.unwrap_or(&input.message);
    let origin = serde_json::to_value(&message.origin).unwrap_or_default();
    let sent_fresh =
        steer.is_some() || (!input.resume && input.restart_continuation_of_run_id.is_none());
    sent_fresh
        && origin["createdBy"] == "user"
        && matches!(origin["creationSource"].as_str(), Some("web" | "mobile"))
        && origin.get("scheduledTaskId").is_none_or(Value::is_null)
        && !super::records::is_delegated(&input.app_thread)
        && !(message.attachments.is_empty() && message.text.trim().eq_ignore_ascii_case("/compact"))
}

/// The suggestion to offer, or `None` when it is not worth offering.
fn offerable(
    input: &TurnInput,
    message: &TurnMessage,
    inline_context_length: usize,
    suggestion: &str,
) -> Option<String> {
    let text = suggestion.trim();
    // Delegated threads have no one typing, and a model asked to say nothing may send a dash.
    if !text.chars().any(char::is_alphanumeric)
        || super::records::is_delegated(&input.app_thread)
        || text.starts_with("Delegated task")
        || PULL_REQUEST_UPDATE.is_match(text)
    {
        return None;
    }
    // A model can echo the placeholder of an attachment-only prompt.
    let unprefixed = ULTRATHINK.replace(text, "").to_lowercase();
    if unprefixed.starts_with("[user attached one or more files without additional text") {
        return None;
    }
    let typed = message
        .text
        .get(inline_context_length..)
        .unwrap_or_default();
    if !message.attachments.is_empty() && typed.trim().to_lowercase() == text.to_lowercase() {
        return None;
    }
    Some(text.to_owned())
}

/// Items that stream are written on a timer; so are retries that wait.
impl State {
    pub(super) fn turn_timer(&mut self, turn_id: &str, now: Instant) {
        let wall = self.now();
        let ids_source = self.shared.env.ids.clone();
        let Some(turn) = self.turns.get(turn_id) else {
            return;
        };
        if turn.text_deadline().is_some_and(|at| at <= now) {
            self.on_turn(turn_id, |turn| {
                turn.write_due_text(now, ids_source.as_ref(), wall)
            });
        }
        let Some(turn) = self.turns.get_mut(turn_id) else {
            return;
        };
        if turn.backoff.is_some_and(|at| at <= now) {
            turn.backoff = None;
            self.continue_run(turn_id);
            return;
        }
        if turn.watchdog.is_some_and(|at| at <= now) {
            turn.watchdog = None;
            self.stalled_retry(turn_id);
        }
    }
}
