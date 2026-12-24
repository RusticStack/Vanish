//! What the timeline is told besides the turn items.

use std::collections::HashSet;
use std::sync::Arc;

use crate::row::Source;
use vanish_contracts::{
    OrchestrationV2AppThread, OrchestrationV2Checkpoint, OrchestrationV2CheckpointScope,
    OrchestrationV2ContextHandoff, OrchestrationV2ExecutionNode, OrchestrationV2PlanArtifact,
    OrchestrationV2ProviderSession, OrchestrationV2ProviderThread, OrchestrationV2ProviderTurn,
    OrchestrationV2Run, OrchestrationV2RunAttempt, OrchestrationV2RuntimeRequest,
    OrchestrationV2ThreadProjection, WorktreeSetupSnapshot,
};

/// The parts of a thread projection, other than its items, that shape the rows.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ChatContext {
    pub thread: Option<OrchestrationV2AppThread>,
    pub runs: Vec<OrchestrationV2Run>,
    pub attempts: Vec<OrchestrationV2RunAttempt>,
    pub nodes: Vec<OrchestrationV2ExecutionNode>,
    pub plans: Vec<OrchestrationV2PlanArtifact>,
    pub checkpoints: Vec<OrchestrationV2Checkpoint>,
    pub runtime_requests: Vec<OrchestrationV2RuntimeRequest>,
    pub provider_threads: Vec<OrchestrationV2ProviderThread>,
    pub provider_sessions: Vec<OrchestrationV2ProviderSession>,
    pub provider_turns: Vec<OrchestrationV2ProviderTurn>,
    pub context_handoffs: Vec<OrchestrationV2ContextHandoff>,
    pub checkpoint_scopes: Vec<OrchestrationV2CheckpointScope>,
    /// Older history exists that is not loaded.
    pub has_more_history: bool,
}

impl ChatContext {
    #[must_use]
    pub fn from_projection(projection: &OrchestrationV2ThreadProjection) -> Self {
        Self {
            thread: Some(projection.thread.clone()),
            runs: projection.runs.clone(),
            attempts: projection.attempts.clone(),
            nodes: projection.nodes.clone(),
            plans: projection.plans.clone(),
            checkpoints: projection.checkpoints.clone(),
            runtime_requests: projection.runtime_requests.clone(),
            provider_threads: projection.provider_threads.clone(),
            provider_sessions: projection.provider_sessions.clone(),
            provider_turns: projection.provider_turns.clone(),
            context_handoffs: projection.context_handoffs.clone(),
            checkpoint_scopes: projection.checkpoint_scopes.clone(),
            has_more_history: false,
        }
    }
}

/// A child thread's open question, which keeps its agent line visible.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SubagentRequest {
    Approval,
    UserInput,
}

/// What this client knows that the server's projection does not.
#[derive(Debug, Clone, PartialEq)]
pub struct ClientState {
    /// A send is on its way to the server.
    pub sending: bool,
    /// A compaction this client asked for is in progress.
    pub compacting: bool,
    /// When the send was started, until the server's run has a start time.
    pub send_started_at: Option<i64>,
    /// The provider can rewind a conversation and the user may operate the thread.
    pub can_rollback: bool,
    /// Child thread ids that wait for the user.
    pub subagent_requests: Vec<(String, SubagentRequest)>,
    /// First ordinals after history that is not loaded.
    pub history_gaps: Vec<u64>,
    pub worktree_setup: Option<Arc<WorktreeSetupSnapshot>>,
    /// User messages sent but not yet recorded, as the items they will become.
    pub optimistic_messages: Vec<Source>,
}

impl Default for ClientState {
    fn default() -> Self {
        Self {
            sending: false,
            compacting: false,
            send_started_at: None,
            can_rollback: true,
            subagent_requests: Vec::new(),
            history_gaps: Vec::new(),
            worktree_setup: None,
            optimistic_messages: Vec::new(),
        }
    }
}

/// What the user has opened.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct View {
    /// [`crate::TurnFoldRow::fold_id`] values.
    pub expanded_run_ids: HashSet<String>,
    pub expanded_attempt_ids: HashSet<String>,
    /// `group_id` values of work, thinking, working and agent rows.
    pub expanded_group_ids: HashSet<String>,
    /// A message that must be shown even if a setting hides it (search hit).
    pub revealed_message_id: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum TimestampFormat {
    /// English: a 12 hour clock.
    #[default]
    Locale,
    TwelveHour,
    TwentyFourHour,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ToolCallVisibility {
    #[default]
    ShowAll,
    HideSuccessful,
    HideAll,
    Zen,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Settings {
    /// An IANA name such as `Europe/Berlin`, or empty for UTC.
    pub time_zone: String,
    pub timestamp_format: TimestampFormat,
    pub tool_call_visibility: ToolCallVisibility,
    /// Paths inside it are shown relative to it.
    pub workspace_root: Option<String>,
    /// The server runs on Windows (how commands are read).
    pub windows_host: bool,
}
