//! Project commands (`ProjectCommands.ts`): one event each, or a refusal.

use std::borrow::Cow;

use vanish_contracts::{
    ApplicationProjectCreatedEvent, ApplicationProjectCreatedPayload,
    ApplicationProjectDeletedEvent, ApplicationProjectDeletedPayload, ApplicationProjectEvent,
    ApplicationProjectMetaUpdatedEvent, ApplicationProjectMetaUpdatedPayload, DateTimeUtc, EventId,
    ProjectIconOverride, ProjectId, ProjectScript,
};

use super::text::is_monogram;
use crate::model::{Error, IdRequest, IdSource, ProjectCommand, ProjectRecord};

/// A script is also a keybinding, `script.<id>.run`.
const MAX_SCRIPT_ID_LENGTH: usize = 24;

const CREATE: &str = "project.create";
const META_UPDATE: &str = "project.meta.update";
const DELETE: &str = "project.delete";

/// The one event a project command writes. `projects` is every stored project, deleted ones too.
/// The threads of a deleted project are deleted by the caller before this event is written.
pub fn decide_project(
    command: &ProjectCommand,
    projects: &[ProjectRecord],
    now: DateTimeUtc,
    ids: &dyn IdSource,
) -> Result<ApplicationProjectEvent, Error> {
    let event_id = ids.allocate(IdRequest::Event);
    let event_id = EventId::new(event_id).map_err(|error| Error::StoredRecord {
        table: "event",
        cause: error.to_string(),
    })?;
    let stored = |id: &ProjectId| projects.iter().find(|project| project.project_id == *id);
    let active = |id: &ProjectId, command_type: &'static str| {
        stored(id)
            .filter(|project| project.deleted_at.is_none())
            .ok_or_else(|| Error::ProjectMissing {
                command_type,
                project_id: id.clone(),
            })
    };
    let at = now.to_string();
    match command {
        ProjectCommand::Create {
            command_id,
            project_id,
            title,
            workspace_root,
            default_model_selection,
            scripts,
            tracked_folders,
        } => {
            if stored(project_id).is_some() {
                return Err(invalid(
                    CREATE,
                    format!("Project '{project_id}' already exists and cannot be created twice."),
                ));
            }
            let scripts = scripts.clone().unwrap_or_default();
            ensure_script_ids(CREATE, &scripts, &[])?;
            ensure_root_is_free(projects, project_id, workspace_root)?;
            Ok(ApplicationProjectEvent::ProjectCreated(Box::new(
                ApplicationProjectCreatedEvent {
                    sequence: 0,
                    event_id,
                    aggregate_kind: Default::default(),
                    aggregate_id: project_id.clone(),
                    occurred_at: at.clone(),
                    command_id: Some(command_id.clone()),
                    causation_event_id: None,
                    correlation_id: Some(command_id.clone()),
                    metadata: Default::default(),
                    r#type: Default::default(),
                    payload: ApplicationProjectCreatedPayload {
                        project_id: project_id.clone(),
                        title: title.clone(),
                        workspace_root: workspace_root.clone(),
                        repository_identity: None,
                        default_model_selection: default_model_selection.clone().flatten(),
                        default_thread_env_mode: None,
                        favicon_path: Some(None),
                        project_icon: Some(None),
                        scripts,
                        tracked_folders: tracked_folders
                            .clone()
                            .filter(|folders| !folders.is_empty()),
                        created_at: at.clone(),
                        updated_at: at,
                    },
                },
            )))
        }
        ProjectCommand::MetaUpdate {
            command_id,
            project_id,
            title,
            workspace_root,
            default_model_selection,
            default_thread_env_mode,
            auto_pull,
            favicon_path,
            project_icon,
            scripts,
            tracked_folders,
            pinned,
            archived,
        } => {
            let project = active(project_id, META_UPDATE)?;
            if let Some(Some(ProjectIconOverride::Monogram(icon))) = project_icon
                && !is_monogram(&icon.text)
            {
                return Err(invalid(
                    META_UPDATE,
                    "Project monograms must contain at most two characters.".to_owned(),
                ));
            }
            // A script stored with an id that is refused today can still be edited or removed.
            ensure_script_ids(
                META_UPDATE,
                scripts.as_deref().unwrap_or_default(),
                &project.scripts,
            )?;
            if let Some(root) = workspace_root {
                ensure_root_is_free(projects, project_id, root)?;
            }
            // A repeated pin or archive keeps the first time.
            let since = |set: Option<bool>, stored: Option<DateTimeUtc>| {
                set.map(|set| set.then(|| stored.unwrap_or(now).to_string()))
            };
            Ok(ApplicationProjectEvent::ProjectMetaUpdated(Box::new(
                ApplicationProjectMetaUpdatedEvent {
                    sequence: 0,
                    event_id,
                    aggregate_kind: Default::default(),
                    aggregate_id: project_id.clone(),
                    occurred_at: at.clone(),
                    command_id: Some(command_id.clone()),
                    causation_event_id: None,
                    correlation_id: Some(command_id.clone()),
                    metadata: Default::default(),
                    r#type: Default::default(),
                    payload: ApplicationProjectMetaUpdatedPayload {
                        project_id: project_id.clone(),
                        title: title.clone(),
                        workspace_root: workspace_root.clone(),
                        repository_identity: None,
                        default_model_selection: default_model_selection.clone(),
                        default_thread_env_mode: *default_thread_env_mode,
                        auto_pull: *auto_pull,
                        favicon_path: favicon_path.clone(),
                        project_icon: project_icon.clone(),
                        scripts: scripts.clone(),
                        tracked_folders: tracked_folders.clone(),
                        pinned_at: since(*pinned, project.pinned_at),
                        archived_at: since(*archived, project.archived_at),
                        updated_at: at,
                    },
                },
            )))
        }
        ProjectCommand::Delete {
            command_id,
            project_id,
        } => {
            active(project_id, DELETE)?;
            Ok(ApplicationProjectEvent::ProjectDeleted(Box::new(
                ApplicationProjectDeletedEvent {
                    sequence: 0,
                    event_id,
                    aggregate_kind: Default::default(),
                    aggregate_id: project_id.clone(),
                    occurred_at: at.clone(),
                    command_id: Some(command_id.clone()),
                    causation_event_id: None,
                    correlation_id: Some(command_id.clone()),
                    metadata: Default::default(),
                    r#type: Default::default(),
                    payload: ApplicationProjectDeletedPayload {
                        project_id: project_id.clone(),
                        deleted_at: at,
                    },
                },
            )))
        }
    }
}

fn invalid(command_type: &'static str, detail: String) -> Error {
    Error::ProjectInvalid {
        command_type,
        detail,
    }
}

fn ensure_script_ids(
    command_type: &'static str,
    scripts: &[ProjectScript],
    stored: &[ProjectScript],
) -> Result<(), Error> {
    for script in scripts {
        let id = script.id.as_str();
        let allowed = (1..=MAX_SCRIPT_ID_LENGTH).contains(&id.len())
            && !id.starts_with('-')
            && id
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-');
        if !allowed && stored.iter().all(|stored| stored.id != id) {
            return Err(invalid(
                command_type,
                format!(
                    "Script IDs must be 1-{MAX_SCRIPT_ID_LENGTH} lowercase letters, digits or hyphens, starting with a letter or digit (got {} characters).",
                    id.encode_utf16().count()
                ),
            ));
        }
    }
    Ok(())
}

/// One folder is one active project.
fn ensure_root_is_free(
    projects: &[ProjectRecord],
    project_id: &ProjectId,
    root: &str,
) -> Result<(), Error> {
    let active = || {
        projects
            .iter()
            .filter(|project| project.deleted_at.is_none())
    };
    let owner = active()
        .find(|project| project.workspace_root == root)
        .or_else(|| {
            // Windows ignores case: another spelling of a folder is the same project.
            let key = comparable(root);
            active().find(|project| {
                is_windows_absolute(root) && comparable(&project.workspace_root) == key
            })
        });
    match owner {
        Some(owner) if owner.project_id != *project_id => Err(Error::ProjectWorkspaceConflict {
            workspace_root: root.to_owned(),
            project_id: owner.project_id.clone(),
        }),
        _ => Ok(()),
    }
}

fn is_windows_absolute(path: &str) -> bool {
    path.starts_with(r"\\")
        || matches!(path.as_bytes(), [drive, b':', rest @ ..]
            if drive.is_ascii_alphabetic() && matches!(rest.first(), None | Some(b'/' | b'\\')))
}

/// A path without its trailing separators, a Windows one in one spelling
/// (`normalizeProjectPathForComparison`).
fn comparable(path: &str) -> Cow<'_, str> {
    let path = path.trim();
    if !is_windows_absolute(path) {
        let trimmed = if path.starts_with('/') {
            path.trim_end_matches('/')
        } else {
            path.trim_end_matches(['/', '\\'])
        };
        return Cow::Borrowed(if trimmed.is_empty() { path } else { trimmed });
    }
    let mut key = path
        .trim_end_matches(['/', '\\'])
        .replace('/', r"\")
        .to_lowercase();
    if key.is_empty() {
        return Cow::Borrowed(path);
    }
    // `C:\` is the root, `C:` the current folder of the drive.
    if key.len() == 2 && path.len() > 2 {
        key.push('\\');
    }
    Cow::Owned(key)
}
