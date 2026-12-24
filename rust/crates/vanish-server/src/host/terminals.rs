//! What the terminals ask of the rest of the server.

use std::any::Any;
use std::path::Path;
use std::sync::Arc;

use vanish_contracts::{AuthMcpClientAccess, OrchestrationV2AppThread};
use vanish_machine::LocalServers;
use vanish_terminal::{Host, HostFuture};
use vanish_workspace::lease::Leases;
use vanish_workspace::paths;
use vanish_workspace::restore::{RestoreThread, Restorer};
use vanish_workspace::taskfolders::ProjectCommands;

use super::core::Preparing;
use super::records::Records;
use crate::rpc::blocking;

pub(crate) struct TerminalHost {
    pub(crate) records: Records,
    pub(crate) leases: Leases,
    pub(crate) restorer: Arc<Restorer>,
    pub(crate) preparing: Preparing,
    pub(crate) local_servers: LocalServers,
}

/// What brings the worktree of `thread` back when it is gone.
pub(crate) fn restore_thread(thread: &OrchestrationV2AppThread) -> RestoreThread {
    let fenced = thread
        .link_origin
        .as_ref()
        .is_some_and(|origin| {
            origin.access != Some(AuthMcpClientAccess::FullAccess) && origin.adopted.is_none()
        });
    RestoreThread {
        project_id: thread.project_id.clone(),
        worktree_path: thread.worktree_path.clone(),
        branch: thread.branch.clone(),
        commands: if fenced {
            ProjectCommands::RequestNotPermitted
        } else {
            ProjectCommands::Permitted
        },
    }
}

impl TerminalHost {
    /// The thread whose worktree holds `cwd`.
    async fn thread_at(&self, cwd: &str) -> Option<OrchestrationV2AppThread> {
        let worktrees = self.records.thread_worktrees().await.ok()?;
        let (id, _) = worktrees
            .into_iter()
            .find(|(_, worktree)| paths::is_within(&worktree.path, cwd))?;
        self.records.thread(&id).await.ok().flatten()
    }
}

impl Host for TerminalHost {
    /// The caller holds the lease of the whole worktree already.
    fn recover_cwd<'a>(&'a self, cwd: &'a str) -> HostFuture<'a, bool> {
        Box::pin(async move {
            let Some(thread) = self.thread_at(cwd).await else {
                return false;
            };
            let thread = restore_thread(&thread);
            let restorer = Arc::clone(&self.restorer);
            match blocking(move || restorer.restore_leased(&thread)).await {
                Ok(()) => true,
                Err(error) => {
                    tracing::warn!(%error, "could not bring a missing worktree back");
                    false
                }
            }
        })
    }

    fn workspace_lease<'a>(&'a self, cwd: &'a Path) -> HostFuture<'a, Box<dyn Any + Send>> {
        let leases = self.leases.clone();
        let cwd = paths::text(cwd);
        if self.preparing.holds(&cwd) {
            return Box::pin(std::future::ready(Box::new(()) as Box<dyn Any + Send>));
        }
        Box::pin(async move {
            Box::new(blocking(move || leases.terminal(&cwd)).await) as Box<dyn Any + Send>
        })
    }

    fn terminal_processes(&self, thread_id: &str, terminal_id: &str, pids: Option<&[u32]>) {
        self.local_servers
            .set_terminal_processes(thread_id, terminal_id, pids);
    }
}
