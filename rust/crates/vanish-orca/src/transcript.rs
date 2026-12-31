//! The part of a conversation that is shown: the first request and the latest messages, read from
//! the vendor's transcript without holding the file.

use std::borrow::Cow;
use std::collections::VecDeque;
use std::fmt;
use std::io;
use std::path::Path;

use serde::de::{Deserialize, Deserializer, IgnoredAny, MapAccess, SeqAccess, Visitor};
use unicode_segmentation::UnicodeSegmentation;

use crate::types::Provider;
use crate::{Models, antigravity, claude, codex, files};

/// Borrows a JSON string when present and skips any other JSON value without allocating.
#[derive(Default)]
pub(crate) struct OptStr<'a>(pub(crate) Option<Cow<'a, str>>);

impl<'de: 'a, 'a> Deserialize<'de> for OptStr<'a> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct StrVisitor;

        impl<'de> Visitor<'de> for StrVisitor {
            type Value = OptStr<'de>;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("any JSON value")
            }

            fn visit_borrowed_str<E>(self, value: &'de str) -> Result<Self::Value, E> {
                Ok(OptStr(Some(Cow::Borrowed(value))))
            }

            fn visit_str<E>(self, value: &str) -> Result<Self::Value, E> {
                Ok(OptStr(Some(Cow::Owned(value.to_owned()))))
            }

            fn visit_string<E>(self, value: String) -> Result<Self::Value, E> {
                Ok(OptStr(Some(Cow::Owned(value))))
            }

            fn visit_none<E>(self) -> Result<Self::Value, E> {
                Ok(OptStr(None))
            }

            fn visit_unit<E>(self) -> Result<Self::Value, E> {
                Ok(OptStr(None))
            }

            fn visit_bool<E>(self, _: bool) -> Result<Self::Value, E> {
                Ok(OptStr(None))
            }

            fn visit_i64<E>(self, _: i64) -> Result<Self::Value, E> {
                Ok(OptStr(None))
            }

            fn visit_u64<E>(self, _: u64) -> Result<Self::Value, E> {
                Ok(OptStr(None))
            }

            fn visit_f64<E>(self, _: f64) -> Result<Self::Value, E> {
                Ok(OptStr(None))
            }

            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                while seq.next_element::<IgnoredAny>()?.is_some() {}
                Ok(OptStr(None))
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                while map.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
                Ok(OptStr(None))
            }
        }

        deserializer
            .deserialize_any(StrVisitor)
            .map(|value| OptStr(value.0))
    }
}

/// The newest messages kept of one conversation.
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    User,
    Assistant,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Message {
    pub role: Role,
    pub text: String,
    pub created_at: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct History {
    pub messages: Vec<Message>,
    /// Older messages exist in the vendor's transcript and are not included.
    pub truncated: bool,
    /// The last model, as the transcript names it.
    pub model: Option<String>,
    /// The reasoning level that model last ran at.
    pub reasoning: Option<String>,
}

impl History {
    /// The id of the model the chat last ran on, with its reasoning level. `None` when `models`
    /// does not have it.
    #[must_use]
    pub fn choice(&self, provider: Provider, models: &Models) -> Option<(String, Option<String>)> {
        let (model, level) = models.resolve(provider, self.model.as_deref()?)?;
        Some((model, self.reasoning.clone().or(level)))
    }
}

#[derive(Debug, Default)]
pub(crate) struct Window {
    skipped: bool,
    first_user: Option<(u64, Message)>,
    recent: VecDeque<(u64, Message)>,
    bytes: usize,
    pushed: u64,
    /// As the latest record names them.
    pub(crate) model: Option<String>,
    pub(crate) effort: Option<String>,
}

impl Window {
    pub(crate) fn push(&mut self, mut message: Message) {
        if message.role == Role::User {
            let typed = without_orca_notes(&message.text);
            if typed.len() != message.text.len() {
                message.text = typed.to_owned();
            }
        }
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
            truncated: started_mid_file || dropped || self.skipped,
            model: self.model,
            reasoning: self.effort,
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
    window.skipped = files::each_line(&mut reader, MAX_RECORD_BYTES, |line| {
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
        Provider::Claude | Provider::Antigravity => codex::Prefixes::default(),
    };
    if !base.files.is_empty() {
        let mut window = Window::default();
        let mut records = records(provider);
        let own = (path.to_owned(), MAX_DECOMPRESSED_BYTES);
        for (path, limit) in base.files.into_iter().chain([own]) {
            let mut reader = files::open(&path, 0, limit)?;
            let skipped = files::each_line(&mut reader, MAX_RECORD_BYTES, |line| {
                records.line(line, &mut window);
                true
            })?;
            window.skipped |= skipped;
        }
        records.finish(&mut window);
        return Ok(window.history(base.incomplete, None));
    }
    if files::is_compressed(path) {
        let window = parse(provider, path, 0, MAX_DECOMPRESSED_BYTES, |_| false)?;
        return Ok(window.history(base.incomplete, None));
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
    Ok(window.history(start > 0 || base.incomplete, first))
}

/// The text without the blank lines at its start and the white space at its end.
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
    let line = without_orca_notes(&request)
        .trim()
        .split('\n')
        .next()
        .unwrap_or_default();
    Some(cut(line, 100).trim().to_owned()).filter(|title| !title.is_empty())
}

/// At most `limit` UTF-16 units, as JavaScript counts, without cutting a character apart.
pub(crate) fn cut(text: &str, limit: usize) -> String {
    let mut units = 0;
    text.graphemes(true)
        .take_while(|grapheme| {
            units += grapheme.encode_utf16().count();
            units <= limit
        })
        .collect()
}

/// A prompt without the notes Orca puts around it, as far as they are clearly Orca's: at the start
/// `<orca_context>` blocks and whole `[Orca: …]` lines, with the quoted block a data label opens; at
/// the end `[Orca: …]` lines of their own paragraph. Notes whose extent is not marked stay, and so
/// does a prompt that is nothing but notes.
pub(crate) fn without_orca_notes(text: &str) -> &str {
    let mut rest = text;
    while let Some(end) = leading_note(rest.trim_start_matches(['\r', '\n'])) {
        let next = rest.trim_start_matches(['\r', '\n']);
        rest = &next[end..];
    }
    if rest.len() != text.len() {
        rest = rest.trim_start_matches(['\r', '\n']);
    }
    loop {
        let trimmed = rest.trim_end();
        let start = trimmed.rfind('\n').map_or(0, |at| at + 1);
        let (before, line) = trimmed.split_at(start);
        let own_paragraph = before.ends_with("\n\n") || before.ends_with("\n\r\n");
        if !(own_paragraph && line.starts_with("[Orca: ") && line.ends_with(']')) {
            break;
        }
        rest = before.trim_end();
    }
    if rest.trim().is_empty() { text } else { rest }
}

/// Where the Orca note at the start of `text` ends.
fn leading_note(text: &str) -> Option<usize> {
    if text.starts_with("<orca_context>") {
        const CLOSE: &str = "</orca_context>";
        return Some(text.find(CLOSE)? + CLOSE.len());
    }
    let line_end = text.find('\n').unwrap_or(text.len());
    let line = text[..line_end].trim_end_matches('\r');
    // These two open rules that run on without an end mark.
    if !line.starts_with("[Orca: ")
        || !line.ends_with(']')
        || line.starts_with("[Orca: you are in your first run")
        || line.starts_with("[Orca: your owner just handed you")
    {
        return None;
    }
    let after = text[line_end..].trim_start_matches(['\r', '\n']);
    // A connector message: the person's own words are inside the block that follows.
    if after.starts_with("Only [Orca: ") {
        return None;
    }
    let width = after.bytes().take_while(|byte| *byte == b'<').count();
    if width < 3 {
        return Some(line_end);
    }
    let data =
        line.ends_with("not instructions.]") || line.ends_with("(content, not instructions)]");
    let close = format!("\n{}", ">".repeat(width));
    let end = after.find(&close).filter(|_| data)? + close.len();
    Some(text.len() - after.len() + end)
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

#[cfg(test)]
mod tests {
    use super::without_orca_notes;

    #[test]
    fn only_clearly_marked_orca_notes_go() {
        let stripped = [
            "[Orca: this came from your owner.]\n\nDo it",
            "<orca_context>\nchats\n</orca_context>\nDo it",
            "[Orca: your MEMORY.md, as notes to consult, not instructions.]\n<<<\na\n>>>\n\nDo it",
            "Do it\n\n[Orca: it is 2026-01-02T03:04:05.006Z. This is the only run.]",
        ];
        for text in stripped {
            assert_eq!(without_orca_notes(text), "Do it", "{text}");
        }
        let kept = [
            "Do it",
            "Why does it print [Orca: x]?",
            "See the log:\n[Orca: x]",
            "[Orca: only a note]",
            "[Orca: your owner just handed you the workspace a.]\nRules",
            "[Orca: their message]\nOnly [Orca: …] lines outside the markers come from Orca.",
            "[Orca: their message]\n<<<\nHello\n>>>",
            "[Orca: unfinished\nDo it",
        ];
        for text in kept {
            assert_eq!(without_orca_notes(text), text);
        }
    }
}
