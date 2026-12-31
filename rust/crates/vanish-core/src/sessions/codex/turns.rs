//! One native turn of Codex and the life of a session's turns: registration, completion and
//! the run's terminal.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use indexmap::{IndexMap, IndexSet};
use serde_json::Value;
use tokio::sync::oneshot;
use tokio::time::Instant;
use vanish_contracts::{
    DateTimeUtc, ModelSelection, NodeId, OrchestrationV2AppThread, OrchestrationV2ExecutionNode,
    OrchestrationV2ExecutionNodeKind as NodeKind, OrchestrationV2ProviderFailureClass as Class,
    OrchestrationV2ProviderThread, OrchestrationV2ProviderThreadStatus as ThreadStatus,
    OrchestrationV2ProviderTurn, OrchestrationV2ProviderTurnStatus as TurnStatus,
    OrchestrationV2ProviderTurnTokenUsage, OrchestrationV2TurnItem,
    OrchestrationV2TurnItemAssistantMessagePhase, OrchestrationV2TurnItemStatus as Status, PlanId,
    ProviderTurnId, RunAttemptId, RunId,
};

use super::goals::Goals;
use super::items::Images;
use super::retry::{Attempts, Continuation, NativeFailure, Retry};
use super::state::{Job, State};
use crate::ids;
use crate::model::{TerminalStatus, TurnInput, TurnMessage, TurnTerminal, Update};
use crate::sessions::bridge::{
    ErrorItem, ItemPositions, TextBuffer, TurnScope, strong_ref, terminal,
};

/// How long a command Codex waits for may write nothing before the chat says so.
pub(super) const QUIET: Duration = Duration::from_secs(10 * 60);
/// How often streamed answers and reasoning are written.
pub(super) const DELTA_FLUSH: Duration = Duration::from_millis(50);
/// How often a streamed plan is written.
pub(super) const PLAN_FLUSH: Duration = Duration::from_millis(400);

/// What a session tracks about its turns, beside the turns themselves.
#[derive(Default)]
pub(super) struct SessionTurns {
    /// The run's turn whose `turn/start` or compaction is under way.
    pub pending: Option<PendingRoot>,
    /// A turn no run owns, until Codex reports its end.
    pub orphan: Option<Orphan>,
    /// The failed turn the next native turn of this thread retries.
    pub continuation: Option<Continuation>,
    /// Terminals that wait for the subagents of their run.
    deferred: Vec<(String, Terminal)>,
    pub goals: Goals,
    /// The failure row of a used-up limit, updated when its reset becomes known.
    pub limited: Option<OrchestrationV2TurnItem>,
    /// Turns of runs that ended without completing; their subagents wake nobody.
    pub unsuccessful: HashSet<String>,
    /// The latest steer Codex recorded: a suggestion answers it.
    pub recorded_steer: Option<Arc<TurnMessage>>,
}

pub(super) struct PendingRoot {
    pub input: Arc<TurnInput>,
    pub has_prompt: bool,
    /// A turn that starts before `turn/start` is sent is not the run's.
    pub start_sent: bool,
}

pub(super) struct Orphan {
    pub turn_id: String,
    pub waiters: Vec<oneshot::Sender<()>>,
    /// Interrupt it once Codex reports it started.
    pub interrupt_on_start: bool,
}

/// A run's terminal before it is published.
#[derive(Clone)]
pub(super) struct Terminal {
    pub terminal: TurnTerminal,
    pub scope: TurnScope,
    pub needs_quota_check: bool,
    /// The native turns of the run.
    pub run_turns: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Phase {
    /// Codex runs it.
    Active,
    /// It ended with commands or tools still running, whose results are still routed here.
    Settled,
    /// Finished, possibly still needed by a retry or Stop.
    Released,
    /// Only a child's later turn or question can refer to it.
    Parent,
}

/// What a child needs from its root, even if it starts again after the run has ended.
pub(super) struct Root {
    pub run_id: RunId,
    pub attempt_id: RunAttemptId,
    pub model_selection: ModelSelection,
    pub native_thread_id: Option<String>,
    pub run_ordinal: u64,
}

/// What a native turn belongs to and everything tracked while it runs.
pub(super) struct Turn {
    pub session: u64,
    pub native_thread_id: String,
    pub native_id: String,
    pub scope: TurnScope,
    pub root: Arc<Root>,
    /// Only the root can retry the prompt or carry its steers.
    pub input: Option<Arc<TurnInput>>,
    pub app_thread: Arc<OrchestrationV2AppThread>,
    pub provider_thread: OrchestrationV2ProviderThread,
    /// The native thread of the subagent this turn runs.
    pub subagent: Option<String>,
    pub phase: Phase,
    pub attempt_id: Option<RunAttemptId>,
    /// Earlier native turns of the same run: retries and goal continuations.
    pub run_turns: Vec<String>,
    /// The provider turn's ordinal on its thread.
    pub ordinal: u64,
    pub node_id: NodeId,
    pub node_started_at: Option<DateTimeUtc>,
    pub started_at: DateTimeUtc,
    /// Codex reported that it started; before that it cannot be interrupted.
    pub started: bool,
    pub positions: ItemPositions,
    /// Codex was told to stop it.
    pub interrupting: bool,
    /// It ended otherwise than completed: what is still open ends the same way.
    pub unsuccessful: bool,
    pub context_usage: Option<OrchestrationV2ProviderTurnTokenUsage>,
    /// How many usage updates the turn has had.
    pub usage_updates: u64,
    pub hook_stop_reason: Option<String>,
    /// The prompt has not appeared in Codex's history yet.
    pub prompt_pending: bool,
    /// The steers of the prompt were reported as read.
    pub carried_steers_recorded: bool,
    /// Steers Codex has not recorded yet, by message id.
    pub steers: IndexMap<String, Arc<TurnMessage>>,
    /// The model Codex rerouted this turn to.
    pub rerouted_model: Option<String>,
    /// The service tier a steer or a change of options applied.
    pub service_tier: Option<String>,
    pub failure: Option<NativeFailure>,
    pub retry: Option<Retry>,
    pub attempts: Attempts,
    /// The model produced output since a late interrupt was retried.
    pub output_after_late_interrupt: bool,
    /// How many retry episodes recovered; each later one gets its own row.
    pub recovered: Option<u32>,
    /// When a retry that never ends fails the turn.
    pub watchdog: Option<Instant>,
    /// When the empty continuation of a failed turn starts.
    pub backoff: Option<Instant>,
    /// When Codex said the turn that is being retried ended.
    pub failed_at: Option<DateTimeUtc>,
    /// Stop calls waiting for the turn to end.
    pub waiters: Vec<oneshot::Sender<()>>,
    /// Stop calls waiting for Codex to report that it started.
    pub start_waiters: Vec<oneshot::Sender<()>>,
    pub work: Work,
    pub text: Text,
}

/// The items of a turn that are still open.
#[derive(Default)]
pub(super) struct Work {
    pub web_searches: IndexMap<String, Value>,
    pub file_changes: IndexMap<String, Value>,
    /// Paths and kinds of a change, which approval requests do not say.
    pub file_change_kinds: HashMap<String, Vec<(String, Value)>>,
    pub commands: IndexMap<String, Command>,
    pub awaited: Option<Awaited>,
    /// Dynamic and MCP tool calls without a result.
    pub tools: IndexMap<String, Value>,
    /// Processes of commands that ended with a turn Stop is still settling; Stop ends them.
    pub stop_processes: Vec<String>,
    /// Commands of a thread that closed; their late results are dropped.
    pub closed_commands: HashSet<String>,
    /// Commands whose shell was gone after the turn: a late result is still routed.
    pub unknown_commands: HashSet<String>,
    /// Commands whose result already asked for a new turn.
    pub offered: HashSet<String>,
    pub auto_review_denials: HashMap<String, String>,
    /// Running compactions and the context size before each.
    pub compactions: IndexMap<String, Option<(u64, u64)>>,
    pub plan_ids: HashMap<String, PlanId>,
    pub images: Images,
}

/// A command that has not completed.
#[derive(Debug, Clone)]
pub(super) struct Command {
    pub command: String,
    pub output: Option<String>,
    pub process_id: Option<String>,
}

/// The command Codex waits for: the last it started or looked at, with no other tool since.
pub(super) struct Awaited {
    pub command: String,
    /// Since when it writes nothing; `None` while the user is asked something.
    pub quiet_since: Option<Instant>,
}

pub(super) fn quiet_key(command: &str) -> String {
    format!("quiet:{command}")
}

/// The streamed text of a turn.
pub(super) struct Text {
    pub phases: HashMap<String, OrchestrationV2TurnItemAssistantMessagePhase>,
    pub async_ids: HashSet<String>,
    /// The latest reply that showed text; unfinished earlier ones are dropped.
    pub latest_reply: Option<String>,
    /// Replies that may be the final answer and have not completed.
    pub final_answers: IndexSet<String>,
    pub completed_finals: HashSet<String>,
    pub answers: TextBuffer,
    pub reasoning: TextBuffer,
    pub plans: TextBuffer,
    /// Buffer key of a piece of reasoning to its item.
    pub reasoning_parts: IndexMap<String, ReasoningPart>,
}

#[derive(Debug, Clone)]
pub(super) struct ReasoningPart {
    pub item_id: String,
    pub summary: bool,
    pub index: u64,
}

impl Default for Text {
    fn default() -> Self {
        Self {
            phases: HashMap::new(),
            async_ids: HashSet::new(),
            latest_reply: None,
            final_answers: IndexSet::new(),
            completed_finals: HashSet::new(),
            answers: TextBuffer::new(DELTA_FLUSH),
            reasoning: TextBuffer::new(DELTA_FLUSH),
            plans: TextBuffer::new(PLAN_FLUSH),
            reasoning_parts: IndexMap::new(),
        }
    }
}

impl Turn {
    pub(super) fn for_root(
        session: u64,
        native_thread_id: String,
        native_id: String,
        scope: TurnScope,
        input: Arc<TurnInput>,
        started_at: DateTimeUtc,
    ) -> Self {
        let mut turn = Self::new(
            session,
            native_thread_id,
            native_id,
            scope,
            Arc::new(Root {
                run_id: input.run_id.clone(),
                attempt_id: input.attempt_id.clone(),
                model_selection: input.model_selection.clone(),
                native_thread_id: input
                    .provider_thread
                    .native_thread_ref
                    .as_ref()
                    .and_then(|native| native.native_id.clone()),
                run_ordinal: input.run_ordinal,
            }),
            Arc::new((*input.app_thread).clone()),
            (*input.provider_thread).clone(),
            input.provider_turn_ordinal,
            input.root_node_id.clone(),
            started_at,
        );
        turn.attempt_id = Some(input.attempt_id.clone());
        turn.input = Some(input);
        turn
    }

    /// A turn at its start, with nothing seen yet.
    #[allow(
        clippy::too_many_arguments,
        reason = "each names what the turn belongs to"
    )]
    pub(super) fn new(
        session: u64,
        native_thread_id: String,
        native_id: String,
        scope: TurnScope,
        root: Arc<Root>,
        app_thread: Arc<OrchestrationV2AppThread>,
        provider_thread: OrchestrationV2ProviderThread,
        ordinal: u64,
        node_id: NodeId,
        started_at: DateTimeUtc,
    ) -> Self {
        Self {
            session,
            native_thread_id,
            native_id,
            scope,
            root,
            input: None,
            app_thread,
            provider_thread,
            subagent: None,
            phase: Phase::Active,
            attempt_id: None,
            run_turns: Vec::new(),
            ordinal,
            node_id,
            node_started_at: Some(started_at),
            started_at,
            started: true,
            positions: ItemPositions::new(ordinal),
            interrupting: false,
            unsuccessful: false,
            context_usage: None,
            usage_updates: 0,
            hook_stop_reason: None,
            prompt_pending: false,
            carried_steers_recorded: false,
            steers: IndexMap::new(),
            rerouted_model: None,
            service_tier: None,
            failure: None,
            retry: None,
            attempts: Attempts::default(),
            output_after_late_interrupt: false,
            recovered: None,
            watchdog: None,
            backoff: None,
            failed_at: None,
            waiters: Vec::new(),
            start_waiters: Vec::new(),
            work: Work::default(),
            text: Text::default(),
        }
    }

    pub(super) fn is_active(&self) -> bool {
        self.phase == Phase::Active
    }

    /// Whether item notifications still belong to it.
    pub(super) fn is_routable(&self) -> bool {
        matches!(self.phase, Phase::Active | Phase::Settled)
    }

    /// Whether it is this provider turn or a later one of the same run.
    pub(super) fn continues(&self, provider_turn_id: &ProviderTurnId) -> bool {
        self.scope.provider_turn_id == *provider_turn_id
            || self
                .run_turns
                .iter()
                .any(|turn| ids::provider_turn(&self.scope.driver, turn) == *provider_turn_id)
    }

    pub(super) fn next_deadline(&self) -> Option<Instant> {
        if !self.is_routable() {
            return None;
        }
        [
            self.text_deadline(),
            self.quiet_deadline(),
            self.watchdog,
            self.backoff,
        ]
        .into_iter()
        .flatten()
        .min()
    }

    /// Codex waits for `command` from now on, if it did not before.
    pub(super) fn awaits(&mut self, command: &str) {
        let awaited = self.work.awaited.as_ref();
        if awaited.is_some_and(|awaited| awaited.command == command) {
            return;
        }
        // The chat says it once for each command.
        let told = self.positions.existing(&quiet_key(command)).is_some();
        self.work.awaited = (!told).then(|| Awaited {
            command: command.to_owned(),
            quiet_since: Some(Instant::now()),
        });
    }

    /// When the chat says that the command Codex waits for writes nothing.
    pub(super) fn quiet_deadline(&self) -> Option<Instant> {
        let awaited = self.work.awaited.as_ref().filter(|_| self.is_active())?;
        awaited.quiet_since.map(|since| since + QUIET)
    }

    /// The provider turn record as it is now.
    pub(super) fn record(&self, status: TurnStatus) -> OrchestrationV2ProviderTurn {
        OrchestrationV2ProviderTurn {
            id: self.scope.provider_turn_id.clone(),
            provider_thread_id: self.scope.provider_thread_id.clone(),
            node_id: self.node_id.clone(),
            run_attempt_id: self.attempt_id.clone(),
            native_turn_ref: Some(strong_ref(&self.scope.driver, &self.native_id)),
            ordinal: self.ordinal,
            status,
            started_at: Some(self.started_at),
            completed_at: None,
            token_usage: self.context_usage.clone(),
            turn_token_usage: None,
            model: None,
            prompt_dropped: None,
        }
    }

    pub(super) fn record_update(&self, turn: OrchestrationV2ProviderTurn) -> Update {
        Update::ProviderTurnUpdated {
            driver: self.scope.driver.clone(),
            thread_id: Some(self.scope.thread_id.clone()),
            provider_turn: Box::new(turn),
            retained_runtime_request_ids: None,
        }
    }

    /// The key of the turn's failure row, whose ordinal is reserved with it.
    pub(super) fn failure_key(&self) -> String {
        let key = format!("terminal-failure:{}", self.scope.provider_turn_id.as_str());
        match self.recovered {
            Some(recovered) => format!("{key}:{recovered}"),
            None => key,
        }
    }
}

/// How a turn ended.
pub(super) struct Finish {
    pub status: TurnStatus,
    pub completed_at: DateTimeUtc,
    pub prompt_dropped: bool,
    pub failure_message: Option<String>,
    pub failure_info: Option<Value>,
    /// Another native turn continues the run.
    pub continue_run: bool,
    /// The agent messages the completed turn lists.
    pub reported: HashSet<String>,
}

impl Finish {
    pub(super) fn new(status: TurnStatus, completed_at: DateTimeUtc) -> Self {
        Self {
            status,
            completed_at,
            prompt_dropped: false,
            failure_message: None,
            failure_info: None,
            continue_run: false,
            reported: HashSet::new(),
        }
    }
}

pub(super) fn item_status(status: TurnStatus) -> Status {
    match status {
        TurnStatus::Completed => Status::Completed,
        TurnStatus::Failed => Status::Failed,
        TurnStatus::Interrupted => Status::Interrupted,
        TurnStatus::Cancelled => Status::Cancelled,
        _ => Status::Running,
    }
}

impl State {
    /// The turn a run's provider turn id stands for now: the latest of its run.
    pub(super) fn latest_turn(
        &self,
        token: u64,
        provider_turn_id: &ProviderTurnId,
    ) -> Option<&Turn> {
        self.turns
            .values()
            .filter(|turn| turn.session == token && turn.continues(provider_turn_id))
            .max_by_key(|turn| (turn.run_turns.len(), turn.is_active()))
    }

    /// Makes the run's pending turn the native turn `turn_id`.
    pub(super) fn register_root_turn(
        &mut self,
        token: u64,
        turn_id: &str,
        started_at: DateTimeUtc,
        started: bool,
    ) {
        if self.turns.contains_key(turn_id) {
            return;
        }
        let driver = self.shared.driver.clone();
        let Some(session) = self.sessions.get_mut(&token) else {
            return;
        };
        let Some(pending) = session.turns.pending.take() else {
            return;
        };
        let input = pending.input;
        let provider_turn_id = ids::provider_turn(&driver, turn_id);
        let scope = TurnScope {
            driver,
            thread_id: input.app_thread.id.clone(),
            run_id: Some(input.run_id.clone()),
            provider_thread_id: input.provider_thread.id.clone(),
            provider_turn_id,
            parent_node_id: input.root_node_id.clone(),
            root_node_id: input.root_node_id.clone(),
        };
        let mut turn = Turn::for_root(
            token,
            session.native_id.clone(),
            turn_id.to_owned(),
            scope,
            Arc::clone(&input),
            started_at,
        );
        turn.prompt_pending = pending.has_prompt;
        turn.started = started;
        let mut interrupt = false;
        if let Some(continuation) = session.turns.continuation.take() {
            interrupt = continuation.interrupt_next;
            turn.interrupting |= interrupt;
            continuation.apply(&mut turn, self.shared.env.clock.now());
        }
        session.turns.limited = None;
        session.provider_thread = (*input.provider_thread).clone();
        let had_servers = !std::mem::take(&mut session.starting_servers).is_empty();
        let running = turn.record(TurnStatus::Running);
        let update = turn.record_update(running);
        let native_thread_id = turn.native_thread_id.clone();
        self.usage
            .entry(native_thread_id.clone())
            .or_default()
            .begin(turn_id);
        self.turns.insert(turn_id.to_owned(), turn);
        if interrupt {
            self.interrupt_orphan(&native_thread_id, turn_id);
        }
        if had_servers {
            self.report_startup_phase(token);
        }
        self.emit(token, update);
        self.emit_goal_update(token, false);
    }

    /// Ends a turn: writes what is still open, its records and, for the run's own turn, the
    /// terminal.
    pub(super) fn finalize_turn(&mut self, turn_id: &str, finish: Finish) {
        let Some(mut turn) = self.turns.remove(turn_id) else {
            return;
        };
        if !turn.is_active() {
            self.turns.insert(turn_id.to_owned(), turn);
            return;
        }
        let token = turn.session;
        let now = self.now();
        let ids_source = self.shared.env.ids.clone();
        let completed = finish.status == TurnStatus::Completed;
        let failed = finish.status == TurnStatus::Failed;
        let mut updates = Vec::new();
        turn.work.file_change_kinds.clear();
        turn.watchdog = None;
        turn.backoff = None;
        let retry = turn.retry.take();
        if let Some(retry) = &retry
            && !finish.continue_run
            && (retry.scope.is_some() || !failed || turn.subagent.is_some())
        {
            let status = if failed && retry.scope.is_some() {
                Status::Interrupted
            } else {
                item_status(finish.status)
            };
            updates.push(retry.row(&turn.scope, status, finish.completed_at));
        }
        if !completed && !finish.continue_run {
            turn.unsuccessful = true;
            for earlier in &turn.run_turns {
                if let Some(earlier) = self.turns.get_mut(earlier) {
                    earlier.unsuccessful = true;
                }
            }
        }
        updates.extend(turn.end_text(&finish.reported, ids_source.as_ref(), now));
        let compactions: Vec<String> = turn.work.compactions.keys().cloned().collect();
        for item_id in compactions {
            updates.push(turn.compaction(
                &item_id,
                item_status(finish.status),
                finish.completed_at,
            ));
        }
        updates.extend(turn.project_images(now));
        if completed {
            let pending = !turn.work.images.running.is_empty();
            updates.extend(turn.image_work(pending));
        } else {
            updates.extend(turn.end_images(now));
        }
        let holds_for_goal = turn.subagent.is_none()
            && completed
            && self
                .sessions
                .get(&token)
                .is_some_and(|session| session.turns.goals.holds_runs());
        // The model Codex says it ran the turn on; after a reroute only the reroute names it.
        let executed = turn.rerouted_model.clone().or_else(|| {
            (!self.subagents.rerouted.contains(&turn.native_thread_id))
                .then(|| self.subagents.model_of(&turn.native_thread_id))
                .flatten()
                .map(str::to_owned)
        });
        let usage = self
            .usage
            .entry(turn.native_thread_id.clone())
            .or_default()
            .complete(turn_id, completed, executed.as_deref());
        let mut record = turn.record(finish.status);
        record.token_usage = None;
        record.completed_at = Some(finish.completed_at);
        record.turn_token_usage = Some(usage);
        record.model = executed;
        record.prompt_dropped = finish.prompt_dropped.then(Default::default);
        if !holds_for_goal {
            updates.push(turn.record_update(record.clone()));
        }
        self.emit_all(token, updates);
        if turn.subagent.is_some() {
            self.subagent_turn_finished(&turn, finish.status, finish.completed_at);
        }
        let mut updates = Vec::new();
        if matches!(finish.status, TurnStatus::Interrupted | TurnStatus::Failed) {
            let status = item_status(finish.status);
            updates.extend(turn.end_commands(status, finish.completed_at, None));
            if turn.interrupting {
                let processes = turn.work.commands.values();
                turn.work
                    .stop_processes
                    .extend(processes.filter_map(|command| command.process_id.clone()));
            }
            turn.work.commands.clear();
        }
        // A completed turn does not show whether an unfinished search succeeded.
        let unfinished = match finish.status {
            TurnStatus::Interrupted => Status::Interrupted,
            TurnStatus::Failed => Status::Failed,
            _ => Status::Cancelled,
        };
        updates.extend(turn.end_searches_and_changes(unfinished, finish.completed_at));
        updates.extend(turn.end_tools(
            unfinished,
            finish.completed_at,
            matches!(finish.status, TurnStatus::Interrupted | TurnStatus::Failed),
        ));
        self.emit_all(token, updates);
        let root = turn.subagent.is_none() && !finish.continue_run;
        let prepared = root.then(|| self.make_terminal(&mut turn, &finish, retry.as_ref()));
        for waiter in turn.waiters.drain(..) {
            // The Stop that waited may be gone.
            let _ = waiter.send(());
        }
        let native_thread_id = turn.native_thread_id.clone();
        let interrupting = turn.interrupting;
        let retain = completed && turn.has_background_work();
        let running_commands = !turn.work.commands.is_empty();
        turn.phase = if retain {
            Phase::Settled
        } else {
            Phase::Released
        };
        if !retain && !interrupting {
            turn.work.commands.clear();
            turn.work.tools.clear();
        }
        let sample = turn
            .input
            .as_ref()
            .filter(|_| root && completed && !holds_for_goal)
            .map(|input| {
                let tier = turn
                    .service_tier
                    .clone()
                    .or_else(|| super::records::service_tier(&input.model_selection));
                (Arc::clone(input), tier)
            });
        self.turns.insert(turn_id.to_owned(), turn);
        if let Some(terminal) = prepared {
            self.emit_or_defer(turn_id, terminal, holds_for_goal.then_some(record));
        }
        if retain {
            self.release_if_idle(turn_id);
            if running_commands {
                self.settle_exited_commands(&native_thread_id, turn_id);
            }
        }
        if let Some((input, tier)) = sample {
            self.sample_suggestion(token, &native_thread_id, turn_id, input, tier);
        }
        self.flush_deferred(token);
        self.drop_released(token);
    }

    /// Forgets finished turns nothing hangs from any more.
    pub(super) fn drop_released(&mut self, token: u64) {
        let mut in_run: HashSet<String> = self
            .turns
            .values()
            .filter(|turn| turn.session == token && turn.is_routable())
            .flat_map(|turn| turn.run_turns.iter().cloned())
            .collect();
        // A retry that has not started yet goes on from the failed turn.
        if let Some(continuation) = self
            .sessions
            .get(&token)
            .and_then(|session| session.turns.continuation.as_ref())
        {
            in_run.extend(continuation.run_turns.iter().cloned());
            in_run.insert(continuation.turn_id.clone());
        }
        let parents = self.subagents.parents(token);
        self.turns.retain(|id, turn| {
            if turn.session != token
                || turn.is_routable()
                || in_run.contains(id)
                // A Stop that is still settling ends these.
                || !turn.work.stop_processes.is_empty()
            {
                return true;
            }
            if !parents.contains(id.as_str()) {
                return false;
            }
            // A late question still belongs to this turn and needs its item positions.
            if turn.phase == Phase::Parent {
                return true;
            }
            turn.phase = Phase::Parent;
            turn.input = None;
            turn.work = Work::default();
            turn.text = Text::default();
            turn.steers = IndexMap::new();
            turn.context_usage = None;
            turn.failure = None;
            true
        });
    }

    /// The run's terminal for a turn that ends it.
    pub(super) fn make_terminal(
        &mut self,
        turn: &mut Turn,
        finish: &Finish,
        retry: Option<&Retry>,
    ) -> Terminal {
        let status = match finish.status {
            TurnStatus::Completed => TerminalStatus::Completed,
            TurnStatus::Failed => TerminalStatus::Failed,
            TurnStatus::Cancelled => TerminalStatus::Cancelled,
            _ => TerminalStatus::Interrupted,
        };
        let mut event = terminal(&turn.scope, turn.root.run_ordinal, status, None);
        let mut needs_quota_check = false;
        if status == TerminalStatus::Failed {
            let failure = super::retry::terminal_failure(turn, finish, retry);
            needs_quota_check = turn.failure.as_ref().is_some_and(|f| f.needs_quota_check);
            let key = turn.failure_key();
            let now = self.now();
            event.failure_item_ordinal = Some(turn.positions.get(&key, now).ordinal);
            event.failure_item_id = turn
                .recovered
                .map(|_| ids::turn_item_from_provider_item(&turn.scope.driver, &key));
            event.rate_limited = (failure.http_status == Some(429)).then_some(true);
            let mut value = failure.failure;
            if value.class == Class::UsageLimit {
                value.reset_at = Some(super::errors::reset_at(
                    &value,
                    &self.rate_limits,
                    Some(finish.completed_at),
                    None,
                ));
            }
            event.failure = Some(Box::new(value));
            event.retry = retry.map(|retry| Box::new(retry.retry.clone()));
            event.retry_started_at = retry.map(|retry| retry.started_at);
        } else {
            event.prompt_dropped = finish.prompt_dropped.then_some(true);
            event.reason.clone_from(&turn.hook_stop_reason);
        }
        let mut run_turns = turn.run_turns.clone();
        run_turns.push(turn.native_id.clone());
        Terminal {
            terminal: event,
            scope: turn.scope.clone(),
            needs_quota_check,
            run_turns,
        }
    }

    /// Whether subagents of this run still work.
    fn has_active_descendants(&self, run_turns: &[String]) -> bool {
        self.turns.values().any(|candidate| {
            candidate.is_active()
                && candidate.subagent.is_some()
                && run_turns
                    .iter()
                    .any(|ancestor| self.is_descendant(&candidate.native_id, ancestor))
        })
    }

    /// Whether `turn_id` runs a subagent started under `ancestor`, at any depth.
    pub(super) fn is_descendant(&self, turn_id: &str, ancestor: &str) -> bool {
        let mut current = turn_id;
        // Each step goes to an earlier turn; the bound only guards against a cycle.
        for _ in 0..32 {
            let Some(parent) = self
                .turns
                .get(current)
                .and_then(|turn| turn.subagent.as_deref())
                .and_then(|thread| self.subagents.parent_turn(thread))
            else {
                return false;
            };
            if parent == ancestor {
                return true;
            }
            current = parent;
        }
        false
    }

    fn emit_or_defer(
        &mut self,
        turn_id: &str,
        mut terminal: Terminal,
        goal_turn: Option<OrchestrationV2ProviderTurn>,
    ) {
        let Some(token) = self.turns.get(turn_id).map(|turn| turn.session) else {
            return;
        };
        let active = self.has_active_descendants(&terminal.run_turns);
        let status = terminal.terminal.status;
        // A failed root leaves its subagents working and settles without them. An interrupted
        // one waits, because Stop interrupts the whole lineage.
        if status == TerminalStatus::Failed && active {
            terminal.terminal.child_turns_continue = Some(true);
            self.emit_root_terminal(token, terminal);
        } else if status != TerminalStatus::Completed && active {
            if let Some(session) = self.sessions.get_mut(&token) {
                session.turns.deferred.push((turn_id.to_owned(), terminal));
            }
        } else if let Some(goal_turn) = goal_turn
            && status == TerminalStatus::Completed
        {
            self.hold_for_goal(token, turn_id, terminal, goal_turn);
        } else {
            self.emit_root_terminal(token, terminal);
        }
    }

    fn flush_deferred(&mut self, token: u64) {
        let Some(session) = self.sessions.get_mut(&token) else {
            return;
        };
        let deferred = std::mem::take(&mut session.turns.deferred);
        let (waiting, ready): (Vec<_>, Vec<_>) = deferred
            .into_iter()
            .partition(|(_, terminal)| self.has_active_descendants(&terminal.run_turns));
        if let Some(session) = self.sessions.get_mut(&token) {
            session.turns.deferred = waiting;
        }
        for (_, terminal) in ready {
            self.emit_root_terminal(token, terminal);
        }
    }

    /// Publishes a run's terminal, first reading the account's limits when the reset of a
    /// used-up one is unknown.
    pub(super) fn emit_root_terminal(&mut self, token: u64, terminal: Terminal) {
        let awaits_reset = terminal.terminal.failure.as_deref().is_some_and(|failure| {
            if terminal.needs_quota_check {
                super::errors::limit(&self.rate_limits, Some(self.now()))
                    .flatten()
                    .is_none()
            } else {
                failure.class == Class::UsageLimit
                    && failure.reset_at.as_ref().is_none_or(Option::is_none)
                    && super::errors::reset_at(failure, &self.rate_limits, None, None).is_none()
            }
        });
        if let Some(session) = self.sessions.get_mut(&token) {
            session.turns.unsuccessful.extend(
                (terminal.terminal.status != TerminalStatus::Completed)
                    .then(|| terminal.run_turns.clone())
                    .into_iter()
                    .flatten(),
            );
            session.provider_thread.status = ThreadStatus::Idle;
        }
        if !awaits_reset {
            self.publish_terminal(token, terminal);
            return;
        }
        let codex = self.codex.clone();
        let sent = self.rate_limits.clone();
        self.spawn(async move {
            let read = tokio::time::timeout(
                Duration::from_secs(10),
                codex.request("account/rateLimits/read", Value::Null),
            )
            .await;
            Box::new(move |state: &mut State| {
                match read {
                    // A notification that landed during the read is newer than it.
                    Ok(Ok(response)) if state.rate_limits == sent => {
                        let read = response
                            .get("rateLimitsByLimitId")
                            .and_then(|limits| limits.get("codex"))
                            .filter(|limit| !limit.is_null())
                            .unwrap_or(&response["rateLimits"]);
                        vanish_codex::merge_rate_limits(&mut state.rate_limits, read);
                    }
                    Ok(Ok(_)) => {}
                    Ok(Err(error)) => tracing::warn!(%error, "no usage limit reset"),
                    Err(_) => tracing::warn!("reading the usage limit reset timed out"),
                }
                state.publish_terminal(token, terminal);
            }) as Job
        });
    }

    fn publish_terminal(&mut self, token: u64, pending: Terminal) {
        let Terminal {
            mut terminal,
            scope,
            needs_quota_check,
            ..
        } = pending;
        let now = self.now();
        if let Some(failure) = terminal.failure.as_deref_mut() {
            if needs_quota_check {
                match super::errors::limit(&self.rate_limits, Some(now)) {
                    Some(reset_at) => {
                        failure.class = Class::UsageLimit;
                        failure.reset_at = Some(reset_at);
                    }
                    None => {
                        failure.class = Class::ProviderError;
                        failure.message = format!(
                            "The provider rate-limited the request and the retry timed out.\n{}",
                            failure.message
                        );
                        failure.retryable = Some(false);
                        failure.reset_at = None;
                    }
                }
            } else if failure.class == Class::UsageLimit
                && failure.reset_at.as_ref().is_none_or(Option::is_none)
            {
                failure.reset_at = Some(super::errors::reset_at(
                    failure,
                    &self.rate_limits,
                    None,
                    None,
                ));
            }
        }
        let limited = terminal
            .failure
            .as_deref()
            .filter(|failure| failure.class == Class::UsageLimit)
            .zip(terminal.failure_item_ordinal)
            .map(|(failure, ordinal)| {
                scope.error_item(
                    ErrorItem {
                        id: terminal.failure_item_id.clone(),
                        ordinal,
                        failure: failure.clone(),
                        retry: None,
                        status: Status::Failed,
                        started_at: now,
                    },
                    now,
                )
            });
        self.emit(token, Update::TurnTerminal(Box::new(terminal)));
        if let Some(session) = self.sessions.get_mut(&token)
            && limited.is_some()
        {
            session.turns.limited = limited;
        }
    }

    pub(super) fn subagent_turn_node(
        &self,
        turn: &Turn,
        status: Status,
        completed_at: Option<DateTimeUtc>,
        now: DateTimeUtc,
    ) -> OrchestrationV2ExecutionNode {
        let mut node = turn.scope.node(
            turn.node_id.clone(),
            NodeKind::RootTurn,
            status,
            None,
            turn.node_started_at.unwrap_or(now),
            now,
        );
        node.parent_node_id = None;
        node.completed_at = completed_at;
        node
    }
}
