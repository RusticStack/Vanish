//! The projects of this server (`toolkits/project`).

use serde::Deserialize;
use serde_json::{Map, Value, json};
use tokio_util::sync::CancellationToken;
use vanish_contracts::{
    ModelSelection, Project, ProjectAddedFoldersItem, ProjectCreateNewInput, ProjectId,
    ProjectMutationProjectDelete, ProjectScript,
};
use vanish_core::store::reads;
use vanish_github::clone::CloneInput;
use vanish_projects::{ProjectError, new_project};
use vanish_setup::resolve_scripts;

use super::Answer;
use crate::caller::Call;
use crate::error::{Failure, ToolError};
use crate::ids::{made, new_command};
use vanish_contracts::OrchestratorMcpFailureCode as Code;

const LISTED: usize = 20;

#[derive(Deserialize)]
pub(super) struct ListInput {
    cursor: Option<usize>,
    limit: Option<usize>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct ProjectInput {
    project_id: ProjectId,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct CreateInput {
    title: String,
    workspace_root: Option<String>,
    create_workspace_root_if_missing: Option<bool>,
    default_model_selection: Option<ModelSelection>,
    scripts: Option<Vec<ProjectScript>>,
    tracked_folders: Option<Vec<ProjectAddedFoldersItem>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct DeleteInput {
    project_id: ProjectId,
    force: Option<bool>,
}

fn not_found() -> Failure {
    Failure::invalid("The project was not found.")
}

fn refused(error: ProjectError) -> Failure {
    match error {
        ProjectError::Invalid { detail, .. } => Failure::invalid(detail),
        ProjectError::NotFound { .. } => not_found(),
        ProjectError::Conflict { .. } => {
            Failure::invalid("The workspace is already registered to a project.")
        }
        ProjectError::NotEmpty { .. } => {
            Failure::invalid("The project is not empty; force=true is required to delete it.")
        }
        ProjectError::Operation { cause, .. } => Failure::internal(&cause),
    }
}

fn text(message: impl std::fmt::Display) -> Failure {
    Failure::new(Code::OrchestrationError, message.to_string())
}

impl Call<'_> {
    /// The project with the settings in force for it.
    fn shown(&self, mut project: Project) -> Answer {
        // The change is made already, so settings that cannot be read are no failure.
        if let Ok(settings) = self.mcp.settings.get() {
            let own = settings.project_settings_overrides.get(&project.id);
            if let Some(selection) = own.and_then(|own| own.default_model_selection.clone()) {
                project.default_model_selection = selection;
            } else if settings.project_settings_folded {
                project.default_model_selection = None;
            }
            let auto_pull = own.and_then(|own| own.default_auto_pull);
            project.auto_pull = Some(auto_pull.unwrap_or(settings.default_auto_pull));
            project.scripts = resolve_scripts(&settings, &project.id, &project.scripts).to_vec();
        }
        super::answer(project)
    }

    pub(super) async fn known_project(&self, id: &ProjectId) -> Result<Project, Failure> {
        let found = self.mcp.projects.get(id).await.map_err(refused)?;
        found.ok_or_else(not_found)
    }

    pub(super) async fn list_projects(&self, input: ListInput) -> Answer {
        self.reads().await?;
        let (cursor, limit) = (input.cursor.unwrap_or(0), input.limit.unwrap_or(LISTED));
        let all = self.read(reads::projects).await?;
        let mut projects = Vec::new();
        for project in all.iter().skip(cursor).take(limit) {
            // One removed since is left out.
            if let Some(project) = self
                .mcp
                .projects
                .get(&project.project_id)
                .await
                .map_err(refused)?
            {
                projects.push(self.shown(project)?);
            }
        }
        let next = cursor.saturating_add(limit);
        Ok(json!({
            "projects": projects,
            "nextCursor": (next < all.len()).then_some(next),
        }))
    }

    pub(super) async fn read_project(&self, input: ProjectInput) -> Answer {
        self.reads().await?;
        self.shown(self.known_project(&input.project_id).await?)
    }

    pub(super) async fn create_project(&self, input: CreateInput) -> Answer {
        self.acts_on_environment().await?;
        let Some(root) = input.workspace_root else {
            let more = input.scripts.is_some_and(|scripts| !scripts.is_empty())
                || input.tracked_folders.is_some_and(|all| !all.is_empty())
                || input.create_workspace_root_if_missing.is_some()
                || input.default_model_selection.is_some();
            if more {
                return Err(Failure::invalid(
                    "A project started from its title takes only a title; set scripts or defaultModelSelection afterwards with vanish_project_update.",
                )
                .into());
            }
            let named = ProjectCreateNewInput { name: input.title };
            let created = self.mcp.workspaces.create_new(named).await.map_err(text)?;
            let mut project = self.shown(self.known_project(&created.project_id).await?)?;
            if let Some(error) = created.commit_error {
                project["commitError"] = json!(error);
            }
            return Ok(project);
        };
        if input.default_model_selection.is_some() {
            return Err(Failure::invalid(
                "Creating a project does not set its default model; set defaultModelSelection afterwards with vanish_project_update.",
            )
            .into());
        }
        let command = new_command()?;
        let id = made(ProjectId::new(command.as_str()))?;
        let mut create = new_project(command, id, input.title, root);
        create.create_workspace_root_if_missing = input.create_workspace_root_if_missing;
        create.scripts = input.scripts;
        create.tracked_folders = input.tracked_folders;
        self.shown(self.mcp.projects.create(create).await.map_err(refused)?)
    }

    pub(super) async fn update_project(&self, mut input: Map<String, Value>) -> Answer {
        self.acts_on_environment().await?;
        input.insert("type".to_owned(), json!("project.update"));
        input.insert("commandId".to_owned(), json!(new_command()?));
        let update = self.input(input)?;
        self.shown(self.mcp.projects.update(update).await.map_err(refused)?)
    }

    pub(super) async fn delete_project(&self, input: DeleteInput) -> Answer {
        self.acts_on_environment().await?;
        let id = input.project_id;
        if self.mcp.host.worktrees().is_scratch_project(&id).await {
            return Err(Failure::invalid(
                "\"No project\" is the built-in scratch project and cannot be deleted through MCP. The user can remove it in Settings.",
            )
            .into());
        }
        let delete = ProjectMutationProjectDelete {
            r#type: Default::default(),
            command_id: new_command()?,
            project_id: id.clone(),
            force: input.force,
            expected_thread_ids: None,
            snapshot_sequence: None,
        };
        let project = self.mcp.projects.delete(delete).await.map_err(refused)?;
        self.mcp.clones.discard(id.as_str()).await;
        super::answer(project)
    }

    pub(super) async fn clone_project(&self, input: CloneInput) -> Answer {
        self.acts_on_environment().await?;
        let cancel = CancellationToken::new();
        let _stops = cancel.clone().drop_guard();
        let source = &self.mcp.source;
        let prepared = source.prepare_clone(&input).await.map_err(text)?;
        let mut unseen = |_| {};
        let clone = source.run_clone(&prepared, None, &mut unseen, &cancel);
        let cloned = tokio::select! {
            cloned = clone => cloned.map_err(text)?,
            () = self.caller.cancel.cancelled() => return Err(Failure::unavailable().into()),
        };
        Ok(json!({
            "cwd": prepared.destination,
            "remoteUrl": cloned,
            "repository": prepared.repository,
        }))
    }
}

impl From<ProjectError> for ToolError {
    fn from(error: ProjectError) -> Self {
        refused(error).into()
    }
}
