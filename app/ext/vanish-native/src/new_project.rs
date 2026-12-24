//! Adding projects to a server: its folders, cloning a repository, a new one.
//! `vanish_client::adding` reads what was typed.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use nsh_core::prelude::*;
use vanish_client::adding;
use vanish_client::contracts::{
    self, Empty, ExecutionEnvironmentPlatformOs as Os, FilesystemBrowseEntry,
    FilesystemBrowseInput, ProjectClonePhase as Stands, ProjectCloneSnapshot,
    ProjectCloneStage as Stage, ProjectCloneStartResult, ProjectMutation, methods,
};
use vanish_client::{Client, CommandError, FeedEvent, Phase, ServerKey, ServerSnapshot};

use crate::live::{self, LiveFeed};

/// Typing in one folder asks the server once in this time.
const FRESH: Duration = Duration::from_secs(5);

struct Listed {
    server: ServerKey,
    folder: String,
    at: Instant,
    entries: Rc<Vec<FilesystemBrowseEntry>>,
}

thread_local! {
    static LISTED: RefCell<Option<Listed>> = const { RefCell::new(None) };
}

/// A folder to go into.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct NewProjectFolder {
    /// Its name.
    pub name: String,
    /// Its path as the field shows it, ending in a separator.
    pub path: String,
}

/// What is in a typed path.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct NewProjectListing {
    /// The folders in it, or those whose name matches its last part.
    pub folders: Vec<NewProjectFolder>,
    /// The folder above; null at the top.
    pub up: Option<String>,
    /// The folder is not there: adding it makes it.
    pub missing: bool,
}

/// A project that was just made.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct NewProjectMade {
    /// Its id.
    pub project_id: String,
    /// Its folder.
    pub path: String,
    /// Why its repository has no first commit, if so.
    pub problem: Option<String>,
}

/// A repository on its way to a server.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ProjectClone {
    /// The project it becomes.
    pub project_id: String,
    /// The name of the repository.
    pub name: String,
    /// The folder it goes to.
    pub path: String,
    /// How it stands.
    pub state: ProjectCloneState,
    /// The step it is at, such as "Receiving objects · 40%", or why it failed.
    pub detail: Option<String>,
    /// Tells one attempt from the next.
    pub started_at: String,
}

/// How a clone stands.
#[derive(Debug, Clone, Copy, PartialEq, PropEnum)]
pub enum ProjectCloneState {
    Running,
    Done,
    Failed,
    Cancelled,
}

pub(crate) fn connected(server: &ServerKey) -> Result<(Arc<Client>, Arc<ServerSnapshot>), String> {
    let client = live::client().ok_or("Not connected to a server.")?;
    let snapshot = client.server(server).ok_or("Not connected to a server.")?;
    Ok((client, snapshot))
}

pub(crate) fn runs_windows(server: &ServerSnapshot) -> bool {
    server
        .config
        .as_ref()
        .is_some_and(|config| config.environment.platform.os == Os::Windows)
}

async fn list(
    server: &ServerKey,
    folder: &str,
) -> Result<Rc<Vec<FilesystemBrowseEntry>>, CommandError> {
    let held = LISTED.with_borrow(|listed| {
        let listed = listed.as_ref()?;
        let same = listed.server == *server && listed.folder == folder;
        (same && listed.at.elapsed() < FRESH).then(|| Rc::clone(&listed.entries))
    });
    if let Some(entries) = held {
        return Ok(entries);
    }
    let client = live::client().ok_or(CommandError::Stopped)?;
    let input = FilesystemBrowseInput {
        partial_path: folder.to_owned(),
        cwd: None,
    };
    let found = client
        .call::<methods::FilesystemBrowse>(server.clone(), &input)
        .await?;
    let entries = Rc::new(found.entries);
    LISTED.set(Some(Listed {
        server: server.clone(),
        folder: folder.to_owned(),
        at: Instant::now(),
        entries: Rc::clone(&entries),
    }));
    Ok(entries)
}

async fn mutate(server: ServerKey, change: serde_json::Value) -> Result<String, String> {
    let change: ProjectMutation =
        contracts::json::from_str(&change.to_string()).map_err(|error| error.to_string())?;
    let project =
        live::command(|client| client.call::<methods::ProjectsMutate>(server, &change)).await?;
    Ok(project.id.to_string())
}

fn text<I>(input: serde_json::Value) -> Result<I, String>
where
    I: serde::de::DeserializeOwned,
{
    contracts::json::from_str(&input.to_string()).map_err(|error| error.to_string())
}

/// The folder a clone goes to in `into`, or below it by host and owner if the server is set so.
pub(crate) fn clone_folder(
    server: &ServerSnapshot,
    address: &str,
    name: &str,
    into: String,
) -> String {
    let config = server.config.as_ref();
    let by_host = config.is_some_and(|config| config.settings.ghq_clone_layout);
    let folders = by_host.then(|| adding::by_host(address)).flatten();
    folders
        .unwrap_or_else(|| vec![name.to_owned()])
        .iter()
        .fold(into, |folder, name| adding::inside(&folder, name))
}

/// Starts a clone; `below` is the folder of the project in the repository.
pub(crate) async fn start_clone(
    server: ServerKey,
    title: &str,
    address: &str,
    folder: &str,
    below: Option<String>,
) -> Result<ProjectCloneStartResult, String> {
    let started = contracts::DateTimeUtc::from_epoch_millis(crate::sidebar::now())
        .map_err(|error| error.to_string())?;
    let mut input = serde_json::json!({
        "projectId": &*vanish_client::new_id(),
        "title": title,
        "createdAt": started.to_string(),
        "remoteUrl": address,
        "destinationPath": folder,
    });
    if let Some(below) = below {
        input["subdirectory"] = below.into();
    }
    let input = text(input)?;
    live::command(|client| client.call::<methods::ProjectCloneStart>(server, &input)).await
}

/// Adds projects to a server.
#[module]
pub struct NewProjects;

#[module]
impl NewProjects {
    /// The path to begin with: where the server keeps projects.
    pub fn home(server: String) -> String {
        let base = live::client()
            .and_then(|client| client.server(&ServerKey::new(server)))
            .and_then(|server| {
                let config = server.config.as_ref()?;
                Some(config.settings.add_project_base_directory.clone())
            });
        adding::start(&base.unwrap_or_default())
    }

    /// Where a new project goes; null while the server has not said.
    pub fn new_projects_folder(server: String) -> Option<String> {
        let server = live::client()?.server(&ServerKey::new(server))?;
        server.config.as_ref()?.new_projects_root.clone()
    }

    /// What is in the typed path on a server.
    pub async fn browse(server: String, path: String) -> Result<NewProjectListing, String> {
        let server = ServerKey::new(server);
        let (_, snapshot) = connected(&server)?;
        let (above, name) = adding::split(&path);
        let folder = adding::folder(&above, runs_windows(&snapshot))?;
        let folder = adding::inside(&folder, "");
        let up = adding::up(&folder);
        let entries = match list(&server, &folder).await {
            Ok(entries) => entries,
            Err(error) => {
                // The server says that a folder cannot be read; whether it exists shows above it.
                let refused = matches!(error, CommandError::Refused { .. });
                let missing = match &up {
                    Some(up) if refused => match list(&server, up).await {
                        Ok(above) => !above
                            .iter()
                            .any(|entry| adding::same(&adding::inside(up, &entry.name), &folder)),
                        Err(CommandError::Refused { .. }) => true,
                        Err(_) => false,
                    },
                    _ => false,
                };
                if missing {
                    return Ok(NewProjectListing {
                        folders: Vec::new(),
                        up,
                        missing,
                    });
                }
                return Err(error.to_string());
            }
        };
        let typed = adding::inside(&folder, name);
        let is_there = |entry: &FilesystemBrowseEntry| {
            adding::same(&adding::inside(&folder, &entry.name), &typed)
        };
        Ok(NewProjectListing {
            missing: !name.is_empty() && !entries.iter().any(is_there),
            folders: adding::matching(&entries, name)
                .into_iter()
                .map(|entry| NewProjectFolder {
                    name: entry.name.clone(),
                    path: adding::inside(&adding::inside(&folder, &entry.name), ""),
                })
                .collect(),
            up,
        })
    }

    /// Adds a folder, which is made if it is missing, and gives the project's id. A folder that
    /// is a project already is not added twice.
    pub async fn add_folder(server: String, path: String) -> Result<String, String> {
        let server = ServerKey::new(server);
        let (_, snapshot) = connected(&server)?;
        let folder = adding::folder(&path, runs_windows(&snapshot))?;
        let known = snapshot
            .chats
            .projects
            .values()
            .find(|project| adding::same(&project.workspace_root, &folder));
        if let Some(project) = known {
            let id = project.id.to_string();
            if project.archived_at.as_ref().is_some_and(Option::is_some) {
                let change = serde_json::json!({
                    "type": "project.update",
                    "commandId": &*vanish_client::new_id(),
                    "projectId": id,
                    "archived": false,
                });
                mutate(server, change).await?;
            }
            return Ok(id);
        }
        let change = serde_json::json!({
            "type": "project.create",
            "commandId": &*vanish_client::new_id(),
            "projectId": &*vanish_client::new_id(),
            "title": adding::title(&folder),
            "workspaceRoot": folder,
            "createWorkspaceRootIfMissing": true,
            "defaultModelSelection": null,
        });
        mutate(server, change).await
    }

    /// The server of this computer; null while it is not connected.
    pub fn here() -> Option<String> {
        let servers = live::client()?.servers();
        let here = servers
            .iter()
            .find(|server| server.this_machine && server.connection.phase == Phase::Connected)?;
        Some(here.key.to_string())
    }

    /// Which of these paths of this computer are folders.
    pub fn folders(paths: Vec<String>) -> Vec<String> {
        let is_folder = |path: &String| std::path::Path::new(path).is_dir();
        paths.into_iter().filter(is_folder).collect()
    }

    /// Starts a clone into a folder of `into`, or below it by host and owner if the server is set
    /// so, and gives the id of its project. It goes on by itself; `ProjectClones` tells how far.
    pub async fn clone_repository(
        server: String,
        repository: String,
        into: String,
    ) -> Result<String, String> {
        let server = ServerKey::new(server);
        let (_, snapshot) = connected(&server)?;
        let repository = adding::repository(&repository)?;
        let into = adding::folder(&into, runs_windows(&snapshot))?;
        let folder = clone_folder(&snapshot, &repository.address, &repository.name, into);
        let started = start_clone(server, &repository.name, &repository.address, &folder, None);
        Ok(started.await?.project_id.to_string())
    }

    /// Makes a new project with a Git repository of its own.
    pub async fn create(server: String, name: String) -> Result<NewProjectMade, String> {
        let input = text(serde_json::json!({ "name": name }))?;
        let server = ServerKey::new(server);
        let made =
            live::command(|client| client.call::<methods::ProjectsCreateNew>(server, &input))
                .await?;
        Ok(NewProjectMade {
            project_id: made.project_id.to_string(),
            path: made.workspace_root,
            problem: made.commit_error,
        })
    }

    /// Stops a clone.
    pub async fn cancel_clone(server: String, project: String) -> Result<(), String> {
        let input = text(serde_json::json!({ "projectId": project }))?;
        let server = ServerKey::new(server);
        live::command(|client| client.call::<methods::ProjectCloneCancel>(server, &input)).await?;
        Ok(())
    }

    /// Clones again what failed or was stopped.
    pub async fn retry_clone(server: String, project: String) -> Result<(), String> {
        let input = text(serde_json::json!({ "projectId": project }))?;
        let server = ServerKey::new(server);
        live::command(|client| client.call::<methods::ProjectCloneRetry>(server, &input)).await?;
        Ok(())
    }

    /// Takes a project whose clone did not end well off the list.
    pub async fn remove_clone(server: String, project: String) -> Result<(), String> {
        let change = text::<ProjectMutation>(serde_json::json!({
            "type": "project.delete",
            "commandId": &*vanish_client::new_id(),
            "projectId": project,
        }))?;
        let server = ServerKey::new(server);
        live::command(|client| client.call::<methods::ProjectsMutate>(server, &change)).await?;
        Ok(())
    }
}

fn clone_of(snapshot: &ProjectCloneSnapshot) -> ProjectClone {
    let progress = || {
        let mut text = match snapshot.stage {
            Stage::Connecting => "Connecting",
            Stage::Counting => "Counting objects",
            Stage::Receiving => "Receiving objects",
            Stage::Resolving => "Resolving deltas",
            Stage::Checkout => "Checking out files",
        }
        .to_owned();
        if let Some(percent) = snapshot.percent {
            text.push_str(&format!(" · {percent}%"));
        }
        // The detail is Git's last speed, which would be wrong while nothing comes.
        let more = if snapshot.stalled == Some(true) {
            Some("Stalled")
        } else {
            snapshot.detail.as_deref()
        };
        if let Some(more) = more {
            text.push_str(" · ");
            text.push_str(more);
        }
        text
    };
    let (state, detail) = match snapshot.phase {
        Stands::Running => (ProjectCloneState::Running, Some(progress())),
        Stands::Done => (ProjectCloneState::Done, None),
        Stands::Failed => (ProjectCloneState::Failed, snapshot.error.clone()),
        Stands::Cancelled => (ProjectCloneState::Cancelled, None),
    };
    ProjectClone {
        project_id: snapshot.project_id.to_string(),
        name: snapshot.repository.as_ref().map_or_else(
            || adding::title(&snapshot.destination_path),
            |repository| repository.name_with_owner.clone(),
        ),
        path: snapshot.destination_path.clone(),
        state,
        detail,
        started_at: snapshot.started_at.clone(),
    }
}

/// The clones of one server, until some time after they ended.
#[class]
pub struct ProjectClones(LiveFeed<Vec<ProjectClone>>);

#[class]
impl ProjectClones {
    /// Follows a server.
    pub fn new(server: String) -> Self {
        Self(LiveFeed::new::<methods::SubscribeProjectClones>(
            ServerKey::new(server),
            &Empty::default(),
            |state, event| match event {
                FeedEvent::Value(clones) => *state = clones.iter().map(clone_of).collect(),
                // What they were stays until the server speaks again.
                FeedEvent::Restarted | FeedEvent::Failed(_) => {}
            },
        ))
    }

    /// The clones.
    pub fn now(&self) -> Vec<ProjectClone> {
        self.0.now()
    }

    /// Hears every later state.
    pub fn on_change(&self, #[args(clones)] listener: Callback<Vec<ProjectClone>>) -> Stop {
        self.0.on_change(listener)
    }
}
