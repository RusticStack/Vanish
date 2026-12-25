//! What the client reports to its caller.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq)]
pub struct Event {
    /// Native conversation the event belongs to; subagents have their own. Absent for
    /// events about the account or the process.
    pub thread_id: Option<String>,
    /// Native turn, when the provider names one.
    pub turn_id: Option<String>,
    pub kind: EventKind,
}

#[derive(Debug, Clone, PartialEq)]
pub enum EventKind {
    /// The provider waits for a yes or no. Answer it with its `request_id`.
    ApprovalRequested(ApprovalRequest),
    /// The provider waits for answers to questions. Answer it with its `request_id`.
    QuestionsAsked(QuestionRequest),
    /// The provider no longer waits for this request.
    RequestResolved { request_id: String },
    /// A sign-in the provider's own program ran has finished.
    LoginCompleted {
        login_id: Option<String>,
        success: bool,
        error: Option<String>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FailureClass {
    UsageLimit,
    TransportError,
    ProviderError,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum UsageWindowKind {
    Session,
    Weekly,
    Monthly,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum ApprovalKind {
    Command,
    FileRead,
    FileChange,
    /// An MCP server asks the user to confirm something.
    McpElicitation,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Decision {
    Accept,
    AcceptForSession,
    AcceptAlways,
    Decline,
    Cancel,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ApprovalOption {
    pub decision: Decision,
    pub label: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApprovalRequest {
    pub request_id: String,
    /// Tool call the approval belongs to, when there is one.
    pub item_id: Option<String>,
    pub kind: ApprovalKind,
    pub prompt: Option<String>,
    pub reason: Option<String>,
    pub app_name: Option<String>,
    /// The MCP tool a tool-call confirmation is about, when "always" can be remembered.
    pub mcp: Option<McpTool>,
    /// Empty means the standard accept / accept for session / decline buttons.
    pub options: Vec<ApprovalOption>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpTool {
    pub server: String,
    pub tool: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuestionRequest {
    pub request_id: String,
    pub item_id: Option<String>,
    pub questions: Vec<Question>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Question {
    pub id: String,
    pub header: String,
    pub question: String,
    pub options: Vec<QuestionOption>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct QuestionOption {
    pub label: String,
    pub description: String,
}
