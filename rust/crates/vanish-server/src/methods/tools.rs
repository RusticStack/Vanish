//! What agents get of the user's tools.

use std::sync::Arc;

use vanish_contracts::{
    AgentToolsList, AgentToolsListError, AgentToolsListInput, ToolsListError, lit,
};
use vanish_mcp::user_tools;
use vanish_providers::registry::FolderRequest;

use crate::server::Server;

pub(super) async fn list(
    server: Arc<Server>,
    input: AgentToolsListInput,
) -> Result<AgentToolsList, ToolsListError> {
    let thread = match &input.thread_id {
        Some(id) => {
            let refused = || {
                ToolsListError::AgentToolsListError(AgentToolsListError {
                    tag: lit::AgentToolsListError,
                    message: format!("Couldn't read thread {id}."),
                    cause: None,
                })
            };
            Some(
                server
                    .records
                    .thread(id)
                    .await
                    .ok()
                    .flatten()
                    .ok_or_else(refused)?,
            )
        }
        None => None,
    };
    let project = thread
        .as_ref()
        .map(|thread| thread.project_id.clone())
        .or(input.project_id);
    let mut folder = thread
        .as_ref()
        .and_then(|thread| thread.worktree_path.clone());
    if folder.is_none()
        && let Some(project) = &project
    {
        let project = server.records.project(project).await.ok().flatten();
        folder = project.map(|project| project.workspace_root);
    }
    // Claude finds skills in the folder too.
    if let Some(cwd) = &folder {
        let scan = server.projects.workspace_scan_directory(cwd).await;
        let mut reading = tokio::task::JoinSet::new();
        for account in server
            .providers
            .accounts()
            .into_iter()
            .filter(|account| account.enabled())
        {
            let providers = server.providers.clone();
            let request = FolderRequest {
                cwd: cwd.clone(),
                scan_cwd: Some(scan.clone()),
                fresh: false,
            };
            reading.spawn(async move { providers.refresh_folder(account.id(), request).await });
        }
        while reading.join_next().await.is_some() {}
    }
    let settings = server
        .settings
        .get()
        .map_err(ToolsListError::ServerSettingsError)?;
    Ok(user_tools::list(
        &settings,
        project.as_ref(),
        thread
            .as_ref()
            .and_then(|thread| thread.tool_overrides.as_ref()),
        &server.providers.snapshots(),
        folder.as_deref(),
    ))
}
