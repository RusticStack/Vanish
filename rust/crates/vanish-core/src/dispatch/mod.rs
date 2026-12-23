//! A command's way through the core: receipt check, per-thread lock, facts,
//! [`crate::decide`], commit, follow-ups (`dispatchWithReceipt`,
//! `ThreadCommandExecutor.ts`, `ThreadManagementService.ts`, `ThreadLaunchService.ts`).
//! Package C.
// Signatures from package 0. Package C implements them and removes this line.
#![allow(unused_variables, dead_code)]

use std::sync::Arc;

use vanish_contracts::{RunId, ThreadId};

use crate::Env;
use crate::decide::View;
use crate::model::{
    BoxFuture, Command, CommandReceipt, DecideContext, DispatchOptions, DispatchResult, Error,
    ProjectCommand,
};
use crate::sessions::Sessions;

/// Commands waiting on one thread before the next caller waits.
pub const THREAD_QUEUE: usize = 64;

/// Where effects and reactions send their commands.
pub trait CommandSink: Send + Sync {
    fn dispatch(&self, command: Command) -> BoxFuture<'_, Result<DispatchResult, Error>>;
}

/// Why the queue of a thread is asked to start its next run.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct StartQueued {
    pub latest_run_ended: bool,
    pub user_started: bool,
    pub queued_run_id: Option<RunId>,
}

/// What only the dispatcher knows about a command: the threads it cascades to, a stop the last
/// restart left behind, and the caller's mode limit.
pub fn decide_context(
    view: &View<'_>,
    command: &Command,
    options: &DispatchOptions,
) -> Result<DecideContext, Error> {
    Ok(DecideContext {
        cascade: crate::decide::metadata::cascade(view, command)?,
        pending_restart_stop: None,
        mode_limit: options.mode_limit,
        command_id: Some(command.command_id().clone()),
        worktree_setup_held: false,
        deferred_start: None,
        needs_own_turn: false,
        restore_shares_workspace: false,
        restores_task_repositories: false,
        workspace_retry_stopped: false,
        cancelled_task: options.cancelled_task.clone(),
    })
}

pub struct Dispatcher {
    env: Env,
    sessions: Arc<Sessions>,
}

impl Dispatcher {
    #[must_use]
    pub fn new(env: Env, sessions: Arc<Sessions>) -> Self {
        Self { env, sessions }
    }

    pub async fn dispatch_with(
        &self,
        command: Command,
        options: DispatchOptions,
    ) -> Result<DispatchResult, Error> {
        todo!("package C")
    }

    pub async fn dispatch_project(&self, command: ProjectCommand) -> Result<CommandReceipt, Error> {
        todo!("package C")
    }

    /// Starts the thread's next queued run when nothing runs.
    pub async fn start_next_queued_run(
        &self,
        thread_id: &ThreadId,
        why: StartQueued,
    ) -> Result<(), Error> {
        todo!("package C")
    }

    /// Queues again the steers no provider read.
    pub async fn requeue_unread_steers(&self, thread_id: &ThreadId) -> Result<(), Error> {
        todo!("package C")
    }
}

impl CommandSink for Dispatcher {
    fn dispatch(&self, command: Command) -> BoxFuture<'_, Result<DispatchResult, Error>> {
        Box::pin(self.dispatch_with(command, DispatchOptions::default()))
    }
}
