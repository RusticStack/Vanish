//! The live runtime policy (`RuntimePolicy.ts`), and the command rules of
//! `CommandPolicy.ts`, which are private to the planners. Package C.

use std::collections::BTreeMap;
use std::sync::Arc;

use serde_json::Value;
use vanish_contracts::{
    ChatAttachment, CommandId, ModelSelection, OrchestrationV2AppThread,
    OrchestrationV2NativeRefStrength, OrchestrationV2ProviderCapabilities,
    OrchestrationV2RunStatus, OrchestrationV2TurnCapabilities as Turns, ProjectId,
    ProviderInstanceId, ProviderInteractionMode, ProviderSessionId, Redacted, RuntimeMode,
    ThreadId,
};

use super::Decision;
use crate::model::{
    EffectStatus, Error, ModeKind, PolicyInput, ResolveRuntimePolicy, RuntimePolicy, SettingsSource,
};
use crate::store::reads;

/// What the live policy needs from the server beyond the thread and its project.
pub trait PolicyHost: Send + Sync {
    /// Empty when the instance supports every mode.
    fn supported_runtime_modes(&self, instance: &ProviderInstanceId) -> Vec<RuntimeMode>;

    /// The thread's tracked folders (`ProviderAdapterRuntimeWorkspace`) and the variables of the
    /// agent's processes (the source control account of the checkout).
    fn workspace(
        &self,
        project: Option<&ProjectId>,
        worktree_path: Option<&str>,
        instance: &ProviderInstanceId,
        cwd: &str,
    ) -> (Option<Value>, BTreeMap<String, Redacted<String>>);
}

pub struct LiveRuntimePolicy {
    #[expect(
        dead_code,
        reason = "the managed mode limit is gone; callers still pass them"
    )]
    settings: Arc<dyn SettingsSource>,
    host: Option<Arc<dyn PolicyHost>>,
}

impl LiveRuntimePolicy {
    #[must_use]
    pub fn new(settings: Arc<dyn SettingsSource>) -> Self {
        Self {
            settings,
            host: None,
        }
    }

    #[must_use]
    pub fn with_host(mut self, host: Arc<dyn PolicyHost>) -> Self {
        self.host = Some(host);
        self
    }
}

impl ResolveRuntimePolicy for LiveRuntimePolicy {
    fn resolve(&self, input: PolicyInput<'_>) -> Result<RuntimePolicy, Error> {
        let thread = input.thread;
        let instance = &input.model_selection.instance_id;
        let supported = self
            .host
            .as_ref()
            .map(|host| host.supported_runtime_modes(instance))
            .unwrap_or_default();
        let runtime_mode = if supported.is_empty() || supported.contains(&thread.runtime_mode) {
            thread.runtime_mode
        } else {
            RuntimeMode::ApprovalRequired
        };
        let cwd = match (&thread.worktree_path, input.project) {
            (Some(path), _) => path.clone(),
            (None, Some(project)) => project.workspace_root.clone(),
            (None, None) => {
                return Err(Error::Projection {
                    thread_id: thread.id.clone(),
                    cause: Some(format!(
                        "Failed to resolve runtime policy for provider instance {} in project {}.",
                        instance.as_str(),
                        thread.project_id.as_str()
                    )),
                });
            }
        };
        let (workspace, environment) = match &self.host {
            Some(host) if input.include_workspace => host.workspace(
                Some(&thread.project_id),
                thread.worktree_path.as_deref(),
                instance,
                &cwd,
            ),
            _ => (None, BTreeMap::new()),
        };
        Ok(RuntimePolicy {
            runtime_mode,
            interaction_mode: thread.interaction_mode,
            cwd: Some(cwd),
            approval_policy: None,
            sandbox_policy: None,
            workspace,
            environment,
        })
    }
}

/// The error of a command the rules refuse (`OrchestratorDispatchError`).
pub(super) fn refused(
    command_id: &CommandId,
    command_type: &str,
    cause: impl Into<String>,
) -> Error {
    Error::Dispatch {
        command_id: command_id.clone(),
        command_type: command_type.to_owned(),
        cause: Some(cause.into()),
    }
}

/// Whose capabilities a rule asks about.
pub(super) struct Check<'a> {
    pub command_id: &'a CommandId,
    pub command_type: &'a str,
    pub provider_instance_id: &'a ProviderInstanceId,
    pub capabilities: &'a OrchestrationV2ProviderCapabilities,
}

impl Check<'_> {
    fn unsupported(&self, capability: &str, detail: &str) -> Error {
        refused(
            self.command_id,
            self.command_type,
            format!(
                "{} cannot satisfy {capability} for command {}: {detail}",
                self.provider_instance_id.as_str(),
                self.command_id.as_str()
            ),
        )
    }
}

pub(super) fn ensure_queued_messages(check: &Check<'_>) -> Result<(), Error> {
    if check.capabilities.turns.supports_queued_messages {
        Ok(())
    } else {
        Err(check.unsupported(
            "queued_messages",
            "providerInstanceId does not support app-owned queued turns",
        ))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Steering {
    Active,
    InterruptRestart,
}

pub(super) fn decide_steering(check: &Check<'_>, force_restart: bool) -> Result<Steering, Error> {
    let turns = &check.capabilities.turns;
    if !force_restart && turns.supports_active_steering {
        return Ok(Steering::Active);
    }
    if turns.supports_interrupt && turns.supports_steering_by_interrupt_restart {
        return Ok(Steering::InterruptRestart);
    }
    Err(check.unsupported(
        if force_restart || turns.supports_interrupt {
            "interrupt_restart_steering"
        } else {
            "active_steering"
        },
        if force_restart {
            "providerInstanceId cannot satisfy a required interrupt-and-restart"
        } else {
            "providerInstanceId cannot steer active turns directly or by interrupt-and-restart"
        },
    ))
}

pub(super) fn ensure_interrupt(check: &Check<'_>) -> Result<(), Error> {
    if check.capabilities.turns.supports_interrupt {
        Ok(())
    } else {
        Err(check.unsupported(
            "interrupt",
            "providerInstanceId does not support turn interrupts",
        ))
    }
}

pub(super) fn ensure_native_fork(check: &Check<'_>, from_specific_turn: bool) -> Result<(), Error> {
    let threads = &check.capabilities.threads;
    if !threads.can_fork_thread {
        return Err(check.unsupported(
            "native_fork",
            "providerInstanceId does not support native thread forks",
        ));
    }
    if from_specific_turn && !threads.can_fork_from_turn {
        return Err(check.unsupported(
            "fork_from_turn",
            "providerInstanceId cannot fork from a specific completed turn",
        ));
    }
    if check.capabilities.identity.native_thread_ids != OrchestrationV2NativeRefStrength::Strong {
        return Err(check.unsupported(
            "native_fork",
            "providerInstanceId does not expose strong native thread ids",
        ));
    }
    Ok(())
}

pub(super) fn ensure_rollback(check: &Check<'_>) -> Result<(), Error> {
    // Without native truncation, the next turn replays the kept conversation as a handoff.
    let capabilities = check.capabilities;
    if !capabilities.threads.can_rollback_thread
        || (!capabilities
            .checkpointing
            .provider_can_rollback_conversation
            && !capabilities.context.can_consume_handoff_summaries)
    {
        return Err(check.unsupported(
            "rollback",
            "providerInstanceId conversation rollback is unavailable",
        ));
    }
    if !capabilities
        .checkpointing
        .provider_rollback_returns_snapshot
    {
        return Err(check.unsupported(
            "rollback_snapshot",
            "rollback must return a providerInstanceId thread snapshot",
        ));
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ContextStrategy {
    ForkDeltaContext,
    DeltaContext,
    FullThreadSummary,
}

pub(super) fn ensure_context_handoff(
    check: &Check<'_>,
    strategy: ContextStrategy,
) -> Result<(), Error> {
    let context = &check.capabilities.context;
    let detail = if !context.can_consume_handoff_summaries {
        "providerInstanceId cannot consume handoff summaries"
    } else if !context.accepts_synthetic_user_context {
        "providerInstanceId cannot receive synthetic user context"
    } else if strategy != ContextStrategy::FullThreadSummary && !context.supports_delta_handoff {
        "providerInstanceId does not support delta handoff"
    } else if strategy == ContextStrategy::FullThreadSummary
        && !context.supports_full_thread_handoff
    {
        "providerInstanceId does not support full-thread handoff"
    } else {
        return Ok(());
    };
    Err(check.unsupported("context_handoff", detail))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ForkExecution {
    NativeFork,
    PortableContext,
}

pub(super) struct ForkSource {
    pub same_provider: bool,
    pub has_strong_native_source: bool,
    pub has_native_turn_boundary: bool,
    pub source_run_status: OrchestrationV2RunStatus,
    pub from_specific_turn: bool,
    /// Later source runs are still active.
    pub source_busy: bool,
}

pub(super) fn decide_fork_execution(
    check: &Check<'_>,
    source: &ForkSource,
) -> Result<ForkExecution, Error> {
    let threads = &check.capabilities.threads;
    // Providers that key forks on native turn ids can only fork a busy source from a turn with
    // one; a synthetic or missing boundary would fork the live conversation.
    let can_fork_busy = threads.can_fork_while_source_running == Some(true)
        && (source.has_native_turn_boundary || !check.capabilities.turns.exposes_native_turn_id);
    // Unsuccessful runs may lack native cursors; fork bounded transcripts to exclude later turns.
    let native = matches!(
        source.source_run_status,
        OrchestrationV2RunStatus::Completed | OrchestrationV2RunStatus::Waiting
    ) && source.same_provider
        && source.has_strong_native_source
        && (!source.source_busy || can_fork_busy)
        && threads.can_fork_thread
        && (!source.from_specific_turn || threads.can_fork_from_turn)
        && check.capabilities.identity.native_thread_ids
            == OrchestrationV2NativeRefStrength::Strong;
    if native {
        return Ok(ForkExecution::NativeFork);
    }
    ensure_context_handoff(check, ContextStrategy::FullThreadSummary)?;
    Ok(ForkExecution::PortableContext)
}

/// A provider that cannot restart its turn for new input runs a provider switch after the turn.
pub(super) fn provider_switch_waits_for_turn(turns: &Turns) -> bool {
    turns.supports_queued_messages
        && !(turns.supports_interrupt && turns.supports_steering_by_interrupt_restart)
}

const fn mode_rank(mode: &RuntimeMode) -> u8 {
    match mode {
        RuntimeMode::ApprovalRequired => 0,
        RuntimeMode::AutoAcceptEdits => 1,
        RuntimeMode::Auto => 2,
        RuntimeMode::FullAccess => 3,
    }
}

/// Refuses work in a mode above the caller's limit (`refuseAboveDispatchModeLimit`).
pub(super) fn ensure_within_mode_limit(
    decision: &Decision<'_>,
    command_id: &CommandId,
    thread_id: &ThreadId,
    runtime_mode: &RuntimeMode,
    interaction_mode: &ProviderInteractionMode,
) -> Result<(), Error> {
    match &decision.context.mode_limit {
        Some(limit) => refuse_above(limit, command_id, thread_id, runtime_mode, interaction_mode),
        None => Ok(()),
    }
}

/// Refuses a caller whose turn is allowed less than the thread's modes.
pub(crate) fn refuse_above(
    (max_runtime, max_interaction): &(RuntimeMode, ProviderInteractionMode),
    command_id: &CommandId,
    thread_id: &ThreadId,
    runtime_mode: &RuntimeMode,
    interaction_mode: &ProviderInteractionMode,
) -> Result<(), Error> {
    let mode = if mode_rank(runtime_mode) > mode_rank(max_runtime) {
        ModeKind::Runtime
    } else if *interaction_mode == ProviderInteractionMode::Default
        && *max_interaction == ProviderInteractionMode::Plan
    {
        ModeKind::Interaction
    } else {
        return Ok(());
    };
    Err(Error::ThreadAboveModeLimit {
        command_id: command_id.clone(),
        thread_id: thread_id.clone(),
        mode,
        runtime_mode: *runtime_mode,
        interaction_mode: *interaction_mode,
    })
}

/// A parked steer is delivered later without the caller's limit, into a turn whose modes are not
/// recorded yet: only a caller allowed any turn may park or rewrite one.
pub(super) fn limit_forbids_parked_steer(decision: &Decision<'_>) -> bool {
    decision
        .context
        .mode_limit
        .as_ref()
        .is_some_and(|(runtime, interaction)| {
            *runtime != RuntimeMode::FullAccess || *interaction == ProviderInteractionMode::Plan
        })
}

/// Whether the thread is rewinding: its provider cannot change until that is done.
pub(super) fn ensure_provider_can_change(
    decision: &Decision<'_>,
    command_id: &CommandId,
    command_type: &str,
    thread: &OrchestrationV2AppThread,
) -> Result<(), Error> {
    let Some(request) = &thread.rollback_request_id else {
        return Ok(());
    };
    let rewinding = reads::effects_by_command(decision.view.conn(), request)?
        .iter()
        .any(|effect| matches!(effect.status, EffectStatus::Pending | EffectStatus::Running));
    if rewinding {
        return Err(refused(
            command_id,
            command_type,
            "Wait for the thread to finish rewinding before changing providers.",
        ));
    }
    Ok(())
}

/// Detaching a session ends the background work inside its process (`sessionHasBackgroundWork`).
pub(super) fn session_has_background_work(
    decision: &Decision<'_>,
    session_id: &ProviderSessionId,
) -> bool {
    decision
        .facts
        .sessions
        .get(session_id)
        .is_some_and(|session| session.has_background_work)
}

/// The directory a turn's checkpoint is rooted in (`resolveCheckpointCwd`).
pub(super) fn checkpoint_cwd(
    decision: &Decision<'_>,
    thread: &OrchestrationV2AppThread,
    model_selection: &ModelSelection,
) -> Result<Option<String>, Error> {
    let project = decision.view.project(&thread.project_id)?;
    let policy = decision.facts.runtime_policy.resolve(PolicyInput {
        thread,
        model_selection,
        project: project.as_ref(),
        include_workspace: false,
    })?;
    Ok(policy.cwd)
}

/// The thread id a command is about, in errors that name one.
/// What a `/goal` message asks of the provider's goal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GoalCommand {
    Show,
    Clear,
    Pause,
    Resume,
    Set,
}

/// `None` for a message that is no `/goal` command (`parseGoalCommand`).
#[must_use]
pub fn parse_goal_command(text: &str, attachments: &[ChatAttachment]) -> Option<GoalCommand> {
    if !attachments.is_empty() {
        return None;
    }
    let rest = text.trim().strip_prefix("/goal")?;
    if !rest.is_empty() && !rest.starts_with(char::is_whitespace) {
        return None;
    }
    Some(match rest.trim().to_lowercase().as_str() {
        "" | "edit" => GoalCommand::Show,
        "clear" => GoalCommand::Clear,
        "pause" => GoalCommand::Pause,
        "resume" => GoalCommand::Resume,
        _ => GoalCommand::Set,
    })
}

pub(super) fn thread_not_found(thread_id: &ThreadId) -> Error {
    Error::ThreadNotFound {
        thread_id: thread_id.clone(),
    }
}
