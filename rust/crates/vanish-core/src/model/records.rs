//! Stored records that have no contract type, and a set of records as tables hold them.

use serde::{Deserialize, Serialize};
use vanish_contracts::{
    DateTimeUtc, ModelSelection, OrchestrationV2AppThread, OrchestrationV2Checkpoint,
    OrchestrationV2CheckpointScope, OrchestrationV2ContextHandoff, OrchestrationV2ContextTransfer,
    OrchestrationV2ConversationMessage, OrchestrationV2ExecutionNode, OrchestrationV2PlanArtifact,
    OrchestrationV2ProviderSession, OrchestrationV2ProviderThread, OrchestrationV2ProviderTurn,
    OrchestrationV2Run, OrchestrationV2RunAttempt, OrchestrationV2RuntimeRequest,
    OrchestrationV2Subagent, OrchestrationV2TurnItem, ProjectIconOverride, ProjectId,
    ProjectScript, ProjectTrackedFolder, ProviderSessionId, ThreadEnvMode, ThreadId, TurnItemId,
};

use super::Effect;

/// A project as `ProjectStore.ts` returns it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectRecord {
    pub project_id: ProjectId,
    pub title: String,
    pub has_custom_title: bool,
    pub workspace_root: String,
    pub default_model_selection: Option<ModelSelection>,
    pub default_thread_env_mode: Option<ThreadEnvMode>,
    pub auto_pull: bool,
    pub favicon_path: Option<String>,
    pub project_icon: Option<ProjectIconOverride>,
    pub scripts: Vec<ProjectScript>,
    pub tracked_folders: Vec<ProjectTrackedFolder>,
    pub pinned_at: Option<DateTimeUtc>,
    pub archived_at: Option<DateTimeUtc>,
    pub created_at: DateTimeUtc,
    pub updated_at: DateTimeUtc,
    pub deleted_at: Option<DateTimeUtc>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SessionBinding {
    pub provider_session_id: ProviderSessionId,
    pub thread_id: ThreadId,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TurnItemPosition {
    pub thread_id: ThreadId,
    pub turn_item_id: TurnItemId,
    pub ordinal: u64,
}

/// Records without the events that made them: what a recorded `state` holds, and what
/// [`crate::store::Tx::load`] writes into a store.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Records {
    pub projects: Vec<ProjectRecord>,
    pub threads: Vec<OrchestrationV2AppThread>,
    pub runs: Vec<OrchestrationV2Run>,
    pub run_attempts: Vec<OrchestrationV2RunAttempt>,
    pub nodes: Vec<OrchestrationV2ExecutionNode>,
    pub subagents: Vec<OrchestrationV2Subagent>,
    pub provider_sessions: Vec<OrchestrationV2ProviderSession>,
    pub session_bindings: Vec<SessionBinding>,
    pub provider_threads: Vec<OrchestrationV2ProviderThread>,
    pub provider_turns: Vec<OrchestrationV2ProviderTurn>,
    pub runtime_requests: Vec<OrchestrationV2RuntimeRequest>,
    pub messages: Vec<OrchestrationV2ConversationMessage>,
    pub plans: Vec<OrchestrationV2PlanArtifact>,
    pub turn_items: Vec<OrchestrationV2TurnItem>,
    pub turn_item_positions: Vec<TurnItemPosition>,
    pub checkpoint_scopes: Vec<OrchestrationV2CheckpointScope>,
    pub checkpoints: Vec<OrchestrationV2Checkpoint>,
    pub context_handoffs: Vec<OrchestrationV2ContextHandoff>,
    pub context_transfers: Vec<OrchestrationV2ContextTransfer>,
    pub effects: Vec<Effect>,
}
