//! How tool calls are named on screen: Vanish's own tools, other MCP servers, and the tools whose
//! input says more than their name (`t3McpToolPresentation.ts`, `mcpToolPresentation.ts`,
//! `toolActivity.ts`, `toolOutput.ts`). Shared by the provider bridges.

use std::sync::LazyLock;

use regex::Regex;
use serde_json::Value;
use vanish_contracts::{
    ToolActivityIcon, ToolActivityIconThemedLogo, ToolActivitySource, ToolActivitySourceKind,
    ToolActivitySurface,
};

/// The names of Vanish's own MCP tools: those of `vanish-mcp`, whose tests compare the two.
pub const VANISH_TOOLS: &[&str] = &[
    "orchestrator_capabilities",
    "delegate_task",
    "task_status",
    "task_cancel",
    "create_threads",
    "vanish_workflow_stop",
    "vanish_background_wait",
    "vanish_thread_launch",
    "vanish_thread_list",
    "vanish_thread_read",
    "vanish_thread_update",
    "vanish_thread_send",
    "vanish_thread_wait",
    "vanish_thread_handoff",
    "vanish_environment_links",
    "vanish_thread_interrupt",
    "vanish_thread_search",
    "vanish_thread_configure",
    "vanish_thread_transfer",
    "vanish_thread_organize",
    "vanish_thread_group",
    "vanish_queue",
    "vanish_pending_request",
    "vanish_submit_output",
    "send_to_user",
    "request_secret",
    "schedule_task",
    "list_scheduled_tasks",
    "delete_scheduled_task",
    "run_scheduled_task_now",
    "vanish_workflow",
    "vanish_project_list",
    "vanish_project_read",
    "vanish_project_create",
    "vanish_project_update",
    "vanish_project_delete",
    "vanish_project_clone",
    "vanish_attachment_prepare_upload",
    "vanish_attachment_discard",
    "vanish_thread_send_attachments",
    "vanish_environment_read",
    "vanish_environment_preferences_update",
    "vanish_mcp_servers_read",
    "vanish_mcp_server_update",
    "vanish_worktree_handoff",
    "vanish_worktree_status",
    "vanish_worktree_list",
    "link_pull_request",
    "link_pull_requests",
    "unlink_pull_request",
    "unlink_pull_requests",
    "list_thread_pull_requests",
    "watch_pull_request",
    "unwatch_pull_request",
    "html_preview",
    "html_render",
    "preview_dialog",
    "preview_status",
    "preview_open",
    "preview_navigate",
    "preview_resize",
    "preview_set_appearance",
    "preview_act",
    "preview_evaluate",
    "preview_wait_for",
    "preview_recording_start",
    "preview_recording_stop",
    "preview_snapshot",
    "vanish_preview_list",
    "vanish_preview_close",
    "tool_search",
    "tool_call",
    "device_list",
    "device_open",
    "device_close",
    "device_screenshot",
    "device_elements",
    "device_tap",
    "device_swipe",
    "device_type",
    "device_press",
    "device_install",
    "device_launch",
    "device_logs",
];

/// The names Vanish's MCP server goes by. Codex registers the `-direct` ones for tools kept out of
/// Code Mode.
const VANISH_SERVERS: &[&str] = &["vanish", "vanish-direct", "vanish_direct"];

fn pattern(source: &str) -> Regex {
    #[allow(clippy::expect_used)]
    Regex::new(source).expect("constant pattern")
}

static LABEL_DONE: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"(?i)\s+(?:complete|completed)\s*$"));
static QUALIFIED: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"(?i)^mcp__(?P<server>.+?)__(?P<tool>.+)$"));
static NAMESPACED: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"(?i)^(?:vanish[-_]direct|vanish)(?:[.:/]|\s*·\s*)(?P<tool>.+)$"));
static PREFIXED: LazyLock<Regex> = LazyLock::new(|| {
    pattern(r"(?i)^(?:mcp[-_]{1,2}vanish(?:__|[-_.:/ ])|vanish(?:__|[-.:/ ]))(?P<tool>.+)$")
});
static SKY_CALL: LazyLock<Regex> = LazyLock::new(|| pattern(r"(?-u:\b)sky\s*\."));
static SKY_IMPORT: LazyLock<Regex> = LazyLock::new(|| pattern(r#"["']@oai/sky["']"#));

#[must_use]
pub fn is_vanish_mcp_server(server: &str) -> bool {
    VANISH_SERVERS
        .iter()
        .any(|name| name.eq_ignore_ascii_case(server))
}

/// Every tool of Vanish's MCP server.
pub(crate) fn vanish_tools() -> impl Iterator<Item = &'static str> {
    VANISH_TOOLS.iter().copied()
}

/// The Vanish tool a tool name or ACP title stands for.
#[must_use]
pub fn vanish_tool_id(tool_name: &str) -> Option<&'static str> {
    let label = LABEL_DONE.replace(tool_name, "");
    let label = label.trim();
    let name = if let Some(found) = QUALIFIED.captures(label) {
        is_vanish_mcp_server(found.name("server")?.as_str())
            .then(|| found.name("tool").map(|tool| tool.as_str()))??
    } else if let Some(found) = NAMESPACED.captures(label) {
        found.name("tool")?.as_str()
    } else {
        PREFIXED
            .captures(label)
            .and_then(|found| found.name("tool"))
            .map_or(label, |tool| tool.as_str())
    };
    VANISH_TOOLS.iter().find(|tool| **tool == name).copied()
}

/// `normalizeMcpText`: one line with single spaces, or nothing when empty or too long.
#[must_use]
pub fn mcp_text(value: &str) -> Option<String> {
    let text = value.split_whitespace().collect::<Vec<_>>().join(" ");
    let length = text.encode_utf16().count();
    (length > 0 && length <= 160).then_some(text)
}

/// An absolute web address of at most 4096 characters.
#[must_use]
pub fn web_url(value: &str) -> Option<String> {
    parse_url(value, &["http", "https"])
}

/// An address an icon can be drawn from, inline data included.
#[must_use]
pub fn image_url(value: &str) -> Option<String> {
    parse_url(value, &["http", "https", "data"])
}

fn parse_url(value: &str, schemes: &[&str]) -> Option<String> {
    if value.len() > 4096 {
        return None;
    }
    let url = url::Url::parse(value).ok()?;
    let href = String::from(url);
    let scheme = href.split(':').next()?;
    (schemes.contains(&scheme) && (scheme == "data" || href.len() <= 4096)).then_some(href)
}

/// What an MCP call says about itself.
#[derive(Debug, Clone, Copy, Default)]
pub struct McpTool<'a> {
    pub tool_name: Option<&'a str>,
    pub server_name: Option<&'a str>,
    pub title: Option<&'a str>,
    pub server_display_name: Option<&'a str>,
    pub icon_url: Option<&'a str>,
    pub icon_url_dark: Option<&'a str>,
    /// The `source` object of the call's metadata.
    pub source: Option<&'a Value>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Presentation {
    pub title: Option<String>,
    pub surface: Option<ToolActivitySurface>,
    pub icon: Option<ToolActivityIcon>,
    pub source: Option<ToolActivitySource>,
}

#[must_use]
pub fn themed_logo(logo_url: String, logo_url_dark: Option<String>) -> ToolActivityIcon {
    ToolActivityIcon::ThemedLogo(ToolActivityIconThemedLogo {
        tag: Default::default(),
        logo_url,
        logo_url_dark,
    })
}

/// Title, icon and source of a tool of an MCP server. Vanish's own tools get nothing more than a
/// title: clients draw them from their own table.
#[must_use]
pub fn mcp_presentation(input: McpTool<'_>) -> Presentation {
    let qualified = input.tool_name.and_then(|name| QUALIFIED.captures(name));
    let part = |name| {
        qualified
            .as_ref()
            .and_then(|found| found.name(name))
            .map(|found| found.as_str())
    };
    let server = input
        .server_name
        .or_else(|| part("server"))
        .or(input.server_display_name)
        .and_then(mcp_text);
    let tool = part("tool").or(input.tool_name).and_then(mcp_text);
    if let (Some(server), Some(tool)) = (&server, &tool)
        && vanish_tool_id(&format!("{server}.{tool}")).is_some()
    {
        return Presentation::default();
    }
    let title = input.title.and_then(mcp_text).or_else(|| {
        let tool = tool.as_ref().filter(|_| server.is_some())?;
        mcp_text(&spaced(tool))
    });
    let Some(server) = server.filter(|server| !is_vanish_mcp_server(server)) else {
        return Presentation {
            title,
            ..Presentation::default()
        };
    };
    let from_source = |key: &str| input.source.and_then(|source| source.get(key)?.as_str());
    let name = input
        .server_display_name
        .and_then(mcp_text)
        .or_else(|| from_source("name").and_then(mcp_text))
        .or_else(|| mcp_text(&spaced(&server)))
        .unwrap_or_else(|| server.clone());
    let logo = input
        .icon_url
        .and_then(web_url)
        .or_else(|| from_source("logoUrl").and_then(web_url));
    let logo_dark = input
        .icon_url_dark
        .and_then(web_url)
        .or_else(|| from_source("logoUrlDark").and_then(web_url));
    let icon = logo.map(|logo| themed_logo(logo, logo_dark));
    Presentation {
        title,
        surface: None,
        icon: icon.clone(),
        source: Some(ToolActivitySource {
            key: format!("mcp:{}", server.to_lowercase()),
            name,
            kind: ToolActivitySourceKind::Integration,
            icon,
        }),
    }
}

/// Underscores and hyphens read as spaces.
fn spaced(text: &str) -> String {
    text.split(['_', '-'])
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

#[must_use]
pub fn computer_use_source() -> ToolActivitySource {
    ToolActivitySource {
        key: "computer-use".to_owned(),
        name: "Computer Use".to_owned(),
        kind: ToolActivitySourceKind::Computer,
        icon: None,
    }
}

fn is_javascript_repl(tool_name: &str) -> bool {
    matches!(tool_name, "js" | "cua_repl.js" | "node_repl.js")
}

/// `computer` for a script that drives the desktop.
#[must_use]
pub fn dynamic_tool_surface(tool_name: &str, input: &Value) -> Option<ToolActivitySurface> {
    let drives = tool_name == "cua_repl.js"
        || (is_javascript_repl(tool_name)
            && input
                .get("code")
                .and_then(Value::as_str)
                .is_some_and(|code| SKY_CALL.is_match(code) || SKY_IMPORT.is_match(code)));
    drives.then_some(ToolActivitySurface::Computer)
}

fn trimmed(text: &str) -> Option<&str> {
    Some(text.trim()).filter(|text| !text.is_empty())
}

/// The title of a tool whose input says more than its name: a script run or a skill.
#[must_use]
pub fn dynamic_tool_title(
    tool_name: &str,
    input: &Value,
    retained_title: Option<&str>,
) -> Option<String> {
    let field = |key: &str| input.get(key).and_then(Value::as_str).and_then(trimmed);
    if is_javascript_repl(tool_name) {
        let retained = retained_title.and_then(trimmed).filter(|title| {
            let lower = title.to_lowercase();
            lower != "js" && lower != tool_name.to_lowercase()
        });
        if let Some(title) = field("title").or(retained) {
            return Some(title.to_owned());
        }
        return Some(
            if dynamic_tool_surface(tool_name, input).is_some() {
                "Computer use"
            } else {
                "Run JavaScript"
            }
            .to_owned(),
        );
    }
    if tool_name != "Skill" {
        return None;
    }
    field("skill").map(|name| format!("Skill: {name}"))
}

/// An image block of a tool result, in the MCP or the Anthropic form.
fn is_output_image(block: &Value) -> bool {
    if block.get("type").and_then(Value::as_str) != Some("image") {
        return false;
    }
    let mime = match block.get("source").filter(|source| source.is_object()) {
        Some(source) => {
            if source.get("type").and_then(Value::as_str) != Some("base64") {
                return false;
            }
            source.get("media_type")
        }
        None => block.get("mimeType"),
    };
    mime.and_then(Value::as_str).is_some_and(|mime| {
        ["image/gif", "image/jpeg", "image/png", "image/webp"]
            .iter()
            .any(|known| known.eq_ignore_ascii_case(mime))
    })
}

/// What an MCP result shows: the structured content when there is some, else the blocks, and
/// both when the blocks carry images.
#[must_use]
pub fn mcp_result_output(content: Option<&Value>, structured: Option<&Value>) -> Option<Value> {
    let structured = structured.filter(|value| match value {
        Value::Object(map) => !map.is_empty(),
        Value::Array(items) => !items.is_empty(),
        Value::Null => false,
        _ => true,
    });
    let has_image = || {
        let blocks = match content {
            Some(Value::Array(blocks)) => blocks.iter().collect(),
            Some(other) => match other.get("content") {
                Some(Value::Array(blocks)) => blocks.iter().collect(),
                _ => vec![other],
            },
            None => Vec::new(),
        };
        blocks.into_iter().any(is_output_image)
    };
    match structured {
        Some(structured) if has_image() => Some(serde_json::json!({
            "content": content,
            "structuredContent": structured,
        })),
        Some(structured) => Some(structured.clone()),
        None => content.cloned(),
    }
}

/// The first of `keys` that holds text, trimmed.
pub(crate) fn text_field<'a>(input: &'a Value, keys: &[&str]) -> Option<&'a str> {
    keys.iter()
        .filter_map(|key| input.get(key)?.as_str())
        .map(str::trim)
        .find(|text| !text.is_empty())
}

/// What a search in files looks for and where (`formatSearchToolLabel`).
#[must_use]
pub fn search_label(input: &Value) -> Option<String> {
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

const IMAGE_EXTENSIONS: [&str; 16] = [
    ".apng", ".avif", ".bmp", ".gif", ".ico", ".heic", ".heif", ".jfif", ".jpeg", ".jpg", ".png",
    ".svg", ".tif", ".tiff", ".webp", ".cur",
];

/// The path when it is an image clients can load.
#[must_use]
pub fn viewed_image(path: &str) -> Option<String> {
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
