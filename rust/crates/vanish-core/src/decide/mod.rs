//! Decisions: command, state view, facts, clock and ids in; events, effects and effects to
//! cancel out, or an error. Pure: nothing here writes, calls a provider or reads a clock.
//!
//! | Package C | Package D |
//! |---|---|
//! | [`view`], [`plan`], [`policy`], [`project`] | |
//! | [`metadata`], [`messages`], [`queue`], [`runs`], [`requests`], [`stop`] | [`delegation`], [`fork`], [`handoff`], [`provider_switch`], [`settlement`] |
//!
//! Package D plans with C's [`PlanBuilder`], and reuses C's commands by calling the module's
//! `decide` with a command it builds, or the helpers in [`queue`].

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
    route(command)(&mut plan, command)?;
    if let Some(task) = &decision.context.cancelled_task {
        let mut meta = plan.meta(&task.thread_id)?.node(&task.id);
        meta.occurred_at = task.updated_at;
        plan.push(meta, EventBody::SubagentUpdated(task.clone()));
    }
    Ok(plan.finish())
}

type Planner = fn(&mut PlanBuilder<'_>, &Command) -> Result<(), Error>;

/// Which module plans a command.
fn route(command: &Command) -> Planner {
    use OrchestrationV2Command as C;
    use ServerCommand as S;
    match command {
        Command::Client(command) => match command.as_ref() {
            C::ThreadCreate(_)
            | C::ThreadArchive(_)
            | C::ThreadUnarchive(_)
            | C::ThreadDelete(_)
            | C::ThreadTagSet(_)
            | C::ThreadGroupSet(_)
            | C::ThreadToolOverridesSet(_)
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
            | C::ThreadRuntimeModeSet(_)
            | C::ThreadInteractionModeSet(_) => metadata::decide,
            C::MessageDispatch(_) | C::NotificationDeliveryAccept(_) => messages::decide,
            C::QueuedMessagePromoteToSteer(_)
            | C::QueueResume(_)
            | C::QueuedRunStart(_)
            | C::QueuedRunReorder(_)
            | C::QueuedRunCancel(_)
            | C::QueuedRunEdit(_) => queue::decide,
            C::PreparedRunRelease(_)
            | C::PreparedRunProgress(_)
            | C::PreparedRunFail(_)
            | C::PreparedRunRetry(_)
            | C::CheckpointRollback(_)
            | C::ProviderSessionDetach(_) => runs::decide,
            C::RuntimeRequestRespond(_) | C::ThreadUserInputDismiss(_) => requests::decide,
            C::ThreadStop(_) | C::RunInterrupt(_) | C::SubagentStop(_) => stop::decide,
            C::DelegatedTaskRequest(_)
            | C::DelegatedTaskWakePolicy(_)
            | C::DelegatedTaskCompletionDeliveryAcknowledge(_)
            | C::DelegatedTaskCompletionDeliveryDispose(_)
            | C::ThreadCreatedRecord(_) => delegation::decide,
            C::ThreadFork(_) | C::ThreadMergeBack(_) => fork::decide,
            C::ProviderSwitch(_) | C::ThreadModelSelectionSet(_) => provider_switch::decide,
            C::ThreadSettle(_)
            | C::ThreadAutoSettle(_)
            | C::ThreadUnsettle(_)
            | C::ThreadSnooze(_)
            | C::ThreadUnsnooze(_)
            | C::ThreadAutoSettleSet(_) => settlement::decide,
        },
        Command::Server(command) => match command.as_ref() {
            S::ThreadWorkspaceMove { .. }
            | S::ThreadProjectAdoptFolder { .. }
            | S::ThreadPullRequestWatchChecksReopen { .. }
            | S::ThreadPullRequestWatchSync { .. } => metadata::decide,
            S::RunOutputSubmit { .. } | S::CheckpointRollbackFail { .. } => runs::decide,
            S::RuntimeRequestDeliveryFail { .. }
            | S::SecretRequestRecord { .. }
            | S::HandoffRequestRecord { .. }
            | S::LinkRequestRecord { .. } => requests::decide,
            S::ThreadInterruptUnresponsive { .. }
            | S::ThreadBackgroundWorkSettle { .. }
            | S::InterruptIfRunning(_) => stop::decide,
            S::ThreadLinkOriginAdopt { .. }
            | S::DelegatedTaskRemoteRequest { .. }
            | S::DelegatedTaskRemoteStart { .. }
            | S::DelegatedTaskRemoteComplete { .. }
            | S::DelegatedTaskRemoteStop { .. }
            | S::DelegatedTaskFinalize { .. }
            | S::DelegatedTaskDeliverySettle { .. }
            | S::DelegatedTaskDeliveryReopen { .. } => delegation::decide,
            S::DelegatedTaskSessionsRelease { .. }
            | S::ThreadHoldsRelease { .. }
            | S::RestartContinuationRetry { .. } => reactions::decide,
            S::ThreadHandoffUpdate { .. } => handoff::decide,
        },
    }
}
