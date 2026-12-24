//! The commands a project can run with one press or by itself, and their shortcuts. The rules are
//! in `vanish_client::settings::scripts`.

use std::sync::Arc;

use nsh_core::prelude::*;
use vanish_client::contracts::{
    ProjectScript, ProjectScriptIcon, ServerConfig, VanishProjectFileScript, methods,
};
use vanish_client::settings::keys::{self, Rule};
use vanish_client::settings::scripts::{self, Edit};
use vanish_client::{Client, ProjectShell, ServerChanges, ServerKey};

use super::area::{self, Area, At};
use super::project_file::{self, ProjectFile};
use super::projects;
use crate::live;

/// The picture of an action.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PropEnum)]
pub enum ActionIcon {
    /// Runs something.
    #[default]
    Play,
    /// Tests.
    Test,
    /// Checks the code.
    Lint,
    /// Sets something up.
    Configure,
    /// Builds.
    Build,
    /// Looks for a fault.
    Debug,
}

impl From<ProjectScriptIcon> for ActionIcon {
    fn from(icon: ProjectScriptIcon) -> Self {
        match icon {
            ProjectScriptIcon::Play => Self::Play,
            ProjectScriptIcon::Test => Self::Test,
            ProjectScriptIcon::Lint => Self::Lint,
            ProjectScriptIcon::Configure => Self::Configure,
            ProjectScriptIcon::Build => Self::Build,
            ProjectScriptIcon::Debug => Self::Debug,
        }
    }
}

impl From<ActionIcon> for ProjectScriptIcon {
    fn from(icon: ActionIcon) -> Self {
        match icon {
            ActionIcon::Play => Self::Play,
            ActionIcon::Test => Self::Test,
            ActionIcon::Lint => Self::Lint,
            ActionIcon::Configure => Self::Configure,
            ActionIcon::Build => Self::Build,
            ActionIcon::Debug => Self::Debug,
        }
    }
}

/// What the editor of an action knows.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct ActionDraft {
    /// Its name.
    pub name: String,
    /// What the shell runs.
    pub command: String,
    /// Its picture.
    pub icon: ActionIcon,
    /// Its shortcut, or nothing.
    pub keys: String,
    /// It runs when a worktree is made.
    pub on_worktree: bool,
    /// The agent waits for it then.
    pub waits: bool,
    /// It runs when a thread is settled.
    pub on_settle: bool,
    /// It ends when its thread is settled.
    pub stop_on_settle: bool,
    /// The page it serves, or nothing.
    pub preview: String,
    /// The page opens with it.
    pub open_preview: bool,
}

/// An action of a list.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct ActionRow {
    /// Its id, which its shortcut names.
    pub id: String,
    /// Its name.
    pub name: String,
    /// What the shell runs.
    pub command: String,
    /// Its picture.
    pub icon: ActionIcon,
    /// Its shortcut, or nothing.
    pub keys: String,
    /// It runs when a worktree is made.
    pub on_worktree: bool,
    /// The agent waits for it then.
    pub waits: bool,
    /// It runs when a thread is settled.
    pub on_settle: bool,
    /// It ends when its thread is settled.
    pub stop_on_settle: bool,
    /// The page it serves, or nothing.
    pub preview: String,
    /// The page opens with it.
    pub open_preview: bool,
}

/// The actions of a project, or those of every project.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct ActionList {
    /// In their order.
    pub rows: Vec<ActionRow>,
    /// The project has a list of its own.
    pub own: bool,
    /// Declared in the project's file and not in the list.
    pub declared: Vec<ActionRow>,
    /// Why the project's file cannot be read.
    pub file_problem: Option<String>,
}

/// A field of the editor.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PropEnum)]
pub enum ActionField {
    /// The name.
    #[default]
    Name,
    /// The command.
    Command,
    /// The page it serves.
    Preview,
    /// The shortcut.
    Keys,
}

/// What is wrong in the editor.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct ActionProblem {
    /// Where.
    pub field: ActionField,
    /// What.
    pub text: String,
}

thread_local! {
    static ACTIONS: Area<ProjectFile, Option<ActionList>> =
        Area::new(touches, |_, _| Vec::new(), read);
}

fn touches(changes: &ServerChanges) -> bool {
    changes.config || changes.projects
}

fn row(config: &ServerConfig, script: &ProjectScript) -> ActionRow {
    ActionRow {
        id: script.id.clone(),
        name: script.name.clone(),
        command: script.command.clone(),
        icon: script.icon.into(),
        keys: keys::shortcut(config, &keys::script_command(&script.id)).unwrap_or_default(),
        on_worktree: script.run_on_worktree_create,
        waits: script.r#async == Some(false),
        on_settle: script.run_on_settle == Some(true),
        stop_on_settle: script.stop_on_settle == Some(true),
        preview: script.preview_url.clone().unwrap_or_default(),
        open_preview: script.auto_open_preview == Some(true),
    }
}

fn offered(script: &VanishProjectFileScript) -> ActionRow {
    ActionRow {
        id: script.name.clone(),
        name: script.name.clone(),
        command: script.command.clone(),
        icon: script.icon.unwrap_or(ProjectScriptIcon::Play).into(),
        keys: String::new(),
        on_worktree: script.run_on_worktree_create == Some(true),
        waits: script.r#async == Some(false),
        on_settle: script.run_on_settle == Some(true),
        stop_on_settle: script.stop_on_settle == Some(true),
        preview: script.preview_url.clone().unwrap_or_default(),
        open_preview: script.auto_open_preview == Some(true),
    }
}

fn read(client: &Client, at: &At, file: &ProjectFile) -> Option<ActionList> {
    let server = client.server(&at.server)?;
    let config = server.config.as_ref()?;
    let project = projects::shell(client, at);
    if at.project.is_some() && project.is_none() {
        return None;
    }
    let project = project.as_deref();
    let list = scripts::list(config, project);
    let declared = match file {
        ProjectFile::Read(file) => file.scripts.as_deref().unwrap_or_default(),
        ProjectFile::None | ProjectFile::Broken => &[],
    };
    Some(ActionList {
        rows: list.iter().map(|script| row(config, script)).collect(),
        own: project.is_some_and(|project| scripts::own(config, project).is_some()),
        declared: scripts::declared(declared, list)
            .into_iter()
            .map(offered)
            .collect(),
        file_problem: (*file == ProjectFile::Broken)
            .then(|| "Check its JSON: a comma, a quote or a bracket may be missing.".to_owned()),
    })
}

/// The server's setup, its projects and the one that is meant.
struct Known {
    config: Arc<ServerConfig>,
    projects: Arc<vanish_client::Projects>,
    project: Option<Arc<ProjectShell>>,
}

fn known(at: &At) -> Result<Known, String> {
    let config = area::config(&at.server)?;
    let projects = Arc::clone(&area::known(&at.server)?.chats.projects);
    let project = match &at.project {
        None => None,
        Some(id) => Some(
            projects
                .values()
                .find(|project| project.id.as_str() == id)
                .cloned()
                .ok_or("This project is not there any more.")?,
        ),
    };
    Ok(Known {
        config,
        projects,
        project,
    })
}

/// Gives an action's command another shortcut, or none.
async fn set_shortcut(
    server: ServerKey,
    config: &ServerConfig,
    id: &str,
    wanted: &str,
) -> Result<(), String> {
    let command = keys::script_command(id);
    let rule = |keys: String| Rule {
        command: command.clone(),
        keys,
        when: None,
    };
    let old = keys::shortcut(config, &command);
    if old.as_deref().unwrap_or_default() == wanted {
        return Ok(());
    }
    let old = old.map(rule);
    if wanted.is_empty() {
        let Some(old) = old else { return Ok(()) };
        let input = keys::remove(Some(config), &old)?;
        live::command(|client| client.call::<methods::ServerRemoveKeybinding>(server, &input))
            .await?;
    } else {
        let input = keys::save(Some(config), &rule(wanted.to_owned()), old.as_ref())?;
        live::command(|client| client.call::<methods::ServerUpsertKeybinding>(server, &input))
            .await?;
    }
    Ok(())
}

fn text(typed: &str) -> Option<String> {
    let typed = typed.trim();
    (!typed.is_empty()).then(|| typed.to_owned())
}

/// The commands a project can run.
#[module]
pub struct ProjectActions;

#[module]
impl ProjectActions {
    /// The actions of a project, or with null those of every project without a list of its own.
    /// Null while the server has not said them.
    pub fn now(server: String, project: Option<String>) -> Option<ActionList> {
        area::now(&ACTIONS, &At::new(server, project))
    }

    /// Hears every later list.
    pub fn on_change(
        server: String,
        project: Option<String>,
        #[args(list)] listener: Callback<Option<ActionList>>,
    ) -> Stop {
        let at = At::new(server, project);
        let stop = area::on_change(&ACTIONS, at.clone(), listener);
        if let Some(project) = at.project.clone() {
            live::keep_running(async move {
                // Without its file a project has the actions of its list.
                if let Ok(file) = project_file::read(at.server.clone(), &project).await {
                    area::change(&ACTIONS, &at, |held| *held = file);
                }
            });
        }
        stop
    }

    /// The first thing that is wrong in the editor.
    pub fn problem(draft: ActionDraft) -> Option<ActionProblem> {
        let problem = |field, text: &str| {
            Some(ActionProblem {
                field,
                text: text.to_owned(),
            })
        };
        if draft.name.trim().is_empty() {
            return problem(ActionField::Name, "Enter a name.");
        }
        if draft.command.trim().is_empty() {
            return problem(ActionField::Command, "Enter a command.");
        }
        let preview = draft.preview.trim().to_lowercase();
        let is_page = ["http://", "https://"].iter().any(|start| {
            preview
                .strip_prefix(start)
                .is_some_and(|rest| !rest.is_empty())
        });
        if !preview.is_empty() && !is_page {
            return problem(
                ActionField::Preview,
                "Enter an address that starts with http:// or https://.",
            );
        }
        None
    }

    /// Saves an action; without an id it is a new one.
    pub async fn save(
        server: String,
        project: Option<String>,
        id: Option<String>,
        draft: ActionDraft,
    ) -> Result<(), String> {
        let at = At::new(server, project);
        let known = known(&at)?;
        let preview = text(&draft.preview);
        let edit = Edit {
            id,
            name: draft.name.trim().to_owned(),
            command: draft.command.trim().to_owned(),
            icon: draft.icon.into(),
            on_worktree: draft.on_worktree,
            wait: draft.waits,
            on_settle: draft.on_settle,
            stop_on_settle: draft.stop_on_settle,
            open_preview: preview.is_some() && draft.open_preview,
            preview,
        };
        let project = known.project.as_deref();
        let (patch, id) = scripts::save(&known.config, &known.projects, project, &edit)?;
        area::save(at.server.clone(), patch).await?;
        set_shortcut(at.server, &known.config, &id, draft.keys.trim())
            .await
            .map_err(|error| format!("The action is saved, its shortcut is not. {error}"))
    }

    /// Deletes an action, and its shortcut when no other list has it.
    pub async fn remove(server: String, project: Option<String>, id: String) -> Result<(), String> {
        let at = At::new(server, project);
        let known = known(&at)?;
        let project = known.project.as_deref();
        let patch = scripts::delete(&known.config, project, &id)?;
        area::save(at.server.clone(), patch).await?;
        if scripts::elsewhere(&known.config, &known.projects, project, &id) {
            return Ok(());
        }
        set_shortcut(at.server, &known.config, &id, "")
            .await
            .map_err(|error| format!("The action is deleted, its shortcut is not. {error}"))
    }

    /// Lets the project use the actions of every project again.
    pub async fn reset(server: String, project: String) -> Result<(), String> {
        let at = At::new(server, Some(project));
        let known = known(&at)?;
        let Some(project) = known.project.as_deref() else {
            return Ok(());
        };
        let patch = scripts::reset(&known.config, project)?;
        area::save(at.server, patch).await
    }
}
