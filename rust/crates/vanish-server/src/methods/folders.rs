//! `workspace.*`: the folders a project is made of, and its task folders.

use std::sync::Arc;

use vanish_contracts::{
    ProjectId, TaskFolder, TaskFolderError, TaskFolderErrorOperation,
    WorkspaceAddTaskFolderRepositoryInput, WorkspaceApproveLayoutCommandsInput, WorkspaceFolder,
    WorkspaceFolderState, WorkspaceFoldersError, WorkspaceFoldersErrorOperation,
    WorkspaceLayoutCommandsInput, WorkspaceLayoutCommandsResult, WorkspaceListFoldersInput,
    WorkspaceListFoldersResult, WorkspaceScanFoldersInput, WorkspaceScanFoldersResult,
    WorkspaceTaskFolderInput, WorkspaceTaskFolderResult,
};
use vanish_git::GitCommand;
use vanish_workspace::folders;
use vanish_workspace::taskfolders::TaskError;

use crate::host::task_folders;
use crate::rpc::blocking;
use crate::server::Server;

/// Folders looked at side by side.
const LOOKUPS: usize = 8;

fn folders_error(
    operation: WorkspaceFoldersErrorOperation,
    detail: impl Into<String>,
) -> WorkspaceFoldersError {
    WorkspaceFoldersError {
        tag: Default::default(),
        operation,
        detail: detail.into(),
    }
}

fn task_error(error: TaskError) -> TaskFolderError {
    TaskFolderError {
        tag: Default::default(),
        operation: error.operation,
        detail: error.detail,
        cause: None,
    }
}

pub(super) async fn scan(
    server: Arc<Server>,
    input: WorkspaceScanFoldersInput,
) -> Result<WorkspaceScanFoldersResult, WorkspaceFoldersError> {
    blocking(move || {
        folders::scan(&input.workspace_root, &server.disk.server_paths.home)
            .map_err(|error| folders_error(WorkspaceFoldersErrorOperation::Scan, error.to_string()))
    })
    .await
}

pub(super) async fn list(
    server: Arc<Server>,
    input: WorkspaceListFoldersInput,
) -> Result<WorkspaceListFoldersResult, WorkspaceFoldersError> {
    let failed = |detail: String| folders_error(WorkspaceFoldersErrorOperation::List, detail);
    let project = server
        .records
        .project(&input.project_id)
        .await
        .map_err(|error| {
            tracing::warn!(%error, "could not read a project");
            failed("Failed to read project.".to_owned())
        })?
        .ok_or_else(|| {
            failed(format!(
                "Project {} was not found.",
                input.project_id.as_str()
            ))
        })?;
    let classified = blocking({
        let server = Arc::clone(&server);
        move || {
            let discovered =
                folders::discover(&project.workspace_root, &server.disk.server_paths.home);
            let merged = folders::merge(discovered, &project.tracked_folders);
            folders::classify(&*server.disk.runner, merged)
        }
    })
    .await;
    let mut result = Vec::with_capacity(classified.len());
    let mut rest = classified.into_iter();
    loop {
        let batch: Vec<WorkspaceFolder> = rest.by_ref().take(LOOKUPS).collect();
        if batch.is_empty() {
            return Ok(WorkspaceListFoldersResult { folders: result });
        }
        let looked = batch.into_iter().map(|folder| {
            let server = Arc::clone(&server);
            tokio::spawn(async move { with_commits(&server, folder).await })
        });
        for task in looked.collect::<Vec<_>>() {
            if let Ok(folder) = task.await {
                result.push(folder);
            }
        }
    }
}

/// Notes a repository that has no commit yet; one that cannot be read is left as it is.
async fn with_commits(server: &Server, mut folder: WorkspaceFolder) -> WorkspaceFolder {
    if folder.state != WorkspaceFolderState::Git {
        return folder;
    }
    let command = GitCommand::new("WorkspaceFolders.list.hasCommits", &folder.path)
        .args(["rev-parse", "--verify", "--quiet", "HEAD^{commit}"])
        .allow_failure();
    // With `--quiet`, an unresolved HEAD exits 1; a broken repository exits 128.
    if let Ok(output) = server
        .disk
        .git
        .run(command, &server.stop.child_token())
        .await
        && output.exit_code == 1
    {
        folder.has_commits = Some(false);
    }
    folder
}

pub(super) async fn task_folder(
    server: Arc<Server>,
    input: WorkspaceTaskFolderInput,
) -> Result<WorkspaceTaskFolderResult, TaskFolderError> {
    blocking(move || {
        let task_folder = server
            .disk
            .task_folders
            .find(&input.worktree_path)
            .map_err(task_error)?;
        Ok(WorkspaceTaskFolderResult { task_folder })
    })
    .await
}

pub(super) async fn add_repository(
    server: Arc<Server>,
    input: WorkspaceAddTaskFolderRepositoryInput,
) -> Result<TaskFolder, TaskFolderError> {
    blocking(move || {
        server
            .disk
            .task_folders
            .add_repository(&input.thread_id, &input.repository_path, None)
            .map_err(task_error)
    })
    .await
}

async fn commands(
    server: Arc<Server>,
    project: ProjectId,
) -> Result<WorkspaceLayoutCommandsResult, TaskFolderError> {
    blocking(move || {
        let commands = server
            .disk
            .task_folders
            .layout_commands(&project)
            .map_err(task_error)?;
        Ok(WorkspaceLayoutCommandsResult { commands })
    })
    .await
}

pub(super) async fn layout_commands(
    server: Arc<Server>,
    input: WorkspaceLayoutCommandsInput,
) -> Result<WorkspaceLayoutCommandsResult, TaskFolderError> {
    commands(server, input.project_id).await
}

/// The one place an approval is recorded: a person's own window.
pub(super) async fn approve(
    server: Arc<Server>,
    input: WorkspaceApproveLayoutCommandsInput,
) -> Result<WorkspaceLayoutCommandsResult, TaskFolderError> {
    let approvals = input
        .approvals
        .into_iter()
        .map(|approval| (approval.kind, approval.command))
        .collect();
    task_folders::approve(&server.records, input.project_id.clone(), approvals)
        .await
        .map_err(|error| TaskFolderError {
            tag: Default::default(),
            operation: TaskFolderErrorOperation::Approve,
            detail: error.to_string(),
            cause: None,
        })?;
    commands(server, input.project_id).await
}
