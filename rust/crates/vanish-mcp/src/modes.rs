//! What a chat may start: nothing with more rights than it has (`delegatedTaskModes.ts`).

use vanish_contracts::{
    OrchestratorMcpFailureCode as Code, OrchestratorMcpInteractionMode, OrchestratorMcpRuntimeMode,
    ProviderInstanceId, ProviderInteractionMode, ProviderOptionDescriptor, ProviderOptionSelection,
    RuntimeMode,
};

use crate::error::Failure;

fn runtime_rank(mode: RuntimeMode) -> u8 {
    match mode {
        RuntimeMode::ApprovalRequired => 0,
        RuntimeMode::AutoAcceptEdits => 1,
        RuntimeMode::Auto => 2,
        RuntimeMode::FullAccess => 3,
    }
}

fn interaction_rank(mode: ProviderInteractionMode) -> u8 {
    u8::from(mode != ProviderInteractionMode::Plan)
}

/// `None` for a mode taken over from the parent.
pub(crate) fn asked_runtime(mode: Option<OrchestratorMcpRuntimeMode>) -> Option<RuntimeMode> {
    mode?.as_str().parse().ok()
}

pub(crate) fn asked_interaction(
    mode: Option<OrchestratorMcpInteractionMode>,
) -> Option<ProviderInteractionMode> {
    mode?.as_str().parse().ok()
}

/// The mode a chat starts in: the one asked for, never above the parent's. A mode the parent
/// gives and the program does not have becomes the broadest one below it that it has.
pub(crate) fn resolve_runtime_mode(
    parent: RuntimeMode,
    asked: Option<RuntimeMode>,
    program: Option<(&ProviderInstanceId, &[RuntimeMode])>,
) -> Result<RuntimeMode, Failure> {
    let resolved = asked.unwrap_or(parent);
    if runtime_rank(resolved) > runtime_rank(parent) {
        return Err(Failure::new(
            Code::RuntimeModeEscalationDenied,
            format!("Child runtime mode {resolved} is broader than parent mode {parent}."),
        ));
    }
    let Some((instance, supported)) =
        program.filter(|(_, supported)| !supported.is_empty() && !supported.contains(&resolved))
    else {
        return Ok(resolved);
    };
    if asked.is_some() {
        let names: Vec<&str> = supported.iter().map(|mode| mode.as_str()).collect();
        return Err(Failure::invalid(format!(
            "Provider {instance} does not offer runtime mode {resolved}, so it would run as approval-required. Use one of: {}.",
            names.join(", "),
        )));
    }
    Ok(supported
        .iter()
        .copied()
        .filter(|mode| runtime_rank(*mode) <= runtime_rank(resolved))
        .max_by_key(|mode| runtime_rank(*mode))
        .unwrap_or(RuntimeMode::ApprovalRequired))
}

pub(crate) fn resolve_interaction_mode(
    parent: ProviderInteractionMode,
    asked: Option<ProviderInteractionMode>,
) -> Result<ProviderInteractionMode, Failure> {
    let resolved = asked.unwrap_or(parent);
    if interaction_rank(resolved) > interaction_rank(parent) {
        return Err(Failure::new(
            Code::InteractionModeEscalationDenied,
            format!("Child interaction mode {resolved} is broader than parent mode {parent}."),
        ));
    }
    Ok(resolved)
}

fn is_agent_mode(
    selection: &ProviderOptionSelection,
    descriptors: &[ProviderOptionDescriptor],
) -> bool {
    descriptors.iter().any(|descriptor| {
        matches!(descriptor, ProviderOptionDescriptor::Select(select)
            if select.id == selection.id
                && select.role.is_some_and(|role| role.as_str() == "mode"))
    })
}

/// A program's own mode can skip the questions a runtime mode asks, so only a chat with full
/// access may pick one. `held` is what the chat already runs with.
pub(crate) fn refuse_agent_mode(
    caller: RuntimeMode,
    picked: &[ProviderOptionSelection],
    descriptors: &[ProviderOptionDescriptor],
    held: &[ProviderOptionSelection],
) -> Result<(), Failure> {
    if caller == RuntimeMode::FullAccess {
        return Ok(());
    }
    let pick = picked
        .iter()
        .find(|selection| is_agent_mode(selection, descriptors) && !held.contains(selection));
    pick.map_or(Ok(()), |pick| {
        Err(Failure::new(
            Code::RuntimeModeEscalationDenied,
            format!(
                "Option {} sets the agent's own mode, which Vanish cannot hold to {caller}. Only a full-access caller may set it; leave it out.",
                pick.id
            ),
        ))
    })
}
