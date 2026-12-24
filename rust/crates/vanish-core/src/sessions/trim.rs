//! Bounds what one stored turn item can hold (`toolItemStorage.ts`, `toolOutputImageBytes.ts`,
//! `boundFileChangeForStorage`): long command and tool text keeps both ends, diffs end at the
//! wire limit, and image bytes nobody serves are dropped. Trimming twice changes nothing.

use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Map, Value};
use vanish_contracts::OrchestrationV2TurnItem;

/// UTF-16 units, as the original counts.
const MAX_STORED_TEXT: usize = 128 * 1024;
const REMOVED_MARKER_LENGTH: usize = 64;
const MAX_DETAIL_BYTES: usize = 32 * 1024;
const DETAIL_MARKER: &str = "\n… output truncated for transport";
const MAX_DEPTH: usize = 32;
const MAX_IMAGES: usize = 8;
const MAX_IMAGE_BYTES: usize = 10 * 1024 * 1024;
const MAX_IMAGE_BASE64: usize = MAX_IMAGE_BYTES.div_ceil(3) * 4;
const MIN_IMAGE_BODY: usize = 64;
const MCP_APP_KEY: &str = "t3McpApp";

pub(crate) fn trim_for_storage(item: &mut OrchestrationV2TurnItem) {
    match item {
        OrchestrationV2TurnItem::CommandExecution(command) => {
            keep_ends(&mut command.input);
            if let Some(output) = &mut command.output {
                keep_ends(output);
            }
        }
        OrchestrationV2TurnItem::DynamicTool(tool) => {
            let preview = tool
                .viewed_image_path
                .as_deref()
                .is_some_and(previews_image);
            if let Some(output) = &tool.output {
                if let Some(stripped) = strip_unserved_images(output, preview) {
                    tool.output = Some(stripped);
                }
            }
            // An MCP app's frame receives its call's exact arguments and result.
            if tool
                .output
                .as_ref()
                .is_some_and(|output| output.get(MCP_APP_KEY).is_some())
            {
                return;
            }
            cap_strings(&mut tool.input, 0);
            if let Some(output) = &mut tool.output {
                cap_strings(output, 0);
            }
        }
        OrchestrationV2TurnItem::FileChange(change) => {
            for detail in [
                &mut change.diff_str,
                &mut change.old_str,
                &mut change.new_str,
            ]
            .into_iter()
            .flatten()
            {
                truncate_detail(detail);
            }
        }
        _ => {}
    }
}

/// Keeps both ends: a command's verdict is last. The result fits, so trimming twice is a no-op.
fn keep_ends(text: &mut String) {
    // UTF-8 has at least one byte per UTF-16 unit.
    if text.len() <= MAX_STORED_TEXT {
        return;
    }
    let length = text.chars().map(char::len_utf16).sum::<usize>();
    if length <= MAX_STORED_TEXT {
        return;
    }
    let side = (MAX_STORED_TEXT - REMOVED_MARKER_LENGTH) / 2;
    let mut units = 0;
    let head_end = text
        .char_indices()
        .find(|(_, c)| {
            units += c.len_utf16();
            units > side
        })
        .map_or(text.len(), |(index, _)| index);
    let mut units = 0;
    let tail_start = text
        .char_indices()
        .rev()
        .take_while(|(_, c)| {
            units += c.len_utf16();
            units <= side
        })
        .last()
        .map_or(text.len(), |(index, _)| index);
    let (head, tail) = (&text[..head_end], &text[tail_start..]);
    let kept = head
        .chars()
        .chain(tail.chars())
        .map(char::len_utf16)
        .sum::<usize>();
    *text = format!("{head}\n[{} characters removed]\n{tail}", length - kept);
}

/// Caps each string inside a tool value and keeps its JSON shape. Half an image is useless, so
/// images stay whole.
fn cap_strings(value: &mut Value, depth: usize) {
    if depth > MAX_DEPTH {
        return;
    }
    if is_image_block(value) {
        return;
    }
    match value {
        Value::String(text) => keep_ends(text),
        Value::Array(entries) => {
            for entry in entries {
                cap_strings(entry, depth + 1);
            }
        }
        Value::Object(entries) => {
            for entry in entries.values_mut() {
                cap_strings(entry, depth + 1);
            }
        }
        _ => {}
    }
}

fn truncate_detail(text: &mut String) {
    if text.len() <= MAX_DETAIL_BYTES {
        return;
    }
    // The marker counts toward the cap, so projecting truncated text again leaves it unchanged.
    let end = text.floor_char_boundary(MAX_DETAIL_BYTES - DETAIL_MARKER.len());
    text.truncate(end);
    text.push_str(DETAIL_MARKER);
}

/// `readToolOutputImage`: an image content block of a type a turn can send.
fn is_image_block(block: &Value) -> bool {
    if block["type"] != "image" {
        return false;
    }
    let source = block.get("source").filter(|source| source.is_object());
    if source.is_some_and(|source| source["type"] != "base64") {
        return false;
    }
    let mime = match source {
        Some(source) => &source["media_type"],
        None => &block["mimeType"],
    };
    mime.as_str().is_some_and(|mime| {
        ["image/gif", "image/jpeg", "image/png", "image/webp"]
            .iter()
            .any(|supported| mime.eq_ignore_ascii_case(supported))
    })
}

/// The images a client is served from a tool's output.
fn served_images(source: &Value) -> Vec<&Value> {
    let blocks = source
        .as_array()
        .or_else(|| source.get("content").and_then(Value::as_array));
    match blocks {
        Some(blocks) => blocks
            .iter()
            .filter(|b| is_image_block(b))
            .take(MAX_IMAGES)
            .collect(),
        None => Some(source)
            .filter(|b| is_image_block(b))
            .into_iter()
            .collect(),
    }
}

/// Whether a tool's viewed image previews from its file (`viewedImagePreviewPath`).
fn previews_image(path: &str) -> bool {
    const EXTENSIONS: [&str; 15] = [
        ".apng", ".avif", ".bmp", ".gif", ".ico", ".heic", ".heif", ".jfif", ".jpeg", ".jpg",
        ".png", ".svg", ".tif", ".tiff", ".webp",
    ];
    static REMOTE: LazyLock<Regex> = LazyLock::new(|| pattern("(?i)^[a-z][a-z0-9+.-]+://"));
    let path = path.trim();
    let lower = path.to_lowercase();
    path.len() <= 4096
        && !path.contains(['\r', '\n'])
        && (lower.starts_with("file:") || !REMOTE.is_match(path))
        && EXTENSIONS
            .iter()
            .any(|extension| lower.ends_with(extension))
}

#[allow(
    clippy::expect_used,
    reason = "the patterns are literals that a test compiles"
)]
fn pattern(source: &str) -> Regex {
    Regex::new(source).expect("valid pattern")
}

/// Image bytes are stored twice; only the served ones are kept. A previewed file serves none.
/// `None` when nothing changes.
fn strip_unserved_images(output: &Value, previewed: bool) -> Option<Value> {
    if !output.is_object() && !output.is_array() {
        return None;
    }
    // An MCP app receives `result` as its tool result, so those images are served too.
    let source = match output.get("result") {
        Some(result) if output.get(MCP_APP_KEY).is_some_and(is_mcp_app_reference) => result,
        _ => output,
    };
    let strip = Strip {
        served: if previewed {
            Vec::new()
        } else {
            served_images(source)
        },
        data_urls: previewed,
    };
    strip.value(output, None, 0)
}

fn is_mcp_app_reference(value: &Value) -> bool {
    let name = |key: &str| {
        value[key]
            .as_str()
            .is_some_and(|name| !name.trim().is_empty() && name.chars().count() <= 256)
    };
    name("attachmentId")
        && name("server")
        && name("tool")
        && value["resourceUri"]
            .as_str()
            .is_some_and(|uri| uri.len() <= 4096 && uri.starts_with("ui://"))
}

struct Strip<'a> {
    served: Vec<&'a Value>,
    data_urls: bool,
}

impl Strip<'_> {
    fn is_served(&self, block: &Value) -> bool {
        if !self
            .served
            .iter()
            .any(|served| std::ptr::eq(*served, block))
        {
            return false;
        }
        let data = match block.get("source").filter(|source| source.is_object()) {
            Some(source) => source["data"].as_str(),
            None => block["data"].as_str(),
        };
        data.is_none_or(|data| data.len() <= MAX_IMAGE_BASE64)
    }

    fn value(&self, value: &Value, key: Option<&str>, depth: usize) -> Option<Value> {
        if depth > MAX_DEPTH {
            return None;
        }
        match value {
            Value::Array(entries) => {
                let mut next: Option<Vec<Value>> = None;
                for (index, entry) in entries.iter().enumerate() {
                    if let Some(stripped) = self.value(entry, None, depth + 1) {
                        next.get_or_insert_with(|| entries.clone())[index] = stripped;
                    }
                }
                next.map(Value::Array)
            }
            Value::Object(record) => self.record(value, record, key, depth),
            _ => None,
        }
    }

    fn record(
        &self,
        value: &Value,
        record: &Map<String, Value>,
        key: Option<&str>,
        depth: usize,
    ) -> Option<Value> {
        if value["type"] == "image" && self.is_served(value) {
            return None;
        }
        let image = is_image_body(value, key);
        let mut removed = Vec::new();
        let mut changed = Vec::new();
        let mut size = None;
        for (entry_key, entry) in record {
            let body = if image && matches!(entry_key.as_str(), "data" | "blob" | "base64") {
                entry.as_str().filter(|body| is_base64_body(body))
            } else {
                None
            };
            let body = body.or_else(|| {
                entry
                    .as_str()
                    .filter(|_| self.data_urls)
                    .and_then(image_data_url_body)
            });
            if let Some(body) = body {
                removed.push(entry_key);
                size = Some(body.trim_end_matches('=').len() * 3 / 4);
                continue;
            }
            if let Some(stripped) = self.value(entry, Some(entry_key), depth + 1) {
                changed.push((entry_key, stripped));
            }
        }
        if removed.is_empty() && changed.is_empty() {
            return None;
        }
        let mut next = record.clone();
        for key in removed {
            next.shift_remove(key);
        }
        for (key, entry) in changed {
            next.insert(key.clone(), entry);
        }
        if let Some(size) = size {
            next.insert("sizeBytes".to_owned(), size.into());
        }
        Some(Value::Object(next))
    }
}

fn is_image_body(record: &Value, key: Option<&str>) -> bool {
    if record["type"] == "image" || key == Some("image") {
        return true;
    }
    let is_image = |mime: &str| mime.to_lowercase().starts_with("image/");
    let has_image_mime = ["mimeType", "mime_type", "media_type", "type"]
        .iter()
        .any(|key| record[*key].as_str().is_some_and(is_image));
    has_image_mime
        && match record.get("type") {
            None => true,
            Some(kind) => kind
                .as_str()
                .is_some_and(|kind| kind == "base64" || is_image(kind)),
        }
}

fn is_base64_body(text: &str) -> bool {
    let body = text
        .strip_suffix("==")
        .or_else(|| text.strip_suffix('='))
        .unwrap_or(text);
    text.len() >= MIN_IMAGE_BODY
        && !body.is_empty()
        && body
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'_' | b'-'))
}

/// The body of a `data:image/...;base64,` URL.
fn image_data_url_body(text: &str) -> Option<&str> {
    static PREFIX: LazyLock<Regex> =
        LazyLock::new(|| pattern("(?i)^data:image/[0-9a-z_.+-]{1,64};base64,"));
    let prefix = PREFIX.find(text)?;
    Some(&text[prefix.end()..]).filter(|body| is_base64_body(body))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_text_keeps_both_ends_once() {
        let mut text = format!("head{}tail", "é".repeat(MAX_STORED_TEXT));
        keep_ends(&mut text);
        assert!(text.starts_with("head") && text.ends_with("tail"));
        assert!(text.contains("characters removed]"));
        let once = text.clone();
        keep_ends(&mut text);
        assert_eq!(text, once);
    }

    #[test]
    fn unserved_image_bytes_are_dropped_and_served_ones_kept() {
        let body = "A".repeat(128);
        let block = serde_json::json!({ "type": "image", "mimeType": "image/png", "data": body });
        let blocks: Vec<Value> = std::iter::repeat_n(block, MAX_IMAGES + 1).collect();
        let stripped = strip_unserved_images(&serde_json::json!({ "content": blocks }), false)
            .unwrap_or_default();
        assert_eq!(stripped["content"][0]["data"], body);
        assert_eq!(stripped["content"][MAX_IMAGES]["data"], Value::Null);
        assert_eq!(stripped["content"][MAX_IMAGES]["sizeBytes"], 96);
        let previewed = serde_json::json!({ "url": format!("data:image/png;base64,{body}") });
        assert_eq!(
            strip_unserved_images(&previewed, true),
            Some(serde_json::json!({ "sizeBytes": 96 }))
        );
        assert!(previews_image("C:/shots/a.PNG") && !previews_image("https://x/a.png"));
    }
}
