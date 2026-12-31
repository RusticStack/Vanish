//! Codex rollouts below a `CODEX_HOME`: `sessions/<year>/<month>/<day>/rollout-*.jsonl[.zst]`.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use serde::Deserialize;
use serde_json::Value;

use crate::files;
use crate::transcript::{self, Message, OptStr, Records, Role, Window};

/// `session_meta` carries the base instructions, and context messages precede the request.
const HEAD_BYTES: u64 = 16 << 20;
const INDEX_TAIL_BYTES: u64 = 4 << 20;

#[derive(Deserialize)]
struct Block<'a> {
    #[serde(rename = "type", borrow)]
    kind: Option<Cow<'a, str>>,
    #[serde(borrow)]
    text: Option<Cow<'a, str>>,
}

#[derive(Deserialize)]
struct Passthrough<'a> {
    #[serde(borrow)]
    turn_id: Option<Cow<'a, str>>,
}

#[derive(Deserialize)]
struct Base<'a> {
    #[serde(borrow)]
    thread_id: Cow<'a, str>,
    end_byte_offset: u64,
}

#[derive(Deserialize)]
struct Payload<'a> {
    #[serde(borrow)]
    id: Option<Cow<'a, str>>,
    #[serde(borrow)]
    session_id: Option<Cow<'a, str>>,
    #[serde(rename = "type", borrow)]
    kind: Option<Cow<'a, str>>,
    #[serde(borrow)]
    role: Option<Cow<'a, str>>,
    #[serde(borrow)]
    message: Option<Cow<'a, str>>,
    #[serde(borrow)]
    cwd: Option<Cow<'a, str>>,
    #[serde(borrow)]
    content: Option<Vec<Block<'a>>>,
    #[serde(borrow)]
    internal_chat_message_metadata_passthrough: Option<Passthrough<'a>>,
    #[serde(borrow)]
    history_base: Option<Base<'a>>,
    source: Option<Value>,
    #[serde(borrow)]
    thread_source: Option<Cow<'a, str>>,
    // Only read on `turn_context`; other records may use these keys with non-string values.
    #[serde(default, borrow)]
    model: OptStr<'a>,
    #[serde(default, borrow)]
    effort: OptStr<'a>,
}

#[derive(Deserialize)]
struct Record<'a> {
    #[serde(rename = "type", borrow)]
    kind: Option<Cow<'a, str>>,
    #[serde(borrow)]
    timestamp: Option<Cow<'a, str>>,
    #[serde(borrow)]
    payload: Option<Payload<'a>>,
}

fn text_of(blocks: Option<&[Block<'_>]>) -> String {
    let mut out = String::new();
    for block in blocks.unwrap_or_default() {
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

/// Codex writes a prompt both as a `response_item` and as a `user_message` event, and puts context
/// it added itself in the same turn. One turn is held until it is known which rows were typed.
#[derive(Default)]
pub(crate) struct Messages {
    /// Since the last reply, with the turn id of a `response_item` row.
    pending: Vec<(Option<Option<String>>, Message)>,
    responses: Vec<(String, String)>,
    events: HashSet<String>,
}

impl Messages {
    fn commit(&mut self, window: &mut Window) {
        let typed: HashSet<&str> = self
            .responses
            .iter()
            .filter(|(_, text)| self.events.contains(text))
            .map(|(turn, _)| turn.as_str())
            .collect();
        for (response, message) in self.pending.drain(..) {
            let added_by_codex =
                matches!(&response, Some(Some(turn)) if typed.contains(turn.as_str()));
            if !added_by_codex {
                window.push(message);
            }
        }
        self.responses.clear();
        self.events.clear();
    }
}

impl Records for Messages {
    fn line(&mut self, line: &[u8], window: &mut Window) {
        let mut scratch = String::new();
        let Ok(record) = vanish_contracts::json::from_line::<Record<'_>>(line, &mut scratch) else {
            return;
        };
        let Some(payload) = record.payload else {
            return;
        };
        let kind = record.kind.as_deref();
        if kind == Some("turn_context") {
            if let Some(model) = payload.model.0 {
                window.model = Some(model.into_owned());
                window.effort = payload.effort.0.map(Cow::into_owned);
            }
            return;
        }
        if kind == Some("event_msg") && payload.kind.as_deref() == Some("user_message") {
            let text = payload.message.unwrap_or_default();
            if text.trim().is_empty() {
                return;
            }
            self.events.insert(text.trim().to_owned());
            if let Some(at) = self
                .pending
                .iter()
                .rposition(|(response, m)| response.is_some() && m.text.trim() == text.trim())
            {
                self.pending.remove(at);
            }
            self.pending.push((
                None,
                Message {
                    role: Role::User,
                    text: text.into_owned(),
                    created_at: record.timestamp.map(Cow::into_owned),
                },
            ));
            return;
        }
        if kind != Some("response_item") || payload.kind.as_deref() != Some("message") {
            return;
        }
        let role = match payload.role.as_deref() {
            Some("user") => Role::User,
            Some("assistant") => Role::Assistant,
            _ => return,
        };
        let text = text_of(payload.content.as_deref());
        if role == Role::Assistant {
            self.commit(window);
            if !text.is_empty() {
                window.push(Message {
                    role,
                    text,
                    created_at: record.timestamp.map(Cow::into_owned),
                });
            }
            return;
        }
        if text.is_empty() {
            return;
        }
        let turn = payload
            .internal_chat_message_metadata_passthrough
            .and_then(|p| p.turn_id)
            .filter(|turn| !turn.trim().is_empty())
            .map(Cow::into_owned);
        if let Some(turn) = &turn {
            self.responses.push((turn.clone(), text.trim().to_owned()));
        }
        let typed_already = self
            .pending
            .iter()
            .any(|(response, m)| response.is_none() && m.text.trim() == text.trim());
        if !typed_already && self.pending.len() < 256 {
            self.pending.push((
                Some(turn),
                Message {
                    role,
                    text,
                    created_at: record.timestamp.map(Cow::into_owned),
                },
            ));
        }
    }

    fn finish(&mut self, window: &mut Window) {
        self.commit(window);
    }
}

/// Records Codex's own context adds ahead of the request.
fn title_from(text: &str) -> Option<String> {
    if text.trim_start().starts_with("<user_shell_command>") {
        return None;
    }
    const TAGS: [&str; 8] = [
        "recommended_plugins",
        "environment_context",
        "user_instructions",
        "INSTRUCTIONS",
        "in-app-browser-context",
        "external_codex_apps_open_page",
        "image",
        "user_action",
    ];
    let mut rest = text;
    loop {
        let next = rest.trim_start();
        let line_end = || next.find('\n').unwrap_or(next.len());
        let end = TAGS
            .iter()
            .find_map(|tag| transcript::block(next, tag))
            .or_else(|| next.starts_with("# AGENTS.md instructions").then(line_end))
            .or_else(|| {
                next.starts_with("## My request for Codex:")
                    .then_some("## My request for Codex:".len())
            })
            .or_else(|| {
                next.starts_with("Codex could not read the local image at `")
                    .then(line_end)
            });
        match end {
            Some(end) => rest = &next[end..],
            None => return transcript::title_line(rest),
        }
    }
}

/// Thread names Codex keeps beside the rollouts; the newest non-empty one wins.
pub(crate) fn thread_names(home: &Path) -> HashMap<String, String> {
    #[derive(Deserialize)]
    struct Entry {
        id: String,
        thread_name: String,
    }
    let read = || -> io::Result<Vec<u8>> {
        let mut file = std::fs::File::open(home.join("session_index.jsonl"))?;
        let size = file.metadata()?.len();
        file.seek(SeekFrom::Start(size.saturating_sub(INDEX_TAIL_BYTES)))?;
        let mut bytes = Vec::new();
        file.take(INDEX_TAIL_BYTES).read_to_end(&mut bytes)?;
        Ok(bytes)
    };
    read()
        .unwrap_or_default()
        .split(|byte| *byte == b'\n')
        .filter_map(|line| {
            vanish_contracts::json::from_line::<Entry>(line, &mut String::new()).ok()
        })
        .map(|entry| (entry.id, entry.thread_name.trim().to_owned()))
        .filter(|(_, name)| !name.is_empty())
        .collect()
}

fn uuid_at_end(text: &str) -> Option<&str> {
    let id = text.get(text.len().checked_sub(36)?..)?;
    id.bytes()
        .enumerate()
        .all(|(at, byte)| match at {
            8 | 13 | 18 | 23 => byte == b'-',
            _ => byte.is_ascii_hexdigit(),
        })
        .then_some(id)
}

/// `(thread id, rollout id)` from a rollout's file name. A rewound thread goes on in
/// `…-<thread id>_<rollout id>`.
pub(crate) fn rollout_ids(path: &Path) -> Option<(&str, &str)> {
    let name = path.file_name()?.to_str()?;
    let name = name.strip_suffix(".zst").unwrap_or(name);
    let name = name.strip_suffix(".jsonl")?.strip_prefix("rollout-")?;
    let last = uuid_at_end(name)?;
    let before = &name[..name.len() - 36];
    match before.strip_suffix('_').and_then(uuid_at_end) {
        Some(thread) => Some((thread, last)),
        None => Some((last, last)),
    }
}

/// Every rollout of one home.
pub(crate) fn rollouts(home: &Path) -> Vec<PathBuf> {
    fn walk(folder: &Path, depth: u8, out: &mut Vec<PathBuf>) {
        for entry in files::entries(folder) {
            let path = entry.path();
            if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                if depth < 3 {
                    walk(&path, depth + 1, out);
                }
            } else if rollout_ids(&path).is_some() {
                out.push(path);
            }
        }
    }
    let mut out = Vec::new();
    walk(&home.join("sessions"), 0, &mut out);
    walk(&home.join("archived_sessions"), 0, &mut out);
    out
}

fn home_of(rollout: &Path) -> Option<&Path> {
    rollout
        .ancestors()
        .find(|path| {
            path.file_name()
                .is_some_and(|n| n == "sessions" || n == "archived_sessions")
        })?
        .parent()
}

fn base_of(path: &Path) -> io::Result<Option<(String, u64)>> {
    let mut base = None;
    let mut reader = files::open(path, 0, HEAD_BYTES)?;
    files::each_line(&mut reader, transcript::MAX_RECORD_BYTES, |line| {
        base = vanish_contracts::json::from_line::<Record<'_>>(line, &mut String::new())
            .ok()
            .filter(|record| record.kind.as_deref() == Some("session_meta"))
            .and_then(|record| record.payload?.history_base)
            .map(|b| (b.thread_id.into_owned(), b.end_byte_offset));
        false
    })?;
    Ok(base)
}

/// The prefixes of older rollouts a rewound one inherits, oldest first, with their byte lengths.
#[derive(Default)]
pub(crate) struct Prefixes {
    pub(crate) files: Vec<(PathBuf, u64)>,
    pub(crate) incomplete: bool,
}

pub(crate) fn history_base(path: &Path) -> io::Result<Prefixes> {
    let mut chain = Prefixes::default();
    let Some((mut thread_id, mut end_byte_offset)) = base_of(path)? else {
        return Ok(chain);
    };
    let Some(home) = home_of(path) else {
        chain.incomplete = true;
        return Ok(chain);
    };
    let all = rollouts(home);
    let mut seen = HashSet::new();
    loop {
        let found = all
            .iter()
            .find(|p| rollout_ids(p).is_some_and(|(_, id)| id == thread_id));
        let Some(found) = found.filter(|found| *found != path && seen.insert(thread_id.clone()))
        else {
            chain.incomplete = true;
            return Ok(chain);
        };
        if !files::is_compressed(found) && std::fs::metadata(found)?.len() < end_byte_offset {
            chain.incomplete = true;
        }
        chain.files.insert(0, (found.clone(), end_byte_offset));
        match base_of(found)? {
            Some((next_id, next_offset)) => {
                thread_id = next_id;
                end_byte_offset = next_offset;
            }
            None => return Ok(chain),
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Summary {
    pub(crate) session_id: String,
    pub(crate) cwd: Option<String>,
    /// From the first request; a thread name replaces it.
    pub(crate) title: Option<String>,
    pub(crate) created_at: Option<String>,
}

pub(crate) enum Scanned {
    Chat(Summary),
    /// A subagent's or Codex's own thread.
    Internal,
    Empty,
}

/// Whether Codex started this thread for itself, not the user.
fn internal(payload: &Payload<'_>) -> bool {
    match payload.thread_source.as_deref().map(str::to_lowercase) {
        Some(source) if source == "user" => false,
        Some(source)
            if matches!(
                source.as_str(),
                "subagent" | "guardian_review" | "memory_consolidation"
            ) =>
        {
            true
        }
        _ => {
            let tag = match &payload.source {
                Some(Value::String(tag)) => Some(tag.as_str()),
                Some(Value::Object(map)) if map.len() == 1 => map.keys().next().map(String::as_str),
                _ => None,
            };
            matches!(tag, Some("subagent" | "internal"))
        }
    }
}

pub(crate) fn summarize(path: &Path) -> io::Result<Scanned> {
    let mut session_id = None;
    let mut cwd = None;
    let mut title = None;
    let mut created_at = None;
    let mut skip = false;
    let mut asked = false;
    let mut reader = files::open(path, 0, HEAD_BYTES)?;
    files::each_line(&mut reader, transcript::MAX_RECORD_BYTES, |line| {
        let mut scratch = String::new();
        let Ok(record) = vanish_contracts::json::from_line::<Record<'_>>(line, &mut scratch) else {
            return true;
        };
        let Some(payload) = record.payload else {
            return true;
        };
        if record.kind.as_deref() == Some("session_meta") {
            if session_id.is_none() {
                skip = internal(&payload);
                session_id = payload
                    .id
                    .or(payload.session_id)
                    .filter(|id| !id.is_empty())
                    .map(Cow::into_owned);
                cwd = payload.cwd.map(Cow::into_owned);
                // A rewound thread inherits its request from the rollout it replaced.
                asked |= payload.history_base.is_some();
            }
            return !skip;
        }
        let text = match (record.kind.as_deref(), payload.kind.as_deref()) {
            (Some("event_msg"), Some("user_message")) => {
                payload.message.map(Cow::into_owned).unwrap_or_default()
            }
            (Some("response_item"), Some("message")) if payload.role.as_deref() == Some("user") => {
                text_of(payload.content.as_deref())
            }
            _ => return true,
        };
        if text.trim().is_empty() {
            return true;
        }
        asked = true;
        created_at = created_at
            .take()
            .or_else(|| record.timestamp.map(Cow::into_owned));
        title = title_from(&text);
        title.is_none()
    })?;
    Ok(match session_id {
        _ if skip => Scanned::Internal,
        Some(session_id) if asked => Scanned::Chat(Summary {
            session_id,
            cwd: cwd.filter(|cwd| !cwd.trim().is_empty()),
            title,
            created_at,
        }),
        _ => Scanned::Empty,
    })
}
