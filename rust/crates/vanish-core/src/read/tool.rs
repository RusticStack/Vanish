//! What the read side knows about tool calls and command output (`toolOutput.ts`): the compact
//! form of a Vanish tool result, and whether a command failed.

use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Map, Value, json};
use unicode_segmentation::UnicodeSegmentation;

const MAX_PARSED_BYTES: usize = 16_384;
const MAX_THREAD_READ_BYTES: usize = 128 * 1024;
const MAX_METADATA_BYTES: usize = 8_192;
const MAX_DYNAMIC_VALUE_BYTES: usize = 16_384;
const MAX_ID_LENGTH: usize = 256;
const MAX_ENTRIES: usize = 100;
const MAX_CONTENT_BLOCKS: usize = 32;
const MAX_ENVELOPE_DEPTH: usize = 4;
const MAX_ENVELOPE_NODES: usize = 128;
const SENT_MESSAGE_LIMIT: usize = 4_000;
const HTML_TITLE_LIMIT: usize = 200;
const TERMINAL_OUTPUT_MARKER: &str = "\nCommand output:\n";
pub(crate) const MCP_APP_OUTPUT_KEY: &str = "vanishMcpApp";

pub(crate) fn utf16_len(text: &str) -> usize {
    text.chars().map(char::len_utf16).sum()
}

/// The longest prefix of at most `limit` UTF-16 units that splits no grapheme.
pub(crate) fn grapheme_prefix(text: &str, limit: usize) -> &str {
    let (mut units, mut end) = (0, 0);
    for (at, cluster) in text.grapheme_indices(true) {
        units += utf16_len(cluster);
        if units > limit {
            break;
        }
        end = at + cluster.len();
    }
    if end > 0 {
        return text.get(..end).unwrap_or(text);
    }
    // One cluster longer than the limit: cut between code points so some text stays.
    let mut units = 0;
    for (at, character) in text.char_indices() {
        units += character.len_utf16();
        if units > limit {
            return text.get(..at).unwrap_or(text);
        }
    }
    text
}

macro_rules! regex {
    ($name:ident, $pattern:expr) => {
        static $name: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new($pattern).ok());
    };
}

fn matches(pattern: &LazyLock<Option<Regex>>, text: &str) -> bool {
    pattern
        .as_ref()
        .is_some_and(|pattern| pattern.is_match(text))
}

regex!(STATUS_SUFFIX, r"(?i)\s+(?:complete|completed)\s*$");
regex!(MCP_LABEL, r"(?i)^mcp__(.+?)__(.+)$");
regex!(
    NAMESPACE_LABEL,
    r"(?i)^(?:vanish[-_]direct|vanish)(?:[.:/]|\s*·\s*)(.+)$"
);
regex!(
    PREFIXED_LABEL,
    r"(?i)^(?:mcp[-_]{1,2}vanish(?:__|[-_.:/ ])|vanish(?:__|[-.:/ ]))(.+)$"
);

/// The Vanish tool a provider's tool name stands for. The caller compares it with the names it knows.
pub(crate) fn vanish_tool(name: Option<&str>) -> Option<&str> {
    let mut label = name?;
    if let Some(found) = STATUS_SUFFIX
        .as_ref()
        .and_then(|pattern| pattern.find(label))
    {
        label = label.get(..found.start()).unwrap_or(label);
    }
    let label = label.trim();
    let tool = |pattern: &LazyLock<Option<Regex>>, group: usize| {
        pattern
            .as_ref()?
            .captures(label)?
            .get(group)
            .map(|found| found.as_str())
    };
    if let Some(server) = tool(&MCP_LABEL, 1) {
        let ours = ["vanish", "vanish-direct", "vanish_direct"];
        return ours
            .iter()
            .any(|name| server.eq_ignore_ascii_case(name))
            .then(|| tool(&MCP_LABEL, 2))
            .flatten();
    }
    Some(
        tool(&NAMESPACE_LABEL, 1)
            .or_else(|| tool(&PREFIXED_LABEL, 1))
            .unwrap_or(label),
    )
}

struct Budget {
    bytes: usize,
    nodes: usize,
    exceeded: bool,
}

#[derive(Default)]
struct Envelope {
    data: Option<Map<String, Value>>,
    failed: bool,
}

fn exceed(budget: &mut Budget) -> Envelope {
    budget.exceeded = true;
    Envelope::default()
}

fn read_result(value: &Value, budget: &mut Budget, depth: usize) -> Envelope {
    if depth > MAX_ENVELOPE_DEPTH || budget.nodes == 0 {
        return exceed(budget);
    }
    budget.nodes -= 1;
    match value {
        Value::String(text) => {
            if text.len() > budget.bytes {
                return exceed(budget);
            }
            budget.bytes -= text.len();
            let start = text.trim_start_matches(['\t', '\n', '\r', ' ']);
            if !start.starts_with(['{', '[', '"']) {
                return Envelope::default();
            }
            match serde_json::from_str::<Value>(text) {
                Ok(parsed) => read_result(&parsed, budget, depth + 1),
                Err(_) => Envelope::default(),
            }
        }
        Value::Array(blocks) => {
            if blocks.len() > MAX_CONTENT_BLOCKS {
                return exceed(budget);
            }
            let mut envelope = Envelope::default();
            for block in blocks {
                let text = block.get("text").unwrap_or(&Value::Null);
                let inner = match text.get("text") {
                    Some(nested) if text.is_object() && !nested.is_null() => nested,
                    _ => text,
                };
                let result = read_result(inner, budget, depth + 1);
                envelope.failed |= result.failed;
                envelope.data = envelope.data.or(result.data);
                if budget.exceeded {
                    break;
                }
            }
            envelope
        }
        Value::Object(object) => {
            let failed = object.get("isError") == Some(&Value::Bool(true))
                || object.get("is_error") == Some(&Value::Bool(true))
                || object.get("_tag").and_then(Value::as_str) == Some("OrchestratorMcpFailure")
                || object.get("error").is_some_and(|error| !error.is_null());
            let present = |key: &str| object.get(key).filter(|value| !value.is_null());
            let terminal = object.get("output").and_then(Value::as_str).unwrap_or("");
            let after_marker;
            let content = match present("structuredContent").or_else(|| present("content")) {
                Some(content) => Some(content),
                None => {
                    after_marker = terminal
                        .split_once(TERMINAL_OUTPUT_MARKER)
                        .map(|(_, rest)| Value::String(rest.to_owned()));
                    after_marker.as_ref()
                }
            };
            match content {
                Some(content) => {
                    let mut nested = read_result(content, budget, depth + 1);
                    nested.failed |= failed;
                    nested
                }
                None => Envelope {
                    data: Some(object.clone()),
                    failed,
                },
            }
        }
        _ => Envelope::default(),
    }
}

fn bounded_id(value: Option<&Value>) -> Option<&str> {
    value?
        .as_str()
        .filter(|id| utf16_len(id) <= MAX_ID_LENGTH && !id.trim().is_empty())
}

/// All or nothing: a partial list would make the summary report wrong counts.
fn read_entries(value: Option<&Value>, read: impl Fn(&Value) -> Option<Value>) -> Option<Value> {
    let entries = value?.as_array()?;
    if entries.len() > MAX_ENTRIES {
        return None;
    }
    entries
        .iter()
        .map(|entry| entry.is_object().then(|| read(entry)).flatten())
        .collect::<Option<Vec<_>>>()
        .map(Value::Array)
}

fn clamp_height(height: f64) -> i64 {
    // JavaScript rounds halves up.
    ((height + 0.5).floor()).clamp(80.0, 2000.0) as i64
}

fn html_render(value: Option<&Value>) -> Option<Value> {
    let value = value?.as_object()?;
    let attachment_id = value.get("attachmentId")?.as_str()?;
    if attachment_id.is_empty() || utf16_len(attachment_id) > MAX_ID_LENGTH {
        return None;
    }
    let title = value.get("title")?.as_str()?.trim();
    let height = value.get("height")?.as_f64()?;
    let title = match grapheme_prefix(title, HTML_TITLE_LIMIT) {
        "" => "HTML",
        title => title,
    };
    let mut reference = json!({
        "attachmentId": attachment_id,
        "title": title,
        "height": clamp_height(height),
    });
    let heights = value
        .get("heights")
        .and_then(Value::as_array)
        .filter(|heights| !heights.is_empty() && heights.len() <= 24)
        .and_then(|heights| {
            let mut measured = heights
                .iter()
                .map(|entry| {
                    let [width, height] = entry.as_array()?.as_slice() else {
                        return None;
                    };
                    let width = width
                        .as_u64()
                        .filter(|width| (1..=10_000).contains(width))?;
                    Some((width, clamp_height(height.as_f64()?)))
                })
                .collect::<Option<Vec<_>>>()?;
            measured.sort_by_key(|(width, _)| *width);
            Some(measured)
        });
    if let (Some(heights), Some(reference)) = (heights, reference.as_object_mut()) {
        reference.insert("heights".to_owned(), json!(heights));
    }
    let pictures = value.get("pictures").filter(|pictures| {
        pictures
            .as_array()
            .is_some_and(|pictures| !pictures.is_empty())
    });
    let picture = |picture: &Value| {
        let size = |name: &str| {
            let size = picture.get(name)?.as_u64()?;
            (1..=10_000).contains(&size).then_some(size)
        };
        Some(json!({
            "attachmentId": bounded_id(picture.get("attachmentId"))?,
            "width": size("width")?,
            "height": size("height")?,
        }))
    };
    if let (Some(pictures), Some(reference)) =
        (read_entries(pictures, picture), reference.as_object_mut())
    {
        reference.insert("pictures".to_owned(), pictures);
    }
    Some(reference)
}

regex!(
    DOMAIN,
    r"(?i)^(?:https?|wss?)://(?:\*\.)?[a-z0-9-]+(?:\.[a-z0-9-]+)*(?::\d{1,5})?$"
);

fn mcp_app(value: Option<&Value>) -> Option<Value> {
    let value = value?.as_object()?;
    let name = |key: &str, limit: usize| {
        value
            .get(key)?
            .as_str()
            .filter(|text| !text.trim().is_empty() && utf16_len(text) <= limit)
    };
    let resource = value.get("resourceUri")?.as_str()?;
    if utf16_len(resource) > 4096 || !resource.starts_with("ui://") {
        return None;
    }
    let mut app = Map::new();
    for key in ["attachmentId", "server", "tool"] {
        app.insert(key.to_owned(), name(key, 256)?.into());
    }
    app.insert("resourceUri".to_owned(), resource.into());
    if let Some(csp) = value.get("csp").and_then(Value::as_object) {
        let mut kept = Map::new();
        for key in [
            "connectDomains",
            "resourceDomains",
            "frameDomains",
            "baseUriDomains",
        ] {
            let domains: Vec<&str> = csp
                .get(key)
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .filter(|domain| utf16_len(domain) <= 256 && matches(&DOMAIN, domain))
                .take(32)
                .collect();
            if !domains.is_empty() {
                kept.insert(key.to_owned(), json!(domains));
            }
        }
        if !kept.is_empty() {
            app.insert("csp".to_owned(), kept.into());
        }
    }
    if let Some(permissions) = value.get("permissions").and_then(Value::as_object) {
        let kept: Map<String, Value> = ["camera", "microphone", "geolocation", "clipboardWrite"]
            .into_iter()
            .filter(|key| permissions.get(*key).is_some_and(Value::is_object))
            .map(|key| (key.to_owned(), json!({})))
            .collect();
        if !kept.is_empty() {
            app.insert("permissions".to_owned(), kept.into());
        }
    }
    if let Some(border) = value.get("prefersBorder").and_then(Value::as_bool) {
        app.insert("prefersBorder".to_owned(), border.into());
    }
    Some(app.into())
}

/// The part of a Vanish tool result clients show; `None` when there is nothing of it.
pub(crate) fn compact_output(value: &Value, tool_name: Option<&str>) -> Option<Map<String, Value>> {
    let tool = vanish_tool(tool_name);
    let reads_thread = tool == Some("vanish_thread_read");
    let mut budget = Budget {
        bytes: if reads_thread {
            MAX_THREAD_READ_BYTES
        } else {
            MAX_PARSED_BYTES
        },
        nodes: MAX_ENVELOPE_NODES,
        exceeded: false,
    };
    let result = read_result(value, &mut budget, 0);
    let mut output = Map::new();
    if result.failed {
        output.insert("isError".to_owned(), true.into());
    }
    if let Some(data) = result.data.filter(|_| !budget.exceeded) {
        let mut put = |key: &str, value: Value| {
            output.insert(key.to_owned(), value);
        };
        for key in ["threadId", "messageId", "taskId", "scheduledTaskId"] {
            if let Some(id) = bounded_id(data.get(key)) {
                put(key, id.into());
            }
        }
        let acts_on_thread = matches!(
            tool,
            Some(
                "vanish_thread_send"
                    | "vanish_thread_send_attachments"
                    | "vanish_thread_launch"
                    | "vanish_thread_interrupt"
            )
        );
        if acts_on_thread
            && let Some(link) = data.get("link").and_then(Value::as_str)
            && utf16_len(link) <= 2048
        {
            put("link", link.into());
        }
        if data.get("status").and_then(Value::as_str) == Some("rolled_back") {
            put("status", "rolled_back".into());
        }
        for key in ["linkedCount", "unlinkedCount"] {
            if let Some(count) = data
                .get(key)
                .filter(|value| value.is_i64() || value.is_u64())
            {
                put(key, count.clone());
            }
        }
        if let Some(created) = data.get("created").and_then(Value::as_bool) {
            put("created", created.into());
        }
        if let Some(state) = data.get("state").and_then(Value::as_str)
            && matches!(state, "open" | "closed" | "merged")
        {
            put("state", state.into());
        }
        if let Some(guides) = read_entries(data.get("guides"), |entry| {
            let outcome = entry.get("outcome")?.as_str()?;
            matches!(outcome, "started" | "running" | "failed")
                .then(|| json!({ "outcome": outcome }))
        }) {
            put("guides", guides);
        }
        if let Some(checks) = read_entries(data.get("checks"), |entry| {
            let rerun = entry.get("rerun")?.as_bool()?;
            Some(json!({ "rerun": rerun }))
        }) {
            put("checks", checks);
        }
        if let Some(sent) = data.get("sentMessage").and_then(Value::as_str)
            && !sent.trim().is_empty()
            && utf16_len(sent) <= SENT_MESSAGE_LIMIT
        {
            put("sentMessage", sent.into());
        }
        if let Some(render) = html_render(data.get("htmlRender")) {
            put("htmlRender", render);
        }
        if let Some(app) = mcp_app(data.get(MCP_APP_OUTPUT_KEY)) {
            put(MCP_APP_OUTPUT_KEY, app);
        }
        let thread = data.get("thread").filter(|thread| thread.is_object());
        if let Some(thread) = thread
            && let Some(id) = bounded_id(thread.get("threadId"))
        {
            let mut nested = Map::new();
            nested.insert("threadId".to_owned(), id.into());
            if reads_thread && !result.failed {
                let title = thread
                    .get("title")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim();
                if !title.is_empty() && utf16_len(title) <= 1024 {
                    nested.insert("title".to_owned(), title.into());
                }
                if let Some(link) = thread.get("link").and_then(Value::as_str)
                    && utf16_len(link) <= 2048
                {
                    nested.insert("link".to_owned(), link.into());
                }
            }
            put("thread", nested.into());
        }
        if let Some(entries) = data.get("threads").and_then(Value::as_array) {
            let threads: Option<Vec<Value>> = (entries.len() <= MAX_ENTRIES)
                .then(|| {
                    entries
                        .iter()
                        .map(|entry| {
                            let entry = entry.as_object()?;
                            let id = bounded_id(entry.get("threadId"));
                            let rolled_back =
                                entry.get("status").and_then(Value::as_str) == Some("rolled_back");
                            let mut thread = Map::new();
                            if let Some(id) = id {
                                thread.insert("threadId".to_owned(), id.into());
                            }
                            if rolled_back {
                                thread.insert("status".to_owned(), "rolled_back".into());
                            }
                            (id.is_some() || rolled_back).then(|| thread.into())
                        })
                        .collect()
                })
                .flatten();
            match threads {
                Some(threads) => put("threads", threads.into()),
                // Partial batches or top level ids make the summary report a false count.
                None => {
                    output.shift_remove("threadId");
                    output.shift_remove("status");
                }
            }
        }
    }
    shrink(output, reads_thread)
}

fn shrink(mut output: Map<String, Value>, reads_thread: bool) -> Option<Map<String, Value>> {
    let oversized = |output: &Map<String, Value>| {
        serde_json::to_string(output).is_ok_and(|text| text.len() > MAX_METADATA_BYTES)
    };
    if output.is_empty() {
        return None;
    }
    if !oversized(&output) {
        return Some(output);
    }
    for key in ["threads", "threadId", "link", "status", "guides", "checks"] {
        output.shift_remove(key);
    }
    if oversized(&output)
        && let Some(app) = output
            .get_mut(MCP_APP_OUTPUT_KEY)
            .and_then(Value::as_object_mut)
    {
        app.shift_remove("csp");
    }
    if oversized(&output) {
        output.shift_remove(MCP_APP_OUTPUT_KEY);
    }
    if reads_thread
        && oversized(&output)
        && let Some(thread) = output.get_mut("thread").and_then(Value::as_object_mut)
    {
        thread.retain(|key, _| key == "threadId");
    }
    (!output.is_empty()).then_some(output)
}

/// Whether the call showed the user a message or a page, which counts as the run's reply.
pub(crate) fn is_tool_reply(tool_name: Option<&str>, output: Option<&Value>) -> bool {
    let field = match vanish_tool(tool_name) {
        Some("send_to_user") => "sentMessage",
        Some("html_render") => "htmlRender",
        _ => return false,
    };
    output
        .and_then(|output| compact_output(output, None))
        .is_some_and(|output| !output.contains_key("isError") && output.contains_key(field))
}

/// A tool input or value too large for a row, as its first line.
pub(crate) fn summarize(value: &Value) -> Value {
    let serialized = match value {
        Value::String(text) if text.len() <= MAX_DYNAMIC_VALUE_BYTES => return value.clone(),
        Value::String(text) => text.clone(),
        _ => match serde_json::to_string(value) {
            Ok(text) if text.len() <= MAX_DYNAMIC_VALUE_BYTES => return value.clone(),
            Ok(text) => text,
            Err(_) => "Unserializable tool output".to_owned(),
        },
    };
    let mut line = String::new();
    let mut space = false;
    let mut units = 0;
    let trimmed = serialized.trim_start();
    for character in trimmed.chars() {
        if character == '\n' {
            break;
        }
        if character.is_whitespace() {
            space = true;
            continue;
        }
        if space {
            line.push(' ');
            units += 1;
            space = false;
        }
        line.push(character);
        units += character.len_utf16();
        if units > 160 {
            break;
        }
    }
    if trimmed.is_empty() {
        line = "Large tool output".to_owned();
    } else if units > 160 {
        line = format!("{}…", grapheme_prefix(&line, 159).trim_end());
    }
    json!({ "summary": line, "truncated": true })
}

regex!(
    FAILURE_HINT,
    r"(?i)enoent|no such|no files found|not found|commandnotfound|not recognized|cannot (?:find path|be found)|exit"
);
regex!(
    FAILURE,
    r"(?i)file not found|no files found|enoent|no such file|commandnotfoundexception|command not found|is not recognized as the name of a cmdlet|a parameter cannot be found that matches parameter name|exit(?:ed)? with exit code\s+[1-9]\d*|exit code\s*[:\s]\s*[1-9]\d*\b"
);
regex!(
    FAILED_EXIT_LINE,
    r"(?im)^[ \t]*(?:(?:command|process)[ \t]+)?exit(?:ed)? with code[ \t]+[1-9]\d*\.?[ \t]*\r?$"
);
regex!(NO_PATH, r"(?i)cannot find path");
regex!(NOT_EXIST, r"(?i)because it does not exist");
regex!(NOT_RECOGNIZED, r"(?i)is not recognized");
regex!(THE_TERM, r"(?i)the term '");

fn output_indicates_failure(text: &str) -> bool {
    matches(&FAILURE_HINT, text)
        && (matches(&FAILURE, text)
            || (matches(&NO_PATH, text) && matches(&NOT_EXIST, text))
            || (matches(&NOT_RECOGNIZED, text) && matches(&THE_TERM, text))
            || matches(&FAILED_EXIT_LINE, text))
}

/// Whether a command failed. A reported exit code outranks text in its output.
pub(crate) fn command_failed(exit_code: Option<i64>, flagged: bool, output: Option<&str>) -> bool {
    if let Some(code) = exit_code {
        return code != 0;
    }
    let output = output.unwrap_or("");
    let head = head_bytes(output, 32_768);
    // Exit markers print last, so check the tail as well as the head.
    let tail = || {
        let mut start = output.len().saturating_sub(32_768);
        while !output.is_char_boundary(start) {
            start += 1;
        }
        output.get(start..).unwrap_or("")
    };
    flagged
        || output_indicates_failure(head)
        || (head.len() < output.len() && output_indicates_failure(tail()))
}

/// The longest prefix of at most `limit` bytes.
pub(crate) fn head_bytes(text: &str, limit: usize) -> &str {
    let mut end = limit.min(text.len());
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text.get(..end).unwrap_or(text)
}
