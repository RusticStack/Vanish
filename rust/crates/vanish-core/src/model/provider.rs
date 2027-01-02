//! What a provider bridge offers the core, and the updates it sends.
//!
//! A session is one native thread. Its update stream ends every started turn with exactly one
//! [`Update::TurnTerminal`]. An error in the stream ends the session.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio::sync::mpsc;
use vanish_contracts::{
    ChatAttachment, CommandId, DateTimeUtc, MessageId, ModelSelection, NodeId,
    OrchestrationV2AppThread, OrchestrationV2ContextPart, OrchestrationV2ConversationMessage,
    OrchestrationV2ExecutionNode, OrchestrationV2Notification,
    OrchestrationV2PendingBackgroundTask, OrchestrationV2PlanArtifact,
    OrchestrationV2ProviderCapabilities, OrchestrationV2ProviderFailure,
    OrchestrationV2ProviderRetry, OrchestrationV2ProviderSession, OrchestrationV2ProviderThread,
    OrchestrationV2ProviderTurn, OrchestrationV2RunStatus, OrchestrationV2RuntimeRequest,
    OrchestrationV2Subagent, OrchestrationV2TurnItem, ProviderApprovalDecision, ProviderDriverKind,
    ProviderInstanceId, ProviderSessionId, ProviderThreadId, ProviderTurnId,
    ProviderUserInputAnswers, RunAttemptId, RunId, RuntimeRequestId, ServerProviderAuth, ThreadId,
    TurnItemId,
};

use super::RuntimePolicy;

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;
pub type ProviderResult<T> = Result<T, ProviderError>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProviderErrorKind {
    OpenSession,
    /// The provider's program is not signed in. A start is not retried: only the user can fix it.
    SignInRequired,
    CloseSession,
    ResumeThread,
    ThreadInUse,
    CompactionUnsupported,
    EnsureThread,
    RollbackThread,
    ForkThread,
    TurnStart,
    SteerDeclined,
    SteerRun,
    Interrupt,
    /// The turn had already ended. Not a failure: the interrupt effect succeeds.
    NothingToInterrupt,
    InterruptTimeout,
    RuntimeRequestResponse,
    EventStream,
    /// A sign-in to one of the program's MCP servers. The text is for the user.
    McpSignIn,
    Protocol,
    SessionStopped,
}

impl ProviderErrorKind {
    /// The error's name for clients and logs.
    #[must_use]
    pub const fn tag(self) -> &'static str {
        match self {
            Self::OpenSession | Self::SignInRequired => "ProviderAdapterOpenSessionError",
            Self::CloseSession => "ProviderAdapterCloseSessionError",
            Self::ResumeThread => "ProviderAdapterResumeThreadError",
            Self::ThreadInUse => "ProviderAdapterThreadInUseError",
            Self::CompactionUnsupported => "ProviderCompactionUnsupportedError",
            Self::EnsureThread => "ProviderAdapterEnsureThreadError",
            Self::RollbackThread => "ProviderAdapterRollbackThreadError",
            Self::ForkThread => "ProviderAdapterForkThreadError",
            Self::TurnStart => "ProviderAdapterTurnStartError",
            Self::SteerDeclined => "ProviderAdapterSteerDeclinedError",
            Self::SteerRun => "ProviderAdapterSteerRunError",
            Self::Interrupt | Self::NothingToInterrupt => "ProviderAdapterInterruptError",
            Self::InterruptTimeout => "ProviderAdapterInterruptTimeoutError",
            Self::RuntimeRequestResponse => "ProviderAdapterRuntimeRequestResponseError",
            Self::EventStream => "ProviderAdapterEventStreamError",
            Self::McpSignIn => "ProviderMcpSignInError",
            Self::Protocol => "ProviderAdapterProtocolError",
            Self::SessionStopped => "ProviderAdapterSessionStoppedError",
        }
    }
}

/// A provider failure. `message` is the text for the kind; it is shown to people.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
#[error("{message}")]
pub struct ProviderError {
    pub kind: ProviderErrorKind,
    pub message: String,
    pub cause: Option<String>,
    /// A failed turn start of which the agent received nothing.
    pub refused_before_prompt: bool,
}

impl ProviderError {
    #[must_use]
    pub fn new(kind: ProviderErrorKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
            cause: None,
            refused_before_prompt: false,
        }
    }
}

/// One provider instance: one account of one driver.
pub trait ProviderAdapter: Send + Sync {
    fn instance_id(&self) -> &ProviderInstanceId;
    fn driver(&self) -> &ProviderDriverKind;
    fn capabilities(&self) -> OrchestrationV2ProviderCapabilities;
    /// See [`ProviderFacts::continuation_key`](crate::model::ProviderFacts::continuation_key).
    fn continuation_key(&self) -> Option<String> {
        None
    }
    /// False for an account the user turned off: its chats stay readable, no turn starts on it.
    fn enabled(&self) -> bool {
        true
    }
    /// Opens a new native thread, or resumes the one in `request`.
    fn open(&self, request: OpenSession) -> BoxFuture<'_, ProviderResult<Opened>>;
    /// The sign-in the session opened last runs on. Absent when the provider cannot tell.
    fn login(&self) -> Option<Arc<dyn SessionLogin>> {
        None
    }
    /// Work stopped at a usage limit: what the account has left is worth reading again.
    fn limit_reached(&self) {}
}

/// The sign-in a session was opened with. The account can get another one while its process runs.
pub trait SessionLogin: Send + Sync {
    /// Whether the account still has it. `retry_login` is the sign-in the launch queue goes by,
    /// given for an error whose turn is still being retried.
    fn is_current(&self, retry_login: Option<&ServerProviderAuth>) -> bool;
    /// Waits until the account has another one.
    fn changed(&self) -> BoxFuture<'_, ()>;
}

#[derive(Debug, Clone)]
pub struct OpenSession {
    pub thread_id: ThreadId,
    pub provider_session_id: ProviderSessionId,
    pub model_selection: ModelSelection,
    pub runtime_policy: RuntimePolicy,
    /// The stored thread. A first turn already has an id but no native conversation to resume.
    pub provider_thread: Option<Box<OrchestrationV2ProviderThread>>,
    pub resume_from_session: Option<Box<OrchestrationV2ProviderSession>>,
    pub initial_native_thread_id: Option<String>,
    /// The native session is the only copy of imported history: fail when it is gone.
    pub imported_native_session: bool,
    /// Another program may have the native session open: continue in a copy (a native fork) and
    /// never write to the original.
    pub fork_native_session: bool,
    /// The run a restart cut off, which this load continues.
    pub restart_continuation_run_id: Option<RunId>,
}

pub struct Opened {
    pub session: Arc<dyn ProviderSession>,
    pub provider_thread: Box<OrchestrationV2ProviderThread>,
    pub provider_session: Box<OrchestrationV2ProviderSession>,
    /// Bounded by the bridge. Closed when the session is gone.
    pub updates: mpsc::Receiver<ProviderResult<Update>>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TurnMessage {
    pub message_id: MessageId,
    pub text: String,
    pub attachments: Vec<ChatAttachment>,
    /// Pending steers included in this prompt, in delivery order.
    pub carried_steer_message_ids: Vec<MessageId>,
    /// `createdBy`, `creationSource`, `senderThreadId` and `scheduledTaskId` of the message.
    pub origin: Box<OrchestrationV2ConversationMessage>,
}

#[derive(Debug, Clone)]
pub struct TurnInput {
    /// Resolved for the active checkout at turn start. Never persisted in the conversation.
    pub primary_repository: Option<vanish_github::repo::Locator>,
    pub app_thread: Box<OrchestrationV2AppThread>,
    pub run_id: RunId,
    pub run_ordinal: u64,
    pub attempt_id: RunAttemptId,
    pub root_node_id: NodeId,
    pub provider_thread: Box<OrchestrationV2ProviderThread>,
    pub provider_turn_ordinal: u64,
    pub native_thread_has_turns: bool,
    pub restart_continuation_of_run_id: Option<RunId>,
    /// Continue the cut-off turn; the message text is empty.
    pub resume: bool,
    pub message: TurnMessage,
    /// Leading characters of the text that are handoff context, not the user's words.
    pub inline_context_length: usize,
    pub model_selection: ModelSelection,
    pub runtime_policy: RuntimePolicy,
}

impl TurnInput {
    /// What the user wrote, without the handoff context before it.
    #[must_use]
    pub fn user_text(&self) -> &str {
        let mut seen = 0;
        for (at, c) in self.message.text.char_indices() {
            if seen >= self.inline_context_length {
                return &self.message.text[at..];
            }
            seen += c.len_utf16();
        }
        ""
    }
}

#[derive(Debug, Clone)]
pub struct SteerInput {
    pub run_id: RunId,
    pub provider_turn_id: ProviderTurnId,
    pub message: TurnMessage,
    /// Set when it differs from the running turn's.
    pub model_selection: Option<ModelSelection>,
    /// The core sends it again as a turn if the provider never reads it.
    pub requeued_if_unread: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RequestAnswer {
    pub request_id: RuntimeRequestId,
    /// A choice the provider does not have is an error, never a weaker one.
    pub decision: Option<ProviderApprovalDecision>,
    pub feedback: Option<String>,
    pub answers: Option<ProviderUserInputAnswers>,
}

#[derive(Debug, Clone)]
pub struct ForkInput {
    pub source_provider_thread: Box<OrchestrationV2ProviderThread>,
    pub target_thread_id: ThreadId,
    pub source_turns: Vec<OrchestrationV2ProviderTurn>,
    /// Fork after this turn; the latest when absent.
    pub provider_turn_id: Option<ProviderTurnId>,
    pub model_selection: Option<ModelSelection>,
    pub runtime_policy: Option<RuntimePolicy>,
}

#[derive(Debug, Clone)]
pub enum RollbackTarget {
    ThreadStart,
    ProviderTurn {
        app_run_ordinal: u64,
        provider_turn: Box<OrchestrationV2ProviderTurn>,
    },
}

/// How a subagent the provider stopped ended.
#[derive(Debug, Clone, PartialEq)]
pub struct StoppedOutcome {
    /// `completed`, `failed` or `cancelled`.
    pub status: String,
    pub completed_at: DateTimeUtc,
    pub result: Option<String>,
}

/// What a provider can report in one read. An absent field means it never reports that kind of work.
#[derive(Debug, Clone, Copy, Default)]
pub struct SessionWork {
    pub background: Option<bool>,
    pub detached: Option<bool>,
}

/// One open native thread. Optional abilities default to "unsupported" or nothing.
pub trait ProviderSession: Send + Sync {
    fn start_turn(&self, turn: TurnInput) -> BoxFuture<'_, ProviderResult<()>>;
    fn steer(&self, input: SteerInput) -> BoxFuture<'_, ProviderResult<()>>;
    fn interrupt(
        &self,
        provider_turn_id: ProviderTurnId,
        request_runtime_restart: bool,
    ) -> BoxFuture<'_, ProviderResult<()>>;
    fn respond(&self, answer: RequestAnswer) -> BoxFuture<'_, ProviderResult<()>>;
    fn fork(
        &self,
        input: ForkInput,
    ) -> BoxFuture<'_, ProviderResult<OrchestrationV2ProviderThread>>;
    /// Returns the provider thread as it is after the rewind.
    fn rollback(
        &self,
        target: RollbackTarget,
        turns: Vec<OrchestrationV2ProviderTurn>,
    ) -> BoxFuture<'_, ProviderResult<OrchestrationV2ProviderThread>>;
    fn close(&self) -> BoxFuture<'_, ProviderResult<()>>;

    /// No run will ever start for the continuation this session asked for: drop what it buffered
    /// and let it ask again.
    fn release_continuation(&self, provider_thread_id: ProviderThreadId) -> BoxFuture<'_, ()> {
        let _ = provider_thread_id;
        Box::pin(async {})
    }

    fn compact(&self, turn: TurnInput) -> BoxFuture<'_, ProviderResult<()>> {
        let _ = turn;
        unsupported(ProviderErrorKind::CompactionUnsupported, "compaction")
    }

    /// Stops a background task.
    fn stop_task(&self, task_id: String) -> BoxFuture<'_, ProviderResult<()>> {
        let _ = task_id;
        unsupported(ProviderErrorKind::Protocol, "stopping a task")
    }

    fn stop_subagent(
        &self,
        native_task_id: String,
        requested_at: Option<DateTimeUtc>,
    ) -> BoxFuture<'_, ProviderResult<Option<StoppedOutcome>>> {
        let _ = (native_task_id, requested_at);
        unsupported(ProviderErrorKind::Protocol, "stopping a subagent")
    }

    /// Applies a selection to the running process where it can; else the next turn does.
    fn apply_model_selection(
        &self,
        selection: ModelSelection,
    ) -> BoxFuture<'_, ProviderResult<()>> {
        let _ = selection;
        done(())
    }

    fn apply_title(&self, title: String) -> BoxFuture<'_, ProviderResult<()>> {
        let _ = title;
        done(())
    }

    /// Marks background tasks the agent will resume from; returns the ids that matched.
    fn await_background_tasks(
        &self,
        task_ids: Vec<String>,
        awaited: bool,
        needs_user_action: bool,
    ) -> BoxFuture<'_, ProviderResult<Vec<String>>> {
        let _ = (task_ids, awaited, needs_user_action);
        done(Vec::new())
    }

    /// False when the protocol cannot take earlier history.
    fn inject_history(&self, context: String) -> BoxFuture<'_, ProviderResult<bool>> {
        let _ = context;
        done(false)
    }

    /// Stops what a restart load keeps running for `run_id`.
    fn end_restart_load(&self, run_id: RunId) -> BoxFuture<'_, ()> {
        let _ = run_id;
        Box::pin(async {})
    }

    /// Hands the restart load of `run_id` to the run that retries its failed start.
    fn retry_restart_load(&self, run_id: RunId, retry_run_id: RunId) -> BoxFuture<'_, ()> {
        let _ = (run_id, retry_run_id);
        Box::pin(async {})
    }

    /// Whether the running turn would decline this message as a steer, because the agent takes it
    /// only as a turn of its own.
    fn needs_own_turn(&self, text: String) -> BoxFuture<'_, bool> {
        let _ = text;
        Box::pin(async { false })
    }

    /// What fills the context, the largest first; `None` when no program runs or it cannot tell.
    fn context_parts(
        &self,
    ) -> BoxFuture<'_, ProviderResult<Option<Vec<OrchestrationV2ContextPart>>>> {
        done(None)
    }

    /// `None` if this read failed. An idle check must try again before closing the session.
    fn work(&self) -> BoxFuture<'_, Option<SessionWork>> {
        Box::pin(async { Some(SessionWork::default()) })
    }

    /// The agent's program, first, and every process it started that still runs, also when what
    /// started that one has ended. Empty where unsupported, `None` if this read failed.
    fn processes(&self) -> BoxFuture<'_, Option<Vec<u32>>> {
        Box::pin(async { Some(Vec::new()) })
    }

    /// Starts the program's own sign-in to one of its MCP servers: the page to approve it on, or
    /// `None` when the server needs none any more.
    fn start_mcp_sign_in(&self, server: String) -> BoxFuture<'_, ProviderResult<Option<String>>> {
        let _ = server;
        no_mcp_sign_in()
    }

    /// Gives the program the address that page sent the browser to.
    fn complete_mcp_sign_in(
        &self,
        server: String,
        callback_url: String,
    ) -> BoxFuture<'_, ProviderResult<()>> {
        let _ = (server, callback_url);
        no_mcp_sign_in()
    }

    /// Lets the program connect again to a server that refused it before.
    fn reconnect_mcp_server(&self, server: String) -> BoxFuture<'_, ProviderResult<()>> {
        let _ = server;
        no_mcp_sign_in()
    }

    fn background_tasks_end_with_process(&self) -> bool {
        false
    }

    fn can_resume_after_restart(&self) -> bool {
        true
    }

    /// A shorter first idle limit after a successful reply with a durable native thread.
    /// A zero limit asks for an immediate check, never a zero retry interval.
    fn completed_idle_timeout(&self) -> Option<Duration> {
        None
    }

    /// How long an idle session stays open while a client shows its thread, when longer than
    /// otherwise.
    fn viewed_idle_timeout(&self) -> Option<Duration> {
        None
    }

    /// Whether an idle session may close because the network it is connected through is gone:
    /// not while the program is about to go on by itself.
    fn releases_on_network_change(&self) -> bool {
        false
    }

    /// Whether [`Self::close_and_archive`] does more than close.
    fn can_archive(&self) -> bool {
        false
    }

    /// Closes like [`Self::close`] and takes the conversation off the list the provider's own
    /// programs show. Resuming it brings it back.
    fn close_and_archive(&self) -> BoxFuture<'_, ProviderResult<()>> {
        self.close()
    }

    /// How long an idle session stays open; the manager's own limit when absent.
    fn idle_timeout(&self) -> Option<Duration> {
        None
    }
}

fn done<'a, T: Send + 'a>(value: T) -> BoxFuture<'a, ProviderResult<T>> {
    Box::pin(async { Ok(value) })
}

fn no_mcp_sign_in<'a, T: Send + 'a>() -> BoxFuture<'a, ProviderResult<T>> {
    Box::pin(async {
        Err(ProviderError::new(
            ProviderErrorKind::McpSignIn,
            "This agent can't sign MCP servers in from Vanish.",
        ))
    })
}

fn unsupported<'a, T: Send + 'a>(
    kind: ProviderErrorKind,
    what: &'static str,
) -> BoxFuture<'a, ProviderResult<T>> {
    Box::pin(async move {
        Err(ProviderError::new(
            kind,
            format!("This provider does not support {what}."),
        ))
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SteerStatus {
    Pending,
    Completed,
    Cancelled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TerminalStatus {
    Completed,
    Interrupted,
    Cancelled,
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThreadDisposition {
    Reusable,
    Broken,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelChange {
    pub from: String,
    pub to: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OptionChange {
    pub id: String,
    pub from: String,
    pub to: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TurnTerminal {
    pub driver: ProviderDriverKind,
    pub provider_thread_id: ProviderThreadId,
    pub provider_turn_id: ProviderTurnId,
    pub run_ordinal: u64,
    pub status: TerminalStatus,
    /// Set when `status` is `failed`.
    pub failure: Option<Box<OrchestrationV2ProviderFailure>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    pub thread_disposition: ThreadDisposition,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure_item_ordinal: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure_item_id: Option<TurnItemId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rate_limited: Option<bool>,
    /// `{resetAt, windowId?, accountResetAt?}`
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_cooldown: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retry: Option<Box<OrchestrationV2ProviderRetry>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retry_started_at: Option<DateTimeUtc>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt_dropped: Option<bool>,
    /// The agent ended at a call its program had refused.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub permission_denied: Option<bool>,
    /// Child turns go on and report their own terminals.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub child_turns_continue: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retained_runtime_request_ids: Option<Vec<RuntimeRequestId>>,
}

/// The agent went on by itself after background work. The session holds its output until the turn
/// of a continuation run starts.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ContinuationRequest {
    pub thread_id: ThreadId,
    pub provider_thread_id: ProviderThreadId,
    pub detail: Option<String>,
    /// What finished, shown in the timeline; absent when the bridge does not know.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notification: Option<OrchestrationV2Notification>,
}

/// Its JSON is what the `ingest` recordings feed in.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum Update {
    #[serde(rename = "app_thread.created", rename_all = "camelCase")]
    AppThreadCreated {
        driver: ProviderDriverKind,
        app_thread: Box<OrchestrationV2AppThread>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        create_only: Option<bool>,
    },
    #[serde(rename = "provider_session.updated", rename_all = "camelCase")]
    ProviderSessionUpdated {
        driver: ProviderDriverKind,
        provider_session: Box<OrchestrationV2ProviderSession>,
    },
    #[serde(rename = "provider_thread.updated", rename_all = "camelCase")]
    ProviderThreadUpdated {
        driver: ProviderDriverKind,
        provider_thread: Box<OrchestrationV2ProviderThread>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pending_background_work: Option<bool>,
        /// Stored also when no run is listening.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        session_scoped: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        retained_native_turn_ids: Option<Vec<String>>,
    },
    /// The agent changed its model or options itself. Applies only where the thread still holds
    /// `from`, so newer user picks win.
    #[serde(rename = "thread_model_selection.updated", rename_all = "camelCase")]
    ThreadModelSelectionUpdated {
        driver: ProviderDriverKind,
        thread_id: ThreadId,
        instance_id: ProviderInstanceId,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        model_change: Option<ModelChange>,
        changes: Vec<OptionChange>,
    },
    #[serde(rename = "provider_turn.updated", rename_all = "camelCase")]
    ProviderTurnUpdated {
        driver: ProviderDriverKind,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        thread_id: Option<ThreadId>,
        provider_turn: Box<OrchestrationV2ProviderTurn>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        retained_runtime_request_ids: Option<Vec<RuntimeRequestId>>,
    },
    #[serde(rename = "node.updated")]
    NodeUpdated {
        driver: ProviderDriverKind,
        node: Box<OrchestrationV2ExecutionNode>,
    },
    #[serde(rename = "subagent.updated", rename_all = "camelCase")]
    SubagentUpdated {
        driver: ProviderDriverKind,
        subagent: Box<OrchestrationV2Subagent>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        session_scoped: Option<bool>,
    },
    #[serde(rename = "message.updated")]
    MessageUpdated {
        driver: ProviderDriverKind,
        message: Box<OrchestrationV2ConversationMessage>,
    },
    #[serde(rename = "turn_item.updated", rename_all = "camelCase")]
    TurnItemUpdated {
        driver: ProviderDriverKind,
        turn_item: Box<OrchestrationV2TurnItem>,
        /// A 429 that may still be a transport error.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rate_limited: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        retry_model: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        session_scoped: Option<bool>,
    },
    #[serde(rename = "steer.updated", rename_all = "camelCase")]
    SteerUpdated {
        driver: ProviderDriverKind,
        thread_id: ThreadId,
        run_id: RunId,
        message_id: MessageId,
        status: SteerStatus,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at_prompt_start: Option<bool>,
    },
    #[serde(rename = "background_work.updated", rename_all = "camelCase")]
    BackgroundWorkUpdated {
        driver: ProviderDriverKind,
        provider_turn_id: ProviderTurnId,
        pending: bool,
    },
    /// The process exited before this work reported back.
    #[serde(rename = "background_work.lost", rename_all = "camelCase")]
    BackgroundWorkLost {
        driver: ProviderDriverKind,
        thread_id: ThreadId,
        provider_thread_id: ProviderThreadId,
        tasks: Vec<OrchestrationV2PendingBackgroundTask>,
    },
    /// Not stored: for clients showing the row. The final output comes in `turn_item.updated`.
    #[serde(rename = "command_output.delta", rename_all = "camelCase")]
    CommandOutputDelta {
        driver: ProviderDriverKind,
        thread_id: ThreadId,
        item_id: TurnItemId,
        chunk: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        replace: Option<bool>,
    },
    /// Not stored. Empty `text` withdraws it.
    #[serde(rename = "prompt_suggestion.updated", rename_all = "camelCase")]
    PromptSuggestionUpdated {
        driver: ProviderDriverKind,
        thread_id: ThreadId,
        run_id: RunId,
        text: String,
    },
    #[serde(rename = "runtime_request.updated", rename_all = "camelCase")]
    RuntimeRequestUpdated {
        driver: ProviderDriverKind,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        thread_id: Option<ThreadId>,
        runtime_request: Box<OrchestrationV2RuntimeRequest>,
    },
    #[serde(rename = "continuation.requested", rename_all = "camelCase")]
    ContinuationRequested {
        driver: ProviderDriverKind,
        request: Box<ContinuationRequest>,
    },
    #[serde(rename = "plan.updated")]
    PlanUpdated {
        driver: ProviderDriverKind,
        plan: Box<OrchestrationV2PlanArtifact>,
    },
    #[serde(rename = "turn.terminal")]
    TurnTerminal(Box<TurnTerminal>),
}

/// An update on its way into the store.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IngestInput {
    pub provider_session_id: ProviderSessionId,
    pub provider_instance_id: ProviderInstanceId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command_id: Option<CommandId>,
    pub thread_id: ThreadId,
    /// The run and node the update belongs to, when a turn is running.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<RunId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node_id: Option<NodeId>,
    #[serde(rename = "event")]
    pub update: Update,
    /// Store only while the run still has this attempt and status.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub write_if_run_current: Option<RunCurrent>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub write_if_provider_thread_owner: Option<ProviderThreadOwner>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunCurrent {
    pub run_id: RunId,
    pub active_attempt_id: RunAttemptId,
    pub expected_status: OrchestrationV2RunStatus,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderThreadOwner {
    pub provider_thread_id: ProviderThreadId,
    pub run_id: RunId,
    pub active_attempt_id: RunAttemptId,
    pub expected_last_run_ordinal: u64,
}
