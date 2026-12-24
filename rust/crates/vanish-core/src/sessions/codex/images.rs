//! Embeds for the images a turn generated, appended to its answer (`generatedImageMarkdown.ts`).
//! It reads only as much Markdown as that needs: fences and raw blocks left open, and images
//! the answer already shows.

use std::sync::LazyLock;

use regex::Regex;

static IMAGE: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"!\[[^\]]*\]\(\s*(?:<([^>\n]*)>|([^\s)]+))").ok());

fn is_windows_path(path: &str) -> bool {
    let bytes = path.as_bytes();
    bytes.first().is_some_and(u8::is_ascii_alphabetic)
        && bytes.get(1) == Some(&b':')
        && matches!(bytes.get(2), Some(b'/' | b'\\'))
}

/// One spelling for a path however an embed wrote it.
fn path_key(path: &str) -> String {
    let path = path.strip_prefix("file:").unwrap_or(path);
    let mut decoded = Vec::with_capacity(path.len());
    let mut rest = path.as_bytes();
    while let Some((&byte, tail)) = rest.split_first() {
        let hex = (byte == b'%')
            .then(|| tail.get(..2))
            .flatten()
            .and_then(|pair| std::str::from_utf8(pair).ok())
            .and_then(|pair| u8::from_str_radix(pair, 16).ok());
        match hex {
            Some(value) => {
                decoded.push(value);
                rest = &tail[2..];
            }
            None => {
                decoded.push(byte);
                rest = tail;
            }
        }
    }
    let text = String::from_utf8_lossy(&decoded).replace('\\', "/");
    if is_windows_path(&text) || text.starts_with("//") {
        text.to_lowercase()
    } else {
        text
    }
}

fn embed(path: &str) -> String {
    // Forward slashes read the same in every client parser; UNC paths also need `file:` to
    // differ from protocol-relative web URLs.
    let destination = if is_windows_path(path) {
        path.replace('\\', "/")
    } else if path.starts_with("\\\\") {
        format!("file:{}", path.replace('\\', "/"))
    } else {
        path.to_owned()
    };
    let mut escaped = String::with_capacity(destination.len());
    for c in destination.chars() {
        match c {
            '%' => escaped.push_str("%25"),
            '?' => escaped.push_str("%3F"),
            '#' => escaped.push_str("%23"),
            '&' => escaped.push_str("%26"),
            '\\' => escaped.push_str("%5C"),
            '\r' => escaped.push_str("%0D"),
            '\n' => escaped.push_str("%0A"),
            '<' | '>' => {
                escaped.push('\\');
                escaped.push(c);
            }
            c => escaped.push(c),
        }
    }
    format!("![](<{escaped}>)")
}

/// The fence character and length a line opens with.
fn fence(line: &str) -> Option<(char, usize)> {
    let indent = line.len() - line.trim_start_matches(' ').len();
    let rest = line.trim_start_matches(' ');
    let mark = rest
        .chars()
        .next()
        .filter(|mark| matches!(mark, '`' | '~'))?;
    let length = rest.chars().take_while(|c| *c == mark).count();
    (indent <= 3 && length >= 3).then_some((mark, length))
}

/// What would close the block the text leaves open, which would swallow appended embeds.
fn open_block_end(text: &str) -> Option<String> {
    let mut open: Option<(char, usize)> = None;
    let mut html: Option<&str> = None;
    for line in text.lines() {
        if let Some((mark, length)) = open {
            let closes = fence(line).is_some_and(|(found, size)| {
                found == mark && size >= length && line.trim().chars().all(|c| c == mark)
            });
            if closes {
                open = None;
            }
            continue;
        }
        let lower = line.to_ascii_lowercase();
        if let Some(end) = html {
            if lower.contains(end) {
                html = None;
            }
            continue;
        }
        if let Some(found) = fence(line) {
            open = Some(found);
            continue;
        }
        let start = lower.trim_start_matches(' ');
        if lower.len() - start.len() > 3 {
            continue;
        }
        for (opening, closing) in [
            ("<script", "</script>"),
            ("<pre", "</pre>"),
            ("<style", "</style>"),
            ("<textarea", "</textarea>"),
            ("<!--", "-->"),
        ] {
            if start.starts_with(opening) && !start[opening.len()..].contains(closing) {
                html = Some(closing);
            }
        }
    }
    match (open, html) {
        (Some((mark, length)), _) => Some(std::iter::repeat_n(mark, length).collect()),
        (None, Some(end)) => Some(end.to_owned()),
        (None, None) => None,
    }
}

/// `text` with an embed for each saved image it does not already show.
pub(super) fn append_embeds<'a>(text: &str, paths: impl Iterator<Item = &'a str>) -> String {
    let shown: Vec<String> = IMAGE
        .as_ref()
        .into_iter()
        .flat_map(|image| image.captures_iter(text))
        .filter_map(|found| found.get(1).or_else(|| found.get(2)))
        .map(|source| path_key(source.as_str()))
        .collect();
    let mut missing: Vec<(String, &str)> = Vec::new();
    for path in paths {
        let key = path_key(path);
        if !shown.contains(&key) && !missing.iter().any(|(known, _)| *known == key) {
            missing.push((key, path));
        }
    }
    if missing.is_empty() {
        return text.to_owned();
    }
    let mut result = text.to_owned();
    if let Some(end) = open_block_end(text) {
        if !result.ends_with(['\r', '\n']) {
            result.push('\n');
        }
        result.push_str(&end);
    }
    for (_, path) in missing {
        if !result.is_empty() {
            result.push_str("\n\n");
        }
        result.push_str(&embed(path));
    }
    result
}
