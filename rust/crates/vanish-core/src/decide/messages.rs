//! `message.dispatch` (`dispatchMessage`) and notification acceptance. Package C.
// Signatures from package 0. Package C implements them and removes this line.
#![allow(unused_variables, dead_code)]

use indexmap::IndexMap;
use serde_json::Value;
use vanish_contracts::{
    DateTimeUtc, ModelSelection, NodeId,
    OrchestrationV2CommandMessageDispatch as MessageDispatch,
    OrchestrationV2ConversationMessageDelegatedCompletion, OrchestrationV2Notification,
    OrchestrationV2PlanArtifactProposedPlan, OrchestrationV2ProviderSession,
    OrchestrationV2ProviderThread, RunAttemptId, RunId,
};

use super::PlanBuilder;
use crate::model::{Command, Error};

/// What [`super::handoff::start_run_with_context`] gets from `message.dispatch` when the new run
/// carries context (a pending fork or merge-back transfer, or a provider switch). Validation,
/// thread changes (read watermark, unsettle, title, selection of the model) and the held queue
/// release are planned already; the run, its attempt, root node, message and turn item, the
/// handoffs, transfers, session detaches and the start effect are planned there.
pub struct ContextStart<'c> {
    pub command: &'c MessageDispatch,
    pub model_selection: ModelSelection,
    pub ordinal: u64,
    pub run_id: RunId,
    pub attempt_id: RunAttemptId,
    pub root_node_id: NodeId,
    /// What the message and its turn item say.
    pub text: String,
    pub delegated_completion: Option<OrchestrationV2ConversationMessageDelegatedCompletion>,
    pub notification: Option<OrchestrationV2Notification>,
    pub output_schema: Option<IndexMap<String, Value>>,
    pub delegated_task_id: Option<NodeId>,
    pub work_started_at: Option<DateTimeUtc>,
    pub active_provider_thread: Option<OrchestrationV2ProviderThread>,
    /// The switch keeps the native thread (`restart_and_resume`).
    pub can_resume_across_instances: bool,
    pub sessions_to_detach: Vec<OrchestrationV2ProviderSession>,
    /// The plan this run implements; it completes with the run.
    pub source_plan: Option<OrchestrationV2PlanArtifactProposedPlan>,
}

/// Plans the commands [`super::decide`] sends here.
pub(super) fn decide(plan: &mut PlanBuilder<'_>, command: &Command) -> Result<(), Error> {
    todo!("package C")
}
