//! Bringing one thread right after the process that ran its work is gone. Reads, decides and writes
//! in one transaction, so a crash in the middle leaves the thread as it was for the next start.

use std::collections::{HashMap, HashSet};

use vanish_contracts::{
    CommandId, DateTimeUtc, EventId, MessageId, NodeId, OrchestrationV2Actor as Actor,
    OrchestrationV2AppThread,
    OrchestrationV2CommandDelegatedTaskRequestCompletionWake as CompletionWake,
    OrchestrationV2ConversationMessage, OrchestrationV2CreationSource as CreationSource,
    OrchestrationV2DomainEventProviderSessionAttachedType as SessionEvent,
    OrchestrationV2DomainEventThreadArchivedType as ThreadEvent,
    OrchestrationV2ExecutionNodeStatus as NodeStatus, OrchestrationV2NotificationSource,
    OrchestrationV2PendingBackgroundTask as PendingTask,
    OrchestrationV2PendingRuntimeRequestSummaryKind as RequestKind, OrchestrationV2ProviderSession,
    OrchestrationV2ProviderSessionStatus as SessionStatus,
    OrchestrationV2ProviderThreadStatus as ProviderThreadStatus,
    OrchestrationV2ProviderTurnStatus as TurnStatus,
    OrchestrationV2RestartCancelledBackgroundWork as Work, OrchestrationV2Run,
    OrchestrationV2RunAttemptStatus as AttemptStatus, OrchestrationV2RunBackgroundWorkCancelled,
    OrchestrationV2RunStatus as RunStatus, OrchestrationV2RuntimeRequest,
    OrchestrationV2RuntimeRequestResponseCapability as Capability,
    OrchestrationV2RuntimeRequestResponseCapabilityMessage as MessageCapability,
    OrchestrationV2RuntimeRequestResponseCapabilityNotResumable as NotResumable,
    OrchestrationV2RuntimeRequestStatus as RequestStatus,
    OrchestrationV2SecretRequestStatus as SecretStatus, OrchestrationV2SubagentOrigin as Origin,
    OrchestrationV2ThreadLaunchWorkspaceStrategy as Workspace, OrchestrationV2TurnItem as Item,
    OrchestrationV2TurnItemRunInterruptResult, OrchestrationV2TurnItemStatus as ItemStatus,
    OrchestrationV2TurnItemSystemNotice, OrchestrationV2UserMessageInputIntent as Intent,
    ProviderInstanceId, ProviderSessionId, ProviderThreadId, RunId, ServerSettings, ThreadId, lit,
};
use vanish_db::rusqlite::Connection;

use super::continuation::{self, is_live_session};
use super::notes;
use super::reads::{self, State, is_background};
use crate::decide::items::TurnItemExt as _;
use crate::decide::messages::is_buffered_provider_notification;
use crate::decide::{queue, thread_state};
use crate::ids;
use crate::model::{
    DomainEvent, EffectCancellation, EffectRequest, EffectStatus, EffectType, Error, EventBody,
    EventExt as _, EventMeta, IdRequest, IdSource, PendingEffect, Write,
};
use crate::sessions::bridge::is_active;
use crate::sessions::orphans;
use crate::store::{Tx, reads as records};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Trigger {
    Startup,
    Shutdown,
}

impl Trigger {
    fn name(self) -> &'static str {
        match self {
            Self::Startup => "startup",
            Self::Shutdown => "shutdown",
        }
    }

    /// What the server did, as the user reads it.
    fn verb(self) -> &'static str {
        match self {
            Self::Startup => "restarted",
            Self::Shutdown => "shut down",
        }
    }
}

/// Starts of one prompt that a restart cut before it gives up on sending it by itself.
const MAX_RESENDS: usize = 3;
/// A planned restart is over within a minute. A resend older than this was left by a normal quit.
const MAX_USER_RESEND_AGE_MS: i64 = 5 * 60 * 1000;

pub(super) type Stopped = HashMap<ProviderSessionId, OrchestrationV2ProviderSession>;

#[derive(Debug, Default)]
pub(super) struct Outcome {
    pub ended_runs: usize,
    pub stopped_sessions: usize,
    pub closed_requests: usize,
    pub cancelled_effects: usize,
    /// Starts to queue once every thread is done.
    pub resends: Vec<PendingEffect>,
}

pub(super) fn command_id(id: String) -> Result<CommandId, Error> {
    CommandId::new(id).map_err(|error| Error::StoredRecord {
        table: "command",
        cause: error.to_string(),
    })
}

/// A run is marked running before its provider accepts the prompt; only a provider turn proves
/// that it arrived. Every other run counts as never started.
pub(super) fn rewind_unaccepted(conn: &Connection, state: &mut State) -> Result<(), Error> {
    let started = |run: &&mut OrchestrationV2Run| {
        run.active_attempt_id.is_some()
            && (run.status == RunStatus::Running
                || (run.status == RunStatus::Starting && run.started_at.is_some()))
    };
    let ids: Vec<RunId> = state
        .runs
        .iter_mut()
        .filter(started)
        .map(|run| run.id.clone())
        .collect();
    let accepted = reads::accepted_runs(conn, ids.into_iter())?;
    for run in state.runs.iter_mut().filter(started) {
        if !accepted.contains(&run.id) {
            run.status = RunStatus::Starting;
            run.started_at = None;
            // It may have to wait once more, and then with what it was about to run in.
            run.modes = run.modes.or_else(|| {
                state
                    .attempts
                    .iter()
                    .find(|attempt| Some(&attempt.id) == run.active_attempt_id.as_ref())?
                    .started_modes
            });
        }
    }
    Ok(())
}

/// A task another thread of ours works on. It is recovered there and reports back by itself.
pub(super) fn is_app_owned_delegation(item: &Item) -> bool {
    matches!(item, Item::Subagent(item) if item.origin == Origin::AppOwned
        && (item.child_thread_id.is_some() || item.remote_child.is_some()))
}

fn is_unread_steer(item: &Item) -> bool {
    match item {
        Item::Notification(item) => {
            item.status == ItemStatus::Pending
                && matches!(&item.source, OrchestrationV2NotificationSource::System(source)
                    if source.launched_thread_id.is_some())
        }
        Item::UserMessage(item) => {
            item.status == ItemStatus::Pending
                && matches!(
                    item.input_intent,
                    Intent::Steer | Intent::PromotedQueuedToSteer
                )
        }
        _ => false,
    }
}

fn is_open_node(status: NodeStatus) -> bool {
    matches!(
        status,
        NodeStatus::Pending | NodeStatus::Running | NodeStatus::Waiting
    )
}

fn cancelled(item: &Item, now: DateTimeUtc) -> Item {
    let mut item = item.clone();
    match &mut item {
        Item::AssistantMessage(item) => item.streaming = false,
        Item::Reasoning(item) => item.streaming = false,
        Item::ProposedPlan(item) => item.streaming = false,
        Item::SecretRequest(item) if item.secret_status == SecretStatus::Pending => {
            item.secret_status = SecretStatus::Cancelled;
        }
        _ => {}
    }
    item.settle(ItemStatus::Cancelled, Some(now), now);
    item
}

fn task_ids(task: &PendingTask) -> (&str, Option<&str>, Option<&str>, bool) {
    macro_rules! of {
        ($task:ident) => {
            (
                $task.task_id.as_str(),
                $task.native_item_id.as_deref(),
                $task.parent_task_id.as_deref(),
                $task.awaited.is_some(),
            )
        };
    }
    match task {
        PendingTask::Subagent(task) => of!(task),
        PendingTask::Command(task) => of!(task),
        PendingTask::Monitor(task) => of!(task),
        PendingTask::BackgroundTask(task) => of!(task),
    }
}

/// Work a provider thread lost, for the agent to be told.
#[derive(Default)]
struct Lost {
    work: Vec<(ProviderThreadId, Vec<Work>)>,
    /// Native ids already counted: an item and the background list can name the same task.
    recorded: HashSet<String>,
}

impl Lost {
    fn add(&mut self, provider_thread_id: &ProviderThreadId, work: Work) {
        match self
            .work
            .iter_mut()
            .find(|(id, _)| id == provider_thread_id)
        {
            Some((_, known)) => known.push(work),
            None => self.work.push((provider_thread_id.clone(), vec![work])),
        }
    }

    fn add_item(&mut self, state: &State, item: &Item) {
        if !is_background(item) {
            return;
        }
        let awaiting = notes::awaiting_provider_thread_id(item, &state.runs);
        let own = item.item_provider_thread_id();
        let find = |id: Option<&ProviderThreadId>| {
            state
                .provider_threads
                .iter()
                .find(|thread| Some(&thread.id) == id)
        };
        let resume_id = (own != awaiting)
            .then(|| find(own))
            .flatten()
            .and_then(|thread| thread.native_thread_ref.as_ref()?.native_id.as_deref());
        let Some(mut work) = notes::cancelled_turn_item_work(item, resume_id) else {
            return;
        };
        let native_id = item
            .item_native_ref()
            .and_then(|native| native.native_id.as_deref());
        if let Some(native_id) = native_id {
            self.recorded.insert(native_id.to_owned());
            if matches!(item, Item::CommandExecution(_))
                && let Some((task_id, _, _, awaited)) = find(awaiting)
                    .iter()
                    .flat_map(|thread| &thread.pending_background_tasks)
                    .map(task_ids)
                    .find(|(task_id, item_id, _, _)| {
                        *task_id == native_id || *item_id == Some(native_id)
                    })
            {
                self.recorded.insert(task_id.to_owned());
                if awaited {
                    work.awaited = Some(lit::True);
                }
            }
        }
        if let Some(awaiting) = awaiting {
            self.add(awaiting, work);
        }
    }
}

struct Pass<'a> {
    conn: &'a Connection,
    ids: &'a dyn IdSource,
    trigger: Trigger,
    now: DateTimeUtc,
    state: &'a State,
    /// Why work was cancelled, as the user reads it.
    detail: String,
    command_id: CommandId,
    events: Vec<DomainEvent>,
    lost: Lost,
}

/// Which pending requests stay answerable: a question can be answered by a message, although
/// the call that asked it is gone.
struct Requests<'a> {
    /// Become answerable by message now.
    questions: Vec<&'a OrchestrationV2RuntimeRequest>,
    /// The nodes of these and of those that already were.
    kept_nodes: HashSet<&'a NodeId>,
    closed: Vec<&'a OrchestrationV2RuntimeRequest>,
}

impl<'a> Requests<'a> {
    fn sort(state: &'a State) -> Self {
        let mut sorted = Self {
            questions: Vec::new(),
            kept_nodes: HashSet::new(),
            closed: Vec::new(),
        };
        let native = thread_state::is_native_subagent_thread(&state.thread);
        for request in &state.requests {
            let card = state.items.iter().rev().find_map(|item| match item {
                Item::UserInputRequest(item) if item.request_id == request.id => Some(item),
                _ => None,
            });
            let shown = card.is_some_and(|card| card.node_id.as_ref() == Some(&request.node_id));
            let asks = request.kind == RequestKind::UserInput;
            let keep = match request.response_capability {
                Capability::Live(_) => {
                    let question = asks
                        && shown
                        && !native
                        && card.is_some_and(|card| {
                            !card.questions.is_empty()
                                && card.questions.iter().all(|q| !q.question.trim().is_empty())
                        });
                    if question {
                        sorted.questions.push(request);
                    }
                    question
                }
                Capability::Message(_) => !asks || shown,
                Capability::NotResumable(_) => false,
            };
            if keep {
                sorted.kept_nodes.insert(&request.node_id);
            } else {
                sorted.closed.push(request);
            }
        }
        sorted
    }
}

/// The unfinished runs, by what becomes of them.
#[derive(Default)]
struct Runs<'a> {
    /// End now.
    cut: Vec<&'a OrchestrationV2Run>,
    /// Their prompt never reached a provider and is sent again.
    resent: Vec<&'a OrchestrationV2Run>,
    /// As `resent`, but the user decides: they go back to the queue, which is held.
    returned: Vec<&'a OrchestrationV2Run>,
    /// In the order they start.
    queued: Vec<&'a OrchestrationV2Run>,
}

impl Pass<'_> {
    fn meta(&self) -> Result<EventMeta, Error> {
        let id = EventId::new(self.ids.allocate(IdRequest::Event)).map_err(|error| {
            Error::StoredRecord {
                table: "events",
                cause: error.to_string(),
            }
        })?;
        Ok(EventMeta::new(id, self.state.thread.id.clone(), self.now))
    }

    fn push(&mut self, meta: EventMeta, body: EventBody) {
        self.events.push(meta.event(body));
    }

    fn update_run(&mut self, run: OrchestrationV2Run) -> Result<(), Error> {
        let meta = self
            .meta()?
            .run(&run.id)
            .instance(&run.provider_instance_id);
        self.push(meta, EventBody::RunUpdated(Box::new(run)));
        Ok(())
    }

    /// An item event that names the item's run and node, and nothing of the provider.
    fn item_meta(&self, item: &Item, with_node: bool) -> Result<EventMeta, Error> {
        let mut meta = self.meta()?;
        meta.run_id = item.item_run_id().cloned();
        if with_node {
            meta.node_id = item.item_node_id().cloned();
        }
        Ok(meta)
    }

    fn has_replayable_checkpoint(&self, run: &OrchestrationV2Run) -> Result<bool, Error> {
        let command = command_id(format!("command:effect:checkpoint.capture:{}", run.id))?;
        let effects = records::effects_by_command(self.conn, &command)?;
        Ok(effects.iter().any(|effect| {
            matches!(&effect.request, EffectRequest::CheckpointCapture { run_id, .. } if *run_id == run.id)
                && matches!(effect.status, EffectStatus::Pending | EffectStatus::Running)
        }))
    }

    /// Whether a run was still being started, with nothing of it at a provider.
    fn is_unstarted(&self, run: &OrchestrationV2Run) -> bool {
        let state = self.state;
        run.status == RunStatus::Starting
            && notes::never_started(run)
            && !state.provider_turns.iter().any(|turn| {
                turn.run_attempt_id.is_some() && turn.run_attempt_id == run.active_attempt_id
            })
            && !state.requests.iter().any(|request| {
                state
                    .nodes
                    .iter()
                    .any(|node| node.id == request.node_id && node.run_id.as_ref() == Some(&run.id))
            })
    }

    /// The start to queue again for an unstarted run, when that is safe without asking.
    fn resend(
        &self,
        run: &OrchestrationV2Run,
        stored: &[(RunStatus, bool)],
        message: Option<&OrchestrationV2ConversationMessage>,
    ) -> Result<Option<PendingEffect>, Error> {
        let Some(message) = message else {
            return Ok(None);
        };
        if message.notification.is_some() || message.delegated_completion.is_some() {
            return Ok(None);
        }
        let by_user = is_users(message);
        let wanted = if by_user {
            // Only the first send, before even a start that was only assumed.
            run.ordinal == 1
                && matches!(stored, [(RunStatus::Starting, false)])
                && run.queue_held != Some(true)
                && self.state.requests.is_empty()
        } else {
            // Nobody reviews a delegated, agent-sent or scheduled prompt, nor that of a workflow
            // step, which is the only one the system writes.
            message.scheduled_task_id.is_some()
                || message.creation_source == CreationSource::Mcp
                || message.created_by == Actor::System
        };
        if !wanted
            || continuation::is_blocked(self.state, run, self.now, false)
            || continuation::stop_requested(self.conn, &self.state.thread, run)?
        {
            return Ok(None);
        }
        let command = command_id(format!("command:restart-resend:{}", run.id))?;
        let earlier = records::effects_by_command(self.conn, &command)?;
        // Only a planned stop leaves a resend that no worker took. Without one this was a crash or
        // an old quit, and the user looks at the prompt before it is sent.
        let planned = earlier.iter().any(|effect| {
            effect.status == EffectStatus::Pending
                && effect.attempt_count == 0
                && self.now.epoch_millis() - effect.created_at.epoch_millis()
                    <= MAX_USER_RESEND_AGE_MS
        });
        if by_user && self.trigger == Trigger::Startup && !planned {
            return Ok(None);
        }
        if earlier
            .iter()
            .filter(|effect| effect.attempt_count > 0)
            .count()
            >= MAX_RESENDS
        {
            tracing::warn!(thread_id = %self.state.thread.id, run_id = %run.id, "Not resending a prompt that restarts cut too many times");
            return Ok(None);
        }
        Ok(Some(PendingEffect {
            id: format!("effect:restart-resend:{}:{}", run.id, self.command_id),
            command_id: command,
            thread_id: self.state.thread.id.clone(),
            request: EffectRequest::ProviderTurnStart {
                run_id: run.id.clone(),
            },
            available_at: None,
        }))
    }

    /// Puts what a start had already written about a run back to where it had not begun.
    fn rewind_start(&mut self, run: &OrchestrationV2Run) -> Result<(), Error> {
        let state = self.state;
        for attempt in &state.attempts {
            if Some(&attempt.id) == run.active_attempt_id.as_ref()
                && attempt.status == AttemptStatus::Running
            {
                let mut next = attempt.clone();
                next.status = AttemptStatus::Pending;
                next.started_at = None;
                let meta = self
                    .meta()?
                    .run(&run.id)
                    .node(&attempt.root_node_id)
                    .instance(&run.provider_instance_id);
                self.push(meta, EventBody::RunAttemptUpdated(Box::new(next)));
            }
        }
        for node in &state.nodes {
            if Some(&node.id) == run.root_node_id.as_ref() && node.status == NodeStatus::Running {
                let mut next = node.clone();
                next.status = NodeStatus::Pending;
                next.started_at = None;
                let meta = self
                    .meta()?
                    .run(&run.id)
                    .node(&node.id)
                    .instance(&run.provider_instance_id);
                self.push(meta, EventBody::NodeUpdated(Box::new(next)));
            }
        }
        Ok(())
    }

    /// Holds the queue, with the prompts nobody received first.
    fn hold_queue<'s>(
        &mut self,
        runs: &mut Runs<'s>,
        messages: &[OrchestrationV2ConversationMessage],
    ) -> Result<(), Error> {
        let ids: Vec<&RunId> = runs.returned.iter().map(|run| &run.id).collect();
        let users: HashSet<&MessageId> = messages
            .iter()
            .filter(|message| is_users(message))
            .map(|message| &message.id)
            .collect();
        for item in reads::prompts(self.conn, &ids)? {
            let Item::UserMessage(mut prompt) = item.clone() else {
                continue;
            };
            if !users.contains(&prompt.message_id) {
                continue;
            }
            prompt.input_intent = Intent::QueuedTurn;
            prompt.status = ItemStatus::Pending;
            prompt.started_at = None;
            prompt.completed_at = None;
            prompt.updated_at = self.now;
            let meta = self.item_meta(&item, false)?;
            self.push(
                meta,
                EventBody::TurnItemUpdated(Box::new(Item::UserMessage(prompt))),
            );
        }
        let buffered: HashSet<&MessageId> = messages
            .iter()
            .filter(|message| {
                is_buffered_provider_notification(
                    message.created_by,
                    message.creation_source,
                    message.notification.as_ref(),
                    message.delegated_completion.is_some(),
                )
            })
            .map(|message| &message.id)
            .collect();
        let mut compaction = None;
        for run in &runs.cut {
            if records::message(self.conn, &run.user_message_id)?.is_some_and(|message| {
                thread_state::is_compaction_command(&message.text, !message.attachments.is_empty())
            }) {
                compaction = Some(run.id.clone());
            }
        }
        let held: Vec<&'s OrchestrationV2Run> =
            runs.returned.iter().chain(&runs.queued).copied().collect();
        for (index, run) in held.into_iter().enumerate() {
            // It would only make the lost process hand over what it had buffered.
            if buffered.contains(&run.user_message_id) {
                runs.cut.push(run);
                continue;
            }
            if run.queue_held == Some(true) && runs.returned.is_empty() {
                continue;
            }
            let mut next = run.clone();
            next.status = RunStatus::Queued;
            if next.queue_held != Some(true) {
                next.queue_held = Some(true);
                next.queue_held_for_run_id = compaction.clone();
            }
            if !runs.returned.is_empty() {
                next.queue_position = Some(Some(index as u64 + 1));
            }
            self.update_run(next)?;
        }
        Ok(())
    }

    /// Lets the usage-limit recovery send a "continue" again that never went out. Returns the
    /// prompts it takes out of the transcript, as a cancelled queued message is.
    fn take_back_resumes(&mut self, unsent: &[&RunId]) -> Result<HashSet<String>, Error> {
        let mut taken = HashSet::new();
        if unsent.is_empty() {
            return Ok(taken);
        }
        if let Some(mut recovery) = self.state.thread.limit_recovery.clone().flatten()
            && recovery.auto_resume
        {
            // The unsent copy used up the request id.
            recovery.request_id = Some(self.command_id.clone());
            let mut thread: OrchestrationV2AppThread = self.state.thread.clone();
            thread.limit_recovery = Some(Some(recovery));
            thread.updated_at = self.now;
            let meta = self.meta()?;
            self.push(
                meta,
                EventBody::Thread(ThreadEvent::ThreadMetadataUpdated, Box::new(thread)),
            );
        }
        for item in reads::prompts(self.conn, unsent)? {
            taken.insert(item.item_id().as_str().to_owned());
            let Item::UserMessage(mut prompt) = item.clone() else {
                continue;
            };
            if is_active(prompt.status) {
                prompt.status = ItemStatus::Cancelled;
                prompt.completed_at = Some(self.now);
            }
            prompt.input_intent = Intent::QueuedTurn;
            prompt.updated_at = self.now;
            let meta = self.item_meta(&item, false)?;
            self.push(
                meta,
                EventBody::TurnItemUpdated(Box::new(Item::UserMessage(prompt))),
            );
        }
        Ok(taken)
    }

    fn settle_requests(
        &mut self,
        requests: &Requests<'_>,
        cut: &HashSet<&RunId>,
    ) -> Result<(), Error> {
        for question in &requests.questions {
            let mut next = (*question).clone();
            next.response_capability = Capability::Message(MessageCapability {
                r#type: lit::Message,
            });
            let meta = self.meta()?.node(&question.node_id);
            self.push(meta, EventBody::RuntimeRequestUpdated(Box::new(next)));
        }
        let state = self.state;
        for request in &requests.closed {
            let mut next = (*request).clone();
            next.status = match self.trigger {
                Trigger::Startup => RequestStatus::Expired,
                Trigger::Shutdown => RequestStatus::Cancelled,
            };
            next.response_capability = Capability::NotResumable(NotResumable {
                r#type: lit::NotResumable,
                reason: format!(
                    "The server {} before this runtime request was resolved.",
                    self.trigger.verb()
                ),
            });
            next.resolved_at = Some(self.now);
            let meta = self.meta()?.node(&request.node_id);
            self.push(meta, EventBody::RuntimeRequestUpdated(Box::new(next)));
            // A cut run ends its own below. A background subagent's belong to no run.
            let ends_with_run = |run_id: Option<&RunId>| run_id.is_some_and(|id| cut.contains(id));
            if let Some(node) = state.nodes.iter().find(|node| node.id == request.node_id)
                && !ends_with_run(node.run_id.as_ref())
            {
                let mut next = node.clone();
                next.status = NodeStatus::Cancelled;
                next.completed_at = Some(self.now);
                let mut meta = self.meta()?.node(&node.id);
                meta.run_id = node.run_id.clone();
                self.push(meta, EventBody::NodeUpdated(Box::new(next)));
            }
            let card = state.items.iter().find(|item| match item {
                Item::ApprovalRequest(item) => item.request_id == request.id,
                Item::UserInputRequest(item) => item.request_id == request.id,
                _ => false,
            });
            if let Some(card) = card
                && !ends_with_run(card.item_run_id())
            {
                let meta = self.item_meta(card, true)?;
                let next = cancelled(card, self.now);
                self.push(meta, EventBody::TurnItemUpdated(Box::new(next)));
            }
        }
        Ok(())
    }

    /// Ends one run and everything open that belongs to it.
    fn cut_run(
        &mut self,
        run: &OrchestrationV2Run,
        kept_nodes: &HashSet<&NodeId>,
        task_nodes: &HashSet<&NodeId>,
        taken_prompts: &HashSet<String>,
        silent: bool,
    ) -> Result<(), Error> {
        let (state, now) = (self.state, self.now);
        // The next send skips a cancelled run. A worktree that was never made has to stay
        // retryable, as after a Stop, or that send would start in the project's own folder.
        let unprepared = run.status == RunStatus::Preparing
            && matches!(run.workspace_preparation, Some(Workspace::Worktree(_)))
            && state.thread.worktree_path.is_none();
        let (run_status, attempt_status, node_status) = if unprepared {
            (
                RunStatus::Interrupted,
                AttemptStatus::Interrupted,
                NodeStatus::Interrupted,
            )
        } else {
            (
                RunStatus::Cancelled,
                AttemptStatus::Cancelled,
                NodeStatus::Cancelled,
            )
        };
        let mut next = run.clone();
        next.status = run_status;
        next.queue_position = Some(None);
        next.completed_at = Some(now);
        self.update_run(next)?;

        let instance = &run.provider_instance_id;
        let mut attempts = HashSet::new();
        for attempt in state
            .attempts
            .iter()
            .filter(|attempt| attempt.run_id == run.id)
        {
            attempts.insert(&attempt.id);
            if matches!(
                attempt.status,
                AttemptStatus::Pending | AttemptStatus::Running
            ) {
                let mut next = attempt.clone();
                next.status = attempt_status;
                next.completed_at = Some(now);
                let meta = self
                    .meta()?
                    .run(&run.id)
                    .node(&attempt.root_node_id)
                    .instance(instance);
                self.push(meta, EventBody::RunAttemptUpdated(Box::new(next)));
            }
        }
        for node in &state.nodes {
            if node.run_id.as_ref() == Some(&run.id)
                && is_open_node(node.status)
                && !kept_nodes.contains(&node.id)
                && !task_nodes.contains(&node.id)
            {
                let mut next = node.clone();
                next.status = node_status;
                next.completed_at = Some(now);
                let meta = self.meta()?.run(&run.id).node(&node.id).instance(instance);
                self.push(meta, EventBody::NodeUpdated(Box::new(next)));
            }
        }
        for turn in &state.provider_turns {
            if turn
                .run_attempt_id
                .as_ref()
                .is_some_and(|id| attempts.contains(id))
                && matches!(turn.status, TurnStatus::Pending | TurnStatus::Running)
            {
                let mut next = turn.clone();
                next.status = TurnStatus::Cancelled;
                next.completed_at = Some(now);
                let meta = self
                    .meta()?
                    .run(&run.id)
                    .node(&turn.node_id)
                    .instance(instance);
                self.push(meta, EventBody::ProviderTurnUpdated(Box::new(next)));
            }
        }
        for message in &state.messages {
            if message.run_id.as_ref() == Some(&run.id) {
                let mut next = message.clone();
                next.streaming = false;
                next.updated_at = now;
                let mut meta = self.meta()?.run(&run.id).instance(instance);
                meta.node_id = message.node_id.clone();
                self.push(meta, EventBody::MessageUpdated(Box::new(next)));
            }
        }
        for item in &state.items {
            // A link or handoff card waits for the user and is answered by a message. A steer
            // nobody read is queued by the reactions.
            if item.item_run_id() != Some(&run.id)
                || taken_prompts.contains(item.item_id().as_str())
                || item
                    .item_node_id()
                    .is_some_and(|id| kept_nodes.contains(id))
                || is_app_owned_delegation(item)
                || matches!(item, Item::LinkRequest(_) | Item::HandoffRequest(_))
                || is_unread_steer(item)
            {
                continue;
            }
            let native =
                matches!(item, Item::Subagent(item) if item.origin == Origin::ProviderNative);
            if run.status == RunStatus::Waiting || native {
                self.lost.add_item(state, item);
            }
            let next = match item {
                Item::CommandExecution(command) if unprepared => {
                    let mut command = command.clone();
                    command.title = Some("Workspace preparation interrupted".to_owned());
                    command.output = Some(self.detail.clone());
                    let mut next = Item::CommandExecution(command);
                    next.settle(ItemStatus::Interrupted, Some(now), now);
                    next
                }
                _ => cancelled(item, now),
            };
            let mut meta = self.meta()?.run(&run.id).instance(instance);
            meta.node_id = item.item_node_id().cloned();
            self.push(meta, EventBody::TurnItemUpdated(Box::new(next)));
        }
        if silent {
            return Ok(());
        }
        let notice = self.notice(run, unprepared);
        let meta = self.meta()?.of_run(run);
        self.push(meta, EventBody::TurnItemUpdated(Box::new(notice)));
        Ok(())
    }

    /// The row that tells the user why the turn ended.
    fn notice(&self, run: &OrchestrationV2Run, unprepared: bool) -> Item {
        macro_rules! row {
            ($type:ident, $signal:literal, $status:ident, $title:expr, $message:expr, $($field:ident: $value:expr),*) => {
                $type {
                    tool_non_execution_kind: None,
                    tool_surface: None,
                    tool_icon: None,
                    tool_source: None,
                    id: ids::run_signal_turn_item(&run.id, $signal),
                    thread_id: self.state.thread.id.clone(),
                    run_id: Some(run.id.clone()),
                    node_id: run.root_node_id.clone(),
                    provider_thread_id: run.provider_thread_id.clone(),
                    provider_turn_id: None,
                    native_item_ref: None,
                    parent_item_id: None,
                    // The store gives it the position after the run's items.
                    ordinal: 0,
                    status: ItemStatus::$status,
                    title: Some($title.to_owned()),
                    started_at: Some(self.now),
                    completed_at: Some(self.now),
                    updated_at: self.now,
                    message: $message,
                    $($field: $value,)*
                }
            };
        }
        if unprepared {
            // Clients offer Retry on the row a Stop writes.
            return Item::RunInterruptResult(Box::new(row!(
                OrchestrationV2TurnItemRunInterruptResult,
                "interrupt-result",
                Interrupted,
                "Interrupted",
                format!("The server {} during worktree setup.", self.trigger.verb()),
                move_confirmation: None,
                r#type: lit::RunInterruptResult
            )));
        }
        Item::SystemNotice(Box::new(row!(
            OrchestrationV2TurnItemSystemNotice,
            "server-recovery",
            Completed,
            match self.trigger {
                Trigger::Startup => "Server restarted",
                Trigger::Shutdown => "Server shut down",
            },
            self.detail.clone(),
            r#type: lit::SystemNotice,
            level: None,
            mcp_sign_in: None
        )))
    }

    /// A cut turn no longer waits for its delegated tasks, so their results have to wake it.
    fn wake_for_tasks(&mut self, cut: &HashSet<&RunId>) -> Result<(), Error> {
        let state = self.state;
        for task in &state.subagents {
            if task.origin == Origin::AppOwned
                && task.run_id.as_ref().is_some_and(|id| cut.contains(id))
                && task.completion_wake == Some(CompletionWake::SettledOnly)
                && is_active(task.status)
            {
                let mut next = task.clone();
                next.completion_wake = Some(CompletionWake::Always);
                next.updated_at = self.now;
                let mut meta = self
                    .meta()?
                    .node(&task.id)
                    .driver(&task.driver)
                    .instance(&task.provider_instance_id);
                meta.run_id = task.run_id.clone();
                self.push(meta, EventBody::SubagentUpdated(Box::new(next)));
            }
        }
        Ok(())
    }

    /// The provider whose process ran an item that outlived its turn.
    fn instance_of(&self, item: &Item) -> ProviderInstanceId {
        let state = self.state;
        let of_run = state
            .runs
            .iter()
            .find(|run| Some(&run.id) == item.item_run_id())
            .map(|run| &run.provider_instance_id);
        let of_item = match item {
            Item::Subagent(item) => Some(&item.provider_instance_id),
            _ => None,
        };
        let threads = &state.provider_threads;
        let own = threads
            .iter()
            .find(|thread| Some(&thread.id) == item.item_provider_thread_id());
        of_run
            .or(of_item)
            .or_else(|| {
                own.or(threads.first())
                    .map(|thread| &thread.provider_instance_id)
            })
            .unwrap_or(&state.thread.provider_instance_id)
            .clone()
    }

    /// Ends background work of turns that had already ended, native subagents, provider threads
    /// and sessions.
    fn end_leftovers(&mut self, cut: &HashSet<&RunId>) -> Result<(), Error> {
        let (state, now) = (self.state, self.now);
        let mut ended_nodes: HashSet<&NodeId> = HashSet::new();
        for item in &state.items {
            if !is_background(item)
                || is_app_owned_delegation(item)
                || item.item_run_id().is_some_and(|id| cut.contains(id))
            {
                continue;
            }
            let instance = self.instance_of(item);
            self.lost.add_item(state, item);
            let meta = self.item_meta(item, true)?.instance(&instance);
            self.push(
                meta,
                EventBody::TurnItemUpdated(Box::new(cancelled(item, now))),
            );
            let node = state
                .nodes
                .iter()
                .find(|node| Some(&node.id) == item.item_node_id() && is_open_node(node.status));
            if let Some(node) = node
                && ended_nodes.insert(&node.id)
            {
                let mut next = node.clone();
                next.status = NodeStatus::Cancelled;
                next.completed_at = Some(now);
                let meta = self.item_meta(item, true)?.instance(&instance);
                self.push(meta, EventBody::NodeUpdated(Box::new(next)));
            }
        }
        let of_thread = orphans::Records {
            subagents: &state.subagents,
            nodes: &state.nodes,
            turn_items: &state.items,
            provider_turns: &state.provider_turns,
        };
        for task in &state.subagents {
            let ended = orphans::end_orphaned_native_subagent(
                self.ids,
                &of_thread,
                &task.id,
                ended_now(&self.events, now),
            )?;
            self.events.extend(ended);
        }
        let ended = orphans::end_runless_root_turns(
            self.ids,
            &state.thread.id,
            &state.thread.provider_instance_id,
            &of_thread,
            ended_now(&self.events, now),
        )?;
        self.events.extend(ended);
        for provider_thread in &state.provider_threads {
            let active = provider_thread.status == ProviderThreadStatus::Active;
            if !active && provider_thread.pending_background_tasks.is_empty() {
                continue;
            }
            if provider_thread.owner_node_id.is_none() {
                for task in &provider_thread.pending_background_tasks {
                    let (task_id, _, parent, _) = task_ids(task);
                    // A subagent that is recorded covers the commands it started.
                    if parent.is_some_and(|parent| self.lost.recorded.contains(parent))
                        || !self.lost.recorded.insert(task_id.to_owned())
                    {
                        continue;
                    }
                    self.lost
                        .add(&provider_thread.id, notes::cancelled_roster_task_work(task));
                }
            }
            let mut next = provider_thread.clone();
            if active {
                next.status = ProviderThreadStatus::Idle;
            }
            next.pending_background_tasks = Vec::new();
            next.updated_at = now;
            let meta = self
                .meta()?
                .driver(&provider_thread.driver)
                .instance(&provider_thread.provider_instance_id);
            self.push(meta, EventBody::ProviderThreadUpdated(Box::new(next)));
        }
        for session in state
            .sessions
            .iter()
            .filter(|session| is_live_session(session))
        {
            let mut next = session.clone();
            next.status = SessionStatus::Stopped;
            next.updated_at = now;
            next.last_error = None;
            let meta = self
                .meta()?
                .driver(&session.driver)
                .instance(&session.provider_instance_id);
            self.push(
                meta,
                EventBody::ProviderSession(SessionEvent::ProviderSessionUpdated, Box::new(next)),
            );
        }
        Ok(())
    }

    /// Records on each provider thread's last run what it lost, for the next turn to be told.
    fn note_lost_work(&mut self) -> Result<(), Error> {
        let runs = &self.state.runs;
        for (provider_thread_id, work) in std::mem::take(&mut self.lost.work) {
            let Some(run) = notes::latest_started_run(runs, Some(&provider_thread_id)) else {
                continue;
            };
            let known = run
                .restart_cancelled_background_work
                .as_deref()
                .unwrap_or_default();
            let payload = OrchestrationV2RunBackgroundWorkCancelled {
                run_id: run.id.clone(),
                restart_cancelled_background_work: notes::merge_restart_cancelled_background_work(
                    [known, work.as_slice()],
                ),
            };
            let meta = self
                .meta()?
                .run(&run.id)
                .instance(&run.provider_instance_id);
            self.push(
                meta,
                EventBody::RunBackgroundWorkCancelled(Box::new(payload)),
            );
        }
        Ok(())
    }

    /// The effect that continues the thread's cut turn, when one may.
    fn continuation(&self, stopped: &Stopped) -> Result<Option<PendingEffect>, Error> {
        let state = self.state;
        let mut sessions: Vec<OrchestrationV2ProviderSession> = state.sessions.clone();
        for thread in &state.provider_threads {
            if let Some(session) = thread
                .provider_session_id
                .as_ref()
                .and_then(|id| stopped.get(id))
            {
                sessions.retain(|known| known.id != session.id);
                sessions.push(session.clone());
            }
        }
        let Some(run) = continuation::continuation_run(state, &sessions, self.now) else {
            return Ok(None);
        };
        let mut losses = 1;
        // A planned restart does not use up what a turn is allowed to crash.
        if let Some(of) = &run.restart_continuation_of_run_id
            && !matches!(run.status, RunStatus::Completed | RunStatus::Waiting)
            && let Some(previous) =
                records::effect(self.conn, &format!("effect:restart-continuation:{of}"))?
            && let EffectRequest::ProviderRuntimeContinue {
                process_loss_count, ..
            } = previous.request
        {
            losses += process_loss_count.unwrap_or(0);
        }
        Ok(Some(PendingEffect {
            id: format!("effect:restart-continuation:{}", run.id),
            command_id: self.command_id.clone(),
            thread_id: state.thread.id.clone(),
            request: EffectRequest::ProviderRuntimeContinue {
                source_run_id: run.id.clone(),
                process_loss_count: Some(losses),
                cause: None,
            },
            available_at: None,
        }))
    }
}

fn ended_now(emitted: &[DomainEvent], now: DateTimeUtc) -> orphans::Ended<'_> {
    orphans::Ended {
        status: ItemStatus::Cancelled,
        completed_at: now,
        now,
        emitted,
    }
}

/// Typed by the user, not by a schedule, a notification or another agent.
fn is_users(message: &OrchestrationV2ConversationMessage) -> bool {
    message.created_by == Actor::User
        && message.scheduled_task_id.is_none()
        && message.notification.is_none()
        && message.delegated_completion.is_none()
}

/// `None` when the thread is gone. `stopped` holds the sessions earlier threads of this recovery
/// stopped, as they were before.
pub(super) fn thread(
    tx: &mut Tx<'_>,
    ids: &dyn IdSource,
    settings: &ServerSettings,
    thread_id: &ThreadId,
    trigger: Trigger,
    stopped: &mut Stopped,
    now: DateTimeUtc,
) -> Result<Option<Outcome>, Error> {
    let Some(mut state) = State::read(tx.conn(), thread_id)? else {
        return Ok(None);
    };
    let stored: Vec<(RunStatus, bool)> = state
        .runs
        .iter()
        .map(|run| (run.status, run.started_at.is_some()))
        .collect();
    rewind_unaccepted(tx.conn(), &mut state)?;
    let goes_on = continuation::is_enabled(settings, &state.thread.project_id);
    let mut outcome = Outcome::default();
    let mut pass = Pass {
        conn: tx.conn(),
        ids,
        trigger,
        now,
        state: &state,
        detail: format!(
            "Cancelled because the server {} before the provider work completed.",
            trigger.verb()
        ),
        command_id: command_id(format!(
            "command:runtime-reconcile:{}:{thread_id}:{now}",
            trigger.name()
        ))?,
        events: Vec::new(),
        lost: Lost::default(),
    };

    let mut runs = Runs::default();
    let mut unstarted = Vec::new();
    for run in state
        .runs
        .iter()
        .filter(|run| thread_state::is_active_run(run))
    {
        // Its turn is over; the checkpoint runs again and then ends it.
        if run.status == RunStatus::Waiting && pass.has_replayable_checkpoint(run)? {
            continue;
        }
        if pass.is_unstarted(run) {
            unstarted.push(run);
        } else {
            runs.cut.push(run);
        }
    }
    let queued = || {
        state
            .runs
            .iter()
            .filter(|run| run.status == RunStatus::Queued)
    };
    let messages = reads::messages(
        pass.conn,
        unstarted
            .iter()
            .copied()
            .chain(queued())
            .map(|run| run.user_message_id.clone()),
    )?;
    runs.queued = queue::queued_runs_in_delivery_order(&state.runs, &messages);
    let mut cut_unstarted = Vec::new();
    for run in unstarted {
        let message = messages
            .iter()
            .find(|message| message.id == run.user_message_id);
        let resend = if goes_on {
            pass.resend(run, &stored, message)?
        } else {
            None
        };
        if let Some(effect) = resend {
            runs.resent.push(run);
            outcome.resends.push(effect);
        } else if message.is_some_and(is_users) && run.restart_continuation_of_run_id.is_none() {
            runs.returned.push(run);
        } else {
            // Also the user's `/compact` that a restart had sent again: it continues once more.
            cut_unstarted.push(run);
        }
    }
    runs.cut.extend(cut_unstarted);
    runs.cut.sort_by_key(|run| run.ordinal);

    for run in &runs.resent {
        pass.update_run((*run).clone())?;
    }
    for run in runs.returned.iter().chain(&runs.resent) {
        pass.rewind_start(run)?;
    }
    pass.hold_queue(&mut runs, &messages)?;
    let unsent_resumes: Vec<&RunId> = runs
        .cut
        .iter()
        .filter(|run| run.started_at.is_none() && run.usage_limit_continuation_of_run_id.is_some())
        .map(|run| &run.id)
        .collect();
    let taken_prompts = pass.take_back_resumes(&unsent_resumes)?;
    let cut: HashSet<&RunId> = runs.cut.iter().map(|run| &run.id).collect();
    let requests = Requests::sort(&state);
    pass.settle_requests(&requests, &cut)?;
    // The rows of delegated tasks stay open: their threads settle them.
    let mut task_nodes: HashSet<&NodeId> = state
        .subagents
        .iter()
        .filter(|task| {
            task.origin == Origin::AppOwned
                && (task.child_thread_id.is_some() || task.remote_child.is_some())
        })
        .map(|task| &task.id)
        .collect();
    task_nodes.extend(state.items.iter().filter_map(|item| match item {
        Item::Subagent(task) if is_app_owned_delegation(item) => Some(&task.subagent_id),
        _ => None,
    }));
    for run in &runs.cut {
        // A queued run and an unsent "continue" leave nothing visible to explain.
        let silent = run.status == RunStatus::Queued || unsent_resumes.contains(&&run.id);
        pass.cut_run(
            run,
            &requests.kept_nodes,
            &task_nodes,
            &taken_prompts,
            silent,
        )?;
    }
    pass.wake_for_tasks(&cut)?;
    // From here on nothing belongs to a run that was cut: it only tidies up.
    let of_cut_runs = pass.events.len();
    pass.end_leftovers(&cut)?;
    pass.note_lost_work()?;
    let continuation = if goes_on && trigger == Trigger::Startup {
        pass.continuation(stopped)?
    } else {
        None
    };

    let Pass {
        mut events,
        command_id,
        detail,
        ..
    } = pass;
    for event in &mut events[of_cut_runs..] {
        event.mark_cleanup();
    }
    outcome.ended_runs = runs.cut.len();
    outcome.closed_requests = requests.closed.len();
    if !events.is_empty() {
        tx.write(Write {
            command_id: Some(command_id),
            events,
            effects: continuation.into_iter().collect(),
            thread_id: Some(thread_id.clone()),
            restart_reconcile: true,
            now: Some(now),
            ..Write::default()
        })?;
    }
    let cancelled = tx.cancel_unsettled(
        thread_id,
        &EffectCancellation {
            thread_ids: None,
            effect_types: EffectType::ALL
                .iter()
                .copied()
                .filter(|kind| kind.is_process_bound())
                .collect(),
            reason: detail,
        },
        now,
    )?;
    outcome.cancelled_effects = cancelled.len();
    for session in state.sessions.into_iter().filter(is_live_session) {
        outcome.stopped_sessions += 1;
        stopped.insert(session.id.clone(), session);
    }
    Ok(Some(outcome))
}
