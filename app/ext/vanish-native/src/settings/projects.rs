//! A project's name and icon, and the folders that belong to it. The rules are in
//! `vanish_client::settings::projects`.

use std::sync::Arc;

use nsh_core::prelude::*;
use serde_json::{Map, Value, json};
use vanish_client::contracts::{
    FilesystemBrowseInput, ProjectEntryKind, ProjectIconOverride, ProjectId, ProjectMutation,
    ProjectSearchEntriesInput, WorkspaceApproveLayoutCommandsInput,
    WorkspaceApproveLayoutCommandsInputApprovalsItem as Approval, WorkspaceFolderState,
    WorkspaceLayoutCommandsInput, WorkspaceListFoldersInput, WorkspaceScanFoldersInput,
    WorktreeLayoutCommand, WorktreeLayoutCommandKind, methods,
};
use vanish_client::settings::projects::{self, Mark};
use vanish_client::sidebar::{self, ProjectGrouping, ProjectMember};
use vanish_client::{
    Client, CommandError, ProjectShell, ServerChanges, ServerKey, ServerSnapshot, ThreadShell,
};

use super::area::{self, Area, At};
use crate::live;
use crate::pictures::{self, Place};
use crate::sidebar::{SidebarGrouping, SidebarGroupingRule, project_grouping};

/// How many pictures a search shows.
const PICTURES: u64 = 200;

/// How a project's icon is drawn.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PropEnum)]
pub enum MarkKind {
    /// A symbol by its name.
    #[default]
    Lucide,
    /// One emoji.
    Emoji,
    /// One or two letters.
    Monogram,
}

impl From<MarkKind> for Mark {
    fn from(kind: MarkKind) -> Self {
        match kind {
            MarkKind::Lucide => Self::Symbol,
            MarkKind::Emoji => Self::Emoji,
            MarkKind::Monogram => Self::Letters,
        }
    }
}

/// The icon somebody chose for a project.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct ChosenMark {
    /// How it is drawn.
    pub kind: MarkKind,
    /// The symbol's name, the emoji or the letters.
    pub value: String,
    /// The name of its color; an emoji has its own.
    pub color: Option<String>,
}

impl From<&ProjectIconOverride> for ChosenMark {
    fn from(icon: &ProjectIconOverride) -> Self {
        let color = |color: &str| Some(color.to_owned());
        match icon {
            ProjectIconOverride::Lucide(icon) => Self {
                kind: MarkKind::Lucide,
                value: icon.name.clone(),
                color: color(icon.color.as_str()),
            },
            ProjectIconOverride::Emoji(icon) => Self {
                kind: MarkKind::Emoji,
                value: icon.emoji.clone(),
                color: None,
            },
            ProjectIconOverride::Monogram(icon) => Self {
                kind: MarkKind::Monogram,
                value: icon.text.clone(),
                color: color(icon.color.as_str()),
            },
        }
    }
}

/// What the settings show of a project.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct ProjectInfo {
    /// Its name.
    pub title: String,
    /// Its folder on the server.
    pub path: String,
    /// The icon somebody chose.
    pub mark: Option<ChosenMark>,
    /// A picture file in the project, when one was chosen.
    pub file: Option<String>,
    /// The address of the picture that shows.
    pub picture: Option<String>,
    /// Kept at the top.
    pub pinned: bool,
    /// Put away.
    pub archived: bool,
    /// How many threads it has, without archived ones.
    pub threads: u32,
}

/// One of the folders a project is in. The same repository can be a project on several servers.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct ProjectCheckout {
    /// The server it is on.
    pub server: String,
    /// Its id on that server.
    pub project: String,
    /// Its folder on that server.
    pub path: String,
    /// What a grouping rule names it by.
    pub checkout: String,
    /// How many threads it has, without archived ones.
    pub threads: u32,
}

/// A project as the sidebar shows it: one entry for all its checkouts.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct ProjectGroup {
    /// The name they share.
    pub title: String,
    /// Kept at the top.
    pub pinned: bool,
    /// All of them are put away.
    pub archived: bool,
    /// The one that stands for them comes first.
    pub checkouts: Vec<ProjectCheckout>,
}

/// Whether a folder has a repository.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PropEnum)]
pub enum FolderState {
    /// It is a git repository.
    #[default]
    Git,
    /// It is none.
    Plain,
    /// The folder is gone.
    Missing,
}

/// A folder that belongs to a project or could.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct ProjectFolder {
    /// Where it is.
    pub path: String,
    /// Short, below the project's own folder.
    pub shown: String,
    /// Its name.
    pub name: String,
    /// Whether it has a repository.
    pub state: FolderState,
    /// Found inside the project: there as long as it is on the disk.
    pub fixed: bool,
    /// Named in the project's workspace file, not added yet.
    pub offered: bool,
}

/// When a command of the project's file runs.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PropEnum)]
pub enum LayoutKind {
    /// It makes a worktree.
    #[default]
    Create,
    /// It removes one.
    Remove,
}

/// A command of the project's file that runs in place of git.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct LayoutCommand {
    /// When it runs.
    pub kind: LayoutKind,
    /// Its name.
    pub title: String,
    /// What it is for.
    pub about: String,
    /// Its text.
    pub command: String,
    /// The user let it run as it is now.
    pub approved: bool,
}

impl From<WorktreeLayoutCommand> for LayoutCommand {
    fn from(command: WorktreeLayoutCommand) -> Self {
        let (title, about) = projects::layout_words(command.kind);
        Self {
            kind: match command.kind {
                WorktreeLayoutCommandKind::Create => LayoutKind::Create,
                WorktreeLayoutCommandKind::Remove => LayoutKind::Remove,
            },
            title: title.to_owned(),
            about: about.to_owned(),
            command: command.command,
            approved: command.approved,
        }
    }
}

/// A picture in a project's folder.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct PictureFile {
    /// Below the project's folder.
    pub path: String,
    /// The file's name.
    pub name: String,
}

/// A folder to choose.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct FolderChoice {
    /// Its name.
    pub name: String,
    /// Where it is.
    pub path: String,
}

/// What is in a folder.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct FolderChoices {
    /// The folders in it.
    pub folders: Vec<FolderChoice>,
    /// The folder above, with a separator at its end.
    pub up: Option<String>,
    /// There is no such folder.
    pub missing: bool,
}

thread_local! {
    static DETAILS: Area<(), Option<ProjectInfo>> = area::plain(touches, read);
}

fn touches(changes: &ServerChanges) -> bool {
    changes.projects
        || changes.chats_reset
        || !changes.chats.is_empty()
        || !changes.chats_removed.is_empty()
}

/// A project of a server.
pub fn shell(client: &Client, at: &At) -> Option<Arc<ProjectShell>> {
    let project = at.project.as_deref()?;
    let server = client.server(&at.server)?;
    let mut projects = server.chats.projects.values();
    projects.find(|entry| entry.id.as_str() == project).cloned()
}

fn threads<'a>(
    threads: impl Iterator<Item = &'a Arc<ThreadShell>>,
    project: &str,
) -> impl Iterator<Item = &'a Arc<ThreadShell>> {
    threads
        .filter(move |thread| thread.project_id.as_str() == project && thread.archived_at.is_none())
}

/// The address of the picture a project brings along. When nobody asked for it yet, the server is
/// asked, and `then` runs once it has answered.
pub fn picture(
    server: &ServerKey,
    folder: &str,
    chosen: Option<String>,
    then: impl FnOnce() + 'static,
) -> Option<String> {
    let place = Place {
        server: server.clone(),
        folder: folder.to_owned(),
        chosen,
    };
    let known = pictures::known(std::slice::from_ref(&place));
    if known.open {
        live::keep_running(async move {
            pictures::look_for(vec![place.clone()]).await;
            if !pictures::known(&[place]).open {
                then();
            }
        });
    }
    known.url
}

fn thread_count(server: &ServerSnapshot, project: &str) -> u32 {
    let count = threads(server.chats.threads.values(), project).count();
    u32::try_from(count).unwrap_or(u32::MAX)
}

fn group(
    servers: &[ServerSnapshot],
    grouping: &ProjectGrouping,
    server: &ServerKey,
    project: &str,
) -> Option<ProjectGroup> {
    let entry = sidebar::entry_of(servers, grouping, server, project)?;
    let count = |member: &ProjectMember| {
        let known = servers.iter().find(|known| known.key == member.server);
        known.map_or(0, |known| thread_count(known, &member.project))
    };
    Some(ProjectGroup {
        title: entry.title.to_string(),
        pinned: entry.pinned,
        archived: entry.archived,
        checkouts: entry
            .members
            .iter()
            .map(|member| ProjectCheckout {
                server: member.server.to_string(),
                project: member.project.to_string(),
                path: member.path.clone(),
                checkout: member.override_key.to_string(),
                threads: count(member),
            })
            .collect(),
    })
}

fn read(client: &Client, at: &At, _: &()) -> Option<ProjectInfo> {
    let project = shell(client, at)?;
    let server = client.server(&at.server)?;
    let icon = project.project_icon.as_ref().and_then(Option::as_ref);
    let mark = icon.and_then(|icon| icon.0.as_ref()).map(ChosenMark::from);
    let file = project.favicon_path.clone().flatten();
    let picture = if mark.is_some() {
        None
    } else {
        let at = at.clone();
        picture(
            &at.server.clone(),
            &project.workspace_root,
            file.clone(),
            move || area::change(&DETAILS, &at, |()| {}),
        )
    };
    Some(ProjectInfo {
        title: project.title.clone(),
        path: project.workspace_root.clone(),
        mark,
        file,
        picture,
        pinned: project.pinned_at.as_ref().is_some_and(Option::is_some),
        archived: project.archived_at.as_ref().is_some_and(Option::is_some),
        threads: thread_count(&server, project.id.as_str()),
    })
}

async fn mutate(server: String, mutation: ProjectMutation) -> Result<(), String> {
    let server = ServerKey::new(server);
    live::command(|client| client.call::<methods::ProjectsMutate>(server, &mutation)).await?;
    Ok(())
}

async fn update(server: String, project: &str, change: Value) -> Result<(), String> {
    let change = match change {
        Value::Object(change) => change,
        _ => Map::new(),
    };
    mutate(server, projects::update(project, change)?).await
}

fn id(project: &str) -> Result<ProjectId, String> {
    ProjectId::new(project).map_err(|_| "This project is not there any more.".to_owned())
}

fn folder_of(server: &ServerKey, project: &str) -> Result<String, String> {
    let known = area::known(server)?;
    let mut projects = known.chats.projects.values();
    projects
        .find(|entry| entry.id.as_str() == project)
        .map(|entry| entry.workspace_root.clone())
        .ok_or_else(|| "This project is not there any more.".to_owned())
}

async fn folders(server: String, project: &str) -> Result<Vec<ProjectFolder>, String> {
    let server = ServerKey::new(server);
    let root = folder_of(&server, project)?;
    let list = WorkspaceListFoldersInput {
        project_id: id(project)?,
    };
    let scan = WorkspaceScanFoldersInput {
        workspace_root: root.clone(),
    };
    let listed =
        live::command(|client| client.call::<methods::WorkspaceListFolders>(server.clone(), &list))
            .await?;
    let scanned =
        live::command(|client| client.call::<methods::WorkspaceScanFolders>(server, &scan)).await?;
    Ok(projects::folders(&root, listed.folders, scanned)
        .into_iter()
        .map(|folder| ProjectFolder {
            path: folder.path,
            shown: folder.shown,
            name: folder.name,
            state: match folder.state {
                WorkspaceFolderState::Git => FolderState::Git,
                WorkspaceFolderState::Plain => FolderState::Plain,
                WorkspaceFolderState::Missing => FolderState::Missing,
            },
            fixed: folder.fixed,
            offered: folder.offered,
        })
        .collect())
}

/// A project's name and icon, and the folders that belong to it.
#[module]
pub struct ProjectDetails;

#[module]
impl ProjectDetails {
    /// The project, or null when the server has none with this id.
    pub fn now(server: String, project: String) -> Option<ProjectInfo> {
        area::now(&DETAILS, &At::new(server, Some(project)))
    }

    /// Hears every later state.
    pub fn on_change(
        server: String,
        project: String,
        #[args(details)] listener: Callback<Option<ProjectInfo>>,
    ) -> Stop {
        area::on_change(&DETAILS, At::new(server, Some(project)), listener)
    }

    /// The project with all its checkouts, by the grouping of the sidebar.
    pub fn group(
        server: String,
        project: String,
        all: SidebarGrouping,
        rules: Vec<SidebarGroupingRule>,
    ) -> Option<ProjectGroup> {
        let servers: Vec<ServerSnapshot> = live::client()?
            .servers()
            .iter()
            .map(|server| ServerSnapshot::clone(server))
            .collect();
        let grouping = project_grouping(all, &rules);
        group(&servers, &grouping, &ServerKey::new(server), &project)
    }

    /// Gives the project another name.
    pub async fn rename(server: String, project: String, title: String) -> Result<(), String> {
        update(server, &project, json!({ "title": title.trim() })).await
    }

    /// Chooses the icon; null for the picture the project brings along, or its letters.
    pub async fn set_mark(
        server: String,
        project: String,
        mark: Option<ChosenMark>,
    ) -> Result<(), String> {
        let icon = match mark {
            Some(mark) => projects::icon(mark.kind.into(), &mark.value, mark.color.as_deref())?,
            None => Value::Null,
        };
        let change = json!({ "projectIcon": icon, "faviconPath": null });
        update(server, &project, change).await
    }

    /// Chooses a picture file of the project as its icon.
    pub async fn set_picture(server: String, project: String, path: String) -> Result<(), String> {
        let change = json!({ "projectIcon": null, "faviconPath": path });
        update(server, &project, change).await
    }

    /// What is wrong with typed letters or a typed emoji.
    pub fn mark_problem(kind: MarkKind, value: String) -> Option<String> {
        projects::icon_problem(kind.into(), &value).map(str::to_owned)
    }

    /// The pictures in the project's folder whose path has the text.
    pub async fn pictures(
        server: String,
        project: String,
        query: String,
    ) -> Result<Vec<PictureFile>, String> {
        let server = ServerKey::new(server);
        let input = ProjectSearchEntriesInput {
            cwd: folder_of(&server, &project)?,
            query: query.trim().to_owned(),
            limit: PICTURES,
            kind: Some(ProjectEntryKind::File),
            image_only: Some(true),
        };
        let found =
            live::command(|client| client.call::<methods::ProjectsSearchEntries>(server, &input))
                .await?;
        Ok(found
            .entries
            .into_iter()
            .map(|entry| PictureFile {
                name: projects::name(&entry.path),
                path: entry.path,
            })
            .collect())
    }

    /// Keeps the project at the top, or lets it go.
    pub async fn set_pinned(server: String, project: String, pinned: bool) -> Result<(), String> {
        update(server, &project, json!({ "pinned": pinned })).await
    }

    /// Puts the project away, or takes it back.
    pub async fn set_archived(
        server: String,
        project: String,
        archived: bool,
    ) -> Result<(), String> {
        update(server, &project, json!({ "archived": archived })).await
    }

    /// Takes the project out of Vanish and deletes its threads. Its folder stays.
    pub async fn remove(server: String, project: String) -> Result<(), String> {
        let known = area::known(&ServerKey::new(&server))?;
        let seen = threads(known.chats.threads.values(), &project);
        let seen = seen.map(|thread| thread.id.as_str());
        let mutation = projects::delete(&project, seen, known.chats.sequence)?;
        mutate(server, mutation).await
    }

    /// The folders of the project, and those its workspace file offers.
    pub async fn folders(server: String, project: String) -> Result<Vec<ProjectFolder>, String> {
        folders(server, &project).await
    }

    /// Adds a folder, which has to be there. Gives the folders after it.
    pub async fn add_folder(
        server: String,
        project: String,
        path: String,
    ) -> Result<Vec<ProjectFolder>, String> {
        // The server names the folder in full, whatever was typed.
        let input = FilesystemBrowseInput {
            partial_path: projects::inside(path.trim()),
            cwd: Some(folder_of(&ServerKey::new(&server), &project)?),
        };
        let found = live::command(|client| {
            client.call::<methods::FilesystemBrowse>(ServerKey::new(&server), &input)
        })
        .await?;
        let name = projects::name(&found.parent_path);
        let folder = json!({ "path": found.parent_path, "name": name });
        let change = json!({ "trackFolders": [folder] });
        update(server.clone(), &project, change).await?;
        folders(server, &project).await
    }

    /// Takes a folder out of the project. Gives the folders after it.
    pub async fn remove_folder(
        server: String,
        project: String,
        path: String,
    ) -> Result<Vec<ProjectFolder>, String> {
        let change = json!({ "untrackFolders": [path] });
        update(server.clone(), &project, change).await?;
        folders(server, &project).await
    }

    /// The folder that holds the project's own one, with a separator at its end.
    pub fn beside(server: String, project: String) -> String {
        let Ok(folder) = folder_of(&ServerKey::new(server), &project) else {
            return String::new();
        };
        projects::above(&folder).unwrap_or_else(|| projects::inside(&folder))
    }

    /// The folders in a folder of the server.
    pub async fn browse(server: String, path: String) -> Result<FolderChoices, String> {
        if path.trim().is_empty() {
            return Ok(FolderChoices::default());
        }
        let client = live::client().ok_or_else(|| "Not connected to a server.".to_owned())?;
        let input = FilesystemBrowseInput {
            partial_path: projects::inside(path.trim()),
            cwd: None,
        };
        let up = projects::above(&path);
        let answer = client
            .call::<methods::FilesystemBrowse>(ServerKey::new(server), &input)
            .await;
        match answer {
            Ok(found) => Ok(FolderChoices {
                folders: found
                    .entries
                    .into_iter()
                    .map(|entry| FolderChoice {
                        name: entry.name,
                        path: entry.full_path,
                    })
                    .collect(),
                up,
                missing: false,
            }),
            Err(CommandError::Refused { .. }) => Ok(FolderChoices {
                folders: Vec::new(),
                up,
                missing: true,
            }),
            Err(error) => Err(error.to_string()),
        }
    }

    /// The commands of the project's file that run in place of git.
    pub async fn layout(server: String, project: String) -> Result<Vec<LayoutCommand>, String> {
        let input = WorkspaceLayoutCommandsInput {
            project_id: id(&project)?,
        };
        let found = live::command(|client| {
            client.call::<methods::WorkspaceLayoutCommands>(ServerKey::new(server), &input)
        })
        .await?;
        Ok(found
            .commands
            .into_iter()
            .map(LayoutCommand::from)
            .collect())
    }

    /// Lets such a command run, or no longer. Send the text on screen, so that a command that
    /// changed since is not approved unseen.
    pub async fn approve(
        server: String,
        project: String,
        kind: LayoutKind,
        command: String,
        approved: bool,
    ) -> Result<Vec<LayoutCommand>, String> {
        let input = WorkspaceApproveLayoutCommandsInput {
            project_id: id(&project)?,
            approvals: vec![Approval {
                kind: match kind {
                    LayoutKind::Create => WorktreeLayoutCommandKind::Create,
                    LayoutKind::Remove => WorktreeLayoutCommandKind::Remove,
                },
                command: approved.then_some(command),
            }],
        };
        let found = live::command(|client| {
            client.call::<methods::WorkspaceApproveLayoutCommands>(ServerKey::new(server), &input)
        })
        .await?;
        Ok(found
            .commands
            .into_iter()
            .map(LayoutCommand::from)
            .collect())
    }
}
