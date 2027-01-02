//! The `orchestration.*` methods that are not the core's own.

use std::sync::Arc;

use vanish_contracts::{
    Never, OrchestrationGetFullThreadDiffError, OrchestrationGetFullThreadDiffInput,
    OrchestrationGetFullThreadDiffResult, OrchestrationGetTurnDiffError,
    OrchestrationGetTurnDiffInput, OrchestrationV2ForceStopThreadError,
    OrchestrationV2ForceStopThreadInput, OrchestrationV2ForceStopThreadResult,
    OrchestrationV2GetContextPartsInput, OrchestrationV2GetContextPartsResult,
    OrchestrationV2GetThreadProjectionError, OrchestrationV2StopWorkflowError,
    OrchestrationV2StopWorkflowInput, ReleaseSessionInput, ReleaseSessionResult,
};

use crate::diffs::Range;
use crate::rpc::joined;
use crate::server::Server;

pub(super) async fn turn_diff(
    server: Arc<Server>,
    input: OrchestrationGetTurnDiffInput,
) -> Result<OrchestrationGetFullThreadDiffResult, OrchestrationGetTurnDiffError> {
    let range = Range {
        thread: input.thread_id,
        from: input.from_turn_count,
        to: input.to_turn_count,
        ignore_whitespace: input.ignore_whitespace.unwrap_or(true),
    };
    server
        .diffs
        .between(range)
        .await
        .map_err(|error| OrchestrationGetTurnDiffError {
            tag: Default::default(),
            message: "Failed to load turn diff".to_owned(),
            cause: Some(error.to_string().into()),
        })
}

pub(super) async fn thread_diff(
    server: Arc<Server>,
    input: OrchestrationGetFullThreadDiffInput,
) -> Result<OrchestrationGetFullThreadDiffResult, OrchestrationGetFullThreadDiffError> {
    let range = Range {
        thread: input.thread_id,
        from: 0,
        to: input.to_turn_count,
        ignore_whitespace: input.ignore_whitespace.unwrap_or(true),
    };
    let diff = server.diffs.between(range).await;
    diff.map_err(|error| OrchestrationGetFullThreadDiffError {
        tag: Default::default(),
        message: "Failed to load full thread diff".to_owned(),
        cause: Some(error.to_string().into()),
    })
}

pub(super) async fn force_stop(
    server: Arc<Server>,
    input: OrchestrationV2ForceStopThreadInput,
) -> Result<OrchestrationV2ForceStopThreadResult, OrchestrationV2ForceStopThreadError> {
    // A stop is not left half done when the window closes.
    let stop = tokio::spawn(async move { server.stopping.force(input).await });
    joined(stop).await
}

pub(super) async fn release_session(
    server: Arc<Server>,
    input: ReleaseSessionInput,
) -> Result<ReleaseSessionResult, Never> {
    // Keep the lock through close even if the client disconnects.
    let task = tokio::spawn(async move { server.core.sessions.release_idle(input).await });
    Ok(ReleaseSessionResult {
        outcome: joined(task).await,
    })
}

/// What fills the context of a chat's agent. Only a running one is asked; none is started for it.
pub(super) async fn context_parts(
    server: Arc<Server>,
    input: OrchestrationV2GetContextPartsInput,
) -> Result<OrchestrationV2GetContextPartsResult, OrchestrationV2GetThreadProjectionError> {
    let core = &server.core;
    core.sessions
        .context_parts(&input.thread_id)
        .await
        .map(|parts| OrchestrationV2GetContextPartsResult { parts })
        .map_err(|error| OrchestrationV2GetThreadProjectionError {
            tag: Default::default(),
            thread_id: input.thread_id,
            message: "The agent did not say what fills its context".to_owned(),
            cause: Some(error.to_string().into()),
        })
}

pub(super) async fn stop_workflow(
    server: Arc<Server>,
    input: OrchestrationV2StopWorkflowInput,
) -> Result<(), OrchestrationV2StopWorkflowError> {
    server.stopping.workflow(input).await
}
