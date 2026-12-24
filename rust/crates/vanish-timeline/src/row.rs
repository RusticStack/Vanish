//! The row types the chat screen draws. All values are ready to show; text is raw
//! Markdown where the screen renders Markdown.

use std::sync::Arc;

use vanish_contracts::{
    OrchestrationV2ProjectedTurnItem as ProjectedItem, OrchestrationV2ThreadReference,
    OrchestrationV2TurnItem as Item, WorktreeSetupSnapshot,
};

use crate::tool::own;

/// Shared text: cloning a row never copies it.
pub type Text = Arc<str>;

/// A turn item as the server sent it, shared between the timeline and its rows.
pub type Source = Arc<ProjectedItem>;

#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    /// Stable across updates; unique in the list.
    pub key: Text,
    /// The next row belongs to the same block of work: no gap between them.
    pub continues_work_log: bool,
    /// The newest turn item ordinal at or before this row, for history paging.
    pub history_end_ordinal: Option<u64>,
    pub kind: RowKind,
}

#[derive(Debug, Clone, PartialEq)]
pub enum RowKind {
    Message(Box<MessageRow>),
    /// The time and copy button of an answer, below the work that followed it.
    AssistantMeta(AssistantMetaRow),
    Work(WorkRow),
    WorkLive(Box<WorkLiveRow>),
    WorkToggle(Box<WorkToggleRow>),
    Thinking(ThinkingRow),
    Working(WorkingRow),
    ViewedImages(Vec<ViewedImage>),
    TurnFold(Box<TurnFoldRow>),
    AttemptFold(Box<AttemptFoldRow>),
    Compaction(Box<CompactionRow>),
    Event(Box<EventRow>),
    ProposedPlan(Box<ProposedPlanRow>),
    HtmlRender(HtmlRenderRow),
    /// A message the agent sent with `send_to_user`.
    SentMessage(Text),
    McpApp(Box<McpAppRow>),
    WorktreeSetup(Box<WorktreeSetupRow>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    User,
    Assistant,
}

/// Who wrote a user message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Author {
    You,
    Agent,
    Vanish,
    Automation,
}

/// The mark under a user message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Delivery {
    Failed,
    Cancelled,
    /// A steer the agent has not read yet.
    Unread,
    Delivered,
}

#[derive(Debug, Clone, PartialEq)]
pub struct MessageRow {
    pub role: Role,
    /// The message's turn item: attachments, context and ids are read from it.
    pub source: Source,
    /// Where the shown text starts in the item's text (a schedule prefix is hidden).
    pub text_start: usize,
    pub streaming: bool,
    /// Milliseconds since the epoch.
    pub created_at: i64,
    pub updated_at: i64,
    /// `3:42 PM` in the caller's time zone: when a prompt was sent, when an
    /// answer was last written.
    pub time: Text,
    pub author: Author,
    pub delivery: Option<Delivery>,
    /// The message was sent into a running turn.
    pub steer: bool,
    pub show_assistant_meta: bool,
    /// The meta line moved to a following [`RowKind::AssistantMeta`] row.
    pub assistant_meta_below: bool,
    /// Hide the "(empty response)" placeholder: the turn showed something else.
    pub suppress_empty_response: bool,
    pub show_copy_button: bool,
    pub copy_streaming: bool,
    /// The turn count a rewind to before this message goes back to.
    pub revert_turn_count: Option<u32>,
    pub grouped_with_next: bool,
    pub grouped_with_previous: bool,
    pub continues_steer: bool,
}

impl MessageRow {
    /// The text to show; empty for messages that are only attachments.
    #[must_use]
    pub fn text(&self) -> &str {
        let text = match &self.source.item {
            Item::UserMessage(item) => &item.text,
            Item::AssistantMessage(item) => &item.text,
            _ => return "",
        };
        text.get(self.text_start..).unwrap_or_default()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct AssistantMetaRow {
    pub source: Source,
    pub time: Text,
    pub show_copy_button: bool,
    pub copy_streaming: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Thinking,
    Tool,
    Info,
    Error,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolStatus {
    Idle,
    InProgress,
    Completed,
    Failed,
    Declined,
    Stopped,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    Bot,
    Brain,
    Browser,
    Check,
    ListTodo,
    CircleAlert,
    Computer,
    Code,
    Device,
    Eye,
    Globe,
    Hammer,
    MessageCircle,
    Search,
    SquarePen,
    Terminal,
    PullRequest,
    Vanish,
    Wrench,
    X,
    Zap,
}

/// Which surface a tool drives.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Surface {
    Browser,
    Computer,
}

/// The integration a tool belongs to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolSource {
    pub key: Text,
    pub name: Text,
    /// The icon reference as the server sent it.
    pub icon: Option<Arc<serde_json::Value>>,
}

/// One tool call, thought, notice or notification.
#[derive(Debug, Clone, PartialEq)]
pub struct WorkEntry {
    /// The turn item id.
    pub id: Text,
    /// The line to show.
    pub label: Text,
    pub icon: Icon,
    /// The icon the tool reported, drawn instead of `icon` when set.
    pub tool_icon: Option<Arc<serde_json::Value>>,
    pub tone: Tone,
    pub status: Option<ToolStatus>,
    /// The call failed; draw it as an error.
    pub failed: bool,
    /// Thoughts, tool calls and errors, as opposed to notices.
    pub tool_like: bool,
    /// Expanding the line shows something.
    pub expandable: bool,
    pub created_at: i64,
    pub surface: Option<Surface>,
    pub tool_source: Option<Arc<ToolSource>>,
    /// Changed files, relative to the workspace where possible.
    pub files: Vec<Text>,
    /// Set for an answered question.
    pub question: Option<Arc<QuestionCard>>,
    /// The pull request on GitHub, on rows about watching or linking one and on
    /// wakes it caused.
    pub link: Option<Text>,
    /// The turn item, for details the line does not show.
    pub source: Source,
}

impl WorkEntry {
    /// The other chat a finished tool call read, wrote to, started or stopped, and the environment
    /// it is in when the call names one.
    #[must_use]
    pub fn chat(&self) -> Option<(String, Option<String>)> {
        let Item::DynamicTool(tool) = &self.source.item else {
            return None;
        };
        let output = tool.output.as_ref().unwrap_or(&serde_json::Value::Null);
        let done = self.status == Some(ToolStatus::Completed);
        let chat = own::chat_of(tool.tool_name.as_deref()?, &tool.input, output)?;
        (done && chat.0 != tool.thread_id.as_str()).then_some(chat)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct QuestionCard {
    pub answers: Vec<QuestionAnswer>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct QuestionAnswer {
    pub id: Text,
    pub question: Text,
    pub answer: Text,
    /// `ChatAttachment` values as JSON.
    pub attachments: Vec<serde_json::Value>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct WorkRow {
    pub entries: Vec<Arc<WorkEntry>>,
    /// The entries of an open tool group.
    pub expanded_tool_group: bool,
    /// Replaces the label of the only entry.
    pub display_label: Option<Text>,
}

/// The line of the work in progress.
#[derive(Debug, Clone, PartialEq)]
pub struct WorkLiveRow {
    pub entry: Arc<WorkEntry>,
    /// `Running git`, `Reading src/a.rs`, ...
    pub label: Text,
    pub entries: Vec<Arc<WorkEntry>>,
    pub group_id: Text,
    pub expanded: bool,
    pub active: bool,
    /// The newest reasoning, as one plain line.
    pub thought: Option<Text>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SummaryKind {
    Reasoning,
    PullRequest,
    Command,
    Edit,
    Read,
    Search,
    CodeSearch,
    FileSearch,
    Browser,
    Device,
    ThreadCreate,
    DynamicTool,
    AgentTool,
    Tool,
    Update,
    Other,
    Mixed,
}

/// A collapsed group of tool calls.
#[derive(Debug, Clone, PartialEq)]
pub struct WorkToggleRow {
    pub group_id: Text,
    pub run_id: Option<Text>,
    pub hidden_count: usize,
    pub expanded: bool,
    pub created_at: i64,
    /// `Ran 3 commands and read 2 files`.
    pub summary: Text,
    pub summary_kind: SummaryKind,
    /// The icon the integration reported, as the server sent it.
    pub icon: Option<Arc<serde_json::Value>>,
    pub surface: Option<Surface>,
    pub tool_source: Option<Arc<ToolSource>>,
    pub has_failure: bool,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct ThinkingRow {
    /// `Waiting on 2 subagents`; `None` shows the plain thinking indicator.
    pub label: Option<Text>,
    /// The newest words of the agent, as one plain line, when their rows are hidden.
    pub preview: Option<Text>,
    /// Set when the line opens the failed tool call it follows.
    pub group_id: Option<Text>,
    pub expanded: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkingAgents {
    pub running: usize,
    pub group_id: Text,
    pub expanded: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct WorkingRow {
    /// Start of the work, for the ticking duration.
    pub started_at: Option<i64>,
    pub agents: Option<WorkingAgents>,
    pub compacting: bool,
    /// The chat's worktree is made; no agent works yet.
    pub preparing: bool,
    /// A setup script that still runs while the agent works.
    pub background_setup: Option<Arc<WorktreeSetupSnapshot>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ViewedImage {
    pub path: Text,
    pub pending: bool,
    pub dimensions: Option<(u64, u64)>,
}

/// The "Worked for 2m 5s" line that hides a finished turn's work.
#[derive(Debug, Clone, PartialEq)]
pub struct TurnFoldRow {
    /// The key to pass back in [`crate::View::expanded_run_ids`].
    pub fold_id: Text,
    pub created_at: i64,
    pub label: Text,
    pub expanded: bool,
    /// Subagents of the turn still running.
    pub running_agents: Option<usize>,
    /// Items whose output must be fetched when the fold opens.
    pub deferred_work_item_ids: Vec<Text>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AttemptFoldRow {
    pub run_id: Text,
    pub attempt_id: Text,
    pub label: Text,
    pub expanded: bool,
    pub deferred_work_item_ids: Vec<Text>,
}

/// A context compaction divider.
#[derive(Debug, Clone, PartialEq)]
pub struct CompactionRow {
    pub label: Text,
    /// Before and after, such as `("182K", "31K")`.
    pub token_counts: Option<(Text, Text)>,
    /// The line of the compaction that is running.
    pub active: bool,
    pub title: Option<Text>,
    pub compacted: bool,
    pub failed: bool,
    pub failure: Option<Text>,
    pub run_id: Option<Text>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentDisclosure {
    pub group_id: Text,
    /// Agents hidden while closed.
    pub count: usize,
    pub expanded: bool,
}

/// A fork, handoff, interrupt, subagent, secret, link or thread card.
#[derive(Debug, Clone, PartialEq)]
pub struct EventRow {
    pub source: Source,
    /// The headline, where it is plain text.
    pub label: Text,
    /// Set for subagent rows, one card per agent.
    pub subagents: Vec<Source>,
    pub agent_disclosure: Option<AgentDisclosure>,
    /// A thread the agent created, repeated as a card under its answer.
    pub resource_summary: bool,
    pub stopped_by: Option<Arc<OrchestrationV2ThreadReference>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlanStatus {
    Draft,
    Active,
    Completed,
    Superseded,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ProposedPlanRow {
    pub source: Source,
    pub plan_id: Text,
    pub status: PlanStatus,
    pub created_at: i64,
    pub time: Text,
}

#[derive(Debug, Clone, PartialEq)]
pub struct HtmlRenderRow {
    pub attachment_id: Text,
    pub title: Text,
    pub height: u32,
    /// Measured (width, height) pairs.
    pub heights: Vec<(u32, u32)>,
    /// Still pictures of the page, the widest first. Without any, only its title is shown.
    pub pictures: Vec<PagePicture>,
}

/// A picture of a page at double density.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PagePicture {
    pub attachment_id: Text,
    /// In CSS pixels, as the height.
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct McpAppRow {
    pub source_thread_id: Text,
    pub item_id: Text,
    /// Changes whenever the app must be reloaded.
    pub revision: Text,
    /// The app reference: `attachmentId`, `server`, `tool`, `resourceUri`,
    /// `csp`, `permissions`, `prefersBorder`.
    pub app: Arc<serde_json::Value>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct WorktreeSetupRow {
    pub snapshot: Arc<WorktreeSetupSnapshot>,
    /// Drawn inside the working indicator rather than on its own.
    pub embedded: bool,
}
