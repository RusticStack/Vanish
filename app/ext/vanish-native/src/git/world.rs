//! The chats and projects Git works for, from the running client or invented.

use vanish_client::contracts::{OrchestrationV2ShellThreadStatus as Status, ThreadEnvMode};
use vanish_client::git::repositories::Touched;
use vanish_client::git::wire;
use vanish_client::git::worktree::{self, Used, same};
use vanish_client::{ChatKey, Phase, ServerKey, ThreadCommand, ThreadShell};

use super::folders::Folder;
use super::{GitPlace, invented};
use crate::live;

/// What is needed of a chat.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Chat {
    pub project: String,
    /// None: it works in the project's own folder.
    pub worktree: Option<String>,
    /// The branch it last ran on.
    pub branch: Option<String>,
    pub running: bool,
    pub ran: bool,
    /// Its agent may still have a process in the folder.
    pub agent: bool,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Project {
    pub folder: String,
    pub worktree_by_default: bool,
    /// No setting says where its new chats work, so its own file may.
    pub asks_file: bool,
    pub from_origin_by_default: bool,
    /// It only holds the chats without a project, or it is not known yet that it does not. Such
    /// chats never get Git.
    pub scratch: bool,
    /// The folders added to it by hand. The full list is asked for again when they change.
    pub tracked: String,
}

fn works(status: Status) -> bool {
    matches!(
        status,
        Status::Preparing | Status::Queued | Status::Starting | Status::Running | Status::Waiting
    )
}

fn chat_of(thread: &ThreadShell) -> Chat {
    Chat {
        project: thread.project_id.as_str().to_owned(),
        worktree: thread.worktree_path.clone(),
        branch: thread.branch.clone(),
        running: works(thread.status),
        ran: thread.latest_run_id.is_some(),
        agent: thread.active_provider_thread_id.is_some(),
    }
}

pub fn connected(server: &ServerKey) -> bool {
    match live::client() {
        Some(client) => client
            .connection(server)
            .is_some_and(|connection| connection.phase == Phase::Connected),
        None => invented::connected(),
    }
}

pub fn chat(server: &ServerKey, thread: &str) -> Option<Chat> {
    let Some(client) = live::client() else {
        return invented::chat(server, thread);
    };
    let server = client.server(server)?;
    let thread = server.chats.threads.get(thread)?;
    Some(chat_of(thread))
}

pub fn project(server: &ServerKey, id: &str) -> Option<Project> {
    let Some(client) = live::client() else {
        return invented::project(server, id);
    };
    let server = client.server(server)?;
    let project = server.chats.projects.get(id)?;
    let defaults = server.config.as_ref().map(|config| {
        let mut chats = server.chats.threads.values();
        let has_chats = chats.any(|chat| chat.project_id.as_str() == id);
        wire::workspace_defaults(config, project, has_chats)
    });
    let mode = defaults.and_then(|defaults| defaults.mode);
    Some(Project {
        folder: project.workspace_root.clone(),
        worktree_by_default: mode == Some(ThreadEnvMode::Worktree),
        asks_file: defaults.is_some() && mode.is_none(),
        from_origin_by_default: defaults.is_none_or(|defaults| defaults.from_origin),
        scratch: server.config.as_ref().is_none_or(|config| {
            let scratch = config.scratch_workspace_root.as_deref();
            scratch.is_some_and(|scratch| same(scratch, &project.workspace_root))
        }),
        tracked: serde_json::to_string(&project.tracked_folders).unwrap_or_default(),
    })
}

/// Every chat of a server, archived ones too.
fn with_used<T>(server: &ServerKey, look: impl FnOnce(Vec<Used<'_>>) -> T) -> T {
    let Some(client) = live::client() else {
        return invented::with_used(server, look);
    };
    match client.server(server) {
        Some(server) => look(
            server
                .chats
                .threads
                .values()
                .map(|chat| wire::used(chat))
                .collect(),
        ),
        None => look(Vec::new()),
    }
}

/// The branch and the path of the worktree of the project that was worked in last.
pub fn previous(
    server: &ServerKey,
    project: &str,
    current: Option<&str>,
) -> Option<(Option<String>, String)> {
    with_used(server, |chats| {
        let used = worktree::previous(chats, project, current)?;
        Some((used.branch.map(Into::into), used.worktree?.to_owned()))
    })
}

/// The folder of every project of a server.
pub fn project_folders(server: &ServerKey) -> Vec<String> {
    match live::client() {
        Some(client) => client.server(server).map_or_else(Vec::new, |server| {
            let projects = server.chats.projects.values();
            projects
                .map(|project| project.workspace_root.clone())
                .collect()
        }),
        None => invented::project_folders(server),
    }
}

/// The worktree nobody uses once this chat is gone.
pub fn left(server: &ServerKey, thread: &str) -> Option<String> {
    let id = chat(server, thread)?.project;
    // The server may be set to do it by itself, and it keeps those with changes.
    let cleans_up = || {
        let server = live::client()?.server(server)?;
        Some(wire::cleans_up(&server.config.as_ref()?.settings, &id))
    };
    if project(server, &id)?.scratch || cleans_up() == Some(true) {
        return None;
    }
    let folders = project_folders(server);
    let folders: Vec<&str> = folders.iter().map(String::as_str).collect();
    with_used(server, |chats| {
        worktree::left(chats, &folders, thread).map(Into::into)
    })
}

/// Where a chat changes files: its own folder, and the other repositories it already changed.
pub fn folders_of(chat: &ChatKey) -> Vec<Folder> {
    let at = At::of(&GitPlace {
        server: chat.server.to_string(),
        thread: Some(chat.thread.to_string()),
        project: None,
        worktree: None,
        folder: None,
    });
    let others = touched(&chat.server, &chat.thread).into_iter();
    let others = others.map(|item| Folder {
        server: chat.server.clone(),
        path: item.folder,
    });
    at.folder.into_iter().chain(others).collect()
}

/// The repositories a chat changed.
pub fn touched(server: &ServerKey, thread: &str) -> Vec<Touched> {
    let Some(client) = live::client() else {
        return invented::touched(server, thread);
    };
    client
        .chat(&ChatKey::new(server.clone(), thread))
        .and_then(|chat| chat.data.as_deref().map(wire::touched))
        .unwrap_or_default()
}

/// Notes where a chat works from now on.
pub async fn move_chat(
    server: ServerKey,
    thread: String,
    branch: Option<String>,
    worktree: Option<String>,
) -> Result<(), String> {
    let Some(before) = chat(&server, &thread) else {
        return Ok(());
    };
    if before.branch == branch && before.worktree == worktree {
        return Ok(());
    }
    if live::client().is_none() {
        invented::move_chat(&server, &thread, branch, worktree);
        return Ok(());
    }
    let key = ChatKey::new(server, thread);
    if before.agent && before.worktree != worktree {
        // An agent's process stays in the folder it was started in. When there is none left to
        // stop the server refuses, and the move goes on.
        let stop = ThreadCommand::Interrupt { run: None };
        let _ = live::command(|client| client.thread_command(key.clone(), stop)).await;
    }
    let command = ThreadCommand::SetWorkspace {
        branch,
        worktree_path: worktree,
    };
    live::command(|client| client.thread_command(key, command)).await?;
    Ok(())
}

/// A place, with what is known about it now.
#[derive(Debug, Clone)]
pub struct At {
    pub server: ServerKey,
    pub thread: Option<String>,
    pub chat: Option<Chat>,
    pub project_id: Option<String>,
    pub project: Option<Project>,
    /// The worktree the chat works in, or a new one would.
    pub worktree: Option<String>,
    /// Where Git runs.
    pub folder: Option<Folder>,
    /// It is another repository than the one the chat works in.
    pub beside: bool,
}

impl At {
    pub fn of(place: &GitPlace) -> Self {
        let server = ServerKey::new(&place.server);
        let chat = place.thread.as_deref().and_then(|id| chat(&server, id));
        let project_id = match &chat {
            Some(chat) => Some(chat.project.clone()),
            None => place.project.clone(),
        };
        let project = project_id.as_deref().and_then(|id| project(&server, id));
        let scratch = project.as_ref().is_some_and(|project| project.scratch);
        let project = project.filter(|_| !scratch);
        let worktree = match &chat {
            Some(chat) => chat.worktree.clone(),
            None => place.worktree.clone(),
        };
        let own = worktree
            .clone()
            .or_else(|| project.as_ref().map(|project| project.folder.clone()));
        let own = own.filter(|_| !scratch);
        let folder = place.folder.clone().or(own).map(|path| Folder {
            server: server.clone(),
            path,
        });
        Self {
            thread: chat.as_ref().and(place.thread.clone()),
            beside: place.folder.is_some(),
            server,
            chat,
            project_id,
            project,
            worktree,
            folder,
        }
    }

    /// Where Git runs, or why nothing can be done there.
    pub fn found(&self) -> Result<Folder, String> {
        self.folder
            .clone()
            .ok_or_else(|| "The folder of this thread is not known yet.".to_owned())
    }

    /// The project's own folder.
    pub fn main(&self) -> Option<Folder> {
        let project = self.project.as_ref()?;
        Some(Folder {
            server: self.server.clone(),
            path: project.folder.clone(),
        })
    }
}
