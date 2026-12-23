//! What each Claude tool call means, and how its result reads.

use serde_json::{Map, Value};

use crate::event::{FileOperation, RequestKind, SearchResult, Status, ToolDetail, ToolSource};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Command,
    FileChange,
    WebSearch,
    Other,
}

fn normalized(name: &str) -> String {
    name.chars()
        .filter(|c| !c.is_whitespace() && *c != '_' && *c != '-')
        .flat_map(char::to_lowercase)
        .collect()
}

fn classify(name: &str) -> (Kind, RequestKind) {
    match normalized(name).as_str() {
        "bash" | "powershell" => (Kind::Command, RequestKind::Command),
        "edit" | "multiedit" | "notebookedit" | "write" => {
            (Kind::FileChange, RequestKind::FileChange)
        }
        "webfetch" | "websearch" => (Kind::WebSearch, RequestKind::Command),
        "glob" | "grep" | "ls" | "read" => (Kind::Other, RequestKind::FileRead),
        _ => (Kind::Other, RequestKind::Command),
    }
}

/// Trimmed, on one line, and short enough to show.
fn label(value: Option<&str>, max: usize) -> Option<String> {
    let text = value?.split_whitespace().collect::<Vec<_>>().join(" ");
    (!text.is_empty() && text.chars().count() <= max).then_some(text)
}

fn words(name: &str) -> String {
    name.split(['_', '-'])
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// The title and integration of a tool call. `meta` is its entry in a message's
/// `tool_use_meta`; servers in `own` are the app's and no integration.
pub(crate) fn presentation(
    tool: &str,
    meta: Option<&Value>,
    own: &[String],
) -> (Option<String>, Option<ToolSource>) {
    // claude.ai's connectors are named for where they came from.
    let tool = tool
        .strip_prefix("mcp__claude_ai_")
        .map_or_else(|| tool.to_owned(), |rest| format!("mcp__{rest}"));
    let qualified = tool.strip_prefix("mcp__").and_then(|rest| {
        let split = rest.get(1..)?.find("__")? + 1;
        let (server, name) = (&rest[..split], &rest[split + 2..]);
        (!name.is_empty()).then_some((server, name))
    });
    let field = |key: &str| meta.and_then(|m| m[key].as_str());
    let display = field("server_display_name");
    let server = label(qualified.map(|(server, _)| server).or(display), 160);
    let name = label(Some(qualified.map_or(tool.as_str(), |(_, name)| name)), 160);
    let title = label(field("display_name"), 160).or_else(|| {
        server.as_ref()?;
        label(Some(&words(name.as_deref()?)), 160)
    });
    let Some(server) = server.filter(|s| !own.iter().any(|o| o.eq_ignore_ascii_case(s))) else {
        return (title, None);
    };
    let source = ToolSource {
        key: format!("mcp:{}", server.to_lowercase()),
        name: label(display, 160)
            .or_else(|| label(Some(&words(&server)), 160))
            .unwrap_or(server),
        icon_url: field("icon_url")
            .filter(|url| {
                url.len() <= 4096 && (url.starts_with("https://") || url.starts_with("http://"))
            })
            .map(str::to_owned),
    };
    (title, Some(source))
}

pub(crate) fn request_kind(name: &str) -> RequestKind {
    classify(name).1
}

/// A tool's result as the CLI delivered it.
#[derive(Debug, Clone)]
pub(crate) enum Output {
    None,
    /// The content of the `tool_result` block.
    Content(Value),
    /// The CLI's structured `tool_use_result`, with the block content it came with.
    Structured {
        value: Value,
        fallback: Option<Value>,
    },
}

fn has_images(value: &Value) -> bool {
    let blocks = value.get("content").unwrap_or(value);
    blocks
        .as_array()
        .is_some_and(|blocks| blocks.iter().any(|b| b["type"] == "image"))
}

fn is_empty_collection(value: &Value) -> bool {
    value.as_array().is_some_and(Vec::is_empty) || value.as_object().is_some_and(Map::is_empty)
}

impl Output {
    pub(crate) fn value(&self) -> Option<Value> {
        match self {
            Self::None => None,
            Self::Content(value) => Some(value.clone()),
            Self::Structured { value, fallback } => {
                if has_images(value) {
                    return Some(value.clone());
                }
                let structured = (!value.is_null() && !is_empty_collection(value)).then_some(value);
                match (structured, fallback) {
                    (Some(s), Some(content)) if has_images(content) => {
                        Some(serde_json::json!({ "content": content, "structuredContent": s }))
                    }
                    (Some(s), _) => Some(s.clone()),
                    (None, content) => content.clone(),
                }
            }
        }
    }

    pub(crate) fn text(&self) -> String {
        self.value().map_or_else(String::new, |v| stringify(&v))
    }
}

pub(crate) fn stringify(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

fn first_string<'a>(input: &'a Value, keys: &[&str]) -> Option<&'a str> {
    keys.iter()
        .filter_map(|key| input.get(key)?.as_str())
        .map(str::trim)
        .find(|s| !s.is_empty())
}

fn not_yet_known(input: &Value, status: Status) -> bool {
    status == Status::Running && input.as_object().is_some_and(Map::is_empty)
}

const COMMAND_KEYS: [&str; 3] = ["command", "cmd", "script"];
const PATH_KEYS: [&str; 5] = ["file_path", "notebook_path", "path", "filename", "fileName"];

pub(crate) fn detail(name: &str, input: &Value, output: &Output, status: Status) -> ToolDetail {
    match classify(name).0 {
        Kind::Command => {
            let command = first_string(input, &COMMAND_KEYS)
                .map(str::to_owned)
                .unwrap_or_else(|| {
                    if not_yet_known(input, status) {
                        String::new()
                    } else {
                        format!("{name}: {}", stringify(input))
                    }
                });
            let text = command_output(output);
            let exit_code = (status == Status::Failed)
                .then(|| exit_code(&text))
                .flatten();
            ToolDetail::Command {
                command,
                description: first_string(input, &["description"]).map(str::to_owned),
                output: (!text.is_empty()).then_some(text),
                exit_code,
            }
        }
        Kind::FileChange => {
            let path = first_string(input, &PATH_KEYS)
                .map(str::to_owned)
                .unwrap_or_else(|| {
                    if not_yet_known(input, status) {
                        "file".to_owned()
                    } else {
                        format!("{name} result")
                    }
                });
            let diff = file_diff(output);
            ToolDetail::FileChange {
                path,
                operation: file_operation(name, output),
                diff: (!diff.is_empty()).then_some(diff),
            }
        }
        Kind::WebSearch => {
            let value = output.value();
            let search = value.as_ref().filter(|v| {
                v["query"].is_string()
                    && v["results"].is_array()
                    && v["durationSeconds"].is_number()
            });
            let pattern = first_string(input, &["query", "url", "pattern"])
                .or_else(|| search?.get("query")?.as_str())
                .filter(|p| !p.trim().is_empty());
            let results: Vec<SearchResult> = search
                .and_then(|v| v["results"].as_array())
                .into_iter()
                .flatten()
                .filter_map(|r| r["content"].as_array())
                .flatten()
                .map(|c| SearchResult {
                    title: c["title"].as_str().unwrap_or_default().to_owned(),
                    url: c["url"].as_str().unwrap_or_default().to_owned(),
                })
                .collect();
            let text = match normalized(name).as_str() {
                "webfetch" => web_fetch_text(output),
                _ if results.is_empty() => output.text(),
                _ => String::new(),
            };
            ToolDetail::WebSearch {
                patterns: pattern.map(str::to_owned).into_iter().collect(),
                results,
                output: (!text.is_empty()).then_some(text),
            }
        }
        Kind::Other => ToolDetail::Other {
            output: output.value(),
        },
    }
}

fn command_output(output: &Output) -> String {
    let Some(value) = output.value() else {
        return String::new();
    };
    let stream = |key: &str| value.get(key).and_then(Value::as_str);
    let (stdout, stderr) = (stream("stdout"), stream("stderr"));
    if stdout.is_none() && stderr.is_none() {
        return stringify(&value);
    }
    let keep = |s: Option<&str>| {
        s.filter(|s| !s.trim().is_empty())
            .unwrap_or_default()
            .to_owned()
    };
    let (mut text, err) = (keep(stdout), keep(stderr));
    // The CLI trims each stream's trailing newline, so stderr may need one to start its line.
    if !text.is_empty() && !err.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    text.push_str(&err);
    match output {
        Output::Structured {
            fallback: Some(fallback),
            ..
        } if text.is_empty() => subagent_report(&Output::Content(fallback.clone())),
        _ => text,
    }
}

/// The CLI reports a failed command's exit code only as the first line of its error text.
fn exit_code(text: &str) -> Option<i64> {
    let text = text.strip_prefix("Error: ").unwrap_or(text);
    let rest = text.strip_prefix("Exit code ")?;
    let line = rest.split('\n').next()?;
    (line.len() <= 9 && line.bytes().all(|b| b.is_ascii_digit())).then(|| line.parse().ok())?
}

fn web_fetch_text(output: &Output) -> String {
    let Output::Structured { fallback, .. } = output else {
        return output.text();
    };
    match (
        output.value().as_ref().and_then(|v| v["result"].as_str()),
        fallback,
    ) {
        (Some(result), _) => result.to_owned(),
        (None, Some(fallback)) => raw_report(&Output::Content(fallback.clone())),
        (None, None) => output.text(),
    }
}

fn file_operation(name: &str, output: &Output) -> Option<FileOperation> {
    match normalized(name).as_str() {
        "edit" | "multiedit" | "notebookedit" => Some(FileOperation::Edit),
        "write" => match output {
            Output::Structured { value, .. } => match value["type"].as_str() {
                Some("create") => Some(FileOperation::Create),
                Some("update") => Some(FileOperation::Edit),
                _ => None,
            },
            _ => None,
        },
        _ => None,
    }
}

/// Git's C-style quoting for a path in a patch header.
fn quote_path(path: &str) -> String {
    if !path
        .chars()
        .any(|c| c == '"' || c == '\\' || c.is_ascii_control())
    {
        return path.to_owned();
    }
    let mut quoted = String::from("\"");
    for c in path.chars() {
        match c {
            '"' => quoted.push_str("\\\""),
            '\\' => quoted.push_str("\\\\"),
            '\x07' => quoted.push_str("\\a"),
            '\x08' => quoted.push_str("\\b"),
            '\t' => quoted.push_str("\\t"),
            '\n' => quoted.push_str("\\n"),
            '\x0b' => quoted.push_str("\\v"),
            '\x0c' => quoted.push_str("\\f"),
            '\r' => quoted.push_str("\\r"),
            c if c.is_ascii_control() => quoted.push_str(&format!("\\{:03o}", u32::from(c))),
            c => quoted.push(c),
        }
    }
    quoted.push('"');
    quoted
}

struct Hunk {
    old: (u64, u64),
    new: (u64, u64),
    lines: Vec<String>,
}

fn hunk(value: &Value) -> Option<Hunk> {
    let number = |key: &str| value[key].as_u64();
    Some(Hunk {
        old: (number("oldStart")?, number("oldLines")?),
        new: (number("newStart")?, number("newLines")?),
        lines: value["lines"]
            .as_array()?
            .iter()
            .map(|l| l.as_str().map(str::to_owned))
            .collect::<Option<_>>()?,
    })
}

fn added_file(content: &str) -> Vec<Hunk> {
    if content.is_empty() {
        return Vec::new();
    }
    let mut lines: Vec<String> = content
        .split_inclusive('\n')
        .map(|l| format!("+{}", l.strip_suffix('\n').unwrap_or(l)))
        .collect();
    let count = lines.len() as u64;
    if !content.ends_with('\n') {
        lines.push("\\ No newline at end of file".to_owned());
    }
    vec![Hunk {
        old: (1, 0),
        new: (1, count),
        lines,
    }]
}

/// The unified diff of an edit result, as jsdiff's `formatPatch` writes it.
fn file_diff(output: &Output) -> String {
    let Output::Structured { value, .. } = output else {
        return output.text();
    };
    let decoded = value["filePath"].as_str().zip(
        value["structuredPatch"]
            .as_array()
            .and_then(|h| h.iter().map(hunk).collect::<Option<Vec<_>>>()),
    );
    let Some((path, mut hunks)) = decoded else {
        return output.text();
    };
    let mut old_name = path;
    if hunks.is_empty()
        && value["type"] == "create"
        && let Some(content) = value["content"].as_str()
    {
        old_name = "/dev/null";
        hunks = added_file(content);
    }
    if hunks.is_empty() {
        return String::new();
    }
    let mut diff = String::new();
    // Diff parsers read `new file mode` only after a `diff --git` line.
    if old_name == "/dev/null" {
        diff = format!(
            "diff --git {} {}\nnew file mode 100644\n",
            quote_path(&format!("a/{path}")),
            quote_path(&format!("b/{path}"))
        );
    }
    diff.push_str(&format!(
        "--- {}\n+++ {}\n",
        quote_path(old_name),
        quote_path(path)
    ));
    for h in hunks {
        // An empty side starts one line earlier in unified format.
        let start = |(start, len): (u64, u64)| {
            if len == 0 {
                start.saturating_sub(1)
            } else {
                start
            }
        };
        diff.push_str(&format!(
            "@@ -{},{} +{},{} @@\n",
            start(h.old),
            h.old.1,
            start(h.new),
            h.new.1
        ));
        for line in h.lines {
            diff.push_str(&line);
            diff.push('\n');
        }
    }
    diff
}

fn raw_report(output: &Output) -> String {
    let value = output.value();
    let content = value
        .as_ref()
        .and_then(|v| v.as_array().or_else(|| v["content"].as_array()));
    let text = content
        .into_iter()
        .flatten()
        .filter(|part| part["type"] == "text")
        .filter_map(|part| part["text"].as_str())
        .collect::<Vec<_>>()
        .join("\n");
    if text.is_empty() { output.text() } else { text }
}

fn strip_tools_note(text: &str) -> &str {
    let trimmed = text.trim_start();
    trimmed
        .strip_prefix("<tools-used-before-summary>")
        .and_then(|rest| rest.split_once("</tools-used-before-summary>"))
        .filter(|(body, _)| !body.contains('<'))
        .map_or(text, |(_, rest)| rest.trim_start())
}

/// Cuts a trailer that runs from the start of a line to the end of `text`.
fn cut_trailer<'a>(text: &'a str, opening: &str, is_trailer: impl Fn(&str) -> bool) -> &'a str {
    let at = text
        .rfind(&format!("\n{opening}"))
        .or_else(|| text.starts_with(opening).then_some(0));
    match at {
        Some(at) if is_trailer(text[at..].trim_start_matches('\n').trim_end()) => &text[..at],
        _ => text,
    }
}

/// A foreground subagent's report without the notes meant for the parent model.
pub(crate) fn subagent_report(output: &Output) -> String {
    let raw = raw_report(output);
    let text = cut_trailer(strip_tools_note(&raw), "<usage>", |t| {
        t.strip_prefix("<usage>")
            .and_then(|t| t.strip_suffix("</usage>"))
            .is_some_and(|body| !body.contains('<'))
    });
    let text = cut_trailer(text, "agentId: ", |t| {
        !t.contains('\n') && t.contains(" (use SendMessage with to: '") && t.ends_with(')')
    });
    let frame = text
        .strip_prefix("[Subagent hand-back] The text below is the final report of a subagent ")
        .and_then(|rest| rest.split_once('\n'))
        .filter(|(line, _)| line.ends_with(" The report follows:"));
    match frame {
        Some((_, report)) => report
            .split('\n')
            .map(|line| line.strip_prefix("  ").unwrap_or(line))
            .collect::<Vec<_>>()
            .join("\n"),
        None => text.to_owned(),
    }
}

/// Background launches only acknowledge; their task notification settles them.
pub(crate) fn is_launch_ack(output: &Output) -> bool {
    let value = output.value();
    value.is_some_and(|v| v["isAsync"] == true || v["status"] == "async_launched")
        || strip_tools_note(&raw_report(output)).starts_with("Async agent launched successfully.")
}

/// Picks the field worth showing out of a tool input that is still streaming.
pub(crate) fn streamed_input(partial: &str) -> Option<Value> {
    for key in COMMAND_KEYS
        .iter()
        .chain(&PATH_KEYS)
        .chain(&["query", "url", "pattern"])
    {
        let Some(at) = partial.find(&format!("\"{key}\"")) else {
            continue;
        };
        let rest = partial[at + key.len() + 2..]
            .trim_start()
            .strip_prefix(':')?
            .trim_start();
        // The deserializer stops at the closing quote; an unterminated string is an error.
        let value = serde_json::Deserializer::from_str(rest)
            .into_iter::<String>()
            .next()?
            .ok()?;
        return Some(Value::Object(Map::from_iter([(
            (*key).to_owned(),
            Value::String(value),
        )])));
    }
    None
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_created_file_reads_as_a_new_file_patch() {
        let output = Output::Structured {
            value: json!({ "type": "create", "filePath": "/tmp/a.txt", "content": "hi", "structuredPatch": [] }),
            fallback: None,
        };
        assert_eq!(
            file_diff(&output),
            "diff --git a//tmp/a.txt b//tmp/a.txt\nnew file mode 100644\n--- /dev/null\n+++ /tmp/a.txt\n@@ -0,0 +1,1 @@\n+hi\n\\ No newline at end of file\n"
        );
    }

    #[test]
    fn a_subagent_report_loses_the_notes_for_its_parent() {
        let output = Output::Content(json!(
            "[Subagent hand-back] The text below is the final report of a subagent named x. The report follows:\n  one\n  two\n<usage>total: 1</usage>"
        ));
        assert_eq!(subagent_report(&output), "one\ntwo");
    }

    #[test]
    fn streamed_input_waits_for_the_whole_string() {
        assert_eq!(streamed_input(r#"{"command": "ls"#), None);
        assert_eq!(
            streamed_input(r#"{"command": "ls -l", "x"#),
            Some(json!({ "command": "ls -l" }))
        );
    }
}
