//! What only the running server knows of its projects, folders and accounts.

use std::path::PathBuf;

use vanish_contracts::{ProjectId, ProviderDriverKind, ProviderInstanceId, ThreadId};
use vanish_core::model::{BoxFuture, ProjectRecord};
use vanish_git::Git;
use vanish_git::moves::TrackedFolder;
use vanish_git::worktree::SubmoduleMode;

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

    fn driver_of(&self, account: &ProviderInstanceId) -> Option<ProviderDriverKind>;

    /// The account a chat of `driver` goes on with here: the one with the same id, or else the
    /// first that is signed in.
    fn account(
        &self,
        driver: &ProviderDriverKind,
        account: &ProviderInstanceId,
    ) -> Option<ProviderInstanceId>;

    /// What tells the repository of a folder from others, the same on every computer.
    fn repository(&self, folder: String) -> BoxFuture<'_, Option<String>>;

    /// Why the project cannot take a chat right now, a clone that still runs.
    fn project_blocked(&self, project: &ProjectId) -> Option<String>;

    /// The repositories besides the main one that a chat of the project works in.
    fn other_repositories<'a>(
        &'a self,
        project: &'a ProjectRecord,
        worktree: Option<&'a str>,
    ) -> BoxFuture<'a, Result<Vec<TrackedFolder>, String>>;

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
