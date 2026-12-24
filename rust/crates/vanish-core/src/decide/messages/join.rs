//! How a message joins the thread once the simple cases are settled: whether a steer is still
//! possible, must wait, or stops the run to go first.

use vanish_contracts::{
    OrchestrationV2ProviderGoalStatus as GoalStatus, OrchestrationV2ProviderTurnStatus,
};

use super::*;

pub(super) struct Choice<'c> {
    pub command: &'c MessageDispatch,
    pub runs: &'c [OrchestrationV2Run],
    pub goal: Option<GoalCommand>,
    pub model_selection: ModelSelection,
    pub fresh_context: bool,
}

pub(super) struct Joined {
    pub mode: Mode,
    pub stop: Option<QueuedRunStop>,
    pub delegated_completion: Option<OrchestrationV2ConversationMessageDelegatedCompletion>,
}

pub(super) fn settle(
    plan: &PlanBuilder<'_>,
    choice: &Choice<'_>,
    mut mode: Mode,
) -> Result<Joined, Error> {
    let Choice { command, runs, .. } = *choice;
    let view = plan.decision().view;
    let now = plan.decision().now;
    let thread_id = &command.thread_id;
    let auto = command.delivery_intent == Some(DeliveryIntent::Auto);
    let target_of = |mode: &Mode| mode.target().and_then(|id| find(runs, id));

    // The client may still show a running turn while its completion is being written. The
    // submission then becomes a new turn.
    if let Some(target) = target_of(&mode) {
        let turns: Vec<_> = run_turns(view, thread_id, &target.id)?
            .into_iter()
            .filter(|turn| Some(&turn.node_id) == target.root_node_id.as_ref())
            .collect();
        let turn = thread_state::latest_provider_turn_for_attempt(
            &turns,
            target.active_attempt_id.as_ref(),
        );
        let restart = matches!(mode, Mode::Restart(_));
        let late = target.status == RunStatus::Completed
            || (restart && !is_active(target))
            || (matches!(target.status, RunStatus::Running | RunStatus::Waiting)
                && turn.is_some_and(|turn| {
                    turn.status == TurnStatus::Completed
                        || (restart
                            && !matches!(
                                turn.status,
                                OrchestrationV2ProviderTurnStatus::Pending
                                    | OrchestrationV2ProviderTurnStatus::Running
                            ))
                }));
        if late {
            mode = Mode::Start;
        }
    }
    let stopped = |mode: &Mode| -> Result<bool, Error> {
        match mode.target() {
            Some(id) => view.stop_reached(thread_id, id),
            None => Ok(false),
        }
    };
    // A plain send while the run is stopping queues behind it; an explicit steer still fails.
    if auto && stopped(&mode)? {
        mode = Mode::Queue;
    }
    // An agent's automatic send must not overtake its own earlier message that is still queued,
    // and steady steers must not keep the run alive past a message that waits too long.
    if auto && command.created_by == OrchestrationV2Actor::Agent && mode.target().is_some() {
        let pending = || {
            runs.iter()
                .filter(|run| run.status == RunStatus::Queued && run.queue_held != Some(true))
        };
        let overdue = pending().any(|run| {
            run.steer_when_ready_run_id.is_none()
                && now.epoch_millis() - run.requested_at.epoch_millis()
                    >= QUEUED_TURN_STEER_WINDOW_MS
        });
        if overdue {
            mode = Mode::Queue;
        } else {
            for run in pending().filter(|run| run.explicit_queue.is_none()) {
                let Some(message) = view.message(&run.user_message_id)? else {
                    continue;
                };
                let own = message.created_by == OrchestrationV2Actor::Agent
                    && match &command.linked_sender {
                        Some(sender) => message.linked_sender.as_ref().is_some_and(|other| {
                            other.environment_id == sender.environment_id
                                && other.thread_id == sender.thread_id
                        }),
                        None => {
                            message.linked_sender.is_none()
                                && message.sender_thread_id == command.sender_thread_id
                        }
                    };
                if own {
                    mode = Mode::Queue;
                    break;
                }
            }
        }
    }
    // An explicit restart that Stop reached has only its start left.
    if matches!(mode, Mode::Restart(_)) && stopped(&mode)? {
        mode = Mode::Start;
    }
    // A scheduled steer-or-start send never stops, restarts or skips the turn it would join.
    let unattended = command.scheduled_task_id.is_some() && auto;
    if unattended
        && let Some(target) = mode.target()
        && !unattended_steer_allowed(
            plan,
            thread_id,
            runs,
            target,
            &choice.model_selection,
            !command.attachments.is_empty(),
        )?
    {
        mode = Mode::Queue;
    }
    if let Some(schema) = &command.output_schema
        && let Some(problem) =
            runs::output_request_problem(schema, &command.text, &command.attachments)
    {
        return Err(refused(command, problem));
    }
    // A result is asked of one whole turn, so a send that declares one never joins a running one.
    if (choice.fresh_context || command.output_schema.is_some()) && mode.target().is_some() {
        mode = Mode::Queue;
    }
    let mut stop = None;
    if let Some(goal) = choice.goal {
        // A goal command never joins a running turn. One that starts or ends goal work stops the
        // run and goes first in the queue; the rest wait.
        let target = match &mode {
            Mode::Steer(id) | Mode::Restart(id) => find(runs, id),
            Mode::Queue if command.delivery_intent.is_some() => {
                runs.iter().rev().find(|run| delegation::is_live_run(run))
            }
            _ => None,
        };
        if let Some(target) = target {
            let stops = match goal {
                GoalCommand::Set | GoalCommand::Resume => true,
                GoalCommand::Clear | GoalCommand::Pause => plan
                    .provider_threads(thread_id)?
                    .iter()
                    .find(|candidate| Some(&candidate.id) == target.provider_thread_id.as_ref())
                    .and_then(|found| found.goal.as_ref())
                    .is_some_and(|goal| goal.status == GoalStatus::Active),
                GoalCommand::Show => false,
            };
            if stops
                && !unattended
                && delegation::is_live_run(target)
                && !view
                    .message(&target.user_message_id)?
                    .is_some_and(|message| is_maintenance(&message))
                && !view.stop_reached(thread_id, &target.id)?
            {
                stop = Some(QueuedRunStop {
                    run_id: target.id.clone(),
                    reason: "Stopped to apply /goal",
                    skips_held_queue: false,
                });
            }
            mode = Mode::Queue;
        }
    }
    let server_made = matches!(
        command.creation_source,
        OrchestrationV2CreationSource::Server | OrchestrationV2CreationSource::Provider
    );
    let continuation_start =
        command.restart_continuation_of_run_id.is_some() && mode == Mode::Start;
    if command.notification.is_some()
        && (command.created_by != OrchestrationV2Actor::Agent
            || !server_made
            || (mode != Mode::Queue && !continuation_start))
    {
        return Err(refused(
            command,
            "Notifications must be server- or provider-created queued messages.",
        ));
    }
    let delegated_completion = delegated_completion(plan, command, runs, &mode)?;
    // A steer that switches provider needs a new turn. A provider that cannot restart its turn
    // for new input takes it after the turn.
    if let Mode::Steer(id) = &mode
        && let Some(selection) = &command.model_selection
        && let Some(target) = find(runs, id)
        && is_active(target)
        && target.provider_instance_id != selection.instance_id
        && !view.stop_reached(thread_id, &target.id)?
    {
        // Before the provider session starts, the adapter's capabilities stand in for its own.
        let waits = match run_session(plan, thread_id, target)? {
            Some(session) => policy::provider_switch_waits_for_turn(&session.capabilities.turns),
            None => policy::provider_switch_waits_for_turn(
                &capabilities(
                    plan,
                    &command.command_id,
                    COMMAND,
                    &target.provider_instance_id,
                )?
                .turns,
            ),
        };
        if waits {
            mode = Mode::Queue;
        }
    }
    // A provider that can stop a turn but not restart it with new input runs a restart as the
    // next turn: first in the queue, with the running turn stopped.
    if let Mode::Restart(id) = &mode
        && !is_maintenance_command(&command.text, &command.attachments)
        && let Some(target) = find(runs, id)
        && target.status == RunStatus::Running
        && let Some(session) = run_session(plan, thread_id, target)?
    {
        let turns = &session.capabilities.turns;
        if turns.supports_interrupt
            && turns.supports_queued_messages
            && !turns.supports_steering_by_interrupt_restart
            && !view
                .message(&target.user_message_id)?
                .is_some_and(|message| is_maintenance(&message))
            && !view.stop_reached(thread_id, &target.id)?
        {
            stop = Some(QueuedRunStop {
                run_id: target.id.clone(),
                reason: "Stopped to send a new message",
                skips_held_queue: true,
            });
            mode = Mode::Queue;
        }
    }
    if let Some(active) = notice_target(plan, choice, delegated_completion.as_ref())? {
        mode = Mode::Steer(active);
    }
    Ok(Joined {
        mode,
        stop,
        delegated_completion,
    })
}

fn delegated_completion(
    plan: &PlanBuilder<'_>,
    command: &MessageDispatch,
    runs: &[OrchestrationV2Run],
    mode: &Mode,
) -> Result<Option<OrchestrationV2ConversationMessageDelegatedCompletion>, Error> {
    let Some(requested) = &command.delegated_completion else {
        return Ok(None);
    };
    if command.created_by != OrchestrationV2Actor::Agent
        || command.creation_source != OrchestrationV2CreationSource::Server
        || *mode != Mode::Queue
    {
        return Err(refused(
            command,
            "Delegated completion delivery must be a server-created queued message.",
        ));
    }
    let view = plan.decision().view;
    let delivery = find(runs, &requested.parent_run_id)
        .and_then(|parent| parent.delegated_completion.as_ref())
        .filter(|cohort| cohort.disposition == Disposition::Open)
        .and_then(|cohort| cohort.delivery.as_ref())
        .filter(|delivery| {
            delivery.generation == requested.generation && delivery.message_id == command.message_id
        });
    let stored = plan.message(&command.message_id)?;
    let resend = match &stored {
        Some(message) if command.steer_follow_up_of_run_id.is_none() => {
            !is_undelivered_mailbox_steer(view, &command.thread_id, message)?
        }
        _ => false,
    };
    match delivery {
        Some(delivery) if !resend => Ok(Some(
            OrchestrationV2ConversationMessageDelegatedCompletion {
                parent_run_id: requested.parent_run_id.clone(),
                generation: delivery.generation,
                task_ids: delivery.task_ids.clone(),
            },
        )),
        _ => Err(refused(
            command,
            "Delegated completion delivery is no longer dispatchable.",
        )),
    }
}

/// The running turn a background result is steered into. A turn is never interrupted or
/// restarted for one.
fn notice_target(
    plan: &PlanBuilder<'_>,
    choice: &Choice<'_>,
    delegated_completion: Option<&OrchestrationV2ConversationMessageDelegatedCompletion>,
) -> Result<Option<RunId>, Error> {
    let command = choice.command;
    let view = plan.decision().view;
    let thread_id = &command.thread_id;
    let source = command
        .notification
        .as_ref()
        .map(|notification| &notification.source);
    let goal_notice = command.creation_source == OrchestrationV2CreationSource::Server
        && match source {
            Some(OrchestrationV2NotificationSource::Command(_)) => true,
            Some(OrchestrationV2NotificationSource::Monitor(source)) => {
                source.pull_request.is_some()
            }
            _ => false,
        };
    let launch_notice =
        is_launch_completion(command.creation_source, command.notification.as_ref());
    // A steer follow-up was declined by the active turn; steering it again loses it. Steering
    // refuses a command, so a notice that reads like one stays queued.
    if choice.fresh_context
        || command.steer_follow_up_of_run_id.is_some()
        || is_slash_command(&command.text, &command.attachments)
    {
        return Ok(None);
    }
    let wanted = match delegated_completion {
        Some(completion) => {
            let mut always = true;
            for id in &completion.task_ids {
                always &= view
                    .subagent(id)?
                    .is_some_and(|task| task.completion_wake == Some(CompletionWake::Always));
            }
            always
        }
        None => {
            matches!(
                source,
                Some(OrchestrationV2NotificationSource::DelegatedTask(_))
            ) || launch_notice
                || goal_notice
        }
    };
    if !wanted {
        return Ok(None);
    }
    let Some(active) = choice
        .runs
        .iter()
        .find(|run| run.status == RunStatus::Running)
    else {
        return Ok(None);
    };
    let provider_threads = plan.provider_threads(thread_id)?;
    let Some(provider_thread) = provider_threads
        .iter()
        .find(|row| Some(&row.id) == active.provider_thread_id.as_ref())
    else {
        return Ok(None);
    };
    let Some(session_id) = &provider_thread.provider_session_id else {
        return Ok(None);
    };
    let goal_active = provider_thread
        .goal
        .as_ref()
        .is_some_and(|goal| goal.status == GoalStatus::Active);
    if running_turn(&run_turns(view, thread_id, &active.id)?, active).is_none()
        || (goal_notice && !goal_active)
        || (launch_notice
            && !unattended_steer_allowed(
                plan,
                thread_id,
                choice.runs,
                &active.id,
                &active.model_selection,
                !command.attachments.is_empty(),
            )?)
        || view
            .message(&active.user_message_id)?
            .is_some_and(|message| is_maintenance(&message))
    {
        return Ok(None);
    }
    let Some(session) = plan.decision().facts.sessions.get(session_id) else {
        return Ok(None);
    };
    let turns = &session.provider_session.capabilities.turns;
    // Only a steer receipt proves the model read a launch notice; elsewhere it queues.
    let steers = turns.supports_active_steering
        && turns.active_steering_interrupts_tools != Some(true)
        && (!launch_notice || session.reports_steer_acceptance)
        && !view.stop_reached(thread_id, &active.id)?;
    Ok(steers.then(|| active.id.clone()))
}
