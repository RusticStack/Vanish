//! Which links of a message are files, and where in them they point.

use nsh_core::prelude::*;
use vanish_client::chat::{Chip, Mentions};

use super::rows::shared;
use super::{chips, notes};

/// A file a link or a code span names.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct ChatFileLink {
    /// As written, without the place.
    pub path: SharedString,
    pub line: Option<u32>,
    pub end_line: Option<u32>,
    pub column: Option<u32>,
}

/// A chat that a link names.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct ChatLinked {
    /// Another server than the chat's.
    pub server: Option<SharedString>,
    pub thread: SharedString,
}

/// Links of messages.
#[module]
pub struct ChatLinks;

#[module]
impl ChatLinks {
    /// The file a link's address names, or null when it leads elsewhere.
    pub fn file_link(url: String) -> Option<ChatFileLink> {
        file_link(&url)
    }
}

/// The text as the text view reads it: its files, contexts and names marked for chips, its alerts
/// with titles. None when there is nothing to change.
pub(super) fn marked(text: &str, names: &Mentions) -> Option<String> {
    let rewritten = notes::rewritten(text);
    chips::marked(rewritten.as_deref().unwrap_or(text), names).or(rewritten)
}

/// The text as it is read, with its chips.
pub(super) fn with_chips(text: &str, names: &Mentions) -> (String, Vec<Chip>) {
    let rewritten = notes::rewritten(text);
    chips::with_chips(rewritten.as_deref().unwrap_or(text), names)
}

pub(super) fn file_link(url: &str) -> Option<ChatFileLink> {
    let url = url.trim();
    // A file in the agent's folder, as ChatGPT names it.
    let url = url.strip_prefix("sandbox:").unwrap_or(url);
    let local = url.strip_prefix("file://").map(|path| {
        // `file:///C:/a` is `C:/a`, `file:///a` is `/a`.
        let drive = path.strip_prefix('/').filter(|rest| has_drive(rest));
        drive.unwrap_or(path)
    });
    if local.is_none() && !has_drive(url) && has_scheme(url)
        || url.starts_with(['#', '?'])
        || url.starts_with("//")
    {
        return None;
    }
    let text = decoded(local.unwrap_or(url));
    let (path, place) = split_place(&text);
    if path.is_empty() || path.contains(['\n', '\r']) {
        return None;
    }
    Some(ChatFileLink {
        path: shared(path),
        ..place
    })
}

impl ChatFileLink {
    /// The address that names this place again.
    pub(super) fn address(&self) -> String {
        match (self.line, self.end_line) {
            (Some(line), Some(end)) => format!("{}:{line}-{end}", self.path),
            (Some(line), None) => format!("{}:{line}", self.path),
            (None, _) => self.path.to_string(),
        }
    }
}

/// The environment and the id of the chat that a link names, as agents write them:
/// `vanish-thread://v2/environment/thread`. Older ones name no environment.
pub(super) fn thread(url: &str) -> Option<(Option<String>, String)> {
    let (scheme, rest) = url.split_once("://")?;
    if scheme != "vanish-thread" {
        return None;
    }
    let (version, path) = rest.split_once('/')?;
    let (environment, thread) = match version {
        "v1" => (None, path),
        "v2" => {
            let (environment, thread) = path.split_once('/')?;
            (Some(decoded(environment)), thread)
        }
        _ => return None,
    };
    let whole = !thread.is_empty() && !thread.contains('/');
    whole.then(|| (environment, decoded(thread)))
}

pub(super) fn has_drive(text: &str) -> bool {
    let bytes = text.as_bytes();
    bytes.len() > 2
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && matches!(bytes[2], b'/' | b'\\')
}

fn has_scheme(text: &str) -> bool {
    let Some((scheme, rest)) = text.split_once(':') else {
        return false;
    };
    // `main.rs:12` is a line, not a scheme.
    let line = rest.starts_with(|c: char| c.is_ascii_digit());
    let word = |c: char| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.');
    !line && !scheme.is_empty() && scheme.chars().all(word)
}

pub(super) fn decoded(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let hex = bytes.get(at + 1..at + 3).filter(|_| bytes[at] == b'%');
        let byte = hex.and_then(|hex| u8::from_str_radix(std::str::from_utf8(hex).ok()?, 16).ok());
        out.push(byte.unwrap_or(bytes[at]));
        at += if byte.is_some() { 3 } else { 1 };
    }
    String::from_utf8(out).unwrap_or_else(|_| text.to_owned())
}

/// Takes `:12`, `:12:4`, `:12-20`, `#L12`, `#L12-L20` and `#L12C4` off the end.
fn split_place(text: &str) -> (&str, ChatFileLink) {
    let number = |text: &str| text.parse::<u32>().ok().filter(|number| *number > 0);
    if let Some((path, place)) = text.rsplit_once('#') {
        let place = place.strip_prefix(['L', 'l']).unwrap_or_default();
        let (start, end) = place
            .split_once('-')
            .map_or((place, None), |(start, end)| (start, Some(end)));
        let (line, column) = start
            .split_once(['C', 'c'])
            .map_or((start, None), |(line, column)| (line, number(column)));
        let end = end.map(|end| end.trim_start_matches(['L', 'l']));
        let end = end.map(|end| end.split(['C', 'c']).next().unwrap_or(end));
        if let Some(line) = number(line) {
            let place = ChatFileLink {
                line: Some(line),
                end_line: end.and_then(number),
                column,
                ..ChatFileLink::default()
            };
            return (path, place);
        }
        return (text, ChatFileLink::default());
    }
    let last = |text: &str| -> Option<(usize, u32, Option<u32>)> {
        let at = text.rfind(':')?;
        let (start, end) = text[at + 1..]
            .split_once('-')
            .map_or((&text[at + 1..], None), |(a, b)| (a, Some(b)));
        let end = match end {
            Some(end) => Some(number(end)?),
            None => None,
        };
        Some((at, number(start)?, end))
    };
    let Some((at, first, end)) = last(text) else {
        return (text, ChatFileLink::default());
    };
    if end.is_none()
        && let Some((before, line, None)) = last(&text[..at])
    {
        let place = ChatFileLink {
            line: Some(line),
            column: Some(first),
            ..ChatFileLink::default()
        };
        return (&text[..before], place);
    }
    let place = ChatFileLink {
        line: Some(first),
        end_line: end,
        ..ChatFileLink::default()
    };
    (&text[..at], place)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_link_to_a_file_gives_its_place() {
        type Place = (Option<u32>, Option<u32>, Option<u32>);
        let cases: &[(&str, &str, Place)] = &[
            ("src/main.rs", "src/main.rs", (None, None, None)),
            ("src/main.rs:12", "src/main.rs", (Some(12), None, None)),
            ("src/main.rs:12:4", "src/main.rs", (Some(12), None, Some(4))),
            (
                "src/main.rs:12-20",
                "src/main.rs",
                (Some(12), Some(20), None),
            ),
            (
                "src/main.rs#L12-L20",
                "src/main.rs",
                (Some(12), Some(20), None),
            ),
            (
                "src/main.rs#L12C4",
                "src/main.rs",
                (Some(12), None, Some(4)),
            ),
            ("C:\\a\\b.ts:3", "C:\\a\\b.ts", (Some(3), None, None)),
            ("file:///C:/a%20b.ts", "C:/a b.ts", (None, None, None)),
            ("file:///home/a.ts#L3", "/home/a.ts", (Some(3), None, None)),
            ("notes/c#/a.cs", "notes/c#/a.cs", (None, None, None)),
            ("main.rs:7", "main.rs", (Some(7), None, None)),
            ("sandbox:/tmp/out.csv", "/tmp/out.csv", (None, None, None)),
        ];
        for (url, path, place) in cases {
            let link = file_link(url).unwrap_or_default();
            assert_eq!(
                (link.path.as_str(), (link.line, link.end_line, link.column)),
                (*path, *place),
                "{url}"
            );
        }
        for url in [
            "https://a.b/c.rs:3",
            "mailto:a@b.c",
            "#part",
            "//host/a",
            "",
        ] {
            assert_eq!(file_link(url), None, "{url}");
        }
    }
}
