//! Maps thread items and error details to the neutral event types.

use std::sync::LazyLock;

use regex_lite::Regex;
use serde_json::{Map, Value, json};

use crate::event::{FailureClass, FileChange, FileOperation, Tool, ToolCall, ToolStatus};
use crate::patch;
use crate::protocol as p;

#[expect(clippy::unwrap_used, reason = "the pattern is a constant")]
static RETRY_PROGRESS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\b(\d+)\s*/\s*(\d+)\b").unwrap());
#[expect(clippy::unwrap_used, reason = "the pattern is a constant")]
static IMAGE_DATA_URL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^data:(image/[a-z0-9.+-]+);base64,([A-Za-z0-9+/=]+)$").unwrap()
});

pub(crate) fn or_else(value: &str, fallback: impl FnOnce() -> String) -> String {
    match value.trim() {
        "" => fallback(),
        trimmed => trimmed.to_owned(),
    }
}

/// The variant name of a `codexErrorInfo` value.
pub(crate) fn error_code(info: &Value) -> Option<&str> {
    info.as_str()
        .or_else(|| info.as_object()?.keys().next().map(String::as_str))
}

pub(crate) fn http_status(info: &Value) -> Option<u16> {
    let status = info.as_object()?.values().next()?["httpStatusCode"].as_u64()?;
    u16::try_from(status).ok()
}

/// The status of the last attempt when Codex gave up retrying.
fn exhaustion_status(info: &Value) -> Option<u64> {
    info["responseTooManyFailedAttempts"]["httpStatusCode"].as_u64()
}

/// Exhaustion on 429 is a usage or rate limit too.
pub(crate) fn usage_limit(info: &Value) -> bool {
    matches!(
        error_code(info),
        Some("usageLimitExceeded" | "rateLimitExceeded")
    ) || exhaustion_status(info) == Some(429)
}

pub(crate) fn failure_class(info: &Value) -> FailureClass {
    if usage_limit(info) {
        return FailureClass::UsageLimit;
    }
    let dropped = [
        "responseStreamDisconnected",
        "responseStreamConnectionFailed",
        "httpConnectionFailed",
    ]
    .iter()
    .find_map(|key| info.get(key))
    .is_some_and(|detail| detail["httpStatusCode"].is_null());
    if dropped {
        FailureClass::TransportError
    } else {
        FailureClass::ProviderError
    }
}

/// Whether a failure says too little to decide its class on its own.
pub(crate) fn needs_evidence(info: &Value) -> bool {
    match error_code(info) {
        Some("other") => true,
        Some("responseTooManyFailedAttempts") => exhaustion_status(info).is_none(),
        _ => false,
    }
}

/// `(attempt, max attempts)` from a message such as "Reconnecting... 2/5".
pub(crate) fn retry_progress(message: &str) -> Option<(u32, u32)> {
    let captures = RETRY_PROGRESS.captures(message)?;
    let number = |index| captures.get(index)?.as_str().parse::<u32>().ok();
    Some((number(1)?, number(2)?)).filter(|&(attempt, max)| attempt >= 1 && max >= 1)
}

pub(crate) fn file_changes(changes: Vec<p::FileUpdateChange>) -> Vec<FileChange> {
    changes
        .into_iter()
        .map(|change| {
            let (operation, move_path) = match change.kind {
                p::PatchChangeKind::Add => (FileOperation::Add, None),
                p::PatchChangeKind::Delete => (FileOperation::Delete, None),
                p::PatchChangeKind::Update { move_path } => (FileOperation::Update, move_path),
                _ => (FileOperation::Update, None),
            };
            FileChange {
                path: change.path,
                operation,
                move_path,
                diff: change.diff,
            }
        })
        .collect()
}

fn item_status(status: &str) -> ToolStatus {
    match status {
        "inProgress" => ToolStatus::Running,
        "failed" => ToolStatus::Failed,
        "declined" => ToolStatus::Declined,
        "interrupted" => ToolStatus::Interrupted,
        "cancelled" => ToolStatus::Cancelled,
        _ => ToolStatus::Completed,
    }
}

/// Codex derives a search's `query` from its action, so values often repeat.
fn web_queries(action: Option<p::WebSearchAction>, query: String) -> Vec<String> {
    let mut values = Vec::new();
    match action {
        Some(p::WebSearchAction::Search { queries, query }) => {
            values.extend(queries.into_iter().flatten());
            values.extend(query);
        }
        Some(p::WebSearchAction::OpenPage { url }) => values.extend(url),
        Some(p::WebSearchAction::FindInPage { pattern, url }) => {
            values.extend(pattern);
            values.extend(url);
        }
        _ => {}
    }
    values.push(query);
    let mut queries: Vec<String> = Vec::new();
    for value in values {
        let value = value.trim();
        if !value.is_empty() && !queries.iter().any(|known| known == value) {
            queries.push(value.to_owned());
        }
    }
    queries
}

/// What an MCP tool returned: its structured content, keeping images alongside it.
fn mcp_result(result: p::McpToolCallResult) -> Value {
    let structured = result.structured_content;
    let empty = match &structured {
        Value::Null => true,
        Value::Object(fields) => fields.is_empty(),
        Value::Array(items) => items.is_empty(),
        _ => false,
    };
    if empty {
        return result.content.into();
    }
    if result.content.iter().any(|block| block["type"] == "image") {
        return json!({ "content": result.content, "structuredContent": structured });
    }
    structured
}

fn dynamic_output(
    content: Option<Vec<p::DynamicToolCallOutputContentItem>>,
    success: Option<bool>,
) -> Option<Value> {
    let Some(content) = content else {
        return (success == Some(false)).then(|| json!({ "success": false }));
    };
    let blocks = content.into_iter().filter_map(|block| match block {
        p::DynamicToolCallOutputContentItem::InputText { text } => {
            Some(json!({ "type": "inputText", "text": text }))
        }
        p::DynamicToolCallOutputContentItem::InputImage { image_url } => {
            Some(match IMAGE_DATA_URL.captures(&image_url) {
                Some(data) => json!({
                    "type": "image",
                    "mimeType": data[1].to_ascii_lowercase(),
                    "data": &data[2],
                }),
                None => json!({ "type": "inputImage", "imageUrl": image_url }),
            })
        }
        p::DynamicToolCallOutputContentItem::InputAudio { audio_url } => {
            Some(json!({ "type": "inputAudio", "audioUrl": audio_url }))
        }
        _ => None,
    });
    Some(Value::Array(blocks.collect()))
}

/// The tool call an item describes, with the terminal's process id for a command.
/// Messages, reasoning, plans and items this client does not show give `None`.
///
/// `completed` says the item arrived with `item/completed`.
pub(crate) fn tool_call(
    item: p::ThreadItem,
    completed: bool,
) -> Option<(ToolCall, Option<String>)> {
    // Some items carry no status: they are done when the item is.
    let by_event = if completed {
        ToolStatus::Completed
    } else {
        ToolStatus::Running
    };
    let mut process = None;
    let (item_id, status, tool) = match item {
        p::ThreadItem::CommandExecution {
            id,
            command,
            cwd,
            aggregated_output,
            exit_code,
            process_id,
            status,
            ..
        } => {
            process = process_id;
            let tool = Tool::Command {
                command,
                cwd: Some(cwd),
                output: aggregated_output,
                exit_code: exit_code.and_then(|code| i32::try_from(code).ok()),
            };
            (id, item_status(status.as_str()), tool)
        }
        p::ThreadItem::FileChange {
            id,
            changes,
            status,
        } => {
            let changes = file_changes(changes);
            let patch = patch::display_patch(&changes);
            (
                id,
                item_status(status.as_str()),
                Tool::FileChange { changes, patch },
            )
        }
        p::ThreadItem::McpToolCall {
            id,
            server,
            tool,
            arguments,
            result,
            error,
            status,
            ..
        } => {
            let result = result.map(mcp_result);
            let output = match (error, result) {
                (None, result) => result,
                (Some(error), None) => Some(json!({ "error": error.message })),
                (Some(error), Some(result)) => {
                    Some(json!({ "error": error.message, "result": result }))
                }
            };
            let tool = Tool::Mcp {
                server,
                tool,
                input: arguments,
                output,
            };
            (id, item_status(status.as_str()), tool)
        }
        p::ThreadItem::DynamicToolCall {
            id,
            namespace,
            tool,
            arguments,
            content_items,
            success,
            status,
            ..
        } => {
            let name = match namespace.as_deref().map(str::trim) {
                Some(namespace) if !namespace.is_empty() => format!("{namespace}.{tool}"),
                _ => tool,
            };
            let tool = Tool::Other {
                name,
                input: arguments,
                output: dynamic_output(content_items, success),
            };
            (id, item_status(status.as_str()), tool)
        }
        p::ThreadItem::WebSearch {
            id, action, query, ..
        } => {
            let queries = web_queries(action, query);
            (id, by_event, Tool::WebSearch { queries })
        }
        p::ThreadItem::ImageView { id, path } => {
            let tool = Tool::Other {
                name: "view_image".to_owned(),
                input: json!({ "path": path }),
                output: None,
            };
            (id, by_event, tool)
        }
        p::ThreadItem::ImageGeneration {
            id,
            status,
            failure,
            saved_path,
            revised_prompt,
            transparent_background,
            ..
        } => {
            let status = match status.as_str() {
                "cancelled" => ToolStatus::Cancelled,
                "failed" => ToolStatus::Failed,
                _ if failure.is_some() => ToolStatus::Failed,
                _ => by_event,
            };
            let mut input = Map::new();
            if let Some(prompt) = revised_prompt {
                input.insert("prompt".to_owned(), prompt.into());
            }
            if let Some(transparent) = transparent_background {
                input.insert("transparent_background".to_owned(), transparent.into());
            }
            let tool = Tool::Other {
                name: "image_gen.imagegen".to_owned(),
                input: input.into(),
                output: saved_path.map(|path| json!({ "savedPath": path })),
            };
            (id, status, tool)
        }
        p::ThreadItem::CollabAgentToolCall {
            id,
            tool,
            prompt,
            receiver_thread_ids,
            status,
            ..
        } => {
            let tool_name = tool.as_str().to_owned();
            let tool = Tool::Subagent {
                name: tool_name,
                prompt,
                thread_ids: receiver_thread_ids,
            };
            (id, item_status(status.as_str()), tool)
        }
        p::ThreadItem::SubAgentActivity {
            id,
            agent_path,
            agent_thread_id,
            kind,
            ..
        } => {
            let status = if matches!(kind, p::SubAgentActivityKind::Interrupted) {
                ToolStatus::Interrupted
            } else {
                ToolStatus::Completed
            };
            let tool = Tool::Subagent {
                name: agent_path,
                prompt: None,
                thread_ids: vec![agent_thread_id],
            };
            (id, status, tool)
        }
        p::ThreadItem::ContextCompaction { id } => (id, by_event, Tool::Compaction),
        _ => return None,
    };
    let call = ToolCall {
        item_id,
        status,
        tool,
    };
    Some((call, process))
}
