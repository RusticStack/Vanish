//! A turn item as a line of the work log: what it says, its icon, whether it failed and which kind
//! of action it was.

use std::borrow::Cow;
use std::sync::Arc;

use serde_json::Value;
use vanish_contracts::OrchestrationV2TurnItem as TurnItem;

use crate::item::{head, is_active};
use crate::message::{question_answer, question_card, question_preview};
use crate::paths::{image_preview, workspace_relative};
use crate::re::Matches as _;
use crate::row::{Icon, Source, Surface, Text, Tone, ToolSource, ToolStatus, WorkEntry};
use crate::text::{collapse_whitespace, trimmed, wire};
use crate::tool::activity::{self, Activity};
use crate::tool::{command, output, own};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Action {
    LinkPr,
    UnlinkPr,
    WatchPr,
    UnwatchPr,
    Read,
    Edit,
    Command,
    ThreadCreate,
    Browser,
    Device,
    FileSearch,
    CodeSearch,
    Search,
    Other,
    Update,
}

impl Action {
    fn pull_request(summary: &str) -> Option<Self> {
        Some(match summary {
            "link-pr" => Self::LinkPr,
            "unlink-pr" => Self::UnlinkPr,
            "watch-pr" => Self::WatchPr,
            "unwatch-pr" => Self::UnwatchPr,
            _ => return None,
        })
    }

    pub(crate) const fn is_search(self) -> bool {
        matches!(self, Self::FileSearch | Self::CodeSearch | Self::Search)
    }

    const fn icon(self) -> Option<Icon> {
        Some(match self {
            Self::LinkPr | Self::UnlinkPr | Self::WatchPr | Self::UnwatchPr => Icon::PullRequest,
            Self::Read => Icon::Eye,
            Self::Edit => Icon::SquarePen,
            Self::Command => Icon::Terminal,
            Self::ThreadCreate => Icon::Vanish,
            Self::Browser => Icon::Browser,
            Self::Device => Icon::Device,
            Self::Search => Icon::Globe,
            Self::FileSearch | Self::CodeSearch => Icon::Search,
            Self::Update => Icon::Hammer,
            Self::Other => return None,
        })
    }
}

/// The Vanish tool a line stands for.
pub(crate) struct OwnTool {
    pub name: String,
    pub icon: Icon,
    pub action: Option<Action>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Work {
    pub entry: Arc<WorkEntry>,
    /// The line before a tool or file specific label replaces it.
    pub raw_label: Text,
    pub action: Action,
    /// Failed, counting what the command itself says.
    pub failed: bool,
}

/// What a label needs from the settings.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Paths<'a> {
    pub root: Option<&'a str>,
    pub windows_host: bool,
}

pub(crate) fn title(item: &TurnItem) -> Option<&str> {
    head(item).title.and_then(trimmed)
}

/// The text behind a line, when the item has one.
pub(crate) fn detail(item: &TurnItem) -> Option<Cow<'_, str>> {
    fn borrowed(text: &str) -> Option<Cow<'_, str>> {
        (!text.is_empty()).then_some(Cow::Borrowed(text))
    }
    match item {
        TurnItem::Compaction(v) => v.summary.as_deref().and_then(borrowed),
        TurnItem::Reasoning(v) => borrowed(&v.text),
        TurnItem::FileSearch(v) => v.pattern.as_deref().and_then(borrowed),
        TurnItem::WebSearch(v) => {
            let patterns = v.patterns.as_deref().unwrap_or_default();
            (!patterns.is_empty()).then(|| Cow::Owned(patterns.join(", ")))
        }
        TurnItem::Error(v) => Some(Cow::Owned(provider_error(v).1)),
        TurnItem::ApprovalRequest(v) => Some(Cow::Owned(
            v.prompt
                .clone()
                .unwrap_or_else(|| wire(&v.request_kind).into()),
        )),
        _ => None,
    }
}

pub(crate) fn command_of(item: &TurnItem) -> Option<&str> {
    match item {
        TurnItem::CommandExecution(v) => Some(&v.input),
        _ => None,
    }
}

pub(crate) fn changed_files(item: &TurnItem) -> Vec<&str> {
    match item {
        TurnItem::FileChange(v) => match v.changes.as_deref() {
            Some(changes) if !changes.is_empty() => {
                changes.iter().map(|change| change.path.as_str()).collect()
            }
            _ => vec![&v.file_name],
        },
        _ => Vec::new(),
    }
}

/// The paths a read names.
pub(crate) fn read_paths(item: &TurnItem) -> Vec<&str> {
    let changed = changed_files(item);
    if !changed.is_empty() {
        return changed;
    }
    match item {
        TurnItem::DynamicTool(v) => activity::file_paths(&v.input, true),
        _ => Vec::new(),
    }
}

/// The name of a kind of tool.
fn tool_title(item: &TurnItem) -> Option<&str> {
    let fallback = match item {
        TurnItem::CommandExecution(_) => "Command",
        TurnItem::FileChange(_) => "File change",
        TurnItem::FileSearch(_) => "File search",
        TurnItem::WebSearch(_) => "Web search",
        TurnItem::DynamicTool(v) => v.tool_name.as_deref().unwrap_or("Tool"),
        _ => return None,
    };
    Some(title(item).unwrap_or(fallback))
}

pub(crate) fn tool_input(item: &TurnItem) -> Cow<'_, Value> {
    match item {
        TurnItem::DynamicTool(v) => Cow::Borrowed(&v.input),
        TurnItem::CommandExecution(v) => Cow::Owned(Value::String(v.input.clone())),
        _ => Cow::Owned(Value::Null),
    }
}

pub(crate) fn tool_output(item: &TurnItem) -> Cow<'_, Value> {
    match item {
        TurnItem::DynamicTool(v) => v
            .output
            .as_ref()
            .map_or(Cow::Owned(Value::Null), Cow::Borrowed),
        TurnItem::CommandExecution(v) => Cow::Owned(
            v.output
                .as_ref()
                .map_or(Value::Null, |text| Value::String(text.clone())),
        ),
        _ => Cow::Owned(Value::Null),
    }
}

/// The name a Vanish tool definition is looked up by.
pub(crate) fn tool_name<'a>(item: &'a TurnItem, raw_label: &'a str) -> &'a str {
    if let TurnItem::DynamicTool(v) = item
        && let Some(name) = v.tool_name.as_deref().filter(|name| !name.is_empty())
    {
        return name;
    }
    match tool_title(item) {
        Some(title) if own::tool_id(title).is_some() => title,
        _ => raw_label,
    }
}

pub(crate) fn definition(item: &TurnItem, raw_label: &str) -> Option<&'static own::Definition> {
    let name = tool_name(item, raw_label);
    own::tool_id(name)?;
    own::definition(name, &tool_input(item))
}

fn own_tool_from(
    definition: Option<&'static own::Definition>,
    item: &TurnItem,
    status: Option<ToolStatus>,
) -> Option<OwnTool> {
    let definition = definition?;
    let input = tool_input(item);
    let result = tool_output(item);
    let failed = own::result_failed(&result);
    let status = if failed {
        Some(ToolStatus::Failed)
    } else {
        status
    };
    Some(OwnTool {
        name: definition.label(status, &input),
        icon: definition.icon,
        action: Action::pull_request(definition.summary),
    })
}

pub(crate) fn own_tool(
    item: &TurnItem,
    raw_label: &str,
    status: Option<ToolStatus>,
) -> Option<OwnTool> {
    own_tool_from(definition(item, raw_label), item, status)
}

/// GitHub, for the short rows about a pull request: watching and linking it,
/// and being woken by it.
fn pull_request_link(item: &TurnItem, presentation: Option<&OwnTool>) -> Option<String> {
    if let TurnItem::Notification(v) = item {
        let vanish_contracts::OrchestrationV2NotificationSource::Monitor(monitor) = &v.source
        else {
            return None;
        };
        let stamp = monitor.pull_request.as_ref()?;
        return Some(format!(
            "https://{}/{}/pull/{}",
            stamp.host.as_str(),
            stamp.repository.as_str(),
            stamp.number
        ));
    }
    presentation?.action?;
    own::pull_request_link(&tool_input(item), &tool_output(item))
}

fn is_command_title(value: &str) -> bool {
    matches!(
        own::without_completed(value),
        "Ran command" | "Run command" | "Command"
    )
}

/// A status a live line speaks in.
pub(crate) const fn live_status(status: Option<ToolStatus>, present: bool) -> ToolStatus {
    match status {
        Some(
            status @ (ToolStatus::Completed
            | ToolStatus::Failed
            | ToolStatus::Declined
            | ToolStatus::Stopped
            | ToolStatus::Idle),
        ) => status,
        Some(ToolStatus::InProgress) => ToolStatus::InProgress,
        None if present => ToolStatus::InProgress,
        None => ToolStatus::Completed,
    }
}

const fn generic_command_label(status: ToolStatus) -> &'static str {
    match status {
        ToolStatus::InProgress => "Running command",
        ToolStatus::Failed => "Failed command",
        ToolStatus::Declined => "Declined command",
        ToolStatus::Stopped => "Stopped command",
        ToolStatus::Completed | ToolStatus::Idle => "Ran command",
    }
}

/// The label of a command that did not record what it ran.
fn commandless_label(item: &TurnItem, status: ToolStatus) -> Option<&'static str> {
    let TurnItem::CommandExecution(v) = item else {
        return None;
    };
    if !v.input.trim().is_empty() {
        return None;
    }
    title(item)
        .is_none_or(is_command_title)
        .then(|| generic_command_label(status))
}

/// The command's description, prefixed with how it went.
fn command_description(
    item: &TurnItem,
    status: Option<ToolStatus>,
    failed: bool,
) -> Option<String> {
    let TurnItem::CommandExecution(v) = item else {
        return None;
    };
    let label = v.description.as_deref().and_then(trimmed)?;
    Some(match status {
        Some(ToolStatus::Declined) => format!("Declined · {label}"),
        Some(ToolStatus::Stopped) => format!("Stopped · {label}"),
        Some(ToolStatus::InProgress) => format!("Running · {label}"),
        _ if failed => format!("Failed · {label}"),
        _ => label.to_owned(),
    })
}

/// `Edited path`, for a change that creates or edits one kind of file.
pub(crate) fn file_label(
    item: &TurnItem,
    status: Option<ToolStatus>,
    path: &str,
) -> Option<String> {
    let TurnItem::FileChange(v) = item else {
        return None;
    };
    let create = match activity::file_change_operation(v)?.as_str() {
        "create" => true,
        "edit" => false,
        _ => return None,
    };
    Some(match status? {
        ToolStatus::Declined => format!("Declined · {path}"),
        ToolStatus::Stopped => format!("Stopped · {path}"),
        ToolStatus::Failed if create => format!("Failed to create {path}"),
        ToolStatus::Failed => format!("Failed to edit {path}"),
        ToolStatus::InProgress if create => format!("Creating {path}"),
        ToolStatus::InProgress => format!("Editing {path}"),
        ToolStatus::Completed if create => format!("Created {path}"),
        ToolStatus::Completed => format!("Edited {path}"),
        ToolStatus::Idle => return None,
    })
}

/// The search a call's input describes.
fn search_of(item: &TurnItem) -> Option<String> {
    match item {
        TurnItem::DynamicTool(v) => {
            let has_keys = |value: &&Value| value.as_object().is_some_and(|o| !o.is_empty());
            let nested = ["rawInput", "input"]
                .iter()
                .find_map(|key| v.input.get(*key).filter(has_keys))
                .or_else(|| v.input.get("item")?.get("input").filter(has_keys));
            activity::search_label(nested.unwrap_or(&v.input))
        }
        TurnItem::FileSearch(v) => {
            activity::search_label_from(v.pattern.as_deref().and_then(trimmed), None, None)
        }
        _ => None,
    }
}

re!(GREP, r"(?i)(?-u:\b)grep(?-u:\b)");

fn is_local_code_search(item: &TurnItem, raw_label: &str) -> bool {
    match item {
        TurnItem::FileSearch(_) => true,
        TurnItem::WebSearch(_) => GREP.hits(own::without_completed(
            tool_title(item).unwrap_or(raw_label),
        )),
        _ => false,
    }
}

fn action_of(
    item: &TurnItem,
    raw_label: &str,
    presentation: Option<&OwnTool>,
    viewed: bool,
    tool_like: bool,
) -> Action {
    if matches!(item, TurnItem::ThreadCreated(_)) {
        return Action::ThreadCreate;
    }
    if let Some(presentation) = presentation {
        if let Some(action) = presentation.action {
            return action;
        }
        match presentation.icon {
            Icon::Browser => return Action::Browser,
            Icon::Device => return Action::Device,
            _ => {}
        }
    }
    if viewed {
        return Action::Read;
    }
    let fallback = if tool_like {
        Action::Other
    } else {
        Action::Update
    };
    if matches!(
        item,
        TurnItem::ApprovalRequest(_) | TurnItem::UserInputRequest(_)
    ) {
        return fallback;
    }
    if let TurnItem::FileSearch(v) = item
        && let (Some(title), Some(pattern)) = (v.title.as_deref(), v.pattern.as_deref())
        && let Some(glob) = activity::search_label_from(None, trimmed(pattern), None)
        && (title == glob || title.starts_with(&format!("{glob} in ")))
    {
        return Action::FileSearch;
    }
    let name = match item {
        TurnItem::DynamicTool(v) => v.tool_name.as_deref(),
        _ => tool_title(item),
    };
    let classified = match item {
        TurnItem::CommandExecution(_) => Activity::Command,
        TurnItem::FileChange(_) => Activity::FileChange,
        TurnItem::WebSearch(_) => Activity::Search,
        _ => activity::classify_name(name),
    };
    match classified {
        Activity::Read => Action::Read,
        Activity::FileChange => Action::Edit,
        Activity::Command => Action::Command,
        Activity::Search
            if matches!(item, TurnItem::WebSearch(_)) && !is_local_code_search(item, raw_label) =>
        {
            Action::Search
        }
        Activity::Search => Action::CodeSearch,
        Activity::Other if is_local_code_search(item, raw_label) => Action::CodeSearch,
        Activity::Other => fallback,
    }
}

/// `(display_failed, failed)` — computed together so tool output is scanned once.
fn failure_flags(
    item: &TurnItem,
    def: Option<&'static own::Definition>,
    tone: Tone,
    status: Option<ToolStatus>,
    tool_like: bool,
) -> (bool, bool) {
    if tone == Tone::Error || matches!(status, Some(ToolStatus::Failed | ToolStatus::Declined)) {
        return (true, true);
    }
    // Reasoning is the model's own prose, not tool output.
    if !tool_like || matches!(item, TurnItem::Reasoning(_)) {
        return (false, false);
    }
    if def.is_some() && own::result_failed(&tool_output(item)) {
        return (true, true);
    }
    if let TurnItem::CommandExecution(v) = item {
        if let Some(code) = v.exit_code {
            let f = code != 0;
            return (f, f);
        }
        if v.output_indicates_failure == Some(true) {
            return (true, true);
        }
        if let Some(text) = v.output.as_deref()
            && output::output_indicates_failure(crate::text::utf16_prefix(text, 32_768))
        {
            return (true, true);
        }
    }
    let detail = detail(item);
    let detail_text = detail.as_deref().unwrap_or_default();
    if !detail_text.is_empty() && output::output_indicates_failure(detail_text) {
        return (true, true);
    }
    let command_failed = if let Some(command) = command_of(item).filter(|c| !c.is_empty()) {
        if detail_text.is_empty() {
            output::output_indicates_failure(command)
        } else {
            let mut combined = String::with_capacity(detail_text.len() + 1 + command.len());
            combined.push_str(detail_text);
            combined.push('\n');
            combined.push_str(command);
            output::output_indicates_failure(&combined)
        }
    } else {
        false
    };
    (false, command_failed)
}

fn tool_status(item: &TurnItem) -> Option<ToolStatus> {
    use vanish_contracts::OrchestrationV2TurnItemStatus as Status;
    if matches!(item, TurnItem::Notification(_)) {
        return None;
    }
    let head = head(item);
    Some(match head.status {
        Status::Pending | Status::Running | Status::Waiting => ToolStatus::InProgress,
        Status::Completed => ToolStatus::Completed,
        Status::Idle => ToolStatus::Idle,
        Status::Failed => ToolStatus::Failed,
        Status::Cancelled | Status::Interrupted => {
            if head.non_execution == Some("declined") {
                ToolStatus::Declined
            } else {
                ToolStatus::Stopped
            }
        }
    })
}

fn tone_of(item: &TurnItem) -> Tone {
    match item {
        TurnItem::Reasoning(_) => Tone::Thinking,
        TurnItem::CommandExecution(_)
        | TurnItem::FileChange(_)
        | TurnItem::FileSearch(_)
        | TurnItem::WebSearch(_)
        | TurnItem::DynamicTool(_)
        | TurnItem::Subagent(_)
        | TurnItem::ThreadCreated(_)
        | TurnItem::UserInputRequest(_)
        | TurnItem::ApprovalRequest(_) => Tone::Tool,
        _ => Tone::Info,
    }
}

fn plural<'a>(count: u64, one: &'a str, other: &'a str) -> &'a str {
    if count == 1 { one } else { other }
}

/// The headline and message of a provider error, retries included.
pub(crate) fn provider_error(
    item: &vanish_contracts::OrchestrationV2TurnItemError,
) -> (String, String) {
    use vanish_contracts::OrchestrationV2TurnItemStatus as Status;
    let usage_limit = wire(&item.failure.class) == "usage_limit";
    let Some(retry) = &item.retry else {
        let label = if usage_limit {
            "Usage limit reached".to_owned()
        } else {
            item.title
                .as_deref()
                .and_then(trimmed)
                .unwrap_or("Provider error")
                .to_owned()
        };
        return (label, item.failure.message.clone());
    };
    let progress = match retry.max_attempts {
        Some(max) => format!("{}/{max}", retry.attempt),
        None => retry.attempt.to_string(),
    };
    let retries = plural(retry.attempt, "retry", "retries");
    let label = match item.status {
        Status::Running => format!("Retrying provider ({progress})"),
        Status::Completed => format!("Provider recovered ({progress} {retries})"),
        Status::Failed if usage_limit => {
            format!("Usage limit reached after {progress} {retries}")
        }
        Status::Failed => format!("Provider error after {progress} {retries}"),
        _ => format!("Provider retry stopped ({progress})"),
    };
    let mut detail = item.failure.message.clone();
    if item.status == Status::Running
        && let Some(delay) = retry.retry_delay_ms.filter(|delay| *delay > 0)
    {
        if delay < 1_000 {
            detail.push_str(&format!(" Retrying in {delay}ms."));
        } else {
            // Seconds to one decimal, rounded half up, without a trailing zero.
            let tenths = (delay + 50) / 100;
            let fraction = match tenths % 10 {
                0 => String::new(),
                digit => format!(".{digit}"),
            };
            detail.push_str(&format!(" Retrying in {}{fraction}s.", tenths / 10));
        }
    }
    (label, detail)
}

/// A token count as `12.3K`.
pub(crate) fn format_tokens(value: u64) -> String {
    if value < 1_000 {
        return value.to_string();
    }
    let mut unit: u32 = 0;
    // The unit is chosen after rounding, so 999,999 reads 1M.
    while unit < 3 && value >= (1_999 * 1_000_u64.pow(unit + 1)).div_ceil(2) {
        unit += 1;
    }
    let scale = 1_000_u64.pow(unit + 1);
    let digits: u32 = if value / scale >= 100 {
        0
    } else if value / scale >= 10 {
        1
    } else {
        2
    };
    let step = scale / 10_u64.pow(digits);
    let rounded = (value + step / 2) / step;
    let power = 10_u64.pow(digits);
    let fraction = rounded % power;
    let suffix = ["K", "M", "B", "T"][unit as usize];
    if fraction == 0 {
        format!("{}{suffix}", rounded / power)
    } else {
        format!(
            "{}.{fraction:0width$}{suffix}",
            rounded / power,
            width = digits as usize
        )
    }
}

/// Both token counts of a finished compaction.
pub(crate) fn token_counts(item: &TurnItem) -> Option<(String, String)> {
    let TurnItem::Compaction(v) = item else {
        return None;
    };
    if v.status == vanish_contracts::OrchestrationV2TurnItemStatus::Running {
        return None;
    }
    Some((
        format_tokens(v.before_token_count?),
        format_tokens(v.after_token_count?),
    ))
}

fn compaction_label(item: &TurnItem) -> String {
    use vanish_contracts::OrchestrationV2TurnItemStatus as Status;
    let status = head(item).status;
    match status {
        Status::Failed => "Context compaction failed".to_owned(),
        Status::Cancelled | Status::Interrupted => "Context compaction stopped".to_owned(),
        _ if is_active(status) => "Compacting context".to_owned(),
        _ => match token_counts(item) {
            Some((before, after)) => format!("Context compacted {before} → {after} tokens"),
            None => "Context compacted".to_owned(),
        },
    }
}

/// The line before file, command and tool specific labels.
fn raw_label(item: &TurnItem) -> String {
    let titled = |fallback: &str| title(item).unwrap_or(fallback).to_owned();
    match item {
        TurnItem::Notification(v) => v.summary.clone(),
        TurnItem::ThreadCreated(_) => "Created thread".to_owned(),
        TurnItem::Compaction(_) => compaction_label(item),
        TurnItem::Reasoning(_) => titled("Thinking"),
        TurnItem::CommandExecution(_) => titled("Ran command"),
        TurnItem::FileChange(v) => title(item).map_or_else(
            || match v.changes.as_deref() {
                Some(changes) if changes.len() > 1 => format!("Changed {} files", changes.len()),
                _ => format!("Changed {}", v.file_name),
            },
            str::to_owned,
        ),
        TurnItem::FileSearch(_) => title(item)
            .map(str::to_owned)
            .or_else(|| search_of(item))
            .unwrap_or_else(|| "Searched files".to_owned()),
        TurnItem::WebSearch(_) => titled("Searched the web"),
        TurnItem::SystemNotice(v) => v.message.clone(),
        TurnItem::Error(v) => provider_error(v).0,
        TurnItem::DynamicTool(v) => title(item).map_or_else(
            || {
                let name = v
                    .tool_name
                    .clone()
                    .unwrap_or_else(|| "Tool call".to_owned());
                match activity::classify(None, v.tool_name.as_deref()) {
                    Activity::Read => activity::read_label(
                        activity::file_paths(&v.input, true)
                            .first()
                            .copied()
                            .unwrap_or_default(),
                        0,
                    ),
                    Activity::Search => activity::search_label(&v.input).unwrap_or(name),
                    _ => name,
                }
            },
            str::to_owned,
        ),
        TurnItem::TodoList(v) => {
            let status = |step: &vanish_contracts::OrchestrationV2PlanStep| wire(&step.status);
            let done = v.steps.iter().filter(|s| status(s) == "completed").count();
            let current = v
                .steps
                .iter()
                .find(|s| status(s) == "running")
                .or_else(|| v.steps.iter().find(|s| status(s) == "pending"));
            let total = v.steps.len();
            match current {
                Some(step) => format!("Tasks {done}/{total} · {}", step.text),
                None => format!("Tasks {done}/{total}"),
            }
        }
        TurnItem::ApprovalRequest(_) => titled("Approval requested"),
        TurnItem::UserInputRequest(v) => titled(if v.question_answer.is_some() {
            "Answered questions"
        } else {
            "Input requested"
        }),
        _ => title(item).map_or_else(
            || crate::subagent::type_name(item).replace('_', " "),
            str::to_owned,
        ),
    }
}

fn capitalized(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

struct Facts<'a> {
    item: &'a TurnItem,
    raw_label: &'a str,
    presentation: Option<&'a OwnTool>,
    status: Option<ToolStatus>,
    action: Action,
    display_failed: bool,
    viewed: bool,
}

/// The line a row shows for an item.
fn display_label(facts: &Facts<'_>, tone: Tone, paths: Paths<'_>) -> String {
    let Facts {
        item,
        raw_label,
        presentation,
        status,
        action,
        display_failed,
        viewed,
    } = *facts;
    if matches!(item, TurnItem::SystemNotice(_)) {
        return raw_label.to_owned();
    }
    if matches!(item, TurnItem::Reasoning(_)) || tone == Tone::Thinking {
        let thought = detail(item)
            .map(|d| collapse_whitespace(&d))
            .unwrap_or_default();
        return if thought.is_empty() {
            raw_label.to_owned()
        } else {
            thought
        };
    }
    if let Some(presentation) = presentation {
        return presentation.name.clone();
    }
    if let Some(label) = command_description(item, status, display_failed) {
        return label;
    }
    if let Some(command) = command_of(item).filter(|c| !c.trim().is_empty()) {
        return command::display_text(command);
    }
    if let Some(label) = commandless_label(item, live_status(status, false)) {
        return label.to_owned();
    }
    let search = action.is_search();
    if search {
        let label = match item {
            TurnItem::FileSearch(_) => Some(raw_label.to_owned()),
            _ => search_of(item),
        };
        if let Some(label) = label.filter(|l| !l.is_empty()) {
            return label;
        }
    }
    if action == Action::Read {
        let read = read_paths(item);
        if let Some(first) = read.first() {
            let first = workspace_relative(first, paths.root);
            if !first.is_empty() {
                return activity::read_label(&first, read.len() - 1);
            }
        }
    }
    if let TurnItem::DynamicTool(v) = item
        && let Some(title) =
            activity::dynamic_tool_title(v.tool_name.as_deref(), &v.input, v.title.as_deref())
    {
        return title;
    }
    let provider_retry = matches!(item, TurnItem::Error(v) if v.retry.is_some());
    if let Some(detail) = detail(item)
        && let Some(detail) = trimmed(&detail)
        && !provider_retry
        && action != Action::Read
        && !(search && detail.contains(['\r', '\n']))
    {
        return detail.to_owned();
    }
    let changed = changed_files(item);
    if let Some(first) = changed.first() {
        let path = workspace_relative(first, paths.root);
        return if changed.len() == 1 {
            file_label(item, status, &path).unwrap_or(path)
        } else {
            format!("{path} +{} more", changed.len() - 1)
        };
    }
    if action == Action::Read && !viewed {
        return "Read file".to_owned();
    }
    capitalized(own::without_completed(
        tool_title(item)
            .filter(|t| !t.is_empty())
            .unwrap_or(raw_label),
    ))
}

/// A web address an icon may load.
fn icon_url(value: Option<&Value>, data: bool) -> bool {
    value.and_then(Value::as_str).is_some_and(|url| {
        let url = url.trim().to_ascii_lowercase();
        url.len() <= 4096
            && (url.starts_with("http://")
                || url.starts_with("https://")
                || data && url.starts_with("data:"))
    })
}

fn usable_icon(icon: &impl serde::Serialize) -> Option<Arc<Value>> {
    let icon = serde_json::to_value(icon).ok()?;
    let usable = match icon.get("_tag")?.as_str()? {
        "website" => icon_url(icon.get("pageUrl"), false),
        "native-app" => true,
        "themed-logo" => icon_url(icon.get("logoUrl"), true),
        _ => false,
    };
    usable.then(|| Arc::new(icon))
}

pub(crate) struct ToolFacts {
    pub surface: Option<Surface>,
    pub source: Option<Arc<ToolSource>>,
    /// The kind of the source: browser, computer or integration.
    pub source_kind: Option<String>,
    pub icon: Option<Arc<Value>>,
}

/// The surface, source and icon a tool reported.
pub(crate) fn tool_facts(item: &TurnItem) -> ToolFacts {
    macro_rules! reported {
        ($v:ident) => {
            (
                $v.tool_surface.as_ref().map(wire),
                $v.tool_source.as_ref(),
                $v.tool_icon.as_ref(),
            )
        };
    }
    let (surface, source, icon) = crate::item::each!(item, v => reported!(v));
    let retained = source.and_then(|source| {
        let key = trimmed(&source.key).filter(|k| k.len() <= 512)?;
        let name = trimmed(&source.name).filter(|n| n.len() <= 160)?;
        let kind = wire(&source.kind);
        Some((
            ToolSource {
                key: key.into(),
                name: name.into(),
                icon: source.icon.as_ref().and_then(usable_icon),
            },
            kind,
        ))
    });
    let surface = match surface.as_deref() {
        Some("browser") => Some(Surface::Browser),
        Some("computer") => Some(Surface::Computer),
        _ => match retained.as_ref().map(|(_, kind)| kind.as_str()) {
            Some("computer") => Some(Surface::Computer),
            Some("browser") => Some(Surface::Browser),
            _ => match item {
                TurnItem::DynamicTool(v)
                    if v.tool_name
                        .as_deref()
                        .is_some_and(|name| activity::drives_computer(name, &v.input)) =>
                {
                    Some(Surface::Computer)
                }
                _ => None,
            },
        },
    };
    let (source, source_kind) = match retained {
        Some((source, kind)) if surface != Some(Surface::Computer) || kind == "computer" => {
            (Some(Arc::new(source)), Some(kind.into()))
        }
        _ if surface == Some(Surface::Computer) => (
            Some(Arc::new(ToolSource {
                key: "computer-use".into(),
                name: "Computer Use".into(),
                icon: None,
            })),
            Some("computer".to_owned()),
        ),
        _ => (None, None),
    };
    ToolFacts {
        surface,
        source,
        source_kind,
        icon: icon.and_then(usable_icon),
    }
}

/// The image a tool looked at.
pub(crate) fn viewed_image_path(item: &TurnItem, action: Action) -> Option<String> {
    if let TurnItem::DynamicTool(v) = item
        && let Some(path) = v.viewed_image_path.as_deref().and_then(image_preview)
    {
        return Some(path.to_owned());
    }
    if action != Action::Read {
        return None;
    }
    detail(item)
        .as_deref()
        .and_then(image_preview)
        .map(str::to_owned)
}

fn entry_icon(
    item: &TurnItem,
    tone: Tone,
    action: Action,
    surface: Option<Surface>,
    presentation: Option<&OwnTool>,
) -> Icon {
    match item {
        TurnItem::Notification(v) => {
            if wire(&v.outcome) == "failed" {
                return Icon::CircleAlert;
            }
            use vanish_contracts::OrchestrationV2NotificationSource as From;
            return match v.source {
                From::Subagent(_) | From::DelegatedTask(_) => Icon::Bot,
                From::Command(_) => Icon::Terminal,
                From::Monitor(_) => Icon::Eye,
                From::BackgroundTask => Icon::Zap,
                From::System(_) => Icon::Vanish,
            };
        }
        TurnItem::SystemNotice(v) => {
            return if v.level.as_ref().is_some_and(|level| wire(level) == "info") {
                Icon::Zap
            } else {
                Icon::CircleAlert
            };
        }
        TurnItem::UserInputRequest(_) | TurnItem::ApprovalRequest(_) => return Icon::MessageCircle,
        TurnItem::TodoList(_) => return Icon::ListTodo,
        _ => {}
    }
    match surface {
        Some(Surface::Browser) => return Icon::Browser,
        Some(Surface::Computer) => return Icon::Computer,
        None => {}
    }
    if let TurnItem::DynamicTool(v) = item
        && v.tool_name
            .as_deref()
            .is_some_and(activity::is_javascript_repl)
    {
        return Icon::Code;
    }
    if let Some(presentation) = presentation {
        return presentation.icon;
    }
    if let Some(icon) = action.icon() {
        return icon;
    }
    match item {
        TurnItem::DynamicTool(_) => Icon::Wrench,
        TurnItem::Subagent(_) => Icon::Bot,
        _ => match tone {
            Tone::Error => Icon::CircleAlert,
            Tone::Thinking => Icon::Brain,
            Tone::Info => Icon::Check,
            Tone::Tool => Icon::Zap,
        },
    }
}

/// Whether opening the line shows more than the line itself.
fn has_body(item: &TurnItem, label: &str, viewed: Option<&str>) -> bool {
    let says = |text: &str| !text.trim().is_empty();
    let more = |text: &str| says(text) && text.trim() != label.trim();
    viewed.is_some()
        || match item {
            TurnItem::Reasoning(v) => says(&v.text),
            TurnItem::CommandExecution(v) => {
                says(&v.input)
                    || v.output_omitted == Some(true)
                    || v.output.as_deref().is_some_and(says)
                    || v.exit_code.is_some_and(|code| code != 0)
            }
            TurnItem::FileChange(_) => true,
            TurnItem::FileSearch(v) => {
                v.results.as_ref().is_some_and(|found| !found.is_empty())
                    || v.pattern.as_deref().is_some_and(says)
            }
            TurnItem::WebSearch(v) => {
                v.results.as_ref().is_some_and(|found| !found.is_empty())
                    || v.patterns.as_ref().is_some_and(|asked| !asked.is_empty())
            }
            TurnItem::DynamicTool(v) => {
                v.output_omitted == Some(true)
                    || v.output.as_ref().is_some_and(|output| !empty(output))
                    || !empty(&v.input)
            }
            TurnItem::ApprovalRequest(v) => v.prompt.as_deref().is_some_and(more),
            TurnItem::UserInputRequest(v) => !v.questions.is_empty(),
            TurnItem::Notification(v) => {
                v.detail_truncated == Some(true)
                    || v.detail.as_deref().map_or_else(|| more(&v.summary), more)
            }
            TurnItem::SystemNotice(v) => more(&v.message),
            TurnItem::Error(v) => more(&provider_error(v).1),
            TurnItem::TodoList(v) => !v.steps.is_empty(),
            TurnItem::Compaction(v) => v.summary.as_deref().is_some_and(more),
            _ => false,
        }
}

/// Input or output of a tool that says nothing.
fn empty(value: &Value) -> bool {
    match value {
        Value::Null => true,
        Value::String(text) => text.trim().is_empty(),
        Value::Array(items) => items.is_empty(),
        Value::Object(fields) => fields.is_empty(),
        Value::Bool(_) | Value::Number(_) => false,
    }
}

/// The changed files an opened line lists.
fn body_files(
    item: &TurnItem,
    detail: Option<&str>,
    viewed: Option<&str>,
    paths: Paths<'_>,
) -> Vec<String> {
    let images: Vec<String> = viewed
        .map(|image| {
            vec![
                image.trim().to_owned(),
                workspace_relative(image, paths.root),
            ]
        })
        .unwrap_or_default();
    let mut listed: Vec<String> = Vec::new();
    for file in changed_files(item) {
        let shown = workspace_relative(file, paths.root);
        if images.iter().any(|image| image == file || *image == shown)
            || Some(file.trim()) == detail
            || Some(shown.as_str()) == detail
            || listed.contains(&shown)
        {
            continue;
        }
        listed.push(shown);
    }
    listed
}

/// The text of an opened line: tool input, command, detail and files.
pub(crate) fn expanded_body(work: &Work, paths: Paths<'_>) -> Option<String> {
    let item = &work.entry.source.item;
    let viewed = work.viewed_image(item);
    let label = work.entry.label.trim();
    let mut blocks: Vec<String> = Vec::new();
    let mut add = |value: &str| {
        let text = value.trim();
        if !text.is_empty() && text != label && !blocks.iter().any(|block| block == text) {
            blocks.push(text.to_owned());
        }
    };
    if let TurnItem::DynamicTool(v) = item
        && let Ok(input) = serde_json::to_string_pretty(&v.input)
    {
        add(&format!("Tool input\n{input}"));
    }
    if let Some(command) = command_of(item) {
        add(command);
    }
    let detail = detail(item);
    let detail = detail.as_deref().map(str::trim);
    if let Some(detail) = detail
        && Some(detail) != viewed.as_deref().map(str::trim)
    {
        add(detail);
    }
    let files = body_files(item, detail, viewed.as_deref(), paths);
    if !files.is_empty() {
        add(&files.join("\n"));
    }
    (!blocks.is_empty()).then(|| blocks.join("\n\n"))
}

impl Work {
    pub(crate) fn new(source: &Source, paths: Paths<'_>) -> Self {
        let item = &source.item;
        let head = head(item);
        let raw = raw_label(item);
        let tone = tone_of(item);
        let status = tool_status(item);
        let tool_like = matches!(tone, Tone::Tool | Tone::Thinking | Tone::Error)
            || command_of(item).is_some_and(|c| !c.trim().is_empty())
            || matches!(
                item,
                TurnItem::CommandExecution(_) | TurnItem::FileChange(_) | TurnItem::WebSearch(_)
            );
        let facts = tool_facts(item);
        let def = definition(item, &raw);
        let presentation = own_tool_from(def, item, status);
        let viewed_field = matches!(
            item,
            TurnItem::DynamicTool(v)
                if v.viewed_image_path.as_deref().and_then(image_preview).is_some()
        );
        let action = action_of(item, &raw, presentation.as_ref(), viewed_field, tool_like);
        let (display_failed, failed) = failure_flags(item, def, tone, status, tool_like);
        // The file may not exist until the call runs.
        let viewed = if matches!(status, Some(ToolStatus::Failed | ToolStatus::InProgress)) {
            None
        } else {
            viewed_image_path(item, action)
        };
        let mut label = display_label(
            &Facts {
                item,
                raw_label: &raw,
                presentation: presentation.as_ref(),
                status,
                action,
                display_failed,
                viewed: viewed_field,
            },
            tone,
            paths,
        );
        let question = match item {
            TurnItem::UserInputRequest(v) => question_card(v).map(Arc::new),
            _ => None,
        };
        if let Some(answers) = question_answer(item) {
            let preview = question_preview(answers);
            if !preview.is_empty() {
                label = preview;
            }
        }
        let expandable = question.is_some() || has_body(item, &label, viewed.as_deref());
        let link = pull_request_link(item, presentation.as_ref()).map(Text::from);
        let raw_label: Text = raw.into();
        let label_text: Text = if label == *raw_label {
            Arc::clone(&raw_label)
        } else {
            label.into()
        };
        let entry = WorkEntry {
            link,
            id: head.id.into(),
            label: label_text,
            icon: entry_icon(item, tone, action, facts.surface, presentation.as_ref()),
            tool_icon: facts.icon,
            tone,
            status,
            failed: display_failed,
            tool_like,
            expandable,
            created_at: head.created_at(),
            tool_source: facts.source,
            question,
            source: Arc::clone(source),
        };
        Self {
            entry: Arc::new(entry),
            raw_label,
            action,
            failed,
        }
    }

    pub(crate) fn item(&self) -> &TurnItem {
        &self.entry.source.item
    }

    /// The viewed image an opened line shows.
    fn viewed_image(&self, item: &TurnItem) -> Option<String> {
        if matches!(
            self.entry.status,
            Some(ToolStatus::Failed | ToolStatus::InProgress)
        ) {
            None
        } else {
            viewed_image_path(item, self.action)
        }
    }

    pub(crate) fn status(&self) -> Option<ToolStatus> {
        self.entry.status
    }

    /// The same line, no longer running: a thought the turn moved past.
    pub(crate) fn settled(&self) -> Self {
        let mut entry = (*self.entry).clone();
        entry.status = Some(ToolStatus::Completed);
        Self {
            entry: Arc::new(entry),
            ..self.clone()
        }
    }

    pub(crate) fn succeeded(&self) -> bool {
        self.entry.tool_like
            && !self.failed
            && matches!(self.status(), None | Some(ToolStatus::Completed))
    }

    /// Tool calls that have neither succeeded nor failed are hidden until
    /// their group is open.
    pub(crate) fn is_visible_in_group(&self, expanded: bool) -> bool {
        if let TurnItem::Reasoning(v) = self.item() {
            return !v.text.trim().is_empty();
        }
        expanded && self.status() == Some(ToolStatus::InProgress)
            || self.status() == Some(ToolStatus::Stopped)
            || !self.entry.tool_like
            || self.failed
            || self.succeeded()
    }

    pub(crate) fn is_active_turn_activity(&self) -> bool {
        match self.status() {
            Some(status) => status == ToolStatus::InProgress,
            None => self.entry.tool_like,
        }
    }

    pub(crate) fn is_foldable_trailing(&self) -> bool {
        self.status() != Some(ToolStatus::InProgress) && !self.entry.failed
    }

    /// The label of a row that stands for one call; `None` leaves the line's own.
    pub(crate) fn single_call_label(&self) -> Option<String> {
        let item = self.item();
        if matches!(item, TurnItem::Reasoning(_)) {
            let thought = detail(item)
                .map(|d| collapse_whitespace(&d))
                .unwrap_or_default();
            return Some(if thought.is_empty() {
                "Thought".to_owned()
            } else {
                thought
            });
        }
        let status = self.status().or(Some(ToolStatus::Completed));
        if let Some(presentation) = own_tool(item, &self.raw_label, status) {
            return Some(presentation.name);
        }
        match item {
            TurnItem::DynamicTool(v) => {
                activity::dynamic_tool_title(v.tool_name.as_deref(), &v.input, v.title.as_deref())
            }
            TurnItem::WebSearch(_) => tool_title(item).map(str::to_owned),
            _ => None,
        }
    }

    /// The line while the turn is on this call.
    pub(crate) fn live_label(&self, active: bool, paths: Paths<'_>) -> String {
        let item = self.item();
        let status = live_status(self.status(), active);
        if matches!(item, TurnItem::Reasoning(_)) {
            let thought = detail(item)
                .map(|d| collapse_whitespace(&d))
                .unwrap_or_default();
            return if !thought.is_empty() {
                thought
            } else if status == ToolStatus::InProgress {
                "Thinking".to_owned()
            } else {
                "Thought".to_owned()
            };
        }
        if let Some(presentation) = own_tool(item, &self.raw_label, Some(status)) {
            return presentation.name;
        }
        if let Some(label) = command_description(item, self.status(), self.entry.failed) {
            return label;
        }
        if let Some(command) = command_of(item).map(str::trim).filter(|c| !c.is_empty()) {
            let Some(program) = command::program_name(command, paths.windows_host) else {
                return generic_command_label(status).to_owned();
            };
            let verb = match status {
                ToolStatus::InProgress => "Running",
                ToolStatus::Failed => "Failed",
                ToolStatus::Declined => "Declined",
                ToolStatus::Stopped => "Stopped",
                ToolStatus::Completed | ToolStatus::Idle => "Ran",
            };
            return format!("{verb} {program}");
        }
        match commandless_label(item, status) {
            Some(label) => label.to_owned(),
            None => self.entry.label.to_string(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::format_tokens;

    #[test]
    fn token_counts_round_into_units() {
        assert_eq!(format_tokens(999), "999");
        assert_eq!(format_tokens(1_000), "1K");
        assert_eq!(format_tokens(1_005), "1.01K");
        assert_eq!(format_tokens(12_345), "12.3K");
        assert_eq!(format_tokens(999_499), "999K");
        assert_eq!(format_tokens(999_500), "1M");
        // Only an all-zero fraction is dropped.
        assert_eq!(format_tokens(2_500_000_000), "2.50B");
    }
}
