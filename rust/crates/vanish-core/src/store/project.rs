//! Project commands: one event each, applied to the project's row (`ProjectStore.ts`).

use vanish_contracts::{ApplicationProjectEvent, DateTimeUtc};
use vanish_db::rusqlite::{Connection, params};

use super::rows;
use crate::model::{Error, ProjectRecord};

fn date(value: &str) -> Result<DateTimeUtc, Error> {
    DateTimeUtc::parse(value).ok_or_else(|| Error::StoredRecord {
        table: "project",
        cause: format!("invalid time {value}"),
    })
}

pub(super) fn sequence(event: &ApplicationProjectEvent) -> u64 {
    match event {
        ApplicationProjectEvent::ProjectCreated(event) => event.sequence,
        ApplicationProjectEvent::ProjectMetaUpdated(event) => event.sequence,
        ApplicationProjectEvent::ProjectDeleted(event) => event.sequence,
    }
}

/// Stores the event and gives it its sequence.
pub(super) fn append(
    conn: &Connection,
    mut event: ApplicationProjectEvent,
) -> Result<ApplicationProjectEvent, Error> {
    let (project_id, kind, command_id, occurred_at) = match &event {
        ApplicationProjectEvent::ProjectCreated(event) => (
            &event.aggregate_id,
            "project.created",
            &event.command_id,
            &event.occurred_at,
        ),
        ApplicationProjectEvent::ProjectMetaUpdated(event) => (
            &event.aggregate_id,
            "project.meta-updated",
            &event.command_id,
            &event.occurred_at,
        ),
        ApplicationProjectEvent::ProjectDeleted(event) => (
            &event.aggregate_id,
            "project.deleted",
            &event.command_id,
            &event.occurred_at,
        ),
    };
    rows::execute(
        conn,
        "INSERT INTO events (project_id, type, command_id, at, body) VALUES (?1, ?2, ?3, ?4, '')",
        params![
            project_id.as_str(),
            kind,
            command_id.as_ref().map(|id| id.as_str()),
            date(occurred_at)?.epoch_millis(),
        ],
    )?;
    let row = conn.last_insert_rowid();
    let assigned = rows::unsigned(row);
    match &mut event {
        ApplicationProjectEvent::ProjectCreated(event) => event.sequence = assigned,
        ApplicationProjectEvent::ProjectMetaUpdated(event) => event.sequence = assigned,
        ApplicationProjectEvent::ProjectDeleted(event) => event.sequence = assigned,
    }
    rows::execute(
        conn,
        "UPDATE events SET body = ?2 WHERE seq = ?1",
        params![row, rows::encode("project event", &event)?],
    )?;
    Ok(event)
}

fn stored(conn: &Connection, project_id: &str) -> Result<Option<ProjectRecord>, Error> {
    rows::one(
        conn,
        "project",
        "SELECT body FROM projects WHERE id = ?1",
        [project_id],
    )
}

/// Writes the project the event leaves behind. An update of a project that is not there is
/// ignored.
pub(super) fn apply(conn: &Connection, event: &ApplicationProjectEvent) -> Result<(), Error> {
    let project = match event {
        ApplicationProjectEvent::ProjectCreated(event) => {
            let payload = &event.payload;
            let mut project = ProjectRecord {
                project_id: payload.project_id.clone(),
                title: payload.title.clone(),
                has_custom_title: false,
                workspace_root: payload.workspace_root.clone(),
                default_model_selection: payload.default_model_selection.clone(),
                default_thread_env_mode: payload.default_thread_env_mode.flatten(),
                auto_pull: false,
                favicon_path: payload.favicon_path.clone().flatten(),
                project_icon: payload.project_icon.clone().flatten(),
                scripts: payload.scripts.clone(),
                tracked_folders: payload.tracked_folders.clone().unwrap_or_default(),
                pinned_at: None,
                archived_at: None,
                created_at: date(&payload.created_at)?,
                updated_at: date(&payload.updated_at)?,
                deleted_at: None,
            };
            // A title the user chose survives the project being added again.
            if let Some(old) = stored(conn, payload.project_id.as_str())?
                && old.has_custom_title
            {
                project.title = old.title;
                project.has_custom_title = true;
            }
            project
        }
        ApplicationProjectEvent::ProjectDeleted(event) => {
            let Some(mut project) = stored(conn, event.payload.project_id.as_str())? else {
                return Ok(());
            };
            let deleted_at = date(&event.payload.deleted_at)?;
            project.deleted_at = Some(deleted_at);
            project.updated_at = deleted_at;
            project
        }
        ApplicationProjectEvent::ProjectMetaUpdated(event) => {
            let payload = &event.payload;
            let Some(mut project) = stored(conn, payload.project_id.as_str())? else {
                return Ok(());
            };
            if let Some(title) = &payload.title {
                project.title.clone_from(title);
                project.has_custom_title = true;
            }
            if let Some(root) = &payload.workspace_root {
                project.workspace_root.clone_from(root);
            }
            if let Some(selection) = &payload.default_model_selection {
                project.default_model_selection.clone_from(selection);
            }
            if let Some(mode) = payload.default_thread_env_mode {
                project.default_thread_env_mode = mode;
            }
            if let Some(auto_pull) = payload.auto_pull {
                project.auto_pull = auto_pull;
            }
            if let Some(path) = &payload.favicon_path {
                project.favicon_path.clone_from(path);
            }
            if let Some(icon) = &payload.project_icon {
                project.project_icon.clone_from(icon);
            }
            if let Some(scripts) = &payload.scripts {
                project.scripts.clone_from(scripts);
            }
            if let Some(folders) = &payload.tracked_folders {
                project.tracked_folders.clone_from(folders);
            }
            if let Some(pinned_at) = &payload.pinned_at {
                project.pinned_at = pinned_at.as_deref().map(date).transpose()?;
            }
            if let Some(archived_at) = &payload.archived_at {
                project.archived_at = archived_at.as_deref().map(date).transpose()?;
            }
            project.updated_at = date(&payload.updated_at)?;
            project
        }
    };
    rows::project(conn, &project)
}
