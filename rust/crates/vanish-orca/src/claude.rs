//! Claude Code's transcripts: `<config>/projects/<folder>/<session>.jsonl`.

use std::borrow::Cow;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::files;
use crate::transcript::{self, Message, OptStr, Records, Role, Window};

/// Claude Code's model name for its own local errors, such as "Invalid API key".
const SYNTHETIC_MODEL: &str = "<synthetic>";
/// The title of the throwaway session a background compaction makes.
const COMPACTION_TITLE: &str = "T3 Code (background compaction)";
const HEAD_BYTES: u64 = 16 << 20;
const TAIL_BYTES: u64 = 256 << 10;

#[derive(Deserialize)]
#[serde(untagged)]
enum Content<'a> {
    Text(#[serde(borrow)] Cow<'a, str>),
    Blocks(#[serde(borrow)] Vec<Block<'a>>),
}

#[derive(Deserialize)]
struct Block<'a> {
    #[serde(rename = "type", borrow)]
    kind: Option<Cow<'a, str>>,
    #[serde(borrow)]
    text: Option<Cow<'a, str>>,
}

#[derive(Deserialize)]
struct Body<'a> {
    #[serde(borrow)]
    content: Option<Content<'a>>,
    #[serde(borrow)]
    model: Option<Cow<'a, str>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Attachment<'a> {
    #[serde(rename = "type", borrow)]
    kind: Option<Cow<'a, str>>,
    #[serde(borrow)]
    prompt: Option<Content<'a>>,
    #[serde(borrow)]
    command_mode: Option<Cow<'a, str>>,
    is_meta: Option<bool>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Record<'a> {
    #[serde(rename = "type", borrow)]
    kind: Option<Cow<'a, str>>,
    #[serde(borrow)]
    timestamp: Option<Cow<'a, str>>,
    #[serde(borrow)]
    cwd: Option<Cow<'a, str>>,
    #[serde(borrow)]
    session_id: Option<Cow<'a, str>>,
    #[serde(borrow)]
    ai_title: Option<Cow<'a, str>>,
    #[serde(borrow)]
    custom_title: Option<Cow<'a, str>>,
    is_sidechain: Option<bool>,
    is_meta: Option<bool>,
    is_compact_summary: Option<bool>,
    #[serde(borrow)]
    message: Option<Body<'a>>,
    #[serde(borrow)]
    attachment: Option<Attachment<'a>>,
    #[serde(default, borrow)]
    effort: OptStr<'a>,
}

fn text_of(content: Option<&Content<'_>>) -> String {
    match content {
        Some(Content::Text(text)) => transcript::trim_blank_lines(text).to_owned(),
        Some(Content::Blocks(blocks)) => {
            let mut out = String::new();
            for block in blocks {
                if !matches!(
                    block.kind.as_deref(),
                    Some("text" | "input_text" | "output_text")
                ) {
                    continue;
                }
                let text = transcript::trim_blank_lines(block.text.as_deref().unwrap_or_default());
                if text.is_empty() {
                    continue;
                }
                if !out.is_empty() {
                    out.push('\n');
                }
                out.push_str(text);
            }
            out
        }
        None => String::new(),
    }
}

impl Record<'_> {
    fn hidden(&self) -> bool {
        self.is_sidechain == Some(true)
            || self.is_meta == Some(true)
            || self.is_compact_summary == Some(true)
            || self.attachment.as_ref().and_then(|a| a.is_meta) == Some(true)
    }

    fn role(&self) -> Option<Role> {
        match self.kind.as_deref()? {
            "user" => Some(Role::User),
            "assistant" => Some(Role::Assistant),
            // A prompt sent during a turn is saved as a queued command.
            "attachment" => self.attachment.as_ref().and_then(|attachment| {
                (attachment.kind.as_deref() == Some("queued_command")
                    && attachment.command_mode.as_deref() == Some("prompt"))
                .then_some(Role::User)
            }),
            _ => None,
        }
    }

    /// The message this record shows, and for user turns the part that may name the conversation.
    fn visible(&self) -> Option<(Role, String, String)> {
        let role = self.role().filter(|_| !self.hidden())?;
        let content = if self.kind.as_deref() == Some("attachment") {
            self.attachment.as_ref().and_then(|a| a.prompt.as_ref())
        } else {
            self.message.as_ref().and_then(|m| m.content.as_ref())
        };
        let text = text_of(content);
        let (text, title) = match role {
            Role::User => user_text(&text),
            Role::Assistant => (text, String::new()),
        };
        (!text.is_empty()).then_some((role, text, title))
    }
}

const OUTPUT_TAGS: [&str; 5] = [
    "local-command-stdout",
    "local-command-stderr",
    "local-command-caveat",
    "bash-stdout",
    "bash-stderr",
];
const COMMAND_TAGS: [&str; 3] = ["command-name", "command-message", "command-args"];

/// Where the run of these blocks at the start of `text` ends.
fn blocks_end(text: &str, tags: &[&str]) -> usize {
    let mut at = 0;
    while let Some(end) = tags
        .iter()
        .find_map(|tag| transcript::block(&text[at..], tag))
    {
        at += end;
        at += text[at..].len() - text[at..].trim_start().len();
    }
    at
}

fn inside<'a>(text: &'a str, tag: &str) -> Option<&'a str> {
    let start = text.find(&format!("<{tag}>"))? + tag.len() + 2;
    let end = text[start..].find(&format!("</{tag}>"))? + start;
    Some(&text[start..end])
}

/// Claude Code records its own UI as user turns: slash commands, `!` shell runs and their output,
/// task notifications. Returns what the user typed, and the part of it that may name the session.
fn user_text(text: &str) -> (String, String) {
    let nothing = (String::new(), String::new());
    if let Some(rest) = text.strip_prefix("<system-reminder>")
        && rest.trim_start().starts_with(
            "The user started this session without choosing a project folder, so your working \
             directory is a scratch workspace the app created for it:",
        )
        && let Some(end) = rest.find("</system-reminder>")
    {
        let request = &rest[end + "</system-reminder>".len()..];
        let request = request
            .strip_prefix("\r\n")
            .or_else(|| request.strip_prefix('\n'))
            .unwrap_or(request);
        return (request.to_owned(), request.to_owned());
    }
    let output_end = blocks_end(text, &OUTPUT_TAGS);
    let shell_output = (text.starts_with("<bash-stderr>") && text.ends_with("</bash-stderr>"))
        || (text.starts_with("<bash-stdout>")
            && (text.ends_with("</bash-stdout>")
                || (text.ends_with("</bash-stderr>")
                    && text
                        .split("</bash-stdout>")
                        .skip(1)
                        .any(|after| after.trim_start().starts_with("<bash-stderr>")))));
    if output_end == text.len()
        || text.starts_with("<task-notification>")
        || shell_output
        || text == "[Request interrupted by user]"
        || text == "[Request interrupted by user for tool use]"
    {
        return nothing;
    }
    if let Some(input) = text
        .strip_prefix("<bash-input>")
        .and_then(|rest| rest.strip_suffix("</bash-input>"))
    {
        return (format!("!{input}"), String::new());
    }
    let commands_end = blocks_end(text, &COMMAND_TAGS);
    if (text.starts_with("<command-name>") || text.starts_with("<command-message>"))
        && commands_end == text.len()
    {
        let name = inside(text, "command-name")
            .map(str::trim)
            .filter(|name| !name.is_empty() && !name.contains('<'))
            .map_or_else(
                || {
                    format!(
                        "/{}",
                        inside(text, "command-message").unwrap_or_default().trim()
                    )
                },
                str::to_owned,
            );
        let args = inside(text, "command-args").unwrap_or_default().trim();
        let typed = if args.is_empty() {
            name
        } else {
            format!("{name} {args}")
        };
        return (typed, args.to_owned());
    }
    let skip = if output_end > 0 {
        output_end
    } else {
        commands_end
    };
    (text.to_owned(), text[skip..].to_owned())
}

/// Claude records reminders and IDE context as user text ahead of the request.
fn title_from(text: &str) -> Option<String> {
    let mut rest = text;
    loop {
        let next = rest.trim_start();
        let end = ["system-reminder", "ide_opened_file", "ide_selection"]
            .iter()
            .find_map(|tag| {
                // These three never carry attributes.
                next.starts_with(&format!("<{tag}>"))
                    .then(|| transcript::block(next, tag))
                    .flatten()
            })
            .or_else(|| {
                let tail = next.strip_prefix("<project id=\"chan_")?;
                let quote = tail.find('"')?;
                tail[quote..].starts_with("\" type=\"project\">").then(|| {
                    next.find("</project>")
                        .map_or(next.len(), |at| at + "</project>".len())
                })
            });
        match end {
            Some(end) => rest = &next[end..],
            None => return transcript::title_line(rest),
        }
    }
}

/// A saved title can be the raw markup of a user turn.
fn saved_title(title: &str) -> Option<String> {
    let title = title.trim();
    (!title.is_empty() && user_text(title).0 == title).then(|| title.to_owned())
}

pub(crate) struct Messages;

impl Records for Messages {
    fn line(&mut self, line: &[u8], window: &mut Window) {
        let mut scratch = String::new();
        let Ok(record) = vanish_contracts::json::from_line::<Record<'_>>(line, &mut scratch) else {
            return;
        };
        if !record.hidden()
            && let Some(model) = record.message.as_ref().and_then(|m| m.model.as_deref())
            && model != SYNTHETIC_MODEL
        {
            window.model = Some(model.to_owned());
            window.effort = record.effort.0.as_deref().map(str::to_owned);
        }
        if let Some((role, text, _)) = record.visible() {
            window.push(Message {
                role,
                text,
                created_at: record.timestamp.map(Cow::into_owned),
            });
        }
    }
}

/// What a scan needs to know about one transcript.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Summary {
    pub(crate) session_id: String,
    pub(crate) cwd: Option<String>,
    pub(crate) title: String,
    pub(crate) created_at: Option<String>,
}

#[derive(Default)]
struct Head {
    session_id: Option<String>,
    cwd: Option<String>,
    ai_title: Option<String>,
    /// `Some(None)`: renamed to nothing, which clears an earlier name.
    custom_title: Option<Option<String>>,
    derived: Option<String>,
    command: Option<String>,
    created_at: Option<String>,
    asked: bool,
    model_reply: bool,
    synthetic_reply: bool,
}

impl Head {
    fn line(&mut self, line: &[u8]) {
        let mut scratch = String::new();
        let Ok(record) = vanish_contracts::json::from_line::<Record<'_>>(line, &mut scratch) else {
            return;
        };
        if self.cwd.is_none() {
            self.cwd = record
                .cwd
                .as_deref()
                .filter(|cwd| !cwd.trim().is_empty())
                .map(str::to_owned);
        }
        if record.hidden() {
            return;
        }
        if let Some(id) = record.session_id.as_deref().map(str::trim)
            && !id.is_empty()
        {
            self.session_id = Some(id.to_owned());
        }
        if let Some(title) = record.ai_title.as_deref().and_then(saved_title) {
            self.ai_title = Some(title);
        }
        if let Some(title) = record.custom_title.as_deref() {
            self.custom_title = Some(saved_title(title));
        }
        let Some((role, text, title_text)) = record.visible() else {
            return;
        };
        match role {
            Role::User => {
                self.asked = true;
                if self.derived.is_none() {
                    self.derived = title_from(&title_text);
                    if self.command.is_none() {
                        self.command = title_from(&text);
                    }
                }
            }
            Role::Assistant => {
                let model = record.message.as_ref().and_then(|m| m.model.as_deref());
                if model.map(str::trim) == Some(SYNTHETIC_MODEL) {
                    self.synthetic_reply = true;
                } else {
                    self.model_reply = true;
                }
            }
        }
        if self.created_at.is_none() {
            self.created_at = record.timestamp.map(Cow::into_owned);
        }
    }

    fn settled(&self) -> bool {
        self.asked && self.cwd.is_some() && self.derived.is_some() && self.model_reply
    }
}

/// Reads the start and the end of a transcript. `None` for one that holds no conversation.
pub(crate) fn summarize(path: &Path) -> io::Result<Option<Summary>> {
    let mut head = Head::default();
    let mut reader = files::open(path, 0, HEAD_BYTES)?;
    files::each_line(&mut reader, transcript::MAX_RECORD_BYTES, |line| {
        head.line(line);
        !head.settled()
    })?;
    // Claude Code appends titles at the end, again and again.
    let mut file = std::fs::File::open(path)?;
    let size = file.metadata()?.len();
    file.seek(SeekFrom::Start(size.saturating_sub(TAIL_BYTES)))?;
    let mut tail = Vec::new();
    file.take(TAIL_BYTES).read_to_end(&mut tail)?;
    for line in tail.split(|byte| *byte == b'\n') {
        if line.windows(6).any(|window| window == b"Title\"") {
            head.line(line);
        }
    }

    if !head.asked
        || (head.derived.is_none() && !head.model_reply && !head.synthetic_reply)
        || (head.synthetic_reply && !head.model_reply)
        || head.custom_title == Some(Some(COMPACTION_TITLE.to_owned()))
    {
        return Ok(None);
    }
    let fallback = path
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_default();
    Ok(Some(Summary {
        session_id: head.session_id.unwrap_or(fallback),
        cwd: head.cwd,
        title: head
            .custom_title
            .flatten()
            .or(head.ai_title)
            .or(head.derived)
            .or(head.command)
            .unwrap_or_else(|| "Imported thread".to_owned()),
        created_at: head.created_at,
    }))
}

/// Every session transcript below `config_dir/projects`, without subagents' own.
pub(crate) fn transcripts(projects: &Path) -> Vec<PathBuf> {
    files::entries(projects)
        .iter()
        .flat_map(|folder| files::entries(&folder.path()))
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|e| e == "jsonl") && path.is_file())
        .collect()
}
