//! Outbox effects: today's `OrchestrationEffectRequestV2`, its lanes and its rows.

use serde::{Deserialize, Serialize};
use vanish_contracts::{
    CheckpointId, CheckpointScopeId, CommandId, DateTimeUtc, MessageId, ModelSelection, NodeId,
    OrchestrationV2ProviderThread, ProviderApprovalDecision, ProviderSessionId, ProviderThreadId,
    ProviderTurnId, ProviderUserInputAnswers, RunAttemptId, RunId, RuntimeRequestId, ThreadId,
};

/// The work lanes. Each has its own workers, so a stuck provider turn cannot starve a Stop.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EffectLane {
    Control,
    Turns,
    Titles,
    Housekeeping,
}

impl EffectLane {
    pub const ALL: [Self; 4] = [Self::Control, Self::Turns, Self::Titles, Self::Housekeeping];
}

macro_rules! effects {
    ($($variant:ident($name:literal, $lane:ident, $bound:literal) $(($boxed:ty))? $({ $($(#[$attr:meta])* $field:ident: $type:ty,)* })?)*) => {
        #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
        #[serde(tag = "type")]
        pub enum EffectRequest {
            $(#[serde(rename = $name, rename_all = "camelCase")] $variant $(($boxed))? $({ $($(#[$attr])* $field: $type,)* })?,)*
        }

        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
        pub enum EffectType {
            $(#[serde(rename = $name)] $variant,)*
        }

        impl EffectType {
            pub const ALL: &'static [Self] = &[$(Self::$variant),*];

            /// The `type` on the wire and in the outbox row.
            #[must_use]
            pub const fn as_str(self) -> &'static str {
                match self { $(Self::$variant => $name,)* }
            }

            #[must_use]
            pub const fn lane(self) -> EffectLane {
                match self { $(Self::$variant => EffectLane::$lane,)* }
            }

            /// Needs the process that was running when it was queued: after a process loss it is
            /// cancelled and its run settled. Every other type runs again.
            #[must_use]
            pub const fn is_process_bound(self) -> bool {
                match self { $(Self::$variant => $bound,)* }
            }
        }

        impl EffectRequest {
            #[must_use]
            pub const fn effect_type(&self) -> EffectType {
                match self { $(Self::$variant { .. } => EffectType::$variant,)* }
            }
        }
    };
}

effects! {
    ProviderRuntimeContinue("provider-runtime.continue", Turns, false) {
        source_run_id: RunId,
        #[serde(skip_serializing_if = "Option::is_none")]
        process_loss_count: Option<u64>,
        /// `provider_exit`, or absent for a server restart.
        #[serde(skip_serializing_if = "Option::is_none")]
        cause: Option<String>,
    }
    ProviderSessionDetach("provider-session.detach", Control, false) {
        provider_session_id: ProviderSessionId,
        #[serde(skip_serializing_if = "Option::is_none")]
        detail: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        revoke_mcp_credential: Option<bool>,
        #[serde(skip_serializing_if = "Option::is_none")]
        handoff_provider_thread: Option<Box<OrchestrationV2ProviderThread>>,
        #[serde(skip_serializing_if = "Option::is_none")]
        handoff_run_id: Option<RunId>,
    }
    ProviderSessionApplyModelSelection("provider-session.apply-model-selection", Control, true) {
        provider_session_id: ProviderSessionId,
        provider_thread_id: ProviderThreadId,
        model_selection: Box<ModelSelection>,
    }
    ProviderSessionApplyThreadTitle("provider-session.apply-thread-title", Control, true) {
        title: String,
    }
    ProviderTurnStart("provider-turn.start", Turns, true) {
        run_id: RunId,
    }
    ProviderTurnInterrupt("provider-turn.interrupt", Control, true) {
        provider_session_id: ProviderSessionId,
        provider_thread_id: ProviderThreadId,
        provider_turn_id: ProviderTurnId,
        #[serde(skip_serializing_if = "Option::is_none")]
        subagent: Option<EffectSubagent>,
    }
    ProviderTurnSteer("provider-turn.steer", Turns, true) {
        provider_session_id: ProviderSessionId,
        provider_thread_id: ProviderThreadId,
        provider_turn_id: ProviderTurnId,
        message_id: MessageId,
        #[serde(skip_serializing_if = "Option::is_none")]
        model_selection: Option<Box<ModelSelection>>,
        #[serde(skip_serializing_if = "Option::is_none")]
        steer_follow_up_after_run_ordinal: Option<u64>,
    }
    ProviderTurnRestart("provider-turn.restart", Turns, true) {
        provider_session_id: ProviderSessionId,
        provider_thread_id: ProviderThreadId,
        provider_turn_id: ProviderTurnId,
        interrupted_attempt_id: RunAttemptId,
        run_id: RunId,
        #[serde(skip_serializing_if = "Option::is_none")]
        session_transition: Option<SessionTransition>,
    }
    RuntimeRequestRespond("runtime-request.respond", Control, true) {
        provider_session_id: ProviderSessionId,
        request_id: RuntimeRequestId,
        #[serde(skip_serializing_if = "Option::is_none")]
        decision: Option<ProviderApprovalDecision>,
        #[serde(skip_serializing_if = "Option::is_none")]
        feedback: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        answers: Option<ProviderUserInputAnswers>,
    }
    ProviderThreadRollback("provider-thread.rollback", Housekeeping, false) {
        #[serde(skip_serializing_if = "Option::is_none")]
        restore_files: Option<bool>,
        provider_thread_id: ProviderThreadId,
        checkpoint_id: CheckpointId,
        scope_id: CheckpointScopeId,
    }
    CheckpointCapture("checkpoint.capture", Housekeeping, false) {
        run_id: RunId,
        scope_id: CheckpointScopeId,
    }
    ScheduledTasksCleanup("scheduled-tasks.cleanup", Housekeeping, false)
    TerminalCleanup("terminal.cleanup", Housekeeping, false)
    PreviewCleanup("preview.cleanup", Housekeeping, false)
    AttachmentCleanup("attachment.cleanup", Housekeeping, false) {
        attachment_ids: Vec<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        skip_referenced: Option<bool>,
    }
    ThreadContentPurge("thread-content.purge", Housekeeping, false)
    ThreadTitleGenerate("thread-title.generate", Titles, false) {
        kind: TitleKind,
    }
    DelegatedTasksStop("delegated-tasks.stop", Control, false) {
        #[serde(skip_serializing_if = "Option::is_none")]
        reason: Option<String>,
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EffectSubagent {
    pub id: NodeId,
    pub native_task_id: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum SessionTransition {
    Replace {
        #[serde(rename = "replacementProviderSessionId")]
        replacement_provider_session_id: ProviderSessionId,
    },
    Detach,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum TitleKind {
    Initial {
        #[serde(rename = "messageId")]
        message_id: MessageId,
    },
    Regenerate,
}

/// An effect a commit queues.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PendingEffect {
    pub id: String,
    pub command_id: CommandId,
    pub thread_id: ThreadId,
    pub request: EffectRequest,
    /// Now when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub available_at: Option<DateTimeUtc>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EffectStatus {
    Pending,
    Running,
    Succeeded,
    Failed,
    Cancelled,
}

/// One outbox row. There is no lease: one process owns the database.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Effect {
    pub id: String,
    pub command_id: CommandId,
    pub thread_id: ThreadId,
    pub request: EffectRequest,
    pub status: EffectStatus,
    pub attempt_count: u32,
    pub available_at: DateTimeUtc,
    pub created_at: DateTimeUtc,
    pub updated_at: DateTimeUtc,
    pub completed_at: Option<DateTimeUtc>,
    pub last_error: Option<String>,
}

/// Unsettled effects a commit cancels.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EffectCancellation {
    /// The committing thread when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread_ids: Option<Vec<ThreadId>>,
    pub effect_types: Vec<EffectType>,
    /// Becomes each row's `last_error`.
    pub reason: String,
}

/// Which pending effects a worker may claim.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ClaimOptions {
    /// Any lane when absent.
    pub lane: Option<EffectLane>,
    pub delegate_filter: Option<DelegateFilter>,
    /// Do not let a pending `provider-runtime.continue` of the same thread hold others back.
    pub exclude_restart_continuations: bool,
}

/// Holds back turn starts of agent-started delegated threads while their provider has no room.
#[derive(Debug, Clone, PartialEq)]
pub enum DelegateFilter {
    /// Only foreground work: every delegated turn waits.
    Foreground,
    /// These (provider instance, model or every model) wait, and those with a turn starting.
    Blocked(Vec<(String, Option<String>)>),
}
