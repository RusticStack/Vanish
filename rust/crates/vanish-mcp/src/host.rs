//! What the tools need of the server besides the core: accounts, Git, launches and files.

use std::sync::Arc;

use vanish_contracts::{
    CommandId, EnvironmentId, OrchestrationV2ThreadLaunchWorkspaceStrategy as Workspace, ProjectId,
    ProviderDriverKind, ProviderInstanceId, RunId, ServerProvider, ThreadId, TurnItemId,
};
use vanish_core::model::BoxFuture;

/// How new the accounts' states must be.
#[derive(Debug, Clone, Copy)]
pub enum Fresh<'a> {
    /// What the server knows now.
    Known,
    /// These are looked at again first.
    Of(&'a [ProviderInstanceId]),
    /// All of them, with their lists of models.
    All,
}

/// Where a secret the user gave was put.
#[derive(Debug, Clone, PartialEq)]
pub enum Saved {
    File(String),
    /// The file of each field.
    Files(indexmap::IndexMap<String, String>),
}

/// Why a secret could not be kept or read. Its text is for the agent and holds no secret.
#[derive(Debug, Clone, thiserror::Error)]
#[error("{0}")]
pub struct SecretError(pub String);

/// The repositories a task's own copy of a chat's folder needs.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Repositories {
    /// Folders below the project's.
    pub folders: Vec<String>,
}

/// The server's side. Every method reads or does what the user could by hand.
pub trait Host: Send + Sync + 'static {
    /// The id of this computer in links.
    fn environment_id(&self) -> EnvironmentId;

    /// The accounts with their models; those `folder` adds by its own configuration included.
    fn providers<'a>(
        &'a self,
        folder: Option<&'a str>,
        fresh: Fresh<'a>,
    ) -> BoxFuture<'a, Vec<ServerProvider>>;

    /// The program behind an account; `None` when no chat can run on it.
    fn driver(&self, instance: &ProviderInstanceId) -> Option<ProviderDriverKind>;

    /// The commit `revision` names in the repository at `folder`.
    fn commit<'a>(&'a self, folder: &'a str, revision: &'a str) -> BoxFuture<'a, Option<String>>;

    /// The name of the main remote of the repository at `folder`.
    fn remote<'a>(&'a self, folder: &'a str) -> BoxFuture<'a, Option<String>>;

    /// The default branch `remote` had when it was last asked.
    fn default_branch<'a>(
        &'a self,
        folder: &'a str,
        remote: &'a str,
    ) -> BoxFuture<'a, Option<String>>;

    /// Whether the project's folder is no Git repository itself.
    fn is_plain_folder<'a>(&'a self, project: &'a ProjectId) -> BoxFuture<'a, bool>;

    /// The repositories in the folder of a chat, for a task that gets its own copy: `None` when
    /// there is only the one of the project. The error is for the agent.
    fn repositories<'a>(
        &'a self,
        project: &'a ProjectId,
        worktree: Option<&'a str>,
    ) -> BoxFuture<'a, Result<Option<Repositories>, String>>;

    /// Makes the folder of a run that a command left waiting for it, and starts the run. The
    /// command's id keeps a second call from doing it twice.
    fn prepare_run<'a>(
        &'a self,
        command: CommandId,
        thread: &'a ThreadId,
        run: &'a RunId,
    ) -> BoxFuture<'a, ()>;

    /// Checks that a new worktree can start where `workspace` says. The error is for the agent.
    fn check_worktree_base<'a>(
        &'a self,
        project: &'a ProjectId,
        workspace: &'a Workspace,
    ) -> BoxFuture<'a, Result<(), String>>;

    /// The name an answered secret request was saved under.
    fn saved_secret<'a>(
        &'a self,
        thread: &'a ThreadId,
        item: &'a TurnItemId,
    ) -> BoxFuture<'a, Option<String>>;

    /// Writes an answered secret request to files only the user can read.
    fn secret_to_file<'a>(
        &'a self,
        thread: &'a ThreadId,
        item: &'a TurnItemId,
    ) -> BoxFuture<'a, Result<Saved, SecretError>>;

    /// Writes a secret the user already pasted into the chat to a file, whose path is returned.
    fn pasted_secret<'a>(
        &'a self,
        thread: &'a ThreadId,
        namespace: &'a str,
        key: &'a str,
        value: &'a str,
    ) -> BoxFuture<'a, Result<String, SecretError>>;
}

pub type SharedHost = Arc<dyn Host>;
