//! Turns the SDK's messages into [`Event`]s. One translator per session; it holds only the
//! state one session needs across messages. Unknown message types are reported and skipped.

mod result;

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};
use tokio::time::Instant;

use crate::event::{
    AskKind, BackgroundTask, Channel, Event, Failure, FailureClass, PEER_HOLD, PermissionRequest,
    Question, QuestionOption, RateLimit, Status, Subagent, Todo, TodoStatus, ToolCall,
};
use crate::options::{PermissionMode, SessionOptions};
use crate::tools::{self, Output};
use crate::workflow;

/// Child frames held for a subagent that has not announced itself yet.
const PENDING_PARENTS: usize = 64;
const PENDING_FRAMES_PER_PARENT: usize = 256;
const SUBAGENTS_KEPT: usize = 256;
/// Launches remembered until their subagent announces itself.
const PENDING_LAUNCHES: usize = 64;

/// System messages that carry nothing the events need.
const IGNORED_SYSTEM: &[&str] = &[
    "commands_changed",
    "elicitation_complete",
    "files_persisted",
    "hook_progress",
    "hook_response",
    "hook_started",
    "init",
    "local_command_output",
    "memory_recall",
    "notification",
    "plugin_install",
    "session_state_changed",
    "task_updated",
    "thinking_tokens",
];
const IGNORED_TYPES: &[&str] = &[
    "auth_status",
    "keep_alive",
    "tool_progress",
    "tool_use_summary",
];

struct Block {
    id: String,
    channel: Channel,
    text: String,
}

#[derive(Default)]
struct Turn {
    /// A prompt or a CLI message opened a turn that has not ended.
    active: bool,
    interrupted: bool,
    steered: bool,
    replied: bool,
    /// Texts the CLI showed as notices; a result repeating one is not a reply.
    notices: Vec<String>,
    rejected: Vec<(String, Option<i64>)>,
    announced_limits: HashSet<String>,
    assistant_limited: bool,
    signed_out: bool,
    compaction: Option<String>,
    /// The last thinking block: (message id, block id, text, follows thinking).
    last_thinking: Option<(String, String, String, bool)>,
}

enum Pending {
    Permission {
        tool_id: String,
        tool: String,
        input: Value,
        suggestions: Vec<Value>,
    },
    Question {
        tool_id: String,
        input: Value,
    },
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decision {
    Allow,
    AllowForSession,
    Deny {
        feedback: Option<String>,
    },
    /// Deny and interrupt the turn.
    Cancel,
}

/// What an `Agent` call asked its subagent to run with.
struct Launch {
    tool_id: String,
    /// The `Agent` call of the subagent that made this one.
    parent: Option<String>,
    model: Option<String>,
    effort: Option<String>,
}

pub(crate) struct Translator {
    signed_out_message: String,
    /// Set while the session asked for auto mode and has not been told it did not get it.
    wants_auto: bool,
    /// The session's model, which a subagent may inherit.
    model: String,
    launches: VecDeque<Launch>,
    session_id: Option<String>,
    /// The program is in plan mode, as it last said or was told.
    pub(crate) planning: bool,
    /// Claude did not enter auto mode and the user has not been told why.
    auto_refused: bool,
    /// An init message has arrived.
    started: bool,
    /// Subagents whose effort only their transcript can tell: (task id, whether it ended).
    pub(crate) effort_wanted: VecDeque<(String, bool)>,
    /// Tasks resumed by `SendMessage` that an earlier process launched; their frames come
    /// under the launch call, which only the stored conversation names.
    pub(crate) launch_wanted: VecDeque<String>,
    /// Since when a sent request has had no answer.
    waiting: Option<Instant>,
    message_id: Option<String>,
    blocks: HashMap<u64, Block>,
    /// Next block number per (message, channel, came from a snapshot).
    counters: HashMap<(String, Channel, bool), u32>,
    /// Text already sent for a block id of the current turn.
    sent: HashMap<String, String>,
    tools: Vec<ToolCall>,
    partial_inputs: HashMap<u64, (String, String)>,
    subagents: Vec<Task>,
    /// Tools ended because their subagent was stopped; their late results say nothing new.
    stopped_tools: HashSet<String>,
    /// The prompt whose result has not arrived, and the steers sent after it.
    awaiting: Vec<String>,
    /// Prompts and steers the program has not yet said anything about.
    unread: Vec<String>,
    /// This CLI names the prompts it was given, and already in the frames before the result.
    echoes_prompts: bool,
    echoes_early: bool,
    pending_children: HashMap<String, Vec<Value>>,
    ignored_tasks: HashSet<String>,
    /// The tasks with background work of their own, which outlives their turn.
    owners: HashSet<String>,
    /// The conversation's title as last announced.
    title: Option<String>,
    pending: HashMap<u64, Pending>,
    turn: Turn,
}

struct Task {
    info: Subagent,
    /// Every launch of this task; its frames may name any of them.
    launches: Vec<String>,
    last_text: String,
    /// Its effort has been asked for.
    effort_sought: bool,
}

/// The prompts a CLI frame says it answers.
fn echoed(message: &Value) -> impl Iterator<Item = &str> {
    let many = message["user_message_uuids"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str);
    many.chain(message["user_message_uuid"].as_str())
}

/// Where the translator puts what it produces.
#[derive(Default)]
pub(crate) struct Out {
    pub(crate) events: VecDeque<Event>,
    /// Answers the translator gives the worker itself: (request id, value).
    pub(crate) replies: VecDeque<(u64, Value)>,
}

fn str_of<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key].as_str().unwrap_or_default()
}

fn owned(value: &Value, key: &str) -> Option<String> {
    value[key].as_str().map(str::to_owned)
}

fn blocks_of(message: &Value) -> &[Value] {
    message["message"]["content"]
        .as_array()
        .map_or(&[], Vec::as_slice)
}

fn is_tool_use(kind: &str) -> bool {
    matches!(kind, "tool_use" | "server_tool_use" | "mcp_tool_use")
}

fn is_tool_result(block: &Value) -> bool {
    block["tool_use_id"].is_string() && str_of(block, "type").ends_with("tool_result")
}

/// One background task from a `task_*` message or a roster entry.
fn background_task(task: &Value, status: Status) -> BackgroundTask {
    BackgroundTask {
        task_id: str_of(task, "task_id").to_owned(),
        tool_id: owned(task, "tool_use_id"),
        task_type: str_of(task, "task_type").to_owned(),
        description: str_of(task, "description").to_owned(),
        parent_task_id: owned(task, "parent_task_id"),
        status,
    }
}

/// Takes what a subagent has used so far. Whether it changed.
fn count(info: &mut Subagent, usage: &Value) -> bool {
    let before = (info.total_tokens, info.tool_calls);
    info.total_tokens = usage["total_tokens"].as_u64().or(info.total_tokens);
    info.tool_calls = usage["tool_uses"].as_u64().or(info.tool_calls);
    before != (info.total_tokens, info.tool_calls)
}

/// Why the program refused a call, in words for the user.
fn refusal(message: &Value) -> String {
    const LIMIT: usize = 400;
    let decided = str_of(message, "decision_reason");
    let told = str_of(message, "message");
    // What follows tells the model how to go on.
    let told = told.split_once(" IMPORTANT:").map_or(told, |(why, _)| why);
    let why = collapsed(if decided.trim().is_empty() {
        told
    } else {
        decided
    });
    match why.char_indices().nth(LIMIT) {
        Some((end, _)) => format!("{}…", &why[..end]),
        None => why,
    }
}

/// Models that write their progress updates as thinking (Claude 5.1 and later).
fn writes_updates_as_thinking(model: &str) -> bool {
    let Some(rest) = model.split_once("claude-").map(|(_, rest)| rest) else {
        return false;
    };
    let mut parts = rest.split('-').skip(1);
    let Some(major) = parts.next().and_then(|p| p.parse::<u32>().ok()) else {
        return false;
    };
    let minor = parts
        .next()
        .filter(|p| p.len() <= 2)
        .and_then(|p| p.parse::<u32>().ok());
    major > 5 || (major == 5 && minor.unwrap_or(0) >= 1)
}

impl Translator {
    pub(crate) fn new(options: &SessionOptions) -> Self {
        let cwd = options.cwd.as_deref().unwrap_or(Path::new(""));
        Self {
            signed_out_message: options.account.signed_out_message(cwd),
            wants_auto: options.permission_mode == PermissionMode::Auto,
            model: options.model.clone(),
            launches: VecDeque::new(),
            session_id: None,
            planning: options.permission_mode == PermissionMode::Plan,
            auto_refused: false,
            started: false,
            effort_wanted: VecDeque::new(),
            launch_wanted: VecDeque::new(),
            waiting: None,
            message_id: None,
            blocks: HashMap::new(),
            counters: HashMap::new(),
            sent: HashMap::new(),
            tools: Vec::new(),
            partial_inputs: HashMap::new(),
            subagents: Vec::new(),
            stopped_tools: HashSet::new(),
            awaiting: Vec::new(),
            unread: Vec::new(),
            echoes_prompts: false,
            echoes_early: false,
            pending_children: HashMap::new(),
            ignored_tasks: HashSet::new(),
            owners: HashSet::new(),
            title: None,
            pending: HashMap::new(),
            turn: Turn::default(),
        }
    }

    /// A prompt was sent. One sent with a priority into a running turn steers it.
    pub(crate) fn prompted(&mut self, message: &Value) {
        self.turn.steered |= !message["priority"].is_null() && self.turn.active;
        self.turn.active = true;
        if let Some(uuid) = message["uuid"].as_str() {
            self.awaiting.push(uuid.to_owned());
            self.unread.push(uuid.to_owned());
        }
    }

    /// Reports the prompts `message` names as started or dropped.
    fn prompt_states(&mut self, message: &Value, out: &mut Out) {
        if self.unread.is_empty() {
            return;
        }
        let lifecycle = (str_of(message, "type") == "command_lifecycle")
            .then(|| message["command_uuid"].as_str())
            .flatten();
        // Done without ever being started on: no turn follows, and it would be waited on for ever.
        if str_of(message, "state") == "completed"
            && !self.turn.steered
            && let (Some(uuid), [only]) = (lifecycle, self.awaiting.as_slice())
            && only == uuid
            && self.unread.iter().any(|u| u == uuid)
        {
            let failure = Failure {
                class: FailureClass::Provider,
                message: "Claude acknowledged the message but never started a turn for it."
                    .to_owned(),
                code: None,
                retryable: None,
                resets_at: None,
            };
            self.end_turn(Status::Failed, Some(failure), out);
            return;
        }
        let read = match str_of(message, "state") {
            "cancelled" | "discarded" | "refused" if lifecycle.is_some() => false,
            "started" if lifecycle.is_some() => true,
            _ if lifecycle.is_some() => return,
            _ => true,
        };
        let before_result = str_of(message, "type") != "result";
        let named: Vec<&str> = echoed(message).chain(lifecycle).collect();
        self.unread.retain(|uuid| {
            if !named.contains(&uuid.as_str()) {
                return true;
            }
            out.events.push_back(Event::PromptState {
                uuid: uuid.clone(),
                read,
                before_result,
            });
            false
        });
    }

    pub(crate) fn echoes_early(&self) -> bool {
        self.echoes_early
    }

    pub(crate) fn interrupting(&mut self) {
        self.turn.interrupted = true;
    }

    pub(crate) fn session_id(&self) -> Option<&str> {
        self.session_id.as_deref()
    }

    /// Whether Claude refused auto mode since this was last asked.
    pub(crate) fn take_auto_refusal(&mut self) -> bool {
        std::mem::take(&mut self.auto_refused)
    }

    /// Since when a request has been waiting for its first answer.
    pub(crate) fn waiting_since(&self) -> Option<Instant> {
        self.waiting
    }

    pub(crate) fn set_effort(&mut self, task_id: &str, effort: String, out: &mut Out) {
        if let Some(at) = self.task_named(task_id)
            && self.subagents[at].info.effort.is_none()
        {
            self.subagents[at].info.effort = Some(effort);
            out.events
                .push_back(Event::Subagent(self.subagents[at].info.clone()));
        }
    }

    fn want_effort(&mut self, at: usize, ended: bool) {
        let task = &mut self.subagents[at];
        if task.info.effort.is_none()
            && task.info.workflow.is_none()
            && (ended || !task.effort_sought)
        {
            task.effort_sought = true;
            self.effort_wanted
                .push_back((task.info.task_id.clone(), ended));
        }
    }

    /// A request unanswered for `limit` fails its turn. False when there is no turn to fail.
    pub(crate) fn stalled(&mut self, limit: Duration, out: &mut Out) -> bool {
        self.waiting = None;
        // A Stop already in flight keeps its interrupted outcome.
        if !self.turn.active || self.turn.interrupted {
            return false;
        }
        let failure = Failure {
            class: FailureClass::Transport,
            message: format!(
                "Claude sent nothing for {} minutes. The API or a gateway in front of it is not responding.",
                limit.as_secs() / 60
            ),
            code: Some("claude_request_unanswered".to_owned()),
            retryable: Some(false),
            resets_at: None,
        };
        self.end_turn(Status::Failed, Some(failure), out);
        true
    }

    /// Follows whether the request last sent has been answered.
    fn watch(&mut self, message: &Value) {
        if !message["parent_tool_use_id"].is_null() {
            return;
        }
        let (kind, subtype) = (str_of(message, "type"), str_of(message, "subtype"));
        let sent = (kind == "system" && subtype == "status" && message["status"] == "requesting")
            || (kind == "command_lifecycle"
                && message["state"] == "started"
                && message["command_uuid"]
                    .as_str()
                    .is_some_and(|uuid| self.awaiting.iter().any(|a| a == uuid)));
        // Background tasks keep reporting while the main request hangs. Only the main loop
        // starts first-level tasks, so such a start is its answer.
        let background = kind == "system"
            && subtype.starts_with("task_")
            && !(subtype == "task_started" && message["spawn_depth"].as_u64().unwrap_or(1) <= 1);
        if sent {
            self.waiting = Some(Instant::now());
        } else if !background {
            self.waiting = None;
        }
    }

    pub(crate) fn message(&mut self, message: Value, out: &mut Out) {
        self.watch(&message);
        self.prompt_states(&message, out);
        let parent = owned(&message, "parent_tool_use_id");
        let ours = |uuid: &str| self.awaiting.iter().any(|a| a == uuid);
        let in_frame = echoed(&message).any(ours);
        let acknowledged = message["command_uuid"].as_str().is_some_and(ours);
        self.echoes_prompts |= in_frame || acknowledged;
        self.echoes_early |= in_frame && message["type"] != "result";
        match str_of(&message, "type") {
            "stream_event" => {
                // Subagents report whole messages; their partial stream adds nothing.
                if parent.is_none() {
                    self.stream(&message["event"], out);
                }
            }
            "assistant" | "user" => match parent {
                Some(parent) if self.task_of(&parent).is_none() => {
                    self.hold_child(parent, message);
                }
                _ if message["type"] == "assistant" => self.assistant(&message, out),
                _ => self.user(&message, out),
            },
            "system" => self.system(&message, out),
            "result" => self.result(&message, out),
            "rate_limit_event" => self.rate_limit(&message, out),
            "prompt_suggestion" => {
                if let Some(text) = owned(&message, "suggestion") {
                    out.events.push_back(Event::PromptSuggestion { text });
                }
            }
            "command_lifecycle" | "conversation_reset" => {}
            kind if IGNORED_TYPES.contains(&kind) => {}
            kind => out.events.push_back(Event::Unknown {
                kind: kind.to_owned(),
            }),
        }
    }

    fn task_of(&self, tool_id: &str) -> Option<usize> {
        self.subagents
            .iter()
            .position(|t| t.launches.iter().any(|l| l == tool_id))
    }

    fn hold_child(&mut self, parent: String, message: Value) {
        if self.pending_children.len() >= PENDING_PARENTS
            && !self.pending_children.contains_key(&parent)
        {
            tracing::warn!("dropped frames of an unannounced subagent");
            return;
        }
        let frames = self.pending_children.entry(parent).or_default();
        if frames.len() < PENDING_FRAMES_PER_PARENT {
            frames.push(message);
        }
    }

    fn next_block(&mut self, message: &str, channel: Channel, snapshot: bool) -> String {
        let next = self
            .counters
            .entry((message.to_owned(), channel, snapshot))
            .or_insert(0);
        let index = *next;
        *next += 1;
        let name = match channel {
            Channel::Text => "text",
            Channel::Thinking => "thinking",
        };
        format!("{message}:{name}:{index}")
    }

    /// The snapshot of a message can arrive before its streamed block is closed.
    fn take_open(&mut self, id: &str) -> Option<String> {
        let index = *self.blocks.iter().find(|(_, block)| block.id == id)?.0;
        self.blocks.remove(&index).map(|block| block.text)
    }

    fn block(
        &mut self,
        id: String,
        parent: Option<String>,
        channel: Channel,
        text: String,
        status: Status,
        out: &mut Out,
    ) {
        if parent.is_none() && channel == Channel::Text {
            self.turn.replied = true;
        }
        self.sent.insert(id.clone(), text.clone());
        out.events.push_back(Event::Block {
            id,
            parent,
            channel,
            text,
            status,
        });
    }

    fn stream(&mut self, event: &Value, out: &mut Out) {
        self.turn.active = true;
        let index = event["index"].as_u64().unwrap_or_default();
        match str_of(event, "type") {
            "message_start" => {
                self.message_id = owned(&event["message"], "id");
                self.blocks.clear();
                self.partial_inputs.clear();
                if event["message"]["usage"].is_object() {
                    out.events.push_back(Event::Usage {
                        usage: event["message"]["usage"].clone(),
                        start: true,
                    });
                }
            }
            "message_delta" => {
                if event["usage"].is_object() {
                    out.events.push_back(Event::Usage {
                        usage: event["usage"].clone(),
                        start: false,
                    });
                }
            }
            "message_stop" => self.message_id = None,
            "content_block_start" => self.block_start(index, &event["content_block"], out),
            "content_block_delta" => self.block_delta(index, &event["delta"], out),
            "content_block_stop" => {
                self.partial_inputs.remove(&index);
                if let Some(block) = self.blocks.remove(&index)
                    && !block.text.is_empty()
                {
                    self.block(
                        block.id,
                        None,
                        block.channel,
                        block.text,
                        Status::Completed,
                        out,
                    );
                }
            }
            _ => {}
        }
    }

    fn block_start(&mut self, index: u64, content: &Value, out: &mut Out) {
        let channel = match str_of(content, "type") {
            "text" => Channel::Text,
            "thinking" => Channel::Thinking,
            kind if is_tool_use(kind) => {
                let name = str_of(content, "name");
                if name != "Agent" && name != "TodoWrite" {
                    let id = str_of(content, "id").to_owned();
                    self.partial_inputs
                        .insert(index, (id.clone(), String::new()));
                    self.start_tool(&id, name, content["input"].clone(), None, out);
                }
                return;
            }
            _ => return,
        };
        let Some(message) = self.message_id.clone() else {
            return;
        };
        let id = self.next_block(&message, channel, false);
        let key = if channel == Channel::Text {
            "text"
        } else {
            "thinking"
        };
        let text = str_of(content, key).to_owned();
        if !text.is_empty() {
            out.events.push_back(Event::Delta {
                id: id.clone(),
                parent: None,
                channel,
                text: text.clone(),
            });
        }
        self.blocks.insert(index, Block { id, channel, text });
    }

    fn block_delta(&mut self, index: u64, delta: &Value, out: &mut Out) {
        match str_of(delta, "type") {
            kind @ ("text_delta" | "thinking_delta") => {
                let key = if kind == "text_delta" {
                    "text"
                } else {
                    "thinking"
                };
                let text = str_of(delta, key);
                let Some(block) = self.blocks.get_mut(&index).filter(|_| !text.is_empty()) else {
                    return;
                };
                block.text.push_str(text);
                out.events.push_back(Event::Delta {
                    id: block.id.clone(),
                    parent: None,
                    channel: block.channel,
                    text: text.to_owned(),
                });
            }
            "input_json_delta" => {
                let Some((id, json)) = self.partial_inputs.get_mut(&index) else {
                    return;
                };
                let chunk = str_of(delta, "partial_json");
                json.push_str(chunk);
                let fields = if chunk.contains('"') {
                    tools::streamed_input(json)
                } else {
                    None
                };
                let id = id.clone();
                // Past this size the field worth showing is not coming.
                if fields.is_some() || json.len() >= 16 * 1024 {
                    self.partial_inputs.remove(&index);
                }
                if let Some(input) = fields {
                    self.update_input(&id, input, out);
                }
            }
            _ => {}
        }
    }

    fn start_tool(
        &mut self,
        id: &str,
        name: &str,
        input: Value,
        parent: Option<String>,
        out: &mut Out,
    ) {
        if self.tools.iter().any(|t| t.id == id) {
            return self.update_input(id, input, out);
        }
        let detail = tools::detail(name, &input, &Output::None, Status::Running);
        let (title, source) = tools::presentation(name, None);
        let tool = ToolCall {
            title,
            source,
            non_execution_kind: None,
            id: id.to_owned(),
            parent,
            name: name.to_owned(),
            status: Status::Running,
            input,
            detail,
        };
        out.events.push_back(Event::Tool(tool.clone()));
        self.tools.push(tool);
    }

    fn update_input(&mut self, id: &str, input: Value, out: &mut Out) {
        let Some(tool) = self.tools.iter_mut().find(|t| t.id == id) else {
            return;
        };
        if tool.input != input && input.as_object().is_some_and(|o| !o.is_empty()) {
            tool.detail = tools::detail(&tool.name, &input, &Output::None, Status::Running);
            tool.input = input;
            out.events.push_back(Event::Tool(tool.clone()));
        }
    }

    /// Takes the names and icon the CLI gives a tool in the message that calls it.
    fn present(&mut self, id: &str, message: &Value, out: &mut Out) {
        let Some(meta) = message["tool_use_meta"]
            .as_array()
            .and_then(|meta| meta.iter().find(|entry| entry["id"] == id))
        else {
            return;
        };
        let Some(tool) = self.tools.iter_mut().find(|t| t.id == id) else {
            return;
        };
        let (title, source) = tools::presentation(&tool.name, Some(meta));
        if (&title, &source) != (&tool.title, &tool.source) {
            tool.title = title;
            tool.source = source;
            out.events.push_back(Event::Tool(tool.clone()));
        }
    }

    fn launched(&mut self, block: &Value, parent: Option<&str>) {
        let root = parent.is_none();
        let input = &block["input"];
        let asked = |key: &str| {
            input[key]
                .as_str()
                .map(str::trim)
                .filter(|v| !v.is_empty())
                .map(str::to_owned)
        };
        let model = match asked("model") {
            Some(model) if model == "inherit" => root.then(|| self.model.clone()),
            model => model,
        };
        if self.launches.len() >= PENDING_LAUNCHES {
            self.launches.pop_front();
        }
        self.launches.push_back(Launch {
            tool_id: str_of(block, "id").to_owned(),
            parent: parent.map(str::to_owned),
            model,
            effort: asked("effort"),
        });
    }

    fn end_tool(&mut self, id: &str, status: Status, output: &Output, out: &mut Out) {
        let Some(at) = self.tools.iter().position(|t| t.id == id) else {
            return;
        };
        let mut tool = self.tools.remove(at);
        tool.status = status;
        tool.detail = tools::detail(&tool.name, &tool.input, output, status);
        out.events.push_back(Event::Tool(tool));
    }

    fn assistant(&mut self, message: &Value, out: &mut Out) {
        self.turn.active = true;
        match owned(message, "parent_tool_use_id") {
            Some(parent) => self.child_assistant(message, parent, out),
            None => self.root_assistant(message, out),
        }
    }

    fn child_assistant(&mut self, message: &Value, parent: String, out: &mut Out) {
        let Some(task) = self.task_of(&parent) else {
            return;
        };
        let model = str_of(&message["message"], "model");
        let info = &mut self.subagents[task].info;
        if !model.is_empty()
            && model != "<synthetic>"
            && info.status == Status::Running
            && info.model.as_deref() != Some(model)
        {
            info.model = Some(model.to_owned());
            out.events.push_back(Event::Subagent(info.clone()));
        }
        self.want_effort(task, false);
        // A resumed task's frames are shown with the ones from before.
        let parent = self.subagents[task].info.tool_id.clone().unwrap_or(parent);
        let uuid = str_of(message, "uuid");
        let mut text = String::new();
        let mut thinking = 0;
        for block in blocks_of(message) {
            match str_of(block, "type") {
                "thinking" if !str_of(block, "thinking").trim().is_empty() => {
                    let id = format!("{uuid}:thinking:{thinking}");
                    thinking += 1;
                    let body = str_of(block, "thinking").to_owned();
                    self.block(
                        id,
                        Some(parent.clone()),
                        Channel::Thinking,
                        body,
                        Status::Completed,
                        out,
                    );
                }
                "text" => text.push_str(str_of(block, "text")),
                kind if is_tool_use(kind) => {
                    let (id, name) = (str_of(block, "id"), str_of(block, "name"));
                    // A nested launch is reported as a subagent of its own.
                    if name == "Agent" {
                        self.launched(block, Some(&parent));
                    } else {
                        self.start_tool(
                            id,
                            name,
                            block["input"].clone(),
                            Some(parent.clone()),
                            out,
                        );
                        self.present(id, message, out);
                    }
                }
                _ => {}
            }
        }
        if !text.is_empty() {
            self.subagents[task].last_text.clone_from(&text);
            self.block(
                uuid.to_owned(),
                Some(parent),
                Channel::Text,
                text,
                Status::Completed,
                out,
            );
        }
    }

    fn root_assistant(&mut self, message: &Value, out: &mut Out) {
        let model = str_of(&message["message"], "model");
        if let Some(uuid) = owned(message, "uuid") {
            out.events.push_back(Event::AssistantMessage {
                uuid,
                model: (!model.is_empty() && model != "<synthetic>").then(|| model.to_owned()),
            });
        }
        self.turn.assistant_limited = message["error"] == "rate_limit";
        if message["error"] == "authentication_failed" {
            self.turn.signed_out = true;
        }
        let message_id = str_of(&message["message"], "id").to_owned();
        let mut unsent = String::new();
        let mut streamed_any = false;
        for block in blocks_of(message) {
            let kind = str_of(block, "type");
            if kind != "thinking" {
                let last = self.turn.last_thinking.take();
                if let Some((of, id, text, true)) = last
                    && kind == "tool_use"
                    && of == message_id
                    && !text.trim().is_empty()
                    && writes_updates_as_thinking(model)
                {
                    self.block(id, None, Channel::Text, text, Status::Completed, out);
                }
            }
            match kind {
                "text" => {
                    let id = self.next_block(&message_id, Channel::Text, true);
                    let text = str_of(block, "text");
                    if let Some(streamed) = self.take_open(&id) {
                        streamed_any = true;
                        let text = if text.is_empty() {
                            streamed
                        } else {
                            text.to_owned()
                        };
                        self.block(id, None, Channel::Text, text, Status::Completed, out);
                        continue;
                    }
                    match self.sent.get(&id) {
                        Some(sent) => {
                            streamed_any = true;
                            if !text.is_empty() && sent != text {
                                self.block(
                                    id,
                                    None,
                                    Channel::Text,
                                    text.to_owned(),
                                    Status::Completed,
                                    out,
                                );
                            }
                        }
                        None => unsent.push_str(text),
                    }
                }
                "thinking" => {
                    let id = self.next_block(&message_id, Channel::Thinking, true);
                    let open = self.take_open(&id);
                    let sent = if open.is_some() {
                        None
                    } else {
                        self.sent.get(&id).cloned()
                    };
                    let text = match str_of(block, "thinking") {
                        "" => open.or_else(|| sent.clone()).unwrap_or_default(),
                        text => text.to_owned(),
                    };
                    let follows = self
                        .turn
                        .last_thinking
                        .as_ref()
                        .is_some_and(|t| t.0 == message_id);
                    self.turn.last_thinking =
                        Some((message_id.clone(), id.clone(), text.clone(), follows));
                    if !text.is_empty() && sent.as_ref() != Some(&text) {
                        self.block(id, None, Channel::Thinking, text, Status::Completed, out);
                    }
                }
                kind if is_tool_use(kind) => {
                    let (id, name) = (str_of(block, "id").to_owned(), str_of(block, "name"));
                    match name {
                        "Agent" => self.launched(block, None),
                        "TodoWrite" => {
                            self.start_tool(&id, name, block["input"].clone(), None, out);
                            self.present(&id, message, out);
                            out.events.push_back(Event::Todos(todos(&block["input"])));
                        }
                        _ => {
                            self.start_tool(&id, name, block["input"].clone(), None, out);
                            self.present(&id, message, out);
                        }
                    }
                }
                _ if is_tool_result(block) => self.tool_result(message, block, None, out),
                _ => {}
            }
        }
        // The CLI echoes a local command's output as an assistant message.
        if !unsent.is_empty()
            && message.get("local_command_source").is_none()
            && !(streamed_any && unsent.trim().is_empty())
        {
            let id = owned(message, "uuid").unwrap_or(message_id);
            self.block(id, None, Channel::Text, unsent, Status::Completed, out);
        }
    }

    fn user(&mut self, message: &Value, out: &mut Out) {
        if message["isSynthetic"] == true && message["parent_tool_use_id"].is_null() {
            let content = &message["message"]["content"];
            let text = content.as_str().map(str::to_owned).unwrap_or_else(|| {
                blocks_of(message)
                    .iter()
                    .filter_map(|b| b["text"].as_str())
                    .collect()
            });
            if let Some(feedback) = text.strip_prefix("Stop hook feedback:\n") {
                out.events.push_back(Event::Notice {
                    id: str_of(message, "uuid").to_owned(),
                    message: format!("Stop hook asked Claude to continue: {}", feedback.trim()),
                });
                return;
            }
        }
        let results: Vec<&Value> = blocks_of(message)
            .iter()
            .filter(|b| is_tool_result(b))
            .collect();
        let structured = (results.len() == 1)
            .then(|| message.get("tool_use_result"))
            .flatten();
        for block in results {
            self.tool_result(message, block, structured, out);
        }
    }

    fn tool_result(
        &mut self,
        message: &Value,
        block: &Value,
        structured: Option<&Value>,
        out: &mut Out,
    ) {
        let id = str_of(block, "tool_use_id");
        // A foreground fork's stream opens with a placeholder result for its own launch.
        if message["parent_tool_use_id"].as_str() == Some(id) {
            return;
        }
        let content = block.get("content").cloned();
        let output = match (structured, content) {
            (Some(value), fallback) => Output::Structured {
                value: value.clone(),
                fallback,
            },
            (None, Some(content)) => Output::Content(content),
            (None, None) => Output::None,
        };
        let failed =
            block["is_error"] == true || str_of(&block["content"], "type").ends_with("_error");
        if self.stopped_tools.remove(id) {
            return;
        }
        // The launch tool finishes when it hands back the handles. The workflow keeps running.
        if !failed
            && let Some(at) = self.task_of(id)
            && let Some(handles) = structured.and_then(workflow::run_handles)
        {
            let info = &mut self.subagents[at].info;
            info.workflow =
                workflow::merge(info.workflow.as_ref(), None, Some(handles), &Value::Null);
            out.events.push_back(Event::Subagent(info.clone()));
            self.end_tool(id, Status::Completed, &output, out);
            return;
        }
        if let Some(at) = self.task_of(id)
            && !self.tools.iter().any(|t| t.id == id)
        {
            if failed || !tools::is_launch_ack(&output) {
                let report = tools::subagent_report(&output);
                let status = if failed {
                    Status::Failed
                } else {
                    Status::Completed
                };
                self.settle(at, status, (!report.is_empty()).then_some(report), out);
            }
            return;
        }
        if !self.tools.iter().any(|t| t.id == id) {
            let parent = owned(message, "parent_tool_use_id");
            self.start_tool(id, "tool", json!({}), parent, out);
        }
        let ran = message["tool_result_meta"]
            .as_array()
            .and_then(|meta| meta.iter().find(|m| m["id"] == id))
            .and_then(|m| m["non_execution_kind"].as_str());
        let status = match ran {
            Some("cancelled") => Status::Cancelled,
            Some("interrupted") => Status::Interrupted,
            Some("user-rejected") if failed && self.turn.interrupted => Status::Interrupted,
            _ if failed => Status::Failed,
            _ => Status::Completed,
        };
        if let Some(tool) = self.tools.iter_mut().find(|t| t.id == id) {
            tool.non_execution_kind = ran.map(str::to_owned);
        }
        self.end_tool(id, status, &output, out);
    }

    fn system(&mut self, message: &Value, out: &mut Out) {
        match str_of(message, "subtype") {
            // Claude says at init whether it runs in auto mode.
            "init" => {
                self.follow_mode(message);
                let id = owned(message, "session_id");
                if let Some(id) = &id
                    && self.session_id.as_ref() != Some(id)
                {
                    out.events.push_back(Event::Session { id: id.clone() });
                }
                self.session_id = id;
                if !std::mem::replace(&mut self.started, true) {
                    out.events.push_back(Event::Started);
                }
                if self.wants_auto && message["permissionMode"] != "auto" {
                    self.wants_auto = false;
                    self.auto_refused = true;
                }
            }
            "task_started" => self.task_started(message, out),
            "task_progress" => {
                let Some(at) = self.task_named(str_of(message, "task_id")) else {
                    return;
                };
                let info = &mut self.subagents[at].info;
                let mut news = false;
                let progress = str_of(message, "description").trim().to_owned();
                if !progress.is_empty() {
                    info.progress = Some(progress);
                    news = true;
                }
                news |= count(info, &message["usage"]);
                if info.status == Status::Running
                    && let Some(merged) =
                        workflow::merge(info.workflow.as_ref(), None, None, message)
                    && info.workflow.as_ref() != Some(&merged)
                {
                    info.workflow = Some(merged);
                    news = true;
                }
                if news {
                    out.events.push_back(Event::Subagent(info.clone()));
                }
            }
            "task_notification" => {
                let status = match str_of(message, "status") {
                    "completed" => Status::Completed,
                    "stopped" => Status::Cancelled,
                    _ => Status::Failed,
                };
                let id = str_of(message, "task_id");
                if let Some(at) = self.task_named(id) {
                    if status == Status::Completed && self.owners.contains(id) {
                        self.wait(at, out);
                        return;
                    }
                    let info = &mut self.subagents[at].info;
                    count(info, &message["usage"]);
                    if info.workflow.is_some() {
                        info.workflow =
                            workflow::merge(info.workflow.as_ref(), None, None, message);
                    }
                    let summary = owned(message, "summary").filter(|text| *text != info.title);
                    let result = info.result.is_none().then_some(summary).flatten();
                    self.settle(at, status, result, out);
                } else {
                    let mut task = background_task(message, status);
                    if self.ignored_tasks.contains(&task.task_id) {
                        "local_bash".clone_into(&mut task.task_type);
                    }
                    out.events.push_back(Event::BackgroundTask(task));
                }
            }
            // The end of one is reported unless it had only been waiting.
            "task_updated" if message["patch"]["status"] == "killed" => {
                if let Some(at) = self.task_named(str_of(message, "task_id"))
                    && self.subagents[at].info.waits
                {
                    self.settle(at, Status::Cancelled, None, out);
                }
            }
            "background_tasks_changed" => {
                let tasks = message["tasks"].as_array().into_iter().flatten();
                let tasks: Vec<BackgroundTask> = tasks
                    .map(|task| background_task(task, Status::Running))
                    .filter(|task| !task.task_id.is_empty())
                    .collect();
                // One whose work has ended is listed until it goes on.
                let waiting = message["waiting_task_ids"].as_array().into_iter().flatten();
                self.owners = waiting
                    .filter_map(|id| id.as_str().map(str::to_owned))
                    .chain(tasks.iter().filter_map(|task| task.parent_task_id.clone()))
                    .collect();
                let done: Vec<usize> = (0..self.subagents.len())
                    .filter(|at| {
                        let info = &self.subagents[*at].info;
                        info.waits
                            && !self.owners.contains(&info.task_id)
                            && !tasks.iter().any(|task| task.task_id == info.task_id)
                    })
                    .collect();
                out.events.push_back(Event::BackgroundTasks(tasks));
                for at in done {
                    let report = self.subagents[at].last_text.clone();
                    self.settle(at, Status::Completed, Some(report), out);
                }
            }
            "session_title_changed" => self.title = owned(message, "title"),
            "peer_message_hold" => peer_message_hold(message, out),
            // A passive pane asks for no focus and holds nothing up.
            "ui_panes" => {
                if let Some(focused) = message["focus_requested_id"].as_str() {
                    let plugin = message["panes"]
                        .as_array()
                        .and_then(|panes| panes.iter().find(|pane| pane["id"] == focused))
                        .and_then(|pane| pane["plugin"].as_str())
                        .unwrap_or(focused)
                        .to_owned();
                    out.events.push_back(Event::PaneFocus { plugin });
                }
            }
            "status" => {
                self.follow_mode(message);
                self.compaction_status(message, out);
            }
            "compact_boundary" => {
                let id = self
                    .turn
                    .compaction
                    .take()
                    .unwrap_or_else(|| str_of(message, "uuid").to_owned());
                let metadata = &message["compact_metadata"];
                let after = metadata["post_tokens"].as_u64().filter(|t| *t > 0);
                out.events.push_back(Event::Compaction {
                    id,
                    status: Status::Completed,
                    before_tokens: metadata["pre_tokens"].as_u64(),
                    after_tokens: after,
                });
            }
            subtype @ ("model_refusal_fallback" | "informational") => {
                if subtype == "informational" && message["level"] == "info" {
                    return;
                }
                let switched = if subtype == "model_refusal_fallback" {
                    // A local one is a subagent's own.
                    (message["scope"] != "local")
                        .then(|| (&message["original_model"], &message["fallback_model"]))
                } else {
                    let restriction = &message["model_restriction"];
                    Some((
                        &restriction["requested_model"],
                        &restriction["effective_model"],
                    ))
                };
                if let Some((Value::String(from), Value::String(to))) = switched {
                    out.events.push_back(Event::ModelSwitched {
                        from: from.clone(),
                        to: to.clone(),
                    });
                }
                let content = str_of(message, "content").to_owned();
                self.turn.notices.push(content.clone());
                // A Stop hook's passive system message arrives after every turn.
                let passive = message["level"] == "notice"
                    && content.starts_with("Stop says: ")
                    && message["prevent_continuation"] != true;
                if !passive {
                    out.events.push_back(Event::Notice {
                        id: str_of(message, "uuid").to_owned(),
                        message: content,
                    });
                }
            }
            "api_retry" => {
                let count = |key: &str| {
                    u32::try_from(message[key].as_u64().unwrap_or(1).max(1)).unwrap_or(u32::MAX)
                };
                out.events.push_back(Event::Retry {
                    attempt: count("attempt"),
                    max_attempts: count("max_retries"),
                    delay_ms: message["retry_delay_ms"]
                        .as_f64()
                        .map_or(0, |ms| ms.max(0.0) as u64),
                    failure: retry_failure(message),
                });
            }
            "notification" if message["key"] == "stop-hook-block-cap" => {
                out.events.push_back(Event::StopHookGaveUp);
            }
            "permission_denied" => {
                // A subagent reports to Claude, which goes on with what it says.
                if message["agent_id"].is_null() {
                    let tool = str_of(message, "tool_name");
                    out.events.push_back(Event::Blocked {
                        tool_id: str_of(message, "tool_use_id").to_owned(),
                        tool: tools::presentation(tool, None)
                            .0
                            .unwrap_or_else(|| tool.to_owned()),
                        reason: refusal(message),
                    });
                }
            }
            subtype if IGNORED_SYSTEM.contains(&subtype) => {}
            subtype => out.events.push_back(Event::Unknown {
                kind: format!("system.{subtype}"),
            }),
        }
    }

    fn follow_mode(&mut self, message: &Value) {
        if let Some(mode) = message["permissionMode"].as_str() {
            self.planning = mode == "plan";
        }
    }

    fn compaction_status(&mut self, message: &Value, out: &mut Out) {
        if message["status"] == "compacting" {
            if self.turn.compaction.is_none() {
                let id = str_of(message, "uuid").to_owned();
                self.turn.compaction = Some(id.clone());
                out.events.push_back(Event::Compaction {
                    id,
                    status: Status::Running,
                    before_tokens: None,
                    after_tokens: None,
                });
            }
            return;
        }
        let outcome = message["compact_result"].as_str();
        let settled = message["status"].is_null() && message.get("permissionMode").is_none();
        if outcome == Some("success") || (outcome.is_none() && !settled) {
            // The boundary that follows completes it with its token counts.
            return;
        }
        if let Some(id) = self.turn.compaction.take() {
            let status = if outcome == Some("failed") && !self.turn.interrupted {
                Status::Failed
            } else {
                Status::Interrupted
            };
            out.events.push_back(Event::Compaction {
                id,
                status,
                before_tokens: None,
                after_tokens: None,
            });
        }
    }

    fn task_started(&mut self, message: &Value, out: &mut Out) {
        let task_id = str_of(message, "task_id").to_owned();
        // Background shell commands are tool calls, not subagents.
        if message["task_type"] == "local_bash" {
            out.events.push_back(Event::BackgroundTask(background_task(
                message,
                Status::Running,
            )));
            self.ignored_tasks.insert(task_id);
            return;
        }
        // Housekeeping of the program itself is no work anybody started.
        if message["ambient"] == true || message["skip_transcript"] == true {
            self.ignored_tasks.insert(task_id);
            return;
        }
        let title = str_of(message, "description").to_owned();
        let tool_id = owned(message, "tool_use_id");
        let launcher = message["parent_task_id"]
            .as_str()
            .and_then(|id| self.task_named(id))
            .and_then(|at| self.subagents[at].info.tool_id.clone());
        let resumed_by_message = tool_id.as_ref().is_some_and(|id| {
            self.tools
                .iter()
                .any(|t| &t.id == id && t.name == "SendMessage")
        });
        let at = self.task_named(&task_id).unwrap_or_else(|| {
            if resumed_by_message {
                self.launch_wanted.push_back(task_id.clone());
            }
            if self.subagents.len() >= SUBAGENTS_KEPT
                && let Some(done) = self
                    .subagents
                    .iter()
                    .position(|t| t.info.status != Status::Running)
            {
                self.subagents.remove(done);
            }
            self.subagents.push(Task {
                info: Subagent {
                    task_id,
                    tool_id: tool_id.clone(),
                    parent_tool_id: None,
                    kind: None,
                    title: title.clone(),
                    prompt: None,
                    progress: None,
                    result: None,
                    status: Status::Running,
                    waits: false,
                    model: None,
                    effort: None,
                    total_tokens: None,
                    tool_calls: None,
                    workflow: None,
                },
                launches: Vec::new(),
                last_text: String::new(),
                effort_sought: false,
            });
            self.subagents.len() - 1
        });
        let task = &mut self.subagents[at];
        // A resumed task reports afresh.
        if task.info.status != Status::Running || std::mem::take(&mut task.info.waits) {
            task.info.status = Status::Running;
            task.info.progress = None;
            task.info.result = None;
            task.info.total_tokens = None;
            task.info.tool_calls = None;
        }
        task.info.kind = owned(message, "subagent_type").or(task.info.kind.take());
        task.info.title = title;
        task.info.prompt = owned(message, "prompt").or(task.info.prompt.take());
        if let Some(at) = self
            .launches
            .iter()
            .position(|l| Some(&l.tool_id) == tool_id.as_ref())
            && let Some(launch) = self.launches.remove(at)
        {
            task.info.parent_tool_id = task.info.parent_tool_id.take().or(launch.parent);
            task.info.model = task.info.model.take().or(launch.model);
            task.info.effort = task.info.effort.take().or(launch.effort);
        }
        task.info.parent_tool_id = task.info.parent_tool_id.take().or(launcher);
        if message["task_type"] == workflow::TASK_TYPE {
            let name = owned(message, "workflow_name");
            task.info.workflow = workflow::merge(task.info.workflow.as_ref(), name, None, message);
        }
        if let Some(id) = &tool_id
            && !task.launches.contains(id)
        {
            task.launches.push(id.clone());
        }
        out.events.push_back(Event::Subagent(task.info.clone()));
        if let Some(frames) = tool_id.and_then(|id| self.pending_children.remove(&id)) {
            for frame in frames {
                self.message(frame, out);
            }
        }
    }

    /// The call a resumed task was first launched by.
    pub(crate) fn launched_by(&mut self, task_id: &str, launch: String, out: &mut Out) {
        let Some(at) = self.task_named(task_id) else {
            return;
        };
        let task = &mut self.subagents[at];
        if task.info.tool_id.as_ref() == Some(&launch) {
            return;
        }
        task.info.tool_id = Some(launch.clone());
        task.launches.push(launch.clone());
        out.events.push_back(Event::Subagent(task.info.clone()));
        if let Some(frames) = self.pending_children.remove(&launch) {
            for frame in frames {
                self.message(frame, out);
            }
        }
    }

    fn task_named(&self, task_id: &str) -> Option<usize> {
        if self.ignored_tasks.contains(task_id) {
            return None;
        }
        self.subagents
            .iter()
            .position(|t| t.info.task_id == task_id)
    }

    /// A subagent stopped to go on when its own background work ends: what it said is no report
    /// yet.
    fn wait(&mut self, at: usize, out: &mut Out) {
        let info = &mut self.subagents[at].info;
        info.waits = true;
        info.progress = Some("Waiting for its own background work".to_owned());
        out.events.push_back(Event::Subagent(info.clone()));
    }

    /// A subagent ended. Its report closes its thread unless it was the last thing said there.
    fn settle(&mut self, at: usize, status: Status, result: Option<String>, out: &mut Out) {
        let task = &mut self.subagents[at];
        task.info.status = status;
        if std::mem::take(&mut task.info.waits) {
            task.info.progress = None;
        }
        let thread = task.info.tool_id.clone();
        if let Some(result) = &result {
            task.info.result = Some(result.clone());
        }
        let unsaid = result.filter(|r| {
            !r.trim().is_empty()
                && !(status == Status::Completed && collapsed(r) == collapsed(&task.last_text))
        });
        if let Some(text) = &unsaid {
            task.last_text.clone_from(text);
        }
        let id = format!("{}:result", task.info.task_id);
        // Only a subagent that answered has an effort to read.
        let answered = task.effort_sought;
        out.events.push_back(Event::Subagent(task.info.clone()));
        if answered {
            self.want_effort(at, true);
        }
        if status == Status::Cancelled {
            // A stopped subagent's running tools never report.
            let stopped: Vec<String> = self
                .tools
                .iter()
                .filter(|t| t.parent == thread)
                .map(|t| t.id.clone())
                .collect();
            for tool in stopped.into_iter().filter(|_| thread.is_some()) {
                self.end_tool(&tool, Status::Interrupted, &Output::None, out);
                self.stopped_tools.insert(tool);
            }
        }
        if let (Some(text), Some(parent)) = (unsaid, thread) {
            self.block(
                id,
                Some(parent),
                Channel::Text,
                text,
                Status::Completed,
                out,
            );
        }
    }

    fn rate_limit(&mut self, message: &Value, out: &mut Out) {
        let info = &message["rate_limit_info"];
        if !info.is_object() {
            return;
        }
        let allowed = |status: &Value| status == "allowed" || status == "allowed_warning";
        let overage = allowed(&info["overageStatus"])
            || info["isUsingOverage"] == true
            || info["overageInUse"] == true;
        let blocked = info["status"] == "rejected" && !overage;
        let window = owned(info, "rateLimitType");
        let resets_at = info["resetsAt"].as_i64().filter(|t| *t > 0);
        let key = window.clone().unwrap_or_else(|| "unknown".to_owned());
        if blocked {
            self.turn.rejected.retain(|(window, _)| *window != key);
            self.turn.rejected.push((key, resets_at));
        } else if allowed(&info["status"]) || overage {
            self.turn.rejected.retain(|(window, _)| *window != key);
        }
        let notice = format!(
            "{}:{}",
            window.as_deref().unwrap_or("unknown"),
            resets_at.unwrap_or_default()
        );
        let announce = blocked && self.turn.announced_limits.insert(notice.clone());
        let message = announce.then(|| paused_message(window.as_deref(), resets_at));
        out.events.push_back(Event::RateLimit(RateLimit {
            window,
            resets_at,
            utilization: info["utilization"].as_f64(),
            blocked,
        }));
        if let Some(message) = message {
            out.events.push_back(Event::Notice {
                id: notice,
                message,
            });
        }
    }

    /// The query is over. A turn still running ends here.
    pub(crate) fn closed(&mut self, error: Option<String>, out: &mut Out) {
        self.waiting = None;
        if self.turn.active {
            let status = if self.turn.interrupted {
                Status::Interrupted
            } else {
                Status::Failed
            };
            let failure = (status == Status::Failed).then(|| Failure {
                class: FailureClass::Transport,
                message: error
                    .clone()
                    .unwrap_or_else(|| "Provider turn failed.".to_owned()),
                code: None,
                retryable: None,
                resets_at: None,
            });
            self.end_turn(status, failure, out);
        }
        out.events.push_back(Event::Closed { error });
    }

    /// Ends a turn that gets no result of its own, subagents included.
    fn end_turn(&mut self, status: Status, failure: Option<Failure>, out: &mut Out) {
        self.end_open(status, out);
        let ending = if status == Status::Interrupted {
            Status::Cancelled
        } else {
            Status::Failed
        };
        for task in self
            .subagents
            .iter_mut()
            .filter(|t| t.info.status == Status::Running)
        {
            task.info.status = ending;
            out.events.push_back(Event::Subagent(task.info.clone()));
        }
        out.events.push_back(Event::TurnEnd { status, failure });
        self.turn = Turn::default();
        self.awaiting.clear();
        self.unread.clear();
    }

    /// A request from one of the SDK's callbacks.
    pub(crate) fn ask(&mut self, id: u64, kind: &str, payload: Value, out: &mut Out) {
        let other = match kind {
            "canUseTool" => return self.can_use_tool(id, payload, out),
            "elicitation" => AskKind::Elicitation,
            "userDialog" => AskKind::UserDialog,
            "hook" => AskKind::Hook,
            kind => {
                out.events.push_back(Event::Unknown {
                    kind: format!("request.{kind}"),
                });
                out.replies.push_back((id, Value::Null));
                return;
            }
        };
        self.pending.insert(id, Pending::Other);
        out.events.push_back(Event::Ask {
            id,
            kind: other,
            payload,
        });
    }

    fn can_use_tool(&mut self, id: u64, payload: Value, out: &mut Out) {
        let tool = str_of(&payload, "toolName").to_owned();
        let input = payload["input"].clone();
        let options = &payload["options"];
        let tool_id = str_of(options, "toolUseID").to_owned();
        let agent_id = owned(options, "agentID");
        match tool.as_str() {
            "AskUserQuestion" => {
                self.start_tool(&tool_id, &tool, input.clone(), None, out);
                out.events.push_back(Event::Question {
                    id,
                    tool_id: tool_id.clone(),
                    questions: questions(&input),
                });
                self.pending
                    .insert(id, Pending::Question { tool_id, input });
            }
            // The plan is captured here; Claude waits for the user's word in a later turn.
            "ExitPlanMode" => {
                if let Some(plan) = input["plan"]
                    .as_str()
                    .map(str::trim)
                    .filter(|p| !p.is_empty())
                {
                    out.events.push_back(Event::Plan {
                        id: tool_id.clone(),
                        markdown: plan.to_owned(),
                    });
                }
                out.replies.push_back((id, json!({
                    "behavior": "deny",
                    "message": "The client captured your proposed plan. Stop here and wait for the user's feedback or implementation request in a later turn.",
                    "toolUseID": tool_id,
                })));
            }
            _ => {
                if tool != "Agent" && agent_id.is_none() {
                    self.start_tool(&tool_id, &tool, input.clone(), None, out);
                }
                let prompt = input["command"]
                    .as_str()
                    .filter(|c| !c.trim().is_empty())
                    .or_else(|| options["title"].as_str())
                    .or_else(|| options["description"].as_str())
                    .or_else(|| options["decisionReason"].as_str())
                    .map_or_else(|| summarize(&tool, &input), str::to_owned);
                let reason = strip_ansi(str_of(options, "decisionReason"))
                    .trim()
                    .to_owned();
                out.events.push_back(Event::Permission(PermissionRequest {
                    id,
                    tool_id: tool_id.clone(),
                    tool: tool.clone(),
                    kind: tools::request_kind(&tool),
                    reason: (!reason.is_empty() && reason != prompt).then_some(reason),
                    prompt,
                    can_allow_for_session: options["suppressAlwaysAllowRule"] != true,
                    matched_ask_rule: !options["matchedAskRule"].is_null(),
                    agent_id,
                }));
                let suggestions = options["suggestions"]
                    .as_array()
                    .cloned()
                    .unwrap_or_default();
                self.pending.insert(
                    id,
                    Pending::Permission {
                        tool_id,
                        tool,
                        input,
                        suggestions,
                    },
                );
            }
        }
    }

    /// The SDK's `PermissionResult` for a decision; `None` when `id` is not waiting.
    pub(crate) fn decide(&mut self, id: u64, decision: &Decision) -> Option<Value> {
        let Some(Pending::Permission { .. }) = self.pending.get(&id) else {
            return None;
        };
        let Some(Pending::Permission {
            tool_id,
            tool,
            input,
            suggestions,
        }) = self.pending.remove(&id)
        else {
            return None;
        };
        Some(match decision {
            Decision::Allow => json!({
                "behavior": "allow", "updatedInput": input, "toolUseID": tool_id,
                "decisionClassification": "user_temporary",
            }),
            Decision::AllowForSession => {
                let mut updates: Vec<Value> = suggestions;
                for update in &mut updates {
                    update["destination"] = json!("session");
                }
                if updates.is_empty() {
                    updates.push(json!({
                        "type": "addRules", "rules": [{ "toolName": tool }],
                        "behavior": "allow", "destination": "session",
                    }));
                }
                json!({
                    "behavior": "allow", "updatedInput": input, "toolUseID": tool_id,
                    "decisionClassification": "user_permanent", "updatedPermissions": updates,
                })
            }
            Decision::Deny { feedback } => {
                let message = match feedback.as_deref().map(str::trim).filter(|f| !f.is_empty()) {
                    Some(feedback) => {
                        format!("The user declined this tool call and said:\n{feedback}")
                    }
                    None => "User declined tool execution.".to_owned(),
                };
                json!({ "behavior": "deny", "message": message, "toolUseID": tool_id, "decisionClassification": "user_reject" })
            }
            Decision::Cancel => json!({
                "behavior": "deny", "message": "User cancelled tool execution.", "toolUseID": tool_id,
                "decisionClassification": "user_reject", "interrupt": true,
            }),
        })
    }

    pub(crate) fn answer_question(
        &mut self,
        id: u64,
        answers: serde_json::Map<String, Value>,
    ) -> Option<Value> {
        let Some(Pending::Question { .. }) = self.pending.get(&id) else {
            return None;
        };
        let Some(Pending::Question { tool_id, input }) = self.pending.remove(&id) else {
            return None;
        };
        Some(json!({
            "behavior": "allow",
            "updatedInput": { "questions": input["questions"], "answers": answers },
            "toolUseID": tool_id,
        }))
    }

    pub(crate) fn answered(&mut self, id: u64) -> bool {
        self.pending.remove(&id).is_some()
    }

    /// The CLI withdrew a request: the callback still has to return something.
    pub(crate) fn cancel(&mut self, id: u64, out: &mut Out) {
        let reply = match self.pending.remove(&id) {
            Some(Pending::Permission { .. } | Pending::Question { .. }) => {
                json!({ "behavior": "deny", "message": "User cancelled tool execution." })
            }
            Some(Pending::Other) => Value::Null,
            None => return,
        };
        out.replies.push_back((id, reply));
        out.events.push_back(Event::Withdrawn { id });
    }
}

pub(crate) fn collapsed(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn todos(input: &Value) -> Vec<Todo> {
    input["todos"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|todo| {
            let text = todo["content"].as_str()?.trim();
            let status = match todo["status"].as_str() {
                Some("completed") => TodoStatus::Completed,
                Some("in_progress") => TodoStatus::InProgress,
                _ => TodoStatus::Pending,
            };
            (!text.is_empty()).then(|| Todo {
                text: text.to_owned(),
                status,
            })
        })
        .collect()
}

fn questions(input: &Value) -> Vec<Question> {
    let trimmed = |v: &Value| v.as_str().map(str::trim).unwrap_or_default().to_owned();
    input["questions"]
        .as_array()
        .into_iter()
        .flatten()
        .enumerate()
        .filter_map(|(index, q)| {
            let question = trimmed(&q["question"]);
            let header = Some(trimmed(&q["header"]))
                .filter(|h| !h.is_empty())
                .unwrap_or_else(|| format!("Question {}", index + 1));
            let options = q["options"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|o| {
                    let label = trimmed(&o["label"]);
                    let description = Some(trimmed(&o["description"])).filter(|d| !d.is_empty());
                    (!label.is_empty()).then(|| QuestionOption {
                        description: description.unwrap_or_else(|| label.clone()),
                        preview: owned(o, "preview"),
                        label,
                    })
                })
                .collect();
            (!question.is_empty()).then(|| Question {
                header,
                question,
                options,
                multi_select: q["multiSelect"] == true,
            })
        })
        .collect()
}

fn truncated(text: &str, chars: usize) -> &str {
    text.char_indices()
        .nth(chars)
        .map_or(text, |(at, _)| &text[..at])
}

fn summarize(tool: &str, input: &Value) -> String {
    for keys in [
        &["command", "cmd", "script"][..],
        &["file_path", "path", "filename", "fileName"],
    ] {
        if let Some(value) = keys
            .iter()
            .filter_map(|k| input[*k].as_str())
            .map(str::trim)
            .find(|v| !v.is_empty())
        {
            return format!("{tool}: {}", truncated(value, 400));
        }
    }
    let json = tools::stringify(input);
    if json.chars().count() <= 400 {
        format!("{tool}: {json}")
    } else {
        format!("{tool}: {}...", truncated(&json, 397))
    }
}

/// Removes the terminal escapes the CLI's prompt renderer can leave in a reason.
pub(crate) fn strip_ansi(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\x1b' {
            out.push(c);
            continue;
        }
        match chars.next() {
            // CSI: parameters end at a byte in the range @ to ~.
            Some('[') => {
                for c in chars.by_ref() {
                    if ('@'..='~').contains(&c) {
                        break;
                    }
                }
            }
            // OSC: ends at BEL or ESC backslash.
            Some(']') => {
                while let Some(c) = chars.next() {
                    if c == '\x07' || (c == '\x1b' && chars.next_if_eq(&'\\').is_some()) {
                        break;
                    }
                }
            }
            _ => {}
        }
    }
    out
}

fn paused_message(window: Option<&str>, resets_at: Option<i64>) -> String {
    let label = match window {
        Some("five_hour") => "5-hour ",
        Some("seven_day") => "7-day ",
        Some("seven_day_opus") => "7-day Opus ",
        Some("seven_day_sonnet") => "7-day Sonnet ",
        Some("seven_day_overage_included") => "7-day model ",
        Some("overage") => "overage ",
        _ => "",
    };
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|d| i64::try_from(d.as_secs()).ok());
    let wait = resets_at
        .zip(now)
        .map(|(at, now)| at.saturating_sub(now))
        .filter(|secs| (1..=30 * 24 * 60 * 60).contains(secs))
        .map(|secs| {
            let minutes = secs.unsigned_abs().div_ceil(60);
            match (minutes / 60, minutes % 60) {
                (0, _) => format!(" in {minutes}m"),
                (hours, 0) => format!(" in {hours}h"),
                (hours, rest) => format!(" in {hours}h {rest}m"),
            }
        })
        .unwrap_or_default();
    format!("Claude usage limit reached. This turn is paused until the {label}limit resets{wait}.")
}

/// A message from another session that Claude Code parked or let expire.
fn peer_message_hold(message: &Value, out: &mut Out) {
    let sender = ["from_name", "from"]
        .iter()
        .filter_map(|key| message[*key].as_str().map(str::trim))
        .find(|name| !name.is_empty())
        .unwrap_or("an unnamed sender");
    let state = str_of(message, "state");
    let held = || format!("Cross-session message from {sender} is held and has not been delivered");
    let notice = if state == "dropped" && message["outcome"] == "expired" {
        format!("Cross-session message from {sender} expired before it was delivered.")
    } else if state != "held" {
        return;
    } else {
        // Without a cause it only waits for room in the queue.
        match message["cause"].as_str() {
            None => return,
            Some("mode-mismatch") => {
                format!(
                    "{}: the sender runs in a different permission mode.",
                    held()
                )
            }
            Some("no-mode-asserted") => {
                format!("{}: the sender did not report its permission mode.", held())
            }
            Some("explicit-setting" | "invalid-setting") => format!(
                "{}: Claude Code's crossSessionInbound setting holds these messages.",
                held()
            ),
            Some(_) => format!("{}.", held()),
        }
    };
    out.events.push_back(Event::Notice {
        id: format!("{PEER_HOLD}/{}/{state}", str_of(message, "hold_id")),
        message: notice,
    });
}

fn retry_failure(message: &Value) -> Failure {
    let error = str_of(message, "error");
    let status = message["error_status"].as_f64().map(|s| s as i64);
    Failure {
        class: match status {
            Some(429) => FailureClass::UsageLimit,
            Some(_) => FailureClass::Provider,
            None => FailureClass::Transport,
        },
        message: format!("Claude API {}.", error.replace('_', " ")),
        code: Some(status.map_or_else(|| error.to_owned(), |s| format!("api_error_{s}"))),
        retryable: Some(true),
        resets_at: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Account, SessionStart};

    #[test]
    fn workflow_launch_finishes_while_its_child_keeps_running() {
        let options = SessionOptions::new(
            Account {
                config_dir: None,
                base_env: Some(Default::default()),
            },
            "claude".into(),
            "test",
            SessionStart::New {
                id: "session".to_owned(),
            },
        );
        let mut translator = Translator::new(&options);
        let mut out = Out::default();
        translator.start_tool("launch", "Workflow", json!({}), None, &mut out);
        translator.task_started(
            &json!({
                "task_type":"local_workflow", "task_id":"task", "tool_use_id":"launch",
                "workflow_name":"receipt", "description":"Return a word"
            }),
            &mut out,
        );
        translator.user(&json!({
            "message":{"content":[{"type":"tool_result","tool_use_id":"launch","content":"Started"}]},
            "tool_use_result":{"taskType":"local_workflow","runId":"receipt-1"}
        }), &mut out);
        let statuses = out
            .events
            .iter()
            .filter_map(|event| match event {
                Event::Tool(call) if call.id == "launch" => Some(call.status),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(statuses, [Status::Running, Status::Completed]);
        assert!(translator.tools.is_empty());
        assert_eq!(translator.subagents[0].info.status, Status::Running);
        assert!(
            translator.subagents[0]
                .info
                .workflow
                .as_ref()
                .is_some_and(|workflow| workflow
                    .run_handles
                    .as_ref()
                    .and_then(|handles| handles.run_id.as_deref())
                    == Some("receipt-1"))
        );
    }
}
