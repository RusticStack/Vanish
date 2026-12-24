//! What each turn item contributes to the chat (`session-logic`'s timeline
//! entries): a message, a line of work, a card, or nothing.

use std::sync::Arc;

use serde_json::Value;
use vanish_contracts::{
    OrchestrationV2TurnItem as TurnItem, OrchestrationV2TurnItemStatus as Status,
};

use crate::item::{head, is_active};
use crate::row::{HtmlRenderRow, McpAppRow, PagePicture, PlanStatus, Role, Source, Text};
use crate::tool::{output, own};
use crate::work::{Paths, Work};

const WORKSPACE_PREPARATION: &str = "Preparing workspace";
const PREPARATION_FAILURE_CODE: &str = "workspace_preparation_failed";

/// An attempt of a run, as far as folding looks at it.
#[derive(Debug, PartialEq)]
pub(crate) struct Attempt {
    pub id: Text,
    pub run_id: Text,
    pub superseded: bool,
    pub completed_at: Option<i64>,
}

#[derive(Debug, Clone)]
pub(crate) enum Kind {
    Message(Role),
    /// A tool call, thought, notice or wake notification.
    Work(Arc<Work>),
    Plan(PlanStatus),
    HtmlRender(Arc<HtmlRenderRow>),
    Sent(Text),
    McpApp(Arc<McpAppRow>),
    /// Forks, handoffs, interrupts, requests and subagents.
    Event,
}

#[derive(Debug, Clone)]
pub(crate) struct Entry {
    /// The message id for messages, else the item id.
    pub id: Text,
    pub source: Source,
    pub created_at: i64,
    pub attempt: Option<Arc<Attempt>>,
    /// Sent by this client and not yet recorded.
    pub optimistic: bool,
    pub kind: Kind,
}

/// An item's contribution, apart from other items and context.
#[derive(Debug)]
pub(crate) enum Derived {
    Skip,
    Message(Role),
    Work {
        work: Arc<Work>,
        mcp_app: Option<Arc<McpAppRow>>,
    },
    /// The status comes from the plan artifacts.
    Plan,
    HtmlRender(Arc<HtmlRenderRow>),
    Sent(Text),
    Event,
}

fn is_workspace_preparation(item: &TurnItem) -> bool {
    match item {
        TurnItem::CommandExecution(v) if v.input == WORKSPACE_PREPARATION => true,
        _ if head(item).status != Status::Cancelled => false,
        TurnItem::RunInterruptRequest(_) | TurnItem::RunInterruptResult(_) => true,
        TurnItem::Error(v) => v.failure.code.as_deref() == Some(PREPARATION_FAILURE_CODE),
        _ => false,
    }
}

fn skipped(item: &TurnItem) -> bool {
    if is_workspace_preparation(item) && head(item).deferred.is_none() {
        return true;
    }
    match item {
        TurnItem::Checkpoint(_) => true,
        // A reply the provider withdrew after a retry replaced it.
        TurnItem::AssistantMessage(v) => {
            v.status == Status::Cancelled
                && v.text.is_empty()
                && v.attachments.as_ref().is_none_or(Vec::is_empty)
        }
        TurnItem::UserMessage(v) => {
            v.status == Status::Pending && crate::text::wire(&v.input_intent) == "queued_turn"
        }
        _ => false,
    }
}

fn bounded(value: &Value) -> Option<&str> {
    value
        .as_str()
        .filter(|text| !text.is_empty() && crate::text::utf16_len(text) <= 256)
}

fn clamp_height(height: f64) -> u32 {
    height.round().clamp(80.0, 2000.0) as u32
}

fn measured_heights(value: Option<&Value>) -> Vec<(u32, u32)> {
    let Some(entries) = value
        .and_then(Value::as_array)
        .filter(|entries| entries.len() <= 24)
    else {
        return Vec::new();
    };
    let heights: Option<Vec<(u32, u32)>> = entries
        .iter()
        .map(|entry| {
            let [width, height] = entry.as_array()?.as_slice() else {
                return None;
            };
            let width = width.as_f64().filter(|w| w.fract() == 0.0)?;
            if !(1.0..=10_000.0).contains(&width) {
                return None;
            }
            Some((width as u32, clamp_height(height.as_f64()?)))
        })
        .collect();
    let mut heights = heights.unwrap_or_default();
    heights.sort_by_key(|pair| pair.0);
    heights
}

fn pictures(value: Option<&Value>) -> Vec<PagePicture> {
    let size = |value: &Value| {
        let size = value.as_u64().filter(|size| (1..=10_000).contains(size))?;
        u32::try_from(size).ok()
    };
    let pictures = value.and_then(Value::as_array).into_iter().flatten();
    pictures
        .take(4)
        .filter_map(|picture| {
            Some(PagePicture {
                attachment_id: bounded(picture.get("attachmentId")?)?.into(),
                width: size(picture.get("width")?)?,
                height: size(picture.get("height")?)?,
            })
        })
        .collect()
}

/// The completed `html_render` call's page.
fn html_render(tool_name: &str, result: &Value) -> Option<HtmlRenderRow> {
    if own::tool_id(tool_name)? != "html_render" {
        return None;
    }
    let envelope = output::envelope(result, false);
    if envelope.failed {
        return None;
    }
    let data = envelope.data?;
    let render = data.get("htmlRender")?;
    let title = render.get("title")?.as_str()?.trim();
    let title = crate::text::utf16_prefix(title, 200);
    Some(HtmlRenderRow {
        attachment_id: bounded(render.get("attachmentId")?)?.into(),
        title: if title.is_empty() { "HTML" } else { title }.into(),
        height: clamp_height(render.get("height")?.as_f64()?),
        heights: measured_heights(render.get("heights")),
        pictures: pictures(render.get("pictures")),
    })
}

fn sent_message(tool_name: &str, result: &Value) -> Option<String> {
    (own::tool_id(tool_name)? == "send_to_user")
        .then(|| output::sent_message(result))
        .flatten()
}

fn claude_name_part(name: &str) -> String {
    let mut part = String::with_capacity(name.len());
    for c in name.chars() {
        if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
            part.push(c);
        } else {
            (0..c.len_utf16()).for_each(|_| part.push('_'));
        }
    }
    part
}

/// Claude Code's name for a server's tool.
fn claude_tool_name(server: &str, tool: &str) -> String {
    let mut prefix = claude_name_part(server);
    if server.starts_with("claude.ai ") {
        let mut collapsed = String::with_capacity(prefix.len());
        for c in prefix.chars() {
            if c != '_' || !collapsed.ends_with('_') {
                collapsed.push(c);
            }
        }
        let trimmed = collapsed.strip_prefix('_').unwrap_or(&collapsed);
        prefix = trimmed.strip_suffix('_').unwrap_or(trimmed).to_owned();
    }
    format!("mcp__{prefix}__{}", claude_name_part(tool))
}

/// The app a tool result opens. Server and tool must match the call, so a tool
/// cannot pose as another app's source.
fn mcp_app(tool_name: &str, result: &Value) -> Option<Value> {
    if !tool_name.contains('.') && !tool_name.starts_with("mcp__") {
        return None;
    }
    let mut data = output::envelope(result, false).data?;
    let app = data.remove("vanishMcpApp")?;
    bounded(app.get("attachmentId")?)?;
    let server = bounded(app.get("server")?)?;
    let tool = bounded(app.get("tool")?)?;
    let uri = app.get("resourceUri")?.as_str()?;
    if uri.len() > 4096 || !uri.starts_with("ui://") {
        return None;
    }
    (tool_name
        .strip_prefix(server)
        .and_then(|rest| rest.strip_prefix('.'))
        == Some(tool)
        || tool_name == claude_tool_name(server, tool))
    .then_some(app)
}

/// Changes whenever a viewer must reload what the item holds.
fn detail_revision(item: &TurnItem) -> String {
    let head = head(item);
    if is_active(head.status) || head.status == Status::Idle {
        "live".to_owned()
    } else {
        head.updated_at.to_string()
    }
}

pub(crate) fn derive(source: &Source, paths: Paths<'_>) -> Derived {
    let item = &source.item;
    if skipped(item) {
        return Derived::Skip;
    }
    match item {
        TurnItem::UserMessage(_) => return Derived::Message(Role::User),
        TurnItem::AssistantMessage(_) => return Derived::Message(Role::Assistant),
        TurnItem::ProposedPlan(_) => return Derived::Plan,
        TurnItem::Fork(_)
        | TurnItem::Handoff(_)
        | TurnItem::RunInterruptRequest(_)
        | TurnItem::RunInterruptResult(_)
        | TurnItem::SecretRequest(_)
        | TurnItem::HandoffRequest(_)
        | TurnItem::LinkRequest(_)
        | TurnItem::Subagent(_) => return Derived::Event,
        _ => {}
    }
    let mut app = None;
    if let TurnItem::DynamicTool(v) = item
        && let Some(name) = v.tool_name.as_deref()
        && let Some(result) = &v.output
    {
        if v.status == Status::Completed {
            if let Some(render) = html_render(name, result) {
                return Derived::HtmlRender(Arc::new(render));
            }
            if let Some(text) = sent_message(name, result) {
                return Derived::Sent(text.into());
            }
        }
        app = mcp_app(name, result).map(|app| {
            Arc::new(McpAppRow {
                source_thread_id: source.source_thread_id.as_str().into(),
                item_id: source.source_item_id.as_str().into(),
                revision: detail_revision(item).into(),
                app: Arc::new(app),
            })
        });
    }
    Derived::Work {
        work: Arc::new(Work::new(source, paths)),
        mcp_app: app,
    }
}

impl Entry {
    pub(crate) fn item(&self) -> &TurnItem {
        &self.source.item
    }

    pub(crate) fn run_id(&self) -> Option<&str> {
        head(self.item()).run_id
    }

    /// The same entry as far as rows can tell.
    pub(crate) fn same(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.source, &other.source)
            && self.attempt == other.attempt
            && self.optimistic == other.optimistic
            && match (&self.kind, &other.kind) {
                (Kind::Message(a), Kind::Message(b)) => a == b,
                (Kind::Work(a), Kind::Work(b)) => Arc::ptr_eq(a, b),
                (Kind::Plan(a), Kind::Plan(b)) => a == b,
                (Kind::HtmlRender(a), Kind::HtmlRender(b)) => Arc::ptr_eq(a, b),
                (Kind::Sent(a), Kind::Sent(b)) => Arc::ptr_eq(a, b),
                (Kind::McpApp(a), Kind::McpApp(b)) => Arc::ptr_eq(a, b),
                (Kind::Event, Kind::Event) => true,
                _ => false,
            }
    }

    pub(crate) fn work(&self) -> Option<&Work> {
        match &self.kind {
            Kind::Work(work) => Some(work),
            _ => None,
        }
    }

    pub(crate) fn is_message(&self, role: Role) -> bool {
        matches!(self.kind, Kind::Message(found) if found == role)
    }

    /// The run of an entry that is output of a run.
    pub(crate) fn output_run_id(&self) -> Option<&str> {
        match self.kind {
            Kind::Message(Role::User) | Kind::Event => None,
            _ => self.run_id(),
        }
    }

    /// The run of a message or line of work, at a response boundary.
    pub(crate) fn boundary_run_id(&self) -> Option<&str> {
        match self.kind {
            Kind::Message(_) | Kind::Work(_) => self.run_id(),
            _ => None,
        }
    }

    pub(crate) fn is_steer(&self) -> bool {
        matches!(self.item(), TurnItem::UserMessage(v) if crate::message::is_steer(v))
    }

    pub(crate) fn is_notification(&self) -> bool {
        matches!(self.kind, Kind::Work(_)) && matches!(self.item(), TurnItem::Notification(_))
    }

    /// A prompt or a wake notification: what an answer answers.
    pub(crate) fn starts_response(&self) -> bool {
        self.is_message(Role::User) && !self.is_steer() || self.is_notification()
    }

    pub(crate) fn is_streaming(&self) -> bool {
        matches!(self.item(), TurnItem::AssistantMessage(v) if v.streaming)
            && matches!(self.kind, Kind::Message(_))
    }

    pub(crate) fn is_compaction(&self) -> bool {
        matches!(self.kind, Kind::Work(_)) && matches!(self.item(), TurnItem::Compaction(_))
    }

    /// When what the entry shows was last current.
    pub(crate) fn end(&self) -> i64 {
        let head = head(self.item());
        match self.kind {
            Kind::Message(_) => head.updated_at.epoch_millis(),
            Kind::Work(_) if matches!(head.status, Status::Interrupted | Status::Cancelled) => head
                .completed_at
                .map_or(self.created_at, |at| at.epoch_millis().max(self.created_at)),
            _ => self.created_at,
        }
    }

    pub(crate) fn ordinal(&self) -> Option<u64> {
        (!self.optimistic).then(|| head(self.item()).ordinal)
    }
}
