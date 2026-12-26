//! The rows as TSX draws them: every text is ready and every choice about a row is made here.

use std::collections::HashSet;

use nsh_core::prelude::*;
use serde::{Deserialize as _, Serialize};
use serde_json::Value;
use vanish_client::chat::{ChatData, handoff_sides, switch_label};
use vanish_client::contracts::{self, OrchestrationV2TurnItem as Item};
use vanish_timeline::{self as timeline, RowKind as Kind, SubagentRequest, Timeline};

use super::begin::ChatHandoff;
use super::chips;
use super::contexts::{ChatPromptContext, ChatPromptContextKind, contexts};
use super::detail::ChatDetail;
use super::mcp_icons::McpIcons;
use super::sign_in::{self, ChatSignIn};
use crate::sidebar::driver;
use crate::threads::Provider;

/// One row of a chat.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ChatRow {
    /// Stable and unique in the chat.
    pub key: SharedString,
    /// Points between this row and the next.
    pub gap: f64,
    /// What it shows.
    pub body: ChatRowBody,
}

/// What a row shows, by its `kind`.
#[derive(Debug, Clone, PartialEq, JsObject)]
#[prop(tag = "kind", content = "data")]
pub enum ChatRowBody {
    User(ChatPrompt),
    Answer(ChatAnswer),
    AnswerMeta(ChatAnswerMeta),
    /// Text the agent sent with its own tool.
    Sent(ChatSent),
    /// What the agents of a workflow do, in place of a first message.
    Script(ChatScript),
    Work(ChatWork),
    Live(ChatLive),
    Group(ChatGroup),
    /// The agent or its provider failed, or a usage limit was reached.
    Failure(ChatFailure),
    Thinking(ChatThinking),
    Working(ChatWorking),
    Images(ChatImages),
    TurnFold(ChatFold),
    AttemptFold(ChatFold),
    Marker(ChatMarker),
    Agents(ChatAgents),
    Plan(ChatPlan),
    Page(ChatPage),
    Setup(ChatSetup),
}

/// The pictures of rows, named as the app's icons.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PropEnum)]
pub enum ChatIcon {
    #[prop(rename = "app-window")]
    AppWindow,
    #[prop(rename = "arrow-right-left")]
    ArrowRightLeft,
    #[prop(rename = "bot")]
    Bot,
    #[prop(rename = "brain")]
    Brain,
    #[prop(rename = "check")]
    Check,
    #[prop(rename = "circle-alert")]
    CircleAlert,
    #[prop(rename = "circle-stop")]
    CircleStop,
    #[prop(rename = "code-2")]
    Code,
    #[prop(rename = "eye")]
    Eye,
    #[prop(rename = "git-fork")]
    GitFork,
    #[prop(rename = "git-pull-request")]
    PullRequest,
    #[prop(rename = "globe")]
    Globe,
    #[prop(rename = "hammer")]
    Hammer,
    #[prop(rename = "key-round")]
    Key,
    #[prop(rename = "list-todo")]
    ListTodo,
    #[prop(rename = "message-circle")]
    MessageCircle,
    #[prop(rename = "message-square")]
    MessageSquare,
    #[prop(rename = "minimize-2")]
    Minimize,
    #[prop(rename = "monitor-up")]
    MonitorUp,
    #[prop(rename = "search")]
    Search,
    #[prop(rename = "smartphone")]
    Smartphone,
    #[prop(rename = "square-pen")]
    SquarePen,
    #[prop(rename = "terminal")]
    Terminal,
    #[prop(rename = "wrench")]
    Wrench,
    #[prop(rename = "zap")]
    Zap,
}

/// A time as it stands on a row, and in full for its tooltip.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ChatTime {
    /// `3:42 PM`, `yesterday at 3:42 PM`.
    pub short: SharedString,
    pub full: SharedString,
}

/// A link to another chat.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ChatLink {
    /// None on the server of this chat.
    pub server: Option<SharedString>,
    pub thread: SharedString,
    /// None when this app does not know the chat.
    pub title: Option<SharedString>,
}

/// Who wrote a message of the user's side.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PropEnum)]
pub enum ChatAuthor {
    You,
    Agent,
    Vanish,
    Automation,
}

/// A file that came with a message.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ChatFile {
    pub id: SharedString,
    pub name: SharedString,
    pub kind: ChatFileKind,
    /// `1.2 MB`.
    pub size: SharedString,
    /// It is a long text the user pasted, and its name says nothing.
    pub pasted: bool,
    pub shot: Option<ChatShot>,
}

/// The window a picture was taken of.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ChatShot {
    pub app: SharedString,
    pub window: SharedString,
    /// The app's icon, as a `data:` address.
    pub icon: Option<SharedString>,
    /// What the window told screen readers.
    pub text: Option<SharedString>,
    /// The window told screen readers something.
    pub read: bool,
}

/// How a file is shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PropEnum)]
pub enum ChatFileKind {
    Image,
    Video,
    Audio,
    File,
}

/// What became of a message sent into a running turn, or of one that was not sent.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ChatDelivery {
    pub steer: bool,
    /// `waiting to be read`, `Cancelled`, `Not sent`.
    pub note: Option<SharedString>,
    pub failed: bool,
    pub hint: SharedString,
}

/// A message of the user's side.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ChatPrompt {
    /// The message's id.
    pub id: SharedString,
    pub author: ChatAuthor,
    /// The chat an agent's message came from.
    pub sender: Option<ChatLink>,
    /// The scheduled task that sent it.
    pub task: Option<SharedString>,
    /// Markdown; empty when it is only files.
    pub text: SharedString,
    /// The first line, for a message that is shown folded.
    pub summary: SharedString,
    pub files: Vec<ChatFile>,
    /// What the text names with a link of its own, and what came beside it.
    pub contexts: Vec<ChatPromptContext>,
    pub time: ChatTime,
    pub delivery: Option<ChatDelivery>,
    /// The turn count a rewind to before this message goes back to.
    pub rewind_to: Option<f64>,
    /// `gpt-5.5 → gpt-5.5-mini`, when this message changed the model.
    pub model_switch: Option<SharedString>,
    /// The conversation started over with this message.
    pub fresh: bool,
    pub grouped_with_next: bool,
    pub grouped_with_previous: bool,
}

/// An answer of the agent.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ChatAnswer {
    /// The message's id.
    pub id: SharedString,
    /// Markdown.
    pub text: SharedString,
    pub streaming: bool,
    /// The answer ended and has no text, and nothing else says so.
    pub empty: bool,
    /// Of the pictures its text shows.
    pub sizes: Vec<ChatSize>,
    /// The line under it, when it stands there.
    pub meta: Option<ChatAnswerMeta>,
}

/// How large a picture is, in points.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ChatSize {
    /// Its address in the text.
    pub at: SharedString,
    pub width: f64,
    pub height: f64,
}

/// The line with the time and the actions of an answer.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ChatAnswerMeta {
    /// The answer's message id.
    pub id: SharedString,
    /// A state other than done, such as `interrupted`.
    pub badge: Option<SharedString>,
    pub time: Option<ChatTime>,
    pub can_copy: bool,
    /// The turn to fork from.
    pub fork_run: Option<SharedString>,
    /// The chat that has the turn, when this one took it over.
    pub fork_chat: Option<SharedString>,
    pub can_reply: bool,
}

/// Text the agent sent to the user.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ChatSent {
    pub text: SharedString,
}

/// The script of an agent's workflow.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ChatScript {
    pub id: SharedString,
    pub text: SharedString,
    /// The model it changed, in words.
    pub model_switch: Option<SharedString>,
    /// The agent starts it without what was said before.
    pub fresh: bool,
}

/// Lines of work: tool calls, thoughts and notices.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ChatWork {
    pub lines: Vec<ChatLine>,
    /// They belong to an open group.
    pub grouped: bool,
    /// The group has nothing but thoughts: their Markdown is shown instead of lines.
    pub thoughts: bool,
    /// One of these thoughts still goes on.
    pub thinking: bool,
}

/// A picture a tool has of its own, drawn in place of the icon.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ChatLogo {
    pub url: SharedString,
    /// Another one for a dark window.
    pub dark: Option<SharedString>,
}

/// How a line of work looks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PropEnum)]
pub enum ChatLineLook {
    /// A tool call or a thought.
    Quiet,
    /// A tool call that failed.
    FailedCall,
    /// Something for the user to read.
    Notice,
    Warning,
    Error,
}

/// One line of work.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ChatLine {
    pub id: SharedString,
    pub label: SharedString,
    pub icon: ChatIcon,
    pub logo: Option<ChatLogo>,
    pub look: ChatLineLook,
    /// The answer after an answered question.
    pub answer: Option<SharedString>,
    pub time: Option<ChatTime>,
    pub expandable: bool,
    pub open: bool,
    /// What an open line shows.
    pub detail: Option<ChatDetail>,
    /// A pull request on GitHub.
    pub link: Option<SharedString>,
    /// Chats the line is about.
    pub chats: Vec<ChatLink>,
    /// Words before the chats: `answered by`.
    pub before_chats: Option<SharedString>,
    /// The subagent whose end the line tells, drawn in place of the line.
    pub agent: Option<ChatAgent>,
    pub sign_in: Option<ChatSignIn>,
}

/// Why a turn ended early.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ChatFailure {
    pub label: SharedString,
    /// The provider's own words.
    pub message: Option<SharedString>,
    /// A usage limit: waiting helps, nothing is broken.
    pub limit: bool,
    pub time: ChatTime,
    /// Where the provider wants the account verified.
    pub verify_url: Option<SharedString>,
    /// The run whose workspace can be prepared again.
    pub retry_run: Option<SharedString>,
}

/// The line of the work in progress.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ChatLive {
    pub group: SharedString,
    pub label: SharedString,
    /// The label in words, where on screen a sign stands for the verb.
    pub spoken: SharedString,
    pub icon: ChatIcon,
    pub logo: Option<ChatLogo>,
    pub failed: bool,
    pub active: bool,
    pub open: bool,
    /// The newest thought, as plain text.
    pub thought: Option<SharedString>,
}

/// The head of a group of tool calls.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ChatGroup {
    pub group: SharedString,
    pub label: SharedString,
    pub icon: ChatIcon,
    pub logo: Option<ChatLogo>,
    pub time: ChatTime,
    pub failed: bool,
    pub open: bool,
}

/// The agent works and nothing else says so.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ChatThinking {
    /// `Waiting on 2 subagents`; none for plain thinking.
    pub label: Option<SharedString>,
    /// The agent's newest words, when the chat shows final answers only.
    pub preview: Option<SharedString>,
    pub group: Option<SharedString>,
    pub open: bool,
}

/// The line under a turn that is running.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ChatWorking {
    /// Epoch milliseconds of the server.
    pub started_at: Option<f64>,
    pub compacting: bool,
    /// The chat's worktree is made; no agent works yet.
    pub preparing: bool,
    /// The setup script that still runs beside the agent.
    pub setup: Option<ChatSetup>,
    /// Subagents that work, and the group that shows them.
    pub agents: Option<f64>,
    pub group: Option<SharedString>,
    pub open: bool,
}

/// Images the agent looked at.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ChatImages {
    pub images: Vec<ChatViewedImage>,
}

/// One of them.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ChatViewedImage {
    pub path: SharedString,
    pub pending: bool,
    pub width: Option<f64>,
    pub height: Option<f64>,
}

/// The line that hides a finished turn's work.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ChatFold {
    pub fold: SharedString,
    /// `Worked for 2m 5s`.
    pub label: SharedString,
    pub open: bool,
    /// Subagents of the turn that still work.
    pub agents: f64,
}

/// A line that marks a place in the chat: a fork, a handoff, a compaction, a stop.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ChatMarker {
    pub icon: ChatIcon,
    pub label: SharedString,
    /// Quieter words after the label.
    pub detail: Option<SharedString>,
    /// The models that handed the chat over.
    pub handoff: Option<ChatHandoff>,
    pub failed: bool,
    /// The chat a press opens.
    pub chat: Option<ChatLink>,
    /// What the press does: `Open source conversation`.
    pub action: Option<SharedString>,
    /// The chat's name is part of the line: it is what stopped the run.
    pub named: bool,
    /// Drawn as a card with a button.
    pub card: bool,
    /// The run whose workspace can be prepared again.
    pub retry_run: Option<SharedString>,
}

/// Subagents the agent started.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ChatAgents {
    pub agents: Vec<ChatAgent>,
    /// The group that shows the rest.
    pub group: Option<SharedString>,
    pub hidden: f64,
    pub open: bool,
}

/// How a subagent is doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PropEnum)]
pub enum ChatAgentState {
    Queued,
    Running,
    Waiting,
    Idle,
    Completed,
    Failed,
    Stopped,
}

/// One subagent.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ChatAgent {
    pub id: SharedString,
    pub title: SharedString,
    pub provider: Option<Provider>,
    pub state: ChatAgentState,
    /// `Needs approval` or `Needs input`.
    pub needs: Option<SharedString>,
    /// Its progress or its result, in one line.
    pub detail: Option<SharedString>,
    /// What happened to it and when, in a line about that: `Finished 09:41`.
    pub event: Option<SharedString>,
    pub started_at: Option<f64>,
    pub ended_at: Option<f64>,
    pub thread: Option<SharedString>,
    /// The server that has its chat, when it is another one.
    pub server: Option<SharedString>,
}

/// A plan the agent proposes.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ChatPlan {
    pub id: SharedString,
    pub title: SharedString,
    /// Markdown without the title.
    pub text: SharedString,
    pub streaming: bool,
    /// It is long: folded until the user opens it.
    pub foldable: bool,
}

/// A web page the agent made.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ChatPage {
    pub attachment: SharedString,
    pub title: SharedString,
    /// What it looks like, for columns of different width. None while the server cannot take any.
    pub pictures: Vec<ChatPagePicture>,
}

/// A picture of a page on a clear ground.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ChatPagePicture {
    pub attachment: SharedString,
    /// In points.
    pub width: f64,
    pub height: f64,
}

/// How a worktree setup stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PropEnum)]
pub enum ChatSetupPhase {
    Running,
    Done,
    Failed,
    Cancelled,
}

/// How one step of it stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PropEnum)]
pub enum ChatStageStatus {
    Pending,
    Running,
    Done,
    Skipped,
    Warning,
    Failed,
}

/// One step of a worktree setup.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ChatSetupStage {
    pub label: SharedString,
    pub status: ChatStageStatus,
    pub detail: Option<SharedString>,
    pub percent: Option<f64>,
    pub started_at: Option<f64>,
    pub ended_at: Option<f64>,
    /// The last lines it printed.
    pub output: Vec<SharedString>,
}

/// The new worktree that is prepared for the chat.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ChatSetup {
    pub phase: ChatSetupPhase,
    /// The agent works already.
    pub embedded: bool,
    /// The project is still checked: too early to cancel.
    pub checking: bool,
    /// The chat can go on in the project's own folder instead.
    pub can_go_local: bool,
    pub script_started: bool,
    pub script_failed: bool,
    pub stages: Vec<ChatSetupStage>,
    pub error: Option<SharedString>,
    pub branch: Option<SharedString>,
    pub base: Option<SharedString>,
    pub path: Option<SharedString>,
    /// The command of the setup script, and the terminal it runs in.
    pub script: Option<SharedString>,
    pub terminal: Option<SharedString>,
    pub started_at: Option<f64>,
    pub ended_at: Option<f64>,
}

/// How the newest turn of a chat stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PropEnum)]
pub enum ChatTurn {
    Working,
    NeedsApproval,
    NeedsInput,
    Done,
    Failed,
    Stopped,
}

/// How the newest turn stands, from its run's id and status, and the request or run that says so.
pub fn turn(
    data: &ChatData,
    latest: Option<&(String, contracts::OrchestrationV2RunStatus)>,
) -> Option<(ChatTurn, String)> {
    use contracts::OrchestrationV2RunStatus as RunStatus;
    let pending = data
        .runtime_requests
        .values()
        .filter(|request| request.status.as_str() == "pending");
    let mut approval = None;
    for request in pending {
        let id = || request.id.as_str().to_owned();
        match request.kind.as_str() {
            "user_input" | "mcp_elicitation" => return Some((ChatTurn::NeedsInput, id())),
            "auth_refresh" | "dynamic_tool_call" => {}
            _ => approval = approval.or_else(|| Some(id())),
        }
    }
    if let Some(request) = approval {
        return Some((ChatTurn::NeedsApproval, request));
    }
    let (run, status) = latest?;
    let turn = match status {
        RunStatus::Completed => ChatTurn::Done,
        RunStatus::Failed => ChatTurn::Failed,
        RunStatus::Interrupted | RunStatus::Cancelled => ChatTurn::Stopped,
        RunStatus::RolledBack => return None,
        _ => ChatTurn::Working,
    };
    Some((turn, run.clone()))
}

fn marker(label: &str) -> ChatMarker {
    ChatMarker {
        icon: ChatIcon::MessageSquare,
        label: shared(label),
        detail: None,
        handoff: None,
        failed: false,
        chat: None,
        action: None,
        named: false,
        card: false,
        retry_run: None,
    }
}

/// Whether a message is the one that a chat moved from another machine begins with here.
fn moved(item: &contracts::OrchestrationV2TurnItemUserMessage) -> bool {
    let id = item.message_id.as_str().strip_prefix("thread:import:");
    let id = id.and_then(|id| id.strip_suffix(":continue"));
    let hex = |id: &str| !id.is_empty() && id.bytes().all(|byte| byte.is_ascii_hexdigit());
    item.linked_sender.is_some() && id.is_some_and(hex)
}

/// What became of an agent's wish to link another machine.
fn link_request(
    request: &contracts::OrchestrationV2TurnItemLinkRequest,
    elsewhere: bool,
) -> SharedString {
    match wire(&request.link_status).as_str() {
        "pending" if elsewhere => "Waiting for an answer in the original thread".into(),
        "pending" => "Waiting for an answer".into(),
        "linked" => {
            let machine = request.linked_label.as_ref().or(request.url.as_ref());
            let mut said = format!("Linked {}", machine.map_or("a machine", String::as_str));
            let access = request.linked_access.as_ref().map(wire);
            let access = access.map(|access| match access.as_str() {
                "read-only" => "Read only",
                "approval-required" => "Supervised",
                "auto-accept-edits" => "Auto-accept edits",
                "auto" => "Auto",
                _ => "Full access",
            });
            if let Some(access) = access {
                said.push_str(" · ");
                said.push_str(access);
            }
            shared(said)
        }
        "declined" => "Declined".into(),
        "failed" => {
            let why = request.failure.as_deref();
            shared(format!(
                "Could not link: {}",
                why.unwrap_or("the other environment refused")
            ))
        }
        _ => "Request ended".into(),
    }
}

/// What the server's find and the rows call an item: a message by its own id.
pub fn entry_id(source: &timeline::Source) -> &str {
    match &source.item {
        Item::UserMessage(message) => message.message_id.as_str(),
        Item::AssistantMessage(message) => message.message_id.as_str(),
        _ => source.source_item_id.as_str(),
    }
}

/// Whether a row shows an item, named as [`entry_id`] does.
pub fn shows(kind: &Kind, item: &str) -> bool {
    let is = |source: &timeline::Source| entry_id(source) == item;
    match kind {
        Kind::Message(message) => is(&message.source),
        Kind::Work(work) => work.entries.iter().any(|entry| is(&entry.source)),
        Kind::WorkLive(live) => live.entries.iter().any(|entry| is(&entry.source)),
        Kind::Event(event) => is(&event.source) || event.subagents.iter().any(is),
        Kind::ProposedPlan(plan) => is(&plan.source),
        _ => false,
    }
}

/// What a row needs besides itself to be put into words.
pub struct Context<'a> {
    /// The accounts of the server, which name the models.
    pub providers: &'a [contracts::ServerProvider],
    pub timeline: &'a Timeline,
    /// Lines the user opened.
    pub opened: &'a HashSet<String>,
    /// Epoch milliseconds.
    pub now: i64,
    /// The name of the user's time zone.
    pub zone: &'a str,
    /// Chats of subagents that wait for the user.
    pub requests: &'a [(String, SubagentRequest)],
    /// The run whose workspace can be prepared again.
    pub retry_run: Option<&'a str>,
    /// The chat can start again without its worktree.
    pub can_go_local: bool,
    /// The title of a chat this app knows.
    pub title_of: &'a dyn Fn(&str) -> Option<String>,
    /// The server of an environment, when it is not the one of this chat.
    pub server_of: &'a dyn Fn(&str) -> Option<SharedString>,
    /// What an open line shows.
    pub detail_of: &'a dyn Fn(&timeline::WorkEntry) -> ChatDetail,
    pub mcp_icons: &'a McpIcons,
}

pub fn shared(text: impl AsRef<str>) -> SharedString {
    SharedString::from(text.as_ref().to_owned())
}

/// A count or a time as JavaScript has numbers.
#[allow(clippy::cast_precision_loss)]
pub fn number(value: impl TryInto<i64>) -> f64 {
    value.try_into().unwrap_or(i64::MAX) as f64
}

/// The word the protocol has for a value.
pub fn wire(value: &impl Serialize) -> String {
    match serde_json::to_value(value) {
        Ok(Value::String(word)) => word,
        _ => String::new(),
    }
}

pub fn millis(at: Option<&str>) -> Option<f64> {
    let at = contracts::DateTimeUtc::parse(at?)?;
    Some(number(at.epoch_millis()))
}

pub fn started_at(item: &Item) -> Option<contracts::DateTimeUtc> {
    match item {
        Item::Notification(v) => v.started_at,
        Item::UserMessage(v) => v.started_at,
        Item::AssistantMessage(v) => v.started_at,
        Item::Reasoning(v) => v.started_at,
        Item::ProposedPlan(v) => v.started_at,
        Item::TodoList(v) => v.started_at,
        Item::UserInputRequest(v) => v.started_at,
        Item::FileChange(v) => v.started_at,
        Item::CommandExecution(v) => v.started_at,
        Item::FileSearch(v) => v.started_at,
        Item::WebSearch(v) => v.started_at,
        Item::ApprovalRequest(v) => v.started_at,
        Item::Checkpoint(v) => v.started_at,
        Item::RunInterruptRequest(v) => v.started_at,
        Item::RunInterruptResult(v) => v.started_at,
        Item::SystemNotice(v) => v.started_at,
        Item::Error(v) => v.started_at,
        Item::Compaction(v) => v.started_at,
        Item::Handoff(v) => v.started_at,
        Item::Fork(v) => v.started_at,
        Item::ThreadCreated(v) => v.started_at,
        Item::SecretRequest(v) => v.started_at,
        Item::LinkRequest(v) => v.started_at,
        Item::HandoffRequest(v) => v.started_at,
        Item::Subagent(v) => v.started_at,
        Item::DynamicTool(v) => v.started_at,
    }
}

impl Context<'_> {
    fn time(&self, at: i64) -> ChatTime {
        ChatTime {
            short: shared(self.timeline.format_day_aware_time(at, self.now)),
            full: shared(self.timeline.format_time_with_date(at)),
        }
    }

    fn chat(&self, thread: &str) -> ChatLink {
        ChatLink {
            server: None,
            thread: shared(thread),
            title: (self.title_of)(thread).map(shared),
        }
    }

    /// A row of the timeline as TSX draws it.
    pub fn row(&self, row: &timeline::Row) -> ChatRow {
        ChatRow {
            key: shared(&row.key),
            gap: gap(row),
            body: self.body(&row.kind),
        }
    }

    fn body(&self, kind: &Kind) -> ChatRowBody {
        match kind {
            Kind::Message(message) if message.role == timeline::Role::User => {
                match &message.source.item {
                    Item::UserMessage(item) if item.workflow_script == Some(true) => {
                        ChatRowBody::Script(ChatScript {
                            id: shared(item.message_id.as_str()),
                            text: shared(item.text.trim_end()),
                            model_switch: self.model_switch(item),
                            fresh: item.fresh_context == Some(true),
                        })
                    }
                    Item::UserMessage(item) if moved(item) => ChatRowBody::Marker(ChatMarker {
                        icon: ChatIcon::MonitorUp,
                        detail: Some("from another machine".into()),
                        chat: item.linked_sender.as_ref().map(|from| self.sender(from)),
                        action: Some("Open original thread".into()),
                        ..marker("Thread moved")
                    }),
                    _ => ChatRowBody::User(self.prompt(message)),
                }
            }
            Kind::Message(message) => ChatRowBody::Answer(self.answer(message)),
            Kind::AssistantMeta(meta) => ChatRowBody::AnswerMeta(
                self.meta(&meta.source, meta.show_copy_button && !meta.copy_streaming),
            ),
            Kind::SentMessage(text) => ChatRowBody::Sent(ChatSent { text: shared(text) }),
            Kind::Work(work) => match self.failure(work) {
                Some(failure) => ChatRowBody::Failure(failure),
                None => {
                    let thoughts = work.expanded_tool_group
                        && work
                            .entries
                            .iter()
                            .all(|entry| matches!(entry.source.item, Item::Reasoning(_)));
                    let lines = work.entries.iter().map(|entry| {
                        let mut line = self.line(entry, work.display_label.as_deref());
                        if thoughts {
                            line.detail = Some((self.detail_of)(entry));
                        }
                        line
                    });
                    ChatRowBody::Work(ChatWork {
                        lines: lines.collect(),
                        grouped: work.expanded_tool_group,
                        thoughts,
                        thinking: thoughts
                            && work.entries.iter().any(|entry| {
                                entry.status == Some(timeline::ToolStatus::InProgress)
                            }),
                    })
                }
            },
            Kind::WorkLive(live) => ChatRowBody::Live(ChatLive {
                group: shared(&live.group_id),
                spoken: spoken(&live.entry.source.item, &live.label),
                // The thought stands above the line, which says that it goes on.
                label: match (&live.thought, &live.entry.source.item) {
                    (Some(_), Item::Reasoning(_)) if !live.expanded => {
                        if live.active { "Thinking" } else { "Thought" }.into()
                    }
                    _ => shared(&live.label),
                },
                icon: icon(live.entry.icon),
                logo: self.logo(
                    live.entry.tool_icon.as_deref(),
                    live.entry.tool_source.as_deref(),
                ),
                failed: live.entry.failed,
                active: live.active,
                open: live.expanded,
                thought: live.thought.as_ref().map(shared),
            }),
            Kind::WorkToggle(group) => ChatRowBody::Group(ChatGroup {
                group: shared(&group.group_id),
                label: shared(&group.summary),
                icon: summary_icon(group),
                logo: self.logo(group.icon.as_deref(), group.tool_source.as_deref()),
                time: self.time(group.created_at),
                failed: group.has_failure,
                open: group.expanded,
            }),
            Kind::Thinking(thinking) => ChatRowBody::Thinking(ChatThinking {
                label: thinking.label.as_ref().map(shared),
                preview: thinking.preview.as_ref().map(shared),
                group: thinking.group_id.as_ref().map(shared),
                open: thinking.expanded,
            }),
            Kind::Working(working) => ChatRowBody::Working(ChatWorking {
                started_at: working.started_at.map(number),
                compacting: working.compacting,
                preparing: working.preparing,
                setup: working
                    .background_setup
                    .as_deref()
                    .map(|setup| setup_row(setup, true)),
                agents: working
                    .agents
                    .as_ref()
                    .map(|agents| number(agents.running as i64)),
                group: working
                    .agents
                    .as_ref()
                    .map(|agents| shared(&agents.group_id)),
                open: working
                    .agents
                    .as_ref()
                    .is_some_and(|agents| agents.expanded),
            }),
            Kind::ViewedImages(images) => ChatRowBody::Images(ChatImages {
                images: images
                    .iter()
                    .map(|image| ChatViewedImage {
                        path: shared(&image.path),
                        pending: image.pending,
                        width: image.dimensions.map(|(width, _)| number(width)),
                        height: image.dimensions.map(|(_, height)| number(height)),
                    })
                    .collect(),
            }),
            Kind::TurnFold(fold) => ChatRowBody::TurnFold(ChatFold {
                fold: shared(&fold.fold_id),
                label: shared(&fold.label),
                open: fold.expanded,
                agents: number(fold.running_agents.unwrap_or(0) as i64),
            }),
            Kind::AttemptFold(fold) => ChatRowBody::AttemptFold(ChatFold {
                fold: shared(&fold.attempt_id),
                label: shared(&fold.label),
                open: fold.expanded,
                agents: 0.0,
            }),
            Kind::Compaction(compaction) => ChatRowBody::Marker(compaction_marker(compaction)),
            Kind::Event(event) => self.event(event),
            Kind::ProposedPlan(plan) => ChatRowBody::Plan(plan_row(plan)),
            Kind::HtmlRender(page) => ChatRowBody::Page(ChatPage {
                attachment: shared(&page.attachment_id),
                title: shared(&page.title),
                pictures: pictures_of(page),
            }),
            Kind::WorktreeSetup(setup) => ChatRowBody::Setup(ChatSetup {
                can_go_local: self.can_go_local && !setup.embedded,
                ..setup_row(&setup.snapshot, setup.embedded)
            }),
        }
    }

    fn prompt(&self, message: &timeline::MessageRow) -> ChatPrompt {
        let text = message.text();
        let mut prompt = ChatPrompt {
            id: SharedString::default(),
            author: match message.author {
                timeline::Author::You => ChatAuthor::You,
                timeline::Author::Agent => ChatAuthor::Agent,
                timeline::Author::Vanish => ChatAuthor::Vanish,
                timeline::Author::Automation => ChatAuthor::Automation,
            },
            sender: None,
            task: None,
            text: shared(text),
            summary: shared(
                text.lines()
                    .map(str::trim)
                    .find(|line| !line.is_empty())
                    .map(chips::unlinked)
                    .unwrap_or_default(),
            ),
            files: Vec::new(),
            contexts: Vec::new(),
            time: self.time(message.created_at),
            delivery: delivery(message),
            rewind_to: message.revert_turn_count.map(number),
            model_switch: None,
            fresh: false,
            grouped_with_next: message.grouped_with_next,
            grouped_with_previous: message.grouped_with_previous,
        };
        let Item::UserMessage(item) = &message.source.item else {
            return prompt;
        };
        prompt.id = shared(item.message_id.as_str());
        prompt.files = item.attachments.iter().filter_map(file).collect();
        prompt.contexts = contexts(item.context.as_ref(), text, self.server_of);
        // The picture of an annotation stands on its card.
        let shots: Vec<&SharedString> = prompt
            .contexts
            .iter()
            .filter(|context| context.kind == ChatPromptContextKind::Annotation)
            .filter_map(|context| context.target.as_ref())
            .collect();
        prompt.files.retain(|file| !shots.contains(&&file.id));
        prompt.fresh = item.fresh_context == Some(true);
        prompt.task = item
            .scheduled_task_id
            .as_ref()
            .map(|id| shared(id.as_str()));
        prompt.sender = match (&item.sender_thread_id, &item.linked_sender) {
            (Some(thread), _) => Some(self.chat(thread.as_str())),
            (None, Some(sender)) => Some(self.sender(sender)),
            (None, None) => None,
        };
        prompt.model_switch = self.model_switch(item);
        prompt
    }

    /// The chat of another machine that wrote a message.
    fn sender(&self, sender: &contracts::OrchestrationV2LinkedSender) -> ChatLink {
        ChatLink {
            server: (self.server_of)(sender.environment_id.as_str()),
            thread: shared(sender.thread_id.as_str()),
            title: Some(shared(&sender.title)),
        }
    }

    fn model_switch(
        &self,
        item: &contracts::OrchestrationV2TurnItemUserMessage,
    ) -> Option<SharedString> {
        let switch = item.model_switch.as_ref()?;
        switch_label(self.providers, &switch.from, &switch.to).map(shared)
    }

    fn answer(&self, message: &timeline::MessageRow) -> ChatAnswer {
        let text = message.text();
        let id = match &message.source.item {
            Item::AssistantMessage(item) => item.message_id.as_str(),
            _ => "",
        };
        let interrupted = matches!(&message.source.item, Item::AssistantMessage(item) if wire(&item.status) == "interrupted");
        let meta = if message.show_assistant_meta && !message.assistant_meta_below {
            Some(self.meta(
                &message.source,
                message.show_copy_button && !message.copy_streaming,
            ))
        } else if interrupted && !message.assistant_meta_below {
            Some(ChatAnswerMeta {
                id: shared(id),
                badge: Some("interrupted".into()),
                time: None,
                can_copy: false,
                fork_run: None,
                fork_chat: None,
                can_reply: false,
            })
        } else {
            None
        };
        ChatAnswer {
            id: shared(id),
            text: shared(text),
            streaming: message.streaming,
            empty: text.trim().is_empty() && !message.streaming && !message.suppress_empty_response,
            sizes: match &message.source.item {
                Item::AssistantMessage(item) => {
                    let sizes = item.media_sizes.iter().flatten();
                    let size = |(at, size): (&String, &contracts::AssetImageDimensions)| ChatSize {
                        at: shared(at),
                        width: number(size.width),
                        height: number(size.height),
                    };
                    sizes.map(size).collect()
                }
                _ => Vec::new(),
            },
            meta,
        }
    }

    /// Whether a new chat can go on after this answer. A provider nobody knows about any more may.
    fn can_fork(&self, provider_thread: Option<&contracts::ProviderThreadId>) -> bool {
        let context = self.timeline.context();
        let mut threads = context.provider_threads.iter();
        let thread = threads.find(|one| Some(&one.id) == provider_thread);
        let session = thread.and_then(|thread| thread.provider_session_id.as_ref());
        let session = context
            .provider_sessions
            .iter()
            .find(|one| Some(&one.id) == session);
        session.is_none_or(|session| {
            let can = &session.capabilities;
            can.context.supports_full_thread_handoff
                || can.threads.can_fork_thread
                    && can.threads.can_fork_from_turn
                    && can.identity.native_thread_ids
                        == contracts::OrchestrationV2NativeRefStrength::Strong
        })
    }

    fn meta(&self, source: &timeline::Source, can_copy: bool) -> ChatAnswerMeta {
        let Item::AssistantMessage(answer) = &source.item else {
            return ChatAnswerMeta {
                id: SharedString::default(),
                badge: None,
                time: None,
                can_copy: false,
                fork_run: None,
                fork_chat: None,
                can_reply: false,
            };
        };
        let own = self.timeline.context().thread.as_ref();
        let inherited = own.is_some_and(|own| own.id != source.source_thread_id);
        let status = wire(&answer.status);
        let has_text = !answer.text.trim().is_empty();
        ChatAnswerMeta {
            id: shared(answer.message_id.as_str()),
            badge: (status != "completed").then(|| shared(&status)),
            time: (!answer.streaming).then(|| self.time(answer.updated_at.epoch_millis())),
            can_copy: can_copy && has_text,
            fork_run: answer
                .run_id
                .as_ref()
                .filter(|_| {
                    status == "completed" && self.can_fork(answer.provider_thread_id.as_ref())
                })
                .map(|run| shared(run.as_str())),
            fork_chat: inherited.then(|| shared(source.source_thread_id.as_str())),
            can_reply: has_text && !answer.streaming,
        }
    }

    fn line(&self, entry: &timeline::WorkEntry, display_label: Option<&str>) -> ChatLine {
        let open = entry.expandable && self.opened.contains(&*entry.id);
        let answer = entry.question.as_ref().map(|card| {
            let answers: Vec<&str> = card.answers.iter().map(|answer| &*answer.answer).collect();
            let answers = answers.join(" · ");
            if answers.replace(" · ", "").trim().is_empty() {
                let names = attached(&entry.source.item).join(", ");
                shared(if names.is_empty() {
                    "None selected"
                } else {
                    &names
                })
            } else {
                shared(answers)
            }
        });
        let question = entry
            .question
            .as_ref()
            .and_then(|card| card.answers.first());
        let label = display_label
            .or(question.map(|answer| &*answer.question))
            .unwrap_or(&entry.label);
        let notice = matches!(entry.source.item, Item::SystemNotice(_));
        let chats = self.chats_of(entry);
        let answered = matches!(entry.source.item, Item::UserInputRequest(_)) && !chats.is_empty();
        ChatLine {
            id: shared(&entry.id),
            label: shared(label),
            icon: icon(entry.icon),
            logo: self
                .logo(entry.tool_icon.as_deref(), entry.tool_source.as_deref())
                .filter(|_| !matches!(look(entry), ChatLineLook::Error | ChatLineLook::Warning)),
            look: look(entry),
            answer,
            time: (!notice).then(|| self.time(entry.created_at)),
            expandable: entry.expandable,
            open,
            detail: open.then(|| (self.detail_of)(entry)),
            link: entry.link.as_ref().map(shared),
            chats,
            before_chats: answered.then(|| "answered by".into()),
            agent: self.finished(&entry.source.item, entry.created_at),
            sign_in: sign_in::of(&entry.source.item, self.mcp_icons),
        }
    }

    /// A tool's own picture, or that of its MCP server.
    fn logo(
        &self,
        icon: Option<&Value>,
        source: Option<&timeline::ToolSource>,
    ) -> Option<ChatLogo> {
        logo(icon, source).or_else(|| {
            let url = self.mcp_icons.of_tool(source?)?;
            Some(ChatLogo { url, dark: None })
        })
    }

    /// The subagent a notice tells about.
    fn finished(&self, item: &Item, at: i64) -> Option<ChatAgent> {
        use contracts::OrchestrationV2NotificationSource as From;
        let Item::Notification(notice) = item else {
            return None;
        };
        let (child, tasks) = match &notice.source {
            From::Subagent(source) => (source.child_thread_id.as_ref()?, Vec::new()),
            From::DelegatedTask(source) => (
                source.child_thread_id.as_ref()?,
                source.task_ids.iter().map(|id| id.as_str()).collect(),
            ),
            _ => return None,
        };
        let source = self.timeline.subagent(child.as_str(), &tasks)?;
        let mut agent = self.agent(&source.item)?;
        agent.thread = Some(shared(child.as_str()));
        let (state, word) = match wire(&notice.outcome).as_str() {
            "failed" => (ChatAgentState::Failed, "Failed"),
            "cancelled" => (ChatAgentState::Stopped, "Stopped"),
            "updated" => (agent.state, "Updated"),
            "completed" => (ChatAgentState::Completed, "Finished"),
            _ => (agent.state, "Finished"),
        };
        // It went on after this was said: the line shows how it stands now.
        if agent.started_at.is_some_and(|started| started > number(at)) {
            return Some(agent);
        }
        agent.state = state;
        agent.event = Some(shared(format!("{word} {}", self.time(at).short)));
        Some(agent)
    }

    /// The chats a line names: those a notice is about, who answered a question, and the one a tool
    /// call read, wrote to or stopped.
    fn chats_of(&self, entry: &timeline::WorkEntry) -> Vec<ChatLink> {
        let named = |thread: &contracts::OrchestrationV2ThreadReference| {
            let environment = thread.environment_id.as_ref().map(|id| id.as_str());
            let title = thread.title.as_deref();
            self.chat_in(thread.thread_id.as_str(), environment, title)
        };
        match &entry.source.item {
            Item::Notification(notice) => notice.threads.iter().flatten().map(named).collect(),
            Item::UserInputRequest(request) => request.answered_by.iter().map(named).collect(),
            Item::ThreadCreated(created) => {
                let title = created.title.as_deref();
                vec![self.chat_in(created.target_thread_id.as_str(), None, title)]
            }
            _ => entry
                .chat()
                .map(|(thread, environment)| self.chat_in(&thread, environment.as_deref(), None))
                .into_iter()
                .collect(),
        }
    }

    fn chat_in(&self, thread: &str, environment: Option<&str>, title: Option<&str>) -> ChatLink {
        let server = environment.and_then(|environment| (self.server_of)(environment));
        let link = self.chat(thread);
        ChatLink {
            title: link
                .title
                .filter(|_| server.is_none())
                .or_else(|| title.filter(|title| !title.is_empty()).map(shared)),
            server,
            ..link
        }
    }

    fn event(&self, event: &timeline::EventRow) -> ChatRowBody {
        // One that failed or waits stands by itself, without a list.
        let alone = event.subagents.is_empty().then_some(&event.source);
        let agents: Vec<ChatAgent> = event
            .subagents
            .iter()
            .chain(alone)
            .filter_map(|source| self.agent(&source.item))
            .collect();
        if !agents.is_empty() {
            let disclosure = event.agent_disclosure.as_ref();
            return ChatRowBody::Agents(ChatAgents {
                agents,
                group: disclosure.map(|more| shared(&more.group_id)),
                hidden: disclosure.map_or(0.0, |more| number(more.count as i64)),
                open: disclosure.is_some_and(|more| more.expanded),
            });
        }
        let mut marker = marker(&event.label);
        // What a fork took over can only be answered where it was asked.
        let elsewhere = wire(&event.source.visibility) != "local";
        match &event.source.item {
            Item::Fork(fork) => {
                let source = serde_json::to_value(&fork.source).unwrap_or_default();
                let made_here = source["type"] != "run";
                let other = if made_here {
                    fork.target_thread_id.as_str()
                } else {
                    source["threadId"].as_str().unwrap_or_default()
                };
                marker.icon = ChatIcon::GitFork;
                marker.label = if made_here {
                    "Conversation fork"
                } else {
                    "Forked from conversation"
                }
                .into();
                marker.chat = Some(self.chat(other));
                marker.action = Some(
                    if made_here {
                        "Open fork"
                    } else {
                        "Open source conversation"
                    }
                    .into(),
                );
            }
            Item::Handoff(handoff) => {
                marker.icon = ChatIcon::ArrowRightLeft;
                marker.label = "Context handoff".into();
                let runs = &self.timeline.context().runs;
                marker.handoff = Some(handoff_sides(self.providers, handoff, runs).into());
            }
            Item::RunInterruptResult(result) => {
                marker.icon = ChatIcon::CircleStop;
                marker.label = "Run interrupted".into();
                marker.detail = Some(shared(&result.message)).filter(|text| !text.is_empty());
                marker.chat = event.stopped_by.as_ref().map(|by| {
                    let link = self.chat(by.thread_id.as_str());
                    ChatLink {
                        title: link.title.or_else(|| by.title.as_ref().map(shared)),
                        ..link
                    }
                });
                marker.action = marker.chat.as_ref().map(|_| "Open thread".into());
                marker.named = marker.chat.is_some();
                marker.retry_run = self.retry(result.run_id.as_ref());
            }
            Item::ThreadCreated(created) => {
                let title = created.title.as_deref().filter(|title| !title.is_empty());
                marker.label = match title {
                    Some(title) if !event.resource_summary => {
                        shared(format!("Created thread · {title}"))
                    }
                    Some(title) => shared(title),
                    None => "Created thread".into(),
                };
                marker.chat = Some(self.chat(created.target_thread_id.as_str()));
                marker.action = Some("Open chat".into());
                marker.card = event.resource_summary;
            }
            Item::SecretRequest(request) => {
                marker.icon = ChatIcon::Key;
                marker.label = shared(&request.label);
                marker.detail = Some(shared(match wire(&request.secret_status).as_str() {
                    "saved" => "Saved securely and kept private",
                    "declined" => "Declined",
                    "pending" if elsewhere => "Waiting for an answer in the original thread",
                    "pending" => "Waiting for an answer",
                    _ => "Request ended",
                }));
            }
            Item::HandoffRequest(request) => {
                marker.icon = ChatIcon::MonitorUp;
                marker.label = "Move this thread".into();
                marker.detail = Some(match wire(&request.handoff_status).as_str() {
                    "pending" if elsewhere => "Waiting in the original thread".into(),
                    "pending" => "Waiting for an answer".into(),
                    "accepted" => match &request.accepted_label {
                        Some(machine) => shared(format!("Accepted for {machine}")),
                        None => "Accepted".into(),
                    },
                    "declined" => "Declined".into(),
                    _ => "Closed".into(),
                });
            }
            Item::LinkRequest(request) => {
                marker.icon = ChatIcon::MonitorUp;
                marker.label = "Link a machine".into();
                marker.failed = wire(&request.link_status) == "failed";
                marker.detail = Some(link_request(request, elsewhere));
            }
            _ => {}
        }
        ChatRowBody::Marker(marker)
    }

    fn retry(&self, run: Option<&contracts::RunId>) -> Option<SharedString> {
        let run = run?.as_str();
        (self.retry_run == Some(run)).then(|| shared(run))
    }

    /// A failure that ended a turn; retries on the way are lines of work.
    fn failure(&self, work: &timeline::WorkRow) -> Option<ChatFailure> {
        let [entry] = work.entries.as_slice() else {
            return None;
        };
        let Item::Error(error) = &entry.source.item else {
            return None;
        };
        if wire(&error.status) != "failed" {
            return None;
        }
        let failure = &error.failure;
        let limit = wire(&failure.class) == "usage_limit";
        let reset = millis(failure.reset_at.as_ref().and_then(|at| at.as_deref()));
        #[allow(clippy::cast_possible_truncation)]
        let reset = reset.map(|at| self.timeline.format_day_aware_time(at as i64, self.now));
        let label = match (limit, reset) {
            (true, Some(time)) => {
                format!("Usage limit reached. Retry after {time} ({}).", self.zone)
            }
            (true, None) => "Usage limit reached.".to_owned(),
            (false, _) => entry.label.to_string(),
        };
        let message = Some(failure.message.trim())
            .filter(|text| !limit && !text.is_empty() && *text != label);
        Some(ChatFailure {
            label: shared(&label),
            message: message.map(shared),
            limit,
            time: self.time(entry.created_at),
            verify_url: failure
                .verification_url
                .as_ref()
                .filter(|url| url.starts_with("https://"))
                .map(shared),
            retry_run: self.retry(error.run_id.as_ref()),
        })
    }

    fn agent(&self, item: &Item) -> Option<ChatAgent> {
        let Item::Subagent(agent) = item else {
            return None;
        };
        let child = agent.child_thread_id.as_ref().map(|id| id.as_str());
        let request = self
            .requests
            .iter()
            .find(|(thread, _)| Some(thread.as_str()) == child);
        let needs = request.map(|(_, request)| match request {
            SubagentRequest::Approval => "Needs approval",
            SubagentRequest::UserInput => "Needs input",
        });
        subagent(item, needs, self.server_of)
    }
}

/// A step as a screen reader says it.
fn spoken(item: &Item, label: &str) -> SharedString {
    let said = |words: &[&str]| words.iter().any(|word| label.starts_with(word));
    let verb = match item {
        Item::Reasoning(_) => return "Thinking".into(),
        Item::FileChange(_) if !said(&["Created ", "Deleted ", "Edited ", "File change"]) => {
            "Editing"
        }
        Item::FileSearch(_) if !said(&["Search"]) => "Searching for",
        Item::WebSearch(_) if !said(&["Search"]) => "Searching the web for",
        _ => return shared(label),
    };
    shared(format!("{verb} {label}"))
}

/// The first 300 characters in one line.
pub fn one_line(text: &str) -> String {
    let words = text.split_whitespace();
    let mut line = String::new();
    for word in words {
        if line.len() > 300 {
            line.push('…');
            break;
        }
        if !line.is_empty() {
            line.push(' ');
        }
        line.push_str(word);
    }
    line
}

/// A subagent as it stands. `needs` is what it waits for.
pub fn subagent(
    item: &Item,
    needs: Option<&'static str>,
    server_of: &dyn Fn(&str) -> Option<SharedString>,
) -> Option<ChatAgent> {
    let Item::Subagent(agent) = item else {
        return None;
    };
    let state = match wire(&agent.status).as_str() {
        "pending" => ChatAgentState::Queued,
        "running" => ChatAgentState::Running,
        "waiting" => ChatAgentState::Waiting,
        "idle" => ChatAgentState::Idle,
        "completed" => ChatAgentState::Completed,
        "failed" => ChatAgentState::Failed,
        _ => ChatAgentState::Stopped,
    };
    let active = matches!(
        state,
        ChatAgentState::Queued | ChatAgentState::Running | ChatAgentState::Waiting
    );
    let title = agent_title(agent.title.as_deref().unwrap_or_default());
    let (first, second) = if active {
        (&agent.progress, &agent.result)
    } else {
        (&agent.result, &agent.progress)
    };
    let detail = first
        .as_deref()
        .filter(|text| !text.trim().is_empty())
        .or(second.as_deref());
    let detail = detail.map(one_line).filter(|text| {
        !text.is_empty() && *text != title && !text.starts_with("Child task ended with status")
    });
    let child = agent.child_thread_id.as_ref().map(|id| id.as_str());
    Some(ChatAgent {
        id: shared(agent.id.as_str()),
        title: shared(&title),
        provider: driver(agent.driver.as_str()),
        state,
        needs: needs.map(Into::into),
        detail: detail.map(shared),
        event: None,
        started_at: agent.started_at.map(|at| number(at.epoch_millis())),
        ended_at: agent.completed_at.map(|at| number(at.epoch_millis())),
        thread: child
            .or(agent
                .remote_child
                .as_ref()
                .map(|chat| chat.thread_id.as_str()))
            .map(shared),
        server: agent
            .remote_child
            .as_ref()
            .filter(|_| child.is_none())
            .and_then(|chat| server_of(chat.environment_id.as_str())),
    })
}

/// `/root/a/some_name` is `Some Name`; `Subagent: x` is `x`.
pub fn agent_title(title: &str) -> String {
    let title = title.trim();
    let title = title.strip_prefix("Subagent:").map_or(title, str::trim);
    if title.is_empty() {
        return "Subagent".to_owned();
    }
    if !title.starts_with('/') || title.contains(char::is_whitespace) {
        return title.to_owned();
    }
    let name = title.rsplit('/').next().unwrap_or(title);
    let words = name.split(['_', '-']).filter(|word| !word.is_empty());
    let words = words.map(|word| {
        let mut letters = word.chars();
        letters.next().map_or_else(String::new, |first| {
            first.to_uppercase().chain(letters).collect()
        })
    });
    words.collect::<Vec<_>>().join(" ")
}

fn compaction_marker(row: &timeline::CompactionRow) -> ChatMarker {
    let label = match &row.token_counts {
        Some(_) => row.title.as_deref().unwrap_or("Context compacted"),
        None => &row.label,
    };
    let counts = row.token_counts.as_ref();
    let detail = match (counts, &row.failure) {
        (Some((before, after)), _) => Some(format!("{before} → {after} tokens")),
        (None, Some(failure)) => Some(failure.to_string()),
        (None, None) => None,
    };
    ChatMarker {
        icon: if row.failed {
            ChatIcon::CircleAlert
        } else {
            ChatIcon::Minimize
        },
        label: shared(label),
        detail: detail.map(shared),
        handoff: None,
        failed: row.failed,
        chat: None,
        action: None,
        named: false,
        card: false,
        retry_run: None,
    }
}

/// Longer plans are folded: this many characters or lines.
const PLAN_FOLD: (usize, usize) = (900, 20);

fn plan_row(row: &timeline::ProposedPlanRow) -> ChatPlan {
    let (text, streaming) = match &row.source.item {
        Item::ProposedPlan(plan) => (plan.markdown.as_str(), plan.streaming),
        _ => ("", false),
    };
    let mut title = "Proposed plan";
    let mut body = text.trim();
    if let Some(rest) = body.strip_prefix('#') {
        let (head, after) = rest.split_once('\n').unwrap_or((rest, ""));
        title = head.trim_start_matches('#').trim();
        body = after.trim();
    }
    if let Some((head, after)) = body.split_once('\n')
        && head.starts_with('#')
        && head
            .trim_start_matches('#')
            .trim()
            .eq_ignore_ascii_case("summary")
    {
        body = after.trim();
    }
    ChatPlan {
        id: shared(entry_id(&row.source)),
        title: shared(title),
        text: shared(body),
        streaming,
        foldable: body.len() > PLAN_FOLD.0 || body.lines().count() > PLAN_FOLD.1,
    }
}

fn setup_row(snapshot: &contracts::WorktreeSetupSnapshot, embedded: bool) -> ChatSetup {
    use contracts::{
        WorktreeSetupPhase as Phase, WorktreeSetupStageId as Stage,
        WorktreeSetupStageStatus as Status,
    };
    let script = snapshot.setup_script.as_ref();
    let stage = |id: Stage| snapshot.stages.iter().find(|stage| stage.id == id);
    ChatSetup {
        can_go_local: false,
        checking: stage(Stage::CheckProject).is_some_and(|stage| stage.status == Status::Running),
        script_failed: stage(Stage::SetupScript)
            .is_some_and(|stage| stage.status == Status::Failed),
        script_started: stage(Stage::SetupScript)
            .is_some_and(|stage| !matches!(stage.status, Status::Pending | Status::Skipped)),
        phase: match snapshot.phase {
            Phase::Running => ChatSetupPhase::Running,
            Phase::Done => ChatSetupPhase::Done,
            Phase::Failed => ChatSetupPhase::Failed,
            Phase::Cancelled => ChatSetupPhase::Cancelled,
        },
        embedded,
        stages: snapshot
            .stages
            .iter()
            .map(|stage| ChatSetupStage {
                label: match stage.id {
                    Stage::CheckProject => "Check project and base branch".into(),
                    Stage::Fetch => "Fetch base branch".into(),
                    Stage::Checkout => "Check out files".into(),
                    Stage::Submodules => "Init submodules".into(),
                    Stage::SetupScript => {
                        shared(script.map_or("Run setup script", |script| script.name.as_str()))
                    }
                    Stage::Agent => "Start agent".into(),
                },
                status: match stage.status {
                    Status::Pending => ChatStageStatus::Pending,
                    Status::Running => ChatStageStatus::Running,
                    Status::Done => ChatStageStatus::Done,
                    Status::Skipped => ChatStageStatus::Skipped,
                    Status::Warning => ChatStageStatus::Warning,
                    Status::Failed => ChatStageStatus::Failed,
                },
                detail: stage.detail.as_ref().map(shared),
                percent: stage.percent.map(number),
                started_at: millis(stage.started_at.as_deref()),
                ended_at: millis(stage.ended_at.as_deref()),
                output: stage
                    .tail
                    .iter()
                    .map(|line| shared(vanish_ansi::plain_text(line)))
                    .collect(),
            })
            .collect(),
        error: snapshot.error.as_ref().map(shared),
        branch: snapshot.branch.as_ref().map(shared),
        base: snapshot.base_ref.as_ref().map(shared),
        path: snapshot.worktree_path.as_ref().map(shared),
        script: script.map(|script| shared(&script.command)),
        terminal: script.map(|script| shared(&script.terminal_id)),
        started_at: millis(Some(&snapshot.started_at)),
        ended_at: millis(snapshot.ended_at.as_deref()),
    }
}

/// The names of the files that answer a question.
fn attached(item: &Item) -> Vec<&str> {
    use contracts::UserInputAttachmentAnswerPayloadAttachmentsByQuestionIdValueItem as Answer;
    let Item::UserInputRequest(request) = item else {
        return Vec::new();
    };
    let answer = request.question_answer.iter();
    let files = answer.flat_map(|answer| answer.attachments_by_question_id.values().flatten());
    files
        .map(|file| match file {
            Answer::Image(file) => file.name.as_str(),
            Answer::File(file) => file.name.as_str(),
        })
        .collect()
}

pub(super) fn file(attachment: &impl Serialize) -> Option<ChatFile> {
    let value = serde_json::to_value(attachment).ok()?;
    let text = |key: &str| value.get(key).and_then(Value::as_str).unwrap_or_default();
    let mime = text("mimeType");
    Some(ChatFile {
        id: shared(text("id")),
        name: shared(text("name")),
        kind: match mime.split('/').next() {
            Some("image") => ChatFileKind::Image,
            Some("video") => ChatFileKind::Video,
            Some("audio") => ChatFileKind::Audio,
            _ => ChatFileKind::File,
        },
        size: shared(size(
            value.get("sizeBytes").and_then(Value::as_u64).unwrap_or(0),
        )),
        pasted: value
            .pointer("/source/_tag")
            .is_some_and(|tag| tag == "pasted-text"),
        shot: value.get("source").and_then(shot),
    })
}

fn shot(source: &Value) -> Option<ChatShot> {
    use contracts::SnapShotAccessibility as Told;
    let source = contracts::SnapShotSource::deserialize(source).ok()?;
    let told = source.accessibility.as_ref();
    let tree = matches!(told, Some(Told::ElementTree(_)));
    let plain = match told {
        Some(Told::FlatText(told)) => Some(told.text.trim()),
        _ => source.accessible_text.as_deref().map(str::trim),
    };
    let plain = plain.filter(|text| !text.is_empty());
    let text = match told {
        Some(told) if tree => serde_json::to_string_pretty(told).ok().map(shared),
        _ => plain.map(shared),
    };
    Some(ChatShot {
        app: shared(&source.app_name),
        window: shared(&source.window_title),
        icon: source.app_icon_data_url.as_ref().map(shared),
        read: told.is_some() || text.is_some(),
        text,
    })
}

/// `12 KB`, `1.2 MB`.
fn size(bytes: u64) -> String {
    const KB: u64 = 1024;
    if bytes == 0 {
        return "0 bytes".to_owned();
    }
    if bytes < KB * KB {
        return format!("{} KB", bytes.div_ceil(KB));
    }
    let tenths = |unit: u64| (bytes * 10 + unit / 2) / unit;
    let (tenths, unit) = if bytes < KB * KB * KB {
        (tenths(KB * KB), "MB")
    } else {
        (tenths(KB * KB * KB), "GB")
    };
    format!("{}.{} {unit}", tenths / 10, tenths % 10)
}

fn delivery(message: &timeline::MessageRow) -> Option<ChatDelivery> {
    use timeline::Delivery;
    let state = message.delivery;
    let bad = matches!(state, Some(Delivery::Failed | Delivery::Cancelled));
    if !message.steer && state != Some(Delivery::Failed) || message.continues_steer && !bad {
        return None;
    }
    let promoted = matches!(&message.source.item, Item::UserMessage(item)
        if wire(&item.input_intent) == "promoted_queued_to_steer");
    let (note, hint) = match state {
        Some(Delivery::Failed) => (Some("Not sent"), "Not sent"),
        Some(Delivery::Cancelled) => (
            Some("Cancelled"),
            "Stopped before the agent confirmed reading this. It may not have been delivered.",
        ),
        Some(Delivery::Unread) => (
            Some("waiting to be read"),
            "Waiting for the agent to read this. It reads steers between steps, after a running command finishes.",
        ),
        _ if promoted => (
            None,
            "Originally queued, then promoted to steer the active turn",
        ),
        _ => (None, "Steered the active turn"),
    };
    Some(ChatDelivery {
        steer: message.steer,
        note: note.map(Into::into),
        failed: bad,
        hint: hint.into(),
    })
}

fn look(entry: &timeline::WorkEntry) -> ChatLineLook {
    let warning = matches!(&entry.source.item, Item::SystemNotice(notice)
        if notice.level.as_ref().is_some_and(|level| wire(level) == "warning"));
    if warning {
        ChatLineLook::Warning
    } else if entry.failed && !entry.tool_like || entry.tone == timeline::Tone::Error {
        ChatLineLook::Error
    } else if entry.failed {
        ChatLineLook::FailedCall
    } else if entry.tool_like {
        ChatLineLook::Quiet
    } else {
        ChatLineLook::Notice
    }
}

fn icon(icon: timeline::Icon) -> ChatIcon {
    use timeline::Icon;
    match icon {
        Icon::Bot => ChatIcon::Bot,
        Icon::Brain => ChatIcon::Brain,
        Icon::Browser | Icon::Computer => ChatIcon::AppWindow,
        Icon::Check => ChatIcon::Check,
        Icon::ListTodo => ChatIcon::ListTodo,
        Icon::CircleAlert => ChatIcon::CircleAlert,
        Icon::Code => ChatIcon::Code,
        Icon::Device => ChatIcon::Smartphone,
        Icon::Eye => ChatIcon::Eye,
        Icon::Globe => ChatIcon::Globe,
        Icon::Hammer => ChatIcon::Hammer,
        Icon::MessageCircle | Icon::Vanish => ChatIcon::MessageCircle,
        Icon::Search => ChatIcon::Search,
        Icon::SquarePen => ChatIcon::SquarePen,
        Icon::Terminal => ChatIcon::Terminal,
        Icon::PullRequest => ChatIcon::PullRequest,
        Icon::Wrench => ChatIcon::Wrench,
        Icon::Zap => ChatIcon::Zap,
    }
}

/// The picture a tool reported, else the one of the integration it belongs to.
fn logo(icon: Option<&Value>, source: Option<&timeline::ToolSource>) -> Option<ChatLogo> {
    let icon = icon.or_else(|| source?.icon.as_deref())?;
    let web = |key: &str| {
        let url = icon.get(key)?.as_str()?;
        (url.len() <= 4096 && (url.starts_with("https://") || url.starts_with("data:image/")))
            .then(|| shared(url))
    };
    match icon.get("_tag")?.as_str()? {
        "themed-logo" => Some(ChatLogo {
            url: web("logoUrl")?,
            dark: web("logoUrlDark"),
        }),
        "website" => {
            let host = web("pageUrl")?;
            let host = host
                .strip_prefix("https://")?
                .split(['/', '?', '#'])
                .next()?;
            if host.eq_ignore_ascii_case("github.com") {
                const MARK: &str = "https://github.githubassets.com/favicons/favicon";
                return Some(ChatLogo {
                    url: shared(format!("{MARK}.svg")),
                    dark: Some(shared(format!("{MARK}-dark.svg"))),
                });
            }
            Some(ChatLogo {
                url: web("faviconUrl")
                    .unwrap_or_else(|| shared(format!("https://{host}/favicon.ico"))),
                dark: web("faviconUrlDark"),
            })
        }
        // The icons of apps on the server's computer are not asked for.
        _ => None,
    }
}

fn pictures_of(page: &timeline::HtmlRenderRow) -> Vec<ChatPagePicture> {
    let picture = |picture: &timeline::PagePicture| ChatPagePicture {
        attachment: shared(&picture.attachment_id),
        width: f64::from(picture.width),
        height: f64::from(picture.height),
    };
    page.pictures.iter().map(picture).collect()
}

fn summary_icon(group: &timeline::WorkToggleRow) -> ChatIcon {
    use timeline::SummaryKind;
    match group.summary_kind {
        SummaryKind::Reasoning => ChatIcon::Brain,
        SummaryKind::PullRequest => ChatIcon::PullRequest,
        SummaryKind::Command => ChatIcon::Terminal,
        SummaryKind::Edit => ChatIcon::SquarePen,
        SummaryKind::Read => ChatIcon::Eye,
        SummaryKind::Search => ChatIcon::Globe,
        SummaryKind::CodeSearch | SummaryKind::FileSearch => ChatIcon::Search,
        SummaryKind::Browser => ChatIcon::AppWindow,
        SummaryKind::Device => ChatIcon::Smartphone,
        SummaryKind::ThreadCreate => ChatIcon::MessageSquare,
        SummaryKind::AgentTool => ChatIcon::Bot,
        SummaryKind::DynamicTool | SummaryKind::Update | SummaryKind::Mixed => ChatIcon::Hammer,
        SummaryKind::Tool => ChatIcon::Zap,
        SummaryKind::Other => ChatIcon::Wrench,
    }
}

/// Points between a row and the next one.
fn gap(row: &timeline::Row) -> f64 {
    let work = if row.continues_work_log { 0.0 } else { 8.0 };
    match &row.kind {
        Kind::Work(lines) if lines.expanded_tool_group => 4.0,
        Kind::WorkToggle(group) if group.expanded => 0.0,
        Kind::WorkLive(live) if live.expanded => 0.0,
        Kind::Thinking(thinking) if thinking.expanded => 0.0,
        Kind::Work(_) | Kind::WorkToggle(_) | Kind::WorkLive(_) | Kind::Thinking(_) => work,
        Kind::Event(event)
            if !event.subagents.is_empty()
                || matches!(event.source.item, Item::RunInterruptResult(_)) =>
        {
            work
        }
        Kind::TurnFold(_) | Kind::Working(_) => 6.0,
        Kind::Message(message) if message.grouped_with_next => 4.0,
        Kind::Message(message)
            if message.role == timeline::Role::Assistant && !message.show_assistant_meta =>
        {
            8.0
        }
        Kind::Message(_) | Kind::AssistantMeta(_) | Kind::ProposedPlan(_) => 16.0,
        Kind::AttemptFold(_)
        | Kind::Compaction(_)
        | Kind::Event(_)
        | Kind::WorktreeSetup(_)
        | Kind::ViewedImages(_)
        | Kind::HtmlRender(_)
        | Kind::SentMessage(_) => 8.0,
    }
}
