//! Projects and the folders chats work in.

use std::sync::Arc;

use vanish_contracts::{
    Empty, OrchestrationDispatchCommandError, Project, ProjectCloneStartError,
    ProjectCloneStartInput, ProjectCloneStartResult, ProjectCreateFromThreadInput,
    ProjectCreateFromThreadResult, ProjectCreateNewInput, ProjectCreateNewResult,
    ProjectEnsureScratchResult, ProjectMutation, ProjectMutationError, ThreadsMoveWorkspaceInput,
    ThreadsMoveWorkspaceOutput,
};
use vanish_projects::managed_failure;

use crate::server::Server;

pub(super) async fn mutate(
    server: Arc<Server>,
    mutation: ProjectMutation,
) -> Result<Project, ProjectMutationError> {
    server.projects.mutate(mutation, &server.clones).await
}

pub(super) async fn start_clone(
    server: Arc<Server>,
    input: ProjectCloneStartInput,
) -> Result<ProjectCloneStartResult, ProjectCloneStartError> {
    let source = &server.source.control;
    server
        .projects
        .start_clone(input, source, &server.clones)
        .await
}

pub(super) async fn ensure_scratch(
    server: Arc<Server>,
    _: Empty,
) -> Result<ProjectEnsureScratchResult, OrchestrationDispatchCommandError> {
    let made = server.workspaces.ensure_scratch().await;
    made.map_err(|error| managed_failure(&error))
}

pub(super) async fn create_new(
    server: Arc<Server>,
    input: ProjectCreateNewInput,
) -> Result<ProjectCreateNewResult, OrchestrationDispatchCommandError> {
    let made = server.workspaces.create_new(input).await;
    made.map_err(|error| managed_failure(&error))
}

pub(super) async fn from_thread(
    server: Arc<Server>,
    input: ProjectCreateFromThreadInput,
) -> Result<ProjectCreateFromThreadResult, OrchestrationDispatchCommandError> {
    Ok(server.workspaces.promote(input).await?)
}

pub(super) async fn move_workspace(
    server: Arc<Server>,
    input: ThreadsMoveWorkspaceInput,
) -> Result<ThreadsMoveWorkspaceOutput, OrchestrationDispatchCommandError> {
    Ok(server.workspaces.move_workspace(input).await?)
}
