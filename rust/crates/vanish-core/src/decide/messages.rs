//! `message.dispatch` (`dispatchMessage`) and notification acceptance. Package C.
//!
//! A message steers or restarts the running turn ([`steer`]), waits in the queue ([`queued`]) or
//! starts a run ([`start`]). This file decides which.

mod continuations;
mod join;
mod queued;
mod send;
mod start;
pub(crate) mod steer;

use std::collections::HashSet;
use std::ops::ControlFlow;
use std::rc::Rc;

use indexmap::IndexMap;
use serde_json::Value;
use vanish_contracts::{
    ChatAttachment, CommandId, DateTimeUtc, MessageId, ModelSelection,
    MonitorNotificationSourcePullRequestSectionOutcome as Outcome, NodeId, OrchestrationV2Actor,
    OrchestrationV2AppThread, OrchestrationV2AppThreadSettledOverride as Settled,
    OrchestrationV2AppThreadTitleRegeneration,
    OrchestrationV2CommandDelegatedTaskRequestCompletionWake as CompletionWake,
    OrchestrationV2CommandMessageDispatch as MessageDispatch,
    OrchestrationV2CommandMessageDispatchDeliveryIntent as DeliveryIntent,
    OrchestrationV2CommandMessageDispatchDispatchMode as DispatchMode,
    OrchestrationV2CommandNotificationDeliveryAccept as NotificationDeliveryAccept,
    OrchestrationV2ConversationMessage as Message,
    OrchestrationV2ConversationMessageDelegatedCompletion, OrchestrationV2CreationSource,
    OrchestrationV2DelegatedCompletionCohortDisposition as Disposition,
    OrchestrationV2DomainEventThreadArchivedType as ThreadEvent, OrchestrationV2ExecutionNode,
    OrchestrationV2ExecutionNodeKind, OrchestrationV2ExecutionNodeStatus as NodeStatus,
    OrchestrationV2IdleCompaction, OrchestrationV2LatestVisibleMessageSummaryRole,
    OrchestrationV2ModelSwitch, OrchestrationV2Notification, OrchestrationV2NotificationSource,
    OrchestrationV2PlanArtifact, OrchestrationV2PlanArtifactProposedPlan,
    OrchestrationV2PlanArtifactProposedPlanStatus as PlanStatus,
    OrchestrationV2ProviderCapabilities, OrchestrationV2ProviderFailureClass,
    OrchestrationV2ProviderSession, OrchestrationV2ProviderThread, OrchestrationV2ProviderTurn,
    OrchestrationV2ProviderTurnStatus as TurnStatus, OrchestrationV2Run, OrchestrationV2RunAttempt,
    OrchestrationV2RunAttemptReason as AttemptReason,
    OrchestrationV2RunAttemptStatus as AttemptStatus, OrchestrationV2RunSourcePlanRef,
    OrchestrationV2RunStatus as RunStatus, OrchestrationV2RuntimeRequest,
    OrchestrationV2RuntimeRequestStatus as RequestStatus, OrchestrationV2Subagent,
    OrchestrationV2ThreadHandoff,
    OrchestrationV2ThreadLaunchWorkspaceStrategy as WorkspaceStrategy, OrchestrationV2TurnItem,
    OrchestrationV2TurnItemStatus as ItemStatus, OrchestrationV2TurnItemUserMessage,
    OrchestrationV2UserMessageInputIntent as Intent, ProviderDriverKind, ProviderInstanceId,
    ProviderSessionId, ProviderThreadId, RunAttemptId, RunId, SystemNotificationSource, ThreadId,
    TurnItemId, lit,
};

use super::plan::invalid_id;
use super::policy::{self, GoalCommand};
use super::{PlanBuilder, View, citations, delegation, idle_compaction, queue, runs, thread_state};
use crate::ids;
use crate::model::{Command, EffectRequest, Error, EventBody, IdRequest, ProviderFacts, TitleKind};

/// The longest message a provider takes (`PROVIDER_SEND_TURN_MAX_INPUT_CHARS`).
const MAX_INPUT_CHARS: usize = 120_000;
const WORKSPACE_MISSING_ERROR_CODE: &str = "t3_workspace_missing";
pub(super) const WORKSPACE_PREPARATION_INPUT: &str = "Preparing workspace";
/// An agent's queued message that waited this long stops later ones from steering past it.
const QUEUED_TURN_STEER_WINDOW_MS: i64 = 5 * 60_000;
const COMMAND: &str = "message.dispatch";

/// What [`super::handoff::start_run_with_context`] gets from `message.dispatch` when the new run
/// carries context (a pending fork or merge-back transfer, or a provider switch). Validation,
/// thread changes (read watermark, unsettle, title, selection of the model) and the held queue
/// release are planned already; the run, its attempt, root node, message and turn item, the
/// handoffs, transfers, session detaches and the start effect are planned there.
pub struct ContextStart<'c> {
    pub command: &'c MessageDispatch,
    pub model_selection: ModelSelection,
    pub ordinal: u64,
    pub run_id: RunId,
    pub attempt_id: RunAttemptId,
    pub root_node_id: NodeId,
    /// What the message and its turn item say.
    pub text: String,
    pub delegated_completion: Option<OrchestrationV2ConversationMessageDelegatedCompletion>,
    pub notification: Option<OrchestrationV2Notification>,
    pub output_schema: Option<IndexMap<String, Value>>,
    pub delegated_task_id: Option<NodeId>,
    pub work_started_at: Option<DateTimeUtc>,
    pub active_provider_thread: Option<OrchestrationV2ProviderThread>,
    /// The switch keeps the native thread (`restart_and_resume`).
    pub can_resume_across_instances: bool,
    pub sessions_to_detach: Vec<OrchestrationV2ProviderSession>,
    /// The plan this run implements; it completes with the run.
    pub source_plan: Option<OrchestrationV2PlanArtifactProposedPlan>,
}

/// How the message asked to join the thread.
#[derive(Debug, Clone, PartialEq)]
enum Mode {
    Defer(Option<WorkspaceStrategy>),
    Steer(RunId),
    Restart(RunId),
    Queue,
    Start,
}

impl Mode {
    fn of(mode: &DispatchMode) -> Self {
        match mode {
            DispatchMode::DeferStart(mode) => Self::Defer(mode.workspace_strategy.clone()),
            DispatchMode::SteerActive(mode) => Self::Steer(mode.target_run_id.clone()),
            DispatchMode::RestartActive(mode) => Self::Restart(mode.target_run_id.clone()),
            DispatchMode::QueueAfterActive(_) => Self::Queue,
            DispatchMode::StartImmediately(_) => Self::Start,
        }
    }

    /// The run a steer or restart goes into.
    fn target(&self) -> Option<&RunId> {
        match self {
            Self::Steer(run_id) | Self::Restart(run_id) => Some(run_id),
            _ => None,
        }
    }
}

/// The active run a queued message stops so that it goes first.
struct QueuedRunStop {
    run_id: RunId,
    reason: &'static str,
    /// It replaces the stopped turn, so an older held queue does not hold it.
    skips_held_queue: bool,
}

/// A message on its way to a run of its own, queued or starting.
struct Outgoing<'c> {
    command: &'c MessageDispatch,
    /// As the events planned so far leave it.
    thread: OrchestrationV2AppThread,
    /// [`View::run_window`] before the dispatch changed anything.
    runs: Vec<OrchestrationV2Run>,
    mode: Mode,
    model_selection: ModelSelection,
    fresh_context: bool,
    text: String,
    delegated_completion: Option<OrchestrationV2ConversationMessageDelegatedCompletion>,
    notification: Option<OrchestrationV2Notification>,
    output_schema: Option<IndexMap<String, Value>>,
    continued_task: Option<NodeId>,
    source_plan: Option<OrchestrationV2PlanArtifactProposedPlan>,
    follows_thread_selection: bool,
    active_provider_thread: Option<OrchestrationV2ProviderThread>,
}

/// Plans the commands [`super::decide`] sends here.
pub(super) fn decide(plan: &mut PlanBuilder<'_>, command: &Command) -> Result<(), Error> {
    let Command::Client(command) = command else {
        return Ok(());
    };
    match command.as_ref() {
        vanish_contracts::OrchestrationV2Command::MessageDispatch(command) => {
            dispatch(plan, command, false)
        }
        vanish_contracts::OrchestrationV2Command::NotificationDeliveryAccept(command) => {
            accept_notification(plan, command)
        }
        _ => Ok(()),
    }
}

/// `message.dispatch`. `preserve_queue_hold`: a send that only answers a question leaves a held
/// queue held.
pub(super) fn dispatch(
    plan: &mut PlanBuilder<'_>,
    command: &MessageDispatch,
    preserve_queue_hold: bool,
) -> Result<(), Error> {
    refuse_read_only(plan, command)?;
    send::send(plan, command, preserve_queue_hold)?;
    delegation::record_followup(plan, command)
}

/// The message alone, for a command that checked the thread itself and does more than send.
pub(super) fn send(
    plan: &mut PlanBuilder<'_>,
    command: &MessageDispatch,
    preserve_queue_hold: bool,
) -> Result<(), Error> {
    send::send(plan, command, preserve_queue_hold)
}

/// Providers own native subagent conversations, and a moved thread goes on elsewhere.
fn refuse_read_only(plan: &PlanBuilder<'_>, command: &MessageDispatch) -> Result<(), Error> {
    let Some(thread) = plan.thread(&command.thread_id)? else {
        return Ok(());
    };
    if thread_state::is_native_subagent_thread(&thread) {
        return Err(Error::SubagentThreadReadOnly {
            command_id: command.command_id.clone(),
            thread_id: command.thread_id.clone(),
        });
    }
    let moved = match &thread.handoff {
        Some(OrchestrationV2ThreadHandoff::Departing(handoff)) => Some((&handoff.label, false)),
        Some(OrchestrationV2ThreadHandoff::Departed(handoff)) => Some((&handoff.label, true)),
        _ => None,
    };
    match moved {
        Some((label, departed)) => Err(Error::ThreadMoved {
            command_id: command.command_id.clone(),
            thread_id: command.thread_id.clone(),
            label: label.clone(),
            departed,
        }),
        None => Ok(()),
    }
}

fn refused(command: &MessageDispatch, cause: impl Into<String>) -> Error {
    policy::refused(&command.command_id, COMMAND, cause)
}

/// The thread unchanged: a stale automatic delivery gets an accepted receipt and changes nothing.
fn leave_unchanged(
    plan: &mut PlanBuilder<'_>,
    thread: OrchestrationV2AppThread,
) -> Result<(), Error> {
    update_thread(plan, ThreadEvent::ThreadMetadataUpdated, &thread, None)
}

pub(super) fn update_thread(
    plan: &mut PlanBuilder<'_>,
    event: ThreadEvent,
    thread: &OrchestrationV2AppThread,
    instance: Option<&ProviderInstanceId>,
) -> Result<(), Error> {
    let mut meta = plan.meta(&thread.id)?;
    meta.provider_instance_id = instance.cloned();
    plan.push(meta, EventBody::Thread(event, Box::new(thread.clone())));
    Ok(())
}

fn find<'r>(runs: &'r [OrchestrationV2Run], id: &RunId) -> Option<&'r OrchestrationV2Run> {
    runs.iter().find(|run| run.id == *id)
}

/// A run that still owns the thread's provider turn.
pub(super) fn is_active(run: &OrchestrationV2Run) -> bool {
    matches!(
        run.status,
        RunStatus::Preparing | RunStatus::Starting | RunStatus::Running | RunStatus::Waiting
    )
}

/// Active, and not only finishing.
pub(super) fn is_live(run: &OrchestrationV2Run) -> bool {
    matches!(
        run.status,
        RunStatus::Preparing | RunStatus::Starting | RunStatus::Running
    )
}

fn is_terminal(run: &OrchestrationV2Run) -> bool {
    matches!(
        run.status,
        RunStatus::Completed
            | RunStatus::Failed
            | RunStatus::Interrupted
            | RunStatus::Cancelled
            | RunStatus::RolledBack
    )
}

pub(super) fn is_slash_command(text: &str, attachments: &[ChatAttachment]) -> bool {
    let Some(rest) = text.trim().strip_prefix('/') else {
        return false;
    };
    let end = rest
        .find(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '_' | ':' | '-')))
        .unwrap_or(rest.len());
    attachments.is_empty() && end > 0 && rest[end..].chars().next().is_none_or(char::is_whitespace)
}

/// `/compact` or `/logout`, which the provider runs as a turn of its own.
fn is_maintenance_command(text: &str, attachments: &[ChatAttachment]) -> bool {
    let text = text.trim();
    attachments.is_empty()
        && (text.eq_ignore_ascii_case("/compact") || text.eq_ignore_ascii_case("/logout"))
}

pub(crate) fn is_maintenance(message: &Message) -> bool {
    is_maintenance_command(&message.text, &message.attachments)
}

/// A wake the provider's own buffered output is drained by.
pub(crate) fn is_buffered_provider_notification(
    created_by: OrchestrationV2Actor,
    source: OrchestrationV2CreationSource,
    notification: Option<&OrchestrationV2Notification>,
    delegated: bool,
) -> bool {
    created_by == OrchestrationV2Actor::Agent
        && source == OrchestrationV2CreationSource::Provider
        && notification.is_some()
        && !delegated
}

pub(super) fn follows_current_conversation(message: &Message) -> bool {
    message.delegated_completion.is_some()
        || message.follows_thread_selection.is_some()
        || (message.notification.as_ref().is_some_and(|notification| {
            matches!(
                notification.source,
                OrchestrationV2NotificationSource::Monitor(_)
            )
        }) && !is_buffered_provider_notification(
            message.created_by,
            message.creation_source,
            message.notification.as_ref(),
            false,
        ))
}

/// The notice that a launched thread finished.
fn is_launch_completion(
    source: OrchestrationV2CreationSource,
    notification: Option<&OrchestrationV2Notification>,
) -> bool {
    source == OrchestrationV2CreationSource::Server
        && matches!(
            notification.map(|notification| &notification.source),
            Some(OrchestrationV2NotificationSource::System(source))
                if source.launched_thread_id.is_some()
        )
}

fn pending_request(view: &View<'_>, thread_id: &ThreadId) -> Result<bool, Error> {
    Ok(view
        .open_records::<OrchestrationV2RuntimeRequest>(thread_id, "request")?
        .iter()
        .any(|request| request.status == RequestStatus::Pending))
}

fn run_turns(
    view: &View<'_>,
    thread_id: &ThreadId,
    run_id: &RunId,
) -> Result<Vec<OrchestrationV2ProviderTurn>, Error> {
    view.run_records(thread_id, "provider_turn", run_id)
}

/// The turn the run's current attempt is running.
fn running_turn<'t>(
    turns: &'t [OrchestrationV2ProviderTurn],
    run: &OrchestrationV2Run,
) -> Option<&'t OrchestrationV2ProviderTurn> {
    turns.iter().find(|turn| {
        turn.run_attempt_id == run.active_attempt_id && turn.status == TurnStatus::Running
    })
}

fn session(
    view: &View<'_>,
    thread_id: &ThreadId,
    session_id: &ProviderSessionId,
) -> Result<Option<OrchestrationV2ProviderSession>, Error> {
    Ok(view
        .provider_sessions(thread_id)?
        .iter()
        .find(|session| session.id == *session_id)
        .cloned())
}

/// The session of the provider thread the run is on.
fn run_session(
    plan: &PlanBuilder<'_>,
    thread_id: &ThreadId,
    run: &OrchestrationV2Run,
) -> Result<Option<OrchestrationV2ProviderSession>, Error> {
    let threads = plan.provider_threads(thread_id)?;
    let session_id = threads
        .iter()
        .find(|thread| Some(&thread.id) == run.provider_thread_id.as_ref())
        .and_then(|thread| thread.provider_session_id.clone());
    match session_id {
        Some(id) => session(plan.decision().view, thread_id, &id),
        None => Ok(None),
    }
}

fn provider<'a>(
    plan: &PlanBuilder<'a>,
    command_id: &CommandId,
    command_type: &str,
    instance: &ProviderInstanceId,
) -> Result<&'a ProviderFacts, Error> {
    plan.decision()
        .facts
        .providers
        .get(instance)
        .ok_or_else(|| {
            policy::refused(
                command_id,
                command_type,
                format!("Provider instance {instance} is not available."),
            )
        })
}

fn driver<'a>(
    plan: &PlanBuilder<'a>,
    command_id: &CommandId,
    command_type: &str,
    instance: &ProviderInstanceId,
) -> Result<&'a ProviderDriverKind, Error> {
    provider(plan, command_id, command_type, instance)?
        .driver
        .as_ref()
        .ok_or_else(|| {
            policy::refused(
                command_id,
                command_type,
                format!("Provider instance {instance} is not available."),
            )
        })
}

fn capabilities<'a>(
    plan: &PlanBuilder<'a>,
    command_id: &CommandId,
    command_type: &str,
    instance: &ProviderInstanceId,
) -> Result<&'a OrchestrationV2ProviderCapabilities, Error> {
    provider(plan, command_id, command_type, instance)?
        .capabilities
        .as_deref()
        .ok_or_else(|| {
            policy::refused(
                command_id,
                command_type,
                format!("Provider instance {instance} is not available."),
            )
        })
}

/// The session a new provider thread of `instance` runs in: the instance's shared one, or a
/// new one for the thread (`providerSessionIdFor`).
pub fn provider_session_id(
    plan: &mut PlanBuilder<'_>,
    instance: &ProviderInstanceId,
    thread_id: &ThreadId,
) -> Result<ProviderSessionId, Error> {
    let command_id = plan.decision().context.command_id.clone();
    let shared = plan
        .decision()
        .facts
        .providers
        .get(instance)
        .and_then(|facts| facts.capabilities.as_deref())
        .ok_or_else(|| match &command_id {
            Some(command_id) => policy::refused(
                command_id,
                COMMAND,
                format!("Provider instance {instance} is not available."),
            ),
            None => Error::Projection {
                thread_id: thread_id.clone(),
                cause: Some(format!("Provider instance {instance} is not available.")),
            },
        })?
        .sessions
        .supports_multiple_provider_threads_per_session;
    if shared {
        return Ok(ids::shared_provider_session(instance));
    }
    let id = plan.allocate(IdRequest::ProviderSession {
        provider_instance_id: instance,
        thread_id,
    });
    ProviderSessionId::new(id.as_str()).map_err(|_| invalid_id(thread_id, "provider session", &id))
}

/// The model or effort change a new run brings, measured from the latest run the timeline shows
/// through its message or its handoff row, so that dividers always chain. `fallback` stands in
/// when there is none (`modelSwitchSince`).
pub fn model_switch_since(
    plan: &PlanBuilder<'_>,
    thread_id: &ThreadId,
    selection: &ModelSelection,
    fallback: Option<&ModelSelection>,
) -> Result<Option<OrchestrationV2ModelSwitch>, Error> {
    let view = plan.decision().view;
    let mut previous = None;
    view.each_run_from_latest(thread_id, |run| {
        let anchors = run.context_handoff_id.is_some()
            || view
                .run_items_of_type(thread_id, &run.id, "user_message")?
                .iter()
                .any(|item| is_shown_prompt(item, run))
            || view
                .turn_item(&ids::user_turn_item(&run.user_message_id))?
                .is_some_and(|item| is_shown_prompt(&item, run));
        if !anchors {
            return Ok(ControlFlow::Continue(()));
        }
        previous = Some(run.model_selection.clone());
        Ok(ControlFlow::Break(()))
    })?;
    Ok(previous
        .or_else(|| fallback.cloned())
        .filter(|from| !thread_state::model_selections_equal(from, selection))
        .map(|from| OrchestrationV2ModelSwitch {
            from,
            to: selection.clone(),
        }))
}

/// Whether `item` is the run's prompt as the timeline shows it.
fn is_shown_prompt(item: &OrchestrationV2TurnItem, run: &OrchestrationV2Run) -> bool {
    let OrchestrationV2TurnItem::UserMessage(item) = item else {
        return false;
    };
    item.message_id == run.user_message_id
        && !(item.input_intent == Intent::QueuedTurn && item.status == ItemStatus::Pending)
        && !item.message_id.as_str().starts_with("async-answer:")
        && !thread_state::is_compaction_command(&item.text, !item.attachments.is_empty())
}

/// `{workStartedAt}` of a run a wake or an agent's message starts: the run that started last
/// keeps the elapsed time going (`wakeWorkStartedAt`).
fn command_work_started_at(
    plan: &PlanBuilder<'_>,
    command: &MessageDispatch,
) -> Result<Option<DateTimeUtc>, Error> {
    wake_work_started_at(
        plan.decision().view,
        &command.thread_id,
        &WakeTrigger {
            wake: command.notification.is_some()
                || command.delegated_completion.is_some()
                || command.restart_continuation_of_run_id.is_some(),
            created_by: command.created_by,
            creation_source: command.creation_source,
            sender_thread_id: command.sender_thread_id.as_ref(),
            delivery: Delivery::Immediate,
        },
    )
}

/// How the message that starts a run reached it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Delivery {
    Immediate,
    /// The queue moved on by itself after a run ended.
    AutomaticQueue,
    /// A person released the queue.
    ExplicitQueue,
}

pub(super) struct WakeTrigger<'a> {
    /// A notification, a delegated completion or a restart continuation.
    pub wake: bool,
    pub created_by: OrchestrationV2Actor,
    pub creation_source: OrchestrationV2CreationSource,
    pub sender_thread_id: Option<&'a ThreadId>,
    pub delivery: Delivery,
}

pub(super) fn wake_work_started_at(
    view: &View<'_>,
    thread_id: &ThreadId,
    trigger: &WakeTrigger<'_>,
) -> Result<Option<DateTimeUtc>, Error> {
    let from_own_child = trigger.created_by == OrchestrationV2Actor::Agent
        && trigger.creation_source == OrchestrationV2CreationSource::Mcp
        && match trigger.sender_thread_id {
            Some(sender) => match trigger.delivery {
                Delivery::AutomaticQueue => true,
                Delivery::Immediate => view.has_app_owned_child(thread_id, sender)?,
                Delivery::ExplicitQueue => false,
            },
            None => false,
        };
    if !trigger.wake && !from_own_child {
        return Ok(None);
    }
    Ok(view
        .last_started_run(thread_id)?
        .and_then(|run| run.work_started_at.or(run.started_at)))
}

/// What tells a follow-up to the run's provider threads apart from the thread's own.
pub(super) struct Lineage {
    pub runs: Vec<OrchestrationV2Run>,
    pub prompts: Vec<OrchestrationV2TurnItem>,
    pub boundary: u64,
}

impl Lineage {
    pub(super) fn of(
        view: &View<'_>,
        thread_id: &ThreadId,
        provider_threads: &[OrchestrationV2ProviderThread],
    ) -> Result<Self, Error> {
        let mut ordinals: Vec<u64> = provider_threads
            .iter()
            .filter_map(|thread| thread.first_run_ordinal)
            .collect();
        // A schedule that launched the thread sent its first run.
        ordinals.push(1);
        let (runs, prompts) = view.context_lineage(thread_id, &ordinals)?;
        let boundary = thread_state::context_boundary_ordinal(&runs, &prompts);
        Ok(Self {
            runs,
            prompts,
            boundary,
        })
    }

    pub(super) fn predates_boundary(&self, thread: &OrchestrationV2ProviderThread) -> bool {
        self.boundary > 0
            && thread
                .first_run_ordinal
                .is_none_or(|first| first < self.boundary)
    }

    /// A fresh-session schedule run started the thread's side conversation.
    pub(super) fn started_by_scheduled_fresh_run(
        &self,
        thread: &OrchestrationV2ProviderThread,
    ) -> bool {
        let fresh = |run| thread_state::is_scheduled_fresh_run(run, &self.prompts);
        let task = |run| thread_state::scheduled_run_task_id(run, &self.prompts);
        self.runs
            .iter()
            .filter(|run| Some(run.ordinal) == thread.first_run_ordinal)
            .any(|run| {
                fresh(run)
                    // It sent its first run without fresh context; once another run continued
                    // that session, the session is the thread's.
                    || (run.ordinal == 1
                        && thread.last_run_ordinal == Some(1)
                        && self.runs.iter().any(|other| {
                            other.status != RunStatus::Queued
                                && !queue::cancelled_before_start(other)
                                && fresh(other)
                                && task(other) == task(run)
                        }))
            })
    }

    /// The provider thread the thread's own conversation goes on in.
    fn conversation(
        &self,
        thread: &OrchestrationV2AppThread,
        provider_threads: &[OrchestrationV2ProviderThread],
    ) -> Option<OrchestrationV2ProviderThread> {
        let active = provider_threads
            .iter()
            .find(|candidate| Some(&candidate.id) == thread.active_provider_thread_id.as_ref())?;
        // A session from before a clear can become active again on its updates.
        if !self.started_by_scheduled_fresh_run(active) && !self.predates_boundary(active) {
            return Some(active.clone());
        }
        let mut own: Vec<_> = provider_threads
            .iter()
            .filter(|candidate| {
                candidate.app_thread_id.as_ref() == Some(&thread.id)
                    && candidate.owner_node_id.is_none()
                    && candidate.last_run_ordinal.is_some()
                    && !self.predates_boundary(candidate)
                    && !self.started_by_scheduled_fresh_run(candidate)
            })
            .collect();
        own.sort_by_key(|candidate| std::cmp::Reverse(candidate.last_run_ordinal));
        Some(own.first().copied().unwrap_or(active).clone())
    }
}

/// The provider thread a new run of the message would go on in.
fn dispatch_provider_thread(
    plan: &PlanBuilder<'_>,
    thread: &OrchestrationV2AppThread,
    runs: &[OrchestrationV2Run],
    command: &MessageDispatch,
    fresh_context: bool,
) -> Result<Option<OrchestrationV2ProviderThread>, Error> {
    let threads = plan.provider_threads(&thread.id)?;
    if fresh_context || command.notification.is_some() {
        return Ok(active_provider_thread(thread, &threads));
    }
    let lineage = Lineage::of(plan.decision().view, &thread.id, &threads)?;
    let parent_run = command
        .delegated_completion
        .as_ref()
        .map(|completion| &completion.parent_run_id);
    Ok(continued_provider_thread(
        &lineage, thread, &threads, runs, parent_run,
    ))
}

/// The one wakes and fresh starts act on.
pub(super) fn active_provider_thread(
    thread: &OrchestrationV2AppThread,
    threads: &[OrchestrationV2ProviderThread],
) -> Option<OrchestrationV2ProviderThread> {
    threads
        .iter()
        .find(|candidate| Some(&candidate.id) == thread.active_provider_thread_id.as_ref())
        .cloned()
}

/// The one a message goes on in: a delegated task's completion returns to the session its
/// dispatching run ran on.
pub(super) fn continued_provider_thread(
    lineage: &Lineage,
    thread: &OrchestrationV2AppThread,
    threads: &[OrchestrationV2ProviderThread],
    runs: &[OrchestrationV2Run],
    parent_run: Option<&RunId>,
) -> Option<OrchestrationV2ProviderThread> {
    let parent = parent_run
        .and_then(|id| find(runs, id))
        .and_then(|run| run.provider_thread_id.as_ref())
        .and_then(|id| threads.iter().find(|candidate| candidate.id == *id));
    match parent {
        Some(parent) if !lineage.predates_boundary(parent) => Some(parent.clone()),
        _ => lineage.conversation(thread, threads),
    }
}

/// The selection a queued message with no model of its own joins: the last queued pick.
fn queue_tail_model_selection(
    view: &View<'_>,
    thread: &OrchestrationV2AppThread,
    runs: &[OrchestrationV2Run],
) -> Result<ModelSelection, Error> {
    let messages = queued_messages(view, runs)?;
    Ok(queue::queued_runs_in_delivery_order(runs, &messages)
        .into_iter()
        .rfind(|run| {
            !messages.iter().any(|message| {
                message.id == run.user_message_id && follows_current_conversation(message)
            })
        })
        .map_or_else(
            || thread.model_selection.clone(),
            |run| run.model_selection.clone(),
        ))
}

fn queued_messages(view: &View<'_>, runs: &[OrchestrationV2Run]) -> Result<Vec<Message>, Error> {
    let mut messages = Vec::new();
    for run in runs.iter().filter(|run| run.status == RunStatus::Queued) {
        messages.extend(view.message(&run.user_message_id)?);
    }
    Ok(messages)
}

/// The driver when the instance runs `/goal` natively.
pub(super) fn goal_driver<'a>(
    plan: &PlanBuilder<'a>,
    command_id: &CommandId,
    command_type: &str,
    instance: &ProviderInstanceId,
) -> Result<Option<&'a str>, Error> {
    let driver = driver(plan, command_id, command_type, instance)?.as_str();
    Ok(match driver {
        "antigravity" => {
            let turns = &capabilities(plan, command_id, command_type, instance)?.turns;
            (turns.supports_native_goals == Some(true)).then_some(driver)
        }
        "codex" | "claudeAgent" => Some(driver),
        _ => None,
    })
}

/// An unsupported goal control would become a new objective in the provider.
pub(super) fn ensure_goal_command_supported(
    plan: &PlanBuilder<'_>,
    command_id: &CommandId,
    command_type: &str,
    (text, attachments): (&str, &[ChatAttachment]),
    instance: &ProviderInstanceId,
) -> Result<(), Error> {
    let goal = policy::parse_goal_command(text, attachments);
    let Some(goal) = goal.filter(|goal| *goal != GoalCommand::Set) else {
        return Ok(());
    };
    let cause = match goal_driver(plan, command_id, command_type, instance)? {
        Some("antigravity") => {
            "Antigravity accepts /goal followed by an objective. Interrupt the running turn, then ask Antigravity to stop the current goal."
        }
        Some("claudeAgent") if matches!(goal, GoalCommand::Pause | GoalCommand::Resume) => {
            "Claude goals cannot be paused or resumed. Send /goal clear to remove the goal."
        }
        _ => return Ok(()),
    };
    Err(policy::refused(command_id, command_type, cause))
}

/// The mode of a message with a delivery intent (`resolveMessageDispatchIntent`).
fn resolve_intent(
    plan: &PlanBuilder<'_>,
    thread_id: &ThreadId,
    runs: &[OrchestrationV2Run],
    requested: Mode,
    intent: Option<DeliveryIntent>,
) -> Result<Mode, Error> {
    let view = plan.decision().view;
    let mode = match intent {
        None => requested,
        Some(intent) => match runs.iter().rev().find(|run| is_active(run)) {
            None => Mode::Start,
            Some(run) => match intent {
                DeliveryIntent::Steer => Mode::Steer(run.id.clone()),
                DeliveryIntent::Restart => Mode::Restart(run.id.clone()),
                DeliveryIntent::Auto => {
                    // A run can be active before its provider turn starts or after it
                    // finishes; input sent in those gaps waits in the queue.
                    let turns = run_turns(view, thread_id, &run.id)?;
                    if matches!(run.status, RunStatus::Preparing | RunStatus::Starting)
                        || running_turn(&turns, run).is_none()
                    {
                        Mode::Queue
                    } else {
                        let session = run_session(plan, thread_id, run)?;
                        let turns = session.as_ref().map(|session| &session.capabilities.turns);
                        match turns {
                            Some(turns) if turns.supports_active_steering => {
                                Mode::Steer(run.id.clone())
                            }
                            Some(turns)
                                if !turns.supports_queued_messages
                                    && turns.supports_steering_by_interrupt_restart =>
                            {
                                Mode::Restart(run.id.clone())
                            }
                            _ => Mode::Queue,
                        }
                    }
                }
            },
        },
    };
    let Mode::Steer(target_id) = &mode else {
        return Ok(mode);
    };
    let Some(target) = find(runs, target_id) else {
        return Ok(mode);
    };
    // Compaction and sign-out cannot accept steers.
    if view
        .message(&target.user_message_id)?
        .is_some_and(|message| is_maintenance(&message))
    {
        return Ok(Mode::Queue);
    }
    // A provider that can neither steer nor restart its turn takes the message after it.
    let session = if is_active(target) {
        run_session(plan, thread_id, target)?
    } else {
        None
    };
    Ok(match session {
        Some(session)
            if !session.capabilities.turns.supports_active_steering
                && policy::provider_switch_waits_for_turn(&session.capabilities.turns) =>
        {
            Mode::Queue
        }
        _ => mode,
    })
}

/// Whether a scheduled task's send may join the target turn as it is: not one that waits on a
/// request, compacts, would restart or interrupt tools for it, would switch model, or runs while
/// the user holds the queue.
pub(super) fn unattended_steer_allowed(
    plan: &PlanBuilder<'_>,
    thread_id: &ThreadId,
    runs: &[OrchestrationV2Run],
    target_id: &RunId,
    selection: &ModelSelection,
    has_attachments: bool,
) -> Result<bool, Error> {
    let view = plan.decision().view;
    let Some(target) = find(runs, target_id).filter(|run| run.status == RunStatus::Running) else {
        return Ok(false);
    };
    let takes_steers = view
        .message(&target.user_message_id)?
        .is_some_and(|message| !is_maintenance(&message))
        && running_turn(&run_turns(view, thread_id, &target.id)?, target).is_some()
        && !pending_request(view, thread_id)?
        && !runs
            .iter()
            .any(|run| run.status == RunStatus::Queued && run.queue_held == Some(true))
        && thread_state::model_selections_equal(&target.model_selection, selection);
    let Some(session) = run_session(plan, thread_id, target)?.filter(|_| takes_steers) else {
        return Ok(false);
    };
    let turns = &session.capabilities.turns;
    Ok(turns.supports_active_steering
        && turns.active_steering_interrupts_tools != Some(true)
        && !(has_attachments && turns.active_steering_accepts_attachments == Some(false)))
}

/// A wake about a delegated child's question that no longer needs an answer.
fn is_stale_question_wake(
    plan: &PlanBuilder<'_>,
    command: &MessageDispatch,
) -> Result<bool, Error> {
    stale_question_wake(
        plan.decision().view,
        &command.thread_id,
        &command.message_id,
        command.notification.as_ref(),
    )
}

/// The same for a message already queued.
pub(super) fn stale_question_wake(
    view: &View<'_>,
    thread_id: &ThreadId,
    message_id: &MessageId,
    notification: Option<&OrchestrationV2Notification>,
) -> Result<bool, Error> {
    let Some(notification) = notification else {
        return Ok(false);
    };
    let OrchestrationV2NotificationSource::DelegatedTask(source) = &notification.source else {
        return Ok(false);
    };
    if notification.outcome != Outcome::Updated {
        return Ok(false);
    }
    let mut task = None;
    for id in &source.task_ids {
        task = view
            .subagent(id)?
            .filter(|task| task.thread_id == *thread_id);
        if task.is_some() {
            break;
        }
    }
    // An unknown task gives no evidence that the question is obsolete.
    let Some(task) = task else {
        return Ok(false);
    };
    if matches!(
        task.status,
        ItemStatus::Completed
            | ItemStatus::Failed
            | ItemStatus::Cancelled
            | ItemStatus::Interrupted
    ) {
        return Ok(true);
    }
    // The linked task's follower withdraws its wake when the request closes there.
    let Some(child) = &task.child_thread_id else {
        return Ok(task.remote_child.is_none());
    };
    let prefix = format!("message:delegated-task-question:{}:", thread_id);
    let asked = message_id.as_str().strip_prefix(prefix.as_str());
    Ok(!view
        .open_records::<OrchestrationV2RuntimeRequest>(child, "request")?
        .iter()
        .any(|request| {
            request.kind.as_str() == "user_input"
                && request.status == RequestStatus::Pending
                && asked == Some(request.id.as_str())
        }))
}

/// A completion's result was steered into a run that ended without reading it.
pub(crate) fn is_undelivered_mailbox_steer(
    view: &View<'_>,
    thread_id: &ThreadId,
    message: &Message,
) -> Result<bool, Error> {
    if message.delegated_completion.is_none() {
        return Ok(false);
    }
    let Some(run_id) = &message.run_id else {
        return Ok(false);
    };
    let Some(run) = view.run(thread_id, run_id)? else {
        return Ok(false);
    };
    if run.user_message_id == message.id {
        return Ok(false);
    }
    let turns = run_turns(view, thread_id, run_id)?;
    Ok(is_terminal(&run)
        || thread_state::latest_provider_turn_for_attempt(&turns, run.active_attempt_id.as_ref())
            .is_some_and(|turn| turn.status == TurnStatus::Completed))
}

/// Whether the thread has a name from before its first message.
fn has_title_set(thread: &OrchestrationV2AppThread, seed: &str) -> bool {
    if thread.title_renamed == Some(true) {
        return true;
    }
    let title = thread.title.trim();
    // A generated placeholder ends in "thread <number>".
    let placeholder = title
        .rsplit_once(" thread ")
        .is_some_and(|(_, n)| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
    thread.forked_from.is_none()
        && thread.lineage.side_chat != Some(true)
        && !title.is_empty()
        && title != "New thread"
        && !placeholder
        && title != seed.trim()
}

/// Whether every message the user sent so far was a `/compact` or `/logout`.
fn only_maintenance_history(view: &View<'_>, thread_id: &ThreadId) -> Result<bool, Error> {
    let mut sent = false;
    let mut prompted = false;
    view.each_message_from_latest(thread_id, |message| {
        if message.role.as_str() != "user" {
            return ControlFlow::Continue(());
        }
        sent = true;
        if is_maintenance(message) {
            ControlFlow::Continue(())
        } else {
            prompted = true;
            ControlFlow::Break(())
        }
    })?;
    Ok(sent && !prompted)
}

/// The run that reports for the message: the one that started the task it continues.
fn continued_task(
    plan: &PlanBuilder<'_>,
    command: &MessageDispatch,
    runs: &[OrchestrationV2Run],
) -> Result<Option<NodeId>, Error> {
    let view = plan.decision().view;
    let source_id = command.restart_continuation_of_run_id.as_ref().or_else(|| {
        command
            .steer_follow_up_of_run_id
            .as_ref()
            .filter(|_| command.delegated_completion.is_none())
    });
    let source = match source_id {
        Some(id) => find(runs, id),
        None => runs.iter().find(|run| {
            command.sender_thread_id.as_ref() == Some(&command.thread_id) && is_active(run)
        }),
    };
    let Some(source) = source else {
        return Ok(None);
    };
    // A source cut mid-turn still owes its own report.
    let turns = run_turns(view, &command.thread_id, &source.id)?;
    if command.restart_continuation_of_run_id.is_none()
        || !super::restart_note::is_note_source(source, &turns)
    {
        return Ok(source.delegated_task_id.clone());
    }
    let started: Vec<&RunId> = source
        .restart_cancelled_background_work
        .iter()
        .flatten()
        .filter(|work| super::restart_note::is_awaited(work))
        .map(|work| work.run_id.as_ref().unwrap_or(&source.id))
        .collect();
    if started.is_empty() || started.contains(&&source.id) {
        return Ok(source.delegated_task_id.clone());
    }
    let mut owner: Option<Rc<OrchestrationV2Run>> = None;
    for id in started {
        if let Some(run) = view.run(&command.thread_id, id)?.map(Rc::new)
            && owner
                .as_ref()
                .is_none_or(|owner| run.ordinal > owner.ordinal)
        {
            owner = Some(run);
        }
    }
    Ok(owner.map_or_else(
        || source.delegated_task_id.clone(),
        |run| run.delegated_task_id.clone(),
    ))
}

/// Refused when the message is too long for any provider, counted as the provider will see it.
pub(super) fn ensure_within_input_limit(
    command_id: &CommandId,
    command_type: &str,
    text: &str,
) -> Result<(), Error> {
    // UTF-16 units are never more than the bytes, so a short text needs no expansion count.
    let length = citations::expand_for_provider(text).encode_utf16().count();
    if length <= MAX_INPUT_CHARS {
        return Ok(());
    }
    Err(Error::CommandRejected {
        command_id: command_id.clone(),
        command_type: command_type.to_owned(),
        cause: Some(format!(
            "Message exceeds {} characters after expanding quotes (it has {}). Shorten it and try again.",
            grouped(MAX_INPUT_CHARS),
            grouped(length)
        )),
    })
}

/// `1234567` as `1,234,567`.
fn grouped(value: usize) -> String {
    let digits = value.to_string();
    let mut grouped = String::with_capacity(digits.len() + digits.len() / 3);
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index) % 3 == 0 {
            grouped.push(',');
        }
        grouped.push(digit);
    }
    grouped
}

pub(super) fn next_run_ordinal(plan: &PlanBuilder<'_>, thread_id: &ThreadId) -> Result<u64, Error> {
    Ok(queue::next_run_ordinal(&plan.run_window(thread_id, &[])?))
}

fn queue_position(run: &OrchestrationV2Run) -> u64 {
    run.queue_position.flatten().unwrap_or(run.ordinal)
}

/// Compaction matters only when the thread has used more than one provider.
pub(super) fn retired_by_compaction(
    view: &View<'_>,
    thread_id: &ThreadId,
    provider_threads: &[OrchestrationV2ProviderThread],
    lineage: &Lineage,
) -> Result<HashSet<ProviderThreadId>, Error> {
    let instances: HashSet<&str> = provider_threads
        .iter()
        .filter(|thread| {
            thread.app_thread_id.as_ref() == Some(thread_id) && thread.owner_node_id.is_none()
        })
        .map(|thread| thread.provider_instance_id.as_str())
        .collect();
    if instances.len() < 2 {
        return Ok(HashSet::new());
    }
    let compactions = view.turn_items_of_type(thread_id, "compaction")?;
    Ok(thread_state::provider_threads_retired_by_compaction(
        thread_id,
        provider_threads,
        &view.runs(thread_id)?,
        &lineage.prompts,
        &compactions,
    ))
}

/// The directory a new run works and checkpoints in.
fn run_cwd(
    plan: &PlanBuilder<'_>,
    thread: &OrchestrationV2AppThread,
    selection: &ModelSelection,
    session_cwd: Option<String>,
) -> Result<String, Error> {
    policy::checkpoint_cwd(plan.decision(), thread, selection)?
        .or(session_cwd)
        .or_else(|| thread.worktree_path.clone())
        .ok_or_else(|| Error::Projection {
            thread_id: thread.id.clone(),
            cause: Some("the run has no directory".to_owned()),
        })
}

/// The run of a new message, before it is queued or started.
fn new_run(
    message: &Outgoing<'_>,
    run_id: &RunId,
    ordinal: u64,
    provider_thread_id: &ProviderThreadId,
    now: DateTimeUtc,
) -> OrchestrationV2Run {
    let command = message.command;
    OrchestrationV2Run {
        id: run_id.clone(),
        thread_id: command.thread_id.clone(),
        ordinal,
        provider_instance_id: message.model_selection.instance_id.clone(),
        model_selection: message.model_selection.clone(),
        provider_thread_id: Some(provider_thread_id.clone()),
        user_message_id: command.message_id.clone(),
        root_node_id: None,
        active_attempt_id: None,
        status: RunStatus::Queued,
        queue_position: Some(None),
        queue_held: None,
        explicit_queue: None,
        steer_when_ready_run_id: None,
        requested_at: now,
        started_at: None,
        completed_at: None,
        checkpoint_id: None,
        context_handoff_id: None,
        restart_continuation_of_run_id: command.restart_continuation_of_run_id.clone(),
        manual_continuation_of_run_id: command.manual_continuation_of_run_id.clone(),
        usage_limit_continuation_of_run_id: command.usage_limit_continuation_of_run_id.clone(),
        delegated_task_id: message.continued_task.clone(),
        work_started_at: None,
        restart_cancelled_background_work: None,
        source_plan_ref: command.source_plan_ref.as_ref().map(|plan_ref| {
            OrchestrationV2RunSourcePlanRef {
                thread_id: plan_ref.thread_id.clone(),
                plan_id: plan_ref.plan_id.clone(),
            }
        }),
        delegated_completion: None,
        workspace_preparation: None,
        fresh_context: message.fresh_context.then_some(true),
        output_schema: message.output_schema.clone(),
        output: None,
    }
}

fn new_attempt(
    id: &RunAttemptId,
    run_id: &RunId,
    root_node_id: &NodeId,
    instance: &ProviderInstanceId,
    provider_thread_id: &ProviderThreadId,
    reason: AttemptReason,
    status: AttemptStatus,
) -> OrchestrationV2RunAttempt {
    OrchestrationV2RunAttempt {
        id: id.clone(),
        native_thread_id: None,
        run_id: run_id.clone(),
        attempt_ordinal: 1,
        root_node_id: root_node_id.clone(),
        provider_instance_id: instance.clone(),
        provider_thread_id: provider_thread_id.clone(),
        provider_turn_id: None,
        reason,
        status,
        started_at: None,
        completed_at: None,
        started_modes: None,
    }
}

fn new_root_node(
    id: &NodeId,
    thread_id: &ThreadId,
    run_id: &RunId,
    provider_thread_id: &ProviderThreadId,
    status: NodeStatus,
) -> OrchestrationV2ExecutionNode {
    OrchestrationV2ExecutionNode {
        id: id.clone(),
        thread_id: thread_id.clone(),
        run_id: Some(run_id.clone()),
        parent_node_id: None,
        root_node_id: id.clone(),
        kind: OrchestrationV2ExecutionNodeKind::RootTurn,
        status,
        counts_for_run: true,
        provider_thread_id: Some(provider_thread_id.clone()),
        provider_turn_id: None,
        native_item_ref: None,
        runtime_request_id: None,
        checkpoint_scope_id: None,
        started_at: None,
        completed_at: None,
    }
}

/// The stored message of a command, saying `text`.
fn conversation_message(
    command: &MessageDispatch,
    text: String,
    delegated_completion: Option<OrchestrationV2ConversationMessageDelegatedCompletion>,
    notification: Option<OrchestrationV2Notification>,
    now: DateTimeUtc,
) -> Message {
    Message {
        notification,
        created_by: command.created_by,
        creation_source: command.creation_source,
        scheduled_task_id: command.scheduled_task_id.clone(),
        follows_thread_selection: None,
        sender_thread_id: command.sender_thread_id.clone(),
        linked_sender: command.linked_sender.clone(),
        idle_compaction: command.idle_compaction.clone(),
        workflow_script: None,
        id: command.message_id.clone(),
        thread_id: command.thread_id.clone(),
        run_id: None,
        node_id: None,
        role: OrchestrationV2LatestVisibleMessageSummaryRole::User,
        text,
        context: command.context.clone(),
        attachments: command.attachments.clone(),
        media_sizes: None,
        streaming: false,
        created_at: now,
        updated_at: now,
        delegated_completion,
    }
}

/// The message of a run of its own.
fn new_message(
    message: &Outgoing<'_>,
    run_id: &RunId,
    node_id: &NodeId,
    now: DateTimeUtc,
) -> Message {
    let mut row = conversation_message(
        message.command,
        message.text.clone(),
        message.delegated_completion.clone(),
        message.notification.clone(),
        now,
    );
    row.follows_thread_selection = message.follows_thread_selection.then(Default::default);
    row.run_id = Some(run_id.clone());
    row.node_id = Some(node_id.clone());
    row
}

/// The timeline row of a message.
#[allow(clippy::too_many_arguments)]
pub(super) fn user_message_item(
    message: &Message,
    id: TurnItemId,
    run_id: &RunId,
    node_id: &NodeId,
    provider_thread_id: &ProviderThreadId,
    ordinal: u64,
    intent: Intent,
    status: ItemStatus,
    now: DateTimeUtc,
) -> OrchestrationV2TurnItemUserMessage {
    OrchestrationV2TurnItemUserMessage {
        deferred_work: None,
        tool_non_execution_kind: None,
        tool_surface: None,
        tool_icon: None,
        tool_source: None,
        id,
        thread_id: message.thread_id.clone(),
        run_id: Some(run_id.clone()),
        node_id: Some(node_id.clone()),
        provider_thread_id: Some(provider_thread_id.clone()),
        provider_turn_id: None,
        native_item_ref: None,
        parent_item_id: None,
        ordinal,
        status,
        title: None,
        started_at: Some(now),
        completed_at: (status == ItemStatus::Completed).then_some(now),
        updated_at: now,
        created_by: message.created_by,
        creation_source: message.creation_source,
        r#type: lit::UserMessage,
        message_id: message.id.clone(),
        scheduled_task_id: message.scheduled_task_id.clone(),
        sender_thread_id: message.sender_thread_id.clone(),
        linked_sender: message.linked_sender.clone(),
        idle_compaction: message.idle_compaction.clone(),
        workflow_script: None,
        fresh_context: None,
        input_intent: intent,
        text: message.text.clone(),
        text_omitted: None,
        context: message.context.clone(),
        attachments: message.attachments.clone(),
        model_switch: None,
    }
}

/// The tasks a completion's notification row names.
pub(super) fn notification_tasks(
    plan: &PlanBuilder<'_>,
    thread_id: &ThreadId,
    message: &Message,
) -> Result<Vec<OrchestrationV2Subagent>, Error> {
    match &message.delegated_completion {
        Some(completion) => plan
            .decision()
            .view
            .run_subagents(thread_id, &completion.parent_run_id),
        None => Ok(Vec::new()),
    }
}

/// The plan the run implements is done with.
fn complete_source_plan(
    plan: &mut PlanBuilder<'_>,
    source: Option<&OrchestrationV2PlanArtifactProposedPlan>,
) -> Result<(), Error> {
    let Some(source) = source else {
        return Ok(());
    };
    let mut completed = source.clone();
    completed.status = PlanStatus::Completed;
    let mut meta = plan.meta(&source.thread_id)?.node(&source.node_id);
    meta.run_id = source.run_id.clone();
    plan.push(
        meta,
        EventBody::PlanUpdated(Box::new(OrchestrationV2PlanArtifact::ProposedPlan(
            completed,
        ))),
    );
    Ok(())
}

/// The proposed plan `message.dispatch` implements.
fn source_plan(
    plan: &PlanBuilder<'_>,
    command: &MessageDispatch,
    thread: &OrchestrationV2AppThread,
) -> Result<Option<OrchestrationV2PlanArtifactProposedPlan>, Error> {
    let Some(plan_ref) = &command.source_plan_ref else {
        return Ok(None);
    };
    let found = plan
        .decision()
        .view
        .record::<OrchestrationV2PlanArtifact>("plan", plan_ref.plan_id.as_str())?;
    let found = match found {
        Some(OrchestrationV2PlanArtifact::ProposedPlan(found))
            if found.thread_id == plan_ref.thread_id =>
        {
            found
        }
        _ => {
            return Err(refused(
                command,
                format!(
                    "Proposed plan {} does not exist on thread {}.",
                    plan_ref.plan_id, plan_ref.thread_id
                ),
            ));
        }
    };
    if plan
        .thread(&plan_ref.thread_id)?
        .is_some_and(|source| source.project_id != thread.project_id)
    {
        return Err(refused(
            command,
            format!(
                "Proposed plan {} belongs to a different project.",
                plan_ref.plan_id
            ),
        ));
    }
    if found.status != PlanStatus::Active {
        return Err(refused(
            command,
            format!("Proposed plan {} is not active.", found.id),
        ));
    }
    Ok(Some(found))
}

/// `notification.delivery.accept`: the provider took the wake.
fn accept_notification(
    plan: &mut PlanBuilder<'_>,
    command: &NotificationDeliveryAccept,
) -> Result<(), Error> {
    let view = plan.decision().view;
    let thread_id = &command.thread_id;
    let Some(thread) = plan.thread(thread_id)? else {
        return Err(policy::thread_not_found(thread_id));
    };
    // A wake whose run ended before this acceptance landed, still unread, stays undelivered so
    // it is offered again.
    let host = match plan
        .message(&command.message_id)?
        .and_then(|message| message.run_id)
    {
        Some(run_id) => view.run(thread_id, &run_id)?,
        None => None,
    };
    let unread_after_end = match host.filter(|run| is_terminal(run)) {
        Some(host) => view
            .turn_item(&ids::user_turn_item(&command.message_id))?
            .is_some_and(|item| {
                matches!(
                    &item,
                    OrchestrationV2TurnItem::Notification(item)
                        if item.run_id.as_ref() == Some(&host.id)
                            && matches!(item.status, ItemStatus::Pending | ItemStatus::Cancelled)
                )
            }),
        None => false,
    };
    let parent = if unread_after_end {
        None
    } else {
        delegation::accept_completion_delivery(plan, thread_id, &command.message_id)?
    };
    match parent {
        Some(run_id) => {
            plan.delegated_completion_only(&run_id);
            Ok(())
        }
        None => update_thread(plan, ThreadEvent::ThreadMetadataUpdated, &thread, None),
    }
}
