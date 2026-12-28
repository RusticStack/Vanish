//! What moving a chat between two computers asks of this server.

use std::path::PathBuf;
use std::sync::Arc;

use vanish_contracts::{ProjectId, ServerProvider, ServerSettings, ThreadId};
use vanish_core::dispatch::launch::LaunchHost;
use vanish_core::model::{BoxFuture, ProjectRecord, SettingsSource as _};
use vanish_git::Git;
use vanish_git::moves::TrackedFolder;
use vanish_peers::{Host, Worktrees};
use vanish_projects::Workspaces;
use vanish_providers::registry::Providers;
use vanish_workspace::folders;
use vanish_workspace::identity::RepositoryIdentities;
use vanish_workspace::lease::Lease;
use vanish_workspace::taskfolders::TaskFolders;

use super::records::{Records, project_settings, submodule_mode};
use super::source::GitHost;
use crate::environment::Environment;
use crate::rpc::blocking;

pub(crate) struct PeerHost {
    pub(crate) source: Arc<GitHost>,
    pub(crate) environment: Arc<Environment>,
    pub(crate) sessions: Arc<vanish_core::sessions::Sessions>,
    pub(crate) records: Records,
    pub(crate) git: Git,
    pub(crate) moves_dir: PathBuf,
    pub(crate) providers: Providers,
    pub(crate) identities: Arc<RepositoryIdentities>,
    pub(crate) resources: vanish_machine::HostResources,
    pub(crate) task_folders: Arc<TaskFolders>,
    pub(crate) workspaces: Workspaces,
    pub(crate) launch: Arc<dyn LaunchHost>,
}

impl Host for PeerHost {
    fn snapshot(&self, roots: Vec<String>) -> BoxFuture<'_, Result<Lease, String>> {
        Box::pin(self.source.snapshot(roots))
    }

    fn can_move<'a>(&'a self, thread: &'a ThreadId) -> BoxFuture<'a, bool> {
        Box::pin(self.sessions.can_move(thread))
    }

    fn label(&self) -> String {
        self.environment.label()
    }

    fn git(&self) -> Git {
        self.git.clone()
    }

    fn moves_dir(&self) -> PathBuf {
        self.moves_dir.clone()
    }

    fn providers(&self) -> Arc<[ServerProvider]> {
        self.providers.snapshots()
    }

    fn provider_settings(&self) -> Result<Arc<ServerSettings>, String> {
        self.records
            .settings
            .0
            .get()
            .map_err(|error| error.to_string())
    }

    fn repository(&self, folder: String) -> BoxFuture<'_, Option<String>> {
        let identities = Arc::clone(&self.identities);
        Box::pin(blocking(move || {
            let identity = identities.resolve(&folder, true).ok().flatten()?;
            Some(identity.canonical_key)
        }))
    }

    fn candidate_repository(&self, folder: String) -> BoxFuture<'_, Option<String>> {
        let identities = Arc::clone(&self.identities);
        Box::pin(blocking(move || {
            Some(identities.for_picker(&folder).ok().flatten()?.canonical_key)
        }))
    }

    fn free_bytes(&self, folder: PathBuf) -> BoxFuture<'_, Option<u64>> {
        Box::pin(async move { self.resources.free_at(&folder).await })
    }

    fn project_blocked(&self, project: &ProjectId) -> Option<String> {
        self.launch.project_blocked(project)
    }

    fn other_repositories<'a>(
        &'a self,
        project: &'a ProjectRecord,
        worktree: Option<&'a str>,
    ) -> BoxFuture<'a, Result<Vec<TrackedFolder>, String>> {
        let (task_folders, home) = (Arc::clone(&self.task_folders), self.records.home_text());
        let (root, tracked) = (
            project.workspace_root.clone(),
            project.tracked_folders.clone(),
        );
        let worktree = worktree.map(str::to_owned);
        Box::pin(blocking(move || {
            let Some(worktree) = worktree else {
                let found = folders::merge(folders::discover(&root, &home), &tracked);
                let folder = |folder: vanish_contracts::ProjectTrackedFolder| TrackedFolder {
                    path: PathBuf::from(folder.path),
                    name: folder.name,
                };
                return Ok(found.into_iter().map(folder).collect());
            };
            let found = task_folders
                .find(&worktree)
                .map_err(|error| error.to_string())?;
            let repositories = found.into_iter().flat_map(|folder| folder.repositories);
            Ok(repositories
                .map(|repository| TrackedFolder {
                    path: PathBuf::from(repository.worktree_path),
                    name: repository.name,
                })
                .collect())
        }))
    }

    fn reserve_checkout(&self) -> BoxFuture<'_, Option<tokio::sync::OwnedMutexGuard<()>>> {
        self.launch.reserve_checkout()
    }

    fn worktrees(&self, project: &ProjectId) -> Worktrees {
        let settings = self.records.settings.settings();
        let own = project_settings(&settings, project).and_then(|own| own.worktree_submodules);
        let directory = self
            .records
            .worktrees_directory(&settings.worktrees_directory);
        Worktrees {
            directory: directory.map(PathBuf::from),
            submodules: own.or(settings.worktree_submodules).map(submodule_mode),
        }
    }

    fn scratch_project(&self) -> BoxFuture<'_, Result<ProjectId, String>> {
        Box::pin(async {
            let made = self.workspaces.ensure_scratch().await;
            made.map(|made| made.project_id)
                .map_err(|error| error.to_string())
        })
    }

    fn is_scratch_project<'a>(&'a self, project: &'a ProjectId) -> BoxFuture<'a, bool> {
        self.launch.is_scratch_project(project)
    }

    fn scratch_folder<'a>(
        &'a self,
        project: &'a ProjectId,
        thread: &'a ThreadId,
        title: &'a str,
    ) -> BoxFuture<'a, Result<Option<String>, String>> {
        self.launch.folder_for_thread(project, thread, title)
    }
}
