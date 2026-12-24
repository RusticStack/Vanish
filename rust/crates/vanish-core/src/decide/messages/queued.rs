//! A message that waits in the queue behind the run that holds the thread.

use vanish_contracts::{
    OrchestrationV2ThreadReference,
    MessageId, OrchestrationV2ContextHandoffStrategy, OrchestrationV2ConversationMessage as Message,
    OrchestrationV2ExecutionNodeStatus as NodeStatus, OrchestrationV2ProviderThread,
    OrchestrationV2ProviderThreadStatus as ProviderThreadStatus, OrchestrationV2Run,
    OrchestrationV2RunAttemptReason as AttemptReason, OrchestrationV2RunAttemptStatus as AttemptStatus,
    OrchestrationV2RunStatus as RunStatus, OrchestrationV2TurnItem,
    OrchestrationV2TurnItemStatus as ItemStatus, OrchestrationV2TurnItemUserMessage,
    OrchestrationV2UserMessageInputIntent as Intent, RunId, lit,
};

use super::*;
use crate::decide::items::TurnItemExt;
use crate::decide::{policy, stop, thread_state};

pub(super) struct Queued {
    /// The run the message waits behind.
    pub behind: OrchestrationV2Run,
    pub active_run: Option<OrchestrationV2Run>,
    pub worktree_missing: bool,
    pub steer_follow_up_source: Option<OrchestrationV2Run>,
    pub stopped_follow_up: bool,
    pub steer_when_ready: Option<RunId>,
    pub stop: Option<QueuedRunStop>,
    /// Held runs this send releases.
    pub released: Vec<RunId>,
    pub worktree_setup_unresolved: bool,
    pub sent_by_user: bool,
    pub preserve_queue_hold: bool,
}

pub(super) fn queue_run(
    plan: &mut PlanBuilder<'_>,
    message: Outgoing<'_>,
    queued: Queued,
) -> Result<(), Error> {
    let command = message.command;
    let thread_id = &command.thread_id;
    let selection = &message.model_selection;
    let instance = &selection.instance_id;
    let view = plan.decision().view;
    let now = plan.decision().now;
    let provider_threads = plan.provider_threads(thread_id)?;
    let queue_thread = match &message.active_provider_thread {
        Some(thread) => Some(thread.clone()),
        None => provider_threads
            .iter()
            .find(|candidate| Some(&candidate.id) == queued.behind.provider_thread_id.as_ref())
            .cloned(),
    };
    let Some(queue_thread) = queue_thread else {
        return Err(refused(
            command,
            format!(
                "Active run {} has no provider thread for queued dispatch.",
                queued.behind.id
            ),
        ));
    };
    let ordinal = next_run_ordinal(plan, thread_id)?;
    let run_id = ids::run(thread_id, ordinal);
    let target = if message.fresh_context {
        None
    } else if *instance == queue_thread.provider_instance_id {
        Some(queue_thread)
    } else {
        let lineage = Lineage::of(view, thread_id, &provider_threads)?;
        let retired = retired_by_compaction(view, thread_id, &provider_threads, &lineage)?;
        thread_state::root_provider_threads_for_provider(
            thread_id,
            &provider_threads,
            &lineage.runs,
            &lineage.prompts,
            instance,
            &retired,
        )
        .first()
        .map(|found| (*found).clone())
    };
    let facts = provider(plan, &command.command_id, COMMAND, instance)?;
    let driver = driver(plan, &command.command_id, COMMAND, instance)?;
    let session = match target.as_ref().and_then(|t| t.provider_session_id.as_ref()) {
        Some(id) => session(view, thread_id, id)?,
        None => None,
    };
    let capabilities = match &session {
        Some(session) => &session.capabilities,
        None => facts
            .capabilities
            .as_deref()
            .ok_or_else(|| {
                refused(
                    command,
                    format!("Provider instance {instance} is not available."),
                )
            })?,
    };
    policy::ensure_queued_messages(&policy::Check {
        command_id: &command.command_id,
        command_type: COMMAND,
        provider_instance_id: instance,
        capabilities,
    })?;
    let new_thread = target.is_none();
    let provider_thread = match target {
        Some(target) => target,
        None => OrchestrationV2ProviderThread {
            // Queue delivery can derive this reservation again after an upgrade.
            id: ids::provider_thread(driver, None, &format!("pending:{run_id}")),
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
        },
    };
    let attempt_id = ids::run_attempt(&run_id, 1);
    let root_node_id = ids::root_node(&run_id);
    let scope = if queued.behind.status == RunStatus::Preparing || queued.worktree_missing {
        None
    } else {
        let cwd = run_cwd(
            plan,
            &message.thread,
            selection,
            session.as_ref().map(|session| session.cwd.clone()),
        )?;
        Some(runs::root_run_scope(
            plan,
            thread_id,
            &run_id,
            &root_node_id,
            &provider_thread.id,
            cwd,
        ))
    };
    let queued_runs = || {
        message
            .runs
            .iter()
            .filter(|run| run.status == RunStatus::Queued)
    };
    let queue_is_held = queued_runs().any(|run| run.queue_held == Some(true));
    // Card answers and fresh task occurrences must not inherit another message's hold. Stop on
    // the active turn still holds answers, scheduled runs and buffered wakes.
    let skips_inherited_hold = match &queued.active_run {
        Some(active) if !queued.worktree_setup_unresolved && queue_is_held => {
            let joins = (queued.sent_by_user && queued.preserve_queue_hold)
                || (command.created_by == OrchestrationV2Actor::Agent
                    && command.creation_source == OrchestrationV2CreationSource::Provider)
                || (message.fresh_context
                    && command.scheduled_task_id.is_some()
                    && command.scheduled_task_id.as_ref().map(|id| id.as_str())
                        == thread_state::scheduled_run_task_id(
                            active,
                            &view.run_items_of_type(thread_id, &active.id, "user_message")?,
                        )
                        .map(|id| id.as_str()));
            joins && !view.stop_reached(thread_id, &active.id)?
        }
        _ => false,
    };
    let user_item = ids::user_turn_item(&command.message_id);
    let existing = view.turn_item(&user_item)?.filter(|item| {
        match item {
            OrchestrationV2TurnItem::UserMessage(item) => item.message_id == command.message_id,
            _ => command.steer_follow_up_of_run_id.is_some(),
        }
    });
    // A declined steer keeps its place: ahead of everything sent after it.
    let follow_up_position = match command.steer_follow_up_after_run_ordinal {
        Some(after) => {
            let steer_ordinal = existing.as_ref().map(|item| item.item_ordinal());
            let mut position = 0;
            for run in queued_runs() {
                let earlier = run.ordinal <= after || {
                    match (
                        steer_ordinal,
                        view.turn_item(&ids::user_turn_item(&run.user_message_id))?,
                    ) {
                        (Some(steer), Some(item)) => item.item_ordinal() < steer,
                        _ => false,
                    }
                };
                if earlier {
                    position = position.max(queue_position(run));
                }
            }
            Some(position + 1)
        }
        None => None,
    };
    let held = queued.worktree_missing
        || queued.stopped_follow_up
        || queued
            .steer_follow_up_source
            .as_ref()
            .is_some_and(|run| run.status == RunStatus::Cancelled)
        // A restart cancels its run; nobody knows whether the provider read the steer.
        || (queued.released.is_empty()
            && queue_is_held
            && !skips_inherited_hold
            && !queued.stop.as_ref().is_some_and(|stop| stop.skips_held_queue));
    let position = if queued.stop.is_some() {
        1
    } else {
        follow_up_position
            .unwrap_or_else(|| queued_runs().map(queue_position).max().unwrap_or(0) + 1)
    };
    let mut run = new_run(&message, &run_id, ordinal, &provider_thread.id, now);
    run.root_node_id = Some(root_node_id.clone());
    run.active_attempt_id = Some(attempt_id.clone());
    run.status = RunStatus::Queued;
    run.explicit_queue = command.explicit_queue;
    run.steer_when_ready_run_id = queued.steer_when_ready.clone();
    run.queue_held = held.then_some(true);
    run.queue_position = Some(Some(position));

    if new_thread {
        let meta = plan.meta(thread_id)?.instance(instance);
        plan.push(
            meta,
            EventBody::ProviderThreadUpdated(Box::new(provider_thread.clone())),
        );
    }
    let meta = plan
        .meta(thread_id)?
        .run(&run_id)
        .node(&root_node_id)
        .instance(instance);
    plan.push(meta, EventBody::RunCreated(Box::new(run)));
    if let Some(first) = follow_up_position {
        for behind in queued_runs().filter(|run| queue_position(run) >= first) {
            let mut bumped = behind.clone();
            if queued.released.contains(&bumped.id) {
                bumped.queue_held = Some(false);
            }
            bumped.queue_position = Some(Some(queue_position(behind) + 1));
            let meta = plan
                .meta(thread_id)?
                .run(&bumped.id)
                .instance(&bumped.provider_instance_id);
            plan.push(meta, EventBody::RunUpdated(Box::new(bumped)));
        }
    }
    complete_source_plan(plan, message.source_plan.as_ref())?;
    let attempt = new_attempt(
        &attempt_id,
        &run_id,
        &root_node_id,
        instance,
        &provider_thread.id,
        AttemptReason::Initial,
        AttemptStatus::Pending,
    );
    let meta = plan
        .meta(thread_id)?
        .run(&run_id)
        .node(&root_node_id)
        .instance(instance);
    plan.push(meta, EventBody::RunAttemptCreated(Box::new(attempt)));
    let mut node = new_root_node(
        &root_node_id,
        thread_id,
        &run_id,
        &provider_thread.id,
        NodeStatus::Pending,
    );
    node.checkpoint_scope_id = scope.as_ref().map(|scope| scope.id.clone());
    let meta = plan
        .meta(thread_id)?
        .run(&run_id)
        .node(&root_node_id)
        .instance(instance);
    plan.push(meta, EventBody::NodeUpdated(Box::new(node)));
    if let Some(scope) = scope {
        let meta = plan
            .meta(thread_id)?
            .run(&run_id)
            .node(&root_node_id)
            .instance(instance);
        plan.push(meta, EventBody::CheckpointScopeCreated(Box::new(scope)));
    }
    let text = new_message(&message, &run_id, &root_node_id, now);
    let row_of = text.clone();
    let meta = plan
        .meta(thread_id)?
        .run(&run_id)
        .node(&root_node_id)
        .instance(instance);
    plan.push(meta, EventBody::MessageUpdated(Box::new(text)));
    // The steer that now waits for its own turn keeps its row.
    let requeued = match existing {
        Some(OrchestrationV2TurnItem::UserMessage(mut item)) => {
            item.run_id = Some(run_id.clone());
            item.node_id = Some(root_node_id.clone());
            item.provider_thread_id = Some(provider_thread.id.clone());
            item.provider_turn_id = None;
            item.input_intent = Intent::QueuedTurn;
            item.status = ItemStatus::Pending;
            item.started_at = None;
            item.completed_at = None;
            item.updated_at = now;
            Some(item)
        }
        Some(OrchestrationV2TurnItem::Notification(item))
            if item.run_id == command.steer_follow_up_of_run_id =>
        {
            let mut row = user_message_item(
                &row_of,
                item.id.clone(),
                &run_id,
                &root_node_id,
                &provider_thread.id,
                item.ordinal,
                Intent::QueuedTurn,
                ItemStatus::Pending,
                now,
            );
            row.native_item_ref = item.native_item_ref.clone();
            row.parent_item_id = item.parent_item_id.clone();
            row.title = item.title.clone();
            row.started_at = None;
            row.fresh_context = None;
            Some(Box::new(row))
        }
        _ => None,
    };
    if let Some(item) = requeued {
        let meta = plan
            .meta(thread_id)?
            .run(&run_id)
            .node(&root_node_id)
            .instance(instance);
        plan.push(
            meta,
            EventBody::TurnItemUpdated(Box::new(OrchestrationV2TurnItem::UserMessage(item))),
        );
    }
    match queued.stop {
        Some(stop) => stop::stop_for_queued_command(
            plan,
            &stop::QueuedStop {
                command_id: &command.command_id,
                thread_id,
                queued_run_id: &run_id,
                target_run_id: Some(&stop.run_id),
                reason: stop.reason,
                stopped_by: command
                    .linked_sender
                    .as_ref()
                    .map(|sender| OrchestrationV2ThreadReference {
                        thread_id: sender.thread_id.clone(),
                        environment_id: Some(sender.environment_id.clone()),
                        title: Some(sender.title.clone()),
                    })
                    .or_else(|| {
                        command.sender_thread_id.as_ref().map(|thread_id| {
                            OrchestrationV2ThreadReference {
                                thread_id: thread_id.clone(),
                                environment_id: None,
                                title: None,
                            }
                        })
                    }),
            },
        ),
        None => Ok(()),
    }
}
