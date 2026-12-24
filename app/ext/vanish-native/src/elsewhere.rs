//! A project of one server goes to another: a clone of its repository, and the files Git ignores.

use std::cell::RefCell;
use std::collections::HashMap;

use nsh_core::prelude::*;
use vanish_client::adding;
use vanish_client::contracts::{
    Empty, ProjectClonePhase, ProjectListIgnoredFilesInput, ProjectReadFileInput,
    ProjectWriteFileInput, methods,
};
use vanish_client::{Client, FeedEvent, ServerKey};

use crate::live;
use crate::new_project::{NewProjects, clone_folder, connected, runs_windows, start_clone};

/// One of the ways to reach a repository.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ElsewhereAddress {
    /// "SSH" or "HTTPS".
    pub label: String,
    /// The address Git clones from.
    pub address: String,
}

/// What adding a project to another server begins with.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ElsewhereStart {
    /// The name of the project.
    pub name: String,
    /// The server it is on.
    pub server: String,
    /// Its folder there.
    pub folder: String,
    /// The address its folder was cloned from, without a login.
    pub address: String,
    /// The ways to choose from; empty if only `address` is known.
    pub ways: Vec<ElsewhereAddress>,
    /// The folder it gets on the other server.
    pub into: String,
}

/// A file that Git ignores.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ElsewhereFile {
    /// Its path in the project.
    pub path: String,
    /// How large it is.
    pub size: String,
    /// It is too large to go along.
    pub too_large: bool,
    /// Nearly everyone wants it on the other computer.
    pub wanted: bool,
}

/// The files that Git ignores one by one.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ElsewhereFiles {
    pub files: Vec<ElsewhereFile>,
    /// There are more: a search finds them.
    pub more: bool,
}

/// How a project goes to another server.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ElsewhereChoice {
    /// The address to clone from.
    pub address: String,
    /// The folder on the other server.
    pub folder: String,
    /// The paths of the files that go along.
    pub files: Vec<String>,
}

/// Files that wait for their clone.
struct Waiting {
    folder: String,
    below: Option<String>,
    /// Each with its text, or why it could not be read.
    files: Vec<(String, Result<String, String>)>,
}

thread_local! {
    static WAITING: RefCell<HashMap<(ServerKey, String), Waiting>> = RefCell::default();
}

/// Waits until a clone is done. False if its project was taken off the list instead.
async fn cloned(client: &Client, server: &ServerKey, project: &str) -> bool {
    let mut clones =
        client.watch::<methods::SubscribeProjectClones>(server.clone(), &Empty::default());
    while let Some(event) = clones.next().await {
        let FeedEvent::Value(clones) = event else {
            continue;
        };
        let clone = clones
            .iter()
            .find(|clone| clone.project_id.as_str() == project);
        match clone.map(|clone| clone.phase) {
            Some(ProjectClonePhase::Done) => return true,
            // One that failed or was stopped can be started again.
            Some(_) => {}
            None => return false,
        }
    }
    false
}

/// Adds a project of one server to another.
#[module]
pub struct Elsewhere;

#[module]
impl Elsewhere {
    /// What the dialog begins with. Null for a project without a Git remote.
    pub fn start(server: String, project: String, to: String) -> Option<ElsewhereStart> {
        let (_, here) = connected(&ServerKey::new(server)).ok()?;
        let (_, there) = connected(&ServerKey::new(to.clone())).ok()?;
        let project = here.chats.projects.get(project.as_str())?;
        let identity = project.repository_identity.as_ref()?.as_ref()?;
        let origin = identity.origin.as_ref();
        let remote = origin
            .and_then(|origin| origin.remote_url.as_ref())
            .unwrap_or(&identity.locator.remote_url);
        let remote = adding::remote(remote);
        let name = adding::repository(&remote.address)
            .map_or_else(|_| project.title.clone(), |repository| repository.name);
        let labels = ["SSH", "HTTPS"].map(str::to_owned);
        Some(ElsewhereStart {
            name: project.title.clone(),
            server: here.label.clone(),
            folder: project.workspace_root.clone(),
            ways: remote.ways.map_or_else(Vec::new, |ways| {
                let ways = labels.into_iter().zip(ways);
                ways.map(|(label, address)| ElsewhereAddress { label, address })
                    .collect()
            }),
            into: clone_folder(&there, &remote.address, &name, NewProjects::home(to)),
            address: remote.address,
        })
    }

    /// The files of a project that Git ignores one by one, or those whose path has `query` in it.
    /// Folders it ignores as a whole are left out.
    pub async fn files(
        server: String,
        project: String,
        query: String,
    ) -> Result<ElsewhereFiles, String> {
        let server = ServerKey::new(server);
        let (client, snapshot) = connected(&server)?;
        let project = snapshot.chats.projects.get(project.as_str());
        let project = project.ok_or("The project is no longer there.")?;
        let query = query.trim();
        let input = ProjectListIgnoredFilesInput {
            cwd: project.workspace_root.clone(),
            query: (!query.is_empty()).then(|| query.to_owned()),
        };
        let found = client
            .call::<methods::ProjectsListIgnoredFiles>(server, &input)
            .await
            .map_err(|error| error.to_string())?;
        let files = found.files.into_iter().map(|file| {
            let size = adding::file_size(file.byte_length);
            ElsewhereFile {
                too_large: size.is_err(),
                size: size.unwrap_or_else(|too_large| too_large),
                wanted: adding::is_wanted_elsewhere(&file.path),
                path: file.path,
            }
        });
        Ok(ElsewhereFiles {
            files: files.collect(),
            more: found.truncated,
        })
    }

    /// Reads the files, starts the clone and gives the id of its project. `bring_files` then
    /// writes the files.
    pub async fn clone_to(
        server: String,
        project: String,
        to: String,
        choice: ElsewhereChoice,
    ) -> Result<String, String> {
        let (server, to) = (ServerKey::new(server), ServerKey::new(to));
        let (client, here) = connected(&server)?;
        let (_, there) = connected(&to)?;
        let project = here.chats.projects.get(project.as_str());
        let project = project.ok_or("The project is no longer there.")?;
        if choice.folder.trim().is_empty() {
            return Err("Choose a folder on the other computer.".to_owned());
        }
        let folder = adding::folder(&choice.folder, runs_windows(&there))?;

        // All are asked for at once, before the clone starts: what goes along is what was there
        // when the user asked.
        let asked: Vec<_> = choice
            .files
            .into_iter()
            .map(|path| {
                let input = ProjectReadFileInput {
                    cwd: project.workspace_root.clone(),
                    relative_path: path.clone(),
                    allow_missing: None,
                };
                let read = client.call::<methods::ProjectsReadFile>(server.clone(), &input);
                (path, read)
            })
            .collect();
        let mut files = Vec::with_capacity(asked.len());
        for (path, read) in asked {
            let text = match read.await {
                Ok(file) if file.truncated => Err("Too large to copy.".to_owned()),
                // The server leaves the mark at the beginning of a UTF-8 file out of the text.
                Ok(file) if file.byte_length == file.contents.len() as u64 + 3 => {
                    Ok(format!("\u{feff}{}", file.contents))
                }
                Ok(file) => Ok(file.contents),
                Err(error) => Err(error.to_string()),
            };
            files.push((path, text));
        }

        let identity = project.repository_identity.as_ref();
        let root = identity
            .and_then(Option::as_ref)
            .and_then(|identity| identity.root_path.as_ref());
        let below = root.and_then(|root| adding::below(root, &project.workspace_root));
        let started = start_clone(
            to.clone(),
            &project.title,
            &choice.address,
            &folder,
            below.clone(),
        )
        .await?;
        let id = started.project_id.to_string();
        if !files.is_empty() {
            let waiting = Waiting {
                folder: started.cwd,
                below,
                files,
            };
            WAITING.with_borrow_mut(|all| all.insert((to, id.clone()), waiting));
        }
        Ok(id)
    }

    /// Writes the files of `clone_to` as soon as the clone is done, and gives those that are not
    /// there with the reason.
    pub async fn bring_files(server: String, project: String) -> Result<Vec<String>, String> {
        let key = (ServerKey::new(server), project);
        let Some(waiting) = WAITING.with_borrow_mut(|all| all.remove(&key)) else {
            return Ok(Vec::new());
        };
        let client = live::client().ok_or("Not connected to a server.")?;
        let (server, project) = key;
        if !cloned(&client, &server, &project).await {
            return Ok(Vec::new());
        }
        let mut missing = Vec::new();
        for (path, text) in waiting.files {
            let relative_path = match &waiting.below {
                Some(below) => format!("{below}/{path}"),
                None => path.clone(),
            };
            let written = match text {
                Ok(contents) => {
                    let input = ProjectWriteFileInput {
                        cwd: waiting.folder.clone(),
                        relative_path,
                        contents,
                        if_revisions: None,
                    };
                    let write = client.call::<methods::ProjectsWriteFile>(server.clone(), &input);
                    write.await.map(drop).map_err(|error| error.to_string())
                }
                Err(error) => Err(error),
            };
            if let Err(error) = written {
                missing.push(format!("{path}: {error}"));
            }
        }
        Ok(missing)
    }
}
