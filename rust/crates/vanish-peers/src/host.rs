//! What only the running server knows of its projects, folders and accounts.

use std::path::PathBuf;
use std::sync::Arc;

use vanish_contracts::{ProjectId, ServerProvider, ServerSettings, ThreadId};
use vanish_core::model::{BoxFuture, ProjectRecord};
use vanish_git::Git;
use vanish_git::moves::TrackedFolder;
use vanish_git::worktree::SubmoduleMode;
use vanish_workspace::lease::Lease;

/// How a project's new worktrees are made.
#[derive(Debug, Clone)]
pub struct Worktrees {
    /// `None` when the setting names no folder of this computer.
    pub directory: Option<PathBuf>,
    pub submodules: Option<SubmoduleMode>,
}

pub trait Host: Send + Sync + 'static {
    /// What the user calls this computer.
    fn label(&self) -> String;

    /// Git, with the hooks the server allows.
    fn git(&self) -> Git;

    /// Where files are kept while they come and go.
    fn moves_dir(&self) -> PathBuf;

    /// The chat is read-only before we ask, so another send cannot race the probe.
    fn can_move<'a>(&'a self, thread: &'a ThreadId) -> BoxFuture<'a, bool>;

    /// Exclude checkout writers and refuse a move if another chat is already working there.
    fn snapshot(&self, roots: Vec<String>) -> BoxFuture<'_, Result<Lease, String>>;

    /// The public catalog reported by the programs on this computer.
    fn providers(&self) -> Arc<[ServerProvider]>;

    fn provider_settings(&self) -> Result<Arc<ServerSettings>, String>;

    /// What tells the repository of a folder from others, the same on every computer.
    fn repository(&self, folder: String) -> BoxFuture<'_, Option<String>>;

    /// Only for discovery. A chosen project always goes through `repository`.
    fn candidate_repository(&self, folder: String) -> BoxFuture<'_, Option<String>> {
        self.repository(folder)
    }

    /// The volume that will receive the files and the space available there.
    fn volume_at(&self, folder: PathBuf) -> BoxFuture<'_, Option<(u64, u64)>>;

    fn free_bytes(&self, folder: PathBuf) -> BoxFuture<'_, Option<u64>> {
        Box::pin(async move { self.volume_at(folder).await.map(|(_, free)| free) })
    }

    /// Why the project cannot take a chat right now, a clone that still runs.
    fn project_blocked(&self, project: &ProjectId) -> Option<String>;

    /// The repositories besides the main one that a chat of the project works in.
    fn other_repositories<'a>(
        &'a self,
        project: &'a ProjectRecord,
        worktree: Option<&'a str>,
    ) -> BoxFuture<'a, Result<Vec<TrackedFolder>, String>>;

    fn reserve_checkout(&self) -> BoxFuture<'_, Option<tokio::sync::OwnedMutexGuard<()>>> {
        Box::pin(async { None })
    }

    fn worktrees(&self, project: &ProjectId) -> Worktrees;

    /// The project of chats without a project, made when it is first needed.
    fn scratch_project(&self) -> BoxFuture<'_, Result<ProjectId, String>>;

    fn is_scratch_project<'a>(&'a self, project: &'a ProjectId) -> BoxFuture<'a, bool>;

    /// A new folder for a chat of the scratch project.
    fn scratch_folder<'a>(
        &'a self,
        project: &'a ProjectId,
        thread: &'a ThreadId,
        title: &'a str,
    ) -> BoxFuture<'a, Result<Option<String>, String>>;
}
