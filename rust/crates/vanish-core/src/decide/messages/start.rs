//! A message that starts a run now, or prepares its workspace first.

use vanish_contracts::{
    OrchestrationV2ContextTransfer, OrchestrationV2ContextTransferStatus as TransferStatus,
    OrchestrationV2ExecutionNodeStatus as NodeStatus, OrchestrationV2ProviderSession,
    OrchestrationV2ProviderSessionDetached, OrchestrationV2ProviderSessionStatus as SessionStatus,
    OrchestrationV2ProviderThread, OrchestrationV2ProviderThreadStatus as ProviderThreadStatus,
    OrchestrationV2RunAttemptReason as AttemptReason,
    OrchestrationV2RunAttemptStatus as AttemptStatus, OrchestrationV2RunStatus as RunStatus,
    OrchestrationV2TurnItem, OrchestrationV2TurnItemCommandExecution,
    OrchestrationV2TurnItemStatus as ItemStatus, OrchestrationV2UserMessageInputIntent as Intent,
    lit,
};

use super::*;
use crate::decide::{handoff, notification, policy, provider_switch, thread_state};
use crate::model::PendingEffect;

const FRESH_CONTEXT_DETACH_REASON: &str = "Started a fresh session.";

pub(super) fn start_run(
    plan: &mut PlanBuilder<'_>,
    mut message: Outgoing<'_>,
) -> Result<(), Error> {
    let command = message.command;
    let thread_id = command.thread_id.clone();
    let selection = message.model_selection.clone();
    let instance = &selection.instance_id;
    let view = plan.decision().view;
    let now = plan.decision().now;
    // A scheduled fresh run is a side conversation, so it must not drop the fork's context.
    let supersedes_fork = message.fresh_context && command.scheduled_task_id.is_none();
    let transfers = view.context_transfers(&thread_id)?;
    let pending_fork: Option<OrchestrationV2ContextTransfer> =
        thread_state::pending_fork_transfer(&transfers, &thread_id).cloned();
    let merge_backs = thread_state::pending_merge_back_transfers(&transfers, &thread_id);
    let mut sources: Vec<_> = merge_backs.iter().map(|t| &t.source_thread_id).collect();
    sources.sort_by_key(|id| id.as_str());
    sources.dedup();
    if sources.len() > 1 {
        return Err(refused(
            command,
            format!("Thread {thread_id} has pending merge-back transfers from multiple forks."),
        ));
    }
    let pending_merge_back = !merge_backs.is_empty();
    let pending_fork_context = pending_fork.as_ref().filter(|_| !supersedes_fork);
    let thread_instance = message.thread.provider_instance_id.clone();
    let thread_selection = message.thread.model_selection.clone();
    if thread_instance != *instance
        || !thread_state::model_selections_equal(&thread_selection, &selection)
    {
        let kind = if thread_instance == *instance {
            ThreadEvent::ThreadModelSelectionUpdated
        } else {
            ThreadEvent::ThreadProviderSwitched
        };
        let mut changed = message.thread.clone();
        changed.provider_instance_id = instance.clone();
        changed.model_selection = selection.clone();
        changed.updated_at = now;
        update_thread(plan, kind, &changed, Some(instance))?;
    }
    if message.fresh_context && (pending_fork_context.is_some() || pending_merge_back) {
        return Err(refused(
            command,
            if pending_merge_back {
                "Send a message without /clear to apply the merged context first."
            } else {
                "A fresh session can't start while a fork or merge is still being applied."
            },
        ));
    }
    let ordinal = next_run_ordinal(plan, &thread_id)?;
    let run_id = ids::run(&thread_id, ordinal);
    let attempt_id = ids::run_attempt(&run_id, 1);
    let root_node_id = ids::root_node(&run_id);
    let active = message.active_provider_thread.clone();
    let switched_from = active
        .as_ref()
        .filter(|active| active.provider_instance_id != *instance);
    let is_switch = switched_from.is_some();
    let switch = match switched_from {
        Some(active) => {
            // Selection commands may already have updated the app thread, so the switch is
            // judged against the native thread's owner.
            let mut current = thread_selection.clone();
            current.instance_id = active.provider_instance_id.clone();
            Some(provider_switch::switch_plan(
                plan, &thread_id, &current, &selection,
            )?)
        }
        None => None,
    };
    let can_resume = !message.fresh_context
        && switched_from.is_some_and(|active| active.native_thread_ref.is_some())
        && switch
            .as_ref()
            .is_some_and(|switch| switch.restart_and_resume);
    let sessions = view.provider_sessions(&thread_id)?;
    let releasable: Vec<&OrchestrationV2ProviderSession> = sessions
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
            let fresh = message.fresh_context
                && active.as_ref().and_then(|a| a.provider_session_id.as_ref())
                    == Some(&session.id)
                && !session
                    .capabilities
                    .sessions
                    .supports_multiple_provider_threads_per_session;
            released || fresh
        })
        .collect();
    let mut sessions_to_detach = Vec::new();
    for session in releasable {
        if policy::session_has_background_work(plan.decision(), &session.id) {
            // A schedule has nobody to wait or press Stop: leave the session running.
            if message.fresh_context && command.scheduled_task_id.is_some() {
                continue;
            }
            // A handoff starts its own session, so the busy one stays up.
            if !message.fresh_context && !switch.as_ref().is_some_and(|s| s.restart_and_resume) {
                continue;
            }
            return Err(refused(
                command,
                if message.fresh_context {
                    "The current session is still running background agents or commands, and a fresh session would end them. Wait for them to finish, or press Stop, then send the message again."
                } else {
                    "The previous provider is still running background agents or commands, and switching would end them. Wait for them to finish, or press Stop, then send the message again."
                },
            ));
        }
        sessions_to_detach.push(session.clone());
    }
    let delegated_task_id = message.continued_task.clone();
    let work_started_at = command_work_started_at(plan, command)?;

    if pending_fork_context.is_some() || pending_merge_back || (is_switch && !message.fresh_context)
    {
        let start = ContextStart {
            command,
            import_destination: message.import_destination,
            model_selection: selection,
            modes: message.modes,
            ordinal,
            run_id,
            attempt_id,
            root_node_id,
            text: message.text,
            delegated_completion: message.delegated_completion,
            notification: message.notification,
            output_schema: message.output_schema,
            delegated_task_id,
            work_started_at,
            active_provider_thread: active,
            can_resume_across_instances: can_resume,
            sessions_to_detach,
            source_plan: message.source_plan,
        };
        return handoff::start_run_with_context(plan, &start);
    }

    let reusable = active.clone().filter(|_| !message.fresh_context);
    let driver = driver(plan, &command.command_id, COMMAND, instance)?;
    let session_id = match reusable
        .as_ref()
        .and_then(|r| r.provider_session_id.clone())
    {
        Some(id) => id,
        None => provider_session_id(plan, instance, &thread_id)?,
    };
    let provider_thread_id = reusable.as_ref().map_or_else(
        || ids::pending_provider_thread(driver, &attempt_id),
        |r| r.id.clone(),
    );
    let imported = if message.fresh_context {
        None
    } else {
        handoff::import_history_handoff(
            plan,
            &thread_id,
            &run_id,
            &provider_thread_id,
            instance,
            active
                .as_ref()
                .is_some_and(|a| a.native_thread_ref.is_some()),
        )?
    };
    let provider_thread = match reusable {
        Some(mut thread) => {
            thread.provider_session_id = Some(session_id.clone());
            thread.last_run_ordinal = Some(ordinal);
            if let Some(handoff) = &imported
                && !thread.handoff_ids.contains(&handoff.id)
            {
                thread.handoff_ids.push(handoff.id.clone());
            }
            thread.updated_at = now;
            thread
        }
        None => OrchestrationV2ProviderThread {
            id: provider_thread_id.clone(),
            driver: driver.clone(),
            provider_instance_id: instance.clone(),
            provider_session_id: Some(session_id.clone()),
            app_thread_id: Some(thread_id.clone()),
            owner_node_id: None,
            native_thread_ref: None,
            native_conversation_head_ref: None,
            status: ProviderThreadStatus::NotLoaded,
            first_run_ordinal: Some(ordinal),
            last_run_ordinal: Some(ordinal),
            handoff_ids: imported.iter().map(|handoff| handoff.id.clone()).collect(),
            forked_from: None,
            pending_background_tasks: Vec::new(),
            context_usage: None,
            native_metadata: None,
            goal: None,
            created_at: now,
            updated_at: now,
        },
    };
    if Some(&provider_thread.id) != message.thread.active_provider_thread_id.as_ref()
        || provider_thread.provider_instance_id != thread_selection.instance_id
    {
        policy::ensure_provider_can_change(
            plan.decision(),
            &command.command_id,
            COMMAND,
            &message.thread,
        )?;
    }
    let deferred = match &message.mode {
        Mode::Defer(strategy) => Some(strategy.clone()),
        _ => None,
    };
    let scope = if deferred.is_some() {
        None
    } else {
        let cwd = run_cwd(plan, &message.thread, &selection, None)?;
        Some(runs::root_run_scope(
            plan,
            &thread_id,
            &run_id,
            &root_node_id,
            &provider_thread_id,
            cwd,
        ))
    };
    let mut run = new_run(&message, &run_id, ordinal, &provider_thread_id, now);
    run.root_node_id = Some(root_node_id.clone());
    run.active_attempt_id = Some(attempt_id.clone());
    run.status = if deferred.is_some() {
        RunStatus::Preparing
    } else {
        RunStatus::Starting
    };
    run.context_handoff_id = imported.as_ref().map(|handoff| handoff.id.clone());
    run.workspace_preparation = deferred.clone().flatten();
    run.work_started_at = work_started_at;
    let attempt = new_attempt(
        &attempt_id,
        &run_id,
        &root_node_id,
        instance,
        &provider_thread_id,
        AttemptReason::Initial,
        AttemptStatus::Pending,
    );
    let mut node = new_root_node(
        &root_node_id,
        &thread_id,
        &run_id,
        &provider_thread_id,
        NodeStatus::Pending,
    );
    node.checkpoint_scope_id = scope.as_ref().map(|scope| scope.id.clone());
    let text = new_message(&message, &run_id, &root_node_id, now);
    let item_ordinal = plan.next_turn_item_ordinal(&thread_id)?;
    let mut item = user_message_item(
        &text,
        ids::user_turn_item(&command.message_id),
        &run_id,
        &root_node_id,
        &provider_thread_id,
        item_ordinal,
        Intent::TurnStart,
        ItemStatus::Completed,
        now,
    );
    item.fresh_context = message.fresh_context.then_some(true);
    if run.context_handoff_id.is_none() {
        item.model_switch = model_switch_since(plan, &thread_id, &selection, None)?;
    }
    let preparation = deferred.is_some().then(|| {
        OrchestrationV2TurnItem::CommandExecution(Box::new(preparation_item(
            ids::turn_item_from_provider_item(driver, &format!("workspace-preparation:{run_id}")),
            &thread_id,
            &run_id,
            &root_node_id,
            &provider_thread_id,
            item_ordinal + 1,
            now,
        )))
    });
    let tasks = notification_tasks(plan, &thread_id, &text)?;
    let row = notification::notification_turn_item(
        OrchestrationV2TurnItem::UserMessage(Box::new(item)),
        &text,
        &tasks,
    );
    let superseded = pending_fork.filter(|_| supersedes_fork);
    let plan_of_run = |plan: &mut PlanBuilder<'_>| -> Result<_, Error> {
        Ok(plan
            .meta(&thread_id)?
            .run(&run_id)
            .node(&root_node_id)
            .instance(instance))
    };

    let meta = plan.meta(&thread_id)?.instance(instance).driver(driver);
    plan.push(
        meta,
        EventBody::ProviderThreadUpdated(Box::new(provider_thread)),
    );
    if let Some(handoff) = imported {
        let meta = plan.meta(&thread_id)?.run(&run_id).instance(instance);
        plan.push(meta, EventBody::ContextHandoffUpdated(Box::new(handoff)));
    }
    let meta = plan_of_run(plan)?;
    plan.push(meta, EventBody::RunCreated(Box::new(run)));
    complete_source_plan(plan, message.source_plan.take().as_ref())?;
    if let Some(mut transfer) = superseded {
        transfer.status = TransferStatus::Superseded;
        transfer.error = Some("Superseded by a fresh session.".to_owned());
        transfer.updated_at = now;
        let meta = plan
            .meta(&transfer.target_thread_id.clone())?
            .run(&run_id)
            .instance(instance);
        plan.push(meta, EventBody::ContextTransferUpdated(Box::new(transfer)));
    }
    let meta = plan_of_run(plan)?;
    plan.push(meta, EventBody::RunAttemptCreated(Box::new(attempt)));
    let meta = plan_of_run(plan)?;
    plan.push(meta, EventBody::NodeUpdated(Box::new(node)));
    if let Some(scope) = scope {
        let meta = plan_of_run(plan)?;
        plan.push(meta, EventBody::CheckpointScopeCreated(Box::new(scope)));
    }
    let meta = plan_of_run(plan)?;
    plan.push(meta, EventBody::MessageUpdated(Box::new(text)));
    let meta = plan_of_run(plan)?;
    plan.push(meta, EventBody::TurnItemUpdated(Box::new(row)));
    if let Some(item) = preparation {
        let meta = plan_of_run(plan)?;
        plan.push(meta, EventBody::TurnItemUpdated(Box::new(item)));
    }
    let command_id = &command.command_id;
    for session in sessions_to_detach {
        if session.id == session_id {
            continue;
        }
        let meta = plan
            .meta(&thread_id)?
            .driver(&session.driver)
            .instance(&session.provider_instance_id);
        plan.push(
            meta,
            EventBody::ProviderSessionDetached(Box::new(OrchestrationV2ProviderSessionDetached {
                provider_session_id: session.id.clone(),
                detached_at: now,
                reason: Some(FRESH_CONTEXT_DETACH_REASON.to_owned()),
            })),
        );
        plan.push_effect(PendingEffect {
            id: format!("effect:{command_id}:provider-session.detach:{}", session.id),
            command_id: command_id.clone(),
            thread_id: thread_id.clone(),
            request: EffectRequest::ProviderSessionDetach {
                provider_session_id: session.id,
                detail: Some(FRESH_CONTEXT_DETACH_REASON.to_owned()),
                revoke_mcp_credential: None,
                handoff_provider_thread: None,
                handoff_run_id: None,
            },
            available_at: None,
        });
    }
    if deferred.is_none() {
        plan.push_effect(PendingEffect {
            id: format!("effect:{command_id}:provider-turn.start:{run_id}"),
            command_id: command_id.clone(),
            thread_id,
            request: EffectRequest::ProviderTurnStart { run_id },
            available_at: None,
        });
    }
    Ok(())
}

/// The row that shows the workspace being prepared before the turn starts.
fn preparation_item(
    id: TurnItemId,
    thread_id: &ThreadId,
    run_id: &RunId,
    node_id: &NodeId,
    provider_thread_id: &ProviderThreadId,
    ordinal: u64,
    now: DateTimeUtc,
) -> OrchestrationV2TurnItemCommandExecution {
    OrchestrationV2TurnItemCommandExecution {
        tool_non_execution_kind: None,
        tool_surface: None,
        tool_icon: None,
        tool_source: None,
        id,
        thread_id: thread_id.clone(),
        run_id: Some(run_id.clone()),
        node_id: Some(node_id.clone()),
        provider_thread_id: Some(provider_thread_id.clone()),
        provider_turn_id: None,
        native_item_ref: None,
        parent_item_id: None,
        ordinal,
        status: ItemStatus::Running,
        title: Some(WORKSPACE_PREPARATION_INPUT.to_owned()),
        started_at: Some(now),
        completed_at: None,
        updated_at: now,
        r#type: lit::CommandExecution,
        input: WORKSPACE_PREPARATION_INPUT.to_owned(),
        description: None,
        output: None,
        output_omitted: None,
        output_indicates_failure: None,
        exit_code: None,
        monitor: None,
        completion_wake: None,
    }
}
