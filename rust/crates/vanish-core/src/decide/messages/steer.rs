//! A message that joins the running turn, or restarts it (`dispatchSteerIntoRun`). Promoting a
//! queued message to a steer comes here too.

use std::collections::BTreeSet;

use vanish_contracts::{
    ContextTransferId, OrchestrationV2ContextHandoffStrategy, OrchestrationV2ContextTransfer,
    OrchestrationV2ContextTransferResolution as Resolution,
    OrchestrationV2ContextTransferResolutionMember1,
    OrchestrationV2ContextTransferStatus as TransferStatus,
    OrchestrationV2ContextTransferType as TransferType, OrchestrationV2ExecutionNode,
    OrchestrationV2ExecutionNodeStatus as NodeStatus, OrchestrationV2ProviderThreadStatus,
    OrchestrationV2RunAttempt, OrchestrationV2RunAttemptReason as AttemptReason,
    OrchestrationV2RunAttemptStatus as AttemptStatus,
    OrchestrationV2RuntimeRequestResponseCapability as Capability,
    OrchestrationV2SecretRequestStatus as SecretStatus, OrchestrationV2TurnItemHandoff,
    ProviderInteractionMode, RuntimeMode, TurnItemId, lit,
};

use super::*;
use crate::decide::{handoff, notification, policy, provider_switch};
use crate::model::SessionTransition;

/// What goes into the running turn.
pub(crate) struct Steer {
    pub command_type: &'static str,
    pub model_selection: ModelSelection,
    pub target_run_id: RunId,
    /// The message as sent; its run and node are filled in here.
    pub message: Message,
    pub force_restart: bool,
    pub intent: Intent,
}

/// Input that a running turn can take: not too long, and no command that needs its own turn.
pub(crate) fn ensure_steering_message(
    command_id: &CommandId,
    command_type: &str,
    text: &str,
    attachments: &[ChatAttachment],
) -> Result<(), Error> {
    ensure_within_input_limit(command_id, command_type, text)?;
    let cause = if is_maintenance_command(text, attachments) {
        if text.trim().eq_ignore_ascii_case("/compact") {
            "Context compaction must run as a separate turn. Queue it or wait for the active turn to finish."
        } else {
            "Signing out must run as a separate turn. Queue it or wait for the active turn to finish."
        }
    } else if policy::parse_goal_command(text, attachments).is_some() {
        "Goal commands must run as a separate turn. Queue it or wait for the active turn to finish."
    } else {
        return Ok(());
    };
    Err(policy::refused(command_id, command_type, cause))
}

pub(crate) fn steer_into_run(
    plan: &mut PlanBuilder<'_>,
    thread: &OrchestrationV2AppThread,
    runs: &[OrchestrationV2Run],
    steer: Steer,
) -> Result<(), Error> {
    let command_id =
        plan.decision()
            .context
            .command_id
            .clone()
            .ok_or_else(|| Error::Projection {
                thread_id: thread.id.clone(),
                cause: Some("a steer needs a command".to_owned()),
            })?;
    let command_type = steer.command_type;
    let thread_id = &thread.id;
    let view = plan.decision().view;
    let now = plan.decision().now;
    let refuse = |cause: String| policy::refused(&command_id, command_type, cause);
    let Some(target) = find(runs, &steer.target_run_id) else {
        return Err(refuse(format!(
            "Target run {} was not found.",
            steer.target_run_id
        )));
    };
    let message = &steer.message;
    ensure_steering_message(
        &command_id,
        command_type,
        &message.text,
        &message.attachments,
    )?;
    // An explicit restart already gives up the turn, so only steering holds commands back.
    if !steer.force_restart && is_slash_command(&message.text, &message.attachments) {
        return Err(refuse(
            "Commands must run as a separate turn. Queue it or wait for the active turn to finish."
                .to_owned(),
        ));
    }
    if let Some(prompt) = view.message(&target.user_message_id)?
        && is_maintenance(&prompt)
    {
        return Err(refuse(
            if prompt.text.trim().eq_ignore_ascii_case("/compact") {
                "Wait for context compaction to finish before steering the thread."
            } else {
                "Wait for sign-out to finish before steering the thread."
            }
            .to_owned(),
        ));
    }
    let Some(root_node_id) = target.root_node_id.clone() else {
        return Err(refuse(format!(
            "Target run {} has no root node.",
            target.id
        )));
    };
    if target.status != RunStatus::Running {
        return Err(refuse(format!(
            "Target run {} is {} and cannot be steered.",
            target.id,
            target.status.as_str()
        )));
    }
    // The run reads as running until its provider stops, but a steer accepted after Stop never
    // reaches the agent.
    if view.stop_reached(thread_id, &target.id)? {
        return Err(refuse(format!(
            "Target run {} is stopping and cannot be steered.",
            target.id
        )));
    }
    let provider_threads = plan.provider_threads(thread_id)?;
    let provider_thread = provider_threads
        .iter()
        .find(|candidate| Some(&candidate.id) == target.provider_thread_id.as_ref());
    let Some((provider_thread, session_id)) =
        provider_thread.and_then(|found| Some((found.clone(), found.provider_session_id.clone()?)))
    else {
        return Err(refuse(format!(
            "Provider thread {} has no active provider session for steering.",
            target
                .provider_thread_id
                .as_ref()
                .map_or("null", |id| id.as_str())
        )));
    };
    let turns = run_turns(view, thread_id, &target.id)?;
    let Some(turn) = running_turn(&turns, target) else {
        return Err(refuse(format!(
            "No running provider turn found for active run {}.",
            target.id
        )));
    };
    let Some(facts) = plan.decision().facts.sessions.get(&session_id) else {
        return Err(refuse(format!(
            "Provider session {session_id} is not active."
        )));
    };
    let session = &facts.provider_session;
    let selection = steer.model_selection.clone();
    let selection_changed =
        !thread_state::model_selections_equal(&target.model_selection, &selection);
    let instance_changed = target.provider_instance_id != selection.instance_id;
    if selection_changed && !instance_changed {
        let driver = driver(
            plan,
            &command_id,
            command_type,
            &target.provider_instance_id,
        )?;
        provider_switch::check_selection_change(
            driver,
            &session.capabilities.sessions,
            &target.model_selection,
            &selection,
        )
        .map_err(refuse)?;
    }
    // A selection the provider applies on its next turn joins the running turn as a steer.
    // Restarting the turn for it would end the turn's native subagents.
    let must_apply_now = selection_changed && instance_changed;
    let attachments_need_restart = !message.attachments.is_empty()
        && session
            .capabilities
            .turns
            .active_steering_accepts_attachments
            == Some(false);
    let steering = policy::decide_steering(
        &policy::Check {
            command_id: &command_id,
            command_type,
            provider_instance_id: &target.provider_instance_id,
            capabilities: &session.capabilities,
        },
        steer.force_restart || must_apply_now || attachments_need_restart,
    )?;
    // Only a user's steer carries the picker's selection; the adapter applies it to the turn.
    let carries_selection =
        message.delegated_completion.is_none() && message.notification.is_none();
    let sender = Sender {
        reports_acceptance: facts.reports_steer_acceptance,
        intent: steer.intent,
        message: steer.message.clone(),
    };

    if steering == policy::Steering::Active {
        let attempts: Vec<OrchestrationV2RunAttempt> =
            view.run_records(thread_id, "attempt", &target.id)?;
        let modes = attempts
            .iter()
            .find(|attempt| Some(&attempt.id) == target.active_attempt_id.as_ref())
            .and_then(|attempt| attempt.started_modes.as_ref())
            .map_or(
                (RuntimeMode::FullAccess, ProviderInteractionMode::Default),
                |modes| (modes.runtime_mode.clone(), modes.interaction_mode.clone()),
            );
        policy::ensure_within_mode_limit(
            plan.decision(),
            &command_id,
            thread_id,
            &modes.0,
            &modes.1,
        )?;
        // An agent's steer never reaches a live question the turn waits on.
        if command_type == COMMAND && message.creation_source == OrchestrationV2CreationSource::Mcp
        {
            let request_ids: Vec<_> = view
                .open_records::<OrchestrationV2RuntimeRequest>(thread_id, "request")?
                .into_iter()
                .filter(|request| {
                    request.status == RequestStatus::Pending
                        && request.kind.as_str() == "user_input"
                        && matches!(request.response_capability, Capability::Live(_))
                        && request.provider_turn_id.as_ref() == Some(&turn.id)
                })
                .map(|request| request.id)
                .collect();
            if !request_ids.is_empty() {
                return Err(Error::SteerBlockedByQuestion {
                    command_id,
                    thread_id: thread_id.clone(),
                    request_ids,
                });
            }
        }
        let thread_instance_changed = thread.provider_instance_id != selection.instance_id;
        if carries_selection
            && (thread_instance_changed
                || !thread_state::model_selections_equal(&thread.model_selection, &selection))
        {
            change_selection(plan, thread, &selection, thread_instance_changed)?;
        }
        // A user's steer unblocks a waiting `request_secret` call; wakes and scheduled runs
        // leave the card open.
        if carries_selection
            && message.created_by == OrchestrationV2Actor::User
            && message.scheduled_task_id.is_none()
        {
            dismiss_pending_secret_requests(plan, thread_id, target)?;
        }
        let ordinal = plan.next_turn_item_ordinal(thread_id)?;
        append(
            plan,
            thread_id,
            sender,
            Placement {
                run_id: &target.id,
                node_id: &root_node_id,
                provider_turn_id: Some(turn.id.clone()),
                provider_thread_id: &provider_thread.id,
                instance: &target.provider_instance_id,
                model_switch: None,
                ordinal,
            },
        )?;
        let after = runs.iter().map(|run| run.ordinal).max().unwrap_or(0);
        plan.effect(
            format!("effect:{command_id}:provider-turn.steer:{}", turn.id),
            thread_id,
            EffectRequest::ProviderTurnSteer {
                provider_session_id: session_id,
                provider_thread_id: provider_thread.id.clone(),
                provider_turn_id: turn.id.clone(),
                message_id: message.id.clone(),
                model_selection: carries_selection.then(|| Box::new(selection)),
                steer_follow_up_after_run_ordinal: Some(after),
            },
        );
        return Ok(());
    }

    let attempts: Vec<OrchestrationV2RunAttempt> =
        view.run_records(thread_id, "attempt", &target.id)?;
    let current_attempt = attempts
        .iter()
        .find(|attempt| Some(&attempt.id) == target.active_attempt_id.as_ref());
    let current_node: Option<OrchestrationV2ExecutionNode> =
        view.record("node", root_node_id.as_str())?;
    let attempt_ordinal = attempts
        .iter()
        .map(|attempt| attempt.attempt_ordinal)
        .max()
        .unwrap_or(0)
        + 1;
    let next_attempt_id = ids::run_attempt(&target.id, attempt_ordinal);
    let next_node_id = ids::root_node_attempt(&target.id, attempt_ordinal);
    let attempts_of_target = attempts.clone();
    let can_resume = instance_changed
        && provider_thread.native_thread_ref.is_some()
        && provider_switch::switch_plan(plan, thread_id, &target.model_selection, &selection)?
            .restart_and_resume;
    let needs_handoff = instance_changed && !can_resume;
    let instance = selection.instance_id.clone();
    let mut restart_thread = provider_thread.clone();
    let mut transition = None;
    let mut restart_handoff = None;
    let mut transfer = None;
    if needs_handoff {
        policy::ensure_context_handoff(
            &policy::Check {
                command_id: &command_id,
                command_type,
                provider_instance_id: &instance,
                capabilities: capabilities(plan, &command_id, command_type, &instance)?,
            },
            policy::ContextStrategy::FullThreadSummary,
        )?;
        let lineage = Lineage::of(view, thread_id, &provider_threads)?;
        let retired = retired_by_compaction(view, thread_id, &provider_threads, &lineage)?;
        let existing = thread_state::root_provider_threads_for_provider(
            thread_id,
            &provider_threads,
            &lineage.runs,
            &lineage.prompts,
            &instance,
            &retired,
        )
        .into_iter()
        .find(|candidate| candidate.id != provider_thread.id)
        .cloned();
        let target_session = match existing
            .as_ref()
            .and_then(|found| found.provider_session_id.clone())
        {
            Some(id) => id,
            None => provider_session_id(plan, &instance, thread_id)?,
        };
        let target_driver = driver(plan, &command_id, command_type, &instance)?;
        restart_thread = match existing {
            Some(mut found) => {
                found.provider_session_id = Some(target_session);
                found.last_run_ordinal = Some(target.ordinal);
                found.updated_at = now;
                found
            }
            None => OrchestrationV2ProviderThread {
                id: ids::pending_provider_thread(target_driver, &next_attempt_id),
                driver: target_driver.clone(),
                provider_instance_id: instance.clone(),
                provider_session_id: Some(target_session),
                app_thread_id: Some(thread_id.clone()),
                owner_node_id: None,
                native_thread_ref: None,
                native_conversation_head_ref: None,
                status: OrchestrationV2ProviderThreadStatus::NotLoaded,
                first_run_ordinal: Some(target.ordinal),
                last_run_ordinal: Some(target.ordinal),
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
        let transfer_id = plan.allocate(IdRequest::ContextTransfer {
            source_thread_id: thread_id,
            target_thread_id: thread_id,
            transfer_type: "provider_handoff",
        });
        let transfer_id = ContextTransferId::new(transfer_id.as_str())
            .map_err(|_| invalid_id(thread_id, "context transfer", &transfer_id))?;
        let handoff = handoff::restart_handoff(
            plan,
            &handoff::RestartHandoff {
                thread_id,
                target_run: target,
                from_provider_thread_id: &provider_thread.id,
                to_provider_thread_id: &restart_thread.id,
                to_instance: &instance,
                transfer_id: transfer_id.clone(),
                now,
            },
        )?;
        if !restart_thread.handoff_ids.contains(&handoff.id) {
            restart_thread.handoff_ids.push(handoff.id.clone());
        }
        transfer = Some(OrchestrationV2ContextTransfer {
            id: transfer_id,
            r#type: TransferType::ProviderHandoff,
            source_thread_id: thread_id.clone(),
            target_thread_id: thread_id.clone(),
            source_point: thread_state::context_source_point_for_run(
                thread_id,
                &provider_threads,
                &turns,
                &attempts_of_target,
                target,
            ),
            base_point: None,
            source_provider_instance_id: Some(target.provider_instance_id.clone()),
            source_token_usage: None,
            target_provider_instance_id: Some(instance.clone()),
            target_run_id: Some(target.id.clone()),
            status: TransferStatus::Consumed,
            resolution: Some(Resolution::Member1(
                OrchestrationV2ContextTransferResolutionMember1 {
                    strategy: lit::PortableContext,
                    context_handoff_id: handoff.id.clone(),
                },
            )),
            created_by: message.created_by,
            error: None,
            created_at: now,
            updated_at: now,
            consumed_at: Some(now),
        });
        restart_handoff = Some(handoff);
        transition = Some(SessionTransition::Detach);
    } else if can_resume {
        let id = plan.allocate(IdRequest::ProviderSession {
            provider_instance_id: &instance,
            thread_id,
        });
        let id = ProviderSessionId::new(id.as_str())
            .map_err(|_| invalid_id(thread_id, "provider session", &id))?;
        restart_thread.provider_instance_id = instance.clone();
        restart_thread.provider_session_id = Some(id.clone());
        restart_thread.status = OrchestrationV2ProviderThreadStatus::NotLoaded;
        restart_thread.updated_at = now;
        transition = Some(SessionTransition::Replace {
            replacement_provider_session_id: id,
        });
    }
    let cwd = run_cwd(plan, thread, &selection, Some(session.cwd.clone()))?;
    let scope = runs::root_run_scope(
        plan,
        thread_id,
        &target.id,
        &next_node_id,
        &restart_thread.id,
        cwd,
    );
    let mut restarted = target.clone();
    restarted.provider_instance_id = instance.clone();
    restarted.model_selection = selection.clone();
    restarted.provider_thread_id = Some(restart_thread.id.clone());
    restarted.root_node_id = Some(next_node_id.clone());
    restarted.active_attempt_id = Some(next_attempt_id.clone());
    restarted.user_message_id = message.id.clone();
    restarted.status = RunStatus::Starting;
    if let Some(handoff) = &restart_handoff {
        restarted.context_handoff_id = Some(handoff.id.clone());
    }
    let next_attempt = new_attempt(
        &next_attempt_id,
        &target.id,
        &next_node_id,
        &instance,
        &restart_thread.id,
        AttemptReason::SteeringRestart,
        AttemptStatus::Pending,
    );
    let next_attempt = OrchestrationV2RunAttempt {
        attempt_ordinal,
        ..next_attempt
    };
    let mut next_node = new_root_node(
        &next_node_id,
        thread_id,
        &target.id,
        &restart_thread.id,
        NodeStatus::Pending,
    );
    next_node.checkpoint_scope_id = Some(scope.id.clone());

    if let Some(current) = current_attempt {
        let mut superseded = current.clone();
        superseded.status = AttemptStatus::Superseded;
        superseded.completed_at = Some(now);
        let meta = plan
            .meta(thread_id)?
            .run(&target.id)
            .node(&root_node_id)
            .instance(&target.provider_instance_id);
        plan.push(meta, EventBody::RunAttemptUpdated(Box::new(superseded)));
    }
    if let Some(mut node) = current_node {
        node.status = NodeStatus::Interrupted;
        node.completed_at = Some(now);
        let meta = plan
            .meta(thread_id)?
            .run(&target.id)
            .node(&root_node_id)
            .instance(&target.provider_instance_id);
        plan.push(meta, EventBody::NodeUpdated(Box::new(node)));
    }
    if selection_changed {
        change_selection(plan, thread, &selection, instance_changed)?;
    }
    if needs_handoff || can_resume {
        let meta = plan
            .meta(thread_id)?
            .driver(&restart_thread.driver)
            .instance(&instance);
        plan.push(
            meta,
            EventBody::ProviderThreadUpdated(Box::new(restart_thread.clone())),
        );
    }
    let run_meta = |plan: &mut PlanBuilder<'_>| -> Result<_, Error> {
        Ok(plan.meta(thread_id)?.run(&target.id).instance(&instance))
    };
    let attempt_meta = |plan: &mut PlanBuilder<'_>| -> Result<_, Error> {
        Ok(run_meta(plan)?.node(&next_node_id))
    };
    if let Some(handoff) = &restart_handoff {
        let meta = run_meta(plan)?;
        plan.push(
            meta,
            EventBody::ContextHandoffUpdated(Box::new(handoff.clone())),
        );
    }
    if let Some(transfer) = transfer {
        let meta = run_meta(plan)?;
        plan.push(meta, EventBody::ContextTransferCreated(Box::new(transfer)));
    }
    let meta = attempt_meta(plan)?;
    plan.push(meta, EventBody::RunUpdated(Box::new(restarted)));
    let meta = attempt_meta(plan)?;
    plan.push(meta, EventBody::RunAttemptCreated(Box::new(next_attempt)));
    let meta = attempt_meta(plan)?;
    plan.push(meta, EventBody::NodeUpdated(Box::new(next_node)));
    let meta = attempt_meta(plan)?;
    plan.push(meta, EventBody::CheckpointScopeCreated(Box::new(scope)));
    // The restart replaces the run's input, so the wake it was running can no longer be
    // settled at its terminal. Its provider turn was running, so the wake already landed.
    delegation::accept_completion_delivery(plan, thread_id, &target.user_message_id)?;
    let ordinal = plan.next_turn_item_ordinal(thread_id)?;
    let handoff_row = match &restart_handoff {
        Some(handoff) => {
            let covered = &handoff.covered_run_ordinals;
            let all = view.runs(thread_id)?;
            let covered: Vec<_> = all
                .iter()
                .filter(|run| run.ordinal >= covered.from && run.ordinal <= covered.to)
                .collect();
            let mut instances = BTreeSet::new();
            let from_provider_instance_ids = covered
                .iter()
                .filter(|run| instances.insert(run.provider_instance_id.as_str()))
                .map(|run| run.provider_instance_id.clone())
                .collect();
            let mut selections: IndexMap<(&str, &str), ModelSelection> = IndexMap::new();
            for run in &covered {
                selections.insert(
                    (
                        run.model_selection.instance_id.as_str(),
                        run.model_selection.model.as_str(),
                    ),
                    run.model_selection.clone(),
                );
            }
            Some(OrchestrationV2TurnItemHandoff {
                deferred_work: None,
                tool_non_execution_kind: None,
                tool_surface: None,
                tool_icon: None,
                tool_source: None,
                id: ids::run_signal_turn_item(
                    &target.id,
                    &format!("context-handoff:{}", handoff.id),
                ),
                thread_id: thread_id.clone(),
                run_id: Some(target.id.clone()),
                node_id: Some(next_node_id.clone()),
                provider_thread_id: Some(restart_thread.id.clone()),
                provider_turn_id: None,
                native_item_ref: None,
                parent_item_id: None,
                ordinal,
                status: ItemStatus::Completed,
                title: Some("Provider handoff".to_owned()),
                started_at: Some(now),
                completed_at: Some(now),
                updated_at: now,
                r#type: lit::Handoff,
                context_handoff_id: handoff.id.clone(),
                from_provider_thread_ids: handoff.from_provider_thread_ids.clone(),
                to_provider_thread_id: handoff.to_provider_thread_id.clone(),
                from_provider_instance_ids,
                to_provider_instance_id: instance.clone(),
                from_model_selections: Some(selections.into_values().collect()),
                to_model: Some(selection.model.clone()),
                strategy: handoff.strategy.clone(),
                summary: Some(handoff.summary_text.clone()),
            })
        }
        None => None,
    };
    // Measured before this restart, so the rewritten run is not its own baseline.
    let model_switch = match restart_handoff {
        Some(_) => None,
        None => model_switch_since(plan, thread_id, &selection, None)?,
    };
    let message_ordinal = ordinal + u64::from(handoff_row.is_some());
    if let Some(row) = handoff_row {
        let meta = attempt_meta(plan)?;
        plan.push(
            meta,
            EventBody::TurnItemUpdated(Box::new(OrchestrationV2TurnItem::Handoff(Box::new(row)))),
        );
    }
    dismiss_pending_secret_requests(plan, thread_id, target)?;
    append(
        plan,
        thread_id,
        sender,
        Placement {
            run_id: &target.id,
            node_id: &next_node_id,
            provider_turn_id: None,
            provider_thread_id: &restart_thread.id,
            instance: &instance,
            model_switch,
            ordinal: message_ordinal,
        },
    )?;
    let Some(interrupted) = target.active_attempt_id.clone() else {
        return Err(refuse(format!(
            "Active run {} has no attempt to interrupt.",
            target.id
        )));
    };
    plan.effect(
        format!("effect:{command_id}:provider-turn.restart:{}", turn.id),
        thread_id,
        EffectRequest::ProviderTurnRestart {
            provider_session_id: session_id,
            provider_thread_id: provider_thread.id.clone(),
            provider_turn_id: turn.id.clone(),
            interrupted_attempt_id: interrupted,
            run_id: target.id.clone(),
            session_transition: transition,
        },
    );
    Ok(())
}

fn change_selection(
    plan: &mut PlanBuilder<'_>,
    thread: &OrchestrationV2AppThread,
    selection: &ModelSelection,
    instance_changed: bool,
) -> Result<(), Error> {
    let kind = if instance_changed {
        ThreadEvent::ThreadProviderSwitched
    } else {
        ThreadEvent::ThreadModelSelectionUpdated
    };
    let mut changed = thread.clone();
    changed.provider_instance_id = selection.instance_id.clone();
    changed.model_selection = selection.clone();
    changed.updated_at = plan.decision().now;
    update_thread(plan, kind, &changed, Some(&selection.instance_id))
}

/// Cancels the secret cards the run waits on.
pub(crate) fn dismiss_pending_secret_requests(
    plan: &mut PlanBuilder<'_>,
    thread_id: &ThreadId,
    run: &OrchestrationV2Run,
) -> Result<(), Error> {
    let view = plan.decision().view;
    let now = plan.decision().now;
    for item in view.run_items_of_type(thread_id, &run.id, "secret_request")? {
        let OrchestrationV2TurnItem::SecretRequest(mut item) = item else {
            continue;
        };
        if item.status != ItemStatus::Waiting || item.secret_status != SecretStatus::Pending {
            continue;
        }
        item.status = ItemStatus::Cancelled;
        item.secret_status = SecretStatus::Cancelled;
        item.completed_at = Some(now);
        item.updated_at = now;
        let mut meta = plan
            .meta(thread_id)?
            .run(&run.id)
            .instance(&run.provider_instance_id);
        meta.node_id = item.node_id.clone();
        plan.push(
            meta,
            EventBody::TurnItemUpdated(Box::new(OrchestrationV2TurnItem::SecretRequest(item))),
        );
    }
    Ok(())
}

struct Sender {
    reports_acceptance: bool,
    intent: Intent,
    message: Message,
}

struct Placement<'p> {
    run_id: &'p RunId,
    node_id: &'p NodeId,
    provider_turn_id: Option<vanish_contracts::ProviderTurnId>,
    provider_thread_id: &'p ProviderThreadId,
    instance: &'p ProviderInstanceId,
    model_switch: Option<OrchestrationV2ModelSwitch>,
    ordinal: u64,
}

/// The steering message and its row.
fn append(
    plan: &mut PlanBuilder<'_>,
    thread_id: &ThreadId,
    sender: Sender,
    place: Placement<'_>,
) -> Result<(), Error> {
    let now = plan.decision().now;
    let mut message = sender.message;
    message.run_id = Some(place.run_id.clone());
    message.node_id = Some(place.node_id.clone());
    // Only a steer receipt proves the model read it.
    let awaiting = place.provider_turn_id.is_some()
        && sender.reports_acceptance
        && message.delegated_completion.is_none()
        && (message.notification.is_none()
            || is_launch_completion(message.creation_source, message.notification.as_ref()));
    let mut item = user_message_item(
        &message,
        ids::user_turn_item(&message.id),
        place.run_id,
        place.node_id,
        place.provider_thread_id,
        place.ordinal,
        sender.intent,
        if awaiting {
            ItemStatus::Pending
        } else {
            ItemStatus::Completed
        },
        now,
    );
    item.provider_turn_id = place.provider_turn_id;
    item.model_switch = place.model_switch;
    let tasks = notification_tasks(plan, thread_id, &message)?;
    let row = notification::notification_turn_item(
        OrchestrationV2TurnItem::UserMessage(Box::new(item)),
        &message,
        &tasks,
    );
    let meta = plan
        .meta(thread_id)?
        .run(place.run_id)
        .node(place.node_id)
        .instance(place.instance);
    plan.push(meta, EventBody::MessageUpdated(Box::new(message)));
    let meta = plan
        .meta(thread_id)?
        .run(place.run_id)
        .node(place.node_id)
        .instance(place.instance);
    plan.push(meta, EventBody::TurnItemUpdated(Box::new(row)));
    Ok(())
}
