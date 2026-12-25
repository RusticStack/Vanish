//! What can go wrong, and how it goes over the wire.

use std::fmt;

use serde_json::{Value, json};
use tokio::task::JoinError;
use vanish_contracts::{
    CommandId, OrchestrationDispatchCommandError, ProjectId, ProjectMutationError,
};
use vanish_core::model::Error;
use vanish_workspace::managed::ManagedError;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Operation {
    NormalizeWorkspace,
    ReadProject,
    ListProjects,
    ListThreads,
    DeleteThread,
    Dispatch,
}

impl fmt::Display for Operation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::NormalizeWorkspace => "normalize-workspace",
            Self::ReadProject => "read-project",
            Self::ListProjects => "list-projects",
            Self::ListThreads => "list-threads",
            Self::DeleteThread => "delete-thread",
            Self::Dispatch => "dispatch-project-command",
        })
    }
}

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum ProjectError {
    #[error("Project {project_id} was not found.")]
    NotFound { project_id: ProjectId },
    #[error("Workspace {workspace_root} already belongs to project {conflicting_project_id}.")]
    Conflict {
        project_id: ProjectId,
        workspace_root: String,
        conflicting_project_id: ProjectId,
    },
    #[error("Project {project_id} is not empty.")]
    NotEmpty { project_id: ProjectId },
    /// The caller's input breaks a rule; nothing failed.
    #[error("{detail}")]
    Invalid {
        project_id: ProjectId,
        detail: String,
    },
    #[error("Project operation '{operation}' failed{}.", target(.project_id.as_ref()))]
    Operation {
        operation: Operation,
        project_id: Option<ProjectId>,
        cause: String,
    },
}

fn target(project_id: Option<&ProjectId>) -> String {
    project_id
        .map(|id| format!(" for {id}"))
        .unwrap_or_default()
}

impl From<JoinError> for ProjectError {
    fn from(error: JoinError) -> Self {
        Self::failed(Operation::Dispatch, None, error)
    }
}

impl ProjectError {
    pub(crate) fn failed(
        operation: Operation,
        project_id: Option<&ProjectId>,
        cause: impl fmt::Display,
    ) -> Self {
        Self::Operation {
            operation,
            project_id: project_id.cloned(),
            cause: cause.to_string(),
        }
    }

    pub(crate) fn invalid(project_id: &ProjectId, detail: impl Into<String>) -> Self {
        Self::Invalid {
            project_id: project_id.clone(),
            detail: detail.into(),
        }
    }

    /// The `_tag` of this error on the wire.
    #[must_use]
    pub fn tag(&self) -> &'static str {
        match self {
            Self::NotFound { .. } => "ProjectNotFoundError",
            Self::Conflict { .. } => "ProjectConflictError",
            Self::NotEmpty { .. } => "ProjectNotEmptyError",
            Self::Invalid { .. } => "ProjectInvalidError",
            Self::Operation { .. } => "ProjectOperationError",
        }
    }

    pub(crate) fn defect(&self) -> Value {
        let cause = match self {
            Self::Operation { cause, .. } => Some(cause.as_str()),
            _ => None,
        };
        defect(self.tag(), &self.to_string(), cause)
    }

    /// The answer of `projects.mutate`.
    #[must_use]
    pub fn for_mutation(&self, command_id: CommandId) -> ProjectMutationError {
        ProjectMutationError {
            tag: Default::default(),
            command_id,
            message: match self {
                Self::NotEmpty { .. } | Self::Invalid { .. } => self.to_string(),
                _ => "Failed to mutate project.".to_owned(),
            },
            cause: Some(self.defect()),
        }
    }
}

/// Why a thread was not moved.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{reason}")]
pub struct WorkspaceError {
    /// Written for the user.
    pub reason: String,
    pub cause: Option<String>,
}

impl WorkspaceError {
    pub(crate) fn new(reason: impl Into<String>) -> Self {
        Self {
            reason: reason.into(),
            cause: None,
        }
    }

    pub(crate) fn caused(reason: impl Into<String>, cause: impl fmt::Display) -> Self {
        Self {
            reason: reason.into(),
            cause: Some(cause.to_string()),
        }
    }
}

impl From<WorkspaceError> for OrchestrationDispatchCommandError {
    fn from(error: WorkspaceError) -> Self {
        let cause = defect(
            "ThreadWorkspaceError",
            &error.reason,
            error.cause.as_deref(),
        );
        dispatch_error(error.reason, cause)
    }
}

/// The answer of `projects.ensureScratch` and `projects.createNew`.
#[must_use]
pub fn managed_failure(error: &ManagedError) -> OrchestrationDispatchCommandError {
    let (tag, cause) = match error {
        ManagedError::Unavailable | ManagedError::InRepository { .. } => {
            ("ScratchUnavailableError", None)
        }
        ManagedError::ScratchFolder { cause } => ("ScratchFolderError", Some(cause)),
        ManagedError::ScratchProject { cause } => ("ScratchProjectError", Some(cause)),
        ManagedError::GitMissing => ("NamedProjectFolderError", None),
        ManagedError::NamedFolder { cause } => ("NamedProjectFolderError", Some(cause)),
        ManagedError::NamedProject { cause } => ("NamedProjectCreateError", Some(cause)),
    };
    let message = error.to_string();
    let cause = defect(tag, &message, cause.map(String::as_str));
    dispatch_error(message, cause)
}

pub(crate) fn dispatch_error(message: String, cause: Value) -> OrchestrationDispatchCommandError {
    OrchestrationDispatchCommandError {
        tag: Default::default(),
        message,
        cause: Some(cause),
        bootstrap_thread_disposition: None,
    }
}

/// An error as the wire writes a defect.
fn defect(name: &str, message: &str, cause: Option<&str>) -> Value {
    match cause {
        Some(cause) => json!({ "name": name, "message": message, "cause": cause }),
        None => json!({ "name": name, "message": message }),
    }
}

/// What a refused project command means here. `workspace_root` is the one it asked for.
pub(crate) fn refusal(
    project_id: &ProjectId,
    command_type: &'static str,
    workspace_root: Option<&str>,
    error: &Error,
) -> ProjectError {
    match error {
        Error::ProjectWorkspaceConflict {
            workspace_root,
            project_id: owner,
        } => ProjectError::Conflict {
            project_id: project_id.clone(),
            workspace_root: workspace_root.clone(),
            conflicting_project_id: owner.clone(),
        },
        Error::ProjectMissing { .. } => ProjectError::NotFound {
            project_id: project_id.clone(),
        },
        Error::ProjectInvalid { detail, .. } => ProjectError::invalid(project_id, detail),
        Error::CommandPreviouslyRejected { detail, .. } => {
            repeated(project_id, command_type, workspace_root, detail).unwrap_or_else(|| {
                ProjectError::failed(Operation::Dispatch, Some(project_id), detail)
            })
        }
        error => ProjectError::failed(
            Operation::Dispatch,
            Some(project_id),
            error.receipt_message(),
        ),
    }
}

/// A receipt keeps a refusal's text only, so a repeated command reads the kind back from it.
fn repeated(
    project_id: &ProjectId,
    command_type: &'static str,
    workspace_root: Option<&str>,
    text: &str,
) -> Option<ProjectError> {
    let missing = Error::ProjectMissing {
        command_type,
        project_id: project_id.clone(),
    };
    if text == missing.to_string() {
        return Some(ProjectError::NotFound {
            project_id: project_id.clone(),
        });
    }
    let invalid = Error::ProjectInvalid {
        command_type,
        detail: String::new(),
    };
    if let Some(detail) = text.strip_prefix(&invalid.to_string()) {
        return Some(ProjectError::invalid(project_id, detail));
    }
    let workspace_root = workspace_root?;
    let owner = text
        .strip_prefix("Active project '")?
        .strip_suffix(&format!(
            "' already exists for workspace root '{workspace_root}'."
        ))?;
    Some(ProjectError::Conflict {
        project_id: project_id.clone(),
        workspace_root: workspace_root.to_owned(),
        conflicting_project_id: ProjectId::new(owner).ok()?,
    })
}
