//! The part of a conversation that is shown: the first request and the latest messages, read from
//! the vendor's transcript without holding the file.

use std::collections::VecDeque;
use std::io;
use std::path::Path;

use serde::Serialize;
use unicode_segmentation::UnicodeSegmentation;

use crate::types::Provider;
use crate::{antigravity, claude, codex, files};

/// `MAX_IMPORTED_MESSAGES` of the TypeScript importer.
const MAX_MESSAGES: usize = 200;
/// Text held for one conversation.
const MAX_TEXT_BYTES: usize = 8 * 1024 * 1024;
/// A record above this (a pasted video, say) is skipped.
pub(crate) const MAX_RECORD_BYTES: usize = 16 * 1024 * 1024;
/// How far from the end a plain transcript is read, widening until the window is full.
const TAIL_WINDOWS: [u64; 4] = [4 << 20, 16 << 20, 64 << 20, 256 << 20];
const HEAD_BYTES: u64 = 16 << 20;
/// Compressed rollouts can only be streamed from the start, and the newest messages are at the end.
/// Memory stays bounded whatever the size; this only ends a decompression bomb.
const MAX_DECOMPRESSED_BYTES: u64 = 64 << 30;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Role {
    User,
    Assistant,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Message {
    pub role: Role,
    pub text: String,
    pub created_at: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct History {
    pub messages: Vec<Message>,
    /// Older messages exist in the vendor's transcript and are not included.
    pub truncated: bool,
}

#[derive(Debug, Default)]
pub(crate) struct Window {
    first_user: Option<(u64, Message)>,
    recent: VecDeque<(u64, Message)>,
    bytes: usize,
    pushed: u64,
}

impl Window {
    pub(crate) fn push(&mut self, message: Message) {
        let index = self.pushed;
        self.pushed += 1;
        if self.first_user.is_none() && message.role == Role::User {
            self.first_user = Some((index, message.clone()));
        }
        self.bytes += message.text.len();
        self.recent.push_back((index, message));
        while self.recent.len() > MAX_MESSAGES
            || (self.bytes > MAX_TEXT_BYTES && self.recent.len() > 1)
        {
            if let Some((_, gone)) = self.recent.pop_front() {
                self.bytes -= gone.text.len();
            }
        }
    }

    fn full(&self) -> bool {
        self.recent.len() >= MAX_MESSAGES || self.bytes >= MAX_TEXT_BYTES
    }

    fn history(self, started_mid_file: bool, first: Option<Message>) -> History {
        let dropped = self.pushed > self.recent.len() as u64;
        let held_first = self.recent.front().map_or(0, |(index, _)| *index);
        // A first request read from the head of the file replaces the window's own.
        let first = first
            .filter(|first| !self.recent.iter().any(|(_, message)| message == first))
            .or_else(|| {
                (!started_mid_file)
                    .then(|| self.first_user.filter(|(index, _)| *index < held_first))
                    .flatten()
                    .map(|(_, message)| message)
            });
        let mut messages: Vec<Message> = self.recent.into_iter().map(|(_, m)| m).collect();
        if let Some(first) = first {
            if messages.len() >= MAX_MESSAGES {
                messages.remove(0);
            }
            messages.insert(0, first);
        }
        History {
            messages,
            truncated: started_mid_file || dropped,
        }
    }
}

/// Turns one vendor's records into messages.
pub(crate) trait Records {
    fn line(&mut self, line: &[u8], window: &mut Window);
    fn finish(&mut self, _window: &mut Window) {}
}

fn records(provider: Provider) -> Box<dyn Records> {
    match provider {
        Provider::Claude => Box::new(claude::Messages),
        Provider::Codex => Box::new(codex::Messages::default()),
        Provider::Antigravity => Box::new(antigravity::Messages),
    }
}

fn parse(
    provider: Provider,
    path: &Path,
    start: u64,
    limit: u64,
    done: impl Fn(&Window) -> bool,
) -> io::Result<Window> {
    let mut window = Window::default();
    let mut records = records(provider);
    let mut reader = files::open(path, start, limit)?;
    files::each_line(&mut reader, MAX_RECORD_BYTES, |line| {
        records.line(line, &mut window);
        !done(&window)
    })?;
    records.finish(&mut window);
    Ok(window)
}

/// Reads the messages to show for one conversation.
///
/// # Errors
///
/// When the transcript cannot be opened or read.
pub fn read_history(provider: Provider, path: &Path) -> io::Result<History> {
    let base = match provider {
        Provider::Codex => codex::history_base(path)?,
        Provider::Claude | Provider::Antigravity => Vec::new(),
    };
    if !base.is_empty() {
        let mut window = Window::default();
        let mut records = records(provider);
        let own = (path.to_owned(), MAX_DECOMPRESSED_BYTES);
        for (path, limit) in base.into_iter().chain([own]) {
            let mut reader = files::open(&path, 0, limit)?;
            files::each_line(&mut reader, MAX_RECORD_BYTES, |line| {
                records.line(line, &mut window);
                true
            })?;
        }
        records.finish(&mut window);
        return Ok(window.history(false, None));
    }
    if files::is_compressed(path) {
        let window = parse(provider, path, 0, MAX_DECOMPRESSED_BYTES, |_| false)?;
        return Ok(window.history(false, None));
    }
    let size = std::fs::metadata(path)?.len();
    let mut tail = 0;
    let (window, start) = loop {
        let start = size.saturating_sub(TAIL_WINDOWS[tail]);
        let window = parse(provider, path, start, TAIL_WINDOWS[tail], |_| false)?;
        if start == 0 || window.full() || tail == TAIL_WINDOWS.len() - 1 {
            break (window, start);
        }
        tail += 1;
    };
    let first = if start > 0 {
        parse(provider, path, 0, HEAD_BYTES, |head| {
            head.first_user.is_some()
        })?
        .first_user
        .map(|(_, message)| message)
    } else {
        None
    };
    Ok(window.history(start > 0, first))
}

/// JavaScript's `text.replace(/^\s*\n/, "").trimEnd()`.
pub(crate) fn trim_blank_lines(text: &str) -> &str {
    let lead = text.len() - text.trim_start().len();
    let start = text[..lead].rfind('\n').map_or(0, |at| at + 1);
    text[start..].trim_end()
}

/// The end of `<tag …>…</tag>` at the start of `text`.
pub(crate) fn block(text: &str, tag: &str) -> Option<usize> {
    let rest = text.strip_prefix('<')?.strip_prefix(tag)?;
    let open = match rest.chars().next()? {
        '>' => 1,
        next if next.is_whitespace() => rest.find('>')? + 1,
        _ => return None,
    };
    let close = format!("</{tag}>");
    let end = rest[open..].find(&close)? + open + close.len();
    Some(text.len() - rest.len() + end)
}

/// The first line of a request as a title, at most 100 characters.
pub(crate) fn title_line(request: &str) -> Option<String> {
    let request = unwrap_wake(request);
    let line = request.trim().split('\n').next().unwrap_or_default();
    // At most 100 UTF-16 units, as JavaScript counts, without cutting a character apart.
    let mut units = 0;
    let prefix: String = line
        .graphemes(true)
        .take_while(|grapheme| {
            units += grapheme.encode_utf16().count();
            units <= 100
        })
        .collect();
    Some(prefix.trim().to_owned()).filter(|title| !title.is_empty())
}

/// Agent-started sessions wrap the prompt in a `<wake reason=…>` envelope.
fn unwrap_wake(text: &str) -> String {
    let trimmed = text.trim_start();
    let Some(rest) = trimmed.strip_prefix("<wake") else {
        return text.to_owned();
    };
    if !rest.starts_with(|c: char| c == '>' || c.is_whitespace()) {
        return text.to_owned();
    }
    let Some(open) = rest.find('>') else {
        return text.to_owned();
    };
    let body = &rest[open + 1..];
    match body.find("</wake>") {
        Some(end) => format!("{}{}", &body[..end], &body[end + "</wake>".len()..]),
        None => body.to_owned(),
    }
}
