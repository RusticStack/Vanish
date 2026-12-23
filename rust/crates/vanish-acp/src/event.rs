//! Provider-neutral events the client emits.
//!
//! The orchestrator consumes these; nothing in them is specific to one provider's wire
//! format. JSON field and variant names are stable so fixtures can be compared.

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// One event from a provider session.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Event {
    /// Native conversation the event belongs to; subagents have their own. Absent for
    /// events about the account or the process.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thread_id: Option<String>,
    /// Native turn, when the provider names one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub turn_id: Option<String>,
    /// What happened.
    #[serde(flatten)]
    pub kind: EventKind,
}

/// What happened in a provider session.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
pub enum EventKind {
    /// The provider began working on a turn.
    TurnStarted,
    /// A piece of assistant text.
    TextDelta { item_id: String, delta: String },
    /// The complete text of one assistant message.
    Text {
        item_id: String,
        text: String,
        /// `commentary`, `partial_answer` or `final_answer`, when the provider says.
        #[serde(skip_serializing_if = "Option::is_none")]
        phase: Option<String>,
    },
    /// A piece of reasoning text. `part` tells the sections of one item apart.
    ReasoningDelta {
        item_id: String,
        part: String,
        delta: String,
    },
    /// The complete text of one reasoning section.
    Reasoning {
        item_id: String,
        part: String,
        text: String,
    },
    /// A tool call started, or its details changed.
    ToolStarted(ToolCall),
    /// A piece of a running tool's output.
    ToolOutputDelta { item_id: String, delta: String },
    /// A tool call settled.
    ToolFinished(ToolCall),
    /// A piece of a proposed plan.
    PlanDelta { item_id: String, delta: String },
    /// The complete proposed plan as markdown.
    Plan { item_id: String, markdown: String },
    /// The agent's current step list.
    TodoList {
        #[serde(skip_serializing_if = "Option::is_none")]
        explanation: Option<String>,
        steps: Vec<TodoStep>,
    },
    /// The provider waits for a yes or no. Answer it with its `request_id`.
    ApprovalRequested(ApprovalRequest),
    /// The provider waits for answers to questions. Answer it with its `request_id`.
    QuestionsAsked(QuestionRequest),
    /// The provider no longer waits for this request.
    RequestResolved { request_id: String },
    /// Token usage of the thread's context window.
    Usage(TokenUsage),
    /// The account's usage allowance windows that changed.
    UsageLimits { windows: Vec<UsageWindow> },
    /// The provider read a message sent into a running turn.
    SteerRecorded { message_id: String },
    /// The provider answers this turn with another model than requested.
    ModelRerouted { model: String },
    /// A sign-in the provider's own program ran has finished.
    LoginCompleted {
        #[serde(skip_serializing_if = "Option::is_none")]
        login_id: Option<String>,
        success: bool,
        #[serde(skip_serializing_if = "Option::is_none")]
        error: Option<String>,
    },
    /// Something to tell the user that is not an error.
    Notice { level: NoticeLevel, message: String },
    /// A failure. With `will_retry` the turn goes on.
    Error {
        failure: Failure,
        will_retry: bool,
        /// Number of the retry about to run.
        #[serde(skip_serializing_if = "Option::is_none")]
        attempt: Option<u32>,
        #[serde(skip_serializing_if = "Option::is_none")]
        max_attempts: Option<u32>,
    },
    /// The turn is over.
    TurnEnded {
        status: TurnStatus,
        #[serde(skip_serializing_if = "Option::is_none")]
        failure: Option<Failure>,
        /// The turn was stopped before the provider recorded the prompt.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        prompt_dropped: bool,
    },
}

/// How a turn ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TurnStatus {
    Completed,
    Interrupted,
    Failed,
}

/// A failure the user can be told about.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Failure {
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub details: Option<String>,
    /// Provider's own error code, for example `usageLimitExceeded`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub http_status: Option<u16>,
    pub class: FailureClass,
    /// When a usage limit resets, as an RFC 3339 time.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reset_at: Option<String>,
}

/// The kind of a [`Failure`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FailureClass {
    UsageLimit,
    TransportError,
    ProviderError,
    /// The provider refused the account or asks it to sign in.
    PermissionError,
}

/// One usage allowance window.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageWindow {
    pub id: String,
    pub kind: UsageWindowKind,
    pub label: String,
    pub used_percent: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub window_duration_mins: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resets_at: Option<String>,
}

/// Length class of a [`UsageWindow`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UsageWindowKind {
    Session,
    Weekly,
    Monthly,
}

/// Severity of a [`EventKind::Notice`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NoticeLevel {
    Info,
    Warning,
}

/// One tool call.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolCall {
    pub item_id: String,
    pub status: ToolStatus,
    pub tool: Tool,
}

/// State of a tool call.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToolStatus {
    Running,
    Completed,
    Failed,
    Declined,
    Interrupted,
    /// The turn ended without saying how the call went.
    Cancelled,
}

/// What a tool call does.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
pub enum Tool {
    Command {
        command: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        cwd: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        output: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        exit_code: Option<i32>,
    },
    FileChange {
        changes: Vec<FileChange>,
        /// The diff to show: the one diff of a plain edit, else a Git patch of all files.
        patch: String,
    },
    Mcp {
        server: String,
        tool: String,
        input: Value,
        #[serde(skip_serializing_if = "Option::is_none")]
        output: Option<Value>,
    },
    /// Any other tool the provider names.
    Other {
        name: String,
        input: Value,
        #[serde(skip_serializing_if = "Option::is_none")]
        output: Option<Value>,
    },
    WebSearch {
        queries: Vec<String>,
    },
    /// The provider started or talked to one of its own subagents.
    Subagent {
        name: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        prompt: Option<String>,
        thread_ids: Vec<String>,
    },
    /// The provider summarised the conversation to free context.
    Compaction,
}

/// One file a [`Tool::FileChange`] touches.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileChange {
    pub path: String,
    pub operation: FileOperation,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub move_path: Option<String>,
    /// Unified diff, or the whole content for a new or deleted file.
    pub diff: String,
}

/// What happened to a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FileOperation {
    Add,
    Delete,
    Update,
}

/// One step of an agent's to-do list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TodoStep {
    pub text: String,
    pub status: StepStatus,
}

/// Progress of a [`TodoStep`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StepStatus {
    Pending,
    Running,
    Completed,
}

/// What an approval is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ApprovalKind {
    Command,
    FileRead,
    FileChange,
    Permissions,
    /// An MCP server asks the user to confirm something.
    McpElicitation,
}

/// The user's answer to an approval.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Decision {
    Accept,
    AcceptForSession,
    AcceptAlways,
    Decline,
    Cancel,
}

/// One button the user can press.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApprovalOption {
    pub decision: Decision,
    pub label: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub warning: Option<String>,
}

/// A pending approval.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApprovalRequest {
    pub request_id: String,
    /// Tool call the approval belongs to, when there is one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub item_id: Option<String>,
    pub kind: ApprovalKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prompt: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub app_name: Option<String>,
    /// The MCP tool a tool-call confirmation is about, when "always" can be remembered.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mcp: Option<McpTool>,
    /// Empty means the standard accept / accept for session / decline buttons.
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub options: Vec<ApprovalOption>,
}

/// A tool of an MCP server.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct McpTool {
    pub server: String,
    pub tool: String,
}

/// A pending set of questions.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QuestionRequest {
    pub request_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub item_id: Option<String>,
    pub questions: Vec<Question>,
    /// Answers go to the provider as the next message, not through the request.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub reply_by_message: bool,
}

/// One question.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Question {
    pub id: String,
    pub header: String,
    pub question: String,
    pub options: Vec<QuestionOption>,
    #[serde(default)]
    pub multi_select: bool,
    /// `false` means only the listed options are valid answers.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub allow_custom_answer: Option<bool>,
    /// Whether an answer must be given.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub required: Option<bool>,
    /// Fewest options a multi-select answer may hold.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub min_selections: Option<u32>,
}

/// One choice of a [`Question`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuestionOption {
    pub label: String,
    pub description: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
}

/// Token usage of a thread, with the field names clients already read.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TokenUsage {
    pub used_tokens: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub total_processed_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub input_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cached_input_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reasoning_output_tokens: Option<u64>,
}
