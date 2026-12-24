//! What moving a chat between two computers asks of this server.

use std::path::PathBuf;
use std::sync::Arc;

use vanish_contracts::{
    ProjectId, ProviderDriverKind, ProviderInstanceId, ServerProvider,
    ServerProviderAuthStatus as Auth, ThreadId,
};
use vanish_core::dispatch::launch::LaunchHost;
use vanish_core::model::{BoxFuture, ProjectRecord, SettingsSource as _};
use vanish_git::Git;
use vanish_git::moves::TrackedFolder;
use vanish_peers::{Host, Worktrees};
use vanish_projects::Workspaces;
use vanish_providers::registry::Providers;
use vanish_workspace::folders;
use vanish_workspace::identity::RepositoryIdentities;
use vanish_workspace::taskfolders::TaskFolders;

use super::records::{Records, project_settings, submodule_mode};
use crate::environment::Environment;
use crate::rpc::blocking;

pub(crate) struct PeerHost {
    pub(crate) environment: Arc<Environment>,
    pub(crate) records: Records,
    pub(crate) git: Git,
    pub(crate) moves_dir: PathBuf,
    pub(crate) providers: Providers,
    pub(crate) identities: Arc<RepositoryIdentities>,
    pub(crate) task_folders: Arc<TaskFolders>,
    pub(crate) workspaces: Workspaces,
    pub(crate) launch: Arc<dyn LaunchHost>,
}

/// Whether a chat can work with the account now, as far as is known.
fn is_usable(provider: &ServerProvider) -> bool {
    provider.enabled && provider.installed && provider.auth.status != Auth::Unauthenticated
}

impl Host for PeerHost {
    fn label(&self) -> String {
        self.environment.label()
    }

    fn git(&self) -> Git {
        self.git.clone()
    }

    fn moves_dir(&self) -> PathBuf {
        self.moves_dir.clone()
    }

    fn driver_of(&self, account: &ProviderInstanceId) -> Option<ProviderDriverKind> {
        let account = self.providers.account(account)?;
        Some(account.driver().id())
    }

    fn account(
        &self,
        driver: &ProviderDriverKind,
        account: &ProviderInstanceId,
    ) -> Option<ProviderInstanceId> {
        let snapshots = self.providers.snapshots();
        let mut usable = snapshots
            .iter()
            .filter(|provider| provider.driver == *driver && is_usable(provider))
            .map(|provider| &provider.instance_id);
        let same = usable.clone().find(|id| *id == account);
        same.or_else(|| usable.next()).cloned()
    }

    fn repository(&self, folder: String) -> BoxFuture<'_, Option<String>> {
        let identities = Arc::clone(&self.identities);
        Box::pin(blocking(move || {
            let identity = identities.resolve(&folder, false).ok().flatten()?;
            Some(identity.canonical_key)
        }))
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
