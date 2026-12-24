//! `projectClone.*`: following, ending and repeating the clones of new projects.

use std::sync::Arc;

use serde::Serialize;
use vanish_contracts::{
    Empty, Never, ProjectCloneActionInput, ProjectCloneActionResult, methods as m,
};

use crate::rpc::{End, Out};
use crate::server::Server;

/// `SourceControlRepositoryError`.
#[derive(Debug, Serialize, thiserror::Error)]
#[serde(tag = "_tag", rename = "SourceControlRepositoryError")]
#[error("Source control repository operation {operation} failed for {provider}: {detail}")]
pub(super) struct Failure {
    provider: &'static str,
    operation: &'static str,
    detail: String,
}

pub(super) async fn clones(
    server: Arc<Server>,
    _: Empty,
    mut out: Out<m::SubscribeProjectClones>,
) -> Result<(), End<Never>> {
    let mut clones = server.clones.subscribe();
    loop {
        let now = clones.borrow_and_update().clone();
        out.send(&now).await?;
        if clones.changed().await.is_err() {
            return Ok(());
        }
    }
}

pub(super) async fn cancel_clone(
    server: Arc<Server>,
    input: ProjectCloneActionInput,
) -> Result<ProjectCloneActionResult, Never> {
    let applied = server.clones.cancel(input.project_id.as_str()).await;
    Ok(ProjectCloneActionResult { applied })
}

pub(super) async fn retry_clone(
    server: Arc<Server>,
    input: ProjectCloneActionInput,
) -> Result<ProjectCloneActionResult, Failure> {
    let applied = server
        .clones
        .retry(input.project_id.as_str())
        .await
        .map_err(|error| Failure {
            provider: "unknown",
            operation: "retryClone",
            detail: error.to_string(),
        })?;
    Ok(ProjectCloneActionResult { applied })
}
