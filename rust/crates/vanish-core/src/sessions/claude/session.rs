//! One open native thread: a task that owns the program's process, takes the core's calls and
//! turns what the program says into records. It waits on its calls, the program and the next
//! text flush; an idle session does nothing.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use indexmap::IndexMap;
use serde_json::{Value, json};
use tokio::sync::{mpsc, oneshot};
use tokio::time::Instant;
use vanish_claude::event::{
    AskKind, Channel, Event, Failure, FailureClass, PEER_HOLD, PermissionRequest, RateLimit,
    Status, Subagent, TodoStatus, ToolCall,
};
use vanish_claude::message::AttachmentBudget;
use vanish_claude::{ContextUsage, Control, PermissionMode, RESUME_PROMPT, SessionStart};
use vanish_contracts::{
    DateTimeUtc, ModelSelection, OrchestrationV2Actor, OrchestrationV2AppThread,
    OrchestrationV2ContextPart, OrchestrationV2ContextPartItem, OrchestrationV2CreationSource,
    OrchestrationV2PlanStep, OrchestrationV2PlanStepStatus, OrchestrationV2ProviderThread,
    OrchestrationV2ProviderThreadForkedFrom, OrchestrationV2ProviderThreadNativeMetadata,
    OrchestrationV2ProviderThreadNativeMetadataClaudeAttachmentBudget,
    OrchestrationV2ProviderThreadNativeMetadataClaudeContextWindow as ClaudeContextWindow,
    OrchestrationV2ProviderThreadStatus, OrchestrationV2ProviderTurn, ProviderDriverKind,
    ProviderSessionId, ProviderTurnId, ThreadId,
};

use super::background::Background;
use super::goal::Goal;
use super::launch::{Launch, launch, query_policy, requested_mode, session_options};
use super::message::{self, Prompt};
use super::model::CompiledModel;
use super::requests::{Asking, Reply as ProgramReply, Requests};
use super::subagents::{Parent, Subagents};
use super::turn::{
    Ending, PlanBody, Plans, Refit, Steer, Turn, TurnStart, program_failure, rfc3339,
};
use super::usage::{self, Ledger};
use super::{Shared, protocol, uuid_v4};
use crate::ids;
use crate::model::{
    ForkInput, ModelChange, ProviderError, ProviderErrorKind, ProviderResult, RequestAnswer,
    RollbackTarget, SteerInput, StoppedOutcome, TurnInput, TurnMessage, Update,
};
use crate::sessions::bridge::{strong_ref, weak_ref};
use crate::sessions::instructions::primary_instructions;
use crate::sessions::mcp::McpStartupFailure;
use crate::sessions::sign_in::{self, not_reconnected};
use crate::sessions::suggestion::{can_suggest, offerable};

/// How long a stop or an interrupt may take to be confirmed.
const STOP_CONFIRM: Duration = Duration::from_secs(10);
/// How long a stopped subagent may take to report it.
const STOP_SUBAGENT: Duration = Duration::from_secs(2);
/// How long the program may take to say whether it moved a command.
const MOVE_ANSWER: Duration = Duration::from_secs(2);
/// What Claude Code writes in place of an answer when the conversation fills the context.
const PROMPT_TOO_LONG: &str = "Prompt is too long";
const WORK_WOULD_END: &str = "Claude has background or scheduled work that this model or setting change would cancel. Wait for it to finish, or press Stop, then send the message again.";
/// Records waiting for the reader before the program is read no further.
const OUTBOX: usize = 256;

type Answer<T> = oneshot::Sender<ProviderResult<T>>;

pub(super) enum Command {
    StartTurn(Box<TurnInput>, Answer<()>),
    Steer(Box<SteerInput>, Answer<()>),
    Interrupt(ProviderTurnId, Answer<()>),
    Respond(Box<RequestAnswer>, Answer<()>),
    Fork(Box<ForkInput>, Answer<Box<OrchestrationV2ProviderThread>>),
    Rollback(
        Box<RollbackTarget>,
        Answer<Box<OrchestrationV2ProviderThread>>,
    ),
    Close(Answer<()>),
    Processes(Answer<Option<Vec<u32>>>),
    ReleaseContinuation(Answer<()>),
    StopTask(String, Answer<()>),
    StopSubagent(String, Option<DateTimeUtc>, Answer<Option<StoppedOutcome>>),
    ApplySelection(Box<ModelSelection>, Answer<()>),
    ApplyTitle(String, Answer<()>),
    StartMcpSignIn(String, Answer<Option<String>>),
    CompleteMcpSignIn(String, String, Answer<()>),
    ReconnectMcpServer(String, Answer<()>),
    AwaitTasks(Vec<String>, bool, bool, Answer<Vec<String>>),
    NeedsOwnTurn(String, Answer<bool>),
    ContextParts(Answer<Option<Vec<OrchestrationV2ContextPart>>>),
}

/// The running `claude` process.
struct Query {
    session: vanish_claude::Session,
    launch: Launch,
    model: CompiledModel,
    /// An MCP server may still be starting.
    check_mcp: bool,
    /// Predicts the next message; fixed when the process starts.
    suggestions: bool,
}

/// The subscription windows that refuse requests, with when they reset.
#[derive(Default)]
struct Limits(IndexMap<String, Option<i64>>);

impl Limits {
    fn observe(&mut self, limit: &RateLimit) {
        let window = limit.window.clone().unwrap_or_default();
        if limit.blocked {
            self.0.insert(window, limit.resets_at);
        } else {
            self.0.shift_remove(&window);
        }
    }

    /// When a usage limit lifts, and what to cool down: `{resetAt, windowId?, accountResetAt}`.
    fn cooldown(&self, fallback: Option<i64>) -> (Option<String>, Option<Value>) {
        let mut model: Option<i64> = None;
        let mut account: Option<i64> = None;
        let mut window = None;
        let mut unknown = self.0.is_empty() && fallback.is_none();
        for (name, at) in &self.0 {
            let Some(at) = *at else {
                unknown = true;
                continue;
            };
            if name.starts_with("seven_day_") || name == "model" {
                if model.is_none_or(|m| at >= m) {
                    model = Some(at);
                    window = matches!(name.as_str(), "seven_day_opus" | "seven_day_sonnet")
                        .then(|| name.clone());
                }
            } else {
                account = account.max(Some(at));
            }
        }
        if self.0.is_empty() {
            account = fallback;
        }
        let text = |at: Option<i64>| at.and_then(|s| rfc3339(s.saturating_mul(1000)));
        let reset = if unknown {
            None
        } else {
            text(model.max(account))
        };
        let cooldown = (model.is_some() || (account.is_some() && reset.is_none())).then(|| {
            let mut value = json!({ "resetAt": text(model), "accountResetAt": text(account) });
            if let Some(window) = window {
                value["windowId"] = json!(window);
            }
            value
        });
        (reset, cooldown)
    }
}

struct Gate {
    prompt: String,
    /// Root output that may be another turn's.
    held: Vec<Event>,
}

/// Claude can enter plan mode by itself and stays in it when its exit is refused. Only that is
/// put back: another difference may be a policy's, which forbids the way back.
async fn leave_plan_mode(query: &mut Query, opened: PermissionMode) -> ProviderResult<()> {
    if opened == PermissionMode::Plan || !query.session.planning() {
        return Ok(());
    }
    let mut set = query
        .session
        .control(Control::SetPermissionMode(opened))
        .await;
    if set.is_err() && opened == PermissionMode::BypassPermissions {
        let ask = Control::SetPermissionMode(PermissionMode::Default);
        set = query.session.control(ask).await;
    }
    set.map(drop)
        .map_err(|cause| error(ProviderErrorKind::TurnStart, cause.to_string()))
}

/// Whether an event is the main conversation's output.
fn answers(event: &Event) -> bool {
    matches!(
        event,
        Event::Delta { parent: None, .. }
            | Event::Block { parent: None, .. }
            | Event::AssistantMessage { .. }
            | Event::Usage { .. }
    ) || matches!(event, Event::Tool(call) if call.parent.is_none())
}

pub(super) struct Actor {
    shared: Arc<Shared>,
    driver: ProviderDriverKind,
    thread_id: ThreadId,
    session_id: ProviderSessionId,
    record: OrchestrationV2ProviderThread,
    native_id: String,
    /// The native session exists: the next process resumes it.
    persisted: bool,
    /// The next process starts as a copy of this session.
    fork_from: Option<String>,
    selection: ModelSelection,
    title: Option<String>,
    app_thread: Option<Box<OrchestrationV2AppThread>>,
    updates: mpsc::Sender<ProviderResult<Update>>,
    outbox: VecDeque<Update>,
    pending_work: Arc<AtomicBool>,
    going_on: Arc<AtomicBool>,
    query: Option<Query>,
    turn: Option<Turn>,
    /// The last finished turn: what a late report or a background subagent's request hangs on.
    last: Option<Turn>,
    /// What the last turn was asked, where a guess at the next message may follow it.
    offer: Option<Box<TurnInput>>,
    /// What the running turn was asked.
    input: Option<Box<TurnInput>>,
    requests: Requests,
    subagents: Subagents,
    background: Background,
    plans: Plans,
    /// The tasks of `TaskCreate` and `TaskUpdate`: id, subject and status.
    tasks: IndexMap<String, (String, OrchestrationV2PlanStepStatus)>,
    goal: Goal,
    limits: Limits,
    ledger: Option<Ledger>,
    /// The budget of attachments, between processes.
    budget: AttachmentBudget,
    /// What the program said after a turn without being asked: the continuation's output.
    wake: Vec<Event>,
    wake_requested: bool,
    /// The turn the program began may be its wakeup, fired early.
    early_wake: bool,
    /// The message the program writes now is one it made up itself.
    synthetic: bool,
    /// Set while the process is being stopped, with who waits for it.
    stopping: Option<(Vec<Answer<()>>, Instant)>,
    subagent_stops: Vec<(String, Answer<Option<StoppedOutcome>>, Instant)>,
    bypass_noticed: bool,
    /// The running turn is one the program began itself.
    continuing: bool,
    /// The running turn's prompt, until the program says it has read it.
    gate: Option<Gate>,
    /// Until the next turn end, what arrives belongs to a turn of the program's own.
    diverting: bool,
    closed: bool,
}

fn error(kind: ProviderErrorKind, message: impl Into<String>) -> ProviderError {
    ProviderError::new(kind, message.into())
}

fn outcome(status: Status) -> &'static str {
    match status {
        Status::Completed => "completed",
        Status::Failed => "failed",
        _ => "cancelled",
    }
}

fn text_message(text: &str, uuid: &str) -> Value {
    json!({
        "type": "user",
        "message": { "role": "user", "content": [{ "type": "text", "text": text }] },
        "parent_tool_use_id": null,
        "uuid": uuid,
    })
}

/// Whether the turn ended because the conversation fills the model's context.
fn is_context_full(failure: &Failure) -> bool {
    failure.class == FailureClass::Provider
        && matches!(
            failure.code.as_deref(),
            Some("blocking_limit" | "prompt_too_long")
        )
}

fn is_continuation(turn: &TurnInput) -> bool {
    turn.message.origin.created_by == OrchestrationV2Actor::Agent
        && turn.message.origin.creation_source == OrchestrationV2CreationSource::Provider
}

/// Whether a person wrote the message, now or for a scheduled task: only their words run skills.
fn is_written_by_user(message: &TurnMessage) -> bool {
    message.origin.created_by == OrchestrationV2Actor::User
}

/// Whether a person typed the message just now.
fn is_direct(message: &TurnMessage) -> bool {
    message.origin.scheduled_task_id.is_none()
        && is_written_by_user(message)
        && matches!(
            message.origin.creation_source,
            OrchestrationV2CreationSource::Web | OrchestrationV2CreationSource::Mobile
        )
}

pub(super) struct Opening {
    pub shared: Arc<Shared>,
    pub thread_id: ThreadId,
    pub session_id: ProviderSessionId,
    pub record: OrchestrationV2ProviderThread,
    pub native_id: String,
    pub persisted: bool,
    pub fork_from: Option<String>,
    pub selection: ModelSelection,
    pub title: Option<String>,
    pub updates: mpsc::Sender<ProviderResult<Update>>,
    pub pending_work: Arc<AtomicBool>,
    pub going_on: Arc<AtomicBool>,
}

impl Actor {
    pub(super) fn new(open: Opening) -> Self {
        let metadata = open.record.native_metadata.as_ref();
        let budget = metadata
            .and_then(|m| m.claude_attachment_budget.as_ref())
            .map_or_else(AttachmentBudget::default, |b| {
                AttachmentBudget::new(
                    b.bytes_used,
                    u32::try_from(b.pages_used).unwrap_or(u32::MAX),
                )
            });
        let goal = Goal::restore(open.record.goal.clone());
        Self {
            driver: open.record.driver.clone(),
            shared: open.shared,
            thread_id: open.thread_id,
            session_id: open.session_id,
            record: open.record,
            native_id: open.native_id,
            persisted: open.persisted,
            fork_from: open.fork_from,
            selection: open.selection,
            title: open.title,
            app_thread: None,
            updates: open.updates,
            outbox: VecDeque::new(),
            pending_work: open.pending_work,
            going_on: open.going_on,
            query: None,
            turn: None,
            last: None,
            offer: None,
            input: None,
            requests: Requests::default(),
            subagents: Subagents::default(),
            background: Background::default(),
            plans: Plans::default(),
            tasks: IndexMap::new(),
            goal,
            limits: Limits::default(),
            ledger: None,
            budget,
            wake: Vec::new(),
            wake_requested: false,
            early_wake: false,
            synthetic: false,
            stopping: None,
            subagent_stops: Vec::new(),
            bypass_noticed: false,
            continuing: false,
            gate: None,
            diverting: false,
            closed: false,
        }
    }

    fn now(&self) -> DateTimeUtc {
        self.shared.env.clock.now()
    }

    fn deadline(&self) -> Option<Instant> {
        let flush = self.turn.as_ref().and_then(Turn::due);
        let moves = match &self.stopping {
            Some(_) => None,
            None => self.turn.as_ref().and_then(Turn::move_due),
        };
        let stop = self.stopping.as_ref().map(|(_, at)| *at);
        let subagent = self.subagent_stops.iter().map(|(_, _, at)| *at).min();
        [flush, moves, stop, subagent].into_iter().flatten().min()
    }

    pub(super) async fn run(mut self, mut commands: mpsc::Receiver<Command>) {
        let updates = self.updates.clone();
        while !self.closed {
            let deadline = self.deadline();
            let reading = self.outbox.len() < OUTBOX;
            tokio::select! {
                permit = updates.reserve(), if !self.outbox.is_empty() => {
                    match permit {
                        Ok(permit) => {
                            if let Some(update) = self.outbox.pop_front() {
                                permit.send(Ok(update));
                            }
                        }
                        // Nobody reads any more.
                        Err(_) => break,
                    }
                }
                command = commands.recv() => match command {
                    Some(command) => self.command(command).await,
                    None => break,
                },
                event = next(&mut self.query), if reading => self.event(event).await,
                () = tokio::time::sleep_until(deadline.unwrap_or_else(Instant::now)),
                    if deadline.is_some() => self.expire().await,
            }
            self.pending_work.store(
                !self.background.is_empty()
                    || self.subagents.has_running()
                    || !self.wake.is_empty(),
                Ordering::Relaxed,
            );
            self.going_on.store(
                self.wake_requested || self.background.owes_report(),
                Ordering::Relaxed,
            );
        }
        self.query = None;
        while let Some(update) = self.outbox.pop_front() {
            if self.updates.send(Ok(update)).await.is_err() {
                break;
            }
        }
    }

    async fn expire(&mut self) {
        self.move_commands().await;
        let instant = Instant::now();
        let now = self.now();
        let mut out = Vec::new();
        if let Some(turn) = &mut self.turn {
            turn.flush_due(instant, now, &mut out);
        }
        if self.stopping.as_ref().is_some_and(|(_, at)| *at <= instant)
            && let Some((waiting, _)) = self.stopping.take()
        {
            // The turn stays open: the program may still be working.
            for answer in waiting {
                let _ = answer.send(Err(error(
                    ProviderErrorKind::InterruptTimeout,
                    "Claude did not confirm the stop in time.",
                )));
            }
        }
        let mut late = Vec::new();
        self.subagent_stops.retain_mut(|stop| {
            if stop.2 > instant {
                return true;
            }
            late.push(stop.0.clone());
            true
        });
        for id in late {
            self.subagents.end(&id, Status::Cancelled, now, &mut out);
        }
        self.outbox.extend(out);
        self.settle_stops();
    }

    /// Moves the commands a message waits on to the background, so that Claude reads it.
    async fn move_commands(&mut self) {
        if self.stopping.is_some() {
            return;
        }
        let Some(turn) = &mut self.turn else {
            return;
        };
        for id in turn.moves(Instant::now()) {
            let moved = match &mut self.query {
                Some(query) => {
                    let control = Control::BackgroundTasks(Some(id.clone()));
                    let answer = query.session.control(control);
                    match tokio::time::timeout(MOVE_ANSWER, answer).await {
                        // No: the program may not have registered the command yet.
                        Ok(Ok(value)) => value == true,
                        Ok(Err(cause)) => {
                            tracing::warn!("moving a command to the background: {cause}");
                            false
                        }
                        Err(_) => false,
                    }
                }
                None => false,
            };
            turn.moved(&id, moved, Instant::now());
        }
    }

    fn settle_stops(&mut self) {
        let mut waiting = Vec::new();
        for (id, answer, at) in std::mem::take(&mut self.subagent_stops) {
            match self.subagents.outcome(&id) {
                Some((status, completed_at, result)) if status != Status::Running => {
                    let _ = answer.send(Ok(Some(StoppedOutcome {
                        status: outcome(status).to_owned(),
                        completed_at: completed_at.unwrap_or_else(|| self.now()),
                        result,
                    })));
                }
                _ => waiting.push((id, answer, at)),
            }
        }
        self.subagent_stops = waiting;
    }

    async fn command(&mut self, command: Command) {
        match command {
            Command::StartTurn(turn, answer) => {
                let result = self.start_turn(*turn).await;
                let _ = answer.send(result);
            }
            Command::Steer(input, answer) => {
                let result = self.steer(*input).await;
                let _ = answer.send(result);
            }
            Command::Interrupt(turn, answer) => self.interrupt(&turn, answer).await,
            Command::Respond(input, answer) => {
                let result = self.respond(&input).await;
                let _ = answer.send(result);
            }
            Command::Fork(input, answer) => {
                let result = self.fork(*input).await;
                let _ = answer.send(result.map(Box::new));
            }
            Command::Rollback(target, answer) => {
                let result = self.rollback(*target).await;
                let _ = answer.send(result.map(Box::new));
            }
            Command::Close(answer) => {
                self.close();
                let _ = answer.send(Ok(()));
            }
            Command::ReleaseContinuation(answer) => {
                self.wake.clear();
                self.wake_requested = false;
                let _ = answer.send(Ok(()));
            }
            Command::StopTask(task, answer) => {
                let result = self.stop_task(task).await;
                let _ = answer.send(result);
            }
            Command::StopSubagent(task, requested_at, answer) => {
                self.stop_subagent(task, requested_at, answer).await;
            }
            Command::ApplySelection(selection, answer) => {
                let result = self.apply_selection(*selection).await;
                let _ = answer.send(result);
            }
            Command::ApplyTitle(title, answer) => {
                let result = self.apply_title(title).await;
                let _ = answer.send(result);
            }
            Command::StartMcpSignIn(server, answer) => {
                let result = self.start_mcp_sign_in(server).await;
                let _ = answer.send(result);
            }
            Command::CompleteMcpSignIn(server, callback, answer) => {
                let result = self.complete_mcp_sign_in(server, &callback).await;
                let _ = answer.send(result);
            }
            Command::ReconnectMcpServer(server, answer) => {
                let result = self.reconnect_mcp_server(server).await;
                let _ = answer.send(result);
            }
            Command::Processes(answer) => {
                let query = self.query.as_ref();
                let processes =
                    query.map_or_else(|| Some(Vec::new()), |query| query.session.processes());
                let _ = answer.send(Ok(processes));
            }
            Command::NeedsOwnTurn(text, answer) => {
                let needed = self.turn.is_some() && self.names_skill(&text).await;
                let _ = answer.send(Ok(needed));
            }
            Command::ContextParts(answer) => {
                let result = self.context_parts().await;
                let _ = answer.send(result);
            }
            Command::AwaitTasks(ids, awaited, needs_user_action, answer) => {
                let now = self.now();
                let matched = self
                    .background
                    .mark_awaited(&ids, awaited, needs_user_action, now);
                if !matched.is_empty() {
                    self.thread_update(None);
                }
                let _ = answer.send(Ok(matched));
            }
        }
    }

    // Turns

    async fn start_turn(&mut self, input: TurnInput) -> ProviderResult<()> {
        if let Some(turn) = &self.turn {
            return Err(error(
                ProviderErrorKind::TurnStart,
                format!("Claude provider turn {} is still active.", turn.id()),
            ));
        }
        self.selection = input.model_selection.clone();
        self.app_thread = Some(input.app_thread.clone());
        self.offer = can_suggest(&input, None).then(|| Box::new(input.clone()));
        self.record = (*input.provider_thread).clone();
        self.record.provider_session_id = Some(self.session_id.clone());
        // What the program last named holds over what the core has stored.
        self.record.native_thread_ref = Some(strong_ref(&self.driver, &self.native_id));
        let now = self.now();
        let start = TurnStart {
            driver: &self.driver,
            thread_id: &self.thread_id,
            run_id: &input.run_id,
            run_ordinal: input.run_ordinal,
            attempt_id: &input.attempt_id,
            root_node_id: &input.root_node_id,
            provider_thread: &self.record,
            provider_turn_ordinal: input.provider_turn_ordinal,
        };
        let mut turn = Turn::new(start, now);
        let continuation = is_continuation(&input) && !self.wake.is_empty();
        if !continuation {
            self.persisted |= input.native_thread_has_turns;
            self.open_query(&input)
                .await
                .map_err(|cause| ProviderError {
                    kind: ProviderErrorKind::TurnStart,
                    refused_before_prompt: true,
                    ..cause
                })?;
        }
        if let Some(query) = &self.query {
            turn.max_tokens = query.model.context_window;
        }
        self.goal.turn_started();
        self.continuing = continuation;
        if !continuation {
            if self.background.wakeup_due(now) {
                self.thread_update(None);
            }
            self.background.prompted();
            self.prompt(&input).await?;
        }
        let downgraded = self
            .query
            .as_ref()
            .is_some_and(|q| q.launch.policy.downgraded);
        let mut out = vec![turn.record_update()];
        if downgraded && !continuation && !self.bypass_noticed {
            self.bypass_noticed = true;
            turn.bypass_notice(now, &mut out);
        }
        self.outbox.extend(out);
        self.turn = Some(turn);
        self.last = None;
        self.wake_requested = false;
        self.input = Some(Box::new(input));
        for event in std::mem::take(&mut self.wake) {
            // The end of what woke it is not the end of this prompt's turn.
            if !continuation && matches!(event, Event::TurnEnd { .. } | Event::ResultMessage(_)) {
                continue;
            }
            // Another turn of the program's own, after one that did not fit.
            if self.turn.as_ref().is_some_and(Turn::is_compacting) && self.holds(&event) {
                self.hold(event);
                continue;
            }
            self.apply(event).await;
        }
        Ok(())
    }

    async fn open_query(&mut self, input: &TurnInput) -> ProviderResult<()> {
        let shared = self.shared.clone();
        let config = &shared.config;
        let runtime = &input.runtime_policy;
        let model = self.shared.app.model(&input.model_selection);
        let mcp = self.shared.app.mcp_session(&self.thread_id).await;
        let cwd = runtime.cwd.as_deref().map(PathBuf::from);
        let availability = match requested_mode(runtime) {
            PermissionMode::BypassPermissions | PermissionMode::Auto => config
                .claude
                .mode_availability(&config.account, cwd.as_deref(), &config.settings)
                .await
                .map_err(|cause| tracing::warn!("mode availability: {cause}"))
                .ok(),
            _ => None,
        };
        let policy = query_policy(runtime, availability.as_ref());
        let mut launch = launch(config, runtime, &input.app_thread, mcp.as_ref(), policy);
        if let Some(primary) = input
            .primary_repository
            .as_ref()
            .and_then(primary_instructions)
        {
            launch.append_system_prompt.push_str("\n\n");
            launch.append_system_prompt.push_str(&primary);
        }
        // A changed folder list alone ends nothing; a later process picks the folders up.
        if let Some(query) = &self.query
            && self.would_end_work(&query.launch, &launch)
        {
            launch
                .additional_directories
                .clone_from(&query.launch.additional_directories);
        }
        let suggestions = self.suggestions_enabled() && can_suggest(input, None);
        // Only a new process takes the other answer, and none is started at the cost of work.
        let keeps = input.resume || self.keeps_process();
        if let Some(query) = &mut self.query
            && query.launch == launch
            && (query.suggestions == suggestions || keeps)
            && (query.model == model || query.model.applies_live(&model))
            && (query.model == model || apply_model(query, &model).await.is_ok())
        {
            let opened = config.permission_mode.unwrap_or(query.launch.policy.mode);
            leave_plan_mode(query, opened).await?;
            self.expect_window(&model, false);
            return Ok(());
        }
        if let Some(query) = &self.query
            && self.would_end_work(&query.launch, &launch)
        {
            return Err(error(ProviderErrorKind::TurnStart, WORK_WOULD_END));
        }
        self.close_query();

        let mut start = self.session_start(cwd.as_deref()).await;
        let goes_on = input.resume && self.goes_on(&mut start, cwd.as_deref()).await;
        let title = matches!(start, SessionStart::New { .. } | SessionStart::Fork { .. })
            .then(|| input.app_thread.title.clone());
        let mut options = session_options(config, &launch, &model, start, title.as_deref());
        options.prompt_suggestions = suggestions;
        if goes_on {
            options.env.extend(
                [
                    ("CLAUDE_CODE_RESUME_INTERRUPTED_TURN", "1"),
                    ("CLAUDE_CODE_RESUME_REASON", "user_resume"),
                ]
                .map(|(name, value)| (name.to_owned(), value.to_owned())),
            );
        }
        let options = shared.app.place(&self.thread_id, options).await;
        let mut session = config
            .claude
            .open(options)
            .await
            .map_err(|cause| error(ProviderErrorKind::OpenSession, cause.to_string()))?;
        session.attachments = self.budget;
        let check_mcp = !launch.mcp_servers.is_empty();
        self.expect_window(&model, true);
        self.query = Some(Query {
            session,
            launch,
            model,
            check_mcp,
            suggestions,
        });
        if self.fork_from.take().is_none()
            && self.persisted
            && self.title.as_deref() != Some(input.app_thread.title.as_str())
        {
            let title = input.app_thread.title.clone();
            if let Err(cause) = self.apply_title(title).await {
                tracing::warn!("renaming the Claude session: {}", cause.message);
            }
        } else {
            self.title = Some(input.app_thread.title.clone());
        }
        Ok(())
    }

    fn suggestions_enabled(&self) -> bool {
        self.shared
            .env
            .settings
            .settings()
            .prompt_suggestions_enabled
    }

    /// Whether the process holds something a new one would not.
    fn keeps_process(&self) -> bool {
        !self.background.is_empty()
            || self.background.owes_report()
            || self.subagents.has_running()
            || !self.wake.is_empty()
            || self.goal.is_active()
    }

    /// Offers the program's guess at the next message, while the turn it followed is the latest.
    fn suggest(&mut self, suggested: &str) {
        if self.turn.is_some()
            || !self.query.as_ref().is_some_and(|q| q.suggestions)
            || !self.suggestions_enabled()
        {
            return;
        }
        let Some(input) = &self.offer else { return };
        if let Some(text) = offerable(
            input,
            &input.message,
            input.inline_context_length,
            suggested,
        ) {
            self.outbox.push_back(Update::PromptSuggestionUpdated {
                driver: self.driver.clone(),
                thread_id: input.app_thread.id.clone(),
                run_id: input.run_id.clone(),
                text,
            });
        }
    }

    /// A plugin holds the turn until the user acts in a terminal pane, which is not shown here.
    async fn pane_focus(&mut self, plugin: &str) {
        if self.turn.is_none() {
            return;
        }
        tracing::warn!("the Claude Code mod {plugin} waits for input in its pane");
        let message = format!(
            "The Claude Code mod \"{plugin}\" is waiting for input in its terminal pane, which \
             Vanish cannot show. Disable the mod for sessions run from Vanish, or run the task in \
             the Claude Code terminal."
        );
        let failure = Failure {
            class: FailureClass::Provider,
            message,
            code: Some("claude_mod_ui_unsupported".to_owned()),
            retryable: None,
            resets_at: None,
        };
        self.finish(Status::Failed, Some(failure)).await;
        // Closing abandons the held call without answering it; an interrupt may never be taken.
        self.process_gone(None).await;
    }

    /// The program went over to another model by itself: the thread shows that one from here on.
    fn model_switched(&mut self, from: &str, to: &str) {
        let app = &self.shared.app;
        let slug = |id: &str| app.model_slug(id.trim().trim_end_matches("[1m]"));
        let (from, to) = (slug(from), slug(to));
        let Some(query) = &mut self.query else { return };
        if from.is_empty() || to.is_empty() || from == to || from != slug(&query.model.api_model) {
            return;
        }
        let mut selection = self.selection.clone();
        selection.model.clone_from(&to);
        query.model = app.model(&selection);
        self.outbox.push_back(Update::ThreadModelSelectionUpdated {
            driver: self.driver.clone(),
            thread_id: self.thread_id.clone(),
            instance_id: self.selection.instance_id.clone(),
            model_change: Some(ModelChange { from, to }),
            changes: Vec::new(),
        });
    }

    /// Whether replacing the process would end something the agent left running in it: a
    /// command, a monitor, a subagent or a workflow; with other tool servers also what the
    /// program waits to go on for.
    fn would_end_work(&self, running: &Launch, next: &Launch) -> bool {
        // What the program has reported as ended, in a turn of its own that has not run yet.
        let ended: Vec<&str> = self
            .wake
            .iter()
            .filter_map(|event| match event {
                Event::BackgroundTask(task) if task.status != Status::Running => {
                    Some(task.task_id.as_str())
                }
                Event::Subagent(task) if task.status != Status::Running => {
                    Some(task.task_id.as_str())
                }
                _ => None,
            })
            .collect();
        let subagents = self.subagents.running(|_, _| true);
        let works = self
            .background
            .task_ids()
            .chain(subagents.iter().map(String::as_str))
            .any(|id| !ended.contains(&id));
        works || (running.mcp_servers != next.mcp_servers && self.background.waits())
    }

    /// Whether the program is to take up the turn a restart cut off, and where its history then
    /// ends. Not after a failed request: it would run that again by itself, and then the resume
    /// prompt as a second turn.
    async fn goes_on(&self, start: &mut SessionStart, cwd: Option<&std::path::Path>) -> bool {
        let (SessionStart::Resume { id, at }, Some(cwd)) = (start, cwd) else {
            return true;
        };
        let config = &self.shared.config;
        let read = config
            .claude
            .session_messages(&config.account, id, Some(cwd));
        let messages = match read.await {
            Ok(messages) => messages,
            Err(cause) => {
                tracing::warn!("reading the session's history: {cause}");
                return true;
            }
        };
        let Some(messages) = messages.as_array() else {
            return true;
        };
        let messages: Vec<Value> = messages
            .iter()
            .filter(|message| message["type"] != "system")
            .cloned()
            .collect();
        let end = at.as_deref().map_or(messages.len(), |at| {
            let found = messages.iter().position(|message| message["uuid"] == at);
            found.map_or(0, |index| index + 1)
        });
        let history = &messages[..end];
        if let Some(before) = vanish_claude::resume_session_at(history) {
            *at = Some(before);
        }
        // The program records a failed request as a reply of no model.
        !history.last().is_some_and(|message| {
            message["type"] == "assistant" && message["message"]["model"] == "<synthetic>"
        })
    }

    async fn session_start(&mut self, cwd: Option<&std::path::Path>) -> SessionStart {
        if let Some(from) = self.fork_from.clone() {
            return SessionStart::Fork {
                from,
                id: self.native_id.clone(),
            };
        }
        if !self.persisted {
            return SessionStart::New {
                id: self.native_id.clone(),
            };
        }
        let mut at = self
            .record
            .native_conversation_head_ref
            .as_ref()
            .and_then(|r| r.native_id.clone());
        if at.is_none()
            && let Some(cwd) = cwd
        {
            let config = &self.shared.config;
            // A history that ends on an interrupt resumes before it.
            at = config
                .claude
                .session_messages(&config.account, &self.native_id, Some(cwd))
                .await
                .map_err(|cause| tracing::warn!("reading the session's history: {cause}"))
                .ok()
                .and_then(|messages| vanish_claude::resume_session_at(messages.as_array()?));
        }
        SessionStart::Resume {
            id: self.native_id.clone(),
            at,
        }
    }

    fn message_uuid(&self) -> ProviderResult<String> {
        match self.shared.app.message_uuid() {
            Some(uuid) => Ok(uuid),
            None => uuid_v4(),
        }
    }

    async fn prompt(&mut self, input: &TurnInput) -> ProviderResult<()> {
        let shared = self.shared.clone();
        let uuid = self.message_uuid()?;
        let config = &shared.config;
        let Some(query) = &mut self.query else {
            return Err(error(
                ProviderErrorKind::TurnStart,
                "The Claude process ended before the turn started.",
            ));
        };
        self.gate = (!input.resume).then(|| Gate {
            prompt: uuid.clone(),
            held: Vec::new(),
        });
        let value = if input.resume {
            text_message(RESUME_PROMPT, &uuid)
        } else {
            let message = &input.message;
            let text = query.model.prompt(&message.text);
            let may_call =
                message::mentions_skill(&message.text) || !message.attachments.is_empty();
            let skills = if may_call && is_written_by_user(message) {
                Some(
                    self.shared
                        .app
                        .skills(input.runtime_policy.cwd.as_deref())
                        .await,
                )
            } else {
                None
            };
            message::build(
                Prompt {
                    text: &text,
                    user_text: input.user_text(),
                    attachments: &message.attachments,
                    attachments_dir: &config.attachments_dir,
                    skills: skills.as_ref(),
                    uuid: Some(uuid),
                    priority: None,
                },
                &mut query.session.attachments,
            )
            .await?
        };
        query
            .session
            .send(value)
            .await
            .map_err(|cause| error(ProviderErrorKind::TurnStart, cause.to_string()))?;
        self.persisted = true;
        self.budget = query.session.attachments;
        Ok(())
    }

    /// Sends what no person wrote within the running turn.
    async fn send_text(&mut self, text: &str) -> ProviderResult<()> {
        let uuid = self.message_uuid()?;
        let Some(query) = &mut self.query else {
            return Err(protocol("The Claude process ended."));
        };
        let value = text_message(text, &uuid);
        self.gate = Some(Gate {
            prompt: uuid,
            held: Vec::new(),
        });
        let sent = query.session.send(value).await;
        sent.map_err(|cause| protocol(cause.to_string()))
    }

    /// Whether the text calls a skill. A skill expands only from a `/name` block, which the
    /// program holds for a turn of its own, so a steer naming one would sit unread until the
    /// running turn ends.
    async fn names_skill(&self, text: &str) -> bool {
        if !message::mentions_skill(text) {
            return false;
        }
        let Some(query) = &self.query else {
            return false;
        };
        let cwd = query.launch.cwd.clone();
        let skills = self.shared.app.skills(cwd.as_deref()).await;
        message::calls_skill(text, &skills)
    }

    async fn steer(&mut self, input: SteerInput) -> ProviderResult<()> {
        let ended = || {
            error(
                ProviderErrorKind::SteerRun,
                format!(
                    "Claude provider turn {} ended before the steer was sent.",
                    input.provider_turn_id
                ),
            )
        };
        if self
            .turn
            .as_ref()
            .is_none_or(|t| t.id() != &input.provider_turn_id)
            || self.stopping.is_some()
        {
            return Err(ended());
        }
        if is_written_by_user(&input.message) && self.names_skill(&input.message.text).await {
            return Err(error(
                ProviderErrorKind::SteerDeclined,
                "The message calls a skill, which Claude runs only as a turn of its own."
                    .to_owned(),
            ));
        }
        if self.turn.as_ref().is_some_and(Turn::is_compacting) {
            return Err(error(
                ProviderErrorKind::SteerDeclined,
                "Claude makes room in a full conversation.",
            ));
        }
        if let Some(selection) = &input.model_selection {
            self.apply_selection(selection.clone()).await?;
        }
        let config = &self.shared.config;
        let Some(query) = &mut self.query else {
            return Err(ended());
        };
        let message = &input.message;
        let uuid = match self.shared.app.message_uuid() {
            Some(uuid) => uuid,
            None => uuid_v4()?,
        };
        let text = query.model.prompt(&message.text);
        let value = message::build(
            Prompt {
                text: &text,
                user_text: &message.text,
                attachments: &message.attachments,
                attachments_dir: &config.attachments_dir,
                // One that is called was declined above.
                skills: None,
                uuid: Some(uuid.clone()),
                priority: Some("next"),
            },
            &mut query.session.attachments,
        )
        .await?;
        query
            .session
            .send(value)
            .await
            .map_err(|cause| error(ProviderErrorKind::SteerRun, cause.to_string()))?;
        self.budget = query.session.attachments;
        let mut out = Vec::new();
        if let Some(turn) = &mut self.turn {
            turn.steer(
                uuid,
                Steer {
                    message_id: message.message_id.clone(),
                    text: message.text.clone(),
                    requeued_if_unread: input.requeued_if_unread,
                    direct: is_direct(message),
                },
                &mut out,
            );
        }
        self.outbox.extend(out);
        Ok(())
    }

    async fn interrupt(&mut self, turn: &ProviderTurnId, answer: Answer<()>) {
        if self.turn.as_ref().is_none_or(|t| t.id() != turn) {
            let _ = answer.send(Err(error(
                ProviderErrorKind::NothingToInterrupt,
                format!("Claude provider turn {turn} is not the active turn."),
            )));
            return;
        }
        if let Some((waiting, _)) = &mut self.stopping {
            waiting.push(answer);
            return;
        }
        let Some(query) = &mut self.query else {
            // A buffered continuation has no process to stop.
            self.finish(Status::Interrupted, None).await;
            let _ = answer.send(Ok(()));
            return;
        };
        let stopped = async {
            tokio::time::timeout(STOP_CONFIRM, query.session.interrupt())
                .await
                .map_err(|_| "Claude did not confirm the stop in time.".to_owned())?
                .map_err(|cause| cause.to_string())?;
            query
                .session
                .end_input()
                .await
                .map_err(|cause| cause.to_string())
        }
        .await;
        if let Err(message) = stopped {
            tracing::warn!("interrupting Claude: {message}");
        }
        self.stopping = Some((vec![answer], Instant::now() + STOP_CONFIRM));
    }

    async fn respond(&mut self, input: &RequestAnswer) -> ProviderResult<()> {
        let reply = self.requests.answer(input)?;
        self.send_reply(reply).await;
        Ok(())
    }

    async fn send_reply(&mut self, reply: ProgramReply) {
        let Some(query) = &mut self.query else {
            return;
        };
        let sent = match reply {
            ProgramReply::Permission(id, decision) => {
                query.session.answer_permission(id, &decision).await
            }
            ProgramReply::Question(id, answers) => {
                query.session.answer_question(id, &answers).await
            }
            ProgramReply::Raw(id, value) => query.session.answer(id, value).await,
        };
        if let Err(cause) = sent {
            tracing::warn!("answering Claude: {cause}");
        }
    }

    // The process

    /// Takes what the program said, keeping apart what belongs to a turn it began by itself
    /// while a prompt of ours still waits to be read.
    async fn event(&mut self, event: Option<Event>) {
        let Some(event) = event else {
            self.process_gone(None).await;
            return;
        };
        // These are about the account and the process, whatever turn they arrive in.
        match &event {
            Event::Unknown { kind } => {
                tracing::debug!("skipped a Claude message of type {kind}");
                return;
            }
            Event::RateLimit(limit) => self.shared.app.usage_limit(limit),
            Event::Session { id } => {
                self.adopt(id);
                return;
            }
            Event::PromptSuggestion { text } => {
                self.suggest(text);
                return;
            }
            Event::ModelSwitched { from, to } => {
                self.model_switched(from, to);
                return;
            }
            Event::PaneFocus { plugin } => {
                self.pane_focus(plugin).await;
                return;
            }
            Event::Started => {
                if let Some(cwd) = self.query.as_ref().and_then(|q| q.launch.cwd.as_deref()) {
                    self.shared.app.session_started(cwd);
                }
                return;
            }
            _ => {}
        }
        if self.diverting {
            self.diverting = !matches!(event, Event::TurnEnd { .. });
            self.hold(event);
            return;
        }
        if let Some(gate) = &mut self.gate {
            match &event {
                Event::OtherTurn => {
                    for held in std::mem::take(&mut gate.held) {
                        self.hold(held);
                    }
                    self.diverting = true;
                    return;
                }
                Event::PromptState {
                    uuid, read: true, ..
                } if *uuid == gate.prompt => {
                    self.release().await;
                }
                Event::ResultMessage(_) | Event::Closed { .. } => self.release().await,
                event if answers(event) => {
                    let early = self
                        .query
                        .as_ref()
                        .is_some_and(|q| q.session.echoes_prompts_early());
                    if early {
                        gate.held.push(event.clone());
                        return;
                    }
                }
                _ => {}
            }
        }
        self.apply(event).await;
    }

    /// The program keeps the conversation under `id`: its word holds over what was asked for,
    /// and it is what a later process resumes.
    fn adopt(&mut self, id: &str) {
        if self.native_id == id {
            return;
        }
        self.move_to(id.to_owned(), 0);
        self.thread_update(None);
    }

    /// The conversation goes on in the session `id`. It comes from the one at `from` of
    /// [`Self::sessions`]; what was kept only in later ones is no longer part of it.
    fn move_to(&mut self, id: String, from: usize) {
        let earlier = self.sessions().split_off(from);
        self.metadata().claude_earlier_sessions = Some(earlier);
        self.record.native_thread_ref = Some(strong_ref(&self.driver, &id));
        // A message of the other conversation names no place in this one.
        self.record.native_conversation_head_ref = None;
        self.native_id = id;
    }

    /// The sessions the conversation is and was kept in, latest first.
    fn sessions(&self) -> Vec<String> {
        let metadata = self.record.native_metadata.as_ref();
        let earlier = metadata.and_then(|m| m.claude_earlier_sessions.as_deref());
        std::iter::once(&self.native_id)
            .chain(earlier.unwrap_or_default())
            .cloned()
            .collect()
    }

    /// The prompt has been read: what was held is its answer.
    async fn release(&mut self) {
        if let Some(gate) = self.gate.take() {
            for held in gate.held {
                self.apply(held).await;
            }
        }
    }

    async fn apply(&mut self, event: Event) {
        let mut out = Vec::new();
        let now = self.now();
        if self.turn.is_none() && self.holds(&event) {
            self.hold(event);
            return;
        }
        match event {
            Event::Delta {
                id,
                parent: None,
                channel,
                text,
            } => {
                if let Some(turn) = &mut self.turn {
                    turn.delta(&id, channel, &text, Instant::now(), now, &mut out);
                }
            }
            // A subagent's words come as whole blocks.
            Event::Delta { .. } => {}
            Event::Block {
                id,
                parent: Some(parent),
                channel,
                text,
                ..
            } => self
                .subagents
                .child_block(&parent, &id, channel, &text, now, &mut out),
            Event::Block {
                id,
                parent: None,
                channel,
                text,
                status,
            } => self.block(&id, channel, &text, status, &mut out),
            Event::Tool(call) => self.tool(call, &mut out),
            Event::Permission(request) => {
                if let Some(reply) = self.permission(&request, &mut out) {
                    self.outbox.extend(std::mem::take(&mut out));
                    self.send_reply(reply).await;
                }
            }
            Event::Question {
                id,
                tool_id,
                questions,
            } => {
                let session = &self.session_id;
                let source = self.shared.env.ids.as_ref();
                if let Some(turn) = self.turn.as_mut().or(self.last.as_mut()) {
                    let asking = Asking {
                        turn,
                        ids: source,
                        session_id: session,
                        subagent: None,
                    };
                    if let Err(cause) = self
                        .requests
                        .question(asking, id, &tool_id, &questions, now, &mut out)
                    {
                        tracing::warn!("a question could not be recorded: {}", cause.0);
                    }
                }
            }
            Event::Ask { id, kind, payload } => {
                if let Some(reply) = self.ask(id, kind, &payload, &mut out).await {
                    self.send_reply(reply).await;
                }
            }
            Event::Withdrawn { id } => self.requests.cancel(Some(id), now, &mut out),
            Event::Subagent(subagent) => self.subagent(&subagent, &mut out),
            Event::Usage { usage, start } => {
                if let Some(turn) = &mut self.turn {
                    turn.usage(&usage, start, now, &mut out);
                }
            }
            Event::AssistantMessage { uuid, model } => {
                self.synthetic = model.is_none();
                if !self.synthetic {
                    self.goal.answered();
                }
                if let Some(turn) = &mut self.turn {
                    turn.answered_by(&uuid, model.as_deref());
                }
            }
            Event::ResultMessage(result) => self.result(result, &mut out).await,
            Event::BackgroundTask(task) => {
                let run = self.turn.as_ref().and_then(|t| t.scope.run_id.clone());
                if self.background.task(&task, run.as_ref()) {
                    self.outbox.extend(std::mem::take(&mut out));
                    self.thread_update(None);
                }
            }
            Event::BackgroundTasks(tasks) => {
                let run = self.turn.as_ref().and_then(|t| t.scope.run_id.clone());
                let before = self.background.published();
                self.background.roster(&tasks, run.as_ref());
                if self.background.published() != before {
                    self.thread_update(None);
                }
            }
            Event::Renamed { title } => {
                if let Some(app_thread) = &mut self.app_thread
                    && app_thread.title != title
                {
                    app_thread.title.clone_from(&title);
                    out.push(Update::AppThreadCreated {
                        driver: self.driver.clone(),
                        app_thread: app_thread.clone(),
                        create_only: None,
                    });
                }
                self.title = Some(title);
            }
            Event::Todos(todos) => {
                let steps = todos
                    .iter()
                    .enumerate()
                    .filter(|(_, todo)| !todo.text.trim().is_empty())
                    .map(|(index, todo)| OrchestrationV2PlanStep {
                        id: format!("todo-{index}"),
                        text: todo.text.trim().to_owned(),
                        status: match todo.status {
                            TodoStatus::Pending => OrchestrationV2PlanStepStatus::Pending,
                            TodoStatus::InProgress => OrchestrationV2PlanStepStatus::Running,
                            TodoStatus::Completed => OrchestrationV2PlanStepStatus::Completed,
                        },
                        duration_anchor_at: None,
                        duration_ms: None,
                    })
                    .collect();
                self.plan(None, PlanBody::Steps(steps), &mut out);
            }
            Event::Plan { id, markdown } => {
                self.plan(Some(id), PlanBody::Markdown(markdown), &mut out);
            }
            Event::RateLimit(limit) => self.limits.observe(&limit),
            Event::Compaction {
                id,
                status,
                before_tokens,
                after_tokens,
            } => {
                if let Some(turn) = &mut self.turn {
                    turn.compaction(&id, status, before_tokens, after_tokens, now, &mut out);
                }
            }
            Event::Notice { id, message } => {
                let from = out.len();
                self.notice(&id, &message, &mut out);
                // The receiver of a held message is usually idle, with no run left to store it.
                if self.turn.is_none() && id.starts_with(PEER_HOLD) {
                    for update in out.iter_mut().skip(from) {
                        if let Update::TurnItemUpdated { session_scoped, .. } = update {
                            *session_scoped = Some(true);
                        }
                    }
                }
            }
            Event::Retry {
                attempt,
                max_attempts,
                delay_ms,
                failure,
            } => {
                if let Some(turn) = &mut self.turn {
                    turn.retrying(attempt, max_attempts, delay_ms, &failure, now, &mut out);
                }
            }
            Event::PromptState {
                uuid,
                read,
                before_result,
            } => {
                if let Some(turn) = &mut self.turn {
                    turn.prompt_state(&uuid, read, before_result, &mut out);
                }
            }
            Event::TurnEnd {
                status, failure, ..
            } => {
                self.outbox.extend(std::mem::take(&mut out));
                if let Some(turn) = &mut self.turn
                    && status == Status::Completed
                    && turn.echoes
                    && !turn.steers.is_empty()
                {
                    // A steer not read yet gets its own reply in this turn.
                    turn.final_answer(now, &mut out);
                } else if let Some((status, failure)) = self.refit(status, failure).await {
                    self.finish(status, failure).await;
                }
            }
            Event::Closed { error } => {
                self.outbox.extend(std::mem::take(&mut out));
                self.process_gone(error).await;
            }
            // Handled as they arrive; see `event`.
            Event::OtherTurn
            | Event::PromptSuggestion { .. }
            | Event::ModelSwitched { .. }
            | Event::PaneFocus { .. }
            | Event::Session { .. }
            | Event::Started
            | Event::Unknown { .. } => {}
            Event::StopHookGaveUp => self.goal.unchecked(),
            Event::Blocked {
                tool_id,
                tool,
                reason,
            } => {
                if let Some(turn) = &mut self.turn {
                    turn.blocked(tool_id, &tool, &reason);
                }
            }
        }
        self.outbox.extend(out);
        self.settle_stops();
    }

    /// Whether an event between turns is the program going on by itself.
    fn holds(&self, event: &Event) -> bool {
        if !self.wake.is_empty() {
            // Everything after it keeps its order.
            return !matches!(event, Event::Closed { .. });
        }
        matches!(
            event,
            Event::Delta { parent: None, .. }
                | Event::Block { parent: None, .. }
                | Event::AssistantMessage { .. }
        ) || matches!(event, Event::Tool(call) if call.parent.is_none())
    }

    /// Keeps what woke the program for the run it asks the core for.
    fn hold(&mut self, event: Event) {
        // A turn that began before its wakeup's time and was not started by a task's report was
        // the wakeup.
        if let Event::ResultMessage(result) = &event
            && std::mem::take(&mut self.early_wake)
            && result["origin"]["kind"] != "task-notification"
            && self.background.wakeup_fired()
        {
            self.thread_update(None);
        }
        self.wake.push(event);
        if self.wake_requested {
            return;
        }
        self.wake_requested = true;
        let notification = self.background.take_notification();
        let now = self.now();
        self.early_wake = self.background.may_be_wakeup(now);
        if self.background.wakeup_due(now) {
            self.thread_update(None);
        }
        self.outbox.push_back(Update::ContinuationRequested {
            driver: self.driver.clone(),
            request: Box::new(crate::model::ContinuationRequest {
                thread_id: self.thread_id.clone(),
                provider_thread_id: self.record.id.clone(),
                detail: None,
                notification,
            }),
        });
    }

    fn block(
        &mut self,
        id: &str,
        channel: Channel,
        text: &str,
        status: Status,
        out: &mut Vec<Update>,
    ) {
        if self.synthetic
            && channel == Channel::Text
            && let Some(changed) = self.goal.reply(text)
        {
            if changed {
                self.thread_update(None);
            }
            return;
        }
        // The end of the turn says it too, if making room does not help.
        if self.synthetic && text == PROMPT_TOO_LONG {
            return;
        }
        let now = self.now();
        if let Some(turn) = &mut self.turn {
            turn.block(id, channel, text, status, now, out);
        }
    }

    fn tool(&mut self, call: ToolCall, out: &mut Vec<Update>) {
        let now = self.now();
        if call.parent.is_some() {
            self.subagents.child_tool(&call, now, out);
            return;
        }
        self.background.tool(&call);
        if let Some(turn) = &mut self.turn {
            turn.tool(&call, now, out);
        }
        self.task_list(&call, out);
    }

    /// `TaskCreate`, `TaskUpdate` and `TaskList` keep the list `TodoWrite` used to send whole.
    fn task_list(&mut self, call: &ToolCall, out: &mut Vec<Update>) {
        use vanish_claude::event::ToolDetail;
        if call.status != Status::Completed
            || !matches!(call.name.as_str(), "TaskCreate" | "TaskUpdate" | "TaskList")
        {
            return;
        }
        let output = match &call.detail {
            ToolDetail::Other { output } => output.clone().unwrap_or(Value::Null),
            _ => Value::Null,
        };
        if output["success"] == false {
            return;
        }
        let status = |value: &Value| match value.as_str() {
            Some("completed") => OrchestrationV2PlanStepStatus::Completed,
            Some("in_progress") => OrchestrationV2PlanStepStatus::Running,
            _ => OrchestrationV2PlanStepStatus::Pending,
        };
        let text = |value: &Value| value.as_str().unwrap_or_default().to_owned();
        match call.name.as_str() {
            "TaskList" => {
                let Some(listed) = output["tasks"].as_array() else {
                    return;
                };
                self.tasks = listed
                    .iter()
                    .map(|t| (text(&t["id"]), (text(&t["subject"]), status(&t["status"]))))
                    .collect();
            }
            "TaskCreate" => {
                let created = if output["task"]["id"].is_string() {
                    Some((
                        text(&output["task"]["id"]),
                        text(&output["task"]["subject"]),
                    ))
                } else {
                    output
                        .as_str()
                        .and_then(|o| o.strip_prefix("Task #"))
                        .and_then(|rest| rest.split_once(" created successfully: "))
                        .map(|(id, subject)| (id.to_owned(), subject.to_owned()))
                };
                let Some((id, subject)) = created else {
                    return;
                };
                self.tasks
                    .insert(id, (subject, OrchestrationV2PlanStepStatus::Pending));
            }
            _ => {
                let id = text(&call.input["taskId"]);
                if call.input["status"] == "deleted" {
                    self.tasks.shift_remove(&id);
                } else {
                    let Some(task) = self.tasks.get_mut(&id) else {
                        return;
                    };
                    if let Some(subject) = call.input["subject"].as_str() {
                        subject.clone_into(&mut task.0);
                    }
                    if call.input["status"].is_string() {
                        task.1 = status(&call.input["status"]);
                    }
                }
            }
        }
        let steps = self
            .tasks
            .values()
            .enumerate()
            .map(|(index, (subject, status))| OrchestrationV2PlanStep {
                id: format!("todo-{index}"),
                text: subject.clone(),
                status: *status,
                duration_anchor_at: None,
                duration_ms: None,
            })
            .collect();
        let native = self
            .turn
            .as_ref()
            .map(|t| format!("claude-tasks:{}", t.id()));
        self.plan(native, PlanBody::Steps(steps), out);
    }

    fn plan(&mut self, native: Option<String>, body: PlanBody, out: &mut Vec<Update>) {
        let now = self.now();
        let Some(turn) = &mut self.turn else {
            return;
        };
        let Some(native) = native.or_else(|| turn.todo_tool().map(str::to_owned)) else {
            return;
        };
        if let Err(cause) = turn.plan(
            &mut self.plans,
            self.shared.env.ids.as_ref(),
            &native,
            body,
            now,
            out,
        ) {
            tracing::warn!("a plan could not be recorded: {cause}");
        }
    }

    fn subagent(&mut self, subagent: &Subagent, out: &mut Vec<Update>) {
        let now = self.now();
        let was_working = self.subagents.is_working(&subagent.task_id);
        // A subagent's own subagent can start after the turn that started the first.
        let parent = match (self.turn.as_mut().or(self.last.as_mut()), &self.app_thread) {
            (Some(turn), Some(app_thread)) => Some(Parent {
                scope: &turn.scope,
                positions: &mut turn.positions,
                app_thread,
                instance_id: &self.shared.config.instance_id,
                model_selection: &self.selection,
            }),
            _ => None,
        };
        self.subagents.update(subagent, parent, now, out);
        // One that stops between turns is what wakes the program next.
        let stopped = subagent.waits || subagent.status != Status::Running;
        if self.turn.is_none() && was_working && stopped {
            self.background.subagent_ended(
                &subagent.task_id,
                &subagent.title,
                self.subagents
                    .asking(&subagent.task_id)
                    .map(|(thread, ..)| thread),
                subagent.status,
            );
        }
    }

    /// The reply at once, or none when the user is asked.
    fn permission(
        &mut self,
        request: &PermissionRequest,
        out: &mut Vec<Update>,
    ) -> Option<ProgramReply> {
        let now = self.now();
        let deny = |message: &str| {
            Some(ProgramReply::Raw(
                request.id,
                json!({ "behavior": "deny", "message": message, "toolUseID": request.tool_id }),
            ))
        };
        let Some(query) = &self.query else {
            return None;
        };
        let policy = &query.launch.policy;
        let bypass = policy.mode == PermissionMode::BypassPermissions;
        if bypass && let Some(message) = super::requests::removal_denial(request) {
            return deny(&message);
        }
        let subagent = match &request.agent_id {
            Some(agent) => self
                .subagents
                .asking(agent)
                .map(|(_, node, title)| (node, title)),
            None => None,
        };
        let Some(turn) = self.turn.as_mut().or(self.last.as_mut()) else {
            return deny("Claude V2 adapter has no active turn for this tool request.");
        };
        let asking = Asking {
            turn,
            ids: self.shared.env.ids.as_ref(),
            session_id: &self.session_id,
            subagent,
        };
        match self.requests.permission(asking, request, bypass, now, out) {
            Ok(()) => None,
            Err(cause) => deny(&cause.0),
        }
    }

    async fn ask(
        &mut self,
        id: u64,
        kind: AskKind,
        payload: &Value,
        out: &mut Vec<Update>,
    ) -> Option<ProgramReply> {
        let now = self.now();
        match kind {
            AskKind::Hook => {
                let input = &payload["input"];
                if input["hook_event_name"] == "Stop" {
                    self.background.crons(input);
                    if self.goal.is_active()
                        && self.shared.app.has_pending_wake(&self.thread_id).await
                    {
                        return Some(ProgramReply::Raw(id, json!({ "continue": false })));
                    }
                }
                Some(ProgramReply::Raw(id, json!({})))
            }
            AskKind::Elicitation | AskKind::UserDialog => {
                if kind == AskKind::UserDialog {
                    if payload["dialogKind"] != "resume_return" {
                        return Some(ProgramReply::Raw(id, json!({ "behavior": "cancelled" })));
                    }
                    if !self.shared.config.resume_compaction {
                        return Some(ProgramReply::Raw(
                            id,
                            json!({ "behavior": "completed", "result": "continue" }),
                        ));
                    }
                }
                let Some(turn) = self.turn.as_mut() else {
                    let cancelled = if kind == AskKind::Elicitation {
                        json!({ "action": "cancel" })
                    } else {
                        json!({ "behavior": "cancelled" })
                    };
                    return Some(ProgramReply::Raw(id, cancelled));
                };
                let asking = Asking {
                    turn,
                    ids: self.shared.env.ids.as_ref(),
                    session_id: &self.session_id,
                    subagent: None,
                };
                let asked = if kind == AskKind::Elicitation {
                    self.requests.elicitation(asking, id, payload, now, out)
                } else {
                    self.requests
                        .resume_dialog(asking, id, payload, now, out)
                        .map(|()| None)
                };
                match asked {
                    Ok(reply) => reply,
                    Err(cause) => {
                        tracing::warn!("a request could not be recorded: {}", cause.0);
                        Some(ProgramReply::Raw(
                            id,
                            json!({ "action": "cancel", "behavior": "cancelled" }),
                        ))
                    }
                }
            }
        }
    }

    fn notice(&mut self, id: &str, message: &str, out: &mut Vec<Update>) {
        let now = self.now();
        let stop_feedback = message.strip_prefix("Stop hook asked Claude to continue: ");
        if stop_feedback.is_some_and(|f| self.goal.stop_feedback(f)) || self.goal.notice(message) {
            self.thread_update(None);
        }
        if let Some(turn) = self.turn.as_mut().or(self.last.as_mut()) {
            turn.notice(id, message, now, out);
        }
    }

    async fn result(&mut self, result: Value, out: &mut Vec<Update>) {
        let now = self.now();
        let window = self
            .query
            .as_ref()
            .and_then(|q| usage::reported_window(&result["modelUsage"], &q.model.api_model));
        // Claude told of its background work inside our turn: no notice is owed for it.
        if self.turn.is_some()
            && !self.continuing
            && result["origin"]["kind"] == "task-notification"
            && result["num_turns"] != 0
        {
            self.background.reports_seen();
        }
        if let Some(turn) = &mut self.turn {
            turn.result(result, window, now, out);
        }
        self.report_mcp().await;
    }

    /// Tells the app how the start of the thread's MCP servers went.
    async fn report_mcp(&mut self) {
        let Some(query) = self.query.as_mut().filter(|q| q.check_mcp) else {
            return;
        };
        let statuses = tokio::time::timeout(
            Duration::from_secs(2),
            query.session.control(Control::McpServerStatus),
        )
        .await;
        let Ok(Ok(Value::Array(statuses))) = statuses else {
            return;
        };
        query.check_mcp = statuses.iter().any(|s| s["status"] == "pending");
        for status in &statuses {
            let Some(name) = status["name"].as_str() else {
                continue;
            };
            if status["scope"] == "claudeai" || name == "vanish" {
                continue;
            }
            let failure = match status["status"].as_str() {
                Some("connected") => None,
                Some(state @ ("needs-auth" | "failed")) => Some(McpStartupFailure {
                    can_disable: true,
                    sign_in: (state == "needs-auth").then(|| self.record.id.clone()),
                }),
                _ => continue,
            };
            self.shared.app.report_mcp_startup(
                &self.thread_id,
                &self.shared.config.instance_id,
                name,
                failure,
            );
        }
    }

    /// For a sign-in, which only the process that asked for it can take part in.
    async fn sign_in_control(
        &mut self,
        control: Control,
        detail: impl FnOnce() -> String,
    ) -> ProviderResult<Value> {
        let Some(query) = &mut self.query else {
            return Err(error(
                ProviderErrorKind::SessionStopped,
                "Claude has no running process.",
            ));
        };
        let answer = query.session.control(control).await;
        // The cause can hold an address with a code in it.
        answer.map_err(|_| sign_in::refused(detail()))
    }

    async fn start_mcp_sign_in(&mut self, server: String) -> ProviderResult<Option<String>> {
        let control = Control::AuthenticateMcpServer(server.clone());
        let detail = || format!("Claude couldn't start the sign-in to {server}.");
        let answer = self.sign_in_control(control, detail).await?;
        let answer = &answer["response"];
        let page = answer["authUrl"]
            .as_str()
            .filter(|_| answer["requiresUserAction"] == true);
        Ok(page.map(str::to_owned))
    }

    async fn reconnect_mcp_server(&mut self, server: String) -> ProviderResult<()> {
        let control = Control::ReconnectMcpServer(server.clone());
        self.sign_in_control(control, || not_reconnected(&server))
            .await?;
        if let Some(query) = &mut self.query {
            query.check_mcp = true;
        }
        Ok(())
    }

    async fn complete_mcp_sign_in(&mut self, server: String, callback: &str) -> ProviderResult<()> {
        let statuses = self
            .sign_in_control(Control::McpServerStatus, || {
                format!("Claude couldn't finish the sign-in to {server}.")
            })
            .await?;
        let connected = statuses
            .as_array()
            .into_iter()
            .flatten()
            .any(|status| status["name"] == server.as_str() && status["status"] == "connected");
        // A browser on this computer may have finished it on Claude's own page.
        if connected {
            return Ok(());
        }
        let url = sign_in::pasted_url(callback).ok_or_else(|| {
            sign_in::refused("That isn't an address. Paste the whole address from your browser.")
        })?;
        let control = Control::SubmitMcpCallback {
            server: server.clone(),
            url: url.into(),
        };
        self.sign_in_control(control, || {
            "Claude didn't accept that address. Paste the address your browser went to after you \
             approved, or start again."
                .to_owned()
        })
        .await?;
        // The CLI connects by itself after its own page, but not after a pasted address.
        self.reconnect_mcp_server(server).await
    }

    /// The thread's record as it is now.
    fn thread_update(&mut self, pending_background_work: Option<bool>) {
        let now = self.now();
        self.record.pending_background_tasks = self.background.published();
        self.record.goal = self.goal.current().cloned();
        self.record.updated_at = now;
        self.outbox.push_back(Update::ProviderThreadUpdated {
            driver: self.driver.clone(),
            provider_thread: Box::new(self.record.clone()),
            pending_background_work,
            session_scoped: self.turn.is_none().then_some(true),
            retained_native_turn_ids: None,
        });
    }

    fn metadata(&mut self) -> &mut OrchestrationV2ProviderThreadNativeMetadata {
        self.record
            .native_metadata
            .get_or_insert(OrchestrationV2ProviderThreadNativeMetadata {
                model_selection: None,
                title: None,
                updated_at: None,
                item_identity_version: None,
                claude_attachment_budget: None,
                claude_earlier_sessions: None,
                claude_context_window: None,
            })
    }

    /// What is known without asking: the user's setting, else what the program said of this model.
    fn expect_window(&mut self, model: &CompiledModel, new_process: bool) {
        let set = self.shared.config.auto_compact_window;
        let metadata = self.record.native_metadata.as_ref();
        let kept = metadata.and_then(|metadata| metadata.claude_context_window.as_ref());
        let same_model = kept.is_some_and(|kept| kept.model == model.api_model);
        if same_model && (set.is_none() || !new_process) || kept.is_none() && set.is_none() {
            return;
        }
        self.metadata().claude_context_window = set.map(|tokens| ClaudeContextWindow {
            model: model.api_model.clone(),
            tokens: tokens.min(model.context_window.unwrap_or(tokens)),
        });
    }

    /// What fills the context, from a program that runs already. It costs no request to the model.
    async fn context_parts(&mut self) -> ProviderResult<Option<Vec<OrchestrationV2ContextPart>>> {
        let Some(query) = &self.query else {
            return Ok(None);
        };
        let model = query.model.api_model.clone();
        let found = ContextUsage::read(&self.control(Control::ContextUsage).await?);
        let window = found
            .window
            .map(|tokens| ClaudeContextWindow { model, tokens });
        if window.is_some() && self.metadata().claude_context_window != window {
            self.metadata().claude_context_window = window;
            self.thread_update(None);
        }
        let parts = found.parts.into_iter().map(|part| {
            let items = part.items.into_iter();
            OrchestrationV2ContextPart {
                name: part.name,
                tokens: part.tokens,
                items: items
                    .map(|(name, tokens)| OrchestrationV2ContextPartItem { name, tokens })
                    .collect(),
            }
        });
        Ok(Some(parts.collect()))
    }

    /// Goes on with a turn that no longer fits the model's context: compacts the conversation
    /// once, then sends the message again. Otherwise how the turn ends.
    async fn refit(
        &mut self,
        status: Status,
        failure: Option<Failure>,
    ) -> Option<(Status, Option<Failure>)> {
        let stopping = self.stopping.is_some();
        let Some(turn) = &mut self.turn else {
            return Some((status, failure));
        };
        match std::mem::replace(&mut turn.refit, Refit::Tried) {
            Refit::NotTried => {
                // A steer that waits would be answered in between.
                let full = failure
                    .as_ref()
                    .filter(|failure| status == Status::Failed && is_context_full(failure))
                    .filter(|_| !stopping && turn.steers.is_empty());
                let Some(full) = full else {
                    turn.refit = Refit::NotTried;
                    return Some((status, failure));
                };
                turn.compacted = false;
                turn.refit = Refit::Compacting {
                    failure: full.clone(),
                    begun: self.continuing || turn.has_begun(),
                };
                match self.send_text("/compact").await {
                    Ok(()) => None,
                    Err(cause) => {
                        tracing::warn!("compacting a full conversation: {}", cause.message);
                        Some((status, failure))
                    }
                }
            }
            Refit::Compacting { .. } if stopping || status == Status::Interrupted => {
                Some((Status::Interrupted, None))
            }
            Refit::Compacting {
                failure: full,
                begun,
            } => {
                let compacted = status == Status::Completed && turn.compacted;
                let Some(mut input) = self.input.take().filter(|_| compacted) else {
                    return Some((Status::Failed, failure.or(Some(full))));
                };
                input.resume |= begun;
                match self.prompt(&input).await {
                    Ok(()) => None,
                    Err(cause) => {
                        tracing::warn!("sending a message again: {}", cause.message);
                        Some((Status::Failed, Some(full)))
                    }
                }
            }
            Refit::Tried => Some((status, failure)),
        }
    }

    /// Ends the turn and writes what follows from it.
    async fn finish(&mut self, status: Status, failure: Option<Failure>) {
        let Some(mut turn) = self.turn.take() else {
            return;
        };
        self.gate = None;
        self.input = None;
        let now = self.now();
        let mut out = Vec::new();
        if status != Status::Completed {
            self.requests.cancel(None, now, &mut out);
            // A workflow goes on by itself unless it is stopped with its run.
            let run = turn.scope.run_id.clone();
            let workflows = self
                .subagents
                .running(|from, workflow| workflow && from == run.as_ref());
            for id in workflows {
                if let Some(query) = &mut self.query
                    && let Err(cause) = query.session.control(Control::StopTask(id.clone())).await
                {
                    tracing::warn!("stopping a workflow: {cause}");
                }
                let ending = if status == Status::Interrupted {
                    Status::Cancelled
                } else {
                    Status::Failed
                };
                self.subagents.end(&id, ending, now, &mut out);
            }
        }

        let (reset, cooldown) = match &failure {
            Some(f) if f.class == FailureClass::UsageLimit => self.limits.cooldown(f.resets_at),
            _ => (None, None),
        };
        let ledger = turn
            .results
            .iter()
            .filter_map(|r| usage::ledger(&r["modelUsage"]))
            .next_back();
        let growth = usage::ledger_growth(self.ledger.as_ref(), ledger.as_ref());
        if ledger.is_some() {
            self.ledger = ledger;
        }
        let turn_usage = usage::turn_usage(
            &turn.results,
            growth,
            self.subagents.has_running(),
            status == Status::Completed,
            &turn.models,
        );
        let terminal = turn.finish(
            Ending {
                status,
                failure: failure
                    .as_ref()
                    .map(|f| program_failure(f, reset.as_deref())),
                turn_usage,
                prompt_dropped: !self.persisted,
            },
            now,
            &mut out,
        );
        let mut terminal = terminal;
        terminal.rate_limited = (cooldown.is_some() || reset.is_some()).then_some(true);
        terminal.model_cooldown = cooldown;
        self.outbox.extend(out);

        let completed = status == Status::Completed;
        if !completed {
            self.offer = None;
        }
        // A turn cut short, such as by its limit of steps, has checked no goal.
        let ran_out = turn.results.last().is_some_and(|result| {
            result["terminal_reason"]
                .as_str()
                .is_some_and(|reason| reason != "completed")
        });
        self.goal.turn_ended(
            completed && !ran_out,
            !self.background.is_empty() || self.subagents.has_running(),
        );
        if completed || turn.cursor.is_some() {
            self.record.native_conversation_head_ref = None;
        }
        self.record
            .first_run_ordinal
            .get_or_insert(turn.run_ordinal);
        self.record.last_run_ordinal = Some(turn.run_ordinal);
        self.record.status = if completed {
            OrchestrationV2ProviderThreadStatus::Active
        } else {
            OrchestrationV2ProviderThreadStatus::Idle
        };
        if let Some(query) = &self.query {
            self.budget = query.session.attachments;
        }
        self.store_budget();
        let title = self.title.clone();
        let metadata = self.metadata();
        metadata.title = title.map(Some);
        let pending = !self.background.is_empty() || self.subagents.has_running();
        self.last = Some(turn);
        self.thread_update(Some(pending));
        self.outbox.push_back(Update::TurnTerminal(terminal));
    }

    /// The process ended, asked to or not.
    async fn process_gone(&mut self, cause: Option<String>) {
        if let Some(query) = self.query.take() {
            self.budget = query.session.attachments;
        }
        let now = self.now();
        let asked = self.stopping.is_some();
        let cause_text = cause.clone();
        if self.turn.is_some() {
            let status = if asked {
                Status::Interrupted
            } else {
                Status::Failed
            };
            let failure = (!asked).then(|| Failure {
                class: FailureClass::Transport,
                message: cause.unwrap_or_else(|| "The Claude process ended.".to_owned()),
                code: None,
                retryable: None,
                resets_at: None,
            });
            self.finish(status, failure).await;
        }
        let mut out = Vec::new();
        self.requests.cancel(None, now, &mut out);
        for id in self.subagents.running(|_, _| true) {
            let status = if asked {
                Status::Cancelled
            } else {
                Status::Failed
            };
            self.subagents.end(&id, status, now, &mut out);
        }
        self.outbox.extend(out);
        if !self.background.is_empty() {
            let tasks = self.background.clear();
            if !asked {
                self.outbox.push_back(Update::BackgroundWorkLost {
                    driver: self.driver.clone(),
                    thread_id: self.thread_id.clone(),
                    provider_thread_id: self.record.id.clone(),
                    tasks,
                });
            }
            self.thread_update(Some(false));
        }
        if asked {
            self.wake.clear();
            self.wake_requested = false;
        } else if !self.wake.is_empty()
            && !self.wake.iter().any(|e| matches!(e, Event::TurnEnd { .. }))
        {
            // What it wrote before it ended is still shown; the run then ends the same way.
            self.wake.push(Event::Closed { error: cause_text });
        }
        if let Some((waiting, _)) = self.stopping.take() {
            for answer in waiting {
                let _ = answer.send(Ok(()));
            }
        }
        self.settle_stops();
    }

    /// Drops the process. What runs in it ends with it.
    fn close_query(&mut self) {
        if let Some(query) = self.query.take() {
            self.budget = query.session.attachments;
        }
    }

    fn close(&mut self) {
        self.close_query();
        self.closed = true;
    }

    // Tasks

    async fn control(&mut self, control: Control) -> ProviderResult<Value> {
        let Some(query) = &mut self.query else {
            return Err(protocol("Claude has no running process."));
        };
        query
            .session
            .control(control)
            .await
            .map_err(|cause| protocol(cause.to_string()))
    }

    /// Only a running workflow is stopped by its row.
    async fn stop_task(&mut self, task: String) -> ProviderResult<()> {
        if !self
            .subagents
            .running(|_, workflow| workflow)
            .contains(&task)
        {
            return Err(protocol(
                "No running workflow task belongs to this provider thread",
            ));
        }
        self.control(Control::StopTask(task)).await.map(drop)
    }

    async fn stop_subagent(
        &mut self,
        task: String,
        requested_at: Option<DateTimeUtc>,
        answer: Answer<Option<StoppedOutcome>>,
    ) {
        let Some((status, completed_at, result)) = self.subagents.outcome(&task) else {
            let _ = answer.send(Err(protocol(
                "Claude subagent has no known owning task to confirm its outcome.",
            )));
            return;
        };
        // The one the request meant has been replaced since.
        if requested_at.is_some_and(|at| {
            self.subagents
                .started_at(&task)
                .is_some_and(|started| started.epoch_millis() > at.epoch_millis())
        }) {
            let _ = answer.send(Ok(None));
            return;
        }
        if status != Status::Running {
            let _ = answer.send(Ok(Some(StoppedOutcome {
                status: outcome(status).to_owned(),
                completed_at: completed_at.unwrap_or_else(|| self.now()),
                result,
            })));
            return;
        }
        if self.query.is_none() {
            let _ = answer.send(Err(protocol(
                "Claude subagent has no live owning query with task stopping support.",
            )));
            return;
        }
        if let Err(cause) = self.control(Control::StopTask(task.clone())).await {
            let _ = answer.send(Err(cause));
            return;
        }
        self.subagent_stops
            .push((task, answer, Instant::now() + STOP_SUBAGENT));
    }

    async fn apply_selection(&mut self, selection: ModelSelection) -> ProviderResult<()> {
        let model = self.shared.app.model(&selection);
        self.selection = selection;
        match &mut self.query {
            Some(query) if query.model != model && query.model.applies_live(&model) => {
                apply_model(query, &model).await?;
                self.expect_window(&model, false);
                Ok(())
            }
            // The next turn starts a process with it.
            _ => Ok(()),
        }
    }

    async fn apply_title(&mut self, title: String) -> ProviderResult<()> {
        if self.title.as_deref() == Some(title.as_str()) {
            return Ok(());
        }
        let cwd = self.query.as_ref().and_then(|q| q.launch.cwd.clone());
        if let Some(cwd) = cwd.filter(|_| self.persisted) {
            let config = &self.shared.config;
            config
                .claude
                .rename_session(&config.account, &self.native_id, &title, cwd.as_ref())
                .await
                .map_err(|cause| protocol(cause.to_string()))?;
        }
        self.title = Some(title);
        Ok(())
    }

    // Rewinding

    async fn rollback(
        &mut self,
        target: RollbackTarget,
    ) -> ProviderResult<OrchestrationV2ProviderThread> {
        if self.turn.is_some() {
            return Err(error(
                ProviderErrorKind::RollbackThread,
                "Claude cannot rewind while a turn is running.",
            ));
        }
        self.close_query();
        let now = self.now();
        self.tasks.clear();
        self.ledger = None;
        match target {
            RollbackTarget::ThreadStart => {
                let native_id = uuid_v4()?;
                let mut record = new_thread(
                    &self.driver,
                    &self.shared.config.instance_id,
                    &self.session_id,
                    &self.thread_id,
                    &native_id,
                    now,
                );
                record.handoff_ids.clone_from(&self.record.handoff_ids);
                record.owner_node_id.clone_from(&self.record.owner_node_id);
                self.record = record;
                self.native_id = native_id;
                self.persisted = false;
                self.budget = AttachmentBudget::default();
            }
            RollbackTarget::ProviderTurn {
                app_run_ordinal,
                provider_turn,
            } => {
                let cursor = cursor(&provider_turn).ok_or_else(|| {
                    error(
                        ProviderErrorKind::RollbackThread,
                        "Claude has no place to rewind to for this turn.",
                    )
                })?;
                let mut history = self.history().await;
                let mut last = Some(cursor.clone());
                let gone = |messages: &Vec<Value>| {
                    !messages.is_empty() && messages.iter().all(|m| m["uuid"] != cursor.as_str())
                };
                if history.as_ref().is_some_and(gone) {
                    // The program resumes only at a message since its last compaction.
                    let title = self.title.as_deref();
                    let (id, from) = self
                        .copy_until(Some(&cursor), None, title)
                        .await
                        .map_err(|cause| error(ProviderErrorKind::RollbackThread, cause))?;
                    self.move_to(id, from);
                    history = self.history().await;
                    last = history
                        .as_ref()
                        .and_then(|messages| messages.last()?["uuid"].as_str())
                        .map(str::to_owned);
                } else {
                    self.record.native_conversation_head_ref =
                        Some(weak_ref(&self.driver, &cursor));
                }
                // Without an answer the old count stays: counting too much only leaves files to
                // their paths.
                if let (Some(history), Some(last)) = (history, last) {
                    self.budget = AttachmentBudget::rewound(&history, &last);
                    self.store_budget();
                }
                self.record.status = OrchestrationV2ProviderThreadStatus::Idle;
                self.record.last_run_ordinal = Some(app_run_ordinal);
                self.record.updated_at = now;
            }
        }
        Ok(self.record.clone())
    }

    /// The conversation's messages since its last compaction, if they can be read.
    async fn history(&self) -> Option<Vec<Value>> {
        let config = &self.shared.config;
        let read = config
            .claude
            .session_messages(&config.account, &self.native_id, None);
        let messages = read
            .await
            .map_err(|cause| tracing::warn!("reading the session's history: {cause}"))
            .ok()?;
        match messages {
            Value::Array(messages) => Some(messages),
            _ => None,
        }
    }

    /// Copies the conversation up to `cursor` into a new session. Returns its id and which of
    /// [`Self::sessions`] it was copied from: the latest one that has that message.
    async fn copy_until(
        &self,
        cursor: Option<&str>,
        cwd: Option<&std::path::Path>,
        title: Option<&str>,
    ) -> Result<(String, usize), String> {
        let config = &self.shared.config;
        let mut refused = String::new();
        for (from, session) in self.sessions().iter().enumerate() {
            let copy = config
                .claude
                .fork_session(&config.account, session, cwd, cursor, title);
            match copy.await {
                Ok(copy) => {
                    let id = copy["sessionId"].as_str();
                    let id = id.ok_or("Claude named no forked session.")?;
                    return Ok((id.to_owned(), from));
                }
                // What the latest one says is about the conversation as it is.
                Err(cause) if from == 0 => refused = cause.to_string(),
                Err(_) => {}
            }
            if cursor.is_none() {
                break;
            }
        }
        Err(refused)
    }

    fn store_budget(&mut self) {
        let budget = stored(self.budget);
        self.metadata().claude_attachment_budget = Some(budget);
    }

    async fn fork(&mut self, input: ForkInput) -> ProviderResult<OrchestrationV2ProviderThread> {
        let fail = |message: String| error(ProviderErrorKind::ForkThread, message);
        if self.turn.is_some() {
            return Err(fail(
                "Claude cannot fork while a turn is running.".to_owned(),
            ));
        }
        let source = match &input.provider_turn_id {
            Some(id) => input.source_turns.iter().find(|t| &t.id == id),
            None => input.source_turns.iter().max_by_key(|t| t.ordinal),
        };
        let up_to = source.and_then(cursor);
        let cwd = input
            .runtime_policy
            .as_ref()
            .and_then(|p| p.cwd.clone())
            .or_else(|| self.query.as_ref().and_then(|q| q.launch.cwd.clone()))
            .ok_or_else(|| fail("Claude needs the thread's folder to fork it.".to_owned()))?;
        self.close_query();
        let (native_id, _) = self
            .copy_until(up_to.as_deref(), Some(cwd.as_ref()), None)
            .await
            .map_err(fail)?;
        let mut record = new_thread(
            &self.driver,
            &self.shared.config.instance_id,
            &self.session_id,
            &input.target_thread_id,
            &native_id,
            self.now(),
        );
        record.forked_from = source.map(|turn| OrchestrationV2ProviderThreadForkedFrom {
            provider_thread_id: self.record.id.clone(),
            provider_turn_id: Some(turn.id.clone()),
            checkpoint_id: None,
        });
        let counted = match &up_to {
            Some(cursor) => self
                .history()
                .await
                .map(|messages| AttachmentBudget::rewound(&messages, cursor)),
            None => None,
        };
        if let Some(metadata) = &mut record.native_metadata {
            let old = self.record.native_metadata.as_ref();
            metadata.claude_attachment_budget = counted
                .map(stored)
                .or_else(|| old.and_then(|m| m.claude_attachment_budget.clone()));
            metadata.claude_context_window = old.and_then(|m| m.claude_context_window.clone());
        }
        Ok(record)
    }
}

fn stored(
    budget: AttachmentBudget,
) -> OrchestrationV2ProviderThreadNativeMetadataClaudeAttachmentBudget {
    OrchestrationV2ProviderThreadNativeMetadataClaudeAttachmentBudget {
        bytes_used: budget.bytes_used,
        pages_used: u64::from(budget.pages_used),
    }
}

/// The message a turn's conversation ends on.
fn cursor(turn: &OrchestrationV2ProviderTurn) -> Option<String> {
    turn.native_turn_ref
        .as_ref()
        .and_then(|r| r.native_id.clone())
        .filter(|id| !id.starts_with("turn:"))
}

/// The record of a new native thread.
pub(super) fn new_thread(
    driver: &ProviderDriverKind,
    instance_id: &vanish_contracts::ProviderInstanceId,
    session_id: &ProviderSessionId,
    thread_id: &ThreadId,
    native_id: &str,
    now: DateTimeUtc,
) -> OrchestrationV2ProviderThread {
    OrchestrationV2ProviderThread {
        id: ids::provider_thread(driver, Some(instance_id), native_id),
        driver: driver.clone(),
        provider_instance_id: instance_id.clone(),
        provider_session_id: Some(session_id.clone()),
        app_thread_id: Some(thread_id.clone()),
        owner_node_id: None,
        native_thread_ref: Some(strong_ref(driver, native_id)),
        native_conversation_head_ref: None,
        status: OrchestrationV2ProviderThreadStatus::Idle,
        first_run_ordinal: None,
        last_run_ordinal: None,
        handoff_ids: Vec::new(),
        forked_from: None,
        pending_background_tasks: Vec::new(),
        context_usage: None,
        native_metadata: Some(OrchestrationV2ProviderThreadNativeMetadata {
            model_selection: None,
            title: None,
            updated_at: None,
            item_identity_version: None,
            claude_attachment_budget: None,
            claude_earlier_sessions: None,
            claude_context_window: None,
        }),
        goal: None,
        created_at: now,
        updated_at: now,
    }
}

async fn apply_model(query: &mut Query, model: &CompiledModel) -> ProviderResult<()> {
    let failed = |cause: vanish_claude::SessionError| protocol(cause.to_string());
    if query.model.api_model != model.api_model {
        query
            .session
            .control(Control::SetModel(model.api_model.clone()))
            .await
            .map_err(failed)?;
    }
    if let Value::Object(settings) = model.flag_settings() {
        query
            .session
            .control(Control::ApplyFlagSettings(settings))
            .await
            .map_err(failed)?;
    }
    query.model = model.clone();
    Ok(())
}

async fn next(query: &mut Option<Query>) -> Option<Event> {
    match query {
        Some(query) => query.session.next_event().await,
        None => std::future::pending().await,
    }
}
