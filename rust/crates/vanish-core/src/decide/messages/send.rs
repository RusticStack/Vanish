//! What one `message.dispatch` does: validation, the thread's changes and the choice between
//! steering, queueing and starting.

use super::*;

/// The runs a dispatch names, so the window holds them.
fn named_runs<'c>(command: &'c MessageDispatch, stored: Option<&'c Message>) -> Vec<&'c RunId> {
    let target = match &command.dispatch_mode {
        DispatchMode::SteerActive(mode) => Some(&mode.target_run_id),
        DispatchMode::RestartActive(mode) => Some(&mode.target_run_id),
        _ => None,
    };
    [
        command.manual_continuation_of_run_id.as_ref(),
        command.restart_continuation_of_run_id.as_ref(),
        command.usage_limit_continuation_of_run_id.as_ref(),
        command.steer_follow_up_of_run_id.as_ref(),
        command
            .delegated_completion
            .as_ref()
            .map(|completion| &completion.parent_run_id),
        target,
        stored.and_then(|message| message.run_id.as_ref()),
    ]
    .into_iter()
    .flatten()
    .collect()
}

pub(super) fn send(
    plan: &mut PlanBuilder<'_>,
    command: &MessageDispatch,
    preserve_queue_hold: bool,
) -> Result<(), Error> {
    ensure_within_input_limit(&command.command_id, COMMAND, &command.text)?;
    let view = plan.decision().view;
    let now = plan.decision().now;
    let thread_id = &command.thread_id;
    let Some(thread) = plan.thread(thread_id)? else {
        return Err(policy::thread_not_found(thread_id));
    };
    let mut thread = (*thread).clone();
    let stored = plan.message(&command.message_id)?;
    let runs = plan.run_window(thread_id, &named_runs(command, stored.as_ref()))?;
    let launch_notice =
        is_launch_completion(command.creation_source, command.notification.as_ref());

    let mut stopped_follow_up = false;
    if let Some(source_id) = &command.steer_follow_up_of_run_id {
        let source = find(&runs, source_id);
        stopped_follow_up = match source {
            Some(source) => view.stop_reached(thread_id, &source.id)?,
            None => false,
        };
        let still_wanted = source.is_some_and(|source| {
            stored
                .as_ref()
                .is_some_and(|message| message.run_id.as_ref() == Some(&source.id))
        }) && matches!(command.dispatch_mode, DispatchMode::QueueAfterActive(_))
            && thread.archived_at.is_none()
            && thread.deleted_at.is_none()
            && (!stopped_follow_up || launch_notice);
        if !still_wanted {
            return leave_unchanged(plan, thread);
        }
    }
    if is_stale_question_wake(plan, command)? {
        return leave_unchanged(plan, thread);
    }
    if let Some(source_id) = &command.manual_continuation_of_run_id {
        ensure_resumable(plan, command, &thread, &runs, source_id)?;
    }
    if command.usage_limit_continuation_of_run_id.is_some()
        && !continuations::usage_limit_still_due(plan, command, &thread, &runs)?
    {
        return Ok(());
    }
    if let Some(source_id) = &command.restart_continuation_of_run_id
        && !continuations::restart_still_due(plan, command, &thread, &runs, source_id)?
    {
        return leave_unchanged(plan, thread);
    }
    if matches!(
        command.idle_compaction,
        Some(OrchestrationV2IdleCompaction::BeforeCacheExpires)
    ) && command.restart_continuation_of_run_id.is_none()
    {
        let undelivered = view
            .open_delivery_messages(thread_id)?
            .iter()
            .map(|id| view.message(id))
            .collect::<Result<Vec<_>, _>>()?
            .iter()
            .any(Option::is_none);
        if idle_compaction::window(view, &thread, now)?.is_none()
            || runs
                .iter()
                .any(|run| run.status == RunStatus::Queued || is_active(run))
            || undelivered
        {
            return leave_unchanged(plan, thread);
        }
    }
    if thread.deleted_at.is_some() {
        return Err(refused(command, format!("Thread {thread_id} is deleted.")));
    }
    if thread.archived_at.is_some() {
        return Err(refused(command, format!("Thread {thread_id} is archived.")));
    }
    let maintenance = is_maintenance_command(&command.text, &command.attachments);
    // The automatic send and its manual retry compete with Stop and any newer instruction.
    // Recheck the pending turn inside this command's transaction, including on a replay.
    let mut import_destination = None;
    if let Some(instruction) = &thread.imported_turn
        && command.message_id.as_str().strip_suffix(":continue") == Some(thread_id.as_str())
    {
        let automatic = command.created_by == vanish_contracts::OrchestrationV2Actor::Agent;
        let Some(pending) = instruction else {
            return Err(refused(command, "This continuation is no longer pending."));
        };
        let (Some(target), Some(path)) = (&pending.target, &pending.worktree_path) else {
            return Err(refused(
                command,
                "Review the account and folder, then send a new instruction for this older move.",
            ));
        };
        if thread.worktree_path.as_ref() != Some(path) {
            return Err(refused(
                command,
                "The imported checkout changed. Review the folder and send a new instruction.",
            ));
        }
        let wanted = target.instance_id == thread.provider_instance_id
            && target.instance_id == thread.model_selection.instance_id
            && target.identity.is_some()
            && target.model == thread.model_selection.model
            && target.runtime_mode == thread.runtime_mode
            && target.interaction_mode == thread.interaction_mode
            && target
                .project
                .as_ref()
                .is_none_or(|project| project.id == thread.project_id)
            && !queue::disabled_for_project(
                &plan.decision().facts.settings,
                &thread.project_id,
                &target.instance_id,
            )
            && command
                .model_selection
                .as_ref()
                .is_none_or(|model| model == &thread.model_selection)
            && command.modes.is_none()
            && pending.text == command.text
            && (!automatic
                || (pending.problem.is_none()
                    && pending.instance_id == thread.provider_instance_id
                    && command.linked_sender.as_ref() == Some(&pending.sender)));
        if !wanted || !runs.is_empty() || thread.handoff.is_some() {
            return Err(refused(
                command,
                "This continuation is no longer pending.".to_owned(),
            ));
        }
        if automatic && (thread.settled_at.is_some() || thread.snoozed_until.flatten().is_some()) {
            return Err(refused(
                command,
                "The imported chat was settled or snoozed.".to_owned(),
            ));
        }
        import_destination = Some(Box::new(OrchestrationV2ImportDestination {
            target: (**target).clone(),
            worktree_path: path.clone(),
        }));
    } else if matches!(thread.imported_turn, Some(Some(_)))
        && (command.created_by != OrchestrationV2Actor::User
            || command.scheduled_task_id.is_some()
            || maintenance)
    {
        return Err(refused(
            command,
            "Retry or replace the imported instruction first.",
        ));
    }
    // A read watermark, so the completion can be unread on every client.
    let mark_read = thread.last_visited_at.is_none() && !maintenance;
    if mark_read {
        thread.last_visited_at = DateTimeUtc::from_epoch_millis(now.epoch_millis() - 1).ok();
    }
    if thread
        .imported_turn
        .as_mut()
        .and_then(Option::take)
        .is_some()
        || mark_read
    {
        let instance = thread.provider_instance_id.clone();
        update_thread(
            plan,
            ThreadEvent::ThreadMetadataUpdated,
            &thread,
            Some(&instance),
        )?;
    }
    // Read before the thread changes below: the source run is one of these.
    let continued_task = continued_task(plan, command, &runs)?;

    wake_thread(plan, command, &mut thread)?;
    title_thread(plan, command, &mut thread, maintenance)?;

    let mut model_selection = command
        .model_selection
        .clone()
        .unwrap_or_else(|| thread.model_selection.clone());
    let goal = match policy::parse_goal_command(&command.text, &command.attachments) {
        Some(goal)
            if goal_driver(
                plan,
                &command.command_id,
                COMMAND,
                &model_selection.instance_id,
            )?
            .is_some() =>
        {
            Some(goal)
        }
        _ => None,
    };
    let requested = Mode::of(&command.dispatch_mode);
    let intent = command.delivery_intent;
    let resolved = resolve_intent(plan, thread_id, &runs, requested, intent)?;
    // A goal command keeps the run it was sent at; a slash command never steers.
    let resolved = match resolved {
        Mode::Steer(_)
            if goal.is_none() && is_slash_command(&command.text, &command.attachments) =>
        {
            Mode::Queue
        }
        // The turn keeps the modes it began with. A message of the user that is to have others is
        // the next one.
        Mode::Steer(target)
            if goal.is_none()
                && command.created_by == OrchestrationV2Actor::User
                && let Some(target) = find(&runs, &target)
                && !thread_state::turn_takes(view, &thread, target, command.modes.as_ref())? =>
        {
            Mode::Queue
        }
        other => other,
    };
    let fresh_context = command.fresh_context == Some(true);
    let choice = join::Choice {
        command,
        runs: &runs,
        goal,
        model_selection: model_selection.clone(),
        fresh_context,
    };
    let joined = join::settle(plan, &choice, resolved)?;
    let mut mode = joined.mode;
    let queued_stop = joined.stop;
    let delegated_completion = joined.delegated_completion;

    let continued_run = command
        .restart_continuation_of_run_id
        .as_ref()
        .or(command.usage_limit_continuation_of_run_id.as_ref())
        .or(command.manual_continuation_of_run_id.as_ref());
    let output_schema = match (&command.output_schema, continued_run) {
        (Some(schema), _) => Some(schema.clone()),
        (None, Some(id)) => view.run(thread_id, id)?.and_then(|run| run.output_schema),
        (None, None) => None,
    };

    // What goes on from a turn, or wakes its agent, keeps the modes that turn had of its own.
    let modes = command.modes.or_else(|| {
        let source = match continued_run.or(command.steer_follow_up_of_run_id.as_ref()) {
            Some(id) => find(&runs, id),
            None if command.scheduled_task_id.is_none()
                && (command.created_by != OrchestrationV2Actor::User || preserve_queue_hold) =>
            {
                thread_state::latest_executed_run(&runs)
            }
            None => None,
        };
        source.and_then(|run| run.modes)
    });

    let manual = command.manual_continuation_of_run_id.is_some();
    let notification = if manual {
        Some(resumed_notification())
    } else {
        command.notification.clone()
    };
    let text = if manual {
        String::new()
    } else {
        match &delegated_completion {
            Some(completion) => {
                let mut tasks = Vec::with_capacity(completion.task_ids.len());
                for id in &completion.task_ids {
                    tasks.extend(view.subagent(id)?);
                }
                delegation::completion_wake_detail(&completion.task_ids, &tasks)
            }
            None => command.text.clone(),
        }
    };
    let source_plan = source_plan(plan, command, &thread)?;

    let mut steer_when_ready = None;
    if let Mode::Steer(target_id) = &mode
        && let Some(target) = find(&runs, target_id)
    {
        let parked = matches!(target.status, RunStatus::Preparing | RunStatus::Starting)
            || (target.status == RunStatus::Running
                && running_turn(&run_turns(view, thread_id, &target.id)?, target).is_none());
        if parked && !view.stop_reached(thread_id, &target.id)? {
            if policy::limit_forbids_parked_steer(plan.decision()) {
                // Such a caller's message waits for its own turn instead.
                mode = Mode::Queue;
            } else {
                let instance = &target.provider_instance_id;
                policy::decide_steering(
                    &policy::Check {
                        command_id: &command.command_id,
                        command_type: COMMAND,
                        provider_instance_id: instance,
                        capabilities: capabilities(plan, &command.command_id, COMMAND, instance)?,
                    },
                    false,
                )?;
                steer::ensure_steering_message(
                    &command.command_id,
                    COMMAND,
                    &command.text,
                    &command.attachments,
                )?;
                steer_when_ready = Some(target.id.clone());
                mode = Mode::Queue;
            }
        }
    }
    if let Mode::Steer(target_id) | Mode::Restart(target_id) = &mode {
        ensure_goal_command_supported(
            plan,
            &command.command_id,
            COMMAND,
            (&command.text, &command.attachments),
            &model_selection.instance_id,
        )?;
        let selection = if delegated_completion.is_none() && notification.is_none() {
            model_selection
        } else {
            find(&runs, target_id).map_or(model_selection, |run| run.model_selection.clone())
        };
        let message = conversation_message(command, text, delegated_completion, notification, now);
        return steer::steer_into_run(
            plan,
            &thread,
            &runs,
            steer::Steer {
                command_type: COMMAND,
                model_selection: selection,
                target_run_id: target_id.clone(),
                message,
                force_restart: matches!(mode, Mode::Restart(_)),
                intent: Intent::Steer,
            },
        );
    }

    let active_provider_thread =
        dispatch_provider_thread(plan, &thread, &runs, command, fresh_context)?;
    let active_run = runs.iter().find(|run| is_active(run)).cloned();
    let starts_or_queues = matches!(mode, Mode::Defer(_) | Mode::Start | Mode::Queue);
    let queues_or_starts_now = matches!(mode, Mode::Start | Mode::Queue);
    // Messages after a failed or stopped worktree setup wait for a worktree, rather than start
    // in the project checkout.
    let worktree_missing = if active_run.is_none() && queues_or_starts_now {
        thread_state::latest_executed_run(&runs).filter(|run| {
            matches!(run.status, RunStatus::Failed | RunStatus::Interrupted)
                && run.started_at.is_none()
                && matches!(
                    run.workspace_preparation,
                    Some(WorkspaceStrategy::Worktree(_))
                )
                && thread.worktree_path.is_none()
        })
    } else {
        None
    };
    // A launch without a message prepares its worktree with no run to queue behind.
    if active_run.is_none()
        && worktree_missing.is_none()
        && queues_or_starts_now
        && plan.decision().context.worktree_setup_held
    {
        return Err(refused(
            command,
            format!(
                "Thread {thread_id} is still preparing its worktree. Send the message once its worktree is set up."
            ),
        ));
    }
    let follow_up_source = command
        .steer_follow_up_of_run_id
        .as_ref()
        .and_then(|id| find(&runs, id));
    let deferred = plan
        .decision()
        .context
        .deferred_start
        .as_ref()
        .filter(|_| command.restart_continuation_of_run_id.is_none())
        .and_then(|id| find(&runs, id))
        .filter(|run| run.status == RunStatus::Queued);
    let behind = active_run
        .as_ref()
        .or(worktree_missing)
        .or(follow_up_source)
        .or(deferred)
        .filter(|_| starts_or_queues)
        .cloned();
    let behind_is_follow_up = behind
        .as_ref()
        .zip(follow_up_source)
        .is_some_and(|(behind, source)| behind.id == source.id);

    // A message that names no model runs on the thread's pick when it starts, not a copy from
    // now.
    let joins_conversation = delegated_completion.is_some()
        || (command.notification.as_ref().is_some_and(|notification| {
            matches!(
                notification.source,
                OrchestrationV2NotificationSource::Monitor(_)
            )
        }) && !is_buffered_provider_notification(
            command.created_by,
            command.creation_source,
            command.notification.as_ref(),
            delegated_completion.is_some(),
        ));
    let buffered = is_buffered_provider_notification(
        command.created_by,
        command.creation_source,
        command.notification.as_ref(),
        delegated_completion.is_some(),
    );
    let follows_thread_selection = command.model_selection.is_none()
        && (command.scheduled_task_id.is_some()
            || (behind.is_some() && !joins_conversation && !buffered));
    if behind.is_some()
        && !behind_is_follow_up
        && steer_when_ready.is_none()
        && command.model_selection.is_none()
        && queued_stop.is_none()
        && !joins_conversation
        && !buffered
    {
        let tail = queue_tail_model_selection(view, &thread, &runs)?;
        // A queued run can name an instance removed from settings since; it fails when it
        // starts.
        model_selection = if plan
            .decision()
            .facts
            .providers
            .contains_key(&tail.instance_id)
        {
            tail
        } else {
            thread.model_selection.clone()
        };
    }
    ensure_goal_command_supported(
        plan,
        &command.command_id,
        COMMAND,
        (&command.text, &command.attachments),
        &model_selection.instance_id,
    )?;
    // A client send resumes a held queue. Answering a question leaves it paused.
    let worktree_setup_unresolved =
        thread.worktree_path.is_none() && view.has_unprepared_worktree_run(thread_id)?;
    let sent_by_user = command.steer_follow_up_of_run_id.is_none()
        && command.created_by == OrchestrationV2Actor::User
        && matches!(
            command.creation_source,
            OrchestrationV2CreationSource::Web | OrchestrationV2CreationSource::Mobile
        )
        && command.scheduled_task_id.is_none();
    let mut released = Vec::new();
    if sent_by_user && !preserve_queue_hold && starts_or_queues && !worktree_setup_unresolved {
        for held in runs
            .iter()
            .filter(|run| run.status == RunStatus::Queued && run.queue_held == Some(true))
        {
            let mut resumed = held.clone();
            resumed.queue_held = Some(false);
            let meta = plan
                .meta(thread_id)?
                .run(&held.id)
                .instance(&held.provider_instance_id);
            plan.push(meta, EventBody::RunUpdated(Box::new(resumed)));
            released.push(held.id.clone());
        }
    }
    let worktree_missing = worktree_missing.is_some();
    let follow_up_source = follow_up_source.cloned();
    let outgoing = Outgoing {
        command,
        import_destination,
        thread,
        runs,
        mode,
        model_selection,
        modes,
        fresh_context,
        text,
        delegated_completion,
        notification,
        output_schema,
        continued_task,
        source_plan,
        follows_thread_selection,
        active_provider_thread,
    };
    match behind {
        Some(behind) => {
            if view.context_transfers(thread_id).map(|transfers| {
                !thread_state::pending_merge_back_transfers(&transfers, thread_id).is_empty()
            })? {
                return Err(refused(
                    command,
                    format!(
                        "Thread {thread_id} has a pending merge-back transfer; queued merge-back consumption is not implemented yet."
                    ),
                ));
            }
            queued::queue_run(
                plan,
                outgoing,
                queued::Queued {
                    behind,
                    active_run,
                    worktree_missing,
                    steer_follow_up_source: follow_up_source,
                    stopped_follow_up,
                    steer_when_ready,
                    stop: queued_stop,
                    released,
                    worktree_setup_unresolved,
                    sent_by_user,
                    preserve_queue_hold,
                },
            )
        }
        None => start::start_run(plan, outgoing),
    }
}

/// "Resumed thread", the row of a manual continuation.
fn resumed_notification() -> OrchestrationV2Notification {
    OrchestrationV2Notification {
        source: OrchestrationV2NotificationSource::System(SystemNotificationSource {
            kind: lit::System,
            launched_thread_id: None,
        }),
        source_run_id: None,
        outcome: Outcome::Updated,
        summary: "Resumed thread".to_owned(),
        detail: None,
        threads: None,
    }
}

fn ensure_resumable(
    plan: &PlanBuilder<'_>,
    command: &MessageDispatch,
    thread: &OrchestrationV2AppThread,
    runs: &[OrchestrationV2Run],
    source_id: &RunId,
) -> Result<(), Error> {
    let view = plan.decision().view;
    let resumable = match find(runs, source_id) {
        Some(source)
            if Mode::of(&command.dispatch_mode) == Mode::Start
                && thread.archived_at.is_none()
                && thread.deleted_at.is_none()
                && thread_state::latest_executed_run(runs)
                    .is_some_and(|run| run.id == source.id) =>
        {
            let failed_so = source.status == RunStatus::Interrupted
                || (source.status == RunStatus::Failed && source.import_destination.is_some())
                || {
                    let items = view.run_items_of_type(&thread.id, &source.id, "error")?;
                    thread_state::latest_root_provider_failure(source, &items).is_some_and(
                        |failure| {
                            failure.class == OrchestrationV2ProviderFailureClass::UsageLimit
                                || failure.code.as_deref() == Some(WORKSPACE_MISSING_ERROR_CODE)
                        },
                    )
                };
            failed_so && !pending_request(view, &thread.id)?
        }
        _ => false,
    };
    if resumable {
        Ok(())
    } else {
        Err(refused(
            command,
            "This thread can no longer be resumed from that run.",
        ))
    }
}

/// A message ends a settled or snoozed state. One that someone sent also resumes the watches that
/// settling ended.
fn wake_thread(
    plan: &mut PlanBuilder<'_>,
    command: &MessageDispatch,
    thread: &mut OrchestrationV2AppThread,
) -> Result<(), Error> {
    let now = plan.decision().now;
    // Background wakes, delegated completions and scheduled runs continue work the user already
    // put away.
    let automatic = command.notification.is_some()
        || command.delegated_completion.is_some()
        || command.scheduled_task_id.is_some();
    let resumed = !automatic && resume_watches(thread);
    if let Some(settled) = thread.settled_override {
        thread.settled_override = None;
        thread.settled_at = None;
        if settled != Settled::Active {
            thread.unsettled_at = Some(Some(now));
        } else if thread.unsettled_at.is_none() {
            thread.unsettled_at = Some(None);
        }
        thread.updated_at = now;
        let instance = thread.provider_instance_id.clone();
        update_thread(plan, ThreadEvent::ThreadUnsettled, thread, Some(&instance))?;
    } else if resumed {
        let instance = thread.provider_instance_id.clone();
        let kind = ThreadEvent::ThreadPullRequestSynced;
        update_thread(plan, kind, thread, Some(&instance))?;
    }
    if thread.snoozed_until.flatten().is_some() && !automatic {
        thread.snoozed_until = Some(None);
        thread.snoozed_at = Some(None);
        thread.updated_at = now;
        let instance = thread.provider_instance_id.clone();
        update_thread(plan, ThreadEvent::ThreadUnsnoozed, thread, Some(&instance))?;
    }
    Ok(())
}

/// The first real message names the thread.
fn title_thread(
    plan: &mut PlanBuilder<'_>,
    command: &MessageDispatch,
    thread: &mut OrchestrationV2AppThread,
    maintenance: bool,
) -> Result<(), Error> {
    if maintenance {
        return Ok(());
    }
    let view = plan.decision().view;
    let now = plan.decision().now;
    // A thread named before its first message keeps that name.
    let seeds_untitled = match &command.title_seed {
        Some(seed) => !view.has_message(&thread.id)? && !has_title_set(thread, seed),
        None => false,
    };
    // A draft opened by `/compact` is titled after it, so only a chosen title stays here.
    if !(seeds_untitled
        || (command.created_by == OrchestrationV2Actor::User
            && thread.title_renamed != Some(true)
            && only_maintenance_history(view, &thread.id)?))
    {
        return Ok(());
    }
    if let Some(seed) = &command.title_seed {
        thread.title = seed.clone();
    }
    thread.title_regeneration = Some(Some(OrchestrationV2AppThreadTitleRegeneration {
        request_id: command.command_id.clone(),
        started_at: now,
    }));
    thread.updated_at = now;
    let instance = thread.provider_instance_id.clone();
    update_thread(
        plan,
        ThreadEvent::ThreadMetadataUpdated,
        thread,
        Some(&instance),
    )?;
    plan.effect(
        format!("effect:{}:thread-title.generate", command.command_id),
        &thread.id,
        EffectRequest::ThreadTitleGenerate {
            kind: TitleKind::Initial {
                message_id: command.message_id.clone(),
            },
        },
    );
    Ok(())
}
