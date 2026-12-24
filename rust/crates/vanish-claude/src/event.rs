//! The provider-neutral events a session produces.

use serde_json::Value;

use crate::workflow::Workflow;

/// How the id of an [`Event::Notice`] about a held message from another session begins.
pub const PEER_HOLD: &str = "peer-message-hold";

/// One thing that happened. Events with an `id` are upserts: a later event with the same id
/// replaces the earlier one.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    /// Streamed piece of assistant text or thinking.
    Delta {
        id: String,
        parent: Option<String>,
        channel: Channel,
        text: String,
    },
    /// A finished (or cut off) block of assistant text or thinking.
    Block {
        id: String,
        parent: Option<String>,
        channel: Channel,
        text: String,
        status: Status,
    },
    /// A tool call, sent when it starts, when its input completes and when it ends.
    Tool(ToolCall),
    /// The agent asks to run a tool; answer with `Session::answer_permission`.
    Permission(PermissionRequest),
    /// The agent asks the user; answer with `Session::answer_question`.
    Question {
        id: u64,
        tool_id: String,
        questions: Vec<Question>,
    },
    /// An MCP server, a CLI dialog or a hook waits for `Session::answer`.
    Ask {
        id: u64,
        kind: AskKind,
        payload: Value,
    },
    /// The CLI withdrew a request; it needs no answer.
    Withdrawn { id: u64 },
    /// A message of an in-process MCP server; reply with `Session::reply_mcp`.
    Mcp { server: String, message: Value },
    /// A subagent or workflow and its current state.
    Subagent(Subagent),
    /// The `usage` object of the main agent's request that streams now; `start` marks a new
    /// request.
    Usage { usage: Value, start: bool },
    /// What became of a prompt or steer sent with a `uuid`: the program started on it, or
    /// dropped it unread. `before_result` when it said so before the turn's result.
    /// The result that follows ends a turn something else began; a sent prompt is still to be
    /// answered.
    OtherTurn,
    /// The process's first init message, after its `SessionStart` hooks.
    Started,
    /// What the user might type next, predicted once a turn has ended.
    PromptSuggestion { text: String },
    /// A plugin's pane in the program's own terminal waits for the user, holding the turn.
    PaneFocus { plugin: String },
    /// The program went over to another model by itself, such as after a refusal.
    ModelSwitched { from: String, to: String },
    /// The session the program keeps the conversation in, as an init message names it: at the
    /// first one and whenever it changes, such as after `/clear`.
    Session { id: String },
    /// The `Stop` hooks blocked too often, so the turn ends without their last check.
    StopHookGaveUp,
    PromptState {
        uuid: String,
        read: bool,
        before_result: bool,
    },
    /// A whole message of the main agent: where its conversation can be resumed or forked, and
    /// the model it came from.
    AssistantMessage { uuid: String, model: Option<String> },
    /// A `result` message as the program sent it, also one that ends no turn here, such as that of
    /// a segment a steer cut off.
    ResultMessage(Value),
    /// Background work that is no subagent, as the program reports it: started or ended.
    BackgroundTask(BackgroundTask),
    /// The program's own list of the background work that runs now.
    BackgroundTasks(Vec<BackgroundTask>),
    /// `/rename` changed the conversation's title.
    Renamed { title: String },
    /// The agent's to-do list.
    Todos(Vec<Todo>),
    /// A plan proposed in plan mode (markdown).
    Plan { id: String, markdown: String },
    /// Tokens currently in the context window.
    Context { used_tokens: u64 },
    /// What the CLI reports about a subscription limit.
    RateLimit(RateLimit),
    Compaction {
        id: String,
        status: Status,
        before_tokens: Option<u64>,
        after_tokens: Option<u64>,
    },
    /// A message for the user that is not part of the reply.
    Notice { id: String, message: String },
    /// The CLI is retrying an API request.
    Retry {
        attempt: u32,
        max_attempts: u32,
        delay_ms: u64,
        failure: Failure,
    },
    /// The turn is over.
    TurnEnd {
        status: Status,
        failure: Option<Failure>,
        usage: Option<Value>,
        total_cost_usd: Option<f64>,
    },
    /// A message type this crate does not know; it was skipped.
    Unknown { kind: String },
    /// The session is over. No further events follow.
    Closed { error: Option<String> },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Channel {
    Text,
    Thinking,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Running,
    Completed,
    Failed,
    Interrupted,
    Cancelled,
}

impl Status {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Completed => "completed",
            Self::Failed => "failed",
            Self::Interrupted => "interrupted",
            Self::Cancelled => "cancelled",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ToolCall {
    pub id: String,
    /// The `Agent` call of the subagent that made this call.
    pub parent: Option<String>,
    pub name: String,
    pub status: Status,
    pub input: Value,
    pub detail: ToolDetail,
    /// What to call it, when the CLI or the tool's MCP name says so.
    pub title: Option<String>,
    /// The MCP server a tool of someone else's integration belongs to.
    pub source: Option<ToolSource>,
    /// Why the tool did not run, as the CLI says, such as `user-rejected`.
    pub non_execution_kind: Option<String>,
}

/// A shell command or monitor the CLI runs beside the turn.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackgroundTask {
    pub task_id: String,
    /// The tool call that started it.
    pub tool_id: Option<String>,
    /// The CLI's task type, such as `local_bash`; empty when the report names none.
    pub task_type: String,
    pub description: String,
    /// The subagent whose own work this is.
    pub parent_task_id: Option<String>,
    pub status: Status,
    /// The CLI's words about how it ended.
    pub summary: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolSource {
    /// Stable per server: `mcp:<server>`.
    pub key: String,
    pub name: String,
    pub icon_url: Option<String>,
}

/// What a tool call means, for tools clients show specially.
#[derive(Debug, Clone, PartialEq)]
pub enum ToolDetail {
    Command {
        command: String,
        description: Option<String>,
        output: Option<String>,
        exit_code: Option<i64>,
    },
    FileChange {
        path: String,
        operation: Option<FileOperation>,
        /// A unified diff, or the error text of a failed change.
        diff: Option<String>,
    },
    WebSearch {
        patterns: Vec<String>,
        results: Vec<SearchResult>,
        output: Option<String>,
    },
    Other {
        output: Option<Value>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileOperation {
    Create,
    Edit,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchResult {
    pub title: String,
    pub url: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RequestKind {
    Command,
    FileRead,
    FileChange,
}

impl RequestKind {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Command => "command",
            Self::FileRead => "file-read",
            Self::FileChange => "file-change",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct PermissionRequest {
    pub id: u64,
    pub tool_id: String,
    pub tool: String,
    pub input: Value,
    pub kind: RequestKind,
    /// What to show the user: the command itself, else the CLI's own description.
    pub prompt: String,
    pub reason: Option<String>,
    /// False when the CLI forbids a standing grant for this request.
    pub can_allow_for_session: bool,
    /// An `ask` rule of the settings made the CLI ask.
    pub matched_ask_rule: bool,
    /// Set when a subagent asks.
    pub agent_id: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AskKind {
    Elicitation,
    UserDialog,
    Hook,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Question {
    pub header: String,
    /// The question; also the key of its answer.
    pub question: String,
    pub options: Vec<QuestionOption>,
    pub multi_select: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuestionOption {
    pub label: String,
    pub description: String,
    pub preview: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Subagent {
    pub task_id: String,
    /// The `Agent` call that launched it; child events name it as their parent.
    pub tool_id: Option<String>,
    /// The `Agent` call of the subagent that launched this one.
    pub parent_tool_id: Option<String>,
    pub title: String,
    pub prompt: Option<String>,
    pub progress: Option<String>,
    pub result: Option<String>,
    pub status: Status,
    pub model: Option<String>,
    pub effort: Option<String>,
    /// Set for a workflow.
    pub workflow: Option<Workflow>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Todo {
    pub text: String,
    pub status: TodoStatus,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TodoStatus {
    Pending,
    InProgress,
    Completed,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RateLimit {
    /// `allowed`, `allowed_warning` or `rejected`.
    pub status: String,
    /// The window, such as `five_hour` or `seven_day`.
    pub window: Option<String>,
    /// Seconds since the Unix epoch.
    pub resets_at: Option<i64>,
    pub utilization: Option<f64>,
    /// Rejected, with no overage to cover it: the turn waits for the reset.
    pub blocked: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FailureClass {
    UsageLimit,
    Provider,
    Transport,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure {
    pub class: FailureClass,
    pub message: String,
    pub code: Option<String>,
    pub retryable: Option<bool>,
    /// Seconds since the Unix epoch.
    pub resets_at: Option<i64>,
}
