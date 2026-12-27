//! Starting the next queued run, and failing one that cannot start. These are the server's own
//! writes: no command and no receipt. The dispatcher writes each step's plan and asks again, inside
//! one transaction.

use std::collections::HashSet;

use vanish_contracts::{
    CommandId, DateTimeUtc, MonitorNotificationSource,
    MonitorNotificationSourcePullRequestSectionOutcome as Outcome, OrchestrationV2AppThread,
    OrchestrationV2ContextHandoffStrategy as Strategy, OrchestrationV2ContextSourcePoint,
    OrchestrationV2ContextTransfer as Transfer,
    OrchestrationV2ContextTransferResolution as Resolution,
    OrchestrationV2ContextTransferResolutionMember1 as PortableResolution,
    OrchestrationV2ContextTransferResolutionMember2 as DeltaResolution,
    OrchestrationV2ContextTransferStatus as TransferStatus,
    OrchestrationV2ContextTransferType as TransferType,
    OrchestrationV2ConversationMessage as Message,
    OrchestrationV2DomainEventThreadArchivedType as ThreadEvent, OrchestrationV2ExecutionNode,
    OrchestrationV2ExecutionNodeStatus as NodeStatus, OrchestrationV2Notification,
    OrchestrationV2NotificationSource, OrchestrationV2ProviderFailureClass as FailureClass,
    OrchestrationV2ProviderSessionDetached, OrchestrationV2ProviderSessionStatus as SessionStatus,
    OrchestrationV2ProviderThread, OrchestrationV2ProviderThreadStatus as ProviderThreadStatus,
    OrchestrationV2Run, OrchestrationV2RunAttempt,
    OrchestrationV2RunAttemptStatus as AttemptStatus, OrchestrationV2RunStatus as RunStatus,
    OrchestrationV2ThreadLaunchWorkspaceStrategy as Workspace, OrchestrationV2TurnItem,
    OrchestrationV2TurnItemError, OrchestrationV2TurnItemHandoff,
    OrchestrationV2TurnItemStatus as ItemStatus, OrchestrationV2UserMessageInputIntent as Intent,
    ProviderInstanceId, RunId, ThreadId, lit,
};

use super::commands::{disabled_for_project, model_selection};
use super::{cancel_queued_run, queued_runs_in_delivery_order};
use crate::decide::handoff::{self, Prepare, provider_handoff};
use crate::decide::messages::{self, Delivery, Lineage, WakeTrigger};
use crate::decide::{
    Decision, PlanBuilder, items::TurnItemExt, limit_recovery, notification, policy,
    provider_switch, pull_requests, runs, thread_state,
};
use crate::ids;
use crate::model::{EffectRequest, EffectStatus, Error, EventBody, IdRequest, PendingEffect, Plan};
use crate::sessions::bridge::{Failure, provider_failure};
use vanish_github::watch::{Wake, combine};

const COMMAND: &str = "message.dispatch";
const FRESH_CONTEXT_DETACH_REASON: &str = "Started a fresh session.";
const CHANGED_DETACH_REASON: &str = "Provider or model selection changed.";

/// Why the queue is asked, as the run that just ended or the person waiting tells it.
#[derive(Debug, Clone, Default)]
pub(crate) struct QueueStart {
    /// Start this queued run, not the next one.
    pub queued_run_id: Option<RunId>,
    pub latest_run_ended: bool,
    pub user_started: bool,
}

#[derive(Debug)]
pub(crate) enum QueueStep {
    /// Nothing more to do after writing this.
    Done(Plan),
    /// Write this, then ask again.
    Again(Plan),
    /// A wake that is old news was dropped: write, then ask again for the next run.
    Dropped(Plan),
    /// A failed provider left some runs unheld: write, then ask once more with nothing named.
    Rerun(Plan),
    /// A rewind of the workspace has to settle first.
    AwaitEffect { effect_id: String, run_id: RunId },
}

fn nothing() -> Result<QueueStep, Error> {
    Ok(QueueStep::Done(Plan::default()))
}

fn is_active(run: &OrchestrationV2Run) -> bool {
    matches!(
        run.status,
        RunStatus::Preparing | RunStatus::Starting | RunStatus::Running | RunStatus::Waiting
    )
}

fn start_command_id(run_id: &RunId) -> Result<CommandId, Error> {
    let id = format!("command:system:start-queued:{run_id}");
    CommandId::new(id.as_str()).map_err(|_| Error::StoredRecord {
        table: "runs",
        cause: format!("no command id can name the run {run_id}"),
    })
}

/// The thread's queue as one read: the window of runs and the queued runs' messages.
struct Queue {
    runs: Vec<OrchestrationV2Run>,
    messages: Vec<Message>,
}

impl Queue {
    fn read(decision: &Decision<'_>, thread_id: &ThreadId, keep: &[&RunId]) -> Result<Self, Error> {
        let view = decision.view;
        let runs = view.run_window(thread_id, keep)?;
        let mut messages = Vec::new();
        for run in runs.iter().filter(|run| run.status == RunStatus::Queued) {
            messages.extend(view.message(&run.user_message_id)?);
        }
        Ok(Self { runs, messages })
    }

    fn message_of(&self, run: &OrchestrationV2Run) -> Option<&Message> {
        self.messages
            .iter()
            .find(|message| message.id == run.user_message_id)
    }

    fn queued(&self, run_id: &RunId) -> Option<&OrchestrationV2Run> {
        self.runs
            .iter()
            .find(|run| run.id == *run_id && run.status == RunStatus::Queued)
    }
}

/// One step of starting the thread's queue.
pub(crate) fn step(
    decision: &Decision<'_>,
    thread_id: &ThreadId,
    start: &QueueStart,
) -> Result<QueueStep, Error> {
    let view = decision.view;
    let now = decision.now;
    let Some(thread) = view.thread(thread_id)? else {
        return nothing();
    };
    // A thread waiting to move, moving or moved starts nothing more here.
    let moving = thread
        .handoff
        .as_ref()
        .is_some_and(|handoff| handoff::state_name(Some(handoff)) != Some("failed"));
    if thread.archived_at.is_some() || thread.deleted_at.is_some() || moving {
        return nothing();
    }
    let live = view.live_runs(thread_id)?;
    if !live
        .iter()
        .any(|run| run.status == RunStatus::Queued && run.queue_held != Some(true))
        || live.iter().any(is_active)
    {
        return nothing();
    }
    let keep: Vec<&RunId> = start.queued_run_id.iter().collect();
    let queue = Queue::read(decision, thread_id, &keep)?;
    if queue.runs.iter().any(is_active) {
        return nothing();
    }
    if let Some(plan) = stale_question_wakes(decision, thread_id, &queue)? {
        return Ok(QueueStep::Again(plan));
    }
    // A message picked to start after a rewind goes before the lanes.
    if start.queued_run_id.is_none()
        && let Some(selected) = &decision.context.deferred_start
        && queue.queued(selected).is_some()
    {
        return nothing();
    }
    let watch_messages = if queue.messages.iter().any(|message| {
        pull_requests::stamps(message.notification.as_ref())
            .next()
            .is_some()
    }) {
        view.monitor_messages(thread_id)?
    } else {
        Vec::new()
    };
    let next = match &start.queued_run_id {
        Some(id) => queue.queued(id),
        None => queued_runs_in_delivery_order(&queue.runs, &queue.messages)
            .into_iter()
            .find(|run| {
                run.queue_held != Some(true)
                    && !pull_requests::wake_awaits_read(
                        &thread,
                        &watch_messages,
                        queue.message_of(run),
                    )
            }),
    };
    let Some(stored_run) = next else {
        return nothing();
    };
    // Its old text must not go out, nor may what was written after it overtake it.
    if start.queued_run_id.is_none() && decision.context.edited.contains(&stored_run.id) {
        return nothing();
    }
    if pull_requests::wake_is_stale(&thread, &watch_messages, queue.message_of(stored_run)) {
        let mut plan = PlanBuilder::new(decision);
        cancel_queued_run(&mut plan, thread_id, &stored_run.id)?;
        return Ok(QueueStep::Dropped(plan.finish()));
    }
    // A wake that outlived some of its pull requests tells only the current ones.
    if let Some(message) = queue.message_of(stored_run)
        && let Some(mut wake) = current_watch_wake(&thread, &watch_messages, message)
    {
        wake.updated_at = now;
        let mut plan = PlanBuilder::new(decision);
        let meta = plan.meta(thread_id)?.of_run(stored_run);
        plan.push(meta, EventBody::MessageUpdated(Box::new(wake)));
        return Ok(QueueStep::Again(plan.finish()));
    }
    let Some(message) = queue.message_of(stored_run).cloned() else {
        return Err(Error::Projection {
            thread_id: thread_id.clone(),
            cause: Some(format!(
                "Queued run {} is missing projection state.",
                stored_run.id
            )),
        });
    };

    let selection = model_selection(Some(&message), &thread.model_selection, stored_run);
    let mut queued = stored_run.clone();
    queued.model_selection = selection.clone();
    queued.provider_instance_id = selection.instance_id.clone();
    let instance = selection.instance_id.clone();

    // A limited provider would fail and consume every waiting message.
    if usage_limit_holds(
        decision,
        thread_id,
        &instance,
        (!start.user_started).then_some(now),
    )? {
        return nothing();
    }
    // Failed worktree creation would run queued work in the project checkout.
    let ended_run_id = match hold_after_failure(decision, &thread, &queue, &queued, start)? {
        Held::Held(step) => return Ok(step),
        Held::Go { ended_run_id } => ended_run_id,
    };

    let command_id = start_command_id(&queued.id)?;
    let (Some(root_node_id), Some(attempt_id), Some(stored_thread_id)) = (
        queued.root_node_id.clone(),
        queued.active_attempt_id.clone(),
        queued.provider_thread_id.clone(),
    ) else {
        return Err(policy::refused(
            &command_id,
            COMMAND,
            format!("Queued run {} is missing execution identity.", queued.id),
        ));
    };
    let missing = || {
        policy::refused(
            &command_id,
            COMMAND,
            format!("Queued run {} is missing projection state.", queued.id),
        )
    };
    let root_node: OrchestrationV2ExecutionNode = view
        .record("node", root_node_id.as_str())?
        .ok_or_else(missing)?;
    let attempt: OrchestrationV2RunAttempt = view
        .record("attempt", attempt_id.as_str())?
        .ok_or_else(missing)?;
    let mut plan = PlanBuilder::new(decision);
    let provider_threads = plan.provider_threads(thread_id)?;
    let stored_thread = provider_threads
        .iter()
        .find(|candidate| candidate.id == stored_thread_id)
        .cloned()
        .ok_or_else(missing)?;
    let stored_scope = match &root_node.checkpoint_scope_id {
        Some(id) => Some(
            view.record::<vanish_contracts::OrchestrationV2CheckpointScope>("scope", id.as_str())?
                .ok_or_else(missing)?,
        ),
        None => None,
    };
    let legacy_item = view
        .run_items_of_type(thread_id, &queued.id, "user_message")?
        .into_iter()
        .find_map(|item| match item {
            OrchestrationV2TurnItem::UserMessage(item) if item.message_id == message.id => {
                Some(item)
            }
            _ => None,
        });
    // A scheduled delivery starts on the thread's current pick, so /goal must suit it.
    messages::ensure_goal_command_supported(
        &plan,
        &command_id,
        COMMAND,
        (&message.text, &message.attachments),
        &instance,
    )?;

    let unavailable = || {
        policy::refused(
            &command_id,
            COMMAND,
            format!("Provider instance {instance} is not available."),
        )
    };
    let facts = decision
        .facts
        .providers
        .get(&instance)
        .ok_or_else(unavailable)?;
    let driver = facts.driver.clone().ok_or_else(unavailable)?;
    let capabilities = facts.capabilities.clone().ok_or_else(unavailable)?;

    let follows_current = messages::follows_current_conversation(&message);
    let fresh = queued.fresh_context == Some(true);
    let transfers = view.context_transfers(thread_id)?;
    // A scheduled fresh run is a side conversation, so it must not drop the fork's context.
    let superseded_fork = (fresh && message.scheduled_task_id.is_none())
        .then(|| thread_state::pending_fork_transfer(&transfers, thread_id).cloned())
        .flatten();
    let lineage = Lineage::of(view, thread_id, &provider_threads)?;
    let parent_run = message
        .delegated_completion
        .as_ref()
        .map(|completion| completion.parent_run_id.clone());
    let active = if fresh || message.notification.is_some() {
        messages::active_provider_thread(&thread, &provider_threads)
    } else {
        messages::continued_provider_thread(
            &lineage,
            &thread,
            &provider_threads,
            &queue.runs,
            parent_run.as_ref(),
        )
    };
    let boundary = if fresh {
        queued.ordinal
    } else {
        lineage.boundary
    };
    // Read at delivery: another instance may have compacted since this run reserved its session.
    let retired = messages::retired_by_compaction(view, thread_id, &provider_threads, &lineage)?;
    let predates = |thread: &OrchestrationV2ProviderThread| {
        boundary > 0
            && thread
                .first_run_ordinal
                .is_none_or(|first| first < boundary)
    };
    // A run queued before a fresh run started is bound to the conversation that run left behind.
    let follows_latest = !fresh
        && (follows_current
            || stored_thread.provider_instance_id != instance
            || predates(&stored_thread)
            || retired.contains(&stored_thread.id)
            || (message.notification.is_none()
                && active.as_ref().is_some_and(|active| {
                    active.id != stored_thread.id
                        && lineage.started_by_scheduled_fresh_run(&stored_thread)
                        && !lineage.started_by_scheduled_fresh_run(active)
                })));
    let target = if follows_latest {
        match &active {
            Some(active) if active.provider_instance_id == instance && !predates(active) => {
                Some(active.clone())
            }
            _ => thread_state::root_provider_threads_for_provider(
                thread_id,
                &provider_threads,
                &lineage.runs,
                &lineage.prompts,
                &instance,
                &retired,
            )
            .first()
            .map(|thread| (*thread).clone()),
        }
    } else if fresh
        // The reserved row belongs to the instance the run queued on, which may have changed.
        && (stored_thread.provider_instance_id != instance
            || stored_thread.first_run_ordinal.is_some()
            || stored_thread.native_thread_ref.is_some())
    {
        None
    } else {
        Some(stored_thread.clone())
    };
    let queued_thread = match target {
        Some(target) => target,
        None => {
            // The queue reserved `pending:<run>`; another run may have taken it, and an edit that
            // moved the run to another instance of the driver must not replace that row.
            let native = if fresh {
                format!("pending:{}:fresh", queued.id)
            } else if stored_thread.provider_instance_id == instance {
                format!("pending:{}", queued.id)
            } else {
                format!("pending:{}:{instance}", queued.id)
            };
            OrchestrationV2ProviderThread {
                id: ids::provider_thread(&driver, None, &native),
                driver: driver.clone(),
                provider_instance_id: instance.clone(),
                provider_session_id: None,
                app_thread_id: Some(thread_id.clone()),
                owner_node_id: None,
                native_thread_ref: None,
                native_conversation_head_ref: None,
                status: ProviderThreadStatus::NotLoaded,
                first_run_ordinal: None,
                last_run_ordinal: None,
                handoff_ids: Vec::new(),
                forked_from: None,
                pending_background_tasks: Vec::new(),
                context_usage: None,
                native_metadata: None,
                goal: None,
                created_at: now,
                updated_at: now,
            }
        }
    };
    let changes_thread = Some(&queued_thread.id) != thread.active_provider_thread_id.as_ref()
        || queued_thread.provider_instance_id != thread.model_selection.instance_id;
    if changes_thread && let Some(request) = &thread.rollback_request_id {
        let pending = crate::store::reads::effects_by_command(view.conn(), request)?
            .into_iter()
            .find(|effect| matches!(effect.status, EffectStatus::Pending | EffectStatus::Running));
        if let Some(effect) = pending {
            return Ok(QueueStep::AwaitEffect {
                effect_id: effect.id,
                run_id: queued.id.clone(),
            });
        }
    }

    // Move the run's place after runs that started while it waited, to keep transcript and
    // checkpoint order.
    let ordinal = if view.has_prompted_run_after(thread_id, queued.ordinal)? {
        messages::next_run_ordinal(&plan, thread_id)?
    } else {
        queued.ordinal
    };

    let selection_changed =
        !thread_state::model_selections_equal(&thread.model_selection, &selection);
    let differs = active
        .as_ref()
        .is_some_and(|active| active.provider_instance_id != instance);
    // The picker may already have moved ahead of the native conversation.
    let switch_from_active = follows_current && differs;
    let switch = if selection_changed || switch_from_active {
        let mut current = thread.model_selection.clone();
        if switch_from_active && let Some(active) = &active {
            current.instance_id = active.provider_instance_id.clone();
        }
        Some(provider_switch::switch_plan(
            &mut plan, thread_id, &current, &selection,
        )?)
    } else {
        None
    };
    // Another provider is handed what ran since it last saw the thread, so a switch reads the
    // whole history.
    let all_runs: Vec<OrchestrationV2Run> =
        if differs || (selection_changed && thread.model_selection.instance_id != instance) {
            view.command_runs(thread_id)?.to_vec()
        } else {
            queue.runs.clone()
        };
    let sessions = view.provider_sessions(thread_id)?;
    let mut releasable: Vec<_> = sessions
        .iter()
        .filter(|session| {
            if matches!(
                session.status,
                SessionStatus::Stopped | SessionStatus::Error
            ) {
                return false;
            }
            let released = switch
                .as_ref()
                .is_some_and(|s| s.release_provider_session_ids.contains(&session.id));
            let left = fresh
                && active.as_ref().and_then(|a| a.provider_session_id.as_ref())
                    == Some(&session.id)
                && !session
                    .capabilities
                    .sessions
                    .supports_multiple_provider_threads_per_session;
            released || left
        })
        .collect();
    // A provider that takes its modes only as it starts has to start again for others, which would
    // end what still runs in it. Whoever asks for this message now is told so by the turn.
    if !fresh
        && !start.user_started
        && modes_end_work(decision, &thread, &queue, &queued, &queued_thread)?
    {
        for run in queue
            .runs
            .iter()
            .filter(|run| run.status == RunStatus::Queued)
        {
            hold(&mut plan, run)?;
        }
        return Ok(QueueStep::Done(plan.finish()));
    }
    // A busy session left behind by a user's fresh run would take turns outside the new
    // conversation, so it ends; a schedule's run leaves it up.
    let ends_busy = fresh && message.scheduled_task_id.is_none();
    let busy: HashSet<_> = releasable
        .iter()
        .filter(|session| !ends_busy && policy::session_has_background_work(decision, &session.id))
        .map(|session| session.id.clone())
        .collect();
    let restarts = switch.as_ref().is_some_and(|s| s.restart_and_resume);
    // Nobody waits on a queued start to refuse it. A handoff runs in its own session; a restart
    // would resume the busy session's native thread, so wait.
    if !busy.is_empty() && !fresh && restarts {
        for run in queue
            .runs
            .iter()
            .filter(|run| run.status == RunStatus::Queued)
        {
            hold(&mut plan, run)?;
        }
        return Ok(QueueStep::Done(plan.finish()));
    }
    releasable.retain(|session| !busy.contains(&session.id));
    let can_resume = !fresh
        && restarts
        && switch.as_ref().is_some_and(|s| s.instance_changed)
        && active
            .as_ref()
            .is_some_and(|active| active.native_thread_ref.is_some());
    let delivery_thread = match &active {
        Some(active) if can_resume => OrchestrationV2ProviderThread {
            status: active.status,
            native_thread_ref: active.native_thread_ref.clone(),
            native_conversation_head_ref: active.native_conversation_head_ref.clone(),
            native_metadata: active.native_metadata.clone(),
            ..queued_thread.clone()
        },
        _ => queued_thread.clone(),
    };

    let latest_handoff = all_runs
        .iter()
        .rfind(|run| thread_state::is_handoff_source_run(run));
    // A schedule's private run can be the latest here while the conversation is elsewhere.
    let needs_cover = !fresh
        && !can_resume
        && latest_handoff.is_some_and(|latest| differs || latest.provider_instance_id != instance);
    let turns = if needs_cover {
        view.provider_turns(thread_id)?.to_vec()
    } else {
        Vec::new()
    };
    let target_last = needs_cover
        .then(|| {
            thread_state::last_delivered_run_for_provider_thread(
                &all_runs,
                &turns,
                &queued_thread.id,
            )
        })
        .flatten();
    let covered: Vec<&OrchestrationV2Run> = match latest_handoff {
        Some(latest) if needs_cover => all_runs
            .iter()
            .filter(|run| {
                thread_state::is_handoff_source_run(run)
                    && run.ordinal >= boundary
                    && run.ordinal > target_last.map_or(0, |run| run.ordinal)
                    && run.ordinal <= latest.ordinal
            })
            .collect(),
        _ => Vec::new(),
    };
    let needs_full = delivery_thread.native_thread_ref.is_none();
    let inherited = if !fresh
        && !can_resume
        && needs_full
        && boundary == 0
        && (!covered.is_empty()
            || (differs && thread_state::pending_fork_transfer(&transfers, thread_id).is_none()))
    {
        handoff::inherited_history_items(view, &thread)?
    } else {
        Vec::new()
    };
    let from_instance = if covered.is_empty() {
        active
            .as_ref()
            .map(|active| active.provider_instance_id.clone())
    } else {
        latest_handoff.map(|run| run.provider_instance_id.clone())
    };
    let has_history = !covered.is_empty() || !inherited.is_empty();
    let handoff = match &from_instance {
        Some(from) if has_history => {
            let transfer_id = handoff::transfer_id(&plan, thread_id)?;
            let check = policy::Check {
                command_id: &command_id,
                command_type: COMMAND,
                provider_instance_id: &instance,
                capabilities: &capabilities,
            };
            let strategy = if needs_full {
                policy::ContextStrategy::FullThreadSummary
            } else {
                policy::ContextStrategy::DeltaContext
            };
            if let Err(error) = policy::ensure_context_handoff(&check, strategy) {
                return Ok(QueueStep::Done(fail(
                    decision,
                    thread_id,
                    start.queued_run_id.as_ref(),
                    &error,
                    true,
                )?));
            }
            let mut items = inherited;
            if !covered.is_empty() {
                items.extend(handoff::switch_history(view, thread_id, &covered)?);
            }
            let mut from_threads = Vec::new();
            if covered.is_empty() {
                from_threads.extend(active.as_ref().map(|active| active.id.clone()));
            } else {
                for id in covered
                    .iter()
                    .filter_map(|run| run.provider_thread_id.as_ref())
                {
                    if !from_threads.contains(id) {
                        from_threads.push(id.clone());
                    }
                }
            }
            let covered_ordinals = match (covered.first(), covered.last()) {
                (Some(first), Some(last)) => (first.ordinal, last.ordinal),
                _ => (1, 1),
            };
            let handoff = provider_handoff(
                decision.ids,
                &Prepare {
                    thread_id,
                    run_id: &queued.id,
                    to_provider_thread_id: &queued_thread.id,
                    to_instance: &instance,
                    now,
                },
                None,
                Some(transfer_id.clone()),
                from_threads,
                from,
                covered_ordinals,
                if needs_full {
                    Strategy::FullThreadSummary
                } else {
                    Strategy::DeltaSinceTargetLastSeen
                },
                &items,
                &all_runs,
            )?;
            Some((transfer_id, handoff))
        }
        _ => None,
    };

    // The thread may have moved between worktree and checkout while this message waited.
    let cwd = match &stored_scope {
        Some(scope) if Some(&scope.cwd) == thread.worktree_path.as_ref() => scope.cwd.clone(),
        _ => policy::checkpoint_cwd(decision, &thread, &selection)?
            .or_else(|| thread.worktree_path.clone())
            .ok_or_else(missing)?,
    };
    let reusable = stored_scope.filter(|scope| scope.cwd == cwd);
    let reused = reusable.is_some();
    let scope = match reusable {
        Some(scope) => scope,
        None => runs::root_run_scope(
            &mut plan,
            thread_id,
            &queued.id,
            &root_node_id,
            &queued_thread.id,
            cwd,
        ),
    };
    let scope_id = scope.id.clone();
    let kept_session = queued_thread.provider_session_id.clone().filter(|id| {
        !can_resume
            && !switch
                .as_ref()
                .is_some_and(|s| s.release_provider_session_ids.contains(id))
    });
    let session_id = match kept_session {
        Some(id) => id,
        None => messages::provider_session_id(&mut plan, &instance, thread_id)?,
    };
    let mut provider_thread = delivery_thread;
    provider_thread.provider_session_id = Some(session_id);
    provider_thread.status = if provider_thread.status == ProviderThreadStatus::Error {
        ProviderThreadStatus::Error
    } else {
        ProviderThreadStatus::NotLoaded
    };
    provider_thread.first_run_ordinal = queued_thread.first_run_ordinal.or(Some(ordinal));
    provider_thread.last_run_ordinal = Some(ordinal);
    provider_thread.handoff_ids = queued_thread.handoff_ids.clone();
    if let Some((_, handoff)) = &handoff
        && !provider_thread.handoff_ids.contains(&handoff.id)
    {
        provider_thread.handoff_ids.push(handoff.id.clone());
    }
    provider_thread.updated_at = now;

    // Resume can clear the hold before the stopped run ends; its Stop marker still makes the
    // drain explicit.
    let delivery = match &ended_run_id {
        Some(ended) if queued.queue_held != Some(true) => {
            let stopped = view
                .run_items_of_type(thread_id, ended, "run_interrupt_request")?
                .iter()
                .any(|item| *item.item_status() == ItemStatus::Completed);
            if stopped {
                Delivery::ExplicitQueue
            } else {
                Delivery::AutomaticQueue
            }
        }
        _ => Delivery::ExplicitQueue,
    };
    let work_started_at = messages::wake_work_started_at(
        view,
        thread_id,
        &WakeTrigger {
            wake: message.notification.is_some()
                || message.delegated_completion.is_some()
                || queued.restart_continuation_of_run_id.is_some(),
            created_by: message.created_by,
            creation_source: message.creation_source,
            sender_thread_id: message.sender_thread_id.as_ref(),
            delivery,
        },
    )?;
    let mut starting = queued.clone();
    starting.provider_thread_id = Some(queued_thread.id.clone());
    starting.ordinal = ordinal;
    starting.status = RunStatus::Starting;
    starting.queue_position = None;
    starting.started_at = None;
    starting.context_handoff_id = handoff.as_ref().map(|(_, handoff)| handoff.id.clone());
    if work_started_at.is_some() {
        starting.work_started_at = work_started_at;
    }

    let mut user_item = match legacy_item {
        Some(item) => *item,
        None => messages::user_message_item(
            &message,
            ids::user_turn_item(&message.id),
            &queued.id,
            &root_node_id,
            &queued_thread.id,
            ordinal * 100,
            Intent::QueuedTurn,
            ItemStatus::Completed,
            now,
        ),
    };
    if fresh {
        user_item.fresh_context = Some(true);
    }
    user_item.provider_thread_id = Some(queued_thread.id.clone());
    user_item.input_intent = Intent::QueuedTurn;
    user_item.status = ItemStatus::Completed;
    user_item.started_at = Some(now);
    user_item.completed_at = Some(now);
    user_item.updated_at = now;
    if handoff.is_none()
        && let Some(switched) = messages::model_switch_since(&plan, thread_id, &selection, None)?
    {
        user_item.model_switch = Some(switched);
    }

    let handoff_item = handoff.as_ref().map(|(_, handoff)| {
        let mut instances: Vec<ProviderInstanceId> = Vec::new();
        for run in &covered {
            if !instances.contains(&run.provider_instance_id) {
                instances.push(run.provider_instance_id.clone());
            }
        }
        if covered.is_empty()
            && let Some(from) = &from_instance
        {
            instances.push(from.clone());
        }
        let selections: indexmap::IndexMap<_, _> = covered
            .iter()
            .map(|run| {
                (
                    (&run.model_selection.instance_id, &run.model_selection.model),
                    run.model_selection.clone(),
                )
            })
            .collect();
        OrchestrationV2TurnItem::Handoff(Box::new(OrchestrationV2TurnItemHandoff {
            tool_non_execution_kind: None,
            tool_surface: None,
            tool_icon: None,
            tool_source: None,
            id: ids::run_signal_turn_item(
                &queued.id,
                &format!("context-handoff:{}", handoff.id.as_str()),
            ),
            thread_id: thread_id.clone(),
            run_id: Some(queued.id.clone()),
            node_id: Some(root_node_id.clone()),
            provider_thread_id: Some(queued_thread.id.clone()),
            provider_turn_id: None,
            native_item_ref: None,
            parent_item_id: None,
            ordinal: ordinal * 100 - 1,
            status: ItemStatus::Completed,
            title: Some("Provider handoff".to_owned()),
            started_at: Some(now),
            completed_at: Some(now),
            updated_at: now,
            r#type: Default::default(),
            context_handoff_id: handoff.id.clone(),
            from_provider_thread_ids: handoff.from_provider_thread_ids.clone(),
            to_provider_thread_id: handoff.to_provider_thread_id.clone(),
            from_provider_instance_ids: instances,
            to_provider_instance_id: instance.clone(),
            from_model_selections: Some(selections.into_values().collect()),
            to_model: Some(selection.model.clone()),
            strategy: handoff.strategy,
            summary: Some(handoff.summary_text.clone()),
        }))
    });

    let transfer = match &handoff {
        Some((id, handoff)) => {
            let attempts = view.run_attempts(thread_id)?;
            let point = |run: &OrchestrationV2Run| {
                thread_state::context_source_point_for_run(
                    thread_id,
                    &provider_threads,
                    &turns,
                    &attempts,
                    run,
                )
            };
            let source_point = match latest_handoff {
                Some(run) if !covered.is_empty() => point(run),
                _ => OrchestrationV2ContextSourcePoint {
                    thread_id: thread_id.clone(),
                    run_id: None,
                    checkpoint_id: None,
                    turn_item_id: None,
                    provider_thread_ref: None,
                    provider_turn_ref: None,
                },
            };
            let Some(from) = from_instance.clone() else {
                return Err(missing());
            };
            Some(Transfer {
                id: id.clone(),
                r#type: TransferType::ProviderHandoff,
                source_thread_id: thread_id.clone(),
                target_thread_id: thread_id.clone(),
                source_point,
                base_point: target_last.filter(|_| !needs_full).map(point),
                source_provider_instance_id: Some(from),
                source_token_usage: None,
                target_provider_instance_id: Some(instance.clone()),
                target_run_id: Some(queued.id.clone()),
                status: TransferStatus::Consumed,
                resolution: Some(if needs_full {
                    Resolution::Member1(PortableResolution {
                        strategy: Default::default(),
                        context_handoff_id: handoff.id.clone(),
                    })
                } else {
                    Resolution::Member2(DeltaResolution {
                        strategy: Default::default(),
                        context_handoff_id: handoff.id.clone(),
                    })
                }),
                created_by: message.created_by,
                error: None,
                created_at: now,
                updated_at: now,
                consumed_at: Some(now),
            })
        }
        None => None,
    };
    let tasks = messages::notification_tasks(&plan, thread_id, &message)?;

    if selection_changed {
        let kind = if instance == thread.provider_instance_id {
            ThreadEvent::ThreadModelSelectionUpdated
        } else {
            ThreadEvent::ThreadProviderSwitched
        };
        let mut changed = (*thread).clone();
        changed.provider_instance_id = instance.clone();
        changed.model_selection = selection.clone();
        changed.updated_at = now;
        messages::update_thread(&mut plan, kind, &changed, Some(&instance))?;
    }
    if let (Some(transfer), Some((_, handoff))) = (transfer, handoff) {
        let meta = plan.meta(thread_id)?.run(&queued.id).instance(&instance);
        plan.push(meta, EventBody::ContextTransferCreated(Box::new(transfer)));
        let meta = plan.meta(thread_id)?.run(&queued.id).instance(&instance);
        plan.push(meta, EventBody::ContextHandoffUpdated(Box::new(handoff)));
    }
    if let Some(mut superseded) = superseded_fork {
        superseded.status = TransferStatus::Superseded;
        superseded.error = Some("Superseded by a fresh session.".to_owned());
        superseded.updated_at = now;
        let meta = plan
            .meta(&superseded.target_thread_id.clone())?
            .run(&queued.id)
            .instance(&instance);
        plan.push(
            meta,
            EventBody::ContextTransferUpdated(Box::new(superseded)),
        );
    }
    let in_run = |plan: &mut PlanBuilder<'_>| -> Result<_, Error> {
        Ok(plan
            .meta(thread_id)?
            .run(&queued.id)
            .node(&root_node_id)
            .instance(&instance))
    };
    if let Some(item) = handoff_item {
        let meta = in_run(&mut plan)?;
        plan.push(meta, EventBody::TurnItemUpdated(Box::new(item)));
    }
    let detail = if fresh {
        FRESH_CONTEXT_DETACH_REASON
    } else {
        CHANGED_DETACH_REASON
    };
    for session in &releasable {
        let meta = plan
            .meta(thread_id)?
            .driver(&session.driver)
            .instance(&session.provider_instance_id);
        plan.push(
            meta,
            EventBody::ProviderSessionDetached(Box::new(OrchestrationV2ProviderSessionDetached {
                provider_session_id: session.id.clone(),
                detached_at: now,
                reason: Some(detail.to_owned()),
            })),
        );
    }
    if !reused || stored_thread.id != queued_thread.id || attempt.provider_instance_id != instance {
        let mut scope = scope.clone();
        scope.provider_thread_id = Some(queued_thread.id.clone());
        let meta = in_run(&mut plan)?;
        plan.push(meta, EventBody::CheckpointScopeCreated(Box::new(scope)));
        let mut node = root_node.clone();
        node.provider_thread_id = Some(queued_thread.id.clone());
        node.checkpoint_scope_id = Some(scope_id);
        let meta = in_run(&mut plan)?;
        plan.push(meta, EventBody::NodeUpdated(Box::new(node)));
        let mut attempt = attempt.clone();
        attempt.provider_instance_id = instance.clone();
        attempt.provider_thread_id = queued_thread.id.clone();
        let meta = in_run(&mut plan)?;
        plan.push(meta, EventBody::RunAttemptUpdated(Box::new(attempt)));
    }
    let meta = plan.meta(thread_id)?.instance(&instance);
    plan.push(
        meta,
        EventBody::ProviderThreadUpdated(Box::new(provider_thread)),
    );
    let row = notification::notification_turn_item(
        OrchestrationV2TurnItem::UserMessage(Box::new(user_item)),
        &message,
        &tasks,
    );
    let meta = in_run(&mut plan)?;
    plan.push(meta, EventBody::TurnItemUpdated(Box::new(row)));
    let meta = in_run(&mut plan)?;
    plan.push(meta, EventBody::RunUpdated(Box::new(starting)));

    for session in releasable {
        let carried = active.as_ref().filter(|active| {
            can_resume && active.provider_session_id.as_ref() == Some(&session.id)
        });
        plan.push_effect(PendingEffect {
            id: format!("effect:{command_id}:provider-session.detach:{}", session.id),
            command_id: command_id.clone(),
            thread_id: thread_id.clone(),
            request: EffectRequest::ProviderSessionDetach {
                provider_session_id: session.id.clone(),
                detail: Some(detail.to_owned()),
                revoke_mcp_credential: None,
                handoff_provider_thread: carried.map(|thread| Box::new(thread.clone())),
                handoff_run_id: carried.map(|_| queued.id.clone()),
            },
            available_at: None,
        });
    }
    // A restart can return this run to the queue after its earlier start effect was cancelled.
    let nonce = plan.allocate(IdRequest::Event);
    plan.push_effect(PendingEffect {
        id: format!(
            "effect:{command_id}:provider-turn.start:{}:{nonce}",
            queued.id
        ),
        command_id,
        thread_id: thread_id.clone(),
        request: EffectRequest::ProviderTurnStart {
            run_id: queued.id.clone(),
        },
        available_at: None,
    });
    Ok(QueueStep::Done(plan.finish()))
}

/// Whether `queued` runs in other modes than the busy session of its conversation, which would have
/// to start again for them.
fn modes_end_work(
    decision: &Decision<'_>,
    thread: &OrchestrationV2AppThread,
    queue: &Queue,
    queued: &OrchestrationV2Run,
    conversation: &OrchestrationV2ProviderThread,
) -> Result<bool, Error> {
    let session = conversation
        .provider_session_id
        .as_ref()
        .and_then(|id| decision.facts.sessions.get(id));
    let restarts = session.is_some_and(|session| {
        session.has_background_work
            && !session
                .provider_session
                .capabilities
                .sessions
                .supports_runtime_mode_switch_in_session
    });
    let last = thread_state::latest_executed_run(&queue.runs)
        .filter(|run| run.provider_thread_id.as_ref() == Some(&conversation.id))
        .and_then(|run| run.active_attempt_id.as_ref());
    let (true, Some(last)) = (restarts, last) else {
        return Ok(false);
    };
    let last: Option<OrchestrationV2RunAttempt> = decision.view.record("attempt", last.as_str())?;
    let modes = thread_state::run_modes(thread, queued.modes.as_ref());
    Ok(last
        .and_then(|attempt| attempt.started_modes)
        .is_some_and(|started| started != modes))
}

fn hold(plan: &mut PlanBuilder<'_>, run: &OrchestrationV2Run) -> Result<(), Error> {
    let mut held = run.clone();
    held.queue_held = Some(true);
    held.queue_held_for_run_id = None;
    let meta = plan
        .meta(&run.thread_id)?
        .run(&run.id)
        .instance(&run.provider_instance_id);
    plan.push(meta, EventBody::RunUpdated(Box::new(held)));
    Ok(())
}

/// Cancels queued wakes about questions that no longer need an answer.
fn stale_question_wakes(
    decision: &Decision<'_>,
    thread_id: &ThreadId,
    queue: &Queue,
) -> Result<Option<Plan>, Error> {
    let mut plan = PlanBuilder::new(decision);
    let mut any = false;
    for run in queue
        .runs
        .iter()
        .filter(|run| run.status == RunStatus::Queued)
    {
        let Some(message) = queue.message_of(run) else {
            continue;
        };
        // A child thread that cannot be read must not stop the parent's queue.
        let stale = match messages::stale_question_wake(
            decision.view,
            thread_id,
            &message.id,
            message.notification.as_ref(),
        ) {
            Ok(stale) => stale,
            Err(error) => {
                tracing::warn!(run = %run.id, %error, "queued task question wake not checked");
                false
            }
        };
        if stale {
            cancel_queued_run(&mut plan, thread_id, &run.id)?;
            any = true;
        }
    }
    Ok(any.then(|| plan.finish()))
}

/// A wake covering several pull requests, rebuilt from the ones still current; `None` when it
/// needs no change.
fn current_watch_wake(
    thread: &vanish_contracts::OrchestrationV2AppThread,
    watch_messages: &[Message],
    message: &Message,
) -> Option<Message> {
    let stamps: Vec<_> = pull_requests::stamps(message.notification.as_ref()).collect();
    if stamps.len() < 2 {
        return None;
    }
    let current: Vec<_> = stamps
        .iter()
        .filter(|stamp| !pull_requests::stamp_is_stale(thread, watch_messages, stamp))
        .map(|stamp| (*stamp).clone())
        .collect();
    if current.is_empty() || current.len() == stamps.len() {
        return None;
    }
    let wakes = current
        .iter()
        .map(|stamp| {
            stamp.section.as_ref().map(|section| Wake {
                text: section.text.clone(),
                outcome: match section.outcome {
                    Outcome::Completed => "completed",
                    Outcome::Failed => "failed",
                    _ => "updated",
                },
                summary: section.summary.clone(),
            })
        })
        .collect::<Option<Vec<_>>>()?;
    let wake = combine(wakes)?;
    let mut others = current;
    let mut first = others.remove(0);
    if others.is_empty() {
        first.section = None;
    }
    let mut rebuilt = message.clone();
    rebuilt.text = wake.text;
    rebuilt.notification = Some(OrchestrationV2Notification {
        source: OrchestrationV2NotificationSource::Monitor(Box::new(MonitorNotificationSource {
            kind: Default::default(),
            pull_request: Some(first),
            other_pull_requests: (!others.is_empty()).then_some(others),
        })),
        source_run_id: None,
        outcome: match wake.outcome {
            "completed" => Outcome::Completed,
            "failed" => Outcome::Failed,
            _ => Outcome::Updated,
        },
        summary: wake.summary,
        detail: None,
        threads: None,
    });
    Some(rebuilt)
}

/// The provider's latest run stopped on its usage limit and nothing ran after it. With `now`
/// (automatic starts) a run on another provider since does not lift a reported reset still ahead;
/// an unknown reset is lifted, as transient 429s are.
fn usage_limit_holds(
    decision: &Decision<'_>,
    thread_id: &ThreadId,
    instance: &ProviderInstanceId,
    now: Option<DateTimeUtc>,
) -> Result<bool, Error> {
    let view = decision.view;
    let Some(executed) = view.latest_executed_run_of(thread_id, instance)? else {
        return Ok(false);
    };
    let items = view.run_items_of_type(thread_id, &executed.id, "error")?;
    let session_error = view
        .provider_sessions(thread_id)?
        .iter()
        .filter(|session| session.provider_instance_id == *instance)
        .max_by_key(|session| session.updated_at)
        .and_then(|session| session.last_error.clone());
    if thread_state::usage_limit_blocked_run(
        std::slice::from_ref(&executed),
        &items,
        session_error.as_deref(),
    )
    .is_none()
    {
        return Ok(false);
    }
    if limit_recovery::latest_executed_run(view.conn(), thread_id)?
        .is_some_and(|latest| latest.id == executed.id)
    {
        return Ok(true);
    }
    let Some(now) = now else {
        return Ok(false);
    };
    Ok(
        thread_state::latest_root_provider_failure(&executed, &items)
            .and_then(|failure| failure.reset_at.as_ref())
            .and_then(Option::as_deref)
            .and_then(DateTimeUtc::parse)
            .is_some_and(|reset| reset > now),
    )
}

enum Held {
    Held(QueueStep),
    Go { ended_run_id: Option<RunId> },
}

/// Holds the queue when the run before it could not set up its workspace, the provider is turned
/// off, or the provider failed.
fn hold_after_failure(
    decision: &Decision<'_>,
    thread: &vanish_contracts::OrchestrationV2AppThread,
    queue: &Queue,
    queued: &OrchestrationV2Run,
    start: &QueueStart,
) -> Result<Held, Error> {
    let view = decision.view;
    let thread_id = &thread.id;
    let failed_run = thread_state::latest_executed_run(&queue.runs);
    let failure_class = match failed_run {
        Some(run) if start.latest_run_ended && run.status == RunStatus::Failed => {
            let items = view.run_items_of_type(thread_id, &run.id, "error")?;
            thread_state::latest_root_provider_failure(run, &items).map(|failure| failure.class)
        }
        _ => None,
    };
    let worktree_missing = failed_run.is_some_and(|run| {
        start.latest_run_ended
            && run.started_at.is_none()
            && matches!(run.workspace_preparation, Some(Workspace::Worktree(_)))
            && thread.worktree_path.is_none()
    });
    let disabled = disabled_for_project(
        &decision.facts.settings,
        &thread.project_id,
        &queued.provider_instance_id,
    );
    let provider_failed = failure_class.is_some_and(|class| class != FailureClass::ValidationError)
        && failed_run.is_some_and(|run| run.provider_instance_id == queued.provider_instance_id);
    if !(worktree_missing || disabled || provider_failed) {
        return Ok(Held::Go {
            ended_run_id: failed_run
                .filter(|_| start.latest_run_ended)
                .map(|run| run.id.clone()),
        });
    }
    // Holding the next fresh occurrence blocks every later tick of the same task.
    let failed_task = match failed_run {
        Some(run)
            if matches!(
                failure_class,
                Some(FailureClass::ProviderError | FailureClass::TransportError)
            ) =>
        {
            let items = view.run_items_of_type(thread_id, &run.id, "user_message")?;
            thread_state::scheduled_run_task_id(run, &items).map(ToOwned::to_owned)
        }
        _ => None,
    };
    let unheld: Vec<&RunId> = if worktree_missing || disabled {
        Vec::new()
    } else {
        queue
            .runs
            .iter()
            .filter(|run| {
                run.status == RunStatus::Queued
                    && run.queue_held != Some(true)
                    && queue.message_of(run).is_some_and(|message| {
                        messages::is_buffered_provider_notification(
                            message.created_by,
                            message.creation_source,
                            message.notification.as_ref(),
                            message.delegated_completion.is_some(),
                        ) || (run.fresh_context == Some(true)
                            && failed_task.is_some()
                            && message.scheduled_task_id == failed_task)
                    })
            })
            .map(|run| &run.id)
            .collect()
    };
    let mut plan = PlanBuilder::new(decision);
    for run in queue
        .runs
        .iter()
        .filter(|run| run.status == RunStatus::Queued && !unheld.contains(&&run.id))
    {
        hold(&mut plan, run)?;
    }
    Ok(Held::Held(if unheld.is_empty() {
        QueueStep::Done(plan.finish())
    } else {
        QueueStep::Rerun(plan.finish())
    }))
}

/// Ends the queued run that could not start, with the reason in the transcript.
pub(crate) fn fail(
    decision: &Decision<'_>,
    thread_id: &ThreadId,
    queued_run_id: Option<&RunId>,
    error: &Error,
    handoff_unsupported: bool,
) -> Result<Plan, Error> {
    let view = decision.view;
    let now = decision.now;
    let keep: Vec<&RunId> = queued_run_id.into_iter().collect();
    let queue = Queue::read(decision, thread_id, &keep)?;
    let queued = match queued_run_id {
        Some(id) => queue.queued(id),
        None => {
            let thread = view.thread(thread_id)?;
            queued_runs_in_delivery_order(&queue.runs, &queue.messages)
                .into_iter()
                .find(|run| {
                    run.queue_held != Some(true)
                        && !thread.as_ref().is_some_and(|thread| {
                            pull_requests::wake_awaits_read(thread, &[], queue.message_of(run))
                        })
                })
        }
    };
    let Some(queued) = queued else {
        return Ok(Plan::default());
    };
    let root_node: Option<OrchestrationV2ExecutionNode> = match &queued.root_node_id {
        Some(id) => view.record("node", id.as_str())?,
        None => None,
    };
    let attempt: Option<OrchestrationV2RunAttempt> = match &queued.active_attempt_id {
        Some(id) => view.record("attempt", id.as_str())?,
        None => None,
    };
    let provider_thread = view
        .provider_threads(thread_id)?
        .iter()
        .find(|thread| Some(&thread.id) == queued.provider_thread_id.as_ref())
        .cloned();
    let failure = provider_failure(&Failure {
        class: Some(if handoff_unsupported {
            FailureClass::ValidationError
        } else {
            FailureClass::Unknown
        }),
        message: Some(&error.receipt_message()),
        code: Some(if handoff_unsupported {
            "context_handoff_unsupported"
        } else {
            "queued_start_failed"
        }),
        retryable: None,
        reset_at: None,
    });
    let instance = &queued.provider_instance_id;
    let mut plan = PlanBuilder::new(decision);
    let node_id = root_node.as_ref().map(|node| node.id.clone());
    let meta = |plan: &mut PlanBuilder<'_>| -> Result<_, Error> {
        let mut meta = plan.meta(thread_id)?.run(&queued.id).instance(instance);
        meta.node_id = node_id.clone();
        Ok(meta)
    };
    // A steer that fell back to the queue keeps its item, hidden while queued: publish it again
    // so that a client holding only the newest page shows the prompt beside the error.
    for item in view.run_items_of_type(thread_id, &queued.id, "user_message")? {
        let OrchestrationV2TurnItem::UserMessage(mut user) = item else {
            continue;
        };
        user.status = ItemStatus::Failed;
        user.completed_at = Some(now);
        user.updated_at = now;
        let message = view.message(&user.message_id)?;
        let item = OrchestrationV2TurnItem::UserMessage(user);
        let item = match message {
            Some(message) if message.notification.is_some() => {
                notification::notification_turn_item(item, &message, &[])
            }
            _ => item,
        };
        let meta = meta(&mut plan)?;
        plan.push(meta, EventBody::TurnItemUpdated(Box::new(item)));
    }
    if let (Some(mut attempt), Some(_)) = (attempt, &root_node) {
        attempt.status = AttemptStatus::Failed;
        attempt.completed_at = Some(now);
        let meta = meta(&mut plan)?;
        plan.push(meta, EventBody::RunAttemptUpdated(Box::new(attempt)));
    }
    if let Some(mut node) = root_node.clone() {
        node.status = NodeStatus::Failed;
        node.completed_at = Some(now);
        let meta = meta(&mut plan)?;
        plan.push(meta, EventBody::NodeUpdated(Box::new(node)));
    }
    if let (Some(node), Some(provider_thread)) = (&root_node, &provider_thread) {
        let ordinal = plan.next_turn_item_ordinal(thread_id)?;
        let item = OrchestrationV2TurnItem::Error(Box::new(OrchestrationV2TurnItemError {
            tool_non_execution_kind: None,
            tool_surface: None,
            tool_icon: None,
            tool_source: None,
            id: ids::turn_item_from_provider_item(
                &provider_thread.driver,
                &format!("queued-start-failure:{}", queued.id),
            ),
            thread_id: thread_id.clone(),
            run_id: Some(queued.id.clone()),
            node_id: Some(node.id.clone()),
            provider_thread_id: Some(provider_thread.id.clone()),
            provider_turn_id: None,
            native_item_ref: None,
            parent_item_id: None,
            ordinal,
            status: ItemStatus::Failed,
            title: Some("Queued provider could not start".to_owned()),
            started_at: Some(now),
            completed_at: Some(now),
            updated_at: now,
            r#type: lit::Error,
            failure,
            retry: None,
        }));
        let meta = meta(&mut plan)?;
        plan.push(meta, EventBody::TurnItemUpdated(Box::new(item)));
    }
    let mut failed = queued.clone();
    failed.status = RunStatus::Failed;
    failed.queue_position = None;
    failed.completed_at = Some(now);
    let meta = meta(&mut plan)?;
    plan.push(meta, EventBody::RunUpdated(Box::new(failed)));
    Ok(plan.finish())
}
