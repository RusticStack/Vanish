//! Where a thread works: moving it to another project or folder, and turning its folder into a
//! project (`ThreadWorkspaceService.ts`).

use std::io;
use std::sync::Arc;

use tokio::runtime::Handle;
use tokio::task::JoinError;
use uuid::Uuid;
use vanish_contracts::{
    CommandId, OrchestrationV2AppThread, OrchestrationV2ThreadHandoff as Handoff,
    ProjectCreateFromThreadInput, ProjectCreateFromThreadResult, ProjectCreateNewInput,
    ProjectCreateNewResult, ProjectEnsureScratchResult, ProjectId, ThreadId,
    ThreadWorkspaceDestination as Destination, ThreadsMoveWorkspaceInput,
    ThreadsMoveWorkspaceOutput,
};
use vanish_core::decide::thread_state::is_subagent_lineage;
use vanish_core::model::{Command, Error, ProjectRecord, ServerCommand};
use vanish_core::store::reads;
use vanish_workspace::git::Git;
use vanish_workspace::managed::{ManagedError, ManagedFolders};
use vanish_workspace::paths;

use crate::error::{ProjectError, WorkspaceError};
use crate::managed::ManagedProjects;
use crate::projects::{Projects, command_id, new_project, project_change, to_the_end};
use crate::rows;

type Result<T, E = WorkspaceError> = std::result::Result<T, E>;

/// Clones of this value are the same service.
#[derive(Clone)]
pub struct Workspaces {
    projects: Projects,
    folders: Arc<ManagedFolders>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Blocker {
    UnfinishedWork,
    CheckpointCapture,
}

impl From<JoinError> for WorkspaceError {
    fn from(error: JoinError) -> Self {
        Self::caused("Could not finish the move.", error)
    }
}

fn unreadable<E: std::fmt::Display>(reason: impl Into<String>) -> impl FnOnce(E) -> WorkspaceError {
    move |error| WorkspaceError::caused(reason, error)
}

/// A refusal is written for the user; a failure underneath is not.
fn refused(fallback: &'static str) -> impl FnOnce(Error) -> WorkspaceError {
    move |error| match error {
        Error::Dispatch {
            cause: Some(reason),
            ..
        } => WorkspaceError::new(reason),
        error => WorkspaceError::caused(fallback, error),
    }
}

fn random_command(prefix: &str) -> Result<CommandId> {
    command_id(format!("{prefix}:{}", Uuid::new_v4()))
        .map_err(unreadable("Could not finish the move."))
}

fn real_or(path: &str) -> String {
    paths::real_path(path).unwrap_or_else(|_| path.to_owned())
}

async fn blocking<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> Result<T> {
    Ok(tokio::task::spawn_blocking(work).await?)
}

impl Workspaces {
    /// `git` runs the commands behind the folders the server makes itself, which lie in
    /// `base_dir`, the data folder.
    #[must_use]
    pub fn new(projects: Projects, git: Arc<dyn Git>, base_dir: String, runtime: Handle) -> Self {
        let host = Arc::new(ManagedProjects {
            projects: projects.clone(),
            runtime,
        });
        Self {
            projects,
            folders: Arc::new(ManagedFolders::new(git, host, base_dir)),
        }
    }

    /// The folders the server makes itself. Everything on them blocks.
    #[must_use]
    pub fn folders(&self) -> &Arc<ManagedFolders> {
        &self.folders
    }

    /// The project of threads without a project, made when it is first needed.
    ///
    /// # Errors
    /// When such threads are not allowed here, or the folder or project cannot be made.
    pub async fn ensure_scratch(&self) -> Result<ProjectEnsureScratchResult, ManagedError> {
        let folders = Arc::clone(&self.folders);
        let made = tokio::task::spawn_blocking(move || folders.ensure_scratch_project()).await;
        let project_id = made.map_err(|error| ManagedError::ScratchProject {
            cause: error.to_string(),
        })??;
        Ok(ProjectEnsureScratchResult { project_id })
    }

    /// A new folder with a Git repository, and its project.
    ///
    /// # Errors
    /// When the folder or the project cannot be made. A folder no project owns is removed again.
    pub async fn create_new(
        &self,
        input: ProjectCreateNewInput,
    ) -> Result<ProjectCreateNewResult, ManagedError> {
        let folders = Arc::clone(&self.folders);
        let made =
            tokio::task::spawn_blocking(move || folders.create_named_project(&input.name, None));
        let made = made.await.map_err(|error| ManagedError::NamedProject {
            cause: error.to_string(),
        })??;
        Ok(ProjectCreateNewResult {
            project_id: made.project_id,
            workspace_root: made.workspace_root,
            commit_error: made.commit_error,
        })
    }

    /// Moves a thread to another project or folder. Files are left where they are.
    ///
    /// # Errors
    /// Why it cannot move, written for the user.
    pub async fn move_workspace(
        &self,
        input: ThreadsMoveWorkspaceInput,
    ) -> Result<ThreadsMoveWorkspaceOutput> {
        let this = self.clone();
        to_the_end(async move {
            let _thread = this.projects.0.threads.lock(input.thread_id.as_str()).await;
            this.move_now(input).await
        })
        .await
    }

    async fn move_now(
        &self,
        input: ThreadsMoveWorkspaceInput,
    ) -> Result<ThreadsMoveWorkspaceOutput> {
        let thread = self
            .thread(&input.thread_id)
            .await?
            .filter(|thread| thread.deleted_at.is_none() && thread.archived_at.is_none())
            .ok_or_else(|| WorkspaceError::new("Thread is unavailable."))?;
        let handed_off = matches!(
            thread.handoff,
            Some(Handoff::Pending(_) | Handoff::Departing(_) | Handoff::Departed(_))
        );
        if handed_off || is_subagent_lineage(&thread.lineage) {
            return Err(WorkspaceError::new("This thread cannot change workspace."));
        }
        if thread.lineage.side_chat == Some(true)
            && matches!(
                input.target,
                Destination::Project(_) | Destination::Scratch(_)
            )
        {
            return Err(WorkspaceError::new("Side chats cannot change projects."));
        }
        let blocker = self.blocker(&thread.id, false).await;
        match blocker.map_err(unreadable("Could not read the thread's activity."))? {
            Some(Blocker::UnfinishedWork) => {
                return Err(WorkspaceError::new(
                    "Finish or stop the thread's current work before moving it.",
                ));
            }
            Some(Blocker::CheckpointCapture) => {
                return Err(WorkspaceError::new(
                    "This thread is still saving a checkpoint. Try again after it finishes.",
                ));
            }
            None => {}
        }
        let project_id = match &input.target {
            Destination::Project(target) => target.project_id.clone(),
            Destination::Scratch(_) => {
                self.ensure_scratch()
                    .await
                    .map_err(unreadable("Could not open No project."))?
                    .project_id
            }
            _ => thread.project_id.clone(),
        };
        let project = self
            .projects
            .record(&project_id)
            .await
            .map_err(unreadable("Could not read the project."))?
            .filter(|project| project.archived_at.is_none())
            .ok_or_else(|| WorkspaceError::new("The destination project is unavailable."))?;
        let is_scratch = self.is_scratch(&project_id).await?;
        let worktree = match &input.target {
            Destination::ProjectDirectory(target) => {
                let folder = self.absolute(&target.path)?;
                if is_scratch || thread.worktree_path.is_some() {
                    return Err(WorkspaceError::new(
                        "This thread does not use the project directory.",
                    ));
                }
                return self.move_project(&thread.id, project, folder).await;
            }
            Destination::Directory(target) => {
                let folder = self.absolute(&target.path)?;
                let real = blocking({
                    let folder = folder.clone();
                    move || paths::real_path(&folder)
                })
                .await?;
                Some(real.map_err(unreadable(format!(
                    "The destination directory is unavailable: {folder}"
                )))?)
            }
            _ if is_scratch => Some(self.scratch_folder(&thread, &project_id).await?),
            _ => None,
        };
        let command = ServerCommand::ThreadWorkspaceMove {
            command_id: random_command("thread-workspace-move")?,
            thread_id: thread.id.clone(),
            project_id: project_id.clone(),
            worktree_path: worktree.clone(),
            expected_project_id: thread.project_id,
            expected_worktree_path: thread.worktree_path,
        };
        self.dispatch(command)
            .await
            .map_err(refused("Could not change the thread's workspace."))?;
        self.move_tasks(&[thread.id], &project_id)
            .await
            .map_err(unreadable(
                "The thread moved, but its scheduled tasks could not be updated. Retry the move.",
            ))?;
        Ok(ThreadsMoveWorkspaceOutput {
            project_id,
            cwd: worktree.unwrap_or(project.workspace_root),
        })
    }

    /// Gives a project whose folder is gone another one, for every thread in it.
    async fn move_project(
        &self,
        asking: &ThreadId,
        project: ProjectRecord,
        folder: String,
    ) -> Result<ThreadsMoveWorkspaceOutput> {
        let id = project.project_id;
        let threads = self
            .store()
            .read({
                let id = id.clone();
                move |conn| rows::threads_of(conn, &id)
            })
            .await
            .map_err(unreadable("Could not read the project's threads."))?;
        let rooted: Vec<_> = threads
            .into_iter()
            .filter(|thread| thread.worktree.is_none() && !is_subagent_lineage(&thread.lineage))
            .collect();
        for thread in rooted.iter().filter(|thread| thread.id != *asking) {
            // A capture can still read the project's folders after its thread is archived.
            let blocker = self
                .blocker(&thread.id, thread.archived)
                .await
                .map_err(unreadable(format!("Could not read \"{}\".", thread.title)))?;
            let reason = match blocker {
                None => continue,
                Some(Blocker::UnfinishedWork) => {
                    "is still working in this project. Finish or stop it first."
                }
                Some(Blocker::CheckpointCapture) => {
                    "is still saving a checkpoint. Try again after it finishes."
                }
            };
            return Err(WorkspaceError::new(format!(
                "\"{}\" {reason}",
                thread.title
            )));
        }
        let mut change = project_change(random_command("repair-project-directory")?, id.clone());
        change.workspace_root = Some(folder);
        let repaired = self
            .projects
            .update_from(change, Some(project.workspace_root))
            .await
            .map_err(|error| match error {
                ProjectError::Invalid { detail, .. } => WorkspaceError::new(detail),
                error => WorkspaceError::caused("Could not change the project folder.", error),
            })?;
        for thread in rooted.into_iter().filter(|thread| !thread.archived) {
            // Closes the provider session, which still has the old folder.
            let command = ServerCommand::ThreadWorkspaceMove {
                command_id: random_command("repair-project-directory-session")?,
                thread_id: thread.id.clone(),
                project_id: id.clone(),
                worktree_path: None,
                expected_project_id: id.clone(),
                expected_worktree_path: None,
            };
            if let Err(error) = self.dispatch(command).await {
                tracing::warn!(thread = %thread.id, %error, "a moved project's session stays open");
            }
        }
        Ok(ThreadsMoveWorkspaceOutput {
            project_id: id,
            cwd: repaired.workspace_root,
        })
    }

    /// The folder a thread gets in No project: its own when it has one there already.
    async fn scratch_folder(
        &self,
        thread: &OrchestrationV2AppThread,
        project_id: &ProjectId,
    ) -> Result<String> {
        const FAILED: &str = "Could not create a No project folder.";
        if let Some(own) = thread
            .worktree_path
            .clone()
            .filter(|_| thread.project_id == *project_id)
        {
            let found = blocking({
                let own = own.clone();
                move || std::fs::metadata(&own)
            });
            match found.await? {
                Ok(info) if info.is_dir() => return Ok(own),
                Ok(_) => {}
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => {
                    return Err(WorkspaceError::caused(
                        format!("Could not check the thread's folder: {own}"),
                        error,
                    ));
                }
            }
        }
        let folder = blocking({
            let folders = Arc::clone(&self.folders);
            let (project, id, title) =
                (project_id.clone(), thread.id.clone(), thread.title.clone());
            move || folders.folder_for_thread(&project, &id, &title)
        });
        folder
            .await?
            .map_err(unreadable(FAILED))?
            .ok_or_else(|| WorkspaceError::new(FAILED))
    }

    /// Turns the folder of a thread without a project into a project, in place, and moves the
    /// other threads in that folder with it, except side chats. Running it again finishes one
    /// that stopped halfway.
    ///
    /// # Errors
    /// Why it cannot, written for the user.
    pub async fn promote(
        &self,
        input: ProjectCreateFromThreadInput,
    ) -> Result<ProjectCreateFromThreadResult> {
        let this = self.clone();
        to_the_end(async move { this.promote_now(input.thread_id).await }).await
    }

    async fn promote_now(&self, thread_id: ThreadId) -> Result<ProjectCreateFromThreadResult> {
        let thread = self
            .thread(&thread_id)
            .await?
            .filter(|thread| thread.deleted_at.is_none())
            .ok_or_else(|| WorkspaceError::new("Thread not found."))?;
        if thread.lineage.side_chat == Some(true) {
            return Err(WorkspaceError::new("Side chats cannot change projects."));
        }
        let project = self
            .projects
            .record(&thread.project_id)
            .await
            .map_err(unreadable("Could not read the thread's project."))?;
        let project_root = project.map(|project| project.workspace_root);
        let folder = thread
            .worktree_path
            .clone()
            .or_else(|| project_root.clone());
        let is_scratch = self.is_scratch(&thread.project_id).await?;
        // A thread already rooted at its folder is a promotion that stopped halfway.
        let promoted = !is_scratch && folder.is_some() && project_root == folder;
        let own_folder = folder.filter(|_| is_scratch || promoted);
        let folder = blocking({
            let folders = Arc::clone(&self.folders);
            move || {
                let folder = own_folder?;
                let scratch = folders.scratch_root()?;
                (real_or(&paths::parent(&folder)) == real_or(&scratch)).then_some(folder)
            }
        })
        .await?
        .ok_or_else(|| {
            WorkspaceError::new(
                "Only a No project thread with its own folder can become a project.",
            )
        })?;

        let in_folder = self
            .store()
            .read({
                let folder = folder.clone();
                move |conn| rows::threads_in(conn, &folder)
            })
            .await
            .map_err(unreadable("Could not read the threads in this folder."))?;
        let mut moving = Vec::new();
        if is_scratch {
            moving.push((thread.id.clone(), thread.title.clone()));
        }
        for other in in_folder {
            if other.id != thread.id
                && other.lineage.side_chat != Some(true)
                && self.is_scratch(&other.project_id).await?
            {
                moving.push((other.id, other.title));
            }
        }
        for (id, title) in &moving {
            let unfinished = self
                .store()
                .read({
                    let id = id.clone();
                    move |conn| rows::has_unfinished_work(conn, &id)
                })
                .await
                .map_err(unreadable(format!("Could not read \"{title}\".")))?;
            if unfinished {
                return Err(WorkspaceError::new(format!(
                    "\"{title}\" is still working. Finish or stop it first."
                )));
            }
        }

        let project_id = self
            .project_for(&thread.title, folder)
            .await
            .map_err(unreadable("Could not create the project."))?;
        let ids: Vec<ThreadId> = moving.iter().map(|(id, _)| id.clone()).collect();
        self.move_tasks(&ids, &project_id)
            .await
            .map_err(unreadable("Could not move the thread's scheduled tasks."))?;
        for (thread_id, title) in moving {
            self.dispatch(ServerCommand::ThreadProjectAdoptFolder {
                command_id: random_command("scratch-promotion")?,
                thread_id,
                project_id: project_id.clone(),
            })
            .await
            .map_err(unreadable(format!(
                "Could not move \"{title}\". Try again."
            )))?;
        }
        Ok(ProjectCreateFromThreadResult { project_id })
    }

    /// The project that owns `folder`: a second try finds the one the first made.
    async fn project_for(&self, title: &str, folder: String) -> Result<ProjectId, ProjectError> {
        let id = Uuid::new_v4().to_string();
        let command_id = command_id(format!("scratch-promotion-project:{id}"))?;
        let id = ProjectId::new(id).map_err(|error| {
            ProjectError::failed(crate::error::Operation::Dispatch, None, error)
        })?;
        let project = new_project(command_id, id, title.to_owned(), folder);
        match self.projects.bootstrap(project).await {
            Ok((project, _)) => Ok(project.id),
            Err(ProjectError::Conflict {
                conflicting_project_id,
                ..
            }) => Ok(conflicting_project_id),
            Err(error) => Err(error),
        }
    }

    fn store(&self) -> &vanish_core::store::Store {
        &self.projects.deps().store
    }

    async fn thread(&self, id: &ThreadId) -> Result<Option<OrchestrationV2AppThread>> {
        let id = id.clone();
        self.store()
            .read(move |conn| reads::thread(conn, &id))
            .await
            .map_err(unreadable("Could not read the thread."))
    }

    async fn is_scratch(&self, project: &ProjectId) -> Result<bool> {
        let (folders, project) = (Arc::clone(&self.folders), project.clone());
        blocking(move || folders.is_scratch_project(&project)).await
    }

    fn absolute(&self, path: &str) -> Result<String> {
        let path = paths::expand_home(path, &self.projects.deps().home);
        if paths::is_absolute(&path) {
            Ok(path)
        } else {
            Err(WorkspaceError::new(
                "Enter an absolute path on the thread's machine.",
            ))
        }
    }

    /// What still needs the thread's folder as it is. Of an archived thread only a capture can.
    async fn blocker(&self, thread: &ThreadId, archived: bool) -> Result<Option<Blocker>, Error> {
        if !archived && self.projects.deps().host.workspace_is_held(thread) {
            return Ok(Some(Blocker::UnfinishedWork));
        }
        let thread = thread.clone();
        self.store()
            .read(move |conn| {
                if !archived && rows::has_unfinished_work(conn, &thread)? {
                    return Ok(Some(Blocker::UnfinishedWork));
                }
                Ok(reads::has_unsettled_checkpoint_capture(conn, &thread)?
                    .then_some(Blocker::CheckpointCapture))
            })
            .await
    }

    async fn dispatch(&self, command: ServerCommand) -> Result<(), Error> {
        let commands = &self.projects.deps().commands;
        commands.dispatch(Command::from(command)).await.map(|_| ())
    }

    async fn move_tasks(&self, threads: &[ThreadId], project: &ProjectId) -> Result<(), String> {
        let host = &self.projects.deps().host;
        host.move_thread_tasks(threads, project).await
    }
}
