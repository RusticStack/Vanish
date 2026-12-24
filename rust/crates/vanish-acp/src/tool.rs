//! The state of one tool call, merged from its updates, and the event it becomes.
//!
//! Replaces the tool parts of `runtimeModel.ts`, `adapter.ts` and
//! `AntigravityProtocol.ts`.

use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Map, Value, json};

use crate::event::{FileChange, FileOperation, Tool};
use crate::patch::display_patch;
use crate::policy::ChangedPaths;

/// Longest text kept from one tool field.
const TEXT_LIMIT: usize = 8_000;
const TEXT_BUDGET: usize = 64_000;
const NODE_BUDGET: usize = 512;
const MAX_DEPTH: usize = 12;
const MAX_IMAGES: usize = 8;
/// 10 MiB of image as base64.
const MAX_IMAGE_BASE64: usize = (10 * 1024 * 1024_usize).div_ceil(3) * 4;
const TRUNCATED: &str = "[Earlier output truncated]\n\n";
const COMMAND_TRUNCATED: &str = "\n\n[Command truncated]";

const COMMAND_INPUT_KEYS: [&str; 4] = ["CommandLine", "command_line", "commandLine", "command"];
const COMMAND_OUTPUT_KEYS: [&str; 2] = ["commandLine", "command_line"];
const EDIT_PATH_KEYS: [&str; 5] = [
    "TargetFile",
    "target_file",
    "AbsolutePath",
    "absolute_path",
    "Path",
];
const READ_PATH_KEYS: [&str; 5] = [
    "AbsolutePath",
    "absolute_path",
    "Path",
    "File",
    "DirectoryPath",
];
const SUBAGENT_TITLES: [&str; 5] = [
    "Running start_subagent",
    "Run start_subagent?",
    "Running invoke_subagent",
    "Run invoke_subagent?",
    "Run invoke_subagent",
];

/// The last `limit` characters of `text`, marked when something was cut.
pub(crate) fn keep_tail(text: &str, limit: usize) -> String {
    if text.starts_with(TRUNCATED) && text.len() <= limit + TRUNCATED.len() {
        return text.to_owned();
    }
    match text.char_indices().rev().nth(limit) {
        Some((index, c)) => format!("{TRUNCATED}{}", &text[index + c.len_utf8()..]),
        None => text.to_owned(),
    }
}

// A command line's program and target are at its start, so it keeps its head.
fn keep_head(text: &str, limit: usize) -> String {
    if text.ends_with(COMMAND_TRUNCATED) && text.len() <= limit + COMMAND_TRUNCATED.len() {
        return text.to_owned();
    }
    match text.char_indices().nth(limit) {
        Some((index, _)) => format!("{}{COMMAND_TRUNCATED}", &text[..index]),
        None => text.to_owned(),
    }
}

struct Budget {
    nodes: usize,
    text: usize,
    images: usize,
}

/// Image bytes within what a timeline may carry.
fn is_kept_image(data: &Value) -> bool {
    data.as_str().is_some_and(|data| {
        let body = data.trim_end_matches('=');
        (1..=MAX_IMAGE_BASE64).contains(&data.len())
            && data.len().is_multiple_of(4)
            && data.len() - body.len() <= 2
            && body
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/'))
    })
}

fn bounded_value(value: &Value, budget: &mut Budget, depth: usize, field: &str) -> Option<Value> {
    if depth > MAX_DEPTH || budget.nodes == 0 {
        return None;
    }
    budget.nodes -= 1;
    match value {
        Value::String(text) => {
            let image = text
                .get(..11)
                .is_some_and(|head| head.eq_ignore_ascii_case("data:image/"));
            if image || budget.text == 0 {
                return None;
            }
            let limit = TEXT_LIMIT.min(budget.text);
            let kept = if COMMAND_INPUT_KEYS.contains(&field) {
                keep_head(text, limit)
            } else {
                keep_tail(text, limit)
            };
            budget.text = budget.text.saturating_sub(kept.len());
            Some(kept.into())
        }
        Value::Array(entries) => Some(Value::Array(
            entries
                .iter()
                .filter_map(|entry| bounded_value(entry, budget, depth + 1, ""))
                .collect(),
        )),
        Value::Object(object) => {
            let image = object.get("type").is_some_and(|kind| kind == "image");
            let mut kept = Map::new();
            for (key, entry) in object {
                if image && key == "data" && budget.images > 0 && is_kept_image(entry) {
                    budget.images -= 1;
                    kept.insert(key.clone(), entry.clone());
                    continue;
                }
                let image_blob = key == "blob"
                    && object
                        .get("mimeType")
                        .and_then(Value::as_str)
                        .is_some_and(|mime| mime.starts_with("image/"));
                if image && (key == "data" || key == "blob") || image_blob {
                    continue;
                }
                // The same text as `combinedOutput`.
                let twice = matches!(key.as_str(), "formatted_output" | "formattedOutput")
                    && ["combinedOutput", "combined_output"]
                        .iter()
                        .any(|other| object.get(*other) == Some(entry));
                if twice {
                    continue;
                }
                if let Some(entry) = bounded_value(entry, budget, depth + 1, key) {
                    kept.insert(key.clone(), entry);
                }
            }
            Some(Value::Object(kept))
        }
        other => Some(other.clone()),
    }
}

/// A copy of a tool payload that is safe to keep and send on: long text is cut, and all but the
/// first few images are dropped.
#[must_use]
pub fn bounded(value: &Value) -> Value {
    let mut budget = Budget {
        nodes: NODE_BUDGET,
        text: TEXT_BUDGET,
        images: MAX_IMAGES,
    };
    bounded_value(value, &mut budget, 0, "").unwrap_or(Value::Null)
}

/// The first of `keys` in `record` that holds text, as the agent sent it.
#[must_use]
pub fn first_text<'a>(record: Option<&'a Value>, keys: &[&str]) -> Option<&'a str> {
    let record = record?.as_object()?;
    keys.iter()
        .filter_map(|key| record.get(*key)?.as_str())
        .find(|text| !text.trim().is_empty())
}

/// The readable text of a tool's output, whatever shape the agent gave it.
#[must_use]
pub fn output_text(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => Some(text.clone()),
        Value::Array(entries) => {
            let parts: Vec<String> = entries
                .iter()
                .filter_map(output_text)
                .filter(|text| !text.is_empty())
                .collect();
            (!parts.is_empty()).then(|| parts.join("\n"))
        }
        Value::Object(record) => {
            for key in [
                "output_for_prompt",
                "stdout",
                "stderr",
                "output",
                "combinedOutput",
                "combined_output",
                "content",
                "text",
                "message",
            ] {
                let Some(found) = record.get(key) else {
                    continue;
                };
                if let Some(direct) = found.as_str().filter(|text| !text.is_empty()) {
                    let stderr = (key == "stdout")
                        .then(|| record.get("stderr")?.as_str())
                        .flatten()
                        .filter(|text| !text.is_empty());
                    return Some(match stderr {
                        Some(stderr) if direct.ends_with('\n') => format!("{direct}{stderr}"),
                        Some(stderr) => format!("{direct}\n{stderr}"),
                        None => direct.to_owned(),
                    });
                }
                if let Some(text) = output_text(found).filter(|text| !text.is_empty()) {
                    return Some(text);
                }
            }
            record
                .get("Result")
                .filter(|result| result.is_object())
                .or_else(|| record.get("result").filter(|result| result.is_object()))
                .and_then(output_text)
        }
        _ => None,
    }
}

/// The files an update names: its locations, then its diffs and the path keys of its input and
/// output. `None` leaves what is known.
fn locations(update: &Map<String, Value>) -> Option<Value> {
    let given = update.get("locations").filter(|given| !given.is_null());
    if given
        .and_then(Value::as_array)
        .is_some_and(|given| given.is_empty())
    {
        return Some(json!([]));
    }
    let mut found: Vec<Value> = Vec::new();
    let mut add = |path: Option<&Value>, whole: Option<&Value>| {
        let Some(path) = path
            .and_then(Value::as_str)
            .filter(|path| !path.trim().is_empty())
        else {
            return;
        };
        if !found.iter().any(|known| known["path"] == path) {
            found.push(whole.cloned().unwrap_or_else(|| json!({"path": path})));
        }
    };
    for location in given.and_then(Value::as_array).into_iter().flatten() {
        add(location.get("path"), Some(location));
    }
    for entry in update
        .get("content")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|entry| entry["type"] == "diff")
    {
        add(entry.get("path"), None);
    }
    for field in ["rawInput", "rawOutput"] {
        for key in ["path", "filePath", "file_path"] {
            add(update.get(field).and_then(|record| record.get(key)), None);
        }
    }
    (!found.is_empty()).then(|| found.into())
}

/// How far a tool call is, as the agent reports it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Progress {
    Pending,
    Running,
    Completed,
    Failed,
}

/// Everything known about one tool call. Updates replace what they name; `null` clears.
#[derive(Debug, Clone, Default)]
pub struct ToolState {
    pub(crate) fields: Map<String, Value>,
    /// Every file the call names, for approvals.
    pub changed: ChangedPaths,
    /// The command as sent, kept whole for approval prompts while the call is open.
    command_as_sent: Option<String>,
}

impl ToolState {
    /// Merges a `tool_call`, `tool_call_update` or permission request tool call.
    pub fn apply(&mut self, update: &Value) {
        let Some(update) = update.as_object() else {
            return;
        };
        let changed = ChangedPaths::of_tool_call(&Value::Object(update.clone()));
        self.changed = std::mem::take(&mut self.changed).merge(changed);
        match locations(update) {
            Some(locations) => {
                self.fields.insert("locations".into(), bounded(&locations));
            }
            None if update.get("locations").is_some_and(Value::is_null) => {
                self.fields.remove("locations");
            }
            None => {}
        }
        for key in [
            "title",
            "kind",
            "status",
            "rawInput",
            "rawOutput",
            "content",
            "_meta",
        ] {
            match update.get(key) {
                None => {}
                // Later updates often resend an empty object.
                Some(Value::Object(input))
                    if key == "rawInput"
                        && input.is_empty()
                        && self.fields.contains_key("rawInput") => {}
                Some(Value::Null) => {
                    self.fields.remove(key);
                }
                Some(value) => {
                    if key == "rawInput"
                        && let Some(command) = first_text(Some(value), &COMMAND_INPUT_KEYS)
                    {
                        let shortened = command
                            .strip_suffix(COMMAND_TRUNCATED)
                            .zip(self.command_as_sent.as_deref())
                            .is_some_and(|(head, full)| full.starts_with(head));
                        if !shortened {
                            self.command_as_sent = Some(command.to_owned());
                        }
                    }
                    self.fields.insert(key.to_owned(), bounded(value));
                }
            }
        }
        if matches!(
            self.progress(),
            Some(Progress::Completed | Progress::Failed)
        ) {
            self.command_as_sent = None;
        }
    }

    /// The call as one object, as far as it is kept.
    #[must_use]
    pub fn merged(&self) -> Value {
        Value::Object(self.fields.clone())
    }

    /// Adds a piece of output the agent sent by itself.
    pub fn append_text(&mut self, text: &str) {
        let key = if self.fields.contains_key("rawOutput") {
            "rawOutput"
        } else {
            "content"
        };
        let before = self.fields.get(key).and_then(output_text);
        let whole = format!("{}{text}", before.unwrap_or_default());
        let whole = if key == "content" {
            json!([{"type": "content", "content": {"type": "text", "text": whole}}])
        } else {
            whole.into()
        };
        self.fields.insert(key.to_owned(), bounded(&whole));
    }

    /// The trimmed text of `title`, `kind` or `status` as reported.
    #[must_use]
    pub fn text_field(&self, key: &str) -> Option<&str> {
        let text = self.fields.get(key)?.as_str()?.trim();
        (!text.is_empty()).then_some(text)
    }

    #[must_use]
    pub fn input(&self) -> Option<&Value> {
        self.fields.get("rawInput")
    }

    /// What the tool returned, or else its content blocks.
    #[must_use]
    pub fn output(&self) -> Option<&Value> {
        self.fields
            .get("rawOutput")
            .or_else(|| self.fields.get("content"))
    }

    #[must_use]
    pub fn content(&self) -> Option<&Value> {
        self.fields.get("content")
    }

    #[must_use]
    pub fn meta(&self) -> Option<&Value> {
        self.fields.get("_meta")
    }

    #[must_use]
    pub fn locations(&self) -> Option<&Value> {
        self.fields.get("locations")
    }

    /// The ACP kind; a call with a command and no kind is `execute`.
    #[must_use]
    pub fn kind(&self) -> Option<&str> {
        self.text_field("kind")
            .or_else(|| self.command().is_some().then_some("execute"))
    }

    /// The command this call runs, when it runs one.
    #[must_use]
    pub fn command(&self) -> Option<String> {
        let native = first_text(self.input(), &COMMAND_INPUT_KEYS)
            .or_else(|| first_text(self.fields.get("rawOutput"), &COMMAND_OUTPUT_KEYS));
        if let Some(command) = native {
            return Some(keep_head(command.trim(), TEXT_LIMIT));
        }
        let joined = |value: &Value| {
            match value {
                Value::String(text) => Some(text.trim().to_owned()),
                Value::Array(parts) => Some(
                    parts
                        .iter()
                        .filter_map(Value::as_str)
                        .map(str::trim)
                        .filter(|part| !part.is_empty())
                        .collect::<Vec<_>>()
                        .join(" "),
                ),
                _ => None,
            }
            .filter(|text| !text.is_empty())
        };
        let input = self.input();
        if let Some(command) = input.and_then(|i| i.get("command")).and_then(joined) {
            return Some(command);
        }
        if let Some(program) = first_text(input, &["executable"]) {
            let program = program.trim();
            return Some(match input.and_then(|i| i.get("args")).and_then(joined) {
                Some(args) => format!("{program} {args}"),
                None => program.to_owned(),
            });
        }
        // Only execute tools may treat a title as a command.
        if self.text_field("kind") != Some("execute") {
            return None;
        }
        let title = self.text_field("title")?;
        let (_, rest) = title.split_once('`')?;
        let (command, _) = rest.split_once('`')?;
        (!command.trim().is_empty()).then(|| command.trim().to_owned())
    }

    #[must_use]
    pub fn exit_code(&self) -> Option<i64> {
        let output = self.fields.get("rawOutput")?;
        ["exitCode", "exit_code", "code"]
            .iter()
            .find_map(|key| output.get(*key)?.as_i64())
    }

    /// The reported progress; a command that exited non-zero failed even if `agy` says otherwise.
    #[must_use]
    pub fn progress(&self) -> Option<Progress> {
        let progress = match self.fields.get("status")?.as_str()? {
            "pending" => Progress::Pending,
            "in_progress" | "inProgress" => Progress::Running,
            "completed" => Progress::Completed,
            "failed" | "cancelled" => Progress::Failed,
            _ => return None,
        };
        let failed_command = progress == Progress::Completed
            && self.kind() == Some("execute")
            && self.exit_code().is_some_and(|code| code != 0);
        Some(if failed_command {
            Progress::Failed
        } else {
            progress
        })
    }

    fn meta_flag(&self, key: &str) -> bool {
        self.fields
            .get("_meta")
            .and_then(|meta| meta.get(key))
            .is_some_and(|flag| flag == true)
    }

    /// The first file the call names.
    #[must_use]
    pub fn path(&self) -> Option<String> {
        let location = self
            .fields
            .get("locations")
            .and_then(Value::as_array)
            .and_then(|all| all.iter().find_map(|l| first_text(Some(l), &["path"])));
        location
            .or_else(|| first_text(self.input(), &["path", "filePath", "file_path", "url"]))
            .or_else(|| first_text(self.input(), &EDIT_PATH_KEYS))
            .or_else(|| first_text(self.input(), &READ_PATH_KEYS))
            .map(|path| path.trim().to_owned())
    }

    /// The server and tool of an MCP call, which `agy` reports in two shapes.
    #[must_use]
    pub fn mcp(&self) -> Option<(String, String, Value)> {
        let input = self.input()?;
        let named = |server: &str, tool: &str| {
            Some((
                first_text(Some(input), &[server])?.to_owned(),
                first_text(Some(input), &[tool])?.to_owned(),
            ))
        };
        let ((server, tool), arguments) = if let Some(names) = named("ServerName", "ToolName") {
            (names, input.get("Arguments"))
        } else if self.meta_flag("is_mcp_tool_call") {
            (named("server", "tool")?, input.get("arguments"))
        } else {
            return None;
        };
        let mut arguments = arguments.cloned().unwrap_or_else(|| json!({}));
        if let Some(object) = arguments.as_object_mut() {
            object.remove("toolSummary");
        }
        Some((server, tool, arguments))
    }

    /// The `diff` entries of the content.
    #[must_use]
    pub fn diffs(&self) -> Vec<&Value> {
        self.fields
            .get("content")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter(|entry| entry["type"] == "diff")
            .collect()
    }

    fn file_changes(&self) -> Vec<FileChange> {
        let changes: Vec<FileChange> = self
            .diffs()
            .into_iter()
            .filter_map(|diff| {
                let path = first_text(Some(diff), &["path"])?.to_owned();
                let new = diff.get("newText").and_then(Value::as_str);
                let old = diff.get("oldText").and_then(Value::as_str);
                let (operation, diff) = match (old, new) {
                    // ACP v1 marks a new file by leaving out the old text.
                    (None, Some(new)) => (FileOperation::Add, new.to_owned()),
                    (Some(old), Some(new)) => (FileOperation::Update, unified(old, new)),
                    (_, None) => (FileOperation::Update, String::new()),
                };
                Some(FileChange {
                    path,
                    operation,
                    move_path: None,
                    diff,
                })
            })
            .collect();
        if !changes.is_empty() {
            return changes;
        }
        // A full-access edit can report only a path.
        let kind = self.kind();
        if !matches!(kind, Some("edit" | "delete" | "move")) {
            return Vec::new();
        }
        let path = self
            .path()
            .or_else(|| self.text_field("title").map(str::to_owned));
        path.map(|path| FileChange {
            path,
            operation: if kind == Some("delete") {
                FileOperation::Delete
            } else {
                FileOperation::Update
            },
            move_path: None,
            diff: String::new(),
        })
        .into_iter()
        .collect()
    }

    fn web_search(&self) -> Option<Tool> {
        static TITLE: LazyLock<Option<Regex>> = LazyLock::new(|| {
            Regex::new(r"(?i)^\s*(?:web search|search the web|(?:run(?:ning)?\s+)?(?:web_search|search_web)\s*$)")
                .ok()
        });
        let variant = first_text(self.input(), &["variant"]).map(str::to_ascii_lowercase);
        let titled = TITLE
            .as_ref()
            .zip(self.text_field("title"))
            .is_some_and(|(regex, title)| regex.is_match(title));
        let named = variant.is_some_and(|variant| {
            [
                "xsearch",
                "websearch",
                "web_search",
                "search_web",
                "web-search",
            ]
            .contains(&variant.as_str())
        });
        (titled || named).then(|| Tool::WebSearch {
            queries: first_text(self.input(), &["query", "search_query", "q"])
                .map(|query| query.trim().to_owned())
                .into_iter()
                .collect(),
        })
    }

    /// What this call does, as the client shows it.
    pub(crate) fn tool(&self, id: &str) -> Tool {
        if id.starts_with("acp-compaction:") {
            return Tool::Compaction;
        }
        let input = self.input().cloned().unwrap_or_else(|| json!({}));
        let output = self
            .fields
            .get("rawOutput")
            .or_else(|| self.fields.get("content"))
            .cloned();
        let title = self.text_field("title");
        let kind = self.kind();
        if let Some((server, tool, input)) = self.mcp() {
            return Tool::Mcp {
                server,
                tool,
                input,
                output,
            };
        }
        if let Some(title) = title
            && SUBAGENT_TITLES.contains(&title)
            && matches!(kind, None | Some("other"))
            && !self.meta_flag("is_mcp_tool_call")
        {
            return Tool::Subagent {
                name: title
                    .trim_start_matches("Running ")
                    .trim_start_matches("Run ")
                    .trim_end_matches('?')
                    .to_owned(),
                prompt: first_text(Some(&input), &["Prompt", "prompt"]).map(str::to_owned),
                thread_ids: Vec::new(),
            };
        }
        if !self.diffs().is_empty() || matches!(kind, Some("edit" | "delete" | "move")) {
            let changes = self.file_changes();
            if !changes.is_empty() {
                return Tool::FileChange {
                    patch: display_patch(&changes),
                    changes,
                };
            }
        }
        match kind {
            Some("execute") => {
                let output = self
                    .fields
                    .get("rawOutput")
                    .and_then(output_text)
                    .filter(|text| !text.is_empty())
                    .or_else(|| self.fields.get("content").and_then(content_text))
                    .map(|text| keep_tail(&text, TEXT_LIMIT));
                let cwd = first_text(
                    self.input(),
                    &[
                        "Cwd",
                        "WorkingDirectory",
                        "working_dir",
                        "workingDir",
                        "cwd",
                    ],
                )
                .or_else(|| {
                    first_text(self.fields.get("rawOutput"), &["workingDir", "working_dir"])
                })
                .map(|cwd| cwd.trim().to_owned());
                return Tool::Command {
                    command: self.command().unwrap_or_default(),
                    cwd,
                    output,
                    exit_code: self.exit_code().and_then(|code| i32::try_from(code).ok()),
                };
            }
            Some("search") => {
                if let Some(search) = self.web_search() {
                    return search;
                }
            }
            Some("fetch") => {
                return Tool::WebSearch {
                    queries: self.path().into_iter().collect(),
                };
            }
            _ => {}
        }
        let name = match kind {
            Some("read") => "Read",
            _ => title.or(kind).unwrap_or("tool"),
        };
        Tool::Other {
            name: name.to_owned(),
            input,
            output,
        }
    }

    /// What an approval card shows for this call: the command, the paths or the title.
    #[must_use]
    pub fn approval_prompt(&self, request_kind: &str) -> Option<String> {
        if request_kind == "execute" || first_text(self.input(), &COMMAND_INPUT_KEYS).is_some() {
            let sent = first_text(self.input(), &COMMAND_INPUT_KEYS);
            let whole = self.command_as_sent.as_deref().filter(|whole| {
                sent.is_none_or(|sent| {
                    sent.strip_suffix(COMMAND_TRUNCATED)
                        .is_some_and(|head| whole.starts_with(head))
                })
            });
            if let Some(command) = whole
                .map(str::to_owned)
                .or_else(|| sent.map(str::to_owned))
                .or_else(|| self.command())
            {
                return Some(command);
            }
        }
        if matches!(request_kind, "edit" | "delete" | "move" | "read") {
            let paths = match &self.changed {
                ChangedPaths::Known(paths) if !paths.is_empty() => paths.join("\n"),
                _ => self.path().unwrap_or_default(),
            };
            if !paths.is_empty() {
                return Some(if request_kind == "read" {
                    paths
                        .lines()
                        .map(|path| format!("Read {path}"))
                        .collect::<Vec<_>>()
                        .join("\n")
                } else {
                    paths
                });
            }
        }
        self.text_field("title").map(str::to_owned)
    }
}

/// The text of `content` entries, joined.
fn content_text(content: &Value) -> Option<String> {
    let parts: Vec<&str> = content
        .as_array()?
        .iter()
        .filter(|entry| entry["type"] == "content")
        .filter_map(|entry| entry["content"]["text"].as_str())
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .collect();
    (!parts.is_empty()).then(|| parts.join("\n"))
}

/// The hunks that turn `old` into `new`.
#[must_use]
pub fn unified(old: &str, new: &str) -> String {
    similar::TextDiff::from_lines(old, new)
        .unified_diff()
        .context_radius(3)
        .to_string()
}

/// `agy` forwards a child conversation's tool calls onto the root session as
/// `<child conversation id>:<call id>`; the child's own work is not the parent's.
#[must_use]
pub fn is_forwarded_child_call(tool_call_id: &str, session_id: &str) -> bool {
    let Some((prefix, rest)) = tool_call_id.split_once(':') else {
        return false;
    };
    let uuid = prefix.len() == 36
        && prefix.bytes().enumerate().all(|(index, byte)| {
            if matches!(index, 8 | 13 | 18 | 23) {
                byte == b'-'
            } else {
                byte.is_ascii_hexdigit()
            }
        });
    uuid && !rest.trim().is_empty() && !prefix.eq_ignore_ascii_case(session_id.trim())
}
