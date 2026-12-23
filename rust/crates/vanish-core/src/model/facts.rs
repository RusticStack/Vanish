//! What a decision is given from outside the database: the clock, new ids, and [`Facts`].

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use vanish_contracts::{
    CheckpointScopeId, CommandId, DateTimeUtc, ModelSelection, OrchestrationV2AppThread,
    OrchestrationV2ProviderCapabilities, OrchestrationV2ProviderSession, OrchestrationV2Subagent,
    ProjectId,
    ProviderDriverKind, ProviderInstanceId, ProviderInteractionMode, ProviderSessionId,
    ProviderTurnId, RunId, RuntimeMode, ServerSettings, ThreadId,
};

use super::{Error, ProjectRecord};

pub trait Clock: Send + Sync {
    fn now(&self) -> DateTimeUtc;
}

/// The id to make and the parts it is made of, as `IdAllocator.ts` names them.
#[derive(Debug, Clone, Copy)]
pub enum IdRequest<'a> {
    Command {
        fixture_name: &'a str,
        command_name: &'a str,
    },
    Event,
    RawEvent {
        provider_session_id: &'a ProviderSessionId,
        method: Option<&'a str>,
    },
    Project {
        fixture_name: &'a str,
    },
    Thread {
        fixture_name: Option<&'a str>,
        project_id: Option<&'a ProjectId>,
    },
    Message {
        thread_id: &'a ThreadId,
        ordinal: u64,
    },
    ProviderSession {
        provider_instance_id: &'a ProviderInstanceId,
        thread_id: &'a ThreadId,
    },
    RuntimeRequest {
        driver: &'a ProviderDriverKind,
        provider_turn_id: Option<&'a ProviderTurnId>,
        native_request_id: Option<&'a str>,
    },
    CheckpointScope {
        thread_id: &'a ThreadId,
        name: &'a str,
    },
    Checkpoint {
        checkpoint_scope_id: &'a CheckpointScopeId,
        name: &'a str,
    },
    ContextHandoff {
        thread_id: &'a ThreadId,
        from_provider_instance_id: &'a ProviderInstanceId,
        to_provider_instance_id: &'a ProviderInstanceId,
    },
    ContextTransfer {
        source_thread_id: &'a ThreadId,
        target_thread_id: &'a ThreadId,
        transfer_type: &'a str,
    },
    Plan {
        thread_id: &'a ThreadId,
        run_id: Option<&'a RunId>,
        driver: &'a ProviderDriverKind,
    },
    /// The id of a new thread group.
    ThreadGroup,
}

impl IdRequest<'_> {
    /// The kind's name in `IdAllocator.ts` and in the recordings.
    #[must_use]
    pub const fn kind(&self) -> &'static str {
        match self {
            Self::Command { .. } => "command",
            Self::Event => "event",
            Self::RawEvent { .. } => "rawEvent",
            Self::Project { .. } => "project",
            Self::Thread { .. } => "thread",
            Self::Message { .. } => "message",
            Self::ProviderSession { .. } => "providerSession",
            Self::RuntimeRequest { .. } => "runtimeRequest",
            Self::CheckpointScope { .. } => "checkpointScope",
            Self::Checkpoint { .. } => "checkpoint",
            Self::ContextHandoff { .. } => "contextHandoff",
            Self::ContextTransfer { .. } => "contextTransfer",
            Self::Plan { .. } => "plan",
            Self::ThreadGroup => "threadGroup",
        }
    }
}

/// Hands out ids. [`crate::ids`] has the live one; ids derived from other ids are functions there
/// and do not pass through this.
pub trait IdSource: Send + Sync {
    /// A valid, non-blank id.
    fn allocate(&self, request: IdRequest<'_>) -> String;
}

/// The server settings, read once per command.
pub trait SettingsSource: Send + Sync {
    fn settings(&self) -> Arc<ServerSettings>;
}

/// A configured provider instance.
#[derive(Debug, Clone, PartialEq)]
pub struct ProviderFacts {
    pub driver: Option<ProviderDriverKind>,
    /// Instances with the same key resume each other's native threads; absent, each its own.
    pub continuation_key: Option<String>,
    pub enabled: bool,
    pub capabilities: Option<Box<OrchestrationV2ProviderCapabilities>>,
    /// Empty when the instance supports every mode.
    pub supported_runtime_modes: Vec<RuntimeMode>,
}

/// A provider session that is open now.
#[derive(Debug, Clone, PartialEq)]
pub struct SessionFacts {
    pub provider_session: Box<OrchestrationV2ProviderSession>,
    pub background_tasks_end_with_process: bool,
    pub idle_timeout: Option<Duration>,
    /// Absent when the provider cannot tell.
    pub running_detached_command: Option<bool>,
    /// Background work runs in the session (for a shared session: in a provider thread of the
    /// command's thread). A failed probe counts as work.
    pub has_background_work: bool,
    /// The provider confirms it read a steer; until then the steer's item stays pending.
    pub reports_steer_acceptance: bool,
}

/// The policy a turn runs under (`ProviderAdapterRuntimePolicy`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimePolicy {
    pub runtime_mode: RuntimeMode,
    pub interaction_mode: ProviderInteractionMode,
    pub cwd: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approval_policy: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sandbox_policy: Option<Value>,
    /// The thread's tracked folders (`ProviderAdapterRuntimeWorkspace`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace: Option<Value>,
    /// Variables for the agent's processes. Secrets: never log or store them.
    #[serde(skip)]
    pub environment: BTreeMap<String, vanish_contracts::Redacted<String>>,
}

pub struct PolicyInput<'a> {
    pub thread: &'a OrchestrationV2AppThread,
    pub model_selection: &'a ModelSelection,
    /// The thread's project, when stored.
    pub project: Option<&'a ProjectRecord>,
    /// Also read tracked folders and variables. A decision never does.
    pub include_workspace: bool,
}

/// `RuntimePolicy.ts`. The live one is in [`crate::decide`]; a replay answers from its recording.
pub trait ResolveRuntimePolicy: Send + Sync {
    fn resolve(&self, input: PolicyInput<'_>) -> Result<RuntimePolicy, Error>;
}

/// Everything a decision needs that is not in the database, collected before it starts.
#[derive(Clone)]
pub struct Facts {
    pub settings: Arc<ServerSettings>,
    pub providers: BTreeMap<ProviderInstanceId, ProviderFacts>,
    pub sessions: BTreeMap<ProviderSessionId, SessionFacts>,
    /// Folders the command names that are not directories. Others are.
    pub missing_directories: BTreeSet<String>,
    /// Threads with a run that waits for a usage limit to reset and will go on by itself
    /// (`crate::react::held_for_limit_reset`): their worktrees must stay.
    pub held_for_limit_reset: BTreeSet<ThreadId>,
    pub runtime_policy: Arc<dyn ResolveRuntimePolicy>,
}

/// Threads and state only the dispatcher knows, given to one decision.
#[derive(Debug, Clone, Default)]
pub struct DecideContext {
    /// Live threads a command cascades to, read under their locks: side chats and subagents for
    /// a delete, side chats for an archive or unarchive.
    pub cascade: Vec<ThreadId>,
    /// A run the restart left stopping, which this command finishes.
    pub pending_restart_stop: Option<RunId>,
    pub mode_limit: Option<(RuntimeMode, ProviderInteractionMode)>,
    /// The command the ids of new events are allocated for.
    pub command_id: Option<CommandId>,
    /// The thread's worktree is being set up: a message may not start a run in it yet
    /// (`WorktreeSetupTracker.workspaceIsHeld`, state of the running setup).
    pub worktree_setup_held: bool,
    /// The queued run that starts once a rewind of the thread is done. New sends queue behind it.
    pub deferred_start: Option<RunId>,
    /// For `queued-message.promote-to-steer`: the agent of the target turn takes this message only
    /// as a turn of its own (a skill, on Claude Code).
    pub needs_own_turn: bool,
    /// For `checkpoint.rollback` with files: something else works in the thread's checkout.
    pub restore_shares_workspace: bool,
    /// For `checkpoint.rollback` with files: the thread works in a task folder whose project folder
    /// is no worktree, so tracked repositories can restore without a snapshot of it.
    pub restores_task_repositories: bool,
    /// For `prepared-run.retry`: Stop reached the retry before it could start.
    pub workspace_retry_stopped: bool,
    /// [`crate::model::DispatchOptions::cancelled_task`], the last event of the plan.
    pub cancelled_task: Option<Box<OrchestrationV2Subagent>>,
}
