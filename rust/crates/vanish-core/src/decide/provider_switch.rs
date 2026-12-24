//! Changing a thread's provider, instance or model (today's `ProviderSwitchService.ts`,
//! `ProviderSessionTransitionPolicy.ts` and the `provider.switch` and
//! `thread.model-selection.set` commands). Package D.

use vanish_contracts::{
    CommandId, ModelSelection, OrchestrationV2Command,
    OrchestrationV2DomainEventThreadArchivedType as ThreadEvent, OrchestrationV2ProviderSession,
    OrchestrationV2ProviderSessionDetached, OrchestrationV2ProviderSessionStatus,
    OrchestrationV2ProviderThread, OrchestrationV2ProviderTurnStatus, OrchestrationV2RunStatus,
    OrchestrationV2SessionCapabilities, ProviderDriverKind, ProviderSessionId, ThreadId,
};

use super::{PlanBuilder, policy, thread_state};
use crate::model::{Command, EffectRequest, Error, EventBody, ProviderFacts};

/// How a thread gets from its current selection to another one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SwitchPlan {
    pub instance_changed: bool,
    /// Another instance that shares the native history: the thread goes on in a new session.
    pub restart_and_resume: bool,
    pub release_provider_session_ids: Vec<ProviderSessionId>,
}

fn is_live(session: &OrchestrationV2ProviderSession) -> bool {
    !matches!(
        session.status,
        OrchestrationV2ProviderSessionStatus::Stopped | OrchestrationV2ProviderSessionStatus::Error
    )
}

/// Whether a session of `driver` can take the change from `current` to `target` of the same
/// instance. The error says why not.
pub fn check_selection_change(
    driver: &ProviderDriverKind,
    session: &OrchestrationV2SessionCapabilities,
    current: &ModelSelection,
    target: &ModelSelection,
) -> Result<(), String> {
    // Claude and Codex take any change on the next turn; an ACP agent may not offer the model.
    if driver.as_str() == "antigravity"
        && current.model != target.model
        && !session.supports_model_switch_in_session
    {
        return Err("The active ACP session does not expose a model-switch capability.".to_owned());
    }
    Ok(())
}

/// Instances that resume each other's native threads have the same key.
fn continuation_key(
    facts: &ProviderFacts,
    instance: &vanish_contracts::ProviderInstanceId,
) -> String {
    facts.continuation_key.clone().unwrap_or_else(|| {
        let driver = facts.driver.as_ref().map_or("", ProviderDriverKind::as_str);
        format!("{driver}:instance:{}", instance.as_str())
    })
}

/// The plan of one switch. `sessions` and `provider_threads` are the thread's.
struct Switch<'a> {
    current: &'a ModelSelection,
    target: &'a ModelSelection,
    active_provider_thread: Option<&'a vanish_contracts::ProviderThreadId>,
    sessions: &'a [OrchestrationV2ProviderSession],
    provider_threads: &'a [OrchestrationV2ProviderThread],
}

/// `Err` carries why the switch cannot happen.
fn plan_of(
    providers: &std::collections::BTreeMap<vanish_contracts::ProviderInstanceId, ProviderFacts>,
    switch: &Switch<'_>,
) -> Result<SwitchPlan, String> {
    let Switch {
        current,
        target,
        sessions,
        ..
    } = *switch;
    let unavailable = || "The target provider instance is unavailable.".to_owned();
    let target_facts = providers.get(&target.instance_id).ok_or_else(unavailable)?;
    let target_driver = target_facts.driver.as_ref().ok_or_else(unavailable)?;
    if !target_facts.enabled {
        return Err(unavailable());
    }
    let instance_changed = current.instance_id != target.instance_id;
    // The newest live session of the current instance, and the capabilities it last reported.
    let mut own: Vec<_> = sessions
        .iter()
        .filter(|session| session.provider_instance_id == current.instance_id)
        .collect();
    own.sort_by_key(|session| std::cmp::Reverse(session.updated_at));
    let current_session = own.iter().copied().find(|session| is_live(session));
    let negotiated = current_session.or_else(|| own.first().copied());
    let has_provider_thread = switch.provider_threads.iter().any(|thread| {
        Some(&thread.id) == switch.active_provider_thread
            && thread.provider_instance_id == current.instance_id
            && thread.native_thread_ref.is_some()
    });
    let selection_changed = !thread_state::model_selections_equal(current, target);

    // What there is to go on with.
    let resumable = providers
        .get(&current.instance_id)
        .and_then(|facts| Some((facts, facts.driver.as_ref()?)))
        .filter(|_| current_session.is_some() || has_provider_thread)
        .is_some_and(|(facts, driver)| {
            driver == target_driver
                && continuation_key(facts, &current.instance_id)
                    == continuation_key(target_facts, &target.instance_id)
        });
    let restart_and_resume = resumable && instance_changed;
    if resumable && !instance_changed && selection_changed {
        // With no session record left there is nothing to switch in place.
        if let Some(session) = negotiated {
            check_selection_change(
                target_driver,
                &session.capabilities.sessions,
                current,
                target,
            )?;
        }
    }
    // Without a resumable conversation the target starts from a handoff.
    let release_provider_session_ids = sessions
        .iter()
        .filter(|session| {
            is_live(session)
                && if restart_and_resume {
                    // Only the replaced session: its peers can serve other threads.
                    current_session.is_some_and(|current| current.id == session.id)
                } else {
                    !resumable && session.provider_instance_id != target.instance_id
                }
        })
        .map(|session| session.id.clone())
        .collect();
    Ok(SwitchPlan {
        instance_changed,
        restart_and_resume,
        release_provider_session_ids,
    })
}

/// How `thread_id` gets from `current` to `target`. A switch that cannot happen refuses the
/// message that asked for it.
pub fn switch_plan(
    plan: &mut PlanBuilder<'_>,
    thread_id: &ThreadId,
    current: &ModelSelection,
    target: &ModelSelection,
) -> Result<SwitchPlan, Error> {
    let decision = plan.decision();
    let thread = plan
        .thread(thread_id)?
        .ok_or_else(|| Error::ThreadNotFound {
            thread_id: thread_id.clone(),
        })?;
    let sessions = decision.view.provider_sessions(thread_id)?;
    let provider_threads = plan.provider_threads(thread_id)?;
    plan_of(
        &decision.facts.providers,
        &Switch {
            current,
            target,
            active_provider_thread: thread.active_provider_thread_id.as_ref(),
            sessions: &sessions,
            provider_threads: &provider_threads,
        },
    )
    .map_err(|reason| match &decision.context.command_id {
        Some(command_id) => policy::refused(command_id, "message.dispatch", reason),
        None => Error::Projection {
            thread_id: thread_id.clone(),
            cause: Some(reason),
        },
    })
}

/// `provider.switch` and `thread.model-selection.set`.
pub(super) fn decide(plan: &mut PlanBuilder<'_>, command: &Command) -> Result<(), Error> {
    let Command::Client(command) = command else {
        return Ok(());
    };
    let (command_id, thread_id, selection, command_type, is_model_set) = match command.as_ref() {
        OrchestrationV2Command::ProviderSwitch(command) => (
            &command.command_id,
            &command.thread_id,
            &command.model_selection,
            "provider.switch",
            false,
        ),
        OrchestrationV2Command::ThreadModelSelectionSet(command) => (
            &command.command_id,
            &command.thread_id,
            &command.model_selection,
            "thread.model-selection.set",
            true,
        ),
        _ => return Ok(()),
    };
    let decision = plan.decision();
    let refused = |cause: String| policy::refused(command_id, command_type, cause);
    let thread = plan
        .thread(thread_id)?
        .ok_or_else(|| Error::ThreadNotFound {
            thread_id: thread_id.clone(),
        })?;
    if thread.deleted_at.is_some() {
        return Err(refused(format!(
            "Thread {} is deleted.",
            thread_id.as_str()
        )));
    }
    if !decision
        .facts
        .providers
        .contains_key(&selection.instance_id)
    {
        return Err(Error::ProviderAdapter {
            command_id: command_id.clone(),
            provider_instance_id: selection.instance_id.clone(),
            cause: None,
        });
    }
    let sessions = decision.view.provider_sessions(thread_id)?;
    let provider_threads = plan.provider_threads(thread_id)?;
    let switch = plan_of(
        &decision.facts.providers,
        &Switch {
            current: &thread.model_selection,
            target: selection,
            active_provider_thread: thread.active_provider_thread_id.as_ref(),
            sessions: &sessions,
            provider_threads: &provider_threads,
        },
    )
    .map_err(refused)?;
    let releases = switch.instance_changed || !switch.release_provider_session_ids.is_empty();
    if releases {
        policy::ensure_provider_can_change(decision, command_id, command_type, &thread)?;
        let runs = decision.view.command_runs(thread_id)?;
        if runs.iter().any(thread_state::is_active_run) {
            return Err(Error::ProviderSelectionBusy {
                command_id: command_id.clone(),
                thread_id: thread_id.clone(),
            });
        }
    }
    let live: Vec<&OrchestrationV2ProviderSession> = sessions
        .iter()
        .filter(|session| {
            switch.release_provider_session_ids.contains(&session.id) && is_live(session)
        })
        .collect();
    for session in &live {
        // Detaching ends the work running inside the session.
        if policy::session_has_background_work(decision, &session.id) {
            return Err(refused(
                "The current session is still running background agents or commands, and this change would end them. Wait for them to finish, or press Stop, then try again."
                    .to_owned(),
            ));
        }
    }

    let now = decision.now;
    let mut updated = (*thread).clone();
    updated.provider_instance_id = selection.instance_id.clone();
    updated.model_selection = selection.clone();
    updated.updated_at = now;
    let kind = if is_model_set && thread.provider_instance_id == selection.instance_id {
        ThreadEvent::ThreadModelSelectionUpdated
    } else {
        ThreadEvent::ThreadProviderSwitched
    };
    let meta = plan.meta(thread_id)?.instance(&selection.instance_id);
    plan.push(meta, EventBody::Thread(kind, Box::new(updated)));

    if is_model_set && !releases {
        apply_to_running_turn(plan, command_id, thread_id, selection)?;
    }

    for session in live {
        const REASON: &str = "Provider or model selection changed.";
        let meta = plan
            .meta(thread_id)?
            .driver(&session.driver)
            .instance(&session.provider_instance_id);
        plan.push(
            meta,
            EventBody::ProviderSessionDetached(Box::new(OrchestrationV2ProviderSessionDetached {
                provider_session_id: session.id.clone(),
                detached_at: now,
                reason: Some(REASON.to_owned()),
            })),
        );
        plan.effect(
            format!(
                "effect:{}:provider-session.detach:{}",
                command_id.as_str(),
                session.id.as_str()
            ),
            thread_id,
            EffectRequest::ProviderSessionDetach {
                provider_session_id: session.id.clone(),
                detail: Some(REASON.to_owned()),
                revoke_mcp_credential: None,
                handoff_provider_thread: None,
                handoff_run_id: None,
            },
        );
    }
    Ok(())
}

/// A model change within the instance reaches the turn that runs now.
fn apply_to_running_turn(
    plan: &mut PlanBuilder<'_>,
    command_id: &CommandId,
    thread_id: &ThreadId,
    selection: &ModelSelection,
) -> Result<(), Error> {
    let view = plan.decision().view;
    let runs = view.runs(thread_id)?;
    let Some(run) = runs
        .iter()
        .find(|run| run.status == OrchestrationV2RunStatus::Running)
    else {
        return Ok(());
    };
    let provider_threads = view.provider_threads(thread_id)?;
    let Some(provider_thread) = thread_state::provider_thread_for_run(&provider_threads, run)
    else {
        return Ok(());
    };
    let Some(session_id) = provider_thread.provider_session_id.as_ref() else {
        return Ok(());
    };
    let turning = view.provider_turns(thread_id)?.iter().any(|turn| {
        turn.status == OrchestrationV2ProviderTurnStatus::Running
            && turn.provider_thread_id == provider_thread.id
            && turn.run_attempt_id == run.active_attempt_id
            && Some(&turn.node_id) == run.root_node_id.as_ref()
    });
    if turning && plan.decision().facts.sessions.contains_key(session_id) {
        plan.effect(
            format!(
                "effect:{}:provider-session.apply-model-selection",
                command_id.as_str()
            ),
            thread_id,
            EffectRequest::ProviderSessionApplyModelSelection {
                provider_session_id: session_id.clone(),
                provider_thread_id: provider_thread.id.clone(),
                model_selection: Box::new(selection.clone()),
            },
        );
    }
    Ok(())
}
