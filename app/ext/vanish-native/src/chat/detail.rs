//! What an opened line of work shows.

use std::borrow::Cow;
use std::fmt::Write as _;

use nsh_core::prelude::*;
use serde_json::Value;
use vanish_ansi::{DARK_PALETTE, MAX_SPANS, Output};
use vanish_client::contracts::{
    OrchestrationV2TurnItem as Item, OrchestrationV2TurnItemFileChange,
    OrchestrationV2TurnItemStatus as Status,
};
use vanish_timeline::{Timeline, WorkEntry};

use super::rows::{ChatFile, file, number, shared, wire};

/// The most characters of one text that go to the screen; the rest is said to be left out.
const MOST_TEXT: usize = 64 * 1024;
/// The most lines of a diff in the chat. The whole one opens in its panel.
const MOST_DIFF_LINES: usize = 400;
/// Unchanged lines around a change made of two texts.
const DIFF_CONTEXT: usize = 3;

/// What an opened line shows, by its `kind`.
#[derive(Debug, Clone, PartialEq, JsObject)]
#[prop(tag = "kind", content = "data")]
pub enum ChatDetail {
    /// The server is asked for what it left out.
    Loading,
    /// It has it no more, or the question failed: the text to show.
    Missing(ChatMissing),
    Command(ChatCommand),
    Edit(ChatEdit),
    Read(ChatRead),
    Search(ChatSearch),
    Web(ChatWeb),
    Todo(ChatTodo),
    Tool(ChatTool),
    Question(ChatQuestions),
    /// Markdown of a thought.
    Thought(ChatText),
    Text(ChatText),
}

/// Why something is not shown.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ChatMissing {
    pub message: SharedString,
    pub failed: bool,
}

/// A text.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ChatText {
    pub text: SharedString,
}

/// Terminal text in one style. Colors are the terminal palette's, as `#rrggbb`.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ChatRun {
    pub text: SharedString,
    pub color: Option<SharedString>,
    pub background: Option<SharedString>,
    pub bold: bool,
    pub dim: bool,
    pub italic: bool,
    pub underline: bool,
    pub strike: bool,
}

/// What a command printed.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct ChatOutputText {
    pub runs: Vec<ChatRun>,
    /// Without colors, to copy.
    pub plain: SharedString,
    /// Earlier output is not shown.
    pub cut: bool,
}

/// A command.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ChatCommand {
    /// The turn item, to follow its output while it runs. Empty when it is not known.
    pub item: SharedString,
    /// The chat it runs in, when that is another one.
    pub thread: Option<SharedString>,
    pub command: SharedString,
    pub output: ChatOutputText,
    /// Known only after its end.
    pub exit_code: Option<f64>,
    pub running: bool,
    /// The server is asked for the output.
    pub loading: bool,
    /// Why the output is not shown.
    pub missing: Option<ChatMissing>,
}

/// A file an edit changed.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ChatEdited {
    pub path: SharedString,
    /// Its path before, when it was moved.
    pub from: Option<SharedString>,
    /// `create`, `edit`, `delete`, `move`.
    pub operation: SharedString,
}

/// An edit of files.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ChatEdit {
    pub item: SharedString,
    pub files: Vec<ChatEdited>,
    pub additions: Option<f64>,
    pub deletions: Option<f64>,
    /// A unified diff.
    pub patch: Option<SharedString>,
    /// How many rows the diff takes on the screen.
    pub rows: f64,
    /// The diff goes on.
    pub cut: bool,
    /// What a failed edit said instead of a diff.
    pub failure: Option<SharedString>,
}

/// A file that was read.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ChatRead {
    pub path: SharedString,
    /// The first line, when a part of the file was read.
    pub from: Option<f64>,
    pub to: Option<f64>,
    pub code: SharedString,
    /// What the tool said about it.
    pub note: Option<SharedString>,
}

/// A line that was found.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ChatFoundLine {
    pub line: Option<f64>,
    pub text: SharedString,
}

/// A file with lines that were found.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ChatFound {
    pub path: SharedString,
    pub lines: Vec<ChatFoundLine>,
}

/// A search in files.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ChatSearch {
    pub pattern: Option<SharedString>,
    /// The pattern, also when the line of the search says it already.
    pub looked: Option<SharedString>,
    pub files: Vec<ChatFound>,
    /// Found lines that are not listed here.
    pub more: f64,
    /// What a failed search said.
    pub failure: Option<SharedString>,
}

/// A page a web search found.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ChatWebResult {
    pub title: SharedString,
    /// Only http and https.
    pub url: Option<SharedString>,
    pub snippet: Option<SharedString>,
}

/// A search on the web.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ChatWeb {
    pub queries: Vec<SharedString>,
    pub results: Vec<ChatWebResult>,
}

/// Where a step of a to-do list stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PropEnum)]
pub enum ChatStepState {
    Open,
    Running,
    Done,
}

/// A step of a to-do list.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ChatStep {
    pub text: SharedString,
    pub state: ChatStepState,
}

/// A to-do list.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ChatTodo {
    pub steps: Vec<ChatStep>,
}

/// An argument of a tool.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ChatField {
    pub name: SharedString,
    pub value: SharedString,
    /// The value is a list or an object.
    pub json: bool,
}

/// A call of any other tool.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ChatTool {
    pub item: SharedString,
    pub input: Vec<ChatField>,
    pub output: Option<SharedString>,
    /// The output is JSON.
    pub json: bool,
    /// An image the tool looked at.
    pub image: Option<SharedString>,
    /// How many images its output has.
    pub images: f64,
    pub cut: bool,
    /// The server is asked for the output.
    pub loading: bool,
    /// Why the output is not shown.
    pub missing: Option<ChatMissing>,
}

/// A question to the user.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ChatQuestion {
    pub question: SharedString,
    pub options: Vec<SharedString>,
    pub answer: Option<SharedString>,
    /// Files the user gave as the answer, or with it.
    pub files: Vec<ChatFile>,
}

/// Questions the agent asked at once.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ChatQuestions {
    pub questions: Vec<ChatQuestion>,
}

fn running(status: &Status) -> bool {
    matches!(status, Status::Pending | Status::Running | Status::Waiting)
}

/// Whether the server left something out of an item that its opened line shows.
pub fn left_out(item: &Item) -> bool {
    match item {
        // A running command's output is followed instead.
        Item::CommandExecution(command) => {
            command.output_omitted == Some(true) && !running(&command.status)
        }
        Item::DynamicTool(tool) => {
            tool.output_omitted == Some(true)
                || tool.input.get("truncated") == Some(&Value::Bool(true))
                    && tool.input.get("summary").is_some_and(Value::is_string)
        }
        Item::Reasoning(thought) => thought.text_omitted.is_some(),
        Item::Notification(notice) => notice.detail_truncated == Some(true),
        _ => false,
    }
}

/// What the opened line of an item shows. `item` is the entry's own or, once it was fetched, the
/// whole one.
pub fn of(timeline: &Timeline, entry: &WorkEntry, item: &Item) -> ChatDetail {
    match item {
        Item::CommandExecution(command) => ChatDetail::Command(ChatCommand {
            item: shared(command.id.as_str()),
            thread: None,
            command: shared(cut(&command.input).0),
            output: printed(command.output.as_deref().unwrap_or_default()),
            exit_code: command.exit_code.map(number),
            running: running(&command.status),
            loading: false,
            missing: None,
        }),
        Item::FileChange(change) => ChatDetail::Edit(edit(change, entry.failed)),
        Item::FileSearch(search) => {
            let mut files: Vec<ChatFound> = Vec::new();
            let results = search.results.as_deref().unwrap_or_default();
            // A failed search has its error as the only result.
            let failure = match results {
                [only] if search.status == Status::Failed && only.line.is_none() => {
                    only.preview.as_deref().map(said_error)
                }
                _ => None,
            };
            let results = if failure.is_some() { &[] } else { results };
            for found in results.iter().take(MOST_FOUND) {
                let line = found.preview.as_deref().map(|text| ChatFoundLine {
                    line: found.line.map(number),
                    text: shared(cut(text.trim_start()).0),
                });
                if let Some(last) = files.last_mut()
                    && last.path.as_str() == found.file_name
                {
                    last.lines.extend(line);
                } else {
                    files.push(ChatFound {
                        path: shared(&found.file_name),
                        lines: line.into_iter().collect(),
                    });
                }
            }
            ChatDetail::Search(ChatSearch {
                looked: search.pattern.as_ref().map(shared),
                pattern: search
                    .pattern
                    .as_ref()
                    .filter(|text| !text.is_empty() && !entry.label.contains(&***text))
                    .map(shared),
                files,
                more: number(results.len().saturating_sub(MOST_FOUND) as i64),
                failure: failure.map(shared),
            })
        }
        Item::WebSearch(search) => ChatDetail::Web(ChatWeb {
            queries: search.patterns.iter().flatten().map(shared).collect(),
            results: search
                .results
                .iter()
                .flatten()
                .map(|found| {
                    let url = found
                        .url
                        .as_deref()
                        .filter(|url| url.starts_with("https://") || url.starts_with("http://"));
                    let title = found
                        .title
                        .as_deref()
                        .filter(|title| !title.trim().is_empty());
                    ChatWebResult {
                        title: shared(title.or(url).unwrap_or("Search result")),
                        url: url.map(shared),
                        snippet: found.snippet.as_ref().map(shared),
                    }
                })
                .collect(),
        }),
        Item::TodoList(list) => ChatDetail::Todo(ChatTodo {
            steps: list
                .steps
                .iter()
                .map(|step| ChatStep {
                    text: shared(&step.text),
                    state: match wire(&step.status).as_str() {
                        "completed" => ChatStepState::Done,
                        "running" => ChatStepState::Running,
                        _ => ChatStepState::Open,
                    },
                })
                .collect(),
        }),
        Item::DynamicTool(tool) => {
            let output = tool.output.as_ref().map(said).unwrap_or_default();
            let path = argument(&tool.input, &["file_path", "filePath", "path", "filename"]);
            if let Some(path) = path
                && !entry.failed
                && tool.viewed_image_path.is_none()
                && let Some(read) = numbered(path, &output.text)
            {
                return ChatDetail::Read(read);
            }
            if let Some(path) = path
                && entry.failed
                && is_not_found(&output.text)
            {
                let message = shared(format!("File not found: {path}"));
                let failed = true;
                return ChatDetail::Missing(ChatMissing { message, failed });
            }
            let (text, left) = cut(&output.text);
            ChatDetail::Tool(ChatTool {
                item: shared(tool.id.as_str()),
                input: fields(&tool.input),
                output: (!text.trim().is_empty()).then(|| shared(text)),
                json: output.json,
                image: tool.viewed_image_path.as_ref().map(shared),
                images: number(output.images),
                cut: left,
                loading: false,
                missing: None,
            })
        }
        Item::Reasoning(thought) => ChatDetail::Thought(ChatText {
            text: shared(thought.text.trim()),
        }),
        Item::UserInputRequest(request) => {
            let answers = entry.question.as_ref().map(|card| &card.answers);
            let answer = |question: &str| {
                let answer = answers?
                    .iter()
                    .find(|answer| *answer.question == *question)?;
                let answer = answer.answer.trim();
                Some(shared(if answer.is_empty() {
                    "None selected"
                } else {
                    answer
                }))
            };
            let files = |question: &str| {
                let answer = request.question_answer.as_ref();
                let files = answer.and_then(|all| all.attachments_by_question_id.get(question));
                files.into_iter().flatten().filter_map(file).collect()
            };
            ChatDetail::Question(ChatQuestions {
                questions: request
                    .questions
                    .iter()
                    .map(|question| ChatQuestion {
                        question: shared(&question.question),
                        options: question
                            .options
                            .iter()
                            .map(|option| shared(&option.label))
                            .collect(),
                        answer: answer(&question.question),
                        files: files(&question.id),
                    })
                    .collect(),
            })
        }
        Item::Error(error) => {
            let mut text = error.failure.message.clone();
            let delay = error.retry.as_ref().and_then(|retry| retry.retry_delay_ms);
            if let Some(delay) = delay {
                let tenths = (delay + 50) / 100;
                let _ = if delay < 1000 {
                    write!(text, " Retrying in {delay}ms.")
                } else {
                    write!(text, " Retrying in {}.{}s.", tenths / 10, tenths % 10)
                };
            }
            ChatDetail::Text(ChatText { text: shared(text) })
        }
        Item::Notification(notice) => {
            let detail = notice
                .detail
                .as_deref()
                .filter(|detail| !detail.trim().is_empty());
            ChatDetail::Text(ChatText {
                text: shared(cut(detail.unwrap_or(&notice.summary)).0),
            })
        }
        Item::SystemNotice(notice) => ChatDetail::Text(ChatText {
            text: shared(&notice.message),
        }),
        _ => ChatDetail::Text(ChatText {
            text: shared(cut(&timeline.entry_detail(entry).unwrap_or_default()).0),
        }),
    }
}

/// What an opened line shows while the server is asked for the rest, or when it does not come.
pub fn without_rest(
    timeline: &Timeline,
    entry: &WorkEntry,
    missing: Option<ChatMissing>,
) -> ChatDetail {
    let loading = missing.is_none();
    match of(timeline, entry, &entry.source.item) {
        ChatDetail::Command(command) => ChatDetail::Command(ChatCommand {
            loading,
            missing,
            ..command
        }),
        ChatDetail::Tool(tool) => ChatDetail::Tool(ChatTool {
            loading,
            missing,
            ..tool
        }),
        _ => missing.map_or(ChatDetail::Loading, ChatDetail::Missing),
    }
}

/// The words of an error, which some agents send as `{"message": …}`.
fn said_error(text: &str) -> String {
    let parsed: Option<Value> = serde_json::from_str(text).ok();
    let message = parsed
        .as_ref()
        .and_then(|error| error.get("message")?.as_str());
    message.unwrap_or(text).trim().to_owned()
}

/// The most lines a search lists.
const MOST_FOUND: usize = 500;

/// The start of a text, and whether something was left out.
fn cut(text: &str) -> (&str, bool) {
    if text.len() <= MOST_TEXT {
        return (text, false);
    }
    let end = (0..=MOST_TEXT).rev().find(|&at| text.is_char_boundary(at));
    (&text[..end.unwrap_or(0)], true)
}

/// Raw output of a command as a terminal shows it, its newest 64 KiB.
pub fn printed(raw: &str) -> ChatOutputText {
    painted(&vanish_ansi::normalize(raw))
}

/// Output whose control sequences other than colors are worked in.
pub fn painted(output: &Output) -> ChatOutputText {
    let text = output.text.trim_end();
    let color = |[r, g, b]: [u8; 3]| shared(format!("#{r:02x}{g:02x}{b:02x}"));
    let runs = vanish_ansi::spans(text, MAX_SPANS).into_iter().map(|span| {
        let style = span.pen.style(&DARK_PALETTE);
        ChatRun {
            text: shared(&span.text),
            color: style.color.map(color),
            background: style.background.map(color),
            bold: style.bold,
            dim: style.dim,
            italic: style.italic,
            underline: style.underline,
            strike: style.strike,
        }
    });
    ChatOutputText {
        runs: runs.collect(),
        plain: shared(vanish_ansi::plain_text(text)),
        cut: output.truncated,
    }
}

fn given_diff(change: &OrchestrationV2TurnItemFileChange) -> Option<&str> {
    change
        .diff_str
        .as_deref()
        .filter(|diff| !diff.trim().is_empty())
}

/// The whole diff of an edit, as the agent gave it or made of its two texts.
pub fn change_patch(change: &OrchestrationV2TurnItemFileChange, failed: bool) -> Option<String> {
    let deleted = change
        .operation
        .as_ref()
        .is_some_and(|operation| wire(operation) == "delete");
    match (given_diff(change), &change.old_str, &change.new_str) {
        (Some(diff), ..) if failed && !diff.contains("@@") => None,
        (Some(diff), ..) if diff.contains("@@") => Some(whole_patch(&change.file_name, diff)),
        (Some(text), ..) if deleted => Some(patch_of(&change.file_name, text, "")),
        (Some(text), ..) => Some(patch_of(&change.file_name, "", text)),
        (None, None, None) => None,
        (None, old, new) => Some(patch_of(
            &change.file_name,
            old.as_deref().unwrap_or_default(),
            new.as_deref().unwrap_or_default(),
        )),
    }
}

fn edit(change: &OrchestrationV2TurnItemFileChange, failed: bool) -> ChatEdit {
    let operation = change
        .operation
        .as_ref()
        .map_or_else(|| "edit".to_owned(), wire);
    let mut files: Vec<ChatEdited> = change
        .changes
        .iter()
        .flatten()
        .map(|file| ChatEdited {
            path: shared(&file.path),
            from: file.old_path.as_ref().map(shared),
            operation: shared(&file.operation),
        })
        .collect();
    if files.is_empty() {
        files.push(ChatEdited {
            path: shared(&change.file_name),
            from: None,
            operation: shared(&operation),
        });
    }
    let given = given_diff(change);
    let mut patch = change_patch(change, failed).unwrap_or_default();
    let all = patch.lines().count();
    if all > MOST_DIFF_LINES {
        let end = patch
            .match_indices('\n')
            .nth(MOST_DIFF_LINES)
            .map_or(patch.len(), |(at, _)| at);
        patch.truncate(end);
        patch = closed(&patch);
    }
    let several = patch
        .lines()
        .filter(|line| line.starts_with("+++ "))
        .count()
        > 1;
    // The file's own headers are drawn only when the patch has several files.
    let rows = patch
        .lines()
        .filter(|line| {
            !(line.starts_with("--- ") || line.starts_with("diff ") || line.starts_with("index "))
        })
        .filter(|line| several || !line.starts_with("+++ "))
        .count();
    ChatEdit {
        item: shared(change.id.as_str()),
        files,
        additions: change.additions.map(number),
        deletions: change.deletions.map(number),
        rows: number(rows as i64),
        cut: all > MOST_DIFF_LINES,
        failure: given
            .filter(|_| failed && patch.is_empty())
            .map(|text| shared(cut(text).0)),
        patch: (!patch.is_empty()).then(|| shared(patch)),
    }
}

/// A patch that names its file: Codex records bare hunks.
fn whole_patch(path: &str, diff: &str) -> String {
    let diff = diff.trim_end();
    if diff.lines().any(|line| line.starts_with("+++ ")) {
        return format!("{diff}\n");
    }
    let start = diff.find("@@").unwrap_or(0);
    let path = path.replace('\\', "/");
    format!("--- a/{path}\n+++ b/{path}\n{}\n", &diff[start..])
}

/// A patch whose last hunk was cut short: its header counts the lines that are left.
fn closed(patch: &str) -> String {
    let Some(at) = patch.rmatch_indices("\n@@ ").next().map(|(at, _)| at + 1) else {
        return patch.to_owned();
    };
    let (before, hunk) = patch.split_at(at);
    let (header, body) = hunk.split_once('\n').unwrap_or((hunk, ""));
    let start = |sign: char| {
        let side = header.split(' ').find_map(|word| word.strip_prefix(sign))?;
        side.split(',').next()?.parse::<usize>().ok()
    };
    let (Some(old), Some(new)) = (start('-'), start('+')) else {
        return before.to_owned();
    };
    let lines = |other: char| {
        body.lines()
            .filter(|line| !line.starts_with(other) && !line.starts_with('\\'))
            .count()
    };
    format!(
        "{before}@@ -{old},{} +{new},{} @@\n{body}\n",
        lines('+'),
        lines('-')
    )
}

/// One hunk that turns the old text into the new one, with a few lines around it.
fn patch_of(path: &str, old: &str, new: &str) -> String {
    let (old, new): (Vec<&str>, Vec<&str>) = (old.lines().collect(), new.lines().collect());
    let start = old.iter().zip(&new).take_while(|(a, b)| a == b).count();
    let shorter = old.len().min(new.len()) - start;
    let end = old
        .iter()
        .rev()
        .zip(new.iter().rev())
        .take(shorter)
        .take_while(|(a, b)| a == b)
        .count();
    if start == old.len() && start == new.len() {
        return String::new();
    }
    let first = start.saturating_sub(DIFF_CONTEXT);
    let after = end.min(DIFF_CONTEXT);
    let (old_end, new_end) = (old.len() - end, new.len() - end);
    let place = |count: usize| if count == 0 { 0 } else { first + 1 };
    let (old_count, new_count) = (old_end + after - first, new_end + after - first);
    let path = path.replace('\\', "/");
    let mut patch = format!(
        "--- a/{path}\n+++ b/{path}\n@@ -{},{old_count} +{},{new_count} @@\n",
        place(old_count),
        place(new_count),
    );
    let mut add = |sign: char, lines: &[&str]| {
        for line in lines {
            patch.push(sign);
            patch.push_str(line);
            patch.push('\n');
        }
    };
    add(' ', &old[first..start]);
    add('-', &old[start..old_end]);
    add('+', &new[start..new_end]);
    add(' ', &old[old_end..old_end + after]);
    patch
}

fn argument<'a>(input: &'a Value, names: &[&str]) -> Option<&'a str> {
    names.iter().find_map(|name| input.get(name)?.as_str())
}

/// The arguments of a tool, one line each.
fn fields(input: &Value) -> Vec<ChatField> {
    let field = |name: &str, value: &Value| {
        let json = matches!(value, Value::Array(_) | Value::Object(_));
        let text = match value {
            Value::String(text) => Cow::Borrowed(text.as_str()),
            other if json => Cow::Owned(serde_json::to_string_pretty(other).unwrap_or_default()),
            other => Cow::Owned(other.to_string()),
        };
        ChatField {
            name: shared(name),
            value: shared(cut(&text).0),
            json,
        }
    };
    match input {
        Value::Object(map) => map.iter().map(|(name, value)| field(name, value)).collect(),
        Value::Null => Vec::new(),
        other => vec![field("", other)],
    }
}

/// What a tool answered, as text.
#[derive(Default)]
struct Said {
    text: String,
    json: bool,
    images: i64,
}

fn said(output: &Value) -> Said {
    fn collect(value: &Value, into: &mut Said) -> bool {
        match value {
            Value::Null => true,
            Value::String(text) => {
                if !into.text.is_empty() {
                    into.text.push('\n');
                }
                into.text.push_str(text);
                true
            }
            Value::Array(parts) => {
                let typed = parts
                    .iter()
                    .all(|part| part.get("type").is_some() || part.is_string());
                typed && !parts.is_empty() && parts.iter().all(|part| collect(part, into))
            }
            Value::Object(map) => {
                let kind = map.get("type").and_then(Value::as_str).unwrap_or_default();
                if kind.contains("image") {
                    into.images += 1;
                    return true;
                }
                let inner = ["content", "text", "output", "stdout", "result"];
                let inner = inner.iter().find_map(|name| map.get(*name));
                inner.is_some_and(|inner| collect(inner, into))
            }
            Value::Bool(_) | Value::Number(_) => false,
        }
    }
    let mut said = Said::default();
    if collect(output, &mut said) {
        let trimmed = said.text.trim_start();
        if trimmed.starts_with(['{', '['])
            && let Ok(value) = serde_json::from_str::<Value>(trimmed)
            && let Ok(pretty) = serde_json::to_string_pretty(&value)
        {
            said.text = pretty;
            said.json = true;
        }
        return said;
    }
    Said {
        text: serde_json::to_string_pretty(output).unwrap_or_default(),
        json: true,
        images: said.images,
    }
}

/// Whether a tool failed because its file is not there.
fn is_not_found(said: &str) -> bool {
    let said = said.to_lowercase();
    ["does not exist", "no such file", "file not found", "enoent"]
        .iter()
        .any(|words| said.contains(words))
        && said.lines().count() < 4
}

/// The text of a read tool, which numbers its lines: `   12→text`.
fn numbered(path: &str, output: &str) -> Option<ChatRead> {
    let number_of = |line: &str| -> Option<(u32, usize)> {
        let start = line.len() - line.trim_start().len();
        let digits = line[start..].bytes().take_while(u8::is_ascii_digit).count();
        let number = line[start..start + digits].parse().ok()?;
        let rest = &line[start + digits..];
        let sign = rest
            .chars()
            .next()
            .filter(|sign| matches!(sign, '→' | '\t'))
            .map(char::len_utf8);
        // `12: text`; a line without text has no blank after it.
        let sign = sign.or_else(|| match rest.strip_prefix(':')? {
            "" => Some(1),
            text => text.starts_with(' ').then_some(2),
        })?;
        Some((number, start + digits + sign))
    };
    let (first, _) = number_of(output.lines().next()?)?;
    let mut code = String::new();
    let mut next = first;
    let mut lines = output.lines().peekable();
    while let Some((number, at)) = lines.peek().and_then(|line| number_of(line)) {
        if number != next {
            break;
        }
        code.push_str(&lines.next()?[at..]);
        code.push('\n');
        next += 1;
    }
    // One line alone may just begin like this, as `1: one` in a list does.
    let sign = output
        .trim_start()
        .trim_start_matches(|sign: char| sign.is_ascii_digit());
    if sign.starts_with(':') && next == first + 1 && lines.peek().is_some() {
        return None;
    }
    let note: Vec<&str> = lines.collect();
    let note = note.join("\n");
    let part = first > 1 || !note.trim().is_empty();
    Some(ChatRead {
        path: shared(path),
        from: part.then(|| f64::from(first)),
        to: part.then(|| f64::from(next - 1)),
        code: shared(cut(code.trim_end_matches('\n')).0),
        note: Some(note.trim())
            .filter(|note| !note.is_empty())
            .map(shared),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_texts_become_one_hunk_with_three_lines_around_it() {
        let patch = patch_of(
            "src\\a.rs",
            "1\n2\n3\n4\nold\n6\n7\n8\n9\n",
            "1\n2\n3\n4\nnew\nmore\n6\n7\n8\n9\n",
        );
        assert_eq!(
            patch,
            "--- a/src/a.rs\n+++ b/src/a.rs\n@@ -2,7 +2,8 @@\n 2\n 3\n 4\n-old\n+new\n+more\n 6\n 7\n 8\n"
        );
        assert_eq!(
            patch_of("a", "", "x\n"),
            "--- a/a\n+++ b/a\n@@ -0,0 +1,1 @@\n+x\n"
        );
        assert_eq!(patch_of("a", "same", "same"), "");
    }

    #[test]
    fn a_cut_patch_counts_the_lines_it_still_has() {
        let patch = closed("--- a/a\n+++ b/a\n@@ -1,9 +1,9 @@ fn x\n a\n-b\n+c\n+d");
        assert_eq!(patch, "--- a/a\n+++ b/a\n@@ -1,2 +1,3 @@\n a\n-b\n+c\n+d\n");
    }

    #[test]
    fn a_read_loses_its_line_numbers_and_keeps_the_note() {
        let read = numbered(
            "a.rs",
            "    7→fn main() {\n    8→\n    9→}\n\n[2 more lines]",
        )
        .expect("numbered");
        assert_eq!(read.code.as_str(), "fn main() {\n\n}");
        assert_eq!((read.from, read.to), (Some(7.0), Some(9.0)));
        assert_eq!(read.note.as_deref(), Some("[2 more lines]"));
        assert!(numbered("a.rs", "plain text").is_none());

        let read = numbered("a.rs", "12: a: b\n13:\n14:   c").expect("numbered");
        assert_eq!(read.code.as_str(), "a: b\n\n  c");
        assert_eq!((read.from, read.to), (Some(12.0), Some(14.0)));
        assert!(numbered("a.yml", "1: one\nkey: 2").is_none());
    }

    #[test]
    fn the_answer_of_an_mcp_tool_is_its_text() {
        let output = serde_json::json!({"content": [{"type": "text", "text": "one"}, {"type": "image", "data": ""}, {"type": "text", "text": "two"}]});
        let said = said(&output);
        assert_eq!(
            (said.text.as_str(), said.json, said.images),
            ("one\ntwo", false, 1)
        );
        let plain = super::said(&serde_json::json!({"found": 3}));
        assert!(plain.json && plain.text.contains("\"found\": 3"));
    }
}
