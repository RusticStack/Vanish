//! Creating, changing, finding and deleting projects.

use std::collections::HashSet;
use std::fmt;
use std::io;
use std::sync::{Arc, Mutex};

use tokio::task::JoinError;
use vanish_contracts::{
    CommandId, OrchestrationV2Command, OrchestrationV2CommandThreadDelete, Project,
    ProjectAddedFoldersItem, ProjectId, ProjectMutationProjectCreate, ProjectMutationProjectDelete,
    ProjectMutationProjectUpdate, ProjectTrackedFolder, ReceivedProjectIcon,
};
use vanish_core::decide::thread_state::is_listed_lineage;
use vanish_core::model::{Command, Error, ProjectCommand, ProjectRecord};
use vanish_core::store::{Store, reads};
use vanish_db::rusqlite::Connection;
use vanish_git::Git;
use vanish_workspace::{paths, root};

use crate::error::{Operation, ProjectError, refusal};
use crate::host::{Commands, Host, ProjectSettings};
use crate::locks::KeyedLocks;
use crate::settings::{self, Defaults};
use crate::sync::Synced;
use crate::{container, rows, tracked};

pub struct Deps {
    pub store: Store,
    pub commands: Arc<dyn Commands>,
    pub settings: Arc<dyn ProjectSettings>,
    pub host: Arc<dyn Host>,
    pub git: Git,
    /// The user's home folder, for `~` in paths.
    pub home: String,
}

pub(crate) struct Inner {
    pub(crate) deps: Deps,
    /// One change of a project at a time: what a change is checked against stays true until it is
    /// stored.
    changes: KeyedLocks,
    /// One move or deletion of a thread at a time.
    pub(crate) threads: KeyedLocks,
    pub(crate) synced: Mutex<Synced>,
    /// Folders are scanned one at a time.
    pub(crate) scan: tokio::sync::Mutex<()>,
}

/// Clones of this value are the same service.
///
/// Every method that changes something runs to its end once called, also when the caller goes
/// away.
#[derive(Clone)]
pub struct Projects(pub(crate) Arc<Inner>);

/// A `project.create` with nothing but what it needs.
#[must_use]
pub fn new_project(
    command_id: CommandId,
    project_id: ProjectId,
    title: String,
    workspace_root: String,
) -> ProjectMutationProjectCreate {
    ProjectMutationProjectCreate {
        r#type: Default::default(),
        command_id,
        project_id,
        title,
        workspace_root,
        create_workspace_root_if_missing: None,
        default_model_selection: None,
        scripts: None,
        tracked_folders: None,
    }
}

/// A `project.update` that changes nothing yet.
#[must_use]
pub fn project_change(
    command_id: CommandId,
    project_id: ProjectId,
) -> ProjectMutationProjectUpdate {
    ProjectMutationProjectUpdate {
        r#type: Default::default(),
        command_id,
        project_id,
        title: None,
        workspace_root: None,
        default_model_selection: None,
        auto_pull: None,
        project_icon: None,
        favicon_path: None,
        default_thread_env_mode: None,
        scripts: None,
        tracked_folders: None,
        pinned: None,
        archived: None,
        track_folders: None,
        untrack_folders: None,
    }
}

/// The command of `change`, with the folders it comes down to.
pub(crate) fn meta_update(
    change: ProjectMutationProjectUpdate,
    workspace_root: Option<String>,
    tracked_folders: Option<Vec<ProjectTrackedFolder>>,
) -> ProjectCommand {
    ProjectCommand::MetaUpdate {
        command_id: change.command_id,
        project_id: change.project_id,
        title: change.title,
        workspace_root,
        default_model_selection: change.default_model_selection,
        default_thread_env_mode: change.default_thread_env_mode,
        auto_pull: change.auto_pull,
        favicon_path: change.favicon_path,
        project_icon: change.project_icon,
        scripts: change.scripts,
        tracked_folders,
        pinned: change.pinned,
        archived: change.archived,
    }
}

pub(crate) fn command_id(text: String) -> Result<CommandId, ProjectError> {
    CommandId::new(text).map_err(|error| ProjectError::failed(Operation::Dispatch, None, error))
}

/// Runs `work` to its end even when the caller stops waiting.
pub(crate) async fn to_the_end<T, E>(
    work: impl Future<Output = Result<T, E>> + Send + 'static,
) -> Result<T, E>
where
    T: Send + 'static,
    E: From<JoinError> + Send + 'static,
{
    tokio::spawn(work).await?
}

pub(crate) async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> T + Send + 'static,
) -> Result<T, ProjectError> {
    Ok(tokio::task::spawn_blocking(work).await?)
}

/// What a project command is decided from, read under the project's lock.
pub(crate) struct Current {
    pub(crate) project: Option<ProjectRecord>,
    /// The command id was used before: its receipt is the answer.
    repeated: bool,
}

fn added(folders: Vec<ProjectAddedFoldersItem>) -> impl Iterator<Item = ProjectTrackedFolder> {
    folders.into_iter().map(|folder| ProjectTrackedFolder {
        path: folder.path,
        name: folder.name,
        discovered: None,
    })
}

/// Git for Windows does not trust an index written inside the distribution and rereads every file
/// across the share, so its status runs into the timeout. Checked before anything touches it.
fn is_wsl_share(path: &str) -> bool {
    if !cfg!(windows) {
        return false;
    }
    let path = path.trim().replace('/', r"\").to_ascii_lowercase();
    let Some(share) = path.strip_prefix(r"\\") else {
        return false;
    };
    let share = [r"?\unc\", r".\unc\"]
        .iter()
        .find_map(|prefix| share.strip_prefix(prefix))
        .unwrap_or(share);
    share.starts_with(r"wsl.localhost\") || share.starts_with(r"wsl$\")
}

impl Projects {
    #[must_use]
    pub fn new(deps: Deps) -> Self {
        Self(Arc::new(Inner {
            deps,
            changes: KeyedLocks::default(),
            threads: KeyedLocks::default(),
            synced: Mutex::default(),
            scan: tokio::sync::Mutex::default(),
        }))
    }

    pub(crate) fn deps(&self) -> &Deps {
        &self.0.deps
    }

    /// Adds a project. A command that was accepted before answers with the project as it is now.
    ///
    /// # Errors
    /// When the folder is missing, belongs to another project or cannot be one, or a tracked
    /// folder breaks a rule.
    pub async fn create(
        &self,
        input: ProjectMutationProjectCreate,
    ) -> Result<Project, ProjectError> {
        let this = self.clone();
        to_the_end(async move { this.create_now(input).await }).await
    }

    async fn create_now(
        &self,
        input: ProjectMutationProjectCreate,
    ) -> Result<Project, ProjectError> {
        let id = input.project_id;
        let create = input.create_workspace_root_if_missing == Some(true);
        let root = self.usable_root(&id, input.workspace_root, create).await?;
        let folders = added(input.tracked_folders.unwrap_or_default()).collect();
        let tracked = blocking({
            let (root, home) = (root.clone(), self.deps().home.clone());
            move || tracked::checked(&root, &home, folders, &[])
        })
        .await?
        .map_err(|detail| ProjectError::invalid(&id, detail))?;

        let mut defaults = Defaults::default();
        let kept = [
            input
                .scripts
                .as_ref()
                .map(|scripts| defaults.set("defaultProjectScripts", Some(scripts))),
            input
                .default_model_selection
                .as_ref()
                .map(|model| defaults.set("defaultModelSelection", model.as_ref())),
        ];
        check_settings(&id, kept)?;
        let command = ProjectCommand::Create {
            command_id: input.command_id.clone(),
            project_id: id.clone(),
            title: input.title,
            workspace_root: root.clone(),
            default_model_selection: input.default_model_selection,
            scripts: input.scripts,
            tracked_folders: Some(tracked),
        };
        let project_id = id.clone();
        self.commit(&id, &input.command_id, defaults, move |current| {
            // The dispatcher reads active projects only and would bring a deleted one back.
            if !current.repeated && current.project.is_some_and(|row| row.deleted_at.is_some()) {
                return Err(ProjectError::invalid(
                    &project_id,
                    format!("Project '{project_id}' already exists and cannot be created twice."),
                ));
            }
            Ok(Some(command))
        })
        .await?;
        self.deps().host.forget(&[&root]);
        self.committed(&id).await
    }

    /// The project at the folder, made if there is none. `true` when it was made.
    ///
    /// # Errors
    /// As [`create`](Self::create). Another project that takes the folder in the meantime is a
    /// [`ProjectError::Conflict`].
    pub async fn bootstrap(
        &self,
        input: ProjectMutationProjectCreate,
    ) -> Result<(Project, bool), ProjectError> {
        match self.get_by_workspace_root(&input.workspace_root).await? {
            Some(project) => Ok((project, false)),
            None => Ok((self.create(input).await?, true)),
        }
    }

    /// Changes a project. An absent field stays as it is.
    ///
    /// # Errors
    /// As [`create`](Self::create), or when there is no such project.
    pub async fn update(
        &self,
        input: ProjectMutationProjectUpdate,
    ) -> Result<Project, ProjectError> {
        self.update_from(input, None).await
    }

    /// `missing_root` is the folder the project must still have, and that must still be gone.
    pub(crate) async fn update_from(
        &self,
        input: ProjectMutationProjectUpdate,
        missing_root: Option<String>,
    ) -> Result<Project, ProjectError> {
        let this = self.clone();
        to_the_end(async move { this.update_now(input, missing_root).await }).await
    }

    async fn update_now(
        &self,
        mut input: ProjectMutationProjectUpdate,
        missing_root: Option<String>,
    ) -> Result<Project, ProjectError> {
        let id = input.project_id.clone();
        let previous = self
            .record(&id)
            .await?
            .ok_or_else(|| ProjectError::NotFound {
                project_id: id.clone(),
            })?
            .workspace_root;
        let root = match input.workspace_root.take() {
            Some(root) if root != previous => {
                let root = self.normalized(Some(&id), root, false).await?;
                if root != previous {
                    self.reject_container(&id, &root).await?;
                }
                root
            }
            _ => previous.clone(),
        };

        let mut defaults = Defaults::default();
        let kept = [
            input
                .scripts
                .as_ref()
                .map(|scripts| defaults.set("defaultProjectScripts", Some(scripts))),
            input
                .default_model_selection
                .as_ref()
                .map(|model| defaults.set("defaultModelSelection", model.as_ref())),
            input
                .default_thread_env_mode
                .as_ref()
                .map(|mode| defaults.set("defaultThreadEnvMode", mode.as_ref())),
            input
                .auto_pull
                .as_ref()
                .map(|pull| defaults.set("defaultAutoPull", Some(pull))),
        ];
        check_settings(&id, kept)?;
        let icon_changes = input.favicon_path.is_some();
        let new_root = (root != previous).then(|| root.clone());
        let command_id = input.command_id.clone();
        let folders = FolderChange {
            home: self.deps().home.clone(),
            new_root: new_root.clone(),
            missing_root,
            tracked: input.tracked_folders.take(),
            track: input.track_folders.take().unwrap_or_default(),
            untrack: input.untrack_folders.take().unwrap_or_default(),
        };
        self.commit(&id, &command_id, defaults, move |current| {
            let tracked = match current.project.filter(|row| row.deleted_at.is_none()) {
                Some(project) => folders.tracked(&project)?,
                None => None,
            };
            Ok(Some(meta_update(input, new_root, tracked)))
        })
        .await?;
        if root != previous || icon_changes {
            self.deps().host.forget(&[&previous, &root]);
        }
        self.committed(&id).await
    }

    /// Settles a freshly cloned project on its folder: `subdirectory` when the checkout has it,
    /// the checkout itself otherwise.
    ///
    /// # Errors
    /// As [`update`](Self::update).
    pub async fn finish_clone(
        &self,
        project_id: ProjectId,
        checkout: String,
        subdirectory: Option<String>,
    ) -> Result<Project, ProjectError> {
        let root = blocking(move || {
            subdirectory
                .map(|subdirectory| paths::join(&checkout, &subdirectory))
                .filter(|nested| {
                    paths::is_within(&checkout, nested) && tracked::is_directory(nested)
                })
                .unwrap_or(checkout)
        })
        .await?;
        // The folder was empty when the project was created, so what is known about it is not
        // true any more.
        self.deps().host.forget(&[&root]);
        let mut change = project_change(
            command_id(format!("project-clone-done:{project_id}"))?,
            project_id,
        );
        change.workspace_root = Some(root);
        self.update(change).await
    }

    /// Deletes a project after its threads. When that stops halfway the project stays, and the
    /// same command goes on where it stopped.
    ///
    /// # Errors
    /// When there is no such project, it has threads and `force` is not set, or it got threads
    /// since the client's snapshot that the client does not name.
    pub async fn delete(
        &self,
        input: ProjectMutationProjectDelete,
    ) -> Result<Project, ProjectError> {
        let this = self.clone();
        to_the_end(async move { this.delete_now(input).await }).await
    }

    async fn delete_now(
        &self,
        input: ProjectMutationProjectDelete,
    ) -> Result<Project, ProjectError> {
        let id = input.project_id.clone();
        // A deleted one too: a repeated command gets its receipt, another one is refused.
        let stored = self
            .read(Operation::ReadProject, Some(&id), {
                let id = id.clone();
                move |conn| rows::project(conn, &id)
            })
            .await?
            .ok_or_else(|| ProjectError::NotFound {
                project_id: id.clone(),
            })?;
        let first = stored.deleted_at.is_none();
        let command = ProjectCommand::Delete {
            command_id: input.command_id.clone(),
            project_id: id.clone(),
        };
        let command_id = input.command_id.clone();
        if first {
            self.delete_threads(input).await?;
        }
        self.commit(&id, &command_id, Defaults::default(), move |_| {
            Ok(Some(command))
        })
        .await?;
        if first {
            let cleared = blocking({
                let (settings, id) = (Arc::clone(&self.deps().settings), id.clone());
                move || settings::clear(settings.as_ref(), &id)
            });
            if let Err(error) = cleared.await? {
                tracing::warn!(project = %id, %error, "a deleted project's settings stay");
            }
        }
        self.deps().host.forget(&[&stored.workspace_root]);
        self.committed(&id).await
    }

    async fn delete_threads(
        &self,
        input: ProjectMutationProjectDelete,
    ) -> Result<(), ProjectError> {
        let id = input.project_id;
        let confirmed = input.expected_thread_ids.zip(input.snapshot_sequence);
        // Newest first: a source deleted while its fork lives keeps the pages that fork shows.
        let (threads, unconfirmed) = self
            .read(Operation::ListThreads, Some(&id), {
                let id = id.clone();
                move |conn| {
                    let threads = rows::threads_of(conn, &id)?;
                    let mut unconfirmed = false;
                    if let Some((expected, snapshot)) = confirmed {
                        let expected: HashSet<_> = expected.into_iter().collect();
                        for thread in &threads {
                            // Clients neither hold nor count subagents and side chats.
                            if !thread.archived
                                && !expected.contains(&thread.id)
                                && is_listed_lineage(&thread.lineage)
                                && reads::latest_sequence(conn, Some(&thread.id))? > snapshot
                            {
                                unconfirmed = true;
                                break;
                            }
                        }
                    }
                    let threads: Vec<_> = threads.into_iter().map(|thread| thread.id).collect();
                    Ok((threads, unconfirmed))
                }
            })
            .await?;
        if !threads.is_empty() && input.force != Some(true) {
            return Err(ProjectError::NotEmpty { project_id: id });
        }
        if unconfirmed {
            return Err(ProjectError::invalid(
                &id,
                "The project has new threads since removal was confirmed. Review them and try again.",
            ));
        }
        let failed = |error: &dyn fmt::Display| {
            ProjectError::failed(Operation::DeleteThread, Some(&id), error)
        };
        for thread in threads {
            let _thread = self.0.threads.lock(thread.as_str()).await;
            // Gone with its parent, or moved away meanwhile.
            let here = self
                .deps()
                .store
                .read({
                    let (thread, id) = (thread.clone(), id.clone());
                    move |conn| rows::is_live_in(conn, &thread, &id)
                })
                .await
                .map_err(|error| failed(&error))?;
            if !here {
                continue;
            }
            let command = OrchestrationV2CommandThreadDelete {
                r#type: Default::default(),
                command_id: command_id(format!("{}:delete-thread:{thread}", input.command_id))?,
                thread_id: thread,
                only_if_unused: None,
            };
            self.deps()
                .commands
                .dispatch(Command::from(OrchestrationV2Command::ThreadDelete(command)))
                .await
                .map_err(|error| failed(&error.receipt_message()))?;
        }
        Ok(())
    }

    /// # Errors
    /// When the store cannot be read.
    pub async fn get(&self, project_id: &ProjectId) -> Result<Option<Project>, ProjectError> {
        match self.record(project_id).await? {
            Some(record) => Ok(Some(self.answer(record).await)),
            None => Ok(None),
        }
    }

    /// The project whose folder this is, however it is spelled.
    ///
    /// # Errors
    /// When the folder is missing or the store cannot be read.
    pub async fn get_by_workspace_root(
        &self,
        workspace_root: &str,
    ) -> Result<Option<Project>, ProjectError> {
        match self.record_at(workspace_root, false).await? {
            Some(record) => Ok(Some(self.answer(record).await)),
            None => Ok(None),
        }
    }

    /// The stored project at the folder, however it is spelled: the one in use, else one that was
    /// deleted.
    ///
    /// # Errors
    /// When the folder is missing or the store cannot be read.
    pub async fn held_at(&self, folder: &str) -> Result<Option<ProjectRecord>, ProjectError> {
        self.record_at(folder, true).await
    }

    /// Where to look for the files of `cwd`'s workspace. A thread's removed managed worktree
    /// reads its project, which the next turn makes the worktree from; anything else, or a
    /// failure, is `cwd`.
    pub async fn workspace_scan_directory(&self, cwd: &str) -> String {
        let (host, path) = (Arc::clone(&self.deps().host), cwd.to_owned());
        let removed = blocking(move || {
            !std::fs::exists(&path).unwrap_or(true) && host.is_managed_worktree(&path)
        });
        if !removed.await.unwrap_or(false) {
            return cwd.to_owned();
        }
        let path = cwd.to_owned();
        let root = self
            .deps()
            .store
            .read(move |conn| rows::root_of_worktree(conn, &path));
        root.await.ok().flatten().unwrap_or_else(|| cwd.to_owned())
    }

    pub(crate) async fn read<T: Send + 'static>(
        &self,
        operation: Operation,
        project_id: Option<&ProjectId>,
        read: impl FnOnce(&Connection) -> Result<T, Error> + Send + 'static,
    ) -> Result<T, ProjectError> {
        let read = self.deps().store.read(read).await;
        read.map_err(|error| ProjectError::failed(operation, project_id, error))
    }

    /// A project that is not deleted.
    pub(crate) async fn record(
        &self,
        project_id: &ProjectId,
    ) -> Result<Option<ProjectRecord>, ProjectError> {
        let id = project_id.clone();
        self.read(Operation::ReadProject, Some(project_id), move |conn| {
            reads::project(conn, &id)
        })
        .await
    }

    pub(crate) async fn record_at(
        &self,
        workspace_root: &str,
        include_deleted: bool,
    ) -> Result<Option<ProjectRecord>, ProjectError> {
        let root = self.normalized(None, workspace_root.to_owned(), false);
        let root = root.await?;
        self.read(Operation::ListProjects, None, move |conn| {
            rows::project_at(conn, &root, include_deleted)
        })
        .await
    }

    async fn normalized(
        &self,
        project_id: Option<&ProjectId>,
        workspace_root: String,
        create: bool,
    ) -> Result<String, ProjectError> {
        if let Some(id) = project_id
            && is_wsl_share(&workspace_root)
        {
            return Err(ProjectError::invalid(
                id,
                format!(
                    "{} is inside WSL. Add it to the WSL backend instead of the Windows one.",
                    workspace_root.trim()
                ),
            ));
        }
        let home = self.deps().home.clone();
        blocking(move || root::normalize_root(workspace_root.trim(), &home, create))
            .await?
            .map_err(|error| ProjectError::failed(Operation::NormalizeWorkspace, project_id, error))
    }

    async fn reject_container(&self, id: &ProjectId, root: &str) -> Result<(), ProjectError> {
        if !container::is_worktree_container(&self.deps().git, root).await {
            return Ok(());
        }
        Err(ProjectError::invalid(
            id,
            format!(
                "{root} holds a repository's worktrees but is not a checkout itself. Add one of its worktrees as the project instead."
            ),
        ))
    }

    async fn usable_root(
        &self,
        id: &ProjectId,
        workspace_root: String,
        create: bool,
    ) -> Result<String, ProjectError> {
        let root = self.normalized(Some(id), workspace_root, create).await?;
        self.reject_container(id, &root).await?;
        Ok(root)
    }

    /// Stores one project command. `decide` makes it from the project as it is under the lock and
    /// may block; `None` stores nothing.
    pub(crate) async fn commit(
        &self,
        id: &ProjectId,
        command_id: &CommandId,
        defaults: Defaults,
        decide: impl FnOnce(Current) -> Result<Option<ProjectCommand>, ProjectError> + Send + 'static,
    ) -> Result<(), ProjectError> {
        let _change = self.0.changes.lock(id.as_str()).await;
        let current = self
            .read(Operation::ReadProject, Some(id), {
                let (id, command_id) = (id.clone(), command_id.clone());
                move |conn| {
                    Ok(Current {
                        project: rows::project(conn, &id)?,
                        repeated: reads::receipt(conn, &command_id)?.is_some(),
                    })
                }
            })
            .await?;
        let repeated = current.repeated;
        let Some(command) = blocking(move || decide(current)).await?? else {
            return Ok(());
        };
        let command_type = command.type_name();
        let asked_root = match &command {
            ProjectCommand::Create { workspace_root, .. } => Some(workspace_root.clone()),
            ProjectCommand::MetaUpdate { workspace_root, .. } => workspace_root.clone(),
            ProjectCommand::Delete { .. } => None,
        };
        // Saved first, so that a project never exists without them, and taken back when the
        // command is refused. A repeated command saved them the first time.
        let undo = if repeated {
            None
        } else {
            let (settings, project) = (Arc::clone(&self.deps().settings), id.clone());
            blocking(move || defaults.save(settings.as_ref(), &project))
                .await?
                .map_err(|error| ProjectError::failed(Operation::Dispatch, Some(id), error))?
        };
        let Err(error) = self.deps().commands.dispatch_project(command).await else {
            return Ok(());
        };
        if let Some(undo) = undo {
            let (settings, project) = (Arc::clone(&self.deps().settings), id.clone());
            blocking(move || undo.restore(settings.as_ref(), &project)).await?;
        }
        Err(refusal(id, command_type, asked_root.as_deref(), &error))
    }

    async fn committed(&self, id: &ProjectId) -> Result<Project, ProjectError> {
        let project_id = id.clone();
        let record = self
            .read(Operation::ReadProject, Some(id), move |conn| {
                rows::project(conn, &project_id)
            })
            .await?
            .ok_or_else(|| {
                ProjectError::failed(
                    Operation::ReadProject,
                    Some(id),
                    "The accepted project command did not produce a project row.",
                )
            })?;
        Ok(self.answer(record).await)
    }

    async fn answer(&self, record: ProjectRecord) -> Project {
        let (identity, favicon) = if record.deleted_at.is_none() {
            self.deps().host.enrich(&record.workspace_root).await
        } else {
            (None, None)
        };
        let text = |at: Option<vanish_contracts::DateTimeUtc>| at.map(|at| at.to_string());
        Project {
            id: record.project_id,
            title: record.title,
            workspace_root: record.workspace_root,
            repository_identity: Some(identity),
            favicon_path: Some(record.favicon_path.or(favicon)),
            project_icon: Some(
                record
                    .project_icon
                    .map(|icon| ReceivedProjectIcon(Some(icon))),
            ),
            default_model_selection: record.default_model_selection,
            default_thread_env_mode: Some(record.default_thread_env_mode),
            auto_pull: Some(record.auto_pull),
            scripts: record.scripts,
            tracked_folders: Some(record.tracked_folders),
            pinned_at: Some(text(record.pinned_at)),
            archived_at: Some(text(record.archived_at)),
            created_at: record.created_at.to_string(),
            updated_at: record.updated_at.to_string(),
            deleted_at: text(record.deleted_at),
        }
    }
}

fn check_settings(
    id: &ProjectId,
    kept: impl IntoIterator<Item = Option<serde_json::Result<()>>>,
) -> Result<(), ProjectError> {
    kept.into_iter()
        .flatten()
        .collect::<serde_json::Result<()>>()
        .map_err(|error| ProjectError::failed(Operation::Dispatch, Some(id), error))
}

/// What an update does to the folders of a project. Checked against the project as it is under
/// the lock: an update that ran meanwhile may have moved it or changed what it tracks.
struct FolderChange {
    home: String,
    new_root: Option<String>,
    missing_root: Option<String>,
    tracked: Option<Vec<ProjectAddedFoldersItem>>,
    track: Vec<ProjectAddedFoldersItem>,
    untrack: Vec<String>,
}

impl FolderChange {
    /// The new list, or `None` when it stays.
    fn tracked(
        self,
        project: &ProjectRecord,
    ) -> Result<Option<Vec<ProjectTrackedFolder>>, ProjectError> {
        let id = &project.project_id;
        if let Some(missing_root) = &self.missing_root {
            let present = match std::fs::metadata(&project.workspace_root) {
                Ok(info) => info.is_dir(),
                Err(error) if error.kind() == io::ErrorKind::NotFound => false,
                Err(_) => {
                    return Err(ProjectError::invalid(
                        id,
                        format!(
                            "Could not check the project directory: {}",
                            project.workspace_root
                        ),
                    ));
                }
            };
            if present || *missing_root != project.workspace_root {
                return Err(ProjectError::invalid(
                    id,
                    "The project directory is available. Reopen the thread and try again.",
                ));
            }
        }
        let root = self.new_root.as_deref().unwrap_or(&project.workspace_root);
        if self.tracked.is_none()
            && self.track.is_empty()
            && self.untrack.is_empty()
            && root == project.workspace_root
        {
            return Ok(None);
        }
        let untracked: HashSet<String> = self
            .untrack
            .iter()
            .map(|path| tracked::resolved(path))
            .collect();
        let listed = match self.tracked {
            Some(folders) => added(folders).collect(),
            None => project.tracked_folders.clone(),
        };
        let mut kept: Vec<_> = listed
            .into_iter()
            .filter(|folder| {
                folder.discovered != Some(true)
                    && !untracked.contains(&tracked::resolved(&folder.path))
            })
            .collect();
        // Tracking a folder again changes nothing; naming it twice at once is a mistake, which
        // the check below reports.
        let before: HashSet<String> = kept
            .iter()
            .map(|folder| tracked::resolved(&folder.path))
            .collect();
        kept.extend(
            added(self.track).filter(|folder| !before.contains(&tracked::resolved(&folder.path))),
        );
        tracked::checked(root, &self.home, kept, &project.tracked_folders)
            .map(Some)
            .map_err(|detail| ProjectError::invalid(id, detail))
    }
}
