//! The `orchestration.*` methods that are not the core's own.

use std::sync::Arc;

use vanish_contracts::{
    OrchestrationGetFullThreadDiffError, OrchestrationGetFullThreadDiffInput,
    OrchestrationGetFullThreadDiffResult, OrchestrationGetTurnDiffError,
    OrchestrationGetTurnDiffInput, OrchestrationV2ForceStopThreadError,
    OrchestrationV2ForceStopThreadInput, OrchestrationV2ForceStopThreadResult,
    OrchestrationV2GetNativeChildWorkError, OrchestrationV2GetNativeChildWorkInput,
    OrchestrationV2GetNativeChildWorkResult, OrchestrationV2StopWorkflowError,
    OrchestrationV2StopWorkflowInput,
};
use vanish_core::store::reads;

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

pub(super) async fn stop_workflow(
    server: Arc<Server>,
    input: OrchestrationV2StopWorkflowInput,
) -> Result<(), OrchestrationV2StopWorkflowError> {
    server.stopping.workflow(input).await
}

/// What the children of Antigravity's own subagents did. The other providers' children are chats
/// that a client reads as such.
pub(super) async fn native_child_work(
    server: Arc<Server>,
    input: OrchestrationV2GetNativeChildWorkInput,
) -> Result<OrchestrationV2GetNativeChildWorkResult, OrchestrationV2GetNativeChildWorkError> {
    let thread_id = input.thread_id.clone();
    let task = server
        .records
        .store
        .read(move |conn| reads::subagent_of_child(conn, &thread_id))
        .await;
    let cause = match task {
        Ok(Some(task)) if task.driver.as_str() == "antigravity" => {
            "Reading Antigravity's own subagents is not available yet in this server.".to_owned()
        }
        Ok(_) => {
            return Ok(OrchestrationV2GetNativeChildWorkResult {
                children: Vec::new(),
            });
        }
        Err(error) => error.to_string(),
    };
    Err(OrchestrationV2GetNativeChildWorkError {
        tag: Default::default(),
        thread_id: input.thread_id,
        cause: Some(cause.into()),
    })
}
