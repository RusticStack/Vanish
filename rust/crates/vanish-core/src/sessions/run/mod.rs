//! One turn's run: which of the session's updates it takes, how they are stored, and when it is
//! done (`RunExecutionService`). The session's task drives it, one update at a time.

mod finalize;
mod route;
mod streaming;
mod track;

pub(super) use self::route::item_status;
pub(super) use self::track::end_item;

pub(super) fn item_started(item: &OrchestrationV2TurnItem) -> DateTimeUtc {
    route::every_item!(item, item => item.started_at.unwrap_or(item.updated_at))
}

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use tokio::time::Instant;
use vanish_contracts::{
    DateTimeUtc, OrchestrationV2ContextHandoff, OrchestrationV2ProviderFailureClass,
    OrchestrationV2ProviderThread, OrchestrationV2ProviderTurn, OrchestrationV2ProviderTurnStatus,
    OrchestrationV2RunStatus, OrchestrationV2SubagentOrigin, OrchestrationV2TurnItem,
    OrchestrationV2TurnItemStatus, ProviderDriverKind, ProviderInstanceId, ProviderSessionId,
    ProviderTurnId, ServerProviderAuth, ThreadId, TurnItemId,
};
use vanish_git::driver::GitDriver;

use serde_json::Value;

use self::finalize::{Ending, Ref};
use self::route::{Identity, Routing, can_run_in_background};
use self::streaming::{Offer, StreamingFilter, UsageCheckpoints};
use self::track::{OpenSubagents, Tracked};
use super::batch::{Batcher, Lane, Priority, is_snapshot};
use super::bridge::{self, Failure};
use super::ingest::Ingest;
use super::shared::Account;
use crate::effects::Launches;
use crate::effects::launches::{Observation, TimedRetries};
use crate::model::{
    DomainEvent, Error, IngestInput, ProviderSession, ProviderThreadOwner, RunCurrent, StoredEvent,
    TerminalStatus, ThreadDisposition, TurnInput, TurnTerminal, Update,
};
use crate::store::{ItemPlacement, Store, Tx, reads};

/// How long a run waits for an answer of its session.
const PROBE_TIMEOUT: Duration = Duration::from_secs(1);
const INTERRUPT_TIMEOUT: Duration = Duration::from_secs(15);
const RETRY_FIRST: Duration = Duration::from_secs(1);
const RETRY_MAX: Duration = Duration::from_secs(30);
/// The rate limit flag and retried model of an update that reports an error item.
fn error_item(update: &Update) -> Option<(Option<bool>, Option<&str>)> {
    match update {
        Update::TurnItemUpdated {
            turn_item,
            rate_limited,
            retry_model,
            ..
        } if matches!(turn_item.as_ref(), OrchestrationV2TurnItem::Error(_)) => {
            Some((*rate_limited, retry_model.as_deref()))
        }
        _ => None,
    }
}

/// Whether the update ends work at a usage limit. An agent's own children report theirs as an
/// error item with the model it was tried on, and no end of a turn follows.
fn reached_limit(update: &Update) -> bool {
    let failure = match update {
        Update::TurnTerminal(terminal) if terminal.status == TerminalStatus::Failed => {
            terminal.failure.as_deref()
        }
        Update::TurnItemUpdated {
            turn_item,
            retry_model: Some(_),
            ..
        } => match turn_item.as_ref() {
            OrchestrationV2TurnItem::Error(item)
                if item.status == OrchestrationV2TurnItemStatus::Failed =>
            {
                Some(&item.failure)
            }
            _ => None,
        },
        _ => None,
    };
    failure.is_some_and(|failure| failure.class == OrchestrationV2ProviderFailureClass::UsageLimit)
}

const NO_TERMINAL: &str = "Provider event stream ended without a root terminal.";

/// What runs are written with.
#[derive(Clone)]
pub(super) struct Deps {
    pub store: Store,
    pub ingest: Ingest,
    pub batcher: Arc<Batcher>,
    pub git: Arc<OnceLock<GitDriver>>,
    pub launches: Arc<OnceLock<Arc<Launches>>>,
}

/// What a run is told to do with its turn.
pub(super) enum Flow {
    Continue,
    /// Everything the run waits for has settled.
    Done,
    /// The turn started after its run was stopped.
    Interrupt(ProviderTurnId),
}

/// Why a run cannot go on.
#[derive(Debug, Clone)]
pub(super) struct Lost {
    pub message: String,
    /// The provider's runtime is gone, with everything it ran.
    pub runtime_lost: bool,
    /// The thread whose detach closed the session.
    pub detached_thread: Option<ThreadId>,
}

impl Lost {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            runtime_lost: false,
            detached_thread: None,
        }
    }

    /// The stream ended and nothing said why.
    pub fn stream_ended() -> Self {
        Self::new(NO_TERMINAL)
    }
}

pub(super) struct Run {
    deps: Deps,
    session: Arc<dyn ProviderSession>,
    account: Account,
    session_id: ProviderSessionId,
    instance_id: ProviderInstanceId,
    /// The model of the turn, for reports to the launch queue.
    model: String,
    timed_retries: TimedRetries,
    reference: Ref,
    run_ordinal: u64,
    /// The provider turn id a turn that never started fails under.
    unstarted_turn_id: ProviderTurnId,
    provider_thread: Box<OrchestrationV2ProviderThread>,
    routing: Routing,
    tracked: Tracked,
    filter: StreamingFilter,
    usage: UsageCheckpoints,
    lane: Lane,
    latest_root_turn: Option<Box<OrchestrationV2ProviderTurn>>,
    terminal: Option<Box<TurnTerminal>>,
    finalized: bool,
    /// A newer run owns the provider thread.
    owner_lost: bool,
    ownership_checked: bool,
    latest_item_ordinal: u64,
    /// Held streaming items that already have a position.
    reserved: HashSet<TurnItemId>,
    inline_handoffs: Vec<OrchestrationV2ContextHandoff>,
}

/// What the run reads before its turn starts.
struct Loaded {
    worktree_path: Option<String>,
    delegated: bool,
    mode: vanish_contracts::ResponseStreamingMode,
    related_threads: Vec<ThreadId>,
    related_provider_threads: Vec<vanish_contracts::ProviderThreadId>,
    inherited: HashMap<TurnItemId, vanish_contracts::RunId>,
}

impl Run {
    /// The run of `turn`, or `None` when it has moved on and nothing should start.
    pub async fn open(
        deps: Deps,
        settings: Arc<vanish_contracts::ServerSettings>,
        session: Arc<dyn ProviderSession>,
        account: Account,
        session_id: ProviderSessionId,
        turn: &TurnInput,
        inline_handoffs: Vec<OrchestrationV2ContextHandoff>,
    ) -> Result<Option<Self>, Error> {
        let thread_id = turn.app_thread.id.clone();
        let project_id = turn.app_thread.project_id.clone();
        let mode = settings
            .project_settings_overrides
            .get(&project_id)
            .and_then(|overrides| overrides.response_streaming_mode)
            .unwrap_or(settings.response_streaming_mode);
        let (run_id, attempt_id, ordinal, provider_thread_id) = (
            turn.run_id.clone(),
            turn.attempt_id.clone(),
            turn.run_ordinal,
            turn.provider_thread.id.clone(),
        );
        let read_thread = thread_id.clone();
        let loaded = deps
            .store
            .read(move |conn| {
                let Some(run) = reads::run(conn, &run_id)? else {
                    return Ok(None);
                };
                if run.active_attempt_id.as_ref() != Some(&attempt_id)
                    || run.status != OrchestrationV2RunStatus::Running
                {
                    return Ok(None);
                }
                let thread = reads::thread(conn, &read_thread)?;
                let mut related_threads = Vec::new();
                let mut related_provider_threads = Vec::new();
                for subagent in reads::subagents(conn, &read_thread)? {
                    if subagent.origin == OrchestrationV2SubagentOrigin::ProviderNative
                        && subagent.status
                            == vanish_contracts::OrchestrationV2TurnItemStatus::Completed
                    {
                        related_threads.extend(subagent.child_thread_id);
                        related_provider_threads.extend(subagent.provider_thread_id);
                    }
                }
                // Background work a stopped or failed run left running goes on under this one.
                let mut inherited = HashMap::new();
                for item in reads::open_turn_items(conn, &read_thread)? {
                    let (_, item_run, _) = bridge::item_scope(&item);
                    let Some(item_run) = item_run.filter(|id| **id != run_id) else {
                        continue;
                    };
                    if !can_run_in_background(&item)
                        || item_provider_thread(&item) != Some(&provider_thread_id)
                    {
                        continue;
                    }
                    let broke_off = reads::run(conn, item_run)?.is_some_and(|earlier| {
                        earlier.ordinal < ordinal
                            && matches!(
                                earlier.status,
                                OrchestrationV2RunStatus::Interrupted
                                    | OrchestrationV2RunStatus::Failed
                                    | OrchestrationV2RunStatus::Cancelled
                            )
                    });
                    if broke_off {
                        inherited.insert(bridge::item_id(&item).clone(), item_run.clone());
                    }
                }
                Ok(Some(Loaded {
                    worktree_path: thread.as_ref().and_then(|t| t.worktree_path.clone()),
                    delegated: thread
                        .as_ref()
                        .is_some_and(|t| t.lineage.relationship_to_parent.is_some()),
                    mode,
                    related_threads,
                    related_provider_threads,
                    inherited,
                }))
            })
            .await?;
        let Some(loaded) = loaded else {
            return Ok(None);
        };
        let identity = Identity {
            thread_id: thread_id.clone(),
            run_id: turn.run_id.clone(),
            attempt_id: turn.attempt_id.clone(),
            provider_thread_id: turn.provider_thread.id.clone(),
        };
        let routing = Routing::new(
            identity,
            None,
            loaded.related_threads,
            loaded.related_provider_threads,
            loaded.inherited,
        );
        let lane = deps.batcher.lane(Some(Priority {
            thread_id: thread_id.clone(),
            delegated: loaded.delegated,
        }));
        let driver: ProviderDriverKind = turn.provider_thread.driver.clone();
        Ok(Some(Self {
            unstarted_turn_id: finalize::unstarted_turn_id(&driver, &turn.attempt_id),
            reference: Ref {
                thread_id,
                run_id: turn.run_id.clone(),
                attempt_id: turn.attempt_id.clone(),
                root_node_id: turn.root_node_id.clone(),
                provider_thread_id: turn.provider_thread.id.clone(),
                worktree_path: loaded.worktree_path,
            },
            instance_id: turn.model_selection.instance_id.clone(),
            model: turn.model_selection.model.clone(),
            timed_retries: TimedRetries::default(),
            run_ordinal: turn.run_ordinal,
            provider_thread: turn.provider_thread.clone(),
            routing,
            tracked: Tracked::default(),
            filter: StreamingFilter::new(loaded.mode),
            usage: UsageCheckpoints::default(),
            lane,
            latest_root_turn: None,
            terminal: None,
            finalized: false,
            owner_lost: false,
            ownership_checked: false,
            latest_item_ordinal: turn.provider_turn_ordinal * 100,
            reserved: HashSet::new(),
            inline_handoffs,
            deps,
            session,
            account,
            session_id,
        }))
    }

    pub fn run_id(&self) -> &vanish_contracts::RunId {
        &self.reference.run_id
    }

    pub fn ordinal(&self) -> u64 {
        self.run_ordinal
    }

    /// The root turn, while the provider has not ended it.
    pub fn running_turn(&self) -> Option<ProviderTurnId> {
        self.routing
            .root_provider_turn_id
            .clone()
            .filter(|_| !self.routing.root_turn_ended)
    }

    /// Whether the run is still driving a turn, rather than only following background work.
    pub fn root_turn_running(&self) -> bool {
        self.terminal.is_none()
    }

    pub async fn offer(&mut self, update: &Update) -> Result<Flow, Lost> {
        let moved = match update {
            Update::SubagentUpdated { subagent, .. } => subagent
                .child_thread_id
                .as_ref()
                .filter(|child| self.routing.owns_child_thread(child))
                .map(|child| (subagent, child)),
            _ => None,
        };
        if !self.routing.route(update) {
            if let Some((subagent, child)) = moved
                && !self.routing.owns_child_thread(child)
            {
                self.tracked.hand_off(subagent, &self.routing);
            }
            return self.progress().await;
        }
        let now = Instant::now();
        if let Update::TurnTerminal(terminal) = update {
            self.terminal = Some(terminal.clone());
            if let Some(usage) = self.usage.finish() {
                self.write(&usage).await?;
            }
        }
        let root_turn = match update {
            Update::ProviderTurnUpdated { provider_turn, .. }
                if provider_turn.run_attempt_id.as_ref() == Some(&self.reference.attempt_id)
                    && provider_turn.provider_thread_id == self.reference.provider_thread_id =>
            {
                Some(provider_turn)
            }
            _ => None,
        };
        if let Some(turn) = root_turn {
            self.latest_root_turn = Some(Box::new(turn.as_ref().clone()));
            let viewed = self.deps.batcher.is_viewed(&self.reference.thread_id);
            match self.usage.offer(update, turn, now, viewed) {
                Offer::Hold => return Ok(Flow::Continue),
                Offer::Write(flush) => {
                    if let Some(flush) = flush {
                        self.write(&flush).await?;
                    }
                }
            }
        }
        let delivered = self.filter.filter(update, now);
        let started = root_turn
            .filter(|turn| !is_ended(turn.status) && !self.ownership_checked)
            .map(|turn| turn.id.clone());
        let mut flow = Flow::Continue;
        let mut stored = 0;
        match (&delivered, started) {
            (Some(delivered), Some(turn_id)) => {
                self.ownership_checked = true;
                let (count, owned) = self.write_and_check(delivered).await?;
                stored = count;
                if !owned {
                    flow = Flow::Interrupt(turn_id);
                }
            }
            (Some(delivered), None) => stored = self.write(delivered).await?,
            (None, _) => self.reserve(update).await?,
        }
        self.follow(update, stored);
        if let Update::TurnTerminal(terminal) = update {
            self.finish_launch(terminal.status == TerminalStatus::Completed);
            self.finalize(terminal).await?;
        }
        self.tracked
            .observe(update, &self.routing, delivered.is_some());
        match flow {
            Flow::Continue => self.progress().await,
            flow => Ok(flow),
        }
    }

    fn follow(&mut self, update: &Update, stored: usize) {
        match update {
            Update::ProviderThreadUpdated {
                provider_thread,
                pending_background_work,
                ..
            } => {
                if provider_thread.id == self.reference.provider_thread_id {
                    if stored > 0 {
                        self.tracked.root_work = *pending_background_work == Some(true)
                            || !provider_thread.pending_background_tasks.is_empty();
                        *self.provider_thread = provider_thread.as_ref().clone();
                    }
                } else if *pending_background_work == Some(true) {
                    self.tracked.child_work.insert(provider_thread.id.clone());
                } else if *pending_background_work == Some(false) {
                    self.tracked.child_work.remove(&provider_thread.id);
                }
            }
            Update::TurnItemUpdated { turn_item, .. } => {
                if item_provider_turn(turn_item) == self.routing.root_provider_turn_id.as_ref() {
                    self.latest_item_ordinal =
                        self.latest_item_ordinal.max(item_ordinal(turn_item));
                }
            }
            Update::BackgroundWorkUpdated {
                provider_turn_id,
                pending,
                ..
            } => {
                if *pending {
                    self.tracked
                        .background_turns
                        .insert(provider_turn_id.clone());
                } else {
                    self.tracked.background_turns.remove(provider_turn_id);
                }
            }
            _ => {}
        }
    }

    async fn progress(&mut self) -> Result<Flow, Lost> {
        Ok(if self.done().await {
            Flow::Done
        } else {
            Flow::Continue
        })
    }

    /// Whether nothing the run waits for is left.
    async fn done(&self) -> bool {
        let Some(terminal) = &self.terminal else {
            return false;
        };
        let broke = terminal.status != TerminalStatus::Completed
            && !finalize::child_turns_continue(terminal);
        if broke {
            // A failed turn can leave background work running in a live provider process.
            return terminal.status != TerminalStatus::Failed
                || self.owner_lost
                || !self.pending_work().await;
        }
        if !self.tracked.turns_settled()
            || !self.tracked.background_items.is_empty()
            || !self.tracked.child_work.is_empty()
        {
            return false;
        }
        self.owner_lost || !self.pending_work().await
    }

    async fn pending_work(&self) -> bool {
        self.tracked.root_work
            || tokio::time::timeout(PROBE_TIMEOUT, self.session.has_pending_background_work())
                .await
                .unwrap_or(false)
    }

    /// When held text or usage is due.
    pub fn next_due(&self) -> Option<Instant> {
        let text = self.filter.next_due();
        let usage = self.usage.due();
        match (text, usage) {
            (Some(text), Some(usage)) => Some(text.min(usage)),
            (text, usage) => text.or(usage),
        }
    }

    pub async fn flush_due(&mut self) -> Result<Flow, Lost> {
        let now = Instant::now();
        let usage = if self.deps.batcher.is_viewed(&self.reference.thread_id) {
            self.usage.finish()
        } else {
            self.usage.take_due(now)
        };
        if let Some(usage) = usage {
            self.write(&usage).await?;
        }
        for update in self.filter.take_due(now) {
            // Settling the root run closed its messages; only children may still stream.
            if self.finalized
                && matches!(&update, Update::TurnItemUpdated { turn_item, .. }
                    if *bridge::item_scope(turn_item).0 == self.reference.thread_id)
            {
                continue;
            }
            // The held text's child may have been handed to another run since it arrived.
            if !self.routing.route(&update) {
                continue;
            }
            self.write(&update).await?;
            self.tracked.observe(&update, &self.routing, true);
        }
        self.progress().await
    }

    /// The thread was opened by a client: its held usage is due now.
    pub async fn viewed(&mut self) -> Result<(), Lost> {
        if let Some(usage) = self.usage.finish() {
            self.write(&usage).await?;
        }
        Ok(())
    }

    fn input(&self, update: &Update) -> IngestInput {
        let root_thread = matches!(update, Update::ProviderThreadUpdated { provider_thread, .. }
            if provider_thread.id == self.reference.provider_thread_id);
        let ended = self.terminal.is_some();
        IngestInput {
            provider_session_id: self.session_id.clone(),
            provider_instance_id: self.instance_id.clone(),
            command_id: None,
            thread_id: self.reference.thread_id.clone(),
            run_id: Some(self.reference.run_id.clone()),
            node_id: Some(self.reference.root_node_id.clone()),
            raw_event_id: None,
            update: update.clone(),
            write_if_run_current: (root_thread && !ended).then(|| RunCurrent {
                run_id: self.reference.run_id.clone(),
                active_attempt_id: self.reference.attempt_id.clone(),
                expected_status: OrchestrationV2RunStatus::Running,
            }),
            write_if_provider_thread_owner: (root_thread && ended).then(|| ProviderThreadOwner {
                provider_thread_id: self.reference.provider_thread_id.clone(),
                run_id: self.reference.run_id.clone(),
                active_attempt_id: self.reference.attempt_id.clone(),
                expected_last_run_ordinal: self.run_ordinal,
            }),
        }
    }

    /// Whether the snapshot can share the commit of other runs. Tool starts and ends, and the
    /// end of work an earlier run left, go alone so that they keep their order.
    fn can_batch(&self, update: &Update) -> bool {
        if self.terminal.is_some() || !is_snapshot(update) || error_item(update).is_some() {
            return false;
        }
        match update {
            Update::NodeUpdated { node, .. } => {
                node.kind != vanish_contracts::OrchestrationV2ExecutionNodeKind::ToolCall
            }
            Update::TurnItemUpdated { turn_item, .. } => {
                let (_, run_id, _) = bridge::item_scope(turn_item);
                let id = bridge::item_id(turn_item);
                let settled = !bridge::is_active(route::item_status(turn_item));
                let tool = matches!(
                    turn_item.as_ref(),
                    OrchestrationV2TurnItem::CommandExecution(_)
                        | OrchestrationV2TurnItem::DynamicTool(_)
                );
                !(tool && (settled || !self.tracked.background_items.contains(id)))
                    && !(settled && self.routing.inherits(id, run_id))
            }
            _ => true,
        }
    }

    /// Stores an update; returns how much it wrote (one for a snapshot that waits its turn).
    async fn write(&mut self, update: &Update) -> Result<usize, Lost> {
        let input = self.input(update);
        if self.can_batch(update) {
            self.lane.push(input).await.map_err(|error| lost(&error))?;
            return Ok(1);
        }
        self.lane.drain().await.map_err(|error| lost(&error))?;
        let owner_checked = input.write_if_provider_thread_owner.is_some();
        let stored = self
            .deps
            .ingest_input(input)
            .await
            .map_err(|error| lost(&error))?;
        self.report_errors(update, &stored);
        if owner_checked && stored.is_empty() {
            self.owner_lost = true;
        }
        Ok(stored.len())
    }

    /// Tells the account and the launch queue about the errors the turn stored: they may be the
    /// account's limit.
    fn report_errors(&mut self, update: &Update, stored: &[StoredEvent]) {
        if !stored.is_empty() && reached_limit(update) {
            self.account.adapter.limit_reached();
        }
        let Some(launches) = self.deps.launches.get() else {
            return;
        };
        let (rate_limited, retry_model, model_cooldown) = match update {
            Update::TurnTerminal(terminal) => {
                (terminal.rate_limited, None, terminal.model_cooldown.clone())
            }
            _ => match error_item(update) {
                Some((rate_limited, retry_model)) => (rate_limited, retry_model, None),
                None => return,
            },
        };
        let model = retry_model.unwrap_or(&self.model);
        let login = self.account.login.clone();
        let is_current = |retry_login: Option<&ServerProviderAuth>| {
            Some(login.as_ref()?.is_current(retry_login))
        };
        for stored in stored {
            let DomainEvent::TurnItemUpdated(event) = &stored.event else {
                continue;
            };
            let OrchestrationV2TurnItem::Error(item) = &event.payload else {
                continue;
            };
            let mut model_cooldown = model_cooldown.clone();
            if let Some(Value::Object(cooldown)) = &mut model_cooldown {
                cooldown.insert("model".to_owned(), Value::String(self.model.clone()));
            }
            launches.observe(
                &self.instance_id,
                Observation {
                    item,
                    model,
                    rate_limited: rate_limited == Some(true),
                    model_cooldown,
                    login_is_current: Some(&is_current),
                },
                &mut self.timed_retries,
            );
        }
    }

    fn finish_launch(&self, succeeded: bool) {
        if let Some(launches) = self.deps.launches.get() {
            launches.finish(&self.reference.attempt_id, succeeded);
        }
    }

    /// Stores the first turn and rechecks the run in the same transaction: a Stop either saw
    /// the turn or had already settled the run.
    async fn write_and_check(&mut self, update: &Update) -> Result<(usize, bool), Lost> {
        self.lane.drain().await.map_err(|error| lost(&error))?;
        let input = self.input(update);
        let ingest = self.deps.ingest.clone();
        let (run_id, attempt_id) = (
            self.reference.run_id.clone(),
            self.reference.attempt_id.clone(),
        );
        self.deps
            .store
            .transact(move |tx| {
                let stored = ingest.apply(tx, &input)?.len();
                let owned = reads::run(tx.conn(), &run_id)?.is_none_or(|run| {
                    run.active_attempt_id.as_ref() == Some(&attempt_id)
                        && run.status == OrchestrationV2RunStatus::Running
                });
                Ok((stored, owned))
            })
            .await
            .map_err(|error| lost(&error))
    }

    /// Held text writes nothing, so its item would otherwise take a position behind every item
    /// that began after it.
    async fn reserve(&mut self, update: &Update) -> Result<(), Lost> {
        let Update::TurnItemUpdated { turn_item, .. } = update else {
            return Ok(());
        };
        let streaming = match turn_item.as_ref() {
            OrchestrationV2TurnItem::AssistantMessage(item) => item.streaming,
            OrchestrationV2TurnItem::Reasoning(item) => item.streaming,
            _ => false,
        };
        let id = bridge::item_id(turn_item);
        if !streaming || self.reserved.contains(id) {
            return Ok(());
        }
        let (thread_id, run_id, _) = bridge::item_scope(turn_item);
        let ordinal = (run_id == Some(&self.reference.run_id)).then_some(self.run_ordinal);
        let (thread_id, item_id, run_id) = (thread_id.clone(), id.clone(), run_id.cloned());
        self.lane.drain().await.map_err(|error| lost(&error))?;
        self.deps
            .store
            .transact(move |tx| {
                tx.allocate_turn_item_position(
                    &thread_id,
                    &item_id,
                    run_id.as_ref(),
                    ordinal,
                    ItemPlacement::Append,
                )
            })
            .await
            .map_err(|error| lost(&error))?;
        self.reserved.insert(id.clone());
        Ok(())
    }

    fn ending(&self, terminal: TurnTerminal) -> Ending {
        Ending {
            run: self.reference.clone(),
            terminal,
            failure_item_stored: false,
            open: self.tracked.open.clone(),
            subagent_status: None,
            abandoned_turn: None,
            lost_tool_calls: Vec::new(),
            inline_handoffs: self.inline_handoffs.clone(),
            provider_thread: Some(self.provider_thread.clone()),
        }
    }

    /// Ends the run for the terminal of its root turn.
    async fn finalize(&mut self, terminal: &TurnTerminal) -> Result<(), Lost> {
        if self.finalized {
            return Ok(());
        }
        self.lane.drain().await.map_err(|error| lost(&error))?;
        let mut ending = self.ending(terminal.clone());
        // Storing the terminal stored its failure.
        ending.failure_item_stored = terminal.status == TerminalStatus::Failed;
        write_ending(&self.deps, Arc::new(ending))
            .await
            .map_err(|error| lost(&error))?;
        self.finalized = true;
        if terminal.status != TerminalStatus::Completed && !finalize::child_turns_continue(terminal)
        {
            self.tracked.open = OpenSubagents::default();
        }
        Ok(())
    }

    /// Settles the run after its updates can no longer be taken. Storage failures are retried
    /// until the run has its terminal write.
    pub async fn fail(mut self, cause: Lost) {
        self.finish_launch(false);
        // What was queued goes first; a failure of it is why we are here.
        let _ = self.lane.drain().await;
        let now = self.deps.ingest.clock.now();
        let abandoned = |mut turn: Box<OrchestrationV2ProviderTurn>| {
            if !is_ended(turn.status) {
                turn.status = OrchestrationV2ProviderTurnStatus::Interrupted;
                turn.completed_at = Some(now);
            }
            turn
        };
        // An exclusive session closes when its thread detaches, and no terminal follows. The
        // process is gone, so a workspace handoff settles here.
        if !self.finalized
            && cause.detached_thread.as_ref() == Some(&self.reference.thread_id)
            && self.workspace_moved().await
        {
            let turn_id = self
                .routing
                .root_provider_turn_id
                .clone()
                .unwrap_or_else(|| self.unstarted_turn_id.clone());
            let terminal = self.terminal_of(TerminalStatus::Interrupted, turn_id);
            let mut ending = self.ending(terminal);
            ending.abandoned_turn = self
                .latest_root_turn
                .clone()
                .filter(|turn| !is_ended(turn.status))
                .map(abandoned);
            match write_ending(&self.deps, Arc::new(ending)).await {
                Ok(()) => {
                    self.end_lost_work().await;
                    return;
                }
                Err(error) => {
                    tracing::warn!(%error, "failed to settle a run after its workspace handoff");
                }
            }
        }
        if self.finalized {
            if cause.runtime_lost {
                self.end_lost_work().await;
            }
            return;
        }
        tracing::warn!(run = %self.reference.run_id, cause = %cause.message, "a run failed");
        let pending = self.usage.finish().and_then(|update| match update {
            Update::ProviderTurnUpdated { provider_turn, .. } => Some(provider_turn),
            _ => None,
        });
        let mut snapshot = None;
        if let Some(turn_id) = self.routing.root_provider_turn_id.clone()
            && !self.routing.root_turn_ended
        {
            // Stop background work too; the updates that would report it are lost.
            let interrupted = matches!(
                tokio::time::timeout(INTERRUPT_TIMEOUT, self.session.interrupt(turn_id, true))
                    .await,
                Ok(Ok(()))
            );
            snapshot = self.latest_root_turn.clone();
            if interrupted {
                snapshot = snapshot.map(abandoned);
            }
        } else if let Some(terminal) = &self.terminal
            && let Some(mut turn) = pending
            && turn.id == terminal.provider_turn_id
        {
            turn.status = turn_status(terminal.status);
            turn.completed_at = Some(now);
            if terminal.prompt_dropped == Some(true) {
                turn.prompt_dropped = Some(Default::default());
            }
            snapshot = Some(turn);
        }
        let dropped = self
            .terminal
            .as_ref()
            .is_some_and(|terminal| terminal.prompt_dropped == Some(true))
            || snapshot
                .as_ref()
                .is_some_and(|turn| turn.prompt_dropped.is_some());
        let turn_id = self
            .routing
            .root_provider_turn_id
            .clone()
            .unwrap_or_else(|| self.unstarted_turn_id.clone());
        let mut terminal = self.terminal_of(TerminalStatus::Failed, turn_id);
        terminal.failure = Some(Box::new(bridge::provider_failure(&Failure {
            class: Some(OrchestrationV2ProviderFailureClass::Unknown),
            message: Some(&cause.message),
            ..Failure::default()
        })));
        terminal.failure_item_ordinal = Some(self.latest_item_ordinal + 1);
        terminal.prompt_dropped = dropped.then_some(true);
        let mut ending = self.ending(terminal);
        ending.abandoned_turn = snapshot;
        if cause.runtime_lost {
            let ids: Vec<TurnItemId> = self.tracked.root_tool_calls.iter().cloned().collect();
            match self
                .deps
                .store
                .transact(move |tx| finalize::stored_items(tx, ids))
                .await
            {
                Ok(items) => ending.lost_tool_calls = items,
                Err(error) => {
                    tracing::warn!(%error, "failed to read the tool calls lost with the runtime");
                }
            }
        }
        let deps = self.deps.clone();
        let mut delay = RETRY_FIRST;
        let mut ending = Arc::new(ending);
        loop {
            let Err(error) = write_ending(&deps, Arc::clone(&ending)).await else {
                return;
            };
            if error.to_string().contains("UNIQUE constraint") {
                // The turn snapshot is the one row keyed by provider data: settle without it.
                if ending.abandoned_turn.is_some()
                    && let Some(ending) = Arc::get_mut(&mut ending)
                {
                    ending.abandoned_turn = None;
                    continue;
                }
                tracing::error!(%error, "a failed run cannot be stored");
                return;
            }
            tracing::warn!(run = %self.reference.run_id, %error, "retrying a run's failure");
            tokio::time::sleep(delay).await;
            delay = (delay * 2).min(RETRY_MAX);
        }
    }

    fn terminal_of(&self, status: TerminalStatus, turn_id: ProviderTurnId) -> TurnTerminal {
        terminal_of(
            &self.reference,
            &self.provider_thread.driver,
            self.run_ordinal,
            status,
            turn_id,
        )
    }

    /// The provider refused the turn: the run fails with what it said.
    pub async fn fail_start(self, message: &str) -> Result<(), Error> {
        if self.finalized {
            return Ok(());
        }
        let turn_id = self.unstarted_turn_id.clone();
        let terminal = self.terminal_of(TerminalStatus::Failed, turn_id);
        let ending = self.ending(failed_start(
            terminal,
            message,
            self.latest_item_ordinal + 1,
        ));
        write_ending(&self.deps, Arc::new(ending)).await
    }

    async fn workspace_moved(&self) -> bool {
        let thread_id = self.reference.thread_id.clone();
        let path = self.reference.worktree_path.clone();
        self.deps
            .store
            .read(move |conn| {
                Ok(reads::thread(conn, &thread_id)?
                    .is_some_and(|thread| thread.worktree_path != path))
            })
            .await
            .unwrap_or(false)
    }

    /// Ends what outlived the root turn and died with the provider's runtime.
    async fn end_lost_work(&mut self) {
        let open = std::mem::take(&mut self.tracked.open);
        let tool_calls = std::mem::take(&mut self.tracked.root_tool_calls);
        let reference = self.reference.clone();
        let ingest = self.deps.ingest.clone();
        let instance_id = self.instance_id.clone();
        let result = self
            .deps
            .store
            .transact(move |tx: &mut Tx<'_>| {
                finalize::end_lost(tx, &ingest, &reference, instance_id, &open, tool_calls)
            })
            .await;
        if let Err(error) = result {
            tracing::warn!(%error, "failed to end the work lost with the provider runtime");
        }
    }
}

/// The end of a run whose turn never started (no session to run it in).
pub(super) async fn fail_unstarted(
    deps: &Deps,
    turn: &TurnInput,
    message: &str,
) -> Result<(), Error> {
    let driver = &turn.provider_thread.driver;
    let reference = Ref {
        thread_id: turn.app_thread.id.clone(),
        run_id: turn.run_id.clone(),
        attempt_id: turn.attempt_id.clone(),
        root_node_id: turn.root_node_id.clone(),
        provider_thread_id: turn.provider_thread.id.clone(),
        worktree_path: None,
    };
    let terminal = terminal_of(
        &reference,
        driver,
        turn.run_ordinal,
        TerminalStatus::Failed,
        finalize::unstarted_turn_id(driver, &turn.attempt_id),
    );
    let ending = Ending {
        run: reference,
        terminal: failed_start(terminal, message, turn.provider_turn_ordinal * 100 + 1),
        failure_item_stored: false,
        open: OpenSubagents::default(),
        subagent_status: None,
        abandoned_turn: None,
        lost_tool_calls: Vec::new(),
        inline_handoffs: Vec::new(),
        provider_thread: Some(turn.provider_thread.clone()),
    };
    write_ending(deps, Arc::new(ending)).await
}

fn terminal_of(
    reference: &Ref,
    driver: &ProviderDriverKind,
    run_ordinal: u64,
    status: TerminalStatus,
    turn_id: ProviderTurnId,
) -> TurnTerminal {
    TurnTerminal {
        driver: driver.clone(),
        provider_thread_id: reference.provider_thread_id.clone(),
        provider_turn_id: turn_id,
        run_ordinal,
        status,
        failure: None,
        reason: None,
        thread_disposition: ThreadDisposition::Reusable,
        failure_item_ordinal: None,
        failure_item_id: None,
        rate_limited: None,
        model_cooldown: None,
        retry: None,
        retry_started_at: None,
        prompt_dropped: None,
        child_turns_continue: None,
        retained_runtime_request_ids: None,
    }
}

fn failed_start(mut terminal: TurnTerminal, message: &str, ordinal: u64) -> TurnTerminal {
    terminal.failure = Some(Box::new(bridge::provider_failure(&Failure {
        class: Some(OrchestrationV2ProviderFailureClass::ProviderError),
        message: Some(message),
        ..Failure::default()
    })));
    terminal.failure_item_ordinal = Some(ordinal);
    terminal
}

async fn write_ending(deps: &Deps, ending: Arc<Ending>) -> Result<(), Error> {
    let ingest = deps.ingest.clone();
    deps.store
        .transact(move |tx| finalize::finalize(tx, &ingest, &ending).map(drop))
        .await
}

/// What the user is told of a failed write.
fn lost(error: &Error) -> Lost {
    let detail = error.to_string();
    let message = if matches!(error, Error::Provider(_)) {
        detail
    } else {
        "The T3 Code server could not complete this database request. Retry once; if it still \
         fails, check the server logs for the database error."
            .to_owned()
    };
    tracing::warn!(%error, "failed to store a provider update");
    Lost::new(message)
}

fn is_ended(status: OrchestrationV2ProviderTurnStatus) -> bool {
    use OrchestrationV2ProviderTurnStatus as Status;
    matches!(
        status,
        Status::Completed | Status::Interrupted | Status::Failed | Status::Cancelled
    )
}

fn turn_status(status: TerminalStatus) -> OrchestrationV2ProviderTurnStatus {
    match status {
        TerminalStatus::Completed => OrchestrationV2ProviderTurnStatus::Completed,
        TerminalStatus::Interrupted => OrchestrationV2ProviderTurnStatus::Interrupted,
        TerminalStatus::Cancelled => OrchestrationV2ProviderTurnStatus::Cancelled,
        TerminalStatus::Failed => OrchestrationV2ProviderTurnStatus::Failed,
    }
}

pub(super) fn item_provider_thread(
    item: &OrchestrationV2TurnItem,
) -> Option<&vanish_contracts::ProviderThreadId> {
    route::every_item!(item, item => item.provider_thread_id.as_ref())
}

fn item_provider_turn(item: &OrchestrationV2TurnItem) -> Option<&ProviderTurnId> {
    route::every_item!(item, item => item.provider_turn_id.as_ref())
}

fn item_ordinal(item: &OrchestrationV2TurnItem) -> u64 {
    route::every_item!(item, item => item.ordinal)
}
