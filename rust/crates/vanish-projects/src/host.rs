//! What the server supplies.

use serde_json::Value;
use vanish_contracts::{ProjectId, RepositoryIdentity, ThreadId};
use vanish_core::dispatch::Dispatcher;
use vanish_core::model::{
    BoxFuture, Command, CommandReceipt, DispatchOptions, DispatchResult, Error, ProjectCommand,
};

/// Every change of stored state.
pub trait Commands: Send + Sync {
    fn dispatch(&self, command: Command) -> BoxFuture<'_, Result<DispatchResult, Error>>;
    fn dispatch_project(
        &self,
        command: ProjectCommand,
    ) -> BoxFuture<'_, Result<CommandReceipt, Error>>;
}

impl Commands for Dispatcher {
    fn dispatch(&self, command: Command) -> BoxFuture<'_, Result<DispatchResult, Error>> {
        Box::pin(self.dispatch_with(command, DispatchOptions::default()))
    }

    fn dispatch_project(
        &self,
        command: ProjectCommand,
    ) -> BoxFuture<'_, Result<CommandReceipt, Error>> {
        Box::pin(Self::dispatch_project(self, command))
    }
}

/// Makes the new entry of a project from the one it has.
pub type OverrideChange = Box<dyn FnOnce(Option<&Value>) -> Value + Send>;

/// One project's entry in `projectSettingsOverrides`. Every call blocks, and an error is a text
/// for the log.
pub trait ProjectSettings: Send + Sync {
    /// `Settings::get`, then the project's entry as JSON.
    fn overrides(&self, project: &ProjectId) -> Result<Option<Value>, String>;
    /// `Settings::update_project_overrides`.
    fn change_overrides(&self, project: &ProjectId, change: OverrideChange) -> Result<(), String>;
    /// `Settings::update` with `null` for the project.
    fn remove_overrides(&self, project: &ProjectId) -> Result<(), String>;
}

/// The repository of a folder and the path of the icon found in it.
pub type Enrichment = (Option<RepositoryIdentity>, Option<String>);

pub trait Host: Send + Sync {
    /// May answer from a cache.
    fn enrich<'a>(&'a self, workspace_root: &'a str) -> BoxFuture<'a, Enrichment>;
    /// What [`enrich`](Self::enrich) answers for these folders may have changed.
    fn forget(&self, workspace_roots: &[&str]);
    /// `Restorer::is_managed_worktree`. Blocks.
    fn is_managed_worktree(&self, path: &str) -> bool;
    /// The thread's worktree is still being set up.
    fn workspace_is_held(&self, thread: &ThreadId) -> bool;
    /// Gives the scheduled tasks of these threads to `project`.
    fn move_thread_tasks<'a>(
        &'a self,
        threads: &'a [ThreadId],
        project: &'a ProjectId,
    ) -> BoxFuture<'a, Result<(), String>>;
    /// A clone filled this folder: its Git status is read again.
    fn cloned<'a>(&'a self, workspace_root: &'a str) -> BoxFuture<'a, ()>;
}
