//! `projects.*` and `filesystem.*`: listings, searches and single files.

use std::sync::Arc;

use serde_json::Value;
use vanish_contracts::{
    FilesystemBrowseError, FilesystemBrowseFailure, FilesystemBrowseInput, FilesystemBrowseResult,
    FilesystemGetMetadataInput, FilesystemGetMetadataResult, Never, ProjectEntriesFailure,
    ProjectFileFailure, ProjectFileOperation, ProjectListEntriesError, ProjectListEntriesInput,
    ProjectListEntriesResult, ProjectListIgnoredFilesInput, ProjectListIgnoredFilesResult,
    ProjectReadFileError, ProjectReadFileInput, ProjectReadFileResult, ProjectSearchContentsError,
    ProjectSearchContentsInput, ProjectSearchContentsResult, ProjectSearchEntriesError,
    ProjectSearchEntriesInput, ProjectWriteFileError, ProjectWriteFileInput,
    ProjectWriteFileResult,
};
use vanish_workspace::entries::{BrowseError, EntriesError};
use vanish_workspace::files::FileError;
use vanish_workspace::root::RootError;
use vanish_workspace::types::{Cancel, ContentQuery};

use crate::rpc::blocking;
use crate::server::Server;

fn limit(limit: u64) -> usize {
    usize::try_from(limit).unwrap_or(usize::MAX)
}

/// What went wrong with a listing, as the wire names it.
struct EntriesFailure {
    failure: Option<ProjectEntriesFailure>,
    normalized_cwd: Option<String>,
    detail: Option<String>,
}

fn entries_failure(error: &EntriesError) -> EntriesFailure {
    let (failure, normalized_cwd, detail) = match error {
        EntriesError::Root(RootError::NotExists(path)) => (
            Some(ProjectEntriesFailure::WorkspaceRootNotFound),
            Some(path.clone()),
            None,
        ),
        EntriesError::Root(RootError::CreateFailed(path, _)) => (
            Some(ProjectEntriesFailure::WorkspaceRootCreateFailed),
            Some(path.clone()),
            None,
        ),
        EntriesError::Root(RootError::StatFailed { path, phase, .. }) => (
            Some(ProjectEntriesFailure::WorkspaceRootStatFailed),
            Some(path.clone()),
            Some((*phase).to_owned()),
        ),
        EntriesError::Root(RootError::NotDirectory(path)) => (
            Some(ProjectEntriesFailure::WorkspaceRootNotDirectory),
            Some(path.clone()),
            None,
        ),
        EntriesError::ReadDirectory { cwd, .. } => (
            Some(ProjectEntriesFailure::DirectoryListFailed),
            Some(cwd.clone()),
            Some(error.to_string()),
        ),
        EntriesError::Cancelled => (None, None, None),
    };
    EntriesFailure {
        failure,
        normalized_cwd,
        detail,
    }
}

fn list_error(cwd: String, error: &EntriesError) -> ProjectListEntriesError {
    let EntriesFailure {
        failure,
        normalized_cwd,
        detail,
    } = entries_failure(error);
    ProjectListEntriesError {
        tag: Default::default(),
        message: format!("Failed to list workspace entries in '{cwd}'."),
        cwd: Some(cwd),
        failure,
        normalized_cwd,
        timeout: None,
        detail,
        cause: Some(Value::from(error.to_string())),
    }
}

pub(super) async fn list(
    server: Arc<Server>,
    input: ProjectListEntriesInput,
) -> Result<ProjectListEntriesResult, ProjectListEntriesError> {
    blocking(move || {
        server
            .disk
            .workspaces
            .list(&input.cwd, input.directory_path.as_deref())
            .map_err(|error| list_error(input.cwd, &error))
    })
    .await
}

pub(super) async fn list_ignored(
    server: Arc<Server>,
    input: ProjectListIgnoredFilesInput,
) -> Result<ProjectListIgnoredFilesResult, ProjectListEntriesError> {
    blocking(move || {
        server
            .disk
            .workspaces
            .list_ignored_files(&input.cwd, input.query.as_deref())
            .map_err(|error| list_error(input.cwd, &error))
    })
    .await
}

pub(super) async fn search(
    server: Arc<Server>,
    input: ProjectSearchEntriesInput,
) -> Result<ProjectListEntriesResult, ProjectSearchEntriesError> {
    blocking(move || {
        server
            .disk
            .workspaces
            .search(
                &input.cwd,
                &input.query,
                limit(input.limit),
                input.kind,
                input.image_only.unwrap_or(false),
            )
            .map_err(|error| {
                let EntriesFailure {
                    failure,
                    normalized_cwd,
                    detail,
                } = entries_failure(&error);
                ProjectSearchEntriesError {
                    tag: Default::default(),
                    message: format!("Failed to search workspace entries in '{}'.", input.cwd),
                    cwd: Some(input.cwd),
                    query_length: u64::try_from(input.query.encode_utf16().count()).ok(),
                    limit: Some(input.limit),
                    failure,
                    normalized_cwd,
                    timeout: None,
                    detail,
                    cause: Some(Value::from(error.to_string())),
                }
            })
    })
    .await
}

/// Ends a search when the request that wanted it is gone.
struct CancelOnDrop(Cancel);

impl Drop for CancelOnDrop {
    fn drop(&mut self) {
        self.0.cancel();
    }
}

pub(super) async fn search_contents(
    server: Arc<Server>,
    input: ProjectSearchContentsInput,
) -> Result<ProjectSearchContentsResult, ProjectSearchContentsError> {
    let wanted = CancelOnDrop(Cancel::default());
    let cancel = wanted.0.clone();
    let found = blocking(move || {
        let maximum = limit(input.limit);
        let query = ContentQuery {
            query: input.query.clone(),
            limit: maximum,
            case_sensitive: input.case_sensitive,
            whole_word: input.whole_word,
            use_regex: input.use_regex,
        };
        let mut result: Option<ProjectSearchContentsResult> = None;
        let mut after = None;
        loop {
            let (page, next) = server
                .disk
                .workspaces
                .search_contents(&input.cwd, &query, after.as_ref(), &cancel)
                .map_err(|error| contents_error(&input, &error))?;
            let found = match &mut result {
                None => result.insert(page),
                Some(found) => {
                    found.matches.extend(page.matches);
                    found.truncated = page.truncated;
                    found
                }
            };
            if found.matches.len() >= maximum {
                found.truncated |= next.is_some() || found.matches.len() > maximum;
                found.matches.truncate(maximum);
                break;
            }
            after = next;
            if after.is_none() {
                break;
            }
        }
        Ok(result.unwrap_or(ProjectSearchContentsResult {
            matches: Vec::new(),
            truncated: false,
            regex_fallback_error: None,
        }))
    })
    .await;
    drop(wanted);
    found
}

fn contents_error(
    input: &ProjectSearchContentsInput,
    error: &EntriesError,
) -> ProjectSearchContentsError {
    let EntriesFailure {
        failure,
        normalized_cwd,
        detail,
    } = entries_failure(error);
    ProjectSearchContentsError {
        tag: Default::default(),
        message: format!("Failed to search workspace contents in '{}'.", input.cwd),
        cwd: Some(input.cwd.clone()),
        query_length: u64::try_from(input.query.encode_utf16().count()).ok(),
        limit: Some(input.limit),
        failure,
        normalized_cwd,
        timeout: None,
        detail,
        cause: Some(Value::from(error.to_string())),
    }
}

/// What went wrong with one file, as the wire names it.
struct FileFailure {
    failure: ProjectFileFailure,
    resolved_path: Option<String>,
    operation: Option<ProjectFileOperation>,
    operation_path: Option<String>,
}

fn file_failure(error: &FileError) -> FileFailure {
    let mut failure = FileFailure {
        failure: ProjectFileFailure::OperationFailed,
        resolved_path: None,
        operation: None,
        operation_path: None,
    };
    match error {
        FileError::Operation {
            operation,
            operation_path,
            resolved_path,
            ..
        } => {
            failure.resolved_path = Some(resolved_path.clone());
            failure.operation = serde_json::from_value(Value::from(*operation)).ok();
            failure.operation_path = Some(operation_path.clone());
        }
        FileError::ResolvedOutsideRoot { resolved_path, .. } => {
            failure.failure = ProjectFileFailure::ResolvedPathOutsideRoot;
            failure.resolved_path = Some(resolved_path.clone());
        }
        FileError::NotFile { resolved_path, .. } => {
            failure.failure = ProjectFileFailure::PathNotFile;
            failure.resolved_path = Some(resolved_path.clone());
        }
        FileError::Binary { resolved_path, .. } => {
            failure.failure = ProjectFileFailure::BinaryFile;
            failure.resolved_path = Some(resolved_path.clone());
        }
        FileError::Changed { resolved_path, .. } => {
            failure.failure = ProjectFileFailure::ChangedOnDisk;
            failure.resolved_path = Some(resolved_path.clone());
        }
        FileError::Moving => {}
        FileError::OutsideRoot(_) | FileError::UnknownWorkspace(_) => {
            failure.failure = ProjectFileFailure::WorkspacePathOutsideRoot;
        }
    }
    failure
}

pub(super) async fn read(
    server: Arc<Server>,
    input: ProjectReadFileInput,
) -> Result<ProjectReadFileResult, ProjectReadFileError> {
    blocking(move || {
        server
            .disk
            .files
            .read(
                &input.cwd,
                &input.relative_path,
                input.allow_missing.unwrap_or(false),
            )
            .map_err(|error| {
                let failure = file_failure(&error);
                ProjectReadFileError {
                    tag: Default::default(),
                    message: format!(
                        "Failed to read workspace file '{}' in '{}'.",
                        input.relative_path, input.cwd
                    ),
                    cwd: Some(input.cwd),
                    relative_path: Some(input.relative_path),
                    failure: Some(failure.failure),
                    resolved_path: failure.resolved_path,
                    operation: failure.operation,
                    operation_path: failure.operation_path,
                    cause: Some(Value::from(error.to_string())),
                }
            })
    })
    .await
}

pub(super) async fn write(
    server: Arc<Server>,
    input: ProjectWriteFileInput,
) -> Result<ProjectWriteFileResult, ProjectWriteFileError> {
    let roots = server.records.known_roots().await;
    blocking(move || {
        let disk = &server.disk;
        let written = disk
            .files
            .write(
                &roots,
                &disk.runner,
                &input.cwd,
                &input.relative_path,
                &input.contents,
                input.if_revisions.as_deref(),
            )
            .map_err(|error| {
                let failure = file_failure(&error);
                ProjectWriteFileError {
                    tag: Default::default(),
                    message: if matches!(error, FileError::Moving) {
                        error.to_string()
                    } else {
                        format!(
                            "Failed to write workspace file '{}' in '{}'.",
                            input.relative_path, input.cwd
                        )
                    },
                    cwd: Some(input.cwd.clone()),
                    relative_path: Some(input.relative_path.clone()),
                    failure: Some(failure.failure),
                    resolved_path: failure.resolved_path,
                    operation: failure.operation,
                    operation_path: failure.operation_path,
                    cause: Some(Value::from(error.to_string())),
                }
            })?;
        if written.created {
            disk.workspaces.refresh(&input.cwd);
        }
        Ok(ProjectWriteFileResult {
            relative_path: written.relative_path,
        })
    })
    .await
}

pub(super) async fn browse(
    server: Arc<Server>,
    input: FilesystemBrowseInput,
) -> Result<FilesystemBrowseResult, FilesystemBrowseError> {
    blocking(move || {
        server
            .disk
            .workspaces
            .browse(&input.partial_path, input.cwd.as_deref())
            .map_err(|error| {
                let (failure, parent_path, platform, path_missing) = match &error {
                    BrowseError::WindowsPathUnsupported { platform, .. } => (
                        FilesystemBrowseFailure::WindowsPathUnsupported,
                        None,
                        Some((*platform).to_owned()),
                        None,
                    ),
                    BrowseError::CurrentProjectRequired { .. } => (
                        FilesystemBrowseFailure::CurrentProjectRequired,
                        None,
                        None,
                        None,
                    ),
                    BrowseError::ReadDirectory {
                        parent_path,
                        source,
                        ..
                    } => (
                        FilesystemBrowseFailure::ReadDirectoryFailed,
                        Some(parent_path.clone()),
                        None,
                        (source.kind() == std::io::ErrorKind::NotFound).then_some(true),
                    ),
                };
                let from = input
                    .cwd
                    .as_ref()
                    .map_or_else(String::new, |cwd| format!(" from '{cwd}'"));
                FilesystemBrowseError {
                    tag: Default::default(),
                    message: format!(
                        "Failed to browse filesystem path '{}'{from}.",
                        input.partial_path
                    ),
                    partial_path: Some(input.partial_path),
                    cwd: input.cwd,
                    failure: Some(failure),
                    parent_path,
                    platform,
                    path_missing,
                    cause: Some(Value::from(error.to_string())),
                }
            })
    })
    .await
}

pub(super) async fn metadata(
    server: Arc<Server>,
    input: FilesystemGetMetadataInput,
) -> Result<FilesystemGetMetadataResult, Never> {
    blocking(move || {
        let mut found = server.disk.files.metadata(&input.paths);
        let entries = input
            .paths
            .iter()
            .map(|path| found.get_mut(path).and_then(Option::take))
            .collect();
        Ok(FilesystemGetMetadataResult { entries })
    })
    .await
}
