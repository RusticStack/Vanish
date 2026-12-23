//! What a Codex tool item looks like on screen (`CodexToolPresentation.ts` and the dynamic
//! tool, patch and search helpers of `CodexAdapter.ts`).

use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use vanish_contracts::{
    ToolActivityIcon, ToolActivityIconNativeApp, ToolActivityIconWebsite,
    ToolActivityNativeAppReference, ToolActivityNativeAppReferenceAppId,
    ToolActivityNativeAppReferenceDisplayName, ToolActivitySource, ToolActivitySourceKind,
    ToolActivitySurface,
};

use crate::sessions::presentation::{
    McpTool, Presentation, computer_use_source, dynamic_tool_surface, dynamic_tool_title,
    image_url, mcp_presentation, mcp_result_output, mcp_text, themed_logo, web_url,
};

fn text<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value.get(key).and_then(Value::as_str)
}

fn field<'a>(value: Option<&'a Value>, key: &str) -> Option<&'a Value> {
    value?.get(key).filter(|value| !value.is_null())
}

fn normalized(value: Option<&Value>) -> Option<String> {
    value.and_then(Value::as_str).and_then(mcp_text)
}

fn app_id(value: &str) -> Option<String> {
    let id = value.trim();
    let plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-');
    (!id.is_empty() && id.len() <= 512 && id.chars().all(plain)).then(|| id.to_owned())
}

/// The key of a native app, cut with a hash when the id is too long to be one.
fn native_app_key(app_id: &str) -> String {
    let key = format!("native-app:{}", app_id.to_lowercase());
    if key.len() <= 512 {
        return key;
    }
    let digest: String = Sha256::digest(key.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    let keep = key.floor_char_boundary(512 - digest.len() - 1);
    format!("{}:{digest}", &key[..keep])
}

fn browser_name(value: Option<&Value>) -> Option<String> {
    let name = normalized(value)?;
    let lower = name.to_lowercase();
    let known = if lower.contains("chrome") || lower == "chromium" {
        "Chrome"
    } else if lower.contains("edge") {
        "Microsoft Edge"
    } else if lower.contains("firefox") {
        "Firefox"
    } else if lower.contains("safari") {
        "Safari"
    } else if lower.contains("arc") {
        "Arc"
    } else if lower == "iab" || lower.contains("in-app") {
        "Browser"
    } else {
        return Some(name);
    };
    Some(known.to_owned())
}

fn display_name(name: &str) -> ToolActivityNativeAppReference {
    ToolActivityNativeAppReference::DisplayName(ToolActivityNativeAppReferenceDisplayName {
        tag: Default::default(),
        display_name: name.to_owned(),
    })
}

fn native_app_icon(app: ToolActivityNativeAppReference) -> ToolActivityIcon {
    ToolActivityIcon::NativeApp(ToolActivityIconNativeApp {
        tag: Default::default(),
        app,
    })
}

fn known_app_name(app_id: &str) -> Option<&'static str> {
    Some(match app_id.to_lowercase().as_str() {
        "com.apple.finder" => "Finder",
        "com.apple.safari" => "Safari",
        "com.google.chrome" => "Chrome",
        "com.microsoft.edgemac" => "Microsoft Edge",
        "org.mozilla.firefox" => "Firefox",
        "company.thebrowser.browser" => "Arc",
        _ => return None,
    })
}

fn logo(records: [Option<&Value>; 3]) -> Option<(String, Option<String>)> {
    records.into_iter().find_map(|record| {
        let light = field(record, "logoUrl").and_then(Value::as_str);
        let light = light.and_then(image_url)?;
        let dark = field(record, "logoUrlDark")
            .or_else(|| field(record, "logoDarkUrl"))
            .and_then(Value::as_str)
            .and_then(image_url);
        Some((light, dark))
    })
}

fn browser_use(surface: &Value, metadata: Option<&Value>, app: Option<&Value>) -> Presentation {
    let source_logo = logo([Some(surface), field(metadata, "source"), app]);
    let latest_tab = surface
        .get("openTabs")
        .and_then(Value::as_array)
        .and_then(|tabs| {
            tabs.iter()
                .rev()
                .find(|tab| text(tab, "url").and_then(web_url).is_some())
        });
    let screenshot = field(Some(surface), "screenshot");
    let browser = field(metadata, "browser_use");
    let page = [
        (screenshot, field(screenshot, "pageUrl")),
        (browser, field(browser, "url")),
        (latest_tab, field(latest_tab, "url")),
    ]
    .into_iter()
    .find_map(|(record, url)| Some((record, url.and_then(Value::as_str).and_then(web_url)?)));
    let name = browser_name(field(app, "appName"))
        .or_else(|| browser_name(field(Some(surface), "browserFamily")))
        .or_else(|| browser_name(field(Some(surface), "backend")))
        .unwrap_or_else(|| "Browser".to_owned());
    let native = match name.as_str() {
        "Chrome" => Some("Google Chrome"),
        "Microsoft Edge" | "Firefox" | "Safari" | "Arc" => Some(name.as_str()),
        _ => None,
    };
    let source_icon = source_logo
        .map(|(light, dark)| themed_logo(light, dark))
        .or_else(|| native.map(|app| native_app_icon(display_name(app))));
    let key_part = name.trim().to_lowercase();
    let favicon = |first: &str, second: &str| {
        let record = page.as_ref().and_then(|(record, _)| *record);
        field(record, first)
            .or_else(|| field(record, second))
            .and_then(Value::as_str)
            .and_then(image_url)
    };
    let icon = page.as_ref().map(|(_, page_url)| {
        ToolActivityIcon::Website(ToolActivityIconWebsite {
            tag: Default::default(),
            page_url: page_url.clone(),
            favicon_url: favicon("faviconUrl", "favIconUrl"),
            favicon_url_dark: favicon("faviconUrlDark", "favIconUrlDark"),
        })
    });
    Presentation {
        title: None,
        surface: Some(ToolActivitySurface::Browser),
        icon,
        source: Some(ToolActivitySource {
            key: format!(
                "browser-use:{}",
                if key_part.is_empty() {
                    "browser"
                } else {
                    &key_part
                }
            ),
            kind: if name == "Browser" {
                ToolActivitySourceKind::Browser
            } else {
                ToolActivitySourceKind::Integration
            },
            name,
            icon: source_icon,
        }),
    }
}

fn computer_use(
    surface: &Value,
    metadata: Option<&Value>,
    app: Option<&Value>,
    arguments: Option<&Value>,
) -> Presentation {
    let source_logo = logo([Some(surface), field(metadata, "source"), app]);
    let target = field(Some(surface), "app");
    let reference = match field(target, "kind").and_then(Value::as_str) {
        Some("appId") => field(target, "appId")
            .and_then(Value::as_str)
            .and_then(app_id)
            .map(|id| {
                ToolActivityNativeAppReference::AppId(ToolActivityNativeAppReferenceAppId {
                    tag: Default::default(),
                    app_id: id,
                })
            }),
        Some("displayName") => {
            normalized(field(target, "displayName")).map(|name| display_name(&name))
        }
        _ => None,
    };
    let argument_name = normalized(field(arguments, "appName"))
        .or_else(|| normalized(field(arguments, "application")))
        .or_else(|| normalized(field(arguments, "app")));
    let reference_name = reference.as_ref().and_then(|reference| match reference {
        ToolActivityNativeAppReference::DisplayName(app) => Some(app.display_name.clone()),
        ToolActivityNativeAppReference::AppId(app) => {
            known_app_name(&app.app_id).map(str::to_owned)
        }
    });
    let name = normalized(field(app, "appName"))
        .or(argument_name)
        .or(reference_name)
        .unwrap_or_else(|| "Computer Use".to_owned());
    let key = match &reference {
        Some(ToolActivityNativeAppReference::AppId(app)) => native_app_key(&app.app_id),
        Some(ToolActivityNativeAppReference::DisplayName(app)) => {
            format!("native-app-name:{}", app.display_name.trim().to_lowercase())
        }
        None => "computer-use".to_owned(),
    };
    let source_icon = source_logo
        .map(|(light, dark)| themed_logo(light, dark))
        .or_else(|| reference.clone().map(native_app_icon));
    Presentation {
        title: None,
        surface: Some(ToolActivitySurface::Computer),
        icon: reference.map(native_app_icon),
        source: Some(ToolActivitySource {
            key,
            name,
            kind: ToolActivitySourceKind::Computer,
            icon: source_icon,
        }),
    }
}

/// Title, surface, icon and source of an MCP call, from what Codex says about it.
fn mcp_item_presentation(item: &Value) -> Presentation {
    let metadata = field(field(Some(item), "result"), "_meta");
    let surface = field(metadata, "codex/toolSurface");
    let app = field(Some(item), "appContext");
    match surface.and_then(|surface| Some((surface, text(surface, "kind")?))) {
        Some((surface, "browserUse")) => browser_use(surface, metadata, app),
        Some((surface, "computerUse")) => {
            computer_use(surface, metadata, app, item.get("arguments"))
        }
        _ => {
            let source = field(metadata, "source");
            let source_logo = logo([surface, source, app]);
            mcp_presentation(McpTool {
                tool_name: text(item, "tool"),
                server_name: field(app, "connectorId")
                    .and_then(Value::as_str)
                    .or_else(|| text(item, "server")),
                title: field(app, "actionName").and_then(Value::as_str),
                server_display_name: field(app, "appName").and_then(Value::as_str),
                icon_url: source_logo.as_ref().map(|(light, _)| light.as_str()),
                icon_url_dark: source_logo.as_ref().and_then(|(_, dark)| dark.as_deref()),
                source,
            })
        }
    }
}

/// The parts of a `dynamic_tool` item that come from the call itself.
pub(super) struct ToolProjection {
    pub presentation: Presentation,
    pub name: String,
    pub input: Value,
    pub output: Option<Value>,
}

static IMAGE_DATA_URL: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"(?i)^data:(image/[a-z0-9.+-]+);base64,([A-Za-z0-9+/=]+)$").ok());

fn mcp_output(item: &Value) -> Option<Value> {
    let result = item.get("result").filter(|result| !result.is_null());
    let output = result.and_then(|result| {
        mcp_result_output(result.get("content"), result.get("structuredContent"))
    });
    let Some(message) = field(Some(item), "error").and_then(|error| error.get("message")) else {
        return output;
    };
    Some(match output {
        Some(output) => json!({"error": message, "result": output}),
        None => json!({"error": message}),
    })
}

fn dynamic_output(item: &Value) -> Option<Value> {
    let Some(contents) = item.get("contentItems").and_then(Value::as_array) else {
        let failed = item.get("success") == Some(&Value::Bool(false));
        return failed.then(|| json!({"success": false}));
    };
    let shown = contents.iter().map(|content| {
        let image = (text(content, "type") == Some("inputImage"))
            .then(|| text(content, "imageUrl"))
            .flatten()
            .and_then(|url| IMAGE_DATA_URL.as_ref()?.captures(url));
        match image {
            Some(found) => json!({
                "type": "image",
                "mimeType": found[1].to_lowercase(),
                "data": &found[2],
            }),
            None => content.clone(),
        }
    });
    Some(Value::Array(shown.collect()))
}

/// The projection of an `mcpToolCall` or `dynamicToolCall` item.
pub(super) fn project(item: &Value) -> ToolProjection {
    let mcp = text(item, "type") == Some("mcpToolCall");
    let tool = text(item, "tool").unwrap_or_default();
    let name = if mcp {
        format!("{}.{tool}", text(item, "server").unwrap_or_default())
    } else {
        match text(item, "namespace")
            .map(str::trim)
            .filter(|name| !name.is_empty())
        {
            Some(namespace) => format!("{namespace}.{tool}"),
            None => tool.to_owned(),
        }
    };
    let input = item.get("arguments").cloned().unwrap_or(Value::Null);
    let mut presentation = if mcp {
        mcp_item_presentation(item)
    } else {
        Presentation::default()
    };
    presentation.title =
        dynamic_tool_title(&name, &input, presentation.title.as_deref()).or(presentation.title);
    presentation.surface = presentation
        .surface
        .or_else(|| dynamic_tool_surface(&name, &input));
    if presentation.surface == Some(ToolActivitySurface::Computer)
        && presentation
            .source
            .as_ref()
            .is_none_or(|source| source.kind != ToolActivitySourceKind::Computer)
    {
        presentation.source = Some(computer_use_source());
    }
    let output = if mcp {
        mcp_output(item)
    } else {
        dynamic_output(item)
    };
    ToolProjection {
        presentation,
        name,
        input,
        output,
    }
}

/// A path as a Git patch writes it: quoted only when it has characters that need it.
fn patch_path(path: &str) -> String {
    let special = |c: char| c == '"' || c == '\\' || c.is_ascii_control();
    if !path.contains(special) {
        return path.to_owned();
    }
    let mut body = String::from("\"");
    for c in path.chars() {
        match c {
            '"' => body.push_str("\\\""),
            '\\' => body.push_str("\\\\"),
            '\u{7}' => body.push_str("\\a"),
            '\u{8}' => body.push_str("\\b"),
            '\t' => body.push_str("\\t"),
            '\n' => body.push_str("\\n"),
            '\u{b}' => body.push_str("\\v"),
            '\u{c}' => body.push_str("\\f"),
            '\r' => body.push_str("\\r"),
            c if c.is_ascii_control() => body.push_str(&format!("\\{:03o}", u32::from(c))),
            c => body.push(c),
        }
    }
    body.push('"');
    body
}

fn always_quoted(path: &str) -> String {
    let quoted = patch_path(path);
    if quoted.starts_with('"') {
        quoted
    } else {
        format!("\"{quoted}\"")
    }
}

/// The path a change moves its file to.
pub(super) fn move_path(change: &Value) -> Option<&str> {
    let kind = change.get("kind")?;
    (text(kind, "type") == Some("update"))
        .then(|| text(kind, "move_path").or_else(|| text(kind, "movePath")))
        .flatten()
        .filter(|path| !path.is_empty())
}

pub(super) fn change_kind(change: &Value) -> &str {
    change
        .get("kind")
        .and_then(|kind| text(kind, "type"))
        .unwrap_or("update")
}

/// One patch for several changed files, or for a change whose diff is not one by itself.
/// Diff parsers split at Git headers once one exists, so each file needs its own.
pub(super) fn file_change_patch(changes: &[Value]) -> String {
    changes
        .iter()
        .map(|change| {
            let mut section = change_patch(change);
            if !section.ends_with('\n') {
                section.push('\n');
            }
            section
        })
        .collect()
}

fn change_patch(change: &Value) -> String {
    let path = text(change, "path").unwrap_or_default();
    let diff = text(change, "diff").unwrap_or_default();
    let kind = change_kind(change);
    let update = kind == "update";
    let new_path = move_path(change).unwrap_or(path);
    let rename = if new_path == path {
        String::new()
    } else {
        let similarity = if diff.starts_with("@@") || diff.contains("\n@@") {
            0
        } else {
            100
        };
        format!(
            "similarity index {similarity}%\nrename from {}\nrename to {}\n",
            patch_path(path),
            patch_path(new_path)
        )
    };
    let git = format!(
        "diff --git {} {}\n{rename}",
        always_quoted(&format!("a/{path}")),
        always_quoted(&format!("b/{new_path}"))
    );
    if update && diff.starts_with("diff --git ") {
        return diff.to_owned();
    }
    if update && diff.starts_with("--- ") {
        return format!("{git}{diff}");
    }
    // Codex records added and deleted files as their raw contents; Git gives an empty one no
    // hunk.
    let added = kind == "add";
    let hunks = if update || diff.is_empty() {
        diff.to_owned()
    } else {
        let final_newline = diff.ends_with('\n');
        let lines: Vec<&str> = diff
            .strip_suffix('\n')
            .unwrap_or(diff)
            .split('\n')
            .collect();
        let range = format!("1,{}", lines.len());
        let (from, to) = if added {
            ("0,0", range.as_str())
        } else {
            (range.as_str(), "0,0")
        };
        let sign = if added { '+' } else { '-' };
        let body: Vec<String> = lines.iter().map(|line| format!("{sign}{line}")).collect();
        let ending = if final_newline {
            ""
        } else {
            "\\ No newline at end of file\n"
        };
        format!("@@ -{from} +{to} @@\n{}\n{ending}", body.join("\n"))
    };
    let before = if added {
        "/dev/null".to_owned()
    } else {
        always_quoted(&format!("a/{path}"))
    };
    let after = if kind == "delete" {
        "/dev/null".to_owned()
    } else {
        always_quoted(&format!("b/{new_path}"))
    };
    let mode = match kind {
        "update" => "",
        "add" => "new file mode 100644\n",
        _ => "deleted file mode 100644\n",
    };
    format!("{git}{mode}--- {before}\n+++ {after}\n{hunks}")
}

/// What a web search looked for, without repeats.
pub(super) fn search_patterns(item: &Value) -> Vec<String> {
    let action = item.get("action").filter(|action| !action.is_null());
    let query = item.get("query");
    let part = |key: &str| action.and_then(|action| action.get(key));
    let values: Vec<Option<&Value>> = match action.and_then(|action| text(action, "type")) {
        None if action.is_none() => vec![query],
        Some("search") => part("queries")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .map(Some)
            .chain([part("query"), query])
            .collect(),
        Some("openPage" | "open_page") => vec![part("url"), query],
        Some("findInPage" | "find_in_page") => vec![part("pattern"), part("url"), query],
        _ => vec![query],
    };
    let mut patterns: Vec<String> = Vec::new();
    for value in values.into_iter().flatten().filter_map(Value::as_str) {
        let value = value.trim();
        if !value.is_empty() && !patterns.iter().any(|known| known == value) {
            patterns.push(value.to_owned());
        }
    }
    patterns
}
