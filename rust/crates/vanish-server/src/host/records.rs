//! The server's records as the crates around the core ask for them.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use vanish_contracts::{
    DateTimeUtc, OrchestrationV2AppThread, ProjectId, ServerSettings,
    ServerSettingsFullWireProjectSettingsOverridesValue as ProjectSettings, ThreadId,
    WorktreeSubmodules,
};
use vanish_core::model::{Error, ProjectRecord, SettingsSource};
use vanish_core::store::{Store, reads};
use vanish_git::checkout_guard::same_checkout_path;
use vanish_git::worktree::{CreateWorktreeOptions, SubmoduleMode, resolve_worktrees_directory};
use vanish_settings::settings::Settings;
use vanish_workspace::known::{KnownRoots, ThreadWorktree};
use vanish_workspace::paths;

/// The settings in force, for parts that cannot answer with a settings error.
pub(crate) struct CurrentSettings(pub(crate) Arc<Settings>);

impl SettingsSource for CurrentSettings {
    fn settings(&self) -> Arc<ServerSettings> {
        self.0.get().unwrap_or_else(|error| {
            tracing::warn!(%error, "using the default settings");
            Arc::new(ServerSettings::default())
        })
    }
}

pub(crate) struct Clock;

impl vanish_core::model::Clock for Clock {
    fn now(&self) -> DateTimeUtc {
        now()
    }
}

pub(crate) fn now() -> DateTimeUtc {
    let since = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    i64::try_from(since.as_millis())
        .ok()
        .and_then(|millis| DateTimeUtc::from_epoch_millis(millis).ok())
        .unwrap_or_default()
}

#[derive(Clone)]
pub(crate) struct Records {
    pub(crate) store: Store,
    pub(crate) settings: Arc<CurrentSettings>,
    pub(crate) worktrees_dir: PathBuf,
    pub(crate) home: PathBuf,
}

pub(crate) fn project_settings<'a>(
    settings: &'a ServerSettings,
    project: &ProjectId,
) -> Option<&'a ProjectSettings> {
    settings.project_settings_overrides.get(project)
}

pub(crate) fn submodule_mode(setting: WorktreeSubmodules) -> SubmoduleMode {
    match setting {
        WorktreeSubmodules::Recursive => SubmoduleMode::Recursive,
        WorktreeSubmodules::TopLevel => SubmoduleMode::TopLevel,
        WorktreeSubmodules::None => SubmoduleMode::None,
    }
}

impl Records {
    pub(crate) async fn projects(&self) -> Result<Vec<ProjectRecord>, Error> {
        let projects = self.store.read(reads::projects).await?;
        Ok(projects
            .into_iter()
            .filter(|project| project.deleted_at.is_none())
            .collect())
    }

    /// A project that is not deleted.
    pub(crate) async fn project(&self, id: &ProjectId) -> Result<Option<ProjectRecord>, Error> {
        let id = id.clone();
        let project = self
            .store
            .read(move |conn| reads::project(conn, &id))
            .await?;
        Ok(project.filter(|project| project.deleted_at.is_none()))
    }

    /// A thread that is not deleted.
    pub(crate) async fn thread(
        &self,
        id: &ThreadId,
    ) -> Result<Option<OrchestrationV2AppThread>, Error> {
        let id = id.clone();
        let thread = self
            .store
            .read(move |conn| reads::thread(conn, &id))
            .await?;
        Ok(thread.filter(|thread| thread.deleted_at.is_none()))
    }

    /// The worktree of every thread that is not deleted, with its project's folder.
    pub(crate) async fn thread_worktrees(&self) -> Result<Vec<(ThreadId, ThreadWorktree)>, Error> {
        self.store
            .read(|conn| {
                let mut statement = conn.prepare_cached(
                    "SELECT threads.id, threads.worktree, projects.workspace_root
                     FROM threads JOIN projects ON projects.id = threads.project_id
                     WHERE threads.deleted_at IS NULL AND threads.worktree IS NOT NULL",
                )?;
                let rows = statement.query_map([], |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        ThreadWorktree {
                            path: row.get(1)?,
                            project_root: row.get(2)?,
                        },
                    ))
                })?;
                let mut worktrees = Vec::new();
                for row in rows {
                    let (id, worktree) = row?;
                    if let Ok(id) = ThreadId::new(id) {
                        worktrees.push((id, worktree));
                    }
                }
                Ok(worktrees)
            })
            .await
    }

    /// How a worktree of `repository` is made; the settings of the project in that folder come first.
    pub(crate) async fn worktree_options(&self, repository: &str) -> CreateWorktreeOptions {
        let settings = self.settings.settings();
        let projects = self.projects().await.unwrap_or_default();
        let own = projects
            .iter()
            .find(|project| same_checkout_path(repository, &project.workspace_root))
            .and_then(|project| project_settings(&settings, &project.project_id))
            .and_then(|own| own.worktree_submodules);
        CreateWorktreeOptions {
            worktrees_directory: settings.worktrees_directory.clone(),
            submodules: own.or(settings.worktree_submodules).map(submodule_mode),
            ..CreateWorktreeOptions::default()
        }
    }

    /// Where new worktrees go; `None` when the setting names no usable folder.
    pub(crate) fn worktrees_directory(&self, setting: &str) -> Option<String> {
        resolve_worktrees_directory(setting, &self.worktrees_dir, &self.home)
            .map(|directory| paths::text(&directory))
    }

    /// Every folder worktrees have been made in.
    pub(crate) fn managed_worktree_directories(&self) -> Vec<String> {
        let settings = self.settings.settings();
        let mut directories = vec![paths::text(&self.worktrees_dir)];
        let set = std::iter::once(&settings.worktrees_directory)
            .chain(&settings.previous_worktrees_directories);
        for directory in set.filter_map(|setting| self.worktrees_directory(setting)) {
            if !directories.contains(&directory) {
                directories.push(directory);
            }
        }
        directories
    }

    /// Which folders belong to something the server knows. Without the database only its own
    /// folders do.
    pub(crate) async fn known_roots(&self) -> KnownRoots {
        let projects = self.projects().await.unwrap_or_else(|error| {
            tracing::warn!(%error, "could not read the projects");
            Vec::new()
        });
        let worktrees = self.thread_worktrees().await.unwrap_or_else(|error| {
            tracing::warn!(%error, "could not read the worktrees");
            Vec::new()
        });
        KnownRoots {
            managed_worktree_directories: self.managed_worktree_directories(),
            project_roots: projects
                .iter()
                .map(|project| project.workspace_root.clone())
                .collect(),
            tracked_folders: projects
                .iter()
                .flat_map(|project| &project.tracked_folders)
                .map(|folder| folder.path.clone())
                .collect(),
            thread_worktrees: worktrees
                .into_iter()
                .map(|(_, worktree)| worktree)
                .collect(),
        }
    }

    pub(crate) fn home_text(&self) -> String {
        paths::text(Path::new(&self.home))
    }
}
