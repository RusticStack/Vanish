//! `queued-run.start`, `queue.resume`, `queued-run.reorder`, `queued-run.cancel`,
//! `queued-run.edit` and `queued-message.promote-to-steer`.

use vanish_contracts::{
    ChatAttachment, CommandId, ModelSelection, OrchestrationV2Actor, OrchestrationV2Command,
    OrchestrationV2CommandQueuedMessagePromoteToSteer, OrchestrationV2CommandQueuedRunEdit,
    OrchestrationV2CommandQueuedRunReorder, OrchestrationV2ConversationMessage as Message,
    OrchestrationV2DelegatedCompletionCohortDisposition as Disposition,
    OrchestrationV2DomainEventThreadArchivedType as ThreadEvent, OrchestrationV2ExecutionNode,
    OrchestrationV2ExecutionNodeStatus as NodeStatus, OrchestrationV2ProviderGoalStatus,
    OrchestrationV2ProviderTurn, OrchestrationV2ProviderTurnStatus as TurnStatus,
    OrchestrationV2Run, OrchestrationV2RunAttempt,
    OrchestrationV2RunAttemptStatus as AttemptStatus, OrchestrationV2RunStatus as RunStatus,
    OrchestrationV2TurnItem, OrchestrationV2UserMessageInputIntent as Intent, ProjectId,
    ProviderInstanceId, RunId, ServerSettings, ThreadId,
};

use super::{
    cancel_queued_run, is_automatic_completion_run, queued_runs_in_delivery_order, set_position,
};
use crate::decide::messages::{
    ensure_goal_command_supported, follows_current_conversation, goal_driver, is_active, is_live,
    is_maintenance, is_slash_command,
    steer::{Steer, ensure_steering_message, steer_into_run},
    unattended_steer_allowed, update_thread,
};
use crate::decide::{PlanBuilder, delegation, limit_recovery, policy, runs, stop, thread_state};
use crate::model::{Command, EffectRequest, Error, EventBody};

const PROMOTE: &str = "queued-message.promote-to-steer";

pub(in crate::decide) fn decide(
    plan: &mut PlanBuilder<'_>,
    command: &Command,
) -> Result<(), Error> {
    let Command::Client(command) = command else {
        return Ok(());
    };
    match command.as_ref() {
        OrchestrationV2Command::QueuedRunStart(command) => resume(
            plan,
            &command.command_id,
            "queued-run.start",
            &command.thread_id,
            Some(&command.run_id),
        ),
        OrchestrationV2Command::QueueResume(command) => resume(
            plan,
            &command.command_id,
            "queue.resume",
            &command.thread_id,
            None,
        ),
        OrchestrationV2Command::QueuedRunReorder(command) => reorder(plan, command),
        OrchestrationV2Command::QueuedRunCancel(command) => {
            let parent = cancel(
                plan,
                &command.command_id,
                &command.thread_id,
                &command.run_id,
                false,
            )?;
            if let Some(parent) = parent {
                plan.delegated_completion_only(&parent);
            }
            Ok(())
        }
        OrchestrationV2Command::QueuedRunEdit(command) => edit(plan, command),
        OrchestrationV2Command::QueuedMessagePromoteToSteer(command) => promote(plan, command),
        _ => Ok(()),
    }
}

fn queued_messages(
    plan: &PlanBuilder<'_>,
    runs: &[OrchestrationV2Run],
) -> Result<Vec<Message>, Error> {
    let mut messages = Vec::new();
    for run in runs.iter().filter(|run| run.status == RunStatus::Queued) {
        messages.extend(plan.message(&run.user_message_id)?);
    }
    Ok(messages)
}

fn attachment_id(attachment: &ChatAttachment) -> &str {
    match attachment {
        ChatAttachment::Image(image) => &image.id,
        ChatAttachment::File(file) => &file.id,
        ChatAttachment::Unknown(other) => &other.id,
    }
}

/// What a queued run starts on: the thread's current pick when its message carries none.
pub(super) fn model_selection(
    message: Option<&Message>,
    thread_selection: &ModelSelection,
    run: &OrchestrationV2Run,
) -> ModelSelection {
    if message.is_some_and(follows_current_conversation) {
        thread_selection.clone()
    } else {
        run.model_selection.clone()
    }
}

/// The provider instance is turned off for the project.
#[must_use]
pub fn disabled_for_project(
    settings: &ServerSettings,
    project_id: &ProjectId,
    instance: &ProviderInstanceId,
) -> bool {
    let project = settings
        .project_settings_overrides
        .get(project_id)
        .and_then(|project| project.provider_instances.as_ref())
        .and_then(|instances| instances.get(instance))
        .and_then(|instance| instance.enabled);
    if let Some(enabled) = project {
        return !enabled;
    }
    settings
        .provider_instances
        .get(instance)
        .is_some_and(|instance| {
            let configured = instance
                .config
                .as_ref()
                .and_then(|config| config.get("enabled"))
                .and_then(serde_json::Value::as_bool);
            instance.enabled == Some(false)
                || configured == Some(false)
                || (instance.enabled.is_none()
                    && configured.is_none()
                    && instance.driver.as_str() == "antigravity")
        })
}

/// `queued-run.start` and `queue.resume`: releases the held queue, a named message first.
fn resume(
    plan: &mut PlanBuilder<'_>,
    command_id: &CommandId,
    command_type: &str,
    thread_id: &ThreadId,
    selected_id: Option<&RunId>,
) -> Result<(), Error> {
    let view = plan.decision().view;
    let refused = |cause: String| policy::refused(command_id, command_type, cause);
    let Some(thread) = plan.thread(thread_id)? else {
        return Err(policy::thread_not_found(thread_id));
    };
    if thread.archived_at.is_some() || thread.deleted_at.is_some() {
        return Err(refused(format!("Thread {thread_id} is not active.")));
    }
    let mut runs = view.live_runs(thread_id)?;
    let executed = limit_recovery::latest_executed_run(view.conn(), thread_id)?;
    if let Some(executed) = &executed
        && !runs.iter().any(|run| run.id == executed.id)
    {
        runs.push(executed.clone());
        runs.sort_by_key(|run| run.ordinal);
    }
    let messages = queued_messages(plan, &runs)?;
    let queued: Vec<&OrchestrationV2Run> = runs
        .iter()
        .filter(|run| run.status == RunStatus::Queued)
        .collect();
    let message_of = |run: &OrchestrationV2Run| {
        messages
            .iter()
            .find(|message| message.id == run.user_message_id)
    };
    let selected = match selected_id {
        Some(id) => {
            let run = queued.iter().copied().find(|run| run.id == *id);
            let message = run.and_then(message_of);
            if message.is_none_or(|message| {
                message.delegated_completion.is_some() || message.notification.is_some()
            }) || runs.iter().any(is_active)
            {
                return Err(refused(
                    "A queued user message can only be sent now while the thread is stopped."
                        .to_owned(),
                ));
            }
            run
        }
        None => None,
    };
    let delivery = queued_runs_in_delivery_order(&runs, &messages);
    let next = selected.or_else(|| delivery.first().copied());
    let instance = next.map_or_else(
        || thread.provider_instance_id.clone(),
        |run| model_selection(message_of(run), &thread.model_selection, run).instance_id,
    );
    // A manual start only honors a usage limit on the latest executed run.
    if let Some(latest) = thread_state::latest_executed_run(&runs)
        && latest.status == RunStatus::Failed
        && latest.provider_instance_id == instance
    {
        let items = view.run_items_of_type(thread_id, &latest.id, "error")?;
        let session_error = view
            .provider_sessions(thread_id)?
            .iter()
            .filter(|session| session.provider_instance_id == instance)
            .max_by_key(|session| session.updated_at)
            .and_then(|session| session.last_error.clone());
        if thread_state::usage_limit_blocked_run(
            std::slice::from_ref(latest),
            &items,
            session_error.as_deref(),
        )
        .is_some()
        {
            return Err(refused(
                "Continue the limited thread before resuming its queue.".to_owned(),
            ));
        }
    }
    if selected.is_some()
        && disabled_for_project(
            &plan.decision().facts.settings,
            &thread.project_id,
            &instance,
        )
    {
        return Err(refused(format!(
            "Provider instance {instance} is disabled for this project. Choose another provider or enable it before sending this message."
        )));
    }
    // A later run can finish while an older worktree setup still blocks the queue.
    if thread.worktree_path.is_none() && view.has_unprepared_worktree_run(thread_id)? {
        return Err(refused(
            "Retry worktree setup or choose a workspace before resuming the queue.".to_owned(),
        ));
    }
    // A turn-end capture can defer the start; the selected message stays next in line.
    let order: Vec<&OrchestrationV2Run> = match selected {
        Some(selected) => std::iter::once(selected)
            .chain(delivery.into_iter().filter(|run| {
                run.id != selected.id && !is_automatic_completion_run(&messages, run)
            }))
            .collect(),
        None => Vec::new(),
    };
    let positions: Vec<&RunId> = order.iter().map(|run| &run.id).collect();
    for run in &queued {
        let meta = plan
            .meta(thread_id)?
            .run(&run.id)
            .instance(&run.provider_instance_id);
        let mut updated = (*run).clone();
        updated.queue_held = Some(false);
        if let Some(position) = positions.iter().position(|id| **id == run.id) {
            updated.queue_position = Some(Some(position as u64 + 1));
        }
        plan.push(meta, EventBody::RunUpdated(Box::new(updated)));
    }
    if queued.is_empty() {
        update_thread(plan, ThreadEvent::ThreadMetadataUpdated, &thread, None)?;
    }
    Ok(())
}

fn reorder(
    plan: &mut PlanBuilder<'_>,
    command: &OrchestrationV2CommandQueuedRunReorder,
) -> Result<(), Error> {
    let refused = |cause: String| policy::refused(&command.command_id, "queued-run.reorder", cause);
    if plan.thread(&command.thread_id)?.is_none() {
        return Err(policy::thread_not_found(&command.thread_id));
    }
    let runs = plan.live_runs(&command.thread_id)?;
    let messages = queued_messages(plan, &runs)?;
    let queued = queued_runs_in_delivery_order(&runs, &messages);
    let Some(moving) = queued.iter().copied().find(|run| run.id == command.run_id) else {
        return Err(refused(format!("Run {} is not queued.", command.run_id)));
    };
    if is_automatic_completion_run(&messages, moving) {
        return Err(refused(
            "Automatic completion deliveries cannot be reordered.".to_owned(),
        ));
    }
    let (automatic, others): (Vec<_>, Vec<_>) = queued
        .into_iter()
        .partition(|run| is_automatic_completion_run(&messages, run));
    if command
        .before_run_id
        .as_ref()
        .is_some_and(|before| automatic.iter().any(|run| run.id == *before))
    {
        return Err(refused(
            "Queued messages cannot be reordered ahead of automatic completion delivery."
                .to_owned(),
        ));
    }
    let mut others: Vec<_> = others
        .into_iter()
        .filter(|run| run.id != command.run_id)
        .collect();
    let index = match &command.before_run_id {
        None => others.len(),
        Some(before) => match others.iter().position(|run| run.id == *before) {
            Some(index) => index,
            None => return Err(refused(format!("Queue target {before} is not queued."))),
        },
    };
    others.insert(index, moving);
    for (index, run) in automatic.into_iter().chain(others).enumerate() {
        let position = index as u64 + 1;
        if run.queue_position == Some(Some(position)) {
            continue;
        }
        set_position(plan, run, position)?;
    }
    Ok(())
}

/// Cancels a queued run. A cancelled completion wake disposes what it carried, or with
/// `whole_cohort` every result its run still owes; the run that owed it is returned.
pub(in crate::decide) fn cancel(
    plan: &mut PlanBuilder<'_>,
    command_id: &CommandId,
    thread_id: &ThreadId,
    run_id: &RunId,
    whole_cohort: bool,
) -> Result<Option<RunId>, Error> {
    if plan.thread(thread_id)?.is_none() {
        return Err(policy::thread_not_found(thread_id));
    }
    let Some(run) = plan
        .live_runs(thread_id)?
        .into_iter()
        .find(|run| run.id == *run_id && run.status == RunStatus::Queued)
    else {
        return Err(policy::refused(
            command_id,
            "queued-run.cancel",
            format!("Run {run_id} is not queued."),
        ));
    };
    let completion = plan
        .message(&run.user_message_id)?
        .and_then(|message| message.delegated_completion);
    if let Some(completion) = &completion {
        delegation::dispose_completion_cohort(
            plan,
            &delegation::Disposal {
                thread_id,
                parent_run_id: &completion.parent_run_id,
                disposition: Disposition::Disposed,
                cancel_queued_delivery: false,
                interrupted_wake_task_ids: (!whole_cohort)
                    .then_some(completion.task_ids.as_slice()),
                interrupted_run_id: None,
            },
        )?;
    }
    cancel_queued_run(plan, thread_id, run_id)?;
    Ok(completion.map(|completion| completion.parent_run_id))
}

fn edit(
    plan: &mut PlanBuilder<'_>,
    command: &OrchestrationV2CommandQueuedRunEdit,
) -> Result<(), Error> {
    let view = plan.decision().view;
    let now = plan.decision().now;
    let thread_id = &command.thread_id;
    let refused = |cause: String| policy::refused(&command.command_id, "queued-run.edit", cause);
    if command.text.trim().is_empty() {
        return Err(refused(format!(
            "Queued run {} cannot be edited to an empty message.",
            command.run_id
        )));
    }
    let Some(thread) = plan.thread(thread_id)? else {
        return Err(policy::thread_not_found(thread_id));
    };
    let Some(queued) = view
        .run(thread_id, &command.run_id)?
        .filter(|run| run.status == RunStatus::Queued)
    else {
        return Err(refused(format!("Run {} is not queued.", command.run_id)));
    };
    let Some(message) = plan.message(&queued.user_message_id)? else {
        return Err(refused(format!(
            "Queued run {} has no user message.",
            queued.id
        )));
    };
    if message.delegated_completion.is_some() || message.notification.is_some() {
        return Err(refused(
            "Automatic completion deliveries cannot be edited.".to_owned(),
        ));
    }
    let selection = command
        .model_selection
        .clone()
        .unwrap_or_else(|| model_selection(Some(&message), &thread.model_selection, &queued));
    let attachments: &[ChatAttachment] = command
        .attachments
        .as_deref()
        .unwrap_or(&message.attachments);
    ensure_goal_command_supported(
        plan,
        &command.command_id,
        "queued-run.edit",
        (&command.text, attachments),
        &selection.instance_id,
    )?;
    if let Some(schema) = &queued.output_schema
        && let Some(problem) = runs::output_request_problem(schema, &command.text, attachments)
    {
        return Err(refused(problem));
    }
    let item = view
        .run_items_of_type(thread_id, &queued.id, "user_message")?
        .into_iter()
        .find_map(|item| match item {
            OrchestrationV2TurnItem::UserMessage(item) if item.message_id == message.id => {
                Some(item)
            }
            _ => None,
        });
    let mut updated = queued.clone();
    if let Some(selection) = &command.model_selection {
        updated.model_selection = selection.clone();
        updated.provider_instance_id = selection.instance_id.clone();
    }
    updated.modes = command.modes.or(queued.modes);
    let modes = thread_state::run_modes(&thread, updated.modes.as_ref());
    policy::ensure_within_mode_limit(
        plan.decision(),
        &command.command_id,
        thread_id,
        &modes.runtime_mode,
        &modes.interaction_mode,
    )?;
    if updated.steer_when_ready_run_id.is_some()
        && (is_slash_command(&command.text, attachments)
            || policy::limit_forbids_parked_steer(plan.decision()))
    {
        updated.steer_when_ready_run_id = None;
    }
    let meta = |plan: &mut PlanBuilder<'_>, instance: &ProviderInstanceId| {
        let mut meta = plan.meta(thread_id)?.run(&queued.id).instance(instance);
        meta.node_id = queued.root_node_id.clone();
        Ok::<_, Error>(meta)
    };
    if updated != queued {
        let instance = updated.provider_instance_id.clone();
        let event = meta(plan, &instance)?;
        plan.push(event, EventBody::RunUpdated(Box::new(updated)));
    }
    let dropped: Vec<String> = message
        .attachments
        .iter()
        .map(|attachment| attachment_id(attachment).to_owned())
        .filter(|id| !attachments.iter().any(|kept| attachment_id(kept) == id))
        .collect();
    let mut edited = message.clone();
    if command.model_selection.is_some() {
        edited.follows_thread_selection = None;
    }
    edited.text = command.text.clone();
    if let Some(attachments) = &command.attachments {
        edited.attachments = attachments.clone();
    }
    if let Some(context) = &command.context {
        edited.context = Some(context.clone());
    }
    edited.updated_at = now;
    let event = meta(plan, &queued.provider_instance_id)?;
    plan.push(event, EventBody::MessageUpdated(Box::new(edited)));
    if let Some(mut item) = item {
        item.text = command.text.clone();
        if let Some(attachments) = &command.attachments {
            item.attachments = attachments.clone();
        }
        if let Some(context) = &command.context {
            item.context = Some(context.clone());
        }
        item.updated_at = now;
        let event = meta(plan, &queued.provider_instance_id)?;
        plan.push(
            event,
            EventBody::TurnItemUpdated(Box::new(OrchestrationV2TurnItem::UserMessage(item))),
        );
    }
    // Thread deletion only cleans files the thread still references.
    if !dropped.is_empty() {
        plan.effect(
            format!("effect:{}:attachment.cleanup", command.command_id),
            thread_id,
            EffectRequest::AttachmentCleanup {
                attachment_ids: dropped,
                skip_referenced: Some(true),
            },
        );
    }
    Ok(())
}

fn goal_stops_active_run(
    goal: policy::GoalCommand,
    status: Option<&OrchestrationV2ProviderGoalStatus>,
) -> bool {
    use policy::GoalCommand as Goal;
    match goal {
        Goal::Set | Goal::Resume => true,
        Goal::Clear | Goal::Pause => status == Some(&OrchestrationV2ProviderGoalStatus::Active),
        Goal::Show => false,
    }
}

/// Send now on a queued message: it joins the running turn, or goes first.
fn promote(
    plan: &mut PlanBuilder<'_>,
    command: &OrchestrationV2CommandQueuedMessagePromoteToSteer,
) -> Result<(), Error> {
    let view = plan.decision().view;
    let now = plan.decision().now;
    let thread_id = &command.thread_id;
    let command_id = &command.command_id;
    let refused = |cause: String| policy::refused(command_id, PROMOTE, cause);
    let Some(thread) = plan.thread(thread_id)? else {
        return Err(policy::thread_not_found(thread_id));
    };
    if thread.archived_at.is_some() || thread.deleted_at.is_some() {
        return Err(refused(format!("Thread {thread_id} is not active.")));
    }
    let mut runs = view.live_runs(thread_id)?;
    if !runs.iter().any(|run| run.id == command.target_run_id)
        && let Some(target) = view.run(thread_id, &command.target_run_id)?
    {
        runs.push(target);
        runs.sort_by_key(|run| run.ordinal);
    }
    let Some(queued) = runs
        .iter()
        .find(|run| run.id == command.queued_run_id && run.status == RunStatus::Queued)
        .cloned()
    else {
        return Err(refused(format!(
            "Run {} is not queued.",
            command.queued_run_id
        )));
    };
    let node: Option<OrchestrationV2ExecutionNode> = match &queued.root_node_id {
        Some(id) => view.record("node", id.as_str())?,
        None => None,
    };
    let attempt: Option<OrchestrationV2RunAttempt> = match &queued.active_attempt_id {
        Some(id) => view.record("attempt", id.as_str())?,
        None => None,
    };
    let message = plan.message(&queued.user_message_id)?;
    let (Some(node), Some(attempt), Some(message)) = (node, attempt, message) else {
        return Err(refused(format!(
            "Queued run {} is missing message or execution state.",
            queued.id
        )));
    };
    if message.delegated_completion.is_some() || message.notification.is_some() {
        return Err(refused(
            "Automatic completion deliveries cannot be promoted to Steer.".to_owned(),
        ));
    }
    // A scheduled delivery steers on the thread's current pick, so /goal must suit that
    // provider.
    let selection = model_selection(Some(&message), &thread.model_selection, &queued);
    let parsed = policy::parse_goal_command(&message.text, &message.attachments);
    let goal = match parsed {
        Some(goal) if goal_driver(plan, command_id, PROMOTE, &selection.instance_id)?.is_some() => {
            Some(goal)
        }
        _ => None,
    };
    let target = runs.iter().find(|run| run.id == command.target_run_id);
    let target_message = match target {
        Some(target) => plan.message(&target.user_message_id)?,
        None => None,
    };
    let unattended = || {
        refused("The current turn can't take this message as is, so it stays queued.".to_owned())
    };
    // Unlike Send now, a scheduled task's promotion never skips, stops, reorders or restarts.
    if command.unattended == Some(true)
        && (parsed.is_some()
            || is_slash_command(&message.text, &message.attachments)
            || !unattended_steer_allowed(
                plan,
                thread_id,
                &runs,
                &command.target_run_id,
                &selection,
                !message.attachments.is_empty(),
            )?)
    {
        return Err(unattended());
    }
    let queue_message = queued_messages(plan, &runs)?;
    // A compacting turn cannot take steering input, so steering skips the compaction instead.
    if let (Some(target), Some(target_message)) = (target, &target_message)
        && thread_state::is_compaction_command(
            &target_message.text,
            !target_message.attachments.is_empty(),
        )
    {
        if goal.is_some() {
            ensure_goal_command_supported(
                plan,
                command_id,
                PROMOTE,
                (&message.text, &message.attachments),
                &selection.instance_id,
            )?;
        }
        set_first(plan, &queued)?;
        let stops = is_live(target) && !view.stop_reached(thread_id, &target.id)?;
        return stop::stop_for_queued_command(
            plan,
            &stop::QueuedStop {
                command_id,
                thread_id,
                queued_run_id: &queued.id,
                target_run_id: stops.then_some(&target.id),
                reason: "Skipped compaction to send a queued message",
                stopped_by: None,
            },
        );
    }
    // Skipping compaction starts the message as its own turn; steering would join the current
    // one.
    if queued.fresh_context == Some(true) {
        return Err(refused(
            "A message that starts a fresh session can't steer the current turn.".to_owned(),
        ));
    }
    // Steering joins a turn that was not asked for this message's result, so it would be lost.
    if queued.output_schema.is_some() {
        return Err(refused(
            "A message that asks for a result can't steer the current turn.".to_owned(),
        ));
    }
    // A steered command replaces the turn's task, so promoting one only moves it first.
    let is_command = goal.is_some() || is_slash_command(&message.text, &message.attachments);
    // The agent would decline this steer and queue it again, so it runs next like a command.
    let declined =
        !is_command && target.is_some_and(is_live) && plan.decision().context.needs_own_turn;
    // A turn keeps the modes it began with, also for a message that was to have fewer rights.
    let by_user = message.created_by == OrchestrationV2Actor::User;
    let other_modes = match target.filter(|target| by_user && !is_command && is_live(target)) {
        Some(target) => {
            !thread_state::turn_takes(plan.decision().view, &thread, target, queued.modes.as_ref())?
        }
        None => false,
    };
    if is_command || declined || other_modes {
        if command.unattended == Some(true) {
            return Err(unattended());
        }
        if goal.is_some() {
            ensure_goal_command_supported(
                plan,
                command_id,
                PROMOTE,
                (&message.text, &message.attachments),
                &selection.instance_id,
            )?;
        }
        let stops = match (goal, target) {
            (Some(goal), Some(target)) if is_live(target) => {
                let provider_threads = view.provider_threads(thread_id)?;
                let status = provider_threads
                    .iter()
                    .find(|candidate| Some(&candidate.id) == target.provider_thread_id.as_ref())
                    .and_then(|candidate| candidate.goal.as_ref())
                    .map(|goal| &goal.status);
                goal_stops_active_run(goal, status)
                    && target_message
                        .as_ref()
                        .is_none_or(|message| !is_maintenance(message))
                    && !view.stop_reached(thread_id, &target.id)?
            }
            _ => false,
        };
        let already_first = queued_runs_in_delivery_order(&runs, &queue_message)
            .into_iter()
            .find(|run| !is_automatic_completion_run(&queue_message, run))
            .is_some_and(|run| run.id == queued.id);
        if !stops && already_first {
            return Err(refused(
                if is_command {
                    "Commands can't be sent into a running turn; it will run next."
                } else if other_modes {
                    "The running turn has other permissions or another mode than this message; it will run next."
                } else {
                    "Skills can't join a running turn; this message will run when the turn ends."
                }
                .to_owned(),
            ));
        }
        set_first(plan, &queued)?;
        return stop::stop_for_queued_command(
            plan,
            &stop::QueuedStop {
                command_id,
                thread_id,
                queued_run_id: &queued.id,
                target_run_id: target.filter(|_| stops).map(|target| &target.id),
                reason: "Stopped to apply /goal",
                stopped_by: None,
            },
        );
    }
    let meta = |plan: &mut PlanBuilder<'_>| {
        Ok::<_, Error>(
            plan.meta(thread_id)?
                .run(&queued.id)
                .node(&node.id)
                .instance(&queued.provider_instance_id),
        )
    };
    // The target has no running turn yet: the message joins it once it does.
    if let Some(target) = target
        && is_live(target)
        && (target.status != RunStatus::Running || !has_running_turn(plan, thread_id, target)?)
        && !view.stop_reached(thread_id, &target.id)?
    {
        if policy::limit_forbids_parked_steer(plan.decision()) {
            return Err(refused(
                "The current turn is not running yet. Try again once it is.".to_owned(),
            ));
        }
        ensure_steering_message(command_id, PROMOTE, &message.text, &message.attachments)?;
        let capabilities = plan
            .decision()
            .facts
            .providers
            .get(&target.provider_instance_id)
            .and_then(|provider| provider.capabilities.as_deref())
            .ok_or_else(|| {
                refused(format!(
                    "Provider instance {} is not available.",
                    target.provider_instance_id
                ))
            })?;
        policy::decide_steering(
            &policy::Check {
                command_id,
                command_type: PROMOTE,
                provider_instance_id: &target.provider_instance_id,
                capabilities,
            },
            false,
        )?;
        let mut updated = queued.clone();
        updated.steer_when_ready_run_id = Some(target.id.clone());
        let event = meta(plan)?;
        plan.push(event, EventBody::RunUpdated(Box::new(updated)));
        return Ok(());
    }
    let mut cancelled = queued.clone();
    cancelled.status = RunStatus::Cancelled;
    cancelled.queue_position = Some(None);
    cancelled.completed_at = Some(now);
    let event = meta(plan)?;
    plan.push(event, EventBody::RunUpdated(Box::new(cancelled)));
    let mut attempt = attempt;
    attempt.status = AttemptStatus::Cancelled;
    attempt.completed_at = Some(now);
    let event = meta(plan)?;
    plan.push(event, EventBody::RunAttemptUpdated(Box::new(attempt)));
    let mut ended = node.clone();
    ended.status = NodeStatus::Cancelled;
    ended.completed_at = Some(now);
    let event = meta(plan)?;
    plan.push(event, EventBody::NodeUpdated(Box::new(ended)));
    let mut sent = message;
    sent.follows_thread_selection = None;
    sent.media_sizes = None;
    sent.workflow_script = None;
    sent.created_at = now;
    sent.updated_at = now;
    steer_into_run(
        plan,
        &thread,
        &runs,
        Steer {
            command_type: PROMOTE,
            model_selection: selection,
            target_run_id: command.target_run_id.clone(),
            message: sent,
            force_restart: false,
            intent: Intent::PromotedQueuedToSteer,
        },
    )
}

/// The queued run moves to the head of the queue.
fn set_first(plan: &mut PlanBuilder<'_>, run: &OrchestrationV2Run) -> Result<(), Error> {
    set_position(plan, run, 1)
}

fn has_running_turn(
    plan: &PlanBuilder<'_>,
    thread_id: &ThreadId,
    run: &OrchestrationV2Run,
) -> Result<bool, Error> {
    let turns: Vec<OrchestrationV2ProviderTurn> =
        plan.decision()
            .view
            .run_records(thread_id, "provider_turn", &run.id)?;
    Ok(turns.iter().any(|turn| {
        turn.run_attempt_id == run.active_attempt_id && turn.status == TurnStatus::Running
    }))
}
