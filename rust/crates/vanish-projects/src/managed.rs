//! The projects behind the folders the server makes itself.

use std::time::Duration;

use tokio::runtime::Handle;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;
use vanish_contracts::{
    ProjectIconColor, ProjectIconOverride, ProjectIconOverrideLucide, ProjectId, ProjectScript,
};
use vanish_git::GitCommand;
use vanish_workspace::managed::{CreateFailure, ProjectHost};

use crate::error::{Operation, ProjectError};
use crate::projects::{Projects, command_id, new_project, project_change};

const COMMIT_TIMEOUT: Duration = Duration::from_secs(30);

/// `ManagedFolders` blocks, so it is only ever used on a blocking thread and may wait here.
pub(crate) struct ManagedProjects {
    pub(crate) projects: Projects,
    pub(crate) runtime: Handle,
}

fn random_project() -> Result<ProjectId, ProjectError> {
    ProjectId::new(Uuid::new_v4().to_string())
        .map_err(|error| ProjectError::failed(Operation::Dispatch, None, error))
}

/// The error with what is behind it: these texts go into a cause, not to the user.
fn detail(error: &ProjectError) -> String {
    match error {
        ProjectError::Operation { cause, .. } => format!("{error} {cause}"),
        error => error.to_string(),
    }
}

impl Projects {
    async fn make_scratch_project(&self, root: &str) -> Result<ProjectId, ProjectError> {
        let id = random_project()?;
        let command = command_id(format!("scratch-project:{id}"))?;
        let project = new_project(
            command,
            id.clone(),
            "No project".to_owned(),
            root.to_owned(),
        );
        let made = match self.bootstrap(project).await {
            Ok((project, made)) => {
                if !made {
                    return Ok(project.id);
                }
                project.id
            }
            // Somebody else made it between the look and the lock.
            Err(ProjectError::Conflict {
                conflicting_project_id,
                ..
            }) => return Ok(conflicting_project_id),
            Err(error) => return Err(error),
        };
        // Set once here, so that a person's own choice is never overwritten.
        let command = command_id(format!("scratch-project-icon:{id}"))?;
        let mut change = project_change(command, made.clone());
        change.project_icon = Some(Some(ProjectIconOverride::Lucide(
            ProjectIconOverrideLucide {
                kind: Default::default(),
                name: "message-square-dashed".to_owned(),
                color: ProjectIconColor::Gray,
            },
        )));
        self.update(change).await?;
        Ok(made)
    }

    async fn make_named_project(
        &self,
        title: &str,
        root: &str,
        scripts: Option<&[ProjectScript]>,
    ) -> Result<ProjectId, ProjectError> {
        let id = random_project()?;
        let command = command_id(format!("named-project:{id}"))?;
        let mut project = new_project(command, id, title.to_owned(), root.to_owned());
        project.scripts = scripts.map(<[ProjectScript]>::to_vec);
        Ok(self.create(project).await?.id)
    }
}

impl ProjectHost for ManagedProjects {
    fn project_at(&self, root: &str) -> Result<Option<ProjectId>, String> {
        self.runtime
            .block_on(self.projects.record_at(root, true))
            .map(|found| found.map(|project| project.project_id))
            .map_err(|error| detail(&error))
    }

    fn workspace_root(&self, project: &ProjectId) -> Result<Option<String>, String> {
        self.runtime
            .block_on(self.projects.record(project))
            .map(|found| found.map(|project| project.workspace_root))
            .map_err(|error| detail(&error))
    }

    fn scratch_project(&self, root: &str) -> Result<ProjectId, String> {
        self.runtime
            .block_on(self.projects.make_scratch_project(root))
            .map_err(|error| detail(&error))
    }

    fn create_project(
        &self,
        title: &str,
        root: &str,
        scripts: Option<&[ProjectScript]>,
    ) -> Result<ProjectId, CreateFailure> {
        self.runtime
            .block_on(self.projects.make_named_project(title, root, scripts))
            .map_err(|error| CreateFailure {
                conflict: matches!(error, ProjectError::Conflict { .. }),
                detail: detail(&error),
            })
    }

    fn initial_commit(&self, folder: &str) -> Result<(), String> {
        let command = GitCommand::new("ManagedProjectFolders.commit", folder)
            .args(["commit", "--message", "Initial commit"])
            .allow_failure()
            .timeout(COMMIT_TIMEOUT);
        let stop = CancellationToken::new();
        let output = self
            .runtime
            .block_on(self.projects.deps().git.run(command, &stop))
            .map_err(|error| error.to_string())?;
        if output.exit_code == 0 {
            Ok(())
        } else {
            Err(output.stderr)
        }
    }
}
