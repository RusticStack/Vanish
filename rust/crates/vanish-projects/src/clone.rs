//! `projectClone.start`: a project for a repository that is still being cloned.

use std::sync::Arc;

use serde_json::Value;
use tokio::task::JoinError;
use vanish_contracts::{
    ProjectCloneStartError, ProjectCloneStartInput, ProjectCloneStartResult, ProjectId,
    SourceControlCloneProtocol, SourceControlProviderKind, SourceControlRepositoryError,
    SourceControlRepositoryInfo,
};
use vanish_github::clone::{CloneInput, CloneTracker, OnCloned, Protocol, RepositoryInfo};
use vanish_github::source::SourceControl;
use vanish_workspace::paths;

use crate::error::{ProjectError, dispatch_error};
use crate::projects::{Projects, command_id, new_project, to_the_end};

enum Failure {
    Repository(String),
    Project(ProjectError),
}

impl From<JoinError> for Failure {
    fn from(error: JoinError) -> Self {
        Self::Project(error.into())
    }
}

impl From<ProjectError> for Failure {
    fn from(error: ProjectError) -> Self {
        Self::Project(error)
    }
}

fn info(found: RepositoryInfo) -> Option<SourceControlRepositoryInfo> {
    Some(SourceControlRepositoryInfo {
        provider: SourceControlProviderKind::new(found.provider).ok()?,
        name_with_owner: found.name_with_owner,
        url: found.url,
        ssh_url: found.ssh_url,
    })
}

impl Projects {
    /// Makes the project, then clones into its folder in the background. Once the clone is there
    /// the project settles on it, or on its `subdirectory`.
    ///
    /// # Errors
    /// When the destination or the repository cannot be used, or the project cannot be made.
    #[expect(
        clippy::result_large_err,
        reason = "the contract's type, made once per clone"
    )]
    pub async fn start_clone(
        &self,
        input: ProjectCloneStartInput,
        source: &SourceControl,
        clones: &CloneTracker,
    ) -> Result<ProjectCloneStartResult, ProjectCloneStartError> {
        let provider = input.provider.clone();
        self.clone_into(input, source, clones)
            .await
            .map_err(|failure| wire(failure, provider))
    }

    async fn clone_into(
        &self,
        input: ProjectCloneStartInput,
        source: &SourceControl,
        clones: &CloneTracker,
    ) -> Result<ProjectCloneStartResult, Failure> {
        let prepared = source
            .prepare_clone(&CloneInput {
                repository: input.repository,
                remote_url: input.remote_url,
                destination_path: input.destination_path,
                protocol: match input.protocol {
                    None | Some(SourceControlCloneProtocol::Auto) => Protocol::Auto,
                    Some(SourceControlCloneProtocol::Https) => Protocol::Https,
                    Some(SourceControlCloneProtocol::Ssh) => Protocol::Ssh,
                },
            })
            .await
            .map_err(|error| Failure::Repository(error.to_string()))?;
        let destination = paths::text(&prepared.destination);
        let remote_url = prepared.remote_url.clone();
        let repository = prepared.repository.clone().and_then(info);

        let (this, clones, cwd) = (self.clone(), clones.clone(), destination.clone());
        let project_id = to_the_end(async move {
            let id = input.project_id;
            let on_cloned = this.on_cloned(destination.clone(), input.subdirectory);
            clones
                .claim(id.as_str(), prepared, on_cloned)
                .map_err(|error| Failure::Repository(error.to_string()))?;
            let owner = match this.create_for_clone(&id, input.title, destination).await {
                Ok(()) => id,
                // The project of a failed clone still owns the folder after a restart forgot the
                // clone, so this one is its next try.
                Err(ProjectError::Conflict {
                    conflicting_project_id: owner,
                    ..
                }) if clones.move_claim(id.as_str(), owner.as_str()) => owner,
                Err(error) => {
                    clones.discard(id.as_str()).await;
                    return Err(match error {
                        ProjectError::Conflict { .. } => Failure::Repository(
                            "A clone into this destination is already in progress.".to_owned(),
                        ),
                        error => Failure::Project(error),
                    });
                }
            };
            clones.start(owner.as_str());
            Ok(owner)
        })
        .await?;
        Ok(ProjectCloneStartResult {
            project_id,
            cwd,
            remote_url,
            repository,
        })
    }

    async fn create_for_clone(
        &self,
        id: &ProjectId,
        title: String,
        destination: String,
    ) -> Result<(), ProjectError> {
        let command_id = command_id(format!("project-clone-create:{id}"))?;
        let mut project = new_project(command_id, id.clone(), title, destination);
        project.create_workspace_root_if_missing = Some(true);
        self.create(project).await.map(|_| ())
    }

    fn on_cloned(&self, checkout: String, subdirectory: Option<String>) -> OnCloned {
        let this = self.clone();
        Arc::new(move |id: String| {
            let this = this.clone();
            let (checkout, subdirectory) = (checkout.clone(), subdirectory.clone());
            Box::pin(async move {
                let Ok(id) = ProjectId::new(id) else {
                    return;
                };
                match this.finish_clone(id, checkout, subdirectory).await {
                    Ok(project) => this.deps().host.cloned(&project.workspace_root).await,
                    Err(error) => {
                        tracing::warn!(%error, ?error, "a cloned project did not settle");
                    }
                }
            })
        })
    }
}

fn wire(failure: Failure, provider: Option<SourceControlProviderKind>) -> ProjectCloneStartError {
    match failure {
        Failure::Project(error) => ProjectCloneStartError::OrchestrationDispatchCommandError(
            dispatch_error("Failed to create clone project.".to_owned(), error.defect()),
        ),
        Failure::Repository(detail) => {
            let Some(provider) =
                provider.or_else(|| SourceControlProviderKind::new("unknown").ok())
            else {
                return ProjectCloneStartError::OrchestrationDispatchCommandError(dispatch_error(
                    detail.clone(),
                    Value::String(detail),
                ));
            };
            ProjectCloneStartError::SourceControlRepositoryError(SourceControlRepositoryError {
                tag: Default::default(),
                provider,
                operation: "cloneRepository".to_owned(),
                detail,
                cause: None,
            })
        }
    }
}
