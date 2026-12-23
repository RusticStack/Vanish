//! Prepared runs, run output, checkpoint rollback and provider session detach. Package C.
// Signatures from package 0. Package C implements them and removes this line.
#![allow(unused_variables, dead_code)]

use vanish_contracts::{
    CheckpointScopeId, NodeId, OrchestrationV2CheckpointScope,
    OrchestrationV2CheckpointScopeKind as ScopeKind, ProviderThreadId, RunId, ThreadId,
};

use super::PlanBuilder;
use super::plan::invalid_id;
use crate::model::{Command, Error, IdRequest};

const ROOT_CHECKPOINT_SCOPE_NAME: &str = "root";

/// The checkpoint scope of a run's root turn.
pub fn root_run_scope(
    plan: &mut PlanBuilder<'_>,
    thread_id: &ThreadId,
    run_id: &RunId,
    root_node_id: &NodeId,
    provider_thread_id: &ProviderThreadId,
    cwd: String,
) -> Result<OrchestrationV2CheckpointScope, Error> {
    let id = plan.allocate(IdRequest::CheckpointScope {
        thread_id,
        name: ROOT_CHECKPOINT_SCOPE_NAME,
    });
    Ok(OrchestrationV2CheckpointScope {
        id: CheckpointScopeId::new(id.as_str())
            .map_err(|_| invalid_id(thread_id, "checkpoint scope", &id))?,
        thread_id: thread_id.clone(),
        run_id: Some(run_id.clone()),
        node_id: root_node_id.clone(),
        parent_scope_id: None,
        provider_thread_id: Some(provider_thread_id.clone()),
        kind: ScopeKind::RootRun,
        ordinal_within_parent: 0,
        advances_app_run_count: true,
        cwd,
        label: None,
        repository_path: None,
        created_at: plan.decision().now,
    })
}

/// Plans the commands [`super::decide`] sends here.
pub(super) fn decide(plan: &mut PlanBuilder<'_>, command: &Command) -> Result<(), Error> {
    todo!("package C")
}
