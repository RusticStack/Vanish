//! What only the dispatcher knows about a command: the threads it cascades to, a stop the last
//! restart left behind, the caller's mode limit and what it holds in memory.

use vanish_contracts::RunId;

use super::restore;
use crate::decide::{View, metadata};
use crate::model::{Command, DecideContext, DispatchOptions, Error};

/// What is true only while this process runs.
#[derive(Debug, Clone, Default)]
pub(super) struct Transient {
    pub pending_restart_stop: Option<RunId>,
    pub deferred_start: Option<RunId>,
    pub worktree_setup_held: bool,
    pub workspace_retry_stopped: bool,
}

/// The context of a command as the stored state gives it.
///
/// # Errors
///
/// A stored row that cannot be read.
pub fn decide_context(
    view: &View<'_>,
    command: &Command,
    options: &DispatchOptions,
) -> Result<DecideContext, Error> {
    build(view, command, options, Transient::default())
}

pub(super) fn build(
    view: &View<'_>,
    command: &Command,
    options: &DispatchOptions,
    transient: Transient,
) -> Result<DecideContext, Error> {
    Ok(DecideContext {
        cascade: metadata::cascade(view, command)?,
        pending_restart_stop: transient.pending_restart_stop,
        mode_limit: options.mode_limit,
        command_id: Some(command.command_id().clone()),
        worktree_setup_held: transient.worktree_setup_held,
        deferred_start: transient.deferred_start,
        needs_own_turn: false,
        restore_shares_workspace: restore::shares_workspace(view, command)?,
        restores_task_repositories: false,
        workspace_retry_stopped: transient.workspace_retry_stopped,
        cancelled_task: options.cancelled_task.clone(),
    })
}
