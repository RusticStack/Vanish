//! What the agents' tools, workflows and the server do with a chat beyond one command: send and
//! wait, stop a turn or a tree of delegated tasks, hand in a run's result, settle after the turn.
//! Every change is a command of the dispatcher under the caller's command id, so a repeated call
//! does its work once.

mod background;
mod error;
mod output;
mod secret;
mod send;
mod settle;
mod stop;
mod task;
mod wait;

use std::sync::Arc;

use vanish_contracts::{
    CommandId, OrchestrationV2AppThread, ProjectId, ProviderInstanceConfig, ProviderInstanceId,
    ProviderInteractionMode, RuntimeMode, ServerSettings, ThreadId,
};

use crate::Env;
use crate::dispatch::Dispatcher;
use crate::model::{BoxFuture, Command, DispatchOptions, DispatchResult, Error, ReceiptStatus};
use crate::store::reads;

pub use background::{Awaited, Programs};
pub use error::{BackgroundWaitProblem, StopWorkflowProblem, ThreadError};
pub use secret::{SecretAnswer, SecretCard};
pub use send::{Delivery, Send, SendMode, Sent};
pub use settle::Settled;
pub use stop::{Interrupt, Interrupted, StopTasks};
pub use task::{TaskRead, TaskReport, TaskState};
pub use wait::{Wait, Waited, question_digest};

pub use crate::decide::task_result::is_terminal_run;
pub use crate::recovery::notes::run_outcome;

/// The way every command goes: the [`Dispatcher`], or a double of it in tests.
pub trait Commands: std::marker::Send + Sync {
    fn dispatch_with(
        &self,
        command: Command,
        options: DispatchOptions,
    ) -> BoxFuture<'_, Result<DispatchResult, Error>>;
}

impl Commands for Dispatcher {
    fn dispatch_with(
        &self,
        command: Command,
        options: DispatchOptions,
    ) -> BoxFuture<'_, Result<DispatchResult, Error>> {
        Box::pin(Self::dispatch_with(self, command, options))
    }
}

/// What only the server can do for a chat.
pub trait ThreadHost: std::marker::Send + Sync {
    /// Brings a missing worktree of the thread back before a turn starts in it. The error is the
    /// cause the caller reads.
    fn restore_worktree<'a>(
        &'a self,
        thread: &'a OrchestrationV2AppThread,
    ) -> BoxFuture<'a, Result<(), String>>;
}

/// See the module. Clones share everything.
#[derive(Clone)]
pub struct Threads {
    env: Env,
    commands: Arc<dyn Commands>,
    programs: Arc<dyn Programs>,
    host: Arc<dyn ThreadHost>,
    limit: Option<(RuntimeMode, ProviderInteractionMode)>,
}

impl Threads {
    #[must_use]
    pub fn new(
        env: Env,
        commands: Arc<dyn Commands>,
        programs: Arc<dyn Programs>,
        host: Arc<dyn ThreadHost>,
    ) -> Self {
        Self {
            env,
            commands,
            programs,
            host,
            limit: None,
        }
    }

    /// The same, for a caller whose commands may not touch a chat above these modes. The check is
    /// made inside the command, so a mode raised in between still refuses it.
    #[must_use]
    pub fn within(&self, runtime: RuntimeMode, interaction: ProviderInteractionMode) -> Self {
        Self {
            limit: Some((runtime, interaction)),
            ..self.clone()
        }
    }

    #[must_use]
    pub fn env(&self) -> &Env {
        &self.env
    }

    pub async fn dispatch(&self, command: impl Into<Command>) -> Result<DispatchResult, Error> {
        self.commands
            .dispatch_with(
                command.into(),
                DispatchOptions {
                    mode_limit: self.limit,
                    cancelled_task: None,
                },
            )
            .await
    }

    /// Whether the command id was used, by an accepted or a refused command.
    pub async fn has_receipt(&self, command_id: &CommandId) -> Result<bool, Error> {
        let command_id = command_id.clone();
        self.env
            .store
            .read(move |conn| Ok(reads::receipt(conn, &command_id)?.is_some()))
            .await
    }

    /// Whether a command with this id was accepted.
    pub async fn has_accepted(&self, command_id: &CommandId) -> Result<bool, Error> {
        let command_id = command_id.clone();
        self.env
            .store
            .read(move |conn| {
                Ok(reads::receipt(conn, &command_id)?
                    .is_some_and(|receipt| receipt.status == ReceiptStatus::Accepted))
            })
            .await
    }

    /// Refuses a provider instance the project's settings turn off.
    pub fn ensure_instance_enabled(
        &self,
        project_id: &ProjectId,
        instance_id: &ProviderInstanceId,
    ) -> Result<(), ThreadError> {
        if instance_enabled(&self.env.settings.settings(), Some(project_id), instance_id) {
            Ok(())
        } else {
            Err(ThreadError::InstanceDisabled {
                project_id: project_id.clone(),
                instance_id: instance_id.clone(),
            })
        }
    }
}

fn live(
    conn: &vanish_db::rusqlite::Connection,
    thread_id: &ThreadId,
) -> Result<OrchestrationV2AppThread, ThreadError> {
    let thread = reads::thread(conn, thread_id)?;
    let project_id = thread.as_ref().map(|thread| thread.project_id.clone());
    thread
        .filter(|thread| thread.deleted_at.is_none())
        .ok_or_else(|| ThreadError::NotFound {
            project_id,
            thread_id: thread_id.clone(),
        })
}

/// Whether a provider instance may run, with the project's own switch first.
#[must_use]
pub fn instance_enabled(
    settings: &ServerSettings,
    project_id: Option<&ProjectId>,
    instance_id: &ProviderInstanceId,
) -> bool {
    let of_project = project_id
        .and_then(|id| settings.project_settings_overrides.get(id))
        .and_then(|project| {
            project
                .provider_instances
                .as_ref()?
                .get(instance_id)?
                .enabled
        });
    if let Some(enabled) = of_project {
        return enabled;
    }
    match settings.provider_instances.get(instance_id) {
        Some(config) => config_enabled(config),
        None => matches!(instance_id.as_str(), "codex" | "claudeAgent"),
    }
}

/// Account switches in both the outer and the driver-specific settings are binding.
#[must_use]
pub fn config_enabled(config: &ProviderInstanceConfig) -> bool {
    let flag = config
        .config
        .as_ref()
        .and_then(|config| config.get("enabled"))
        .and_then(serde_json::Value::as_bool);
    if config.enabled == Some(false) || flag == Some(false) {
        return false;
    }
    config.enabled.or(flag).unwrap_or(!matches!(
        config.driver.as_str(),
        "antigravity" | "devin" | "grok"
    ))
}
