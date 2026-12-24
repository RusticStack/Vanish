//! Tool calls of `agy` as timeline items.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::Path;
use std::sync::LazyLock;

use indexmap::IndexSet;
use regex::Regex;
use serde_json::{Map, Value, json};
use vanish_acp::{ChangedPaths, Progress, ToolState, bounded, first_text, output_text, unified};
use vanish_contracts::{
    DateTimeUtc, OrchestrationV2FileChangeDetail, OrchestrationV2FileOperation,
    OrchestrationV2FileSearchResult, OrchestrationV2TurnItem,
    OrchestrationV2TurnItemStatus as Status, OrchestrationV2WebSearchResult,
};

use super::grep;
use super::records::Records;
use super::settings::OWN_SERVER;
use super::swarm;
use crate::model::Update;
use crate::sessions::bridge::{ItemBase, Position, turn_item};
use crate::sessions::presentation::{
    McpTool, mcp_presentation, mcp_result_output, search_label, vanish_tools, viewed_image,
};

/// Our MCP tools that find and call the others.
const FIND_TOOL: &str = "tool_search";
const PROXY: &str = "tool_call";

/// Our tools whose result the chat shows itself, and the field it is in.
const SHOWN: [(&str, &str); 2] = [
    ("html_render", "htmlRender"),
    ("send_to_user", "sentMessage"),
];

/// Ids of the calls that stand for a compaction.
pub(super) const COMPACTION: &str = "acp-compaction:";

/// A running call that changes nothing the timeline shows is written again this rarely.
const SKIPPED_UPDATES: u8 = 10;

/// Who waits for a command the agent goes on from by itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Waits {
    Turn,
    /// The turn ends without it, and the thread names it as running.
    Thread,
    Nobody,
}

/// One tool call of a turn.
pub(super) struct Call {
    pub state: ToolState,
    /// Cancelled by Stop: its failure shows as interrupted.
    pub stopped: bool,
    pub waits: Waits,
    /// How it ends without a word of the agent.
    pub ended: Option<Status>,
    /// The result of a tool of ours, which `agy` replaces with a summary.
    result: Option<Value>,
    shown: Option<Shown>,
    skipped: u8,
}

#[derive(PartialEq)]
struct Shown {
    status: Status,
    title: Option<String>,
    output: u64,
}

impl Call {
    pub(super) fn new() -> Self {
        Self {
            state: ToolState::default(),
            stopped: false,
            waits: Waits::Turn,
            ended: None,
            result: None,
            shown: None,
            skipped: 0,
        }
    }

    pub(super) fn status(&self) -> Status {
        if let Some(ended) = self.ended {
            return ended;
        }
        match self.state.progress() {
            Some(Progress::Pending) | None => Status::Pending,
            Some(Progress::Running) => Status::Running,
            Some(Progress::Completed) => Status::Completed,
            Some(Progress::Failed) if self.stopped => Status::Interrupted,
            Some(Progress::Failed) => Status::Failed,
        }
    }

    /// True until the agent said how it ended.
    pub(super) fn is_open(&self) -> bool {
        matches!(self.status(), Status::Pending | Status::Running)
    }

    /// Takes an update in. True when the timeline has to show it.
    pub(super) fn update(&mut self, update: &Value) -> bool {
        self.state.apply(update);
        let mut output = DefaultHasher::new();
        for field in [
            self.state.output(),
            self.state.content(),
            self.state.locations(),
        ] {
            field.map(Value::to_string).hash(&mut output);
        }
        let shown = Shown {
            status: self.status(),
            title: title(&self.state),
            output: output.finish(),
        };
        let changed = !self.is_open() || self.shown.as_ref() != Some(&shown);
        self.skipped = if changed { 0 } else { self.skipped + 1 };
        if changed || self.skipped >= SKIPPED_UPDATES {
            self.skipped = 0;
            self.shown = Some(shown);
            return true;
        }
        false
    }

    /// Asks for the result of a tool of ours that the agent did not pass on.
    pub(super) fn complete(
        &mut self,
        result: impl FnOnce(&str, &dyn Fn(&Value) -> bool) -> Option<Value>,
    ) {
        if self.status() != Status::Completed || self.result.is_some() {
            return;
        }
        let Some((server, tool, input)) = mcp_call(&self.state) else {
            return;
        };
        let shown = SHOWN.iter().find(|(name, _)| *name == tool);
        let Some((_, field)) = shown.filter(|_| server == OWN_SERVER) else {
            return;
        };
        let reported = self.state.output().and_then(mcp_output);
        let known = reported.is_some_and(|reported| {
            reported["isError"] == true
                || reported.get("error").is_some()
                || reported.get(*field).is_some()
        });
        if known {
            return;
        }
        // Long input was cut when the call came in.
        let same = |sent: &Value| {
            let sent = bounded(sent);
            let given = |key: &&str| sent.get(*key).is_some();
            let mut keys = ["html", "path", "message"]
                .into_iter()
                .filter(|key| given(key));
            keys.next()
                .is_some_and(|key| sent.get(key) == input.get(key))
        };
        self.result = result(&tool, &same);
    }

    fn is_schedule(&self) -> bool {
        matches!(
            self.state.text_field("title"),
            Some("Run schedule" | "Running schedule")
        )
    }

    /// A running command the agent hears of when it ends. A daemon is none.
    pub(super) fn is_background_command(&self) -> bool {
        self.status() == Status::Running
            && !self.is_schedule()
            && self.state.kind() == Some("execute")
            && self
                .state
                .input()
                .is_none_or(|input| input["IsDaemon"] != true)
    }

    /// The agent goes on with this after its reply.
    pub(super) fn wakes_agent(&self) -> bool {
        self.is_background_command() || (self.status() == Status::Running && self.is_schedule())
    }
}

/// The file or folder a call names, and whether it is really the text searched for.
fn target(state: &ToolState) -> Option<(String, bool)> {
    let location = state.locations().and_then(Value::as_array).and_then(|all| {
        all.iter()
            .find_map(|entry| first_text(Some(entry), &["path"]))
    });
    if let Some(path) =
        location.or_else(|| first_text(state.input(), &["path", "filePath", "file_path", "url"]))
    {
        return Some((path.trim().to_owned(), false));
    }
    first_text(state.input(), &["query", "pattern"]).map(|query| (query.trim().to_owned(), true))
}

/// The call's title, with the swarm's tools by what they do.
fn title(state: &ToolState) -> Option<String> {
    swarm::title(state).or_else(|| state.text_field("title").map(str::to_owned))
}

/// The row's heading, by the kind of work.
fn heading(state: &ToolState) -> Option<String> {
    match state.kind() {
        Some("execute") => Some("Ran command".to_owned()),
        Some("read") => Some(target(state).filter(|(_, query)| !query).map_or_else(
            || "Read file".to_owned(),
            |(path, _)| format!("Read {path}"),
        )),
        Some("edit" | "delete" | "move") => Some("Changed files".to_owned()),
        Some("search" | "fetch") => Some(
            state
                .input()
                .and_then(search_label)
                .unwrap_or_else(|| "Searched files".to_owned()),
        ),
        _ => title(state),
    }
}

/// The node and the timeline item of a call at its place: its id here, its id for the agent and
/// its position in the turn.
pub(super) fn rows(
    records: &Records,
    (native_id, id, position): (&str, &str, Position),
    call: &Call,
    cwd: &Path,
    now: DateTimeUtc,
) -> [Update; 2] {
    let (node, base) = records.tool(native_id, id, position, call.status(), now);
    [node, records.scope.item_update(item(base, call, cwd))]
}

/// The timeline item of a call. `status` may differ from the reported one at the end of a turn.
fn item(mut base: ItemBase, call: &Call, cwd: &Path) -> OrchestrationV2TurnItem {
    let state = &call.state;
    if let Some((server, tool, input)) = mcp_call(state) {
        let output = call.result.as_ref().or(state.output());
        return mcp(base, &server, &tool, input, output);
    }
    if let Some(title) = swarm::title(state) {
        base.title = Some(title.clone());
        return other(base, state, Some(title));
    }
    base.title = heading(state);
    let changes = structured_changes(state);
    if let Some(first) = changes.first() {
        return turn_item!(base, FileChange(OrchestrationV2TurnItemFileChange) {
            file_name: first.path.clone(),
            additions: None,
            deletions: None,
            diff_str: patch(state).or_else(|| state.output().and_then(output_text)),
            old_str: None,
            new_str: None,
            operation: None,
            changes: Some(changes),
        });
    }
    match state.kind() {
        Some("read") => read(base, state),
        Some("search") => search(base, state, cwd),
        Some("execute") => command(base, state, None),
        Some("edit" | "delete" | "move") => edit(base, state),
        Some("fetch") => fetch(base, state),
        _ => {
            let monitor = first_text(state.input(), &["variant"])
                .is_some_and(|variant| variant.eq_ignore_ascii_case("monitor"));
            let shell_result = state.output().is_some_and(|output| {
                first_text(Some(output), &["type"])
                    .is_some_and(|kind| kind.eq_ignore_ascii_case("bash"))
            }) && state.exit_code().is_some();
            if monitor || shell_result {
                return command(base, state, monitor.then_some(true));
            }
            let name = state.text_field("title").or(state.kind());
            other(base, state, name.map(str::to_owned))
        }
    }
}

fn other(base: ItemBase, state: &ToolState, name: Option<String>) -> OrchestrationV2TurnItem {
    turn_item!(base, DynamicTool(OrchestrationV2TurnItemDynamicTool) {
        tool_name: name,
        viewed_image_path: None,
        viewed_image_dimensions: None,
        input: state.input().cloned().unwrap_or_else(|| json!({})),
        output: state.output().cloned(),
        output_omitted: None,
        output_expired: None,
    })
}

/// The server, tool and arguments of an MCP call. A title has server and tool in one word, which
/// only the names of our own tools take apart. A call through our `tool_call` is the call of the
/// tool it names.
fn mcp_call(state: &ToolState) -> Option<(String, String, Value)> {
    let (server, tool, mut input) = state.mcp().or_else(|| {
        let title = state.text_field("title")?.trim();
        let name = title
            .strip_prefix("Run ")
            .or_else(|| title.strip_prefix("Running "))?;
        let tool = name
            .strip_suffix('?')
            .unwrap_or(name)
            .strip_prefix("mcp_")?
            .strip_prefix(OWN_SERVER)?
            .strip_prefix('_')?;
        let ours = [PROXY, FIND_TOOL].contains(&tool) || vanish_tools().any(|known| known == tool);
        let input = state.input().cloned().unwrap_or_else(|| json!({}));
        ours.then(|| (OWN_SERVER.to_owned(), tool.to_owned(), input))
    })?;
    let target = input["name"]
        .as_str()
        .map(str::trim)
        .filter(|name| !name.is_empty() && ![PROXY, FIND_TOOL].contains(name))
        .filter(|_| server == OWN_SERVER && tool == PROXY)
        .map(str::to_owned);
    Some(match target {
        Some(target) => {
            let arguments = input["arguments"].take();
            let arguments = if arguments.is_object() {
                arguments
            } else {
                json!({})
            };
            (server, target, arguments)
        }
        None => (server, tool, input),
    })
}

fn mcp(
    mut base: ItemBase,
    server: &str,
    tool: &str,
    input: Value,
    output: Option<&Value>,
) -> OrchestrationV2TurnItem {
    let result = output.and_then(|output| output.get("result"));
    let source = result
        .filter(|result| result.is_object())
        .or(output)
        .and_then(|result| result.pointer("/_meta/source"));
    let presentation = mcp_presentation(McpTool {
        tool_name: Some(tool),
        server_name: Some(server),
        source,
        ..McpTool::default()
    });
    base.title = presentation.title;
    base.tool_surface = presentation.surface;
    base.tool_icon = presentation.icon;
    base.tool_source = presentation.source;
    turn_item!(base, DynamicTool(OrchestrationV2TurnItemDynamicTool) {
        tool_name: Some(format!("{server}.{tool}")),
        viewed_image_path: None,
        viewed_image_dimensions: None,
        input: input,
        output: output.and_then(mcp_output),
        output_omitted: None,
        output_expired: None,
    })
}

/// The result inside what `agy` reports, with an error kept visible.
fn mcp_output(output: &Value) -> Option<Value> {
    let Some(fields) = output.as_object() else {
        return Some(output.clone());
    };
    let error = fields
        .get("error")
        .filter(|error| !error.is_null())
        .map(|error| {
            first_text(Some(error), &["message"])
                .map_or_else(|| error.clone(), |message| message.into())
        });
    let result = fields.get("result").filter(|result| !result.is_null());
    if let Some(error) = error {
        let mut shown = Map::from_iter([("error".to_owned(), error)]);
        if let Some(result) = result {
            shown.insert("result".to_owned(), result.clone());
        }
        return Some(shown.into());
    }
    let inner = result.unwrap_or(output);
    if inner["isError"] == true {
        return Some(inner.clone());
    }
    let (content, structured) = (inner.get("content"), inner.get("structuredContent"));
    if content.is_none() && structured.is_none() {
        return Some(inner.clone());
    }
    mcp_result_output(content, structured)
}

fn read(base: ItemBase, state: &ToolState) -> OrchestrationV2TurnItem {
    let path = target(state).map(|(path, _)| path);
    let mut input = state
        .input()
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    if let Some(path) = &path
        && !["path", "filePath", "file_path"]
            .iter()
            .any(|key| input.get(*key).is_some_and(|value| value == path.as_str()))
    {
        input.insert("path".to_owned(), path.as_str().into());
    }
    turn_item!(base, DynamicTool(OrchestrationV2TurnItemDynamicTool) {
        tool_name: Some("Read".to_owned()),
        viewed_image_path: path.as_deref().and_then(viewed_image),
        viewed_image_dimensions: None,
        input: input.into(),
        output: state.output().cloned(),
        output_omitted: None,
        output_expired: None,
    })
}

/// The output of a command: what it returned, or else its content blocks.
fn command_output(state: &ToolState) -> Option<String> {
    state
        .output()
        .and_then(output_text)
        .filter(|text| !text.is_empty())
        .or_else(|| state.content().and_then(output_text))
}

fn command(base: ItemBase, state: &ToolState, monitor: Option<bool>) -> OrchestrationV2TurnItem {
    let ended = matches!(base.status, Status::Completed | Status::Failed);
    let command = state.command().or_else(|| {
        [state.input(), state.output()]
            .into_iter()
            .find_map(|record| first_text(record, &["command"]).map(str::to_owned))
    });
    turn_item!(base, CommandExecution(OrchestrationV2TurnItemCommandExecution) {
        input: command.unwrap_or_default(),
        description: first_text(state.input(), &["description"])
            .map(|description| description.trim().to_owned()),
        output: command_output(state),
        output_omitted: None,
        output_indicates_failure: None,
        exit_code: state.exit_code().filter(|_| ended),
        monitor: monitor,
        completion_wake: None,
    })
}

fn edit(base: ItemBase, state: &ToolState) -> OrchestrationV2TurnItem {
    let diffs = state.diffs();
    let only = match diffs.as_slice() {
        [diff] => Some(*diff),
        _ => None,
    };
    let text = |key| only.and_then(|diff| diff.get(key)).and_then(Value::as_str);
    let file_name = target(state)
        .map(|(path, _)| path)
        .or_else(|| text("path").map(str::to_owned))
        .or_else(|| base.title.clone())
        .unwrap_or_else(|| "File change".to_owned());
    let single = diffs.len() <= 1
        && matches!(&state.changed, ChangedPaths::Known(paths)
            if matches!(paths.as_slice(), [path] if path.trim() == file_name));
    let operation = match state.kind() {
        _ if !single => None,
        Some("delete") => Some(OrchestrationV2FileOperation::Delete),
        Some("move") => Some(OrchestrationV2FileOperation::Move),
        _ if only.is_none() || text("path") != Some(file_name.as_str()) => None,
        // An empty old text is an existing file.
        _ if text("oldText").is_none() => Some(OrchestrationV2FileOperation::Create),
        _ => Some(OrchestrationV2FileOperation::Edit),
    };
    // agy sends the changed lines without saying where in the file they are.
    let snippet = text("oldText").zip(text("newText"));
    turn_item!(base, FileChange(OrchestrationV2TurnItemFileChange) {
        file_name: file_name,
        additions: None,
        deletions: None,
        diff_str: match snippet {
            Some(_) => None,
            None => patch(state).or_else(|| state.output().and_then(output_text)),
        },
        old_str: snippet.map(|(old, _)| old.to_owned()),
        new_str: snippet.map(|(_, new)| new.to_owned()),
        operation: operation,
        changes: None,
    })
}

fn structured_changes(state: &ToolState) -> Vec<OrchestrationV2FileChangeDetail> {
    state
        .diffs()
        .into_iter()
        .filter_map(|diff| diff.get("changes")?.as_array())
        .flatten()
        .filter_map(|change| {
            let text = |key| first_text(Some(change), &[key]).map(str::to_owned);
            Some(OrchestrationV2FileChangeDetail {
                operation: text("operation")?,
                path: text("path")?,
                old_path: text("oldPath"),
                file_type: text("fileType"),
                mime_type: text("mimeType"),
            })
        })
        .collect()
}

/// A path as Git quotes it in a header.
fn quoted(prefix: &str, path: &str) -> String {
    Value::from(format!("{prefix}/{path}")).to_string()
}

/// The diffs of the call as one patch.
fn patch(state: &ToolState) -> Option<String> {
    let sections: Vec<(String, Option<&str>)> = state
        .diffs()
        .into_iter()
        .filter_map(|diff| {
            if let Some(text) = diff.pointer("/patch/text").and_then(Value::as_str) {
                return Some((text.to_owned(), None));
            }
            let path = diff.get("path")?.as_str()?;
            let new = diff.get("newText")?.as_str()?;
            let old = diff.get("oldText").and_then(Value::as_str);
            let hunks = unified(old.unwrap_or_default(), new);
            if hunks.is_empty() {
                return None;
            }
            Some(match old {
                Some(_) => (format!("--- {path}\n+++ {path}\n{hunks}"), Some(path)),
                // Parsers need Git's mode line to show a new file.
                None => (
                    format!(
                        "diff --git {} {}\nnew file mode 100644\n--- /dev/null\n+++ {path}\n{hunks}",
                        quoted("a", path),
                        quoted("b", path)
                    ),
                    None,
                ),
            })
        })
        .collect();
    if sections.is_empty() {
        return None;
    }
    // Parsers split at Git headers once there is one, so every section then needs its own.
    let has_header = sections
        .iter()
        .any(|(text, _)| text.lines().any(|line| line.starts_with("diff --git ")));
    let texts: Vec<String> = sections
        .into_iter()
        .map(|(text, path)| match path.filter(|_| has_header) {
            Some(path) => format!(
                "diff --git {} {}\n{text}",
                quoted("a", path),
                quoted("b", path)
            ),
            None => text,
        })
        .collect();
    Some(texts.join("\n"))
}

fn fetch(mut base: ItemBase, state: &ToolState) -> OrchestrationV2TurnItem {
    base.title = state.text_field("title").map(str::to_owned);
    let page = target(state).map(|(url, _)| url);
    let snippet = state
        .content()
        .and_then(output_text)
        .or_else(|| state.output().and_then(output_text));
    turn_item!(base, WebSearch(OrchestrationV2TurnItemWebSearch) {
        patterns: page.clone().map(|url| vec![url]),
        results: page.map(|url| {
            vec![OrchestrationV2WebSearchResult {
                title: None,
                url: Some(url),
                snippet,
            }]
        }),
    })
}

struct SearchPatterns {
    web: Regex,
    tool_name: Regex,
    url: Regex,
}

static SEARCH_TITLES: LazyLock<Option<SearchPatterns>> = LazyLock::new(|| {
    Some(SearchPatterns {
        web: Regex::new(
            r"(?i)^\s*(?:web search|search the web|(?:run(?:ning)?\s+)?(?:web_search|search_web)\s*$)",
        )
        .ok()?,
        tool_name: Regex::new(r"(?i)^\s*(?:run(?:ning)?\s+)?(?:web_search|search_web)\s*$").ok()?,
        url: Regex::new(r#"https?://[^\s<>"]+"#).ok()?,
    })
});

fn search(mut base: ItemBase, state: &ToolState, cwd: &Path) -> OrchestrationV2TurnItem {
    if let Some((query, urls)) = web_search(state) {
        let title = state.text_field("title").unwrap_or("Web search");
        let label = title.trim_end().trim_end_matches(':');
        let label = match SEARCH_TITLES.as_ref() {
            Some(patterns) if patterns.tool_name.is_match(label) => "Web search",
            _ => label,
        };
        base.title = Some(match &query {
            Some(query) => format!("{label}: {query}"),
            None => label.to_owned(),
        });
        let results: Vec<_> = urls
            .into_iter()
            .map(|url| OrchestrationV2WebSearchResult {
                title: None,
                url: Some(url),
                snippet: None,
            })
            .collect();
        return turn_item!(base, WebSearch(OrchestrationV2TurnItemWebSearch) {
            patterns: query.map(|query| vec![query]),
            results: (!results.is_empty()).then_some(results),
        });
    }
    let target = target(state);
    let path = target.as_ref().map(|(path, _)| path.as_str());
    let output = state.output().and_then(output_text);
    let query = first_text(
        state.input(),
        &["pattern", "query", "searchTerm", "regex", "grep", "needle"],
    )
    .map(|query| query.trim().to_owned());
    base.title = state
        .input()
        .and_then(search_label)
        .or_else(|| path.map(|path| format!("Searched {path}")))
        .or(base.title);
    let results = target
        .as_ref()
        .filter(|(_, from_query)| !from_query || output.is_some())
        .map(|(path, _)| {
            output
                .as_deref()
                .and_then(|output| grep::parse(output, path, cwd.join(path).is_file()))
                .unwrap_or_else(|| {
                    vec![OrchestrationV2FileSearchResult {
                        file_name: path.clone(),
                        line: None,
                        column: None,
                        preview: output.clone(),
                    }]
                })
        });
    turn_item!(base, FileSearch(OrchestrationV2TurnItemFileSearch) {
        pattern: query.or_else(|| path.map(str::to_owned)),
        results: results,
    })
}

/// The query and the pages of a web search; `None` for a search in files.
fn web_search(state: &ToolState) -> Option<(Option<String>, Vec<String>)> {
    let patterns = SEARCH_TITLES.as_ref()?;
    let output = state.output();
    let action = output.and_then(|output| output.get("action"));
    let variant = first_text(state.input(), &["variant"]).map(str::to_ascii_lowercase);
    let is_web = matches!(
        variant.as_deref(),
        Some("xsearch" | "websearch" | "web_search" | "search_web" | "web-search")
    ) || action.is_some_and(|action| action["type"] == "search")
        || state
            .text_field("title")
            .is_some_and(|title| patterns.web.is_match(title));
    if !is_web {
        return None;
    }
    let sent: Option<Value> =
        first_text(output, &["input"]).and_then(|input| serde_json::from_str(input).ok());
    let query = first_text(action, &["query"])
        .or_else(|| first_text(sent.as_ref(), &["query"]))
        .or_else(|| first_text(state.input(), &["query", "search_query", "q"]))
        .map(|query| query.trim().to_owned());
    let mut urls: IndexSet<String> = action
        .and_then(|action| action.get("sources")?.as_array())
        .into_iter()
        .flatten()
        .filter_map(|source| first_text(Some(source), &["url"]))
        .map(|url| url.trim().to_owned())
        .collect();
    if urls.is_empty()
        && let Some(text) = output.and_then(output_text)
    {
        urls.extend(
            patterns
                .url
                .find_iter(&text)
                .map(|url| cited(url.as_str()).to_owned()),
        );
    }
    Some((query, urls.into_iter().collect()))
}

/// A URL in prose without the punctuation or closing bracket after it.
fn cited(mut url: &str) -> &str {
    loop {
        let trimmed = url.trim_end_matches(['.', ',', ';', ':']);
        let unbalanced = [('(', ')'), ('[', ']')].iter().any(|(open, close)| {
            trimmed.ends_with(*close)
                && trimmed.matches(*open).count() < trimmed.matches(*close).count()
        });
        if unbalanced {
            url = &trimmed[..trimmed.len() - 1];
        } else if trimmed == url {
            return url;
        } else {
            url = trimmed;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// As the adapter's tests "html_render pages" have it, whose recording lacks what the tool gave.
    #[test]
    fn what_our_tools_show_comes_from_us() {
        let page = "<p>x</p>".repeat(20_000);
        let sent = json!({ "html": page, "title": "Costs" });
        let shown = json!({ "htmlRender": { "attachmentId": "a" } });
        let answer = |tool: &str, same: &dyn Fn(&Value) -> bool| {
            (tool == "html_render" && same(&sent)).then(|| shown.clone())
        };
        let call = |input: Value, status: &str, output: Value| {
            let mut call = Call::new();
            call.update(&json!({
                "sessionUpdate": "tool_call", "toolCallId": "1", "kind": "other",
                "title": "Run mcp_vanish_tool_call", "status": "in_progress",
                "rawInput": { "name": "html_render", "arguments": input },
            }));
            call.update(&json!({
                "sessionUpdate": "tool_call_update", "toolCallId": "1", "status": status,
                "rawOutput": output,
            }));
            call.complete(answer);
            call.result
        };
        let summary = || json!("Summary of the page");
        assert_eq!(
            call(sent.clone(), "completed", summary()),
            Some(shown.clone())
        );
        assert_eq!(call(sent.clone(), "failed", summary()), None);
        assert_eq!(
            call(json!({ "html": "<p>y</p>" }), "completed", summary()),
            None
        );
        let refused = json!({ "isError": true, "content": [] });
        assert_eq!(call(sent.clone(), "completed", refused), None);
    }
}
