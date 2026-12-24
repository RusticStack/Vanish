//! `sourceControl.*` and `projectClone.*`: finding and cloning repositories.

use std::fmt::Display;
use std::sync::Arc;

use serde::Serialize;
use vanish_contracts::{
    Empty, Never, ProjectCloneActionInput, ProjectCloneActionResult,
    SourceControlCloneProtocol, SourceControlCloneRepositoryInput,
    SourceControlCloneRepositoryResult, SourceControlProviderKind,
    SourceControlRepositoryInfo, SourceControlRepositoryLookupInput, methods as m,
};
use vanish_github::clone::{CloneInput, Protocol, RepositoryInfo};

use crate::rpc::{End, Out};
use crate::server::Server;

/// Somebody waits for an untracked clone, which shows no progress and cannot be stopped.
const UNTRACKED_CLONE: std::time::Duration = std::time::Duration::from_secs(120);

/// `SourceControlRepositoryError`.
#[derive(Debug, Serialize, thiserror::Error)]
#[serde(tag = "_tag", rename = "SourceControlRepositoryError")]
#[error("Source control repository operation {operation} failed for {provider}: {detail}")]
pub(super) struct Failure {
    provider: String,
    operation: &'static str,
    detail: String,
}

pub(super) fn failure(
    operation: &'static str,
    provider: Option<&SourceControlProviderKind>,
    detail: impl Display,
) -> Failure {
    Failure {
        provider: provider.map_or("unknown", |kind| kind.as_str()).to_owned(),
        operation,
        detail: detail.to_string(),
    }
}

pub(super) fn info(found: RepositoryInfo) -> Option<SourceControlRepositoryInfo> {
    Some(SourceControlRepositoryInfo {
        provider: SourceControlProviderKind::new(found.provider).ok()?,
        name_with_owner: found.name_with_owner,
        url: found.url,
        ssh_url: found.ssh_url,
    })
}

pub(super) fn protocol(protocol: Option<SourceControlCloneProtocol>) -> Protocol {
    match protocol {
        None | Some(SourceControlCloneProtocol::Auto) => Protocol::Auto,
        Some(SourceControlCloneProtocol::Https) => Protocol::Https,
        Some(SourceControlCloneProtocol::Ssh) => Protocol::Ssh,
    }
}

pub(super) async fn lookup(
    server: Arc<Server>,
    input: SourceControlRepositoryLookupInput,
) -> Result<SourceControlRepositoryInfo, Failure> {
    let failed = |detail: &dyn Display| failure("lookupRepository", Some(&input.provider), detail);
    if input.provider.as_str() != "github" {
        let detail = format!("{} repositories are not supported.", input.provider);
        return Err(failed(&detail));
    }
    let found = server
        .source
        .control
        .lookup_repository(input.repository.trim())
        .await
        .map_err(|error| failed(&error))?;
    info(found).ok_or_else(|| failed(&"GitHub returned an unreadable repository response."))
}

pub(super) async fn clone(
    server: Arc<Server>,
    input: SourceControlCloneRepositoryInput,
) -> Result<SourceControlCloneRepositoryResult, Failure> {
    let provider = input.provider.clone();
    let failed = |error: vanish_github::Error| failure("cloneRepository", provider.as_ref(), error);
    let control = &server.source.control;
    let prepared = control
        .prepare_clone(&CloneInput {
            repository: input.repository,
            remote_url: input.remote_url,
            destination_path: input.destination_path,
            protocol: protocol(input.protocol),
        })
        .await
        .map_err(failed)?;
    let cancel = server.stop.child_token();
    let _stop_with_request = cancel.clone().drop_guard();
    control
        .run_clone(&prepared, Some(UNTRACKED_CLONE), &mut |_| {}, &cancel)
        .await
        .map_err(failed)?;
    Ok(SourceControlCloneRepositoryResult {
        cwd: vanish_workspace::paths::text(Path::new(&prepared.destination)),
        remote_url: prepared.remote_url.clone(),
        repository: prepared.repository.and_then(info),
    })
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
        .map_err(|error| failure("retryClone", None, error))?;
    Ok(ProjectCloneActionResult { applied })
}
