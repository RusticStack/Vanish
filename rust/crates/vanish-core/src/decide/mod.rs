//! Decisions: command, state view, facts, clock and ids in; events, effects and effects to
//! cancel out, or an error. Pure: nothing here writes, calls a provider or reads a clock.
//!
//! | One thread | Several threads |
//! |---|---|
//! | [`metadata`], [`messages`], [`queue`], [`runs`], [`requests`], [`stop`] | [`delegation`], [`fork`], [`handoff`], [`provider_switch`], [`settlement`] |
//!
//! All plan with [`PlanBuilder`]. Those of the second column reuse the commands of the first by
//! calling the module's `decide` with a command they build, or the helpers in [`queue`].

pub mod background;
pub mod citations;
pub mod delegation;
pub mod fork;
pub mod handoff;
pub mod idle_compaction;
pub mod items;
pub(crate) mod limit_recovery;
pub mod messages;
pub mod metadata;
pub mod notification;
pub mod plan;
pub mod policy;
pub mod project;
pub mod provider_switch;
pub mod pull_requests;
pub mod queue;
pub(crate) mod reactions;
pub mod requests;
pub mod restart_note;
pub mod runs;
pub mod settlement;
pub mod stop;
pub(crate) mod task_result;
pub(crate) mod text;
mod thread_change;
pub mod thread_state;
pub mod view;

use vanish_contracts::{DateTimeUtc, OrchestrationV2Command};

pub use plan::PlanBuilder;
pub use view::View;

use crate::model::{
    Command, DecideContext, Error, EventBody, Facts, IdSource, Plan, ServerCommand,
};

/// Everything one decision reads.
pub struct Decision<'a> {
    pub view: &'a View<'a>,
    pub facts: &'a Facts,
    pub context: &'a DecideContext,
    pub now: DateTimeUtc,
    pub ids: &'a dyn IdSource,
}

/// Decides one command. The receipt was already checked: see [`crate::dispatch`].
pub fn decide(command: &Command, decision: &Decision<'_>) -> Result<Plan, Error> {
    let mut plan = PlanBuilder::new(decision);
    let (planner, _) = route(command);
    planner(&mut plan, command)?;
    if let Some(task) = &decision.context.cancelled_task {
        let mut meta = plan.meta(&task.thread_id)?.node(&task.id);
        meta.occurred_at = task.updated_at;
        plan.push(meta, EventBody::SubagentUpdated(task.clone()));
    }
    Ok(plan.finish())
}

type Planner = fn(&mut PlanBuilder<'_>, &Command) -> Result<(), Error>;

/// Which live processes a decision can affect.
#[derive(Clone, Copy)]
pub(crate) enum FactScope<'a> {
    Stored,
    Providers,
    Thread(&'a vanish_contracts::ThreadId),
    All,
}

pub(crate) fn fact_scope(command: &Command) -> FactScope<'_> {
    route(command).1
}

/// Keep each command's live reads beside the decision that needs them.
fn route(command: &Command) -> (Planner, FactScope<'_>) {
    use FactScope::{Providers, Stored};
    use OrchestrationV2Command as C;
    use ServerCommand as S;
    let thread = FactScope::Thread(command.thread_id());
    match command {
        Command::Client(command) => match command.as_ref() {
            C::ThreadCreate(create) if create.initial_message.is_some() => {
                (metadata::decide, Providers)
            }
            C::ThreadMetadataUpdate(change)
                if change.worktree_path.is_some() || change.continuation.is_some() =>
            {
                (metadata::decide, thread)
            }
            C::ThreadRuntimeModeSet(_) => (metadata::decide, thread),
            C::ThreadCreate(_)
            | C::ThreadArchive(_)
            | C::ThreadUnarchive(_)
            | C::ThreadDelete(_)
            | C::ThreadGroupSet(_)
            | C::ThreadPin(_)
            | C::ThreadUnpin(_)
            | C::ThreadPinReorder(_)
            | C::ThreadActiveReorder(_)
            | C::ThreadVisit(_)
            | C::ThreadMarkUnread(_)
            | C::ThreadMetadataUpdate(_)
            | C::ThreadPullRequestLink(_)
            | C::ThreadPullRequestUnlink(_)
            | C::ThreadPullRequestLinkSync(_)
            | C::ThreadPullRequestWatch(_)
            | C::ThreadPullRequestSync(_)
            | C::ThreadTitleRegenerationComplete(_)
            | C::ThreadInteractionModeSet(_) => (metadata::decide, Stored),
            C::MessageDispatch(_) => (messages::decide, thread),
            C::NotificationDeliveryAccept(_) => (messages::decide, Stored),
            C::QueuedMessagePromoteToSteer(_) => (queue::decide, thread),
            C::QueueResume(_)
            | C::QueuedRunStart(_)
            | C::QueuedRunReorder(_)
            | C::QueuedRunCancel(_) => (queue::decide, Stored),
            C::QueuedRunEdit(_) => (queue::decide, Providers),
            C::PreparedRunRelease(_)
            | C::PreparedRunProgress(_)
            | C::PreparedRunFail(_)
            | C::PreparedRunRetry(_)
            | C::ProviderSessionDetach(_) => (runs::decide, Stored),
            C::CheckpointRollback(_) => (runs::decide, Providers),
            C::RuntimeRequestRespond(_) => (requests::decide, thread),
            C::ThreadUserInputDismiss(_) => (requests::decide, Stored),
            C::ThreadStop(_) | C::RunInterrupt(_) => (stop::decide, thread),
            C::SubagentStop(_) => (stop::decide, Stored),
            C::DelegatedTaskRequest(_) => (delegation::decide, Providers),
            C::ThreadCreatedRecord(_)
            | C::DelegatedTaskWakePolicy(_)
            | C::DelegatedTaskCompletionDeliveryAcknowledge(_)
            | C::DelegatedTaskCompletionDeliveryDispose(_) => (delegation::decide, Stored),
            C::ThreadFork(_) | C::ThreadMergeBack(_) => (fork::decide, Stored),
            C::ProviderSwitch(_) | C::ThreadModelSelectionSet(_) => {
                (provider_switch::decide, thread)
            }
            C::ThreadAutoSettle(_) => (settlement::decide, thread),
            C::ThreadSettle(_)
            | C::ThreadUnsettle(_)
            | C::ThreadSnooze(_)
            | C::ThreadUnsnooze(_)
            | C::ThreadAutoSettleSet(_) => (settlement::decide, Stored),
        },
        Command::Server(command) => match command.as_ref() {
            S::ThreadWorkspaceMove { .. } | S::ThreadPullRequestWatchSync { wake: Some(_), .. } => {
                (metadata::decide, thread)
            }
            S::ThreadProjectAdoptFolder { .. }
            | S::ThreadPullRequestWatchChecksReopen { .. }
            | S::ThreadPullRequestWatchSync { .. } => (metadata::decide, Stored),
            S::ThreadPullRequestSnoozeEnd { .. } => (settlement::decide, Stored),
            S::RunOutputSubmit { .. } | S::CheckpointRollbackFail { .. } => (runs::decide, Stored),
            S::RuntimeRequestDeliveryFail { .. }
            | S::SecretRequestRecord { .. }
            | S::HandoffRequestRecord { .. } => (requests::decide, Stored),
            S::ThreadInterruptUnresponsive { .. }
            | S::ThreadBackgroundWorkSettle { .. }
            | S::InterruptIfRunning(_) => (stop::decide, thread),
            S::DelegatedTaskSessionsRelease { .. } => (delegation::decide, thread),
            S::DelegatedTaskRemoteRequest { .. }
            | S::DelegatedTaskRemoteStart { .. }
            | S::DelegatedTaskRemoteComplete { .. }
            | S::DelegatedTaskRemoteStop { .. }
            | S::DelegatedTaskFinalize { .. }
            | S::DelegatedTaskDeliverySettle { .. }
            | S::DelegatedTaskDeliveryReopen { .. } => (delegation::decide, Stored),
            S::ThreadHoldsRelease { .. } | S::RestartContinuationRetry { .. } => {
                (reactions::decide, Stored)
            }
            S::ThreadHandoffUpdate { .. } => (handoff::decide, thread),
        },
    }
}
