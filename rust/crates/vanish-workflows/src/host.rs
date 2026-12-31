//! What this crate needs from the rest of the server: projects, threads, agent turns and
//! settings. The core implements [`Host`]; these types are local to it.

use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::sync::mpsc::UnboundedReceiver;
use vanish_contracts as wire;
use vanish_contracts::{ProjectId, ThreadId};
use vanish_github::pull::{Detail, PullRef};

pub type HostFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;
pub type HostResult<'a, T> = HostFuture<'a, Result<T, HostError>>;

#[derive(Debug, Clone, thiserror::Error)]
pub enum HostError {
    #[error("{0}")]
    Failed(String),
    #[error("The server is still starting.")]
    Starting,
    /// A durable refusal under this command ID.
    #[error("{0}")]
    Rejected(String),
    /// The peer may have started the agent even though no reply arrived.
    #[error("{0}")]
    Unconfirmed(String),
}

#[derive(Debug, Clone)]
pub struct Project {
    pub id: ProjectId,
    pub root: PathBuf,
}

/// A GitHub repository.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Repository {
    pub host: String,
    /// `owner/name`.
    pub name: String,
}

#[derive(Debug, Clone)]
pub struct Thread {
    pub project_id: ProjectId,
    pub deleted: bool,
    pub archived: bool,
    pub worktree_path: Option<PathBuf>,
}

/// Starts a thread with a first message. The same `command_id` again gives the same thread.
#[derive(Debug, Clone)]
pub struct Launch {
    pub command_id: String,
    pub message_id: String,
    pub task_id: String,
    pub project_id: ProjectId,
    pub title: String,
    pub prompt: String,
    pub model_selection: wire::ModelSelection,
    pub runtime_mode: wire::RuntimeMode,
    pub interaction_mode: wire::ProviderInteractionMode,
    /// A worktree of a project without version control is the project folder.
    pub workspace_strategy: wire::OrchestrationV2ThreadLaunchWorkspaceStrategy,
    pub created_by: wire::OrchestrationV2Actor,
    pub creation_source: wire::OrchestrationV2CreationSource,
}

/// Sends a prompt into an existing thread. The same `command_id` again sends nothing new.
#[derive(Debug, Clone)]
pub struct Message {
    pub command_id: String,
    pub message_id: String,
    pub task_id: String,
    pub thread_id: ThreadId,
    pub prompt: String,
    pub mode: wire::ScheduledTaskSendMode,
    /// Start the provider session over.
    pub fresh_context: bool,
    pub created_by: wire::OrchestrationV2Actor,
    pub creation_source: wire::OrchestrationV2CreationSource,
}

/// An earlier run of a task that its thread has not got to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Occurrence {
    /// Held in the thread's queue until a person acts.
    Held,
    Queued {
        run_id: String,
        slash_command: bool,
    },
    /// Still waiting on background work of a session a fresh one would not end.
    Awaiting,
}

/// What became of a sent prompt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TurnChange {
    /// It started or stopped waiting in the thread's queue.
    Queued(bool),
    Completed,
    /// Ends with the provider's failure, or why the run did not finish.
    Failed(String),
    /// The thread is gone; there is nothing left to record.
    Gone,
}

/// One agent step of a workflow.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AgentStart {
    /// The same key gives the same turn.
    pub key: String,
    pub title: String,
    pub brief: String,
    /// The id of the other computer to run on, or of this one.
    pub environment: Option<String>,
    /// Continue this thread; the fields below it are then empty.
    pub thread_id: Option<ThreadId>,
    pub project: Option<String>,
    pub model: Option<Value>,
    pub workspace: Option<Value>,
    pub runtime_mode: Option<String>,
    pub interaction_mode: Option<String>,
    /// The JSON Schema a submitted result has to fit.
    pub returns: Option<Value>,
    /// Shown on the chat the step starts.
    #[serde(default)]
    pub origin: Option<AgentOrigin>,
    /// Do not send another start once cancelled. A reply already on its way is still useful.
    #[serde(skip)]
    pub cancelled: Arc<AtomicBool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentOrigin {
    pub run_id: String,
    pub workflow: String,
    pub step: String,
}

/// Enough to cancel the exact start even if its answer never arrived.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentLaunch {
    pub key: String,
    pub environment: Option<String>,
    pub thread_id: Option<ThreadId>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentTurn {
    pub thread_id: String,
    pub turn_id: String,
    /// `None` for this computer.
    pub environment_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum AgentEnd {
    /// `output` is what the agent submitted, if anything; `reply` its last message.
    Completed {
        output: Option<Value>,
        reply: String,
    },
    /// Stopped or cut short by someone, or never started. Not tried again.
    Stopped(String),
    /// The turn died. Tried once more.
    Failed(String),
}

/// Something a person may want to hear about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunEvent {
    pub run_id: String,
    pub workflow: String,
    pub title: String,
    pub kind: RunEventKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RunEventKind {
    Started,
    Paused {
        reason: String,
    },
    Resumed,
    Ended {
        outcome: String,
        detail: Option<String>,
    },
    NeedsInput {
        step: String,
        question: String,
    },
    InputResolved {
        step: String,
        resolution: &'static str,
    },
}

/// The server settings this crate reads.
#[derive(Debug, Clone, Copy)]
pub struct Settings {
    pub workflows_enabled: bool,
    pub skipped_runs_kept: u64,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            workflows_enabled: false,
            skipped_runs_kept: 500,
        }
    }
}

pub trait Host: std::marker::Send + Sync + 'static {
    fn settings(&self) -> Settings;
    /// A project by id or by folder.
    fn project<'a>(&'a self, reference: &'a str) -> HostResult<'a, Option<Project>>;
    /// The GitHub repository a project's folder is a clone of.
    fn repository<'a>(&'a self, project: &'a str) -> HostResult<'a, Option<Repository>>;
    /// What GitHub says about a pull request, now and after every change, until the receiver is
    /// dropped. An error is one that does not pass by itself; a later reading can still follow.
    fn follow_pull_request(
        &self,
        pull: PullRef,
    ) -> UnboundedReceiver<Result<Arc<Detail>, vanish_github::Error>>;
    /// `Ok(None)` for a thread that never existed.
    fn thread<'a>(&'a self, id: &'a ThreadId) -> HostResult<'a, Option<Thread>>;
    fn launch_thread(&self, launch: Launch) -> HostResult<'_, ThreadId>;
    /// Gives back whether the message joined the queue instead of a running turn.
    fn send_message(&self, message: Message) -> HostResult<'_, bool>;
    /// The thread of an accepted launch or send. A stored refusal gives
    /// [`HostError::Rejected`]. Only a successful lookup can establish absence.
    fn command_thread<'a>(&'a self, command_id: &'a str) -> HostResult<'a, Option<ThreadId>>;
    /// Whether a steering message is still waiting to be read by the running turn.
    fn unread_steer<'a>(
        &'a self,
        thread: &'a ThreadId,
        message_id: &'a str,
    ) -> HostResult<'a, bool>;
    fn unfinished_occurrence<'a>(
        &'a self,
        task_id: &'a str,
        thread: &'a ThreadId,
        fresh_session: bool,
    ) -> HostResult<'a, Option<Occurrence>>;
    /// Sends a queued run into the running turn now; false if it could not.
    fn steer_queued<'a>(
        &'a self,
        thread: &'a ThreadId,
        command_id: &'a str,
        run_id: &'a str,
    ) -> HostResult<'a, bool>;
    /// Waits until the prompt's state differs from `queued` or its turn has ended.
    fn turn_change<'a>(
        &'a self,
        thread: &'a ThreadId,
        message_id: &'a str,
        queued: bool,
    ) -> HostFuture<'a, TurnChange>;
    /// Reads and forgets a secret a person entered for a task.
    fn consume_secret<'a>(
        &'a self,
        secret_ref: &'a str,
        project: &'a ProjectId,
    ) -> HostResult<'a, String>;

    fn start_agent(&self, start: AgentStart) -> HostResult<'_, AgentTurn>;
    /// Waits for the turn to end. With `quiet`, a result may come from a later turn, once the
    /// thread has been idle that long.
    fn agent_end<'a>(
        &'a self,
        turn: &'a AgentTurn,
        quiet: Option<Duration>,
    ) -> HostFuture<'a, AgentEnd>;
    fn interrupt_agent<'a>(&'a self, turn: &'a AgentTurn) -> HostResult<'a, ()>;
    /// Reject a late start or interrupt only the turn its command already created.
    fn cancel_launch<'a>(&'a self, launch: &'a AgentLaunch) -> HostResult<'a, ()>;

    fn notify(&self, event: RunEvent);
}
