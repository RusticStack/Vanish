//! The turn item of a tool call (`buildToolCallArtifacts`): what kind it is, what it is called
//! and what of its input and output it keeps. vanish-claude has classified the call already.

use serde_json::{Value, json};
use vanish_claude::event::{FileOperation, Status, ToolCall, ToolDetail, ToolSource};
use vanish_contracts::{
    OrchestrationV2FileOperation, OrchestrationV2TurnItem, OrchestrationV2TurnItemStatus,
    OrchestrationV2WebSearchResult,
};

use crate::sessions::bridge::{ItemBase, grapheme_prefix, turn_item};
use crate::sessions::presentation::{McpTool, Presentation, dynamic_tool_title, mcp_presentation};

const WEB_FETCH_SNIPPET_MAX: usize = 8_000;
const IMAGE_EXTENSIONS: [&str; 16] = [
    ".apng", ".avif", ".bmp", ".gif", ".ico", ".heic", ".heif", ".jfif", ".jpeg", ".jpg", ".png",
    ".svg", ".tif", ".tiff", ".webp", ".cur",
];

pub(super) fn item_status(status: Status) -> OrchestrationV2TurnItemStatus {
    match status {
        Status::Running => OrchestrationV2TurnItemStatus::Running,
        Status::Completed => OrchestrationV2TurnItemStatus::Completed,
        Status::Failed => OrchestrationV2TurnItemStatus::Failed,
        Status::Interrupted => OrchestrationV2TurnItemStatus::Interrupted,
        Status::Cancelled => OrchestrationV2TurnItemStatus::Cancelled,
    }
}

fn text_field<'a>(input: &'a Value, keys: &[&str]) -> Option<&'a str> {
    keys.iter()
        .filter_map(|key| input.get(key)?.as_str())
        .map(str::trim)
        .find(|text| !text.is_empty())
}

/// `formatSearchToolLabel`
fn search_label(input: &Value) -> Option<String> {
    let query = text_field(
        input,
        &["pattern", "query", "searchTerm", "regex", "grep", "needle"],
    );
    let glob = text_field(
        input,
        &[
            "glob",
            "globPattern",
            "glob_pattern",
            "include",
            "filePattern",
            "file_pattern",
        ],
    );
    let target = text_field(
        input,
        &[
            "path",
            "target_directory",
            "targetDirectory",
            "directory",
            "cwd",
            "root",
        ],
    )
    .and_then(|path| {
        path.split(['/', '\\'])
            .rfind(|part| !part.is_empty() && *part != ".")
    });
    Some(match (query, target.or(glob), glob, target) {
        (Some(query), Some(scope), ..) => format!("Searched {query} in {scope}"),
        (_, _, Some(glob), Some(target)) => format!("Searched files {glob} in {target}"),
        (_, _, Some(glob), None) => format!("Searched files {glob}"),
        (Some(query), None, ..) => format!("Searched {query}"),
        (None, _, None, Some(target)) => format!("Searched in {target}"),
        (None, _, None, None) => return None,
    })
}

fn title(call: &ToolCall) -> Option<String> {
    let name = call.name.to_ascii_lowercase();
    if matches!(name.as_str(), "read" | "read file")
        && let Some(path) = text_field(&call.input, &["file_path", "path"])
    {
        return Some(format!("Read {path}"));
    }
    if matches!(name.as_str(), "grep" | "glob" | "ls")
        && let Some(label) = search_label(&call.input)
    {
        return Some(label);
    }
    dynamic_tool_title(&call.name, &call.input, None).or_else(|| call.title.clone())
}

/// The image a read tool showed, when clients can load it.
fn viewed_image(call: &ToolCall) -> Option<String> {
    if !matches!(
        call.name.to_ascii_lowercase().as_str(),
        "read" | "read file"
    ) {
        return None;
    }
    let path = text_field(&call.input, &["file_path", "path"])?;
    let lower = path.to_ascii_lowercase();
    let remote = lower
        .split_once("://")
        .is_some_and(|(scheme, _)| scheme != "file" && scheme.len() > 1);
    (path.len() <= 4_096
        && !path.contains(['\r', '\n'])
        && !remote
        && IMAGE_EXTENSIONS.iter().any(|ext| lower.ends_with(ext)))
    .then(|| path.to_owned())
}

/// The icon and source of a tool of someone else's MCP server.
fn presentation(call: &ToolCall, source: &ToolSource) -> Presentation {
    mcp_presentation(McpTool {
        tool_name: Some(&call.name),
        // The program names the server; the tool name may carry how it was connected.
        server_name: source.key.strip_prefix("mcp:"),
        title: call.title.as_deref(),
        server_display_name: Some(&source.name),
        icon_url: source.icon_url.as_deref(),
        icon_url_dark: None,
        source: None,
    })
}

/// The item of `call`. `base` carries its ids, position and times.
pub(super) fn item(call: &ToolCall, mut base: ItemBase) -> OrchestrationV2TurnItem {
    base.title = title(call);
    base.tool_non_execution_kind = call.non_execution_kind.clone();
    match &call.detail {
        ToolDetail::Command {
            command,
            description,
            output,
            exit_code,
        } => turn_item!(base, CommandExecution(OrchestrationV2TurnItemCommandExecution) {
            input: command.clone(),
            description: description.clone(),
            output: output.clone(),
            output_omitted: None,
            output_indicates_failure: None,
            exit_code: *exit_code,
            monitor: None,
            completion_wake: None,
        }),
        ToolDetail::FileChange {
            path,
            operation,
            diff,
        } => turn_item!(base, FileChange(OrchestrationV2TurnItemFileChange) {
            file_name: path.clone(),
            additions: None,
            deletions: None,
            diff_str: diff.clone(),
            old_str: None,
            new_str: None,
            operation: operation.map(|operation| match operation {
                FileOperation::Create => OrchestrationV2FileOperation::Create,
                FileOperation::Edit => OrchestrationV2FileOperation::Edit,
            }),
            changes: None,
        }),
        ToolDetail::WebSearch {
            patterns,
            results,
            output,
        } => {
            let fetch = call.name.eq_ignore_ascii_case("webfetch");
            let mut found: Vec<OrchestrationV2WebSearchResult> = results
                .iter()
                .map(|result| OrchestrationV2WebSearchResult {
                    title: Some(result.title.clone()),
                    url: Some(result.url.clone()),
                    snippet: None,
                })
                .collect();
            // A fetched page, or why a search failed.
            if found.is_empty()
                && (fetch || call.status == Status::Failed)
                && let Some(text) = output.as_deref().filter(|t| !t.trim().is_empty())
            {
                found.push(OrchestrationV2WebSearchResult {
                    title: None,
                    url: text_field(&call.input, &["url"]).map(str::to_owned),
                    snippet: Some(grapheme_prefix(text, WEB_FETCH_SNIPPET_MAX).to_owned()),
                });
            }
            turn_item!(base, WebSearch(OrchestrationV2TurnItemWebSearch) {
                patterns: (!patterns.is_empty()).then(|| patterns.clone()),
                results: (!found.is_empty()).then_some(found),
            })
        }
        ToolDetail::Other { output } => {
            if let Some(presentation) = call.source.as_ref().map(|s| presentation(call, s)) {
                base.tool_icon = presentation.icon;
                base.tool_source = presentation.source;
            }
            turn_item!(base, DynamicTool(OrchestrationV2TurnItemDynamicTool) {
                tool_name: Some(call.name.clone()),
                viewed_image_path: viewed_image(call),
                viewed_image_dimensions: None,
                input: if call.input.is_null() { json!({}) } else { call.input.clone() },
                output: output.clone(),
                output_omitted: None,
                output_expired: None,
            })
        }
    }
}
