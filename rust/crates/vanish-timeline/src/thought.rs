//! The one line a running thought shows: its latest heading, or its first sentence, without
//! Markdown.

use crate::re::Matches as _;

const MAX_PREFIX: usize = 1024;

re!(
    LINK,
    r"!?\[([^\]]*)(?:$|\](\((?:\\.|[^\\()]|\((?:\\.|[^\\()])*\))*\))?)"
);
re!(BLOCK_MARKER, r"(?m)^[ \t]*(?:#{1,6}|[-*+]|[0-9]+\.)[ \t]+");
re!(LEADING_HEADING, r"^\s*\*\*([^*\r\n]+)\*\*[ \t]*\r?(?:\n|$)");
re!(HEADING_LINE, r"^ {0,3}\*\*([^*\r\n]+)\*\*[ \t]*\r?$");
re!(
    FENCE_LINE,
    r"^( {0,3}(?:(?:[-+*]|[0-9]{1,9}[.)])[ \t]{1,4})+)? {0,3}(`{3,}|~{3,})"
);
re!(BLANK_LINE, r"\n[ \t]*\n");
re!(SENTENCE_HINT, r"[.?!][^\s\p{L}\p{N}.?!]*\s|[。！？]");
re!(PUNCTUATION, r"^[\p{P}\p{S}]$");

/// The ranges of code spans: a run of backticks up to the next run of the
/// same length.
fn code_spans(text: &str) -> Vec<(usize, usize)> {
    let bytes = text.as_bytes();
    let mut runs = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] == b'`' {
            let start = at;
            while at < bytes.len() && bytes[at] == b'`' {
                at += 1;
            }
            runs.push((start, at - start));
        } else {
            at += 1;
        }
    }
    let mut spans = Vec::new();
    let mut index = 0;
    while index < runs.len() {
        let (start, length) = runs[index];
        match runs[index + 1..].iter().position(|run| run.1 == length) {
            Some(offset) => {
                let close = index + 1 + offset;
                spans.push((start, runs[close].0 + length));
                index = close + 1;
            }
            None => index += 1,
        }
    }
    spans
}

fn blank(c: Option<char>) -> bool {
    c.is_none_or(char::is_whitespace)
}

fn punctuation(c: Option<char>) -> bool {
    c.is_some_and(|c| PUNCTUATION.hits(c.encode_utf8(&mut [0; 4])))
}

fn separator(c: Option<char>) -> bool {
    matches!(c, Some('/' | '\\'))
}

struct Opener {
    index: usize,
    end: usize,
    certain: bool,
    path: bool,
    unclosed: bool,
}

#[derive(Default)]
struct Paragraph {
    openers: Vec<Opener>,
    path_pairs: Vec<usize>,
    path_runs: Vec<usize>,
}

impl Paragraph {
    /// A thought is read while it streams, so bold that has not closed yet is
    /// still bold.
    fn end(&mut self, removed: &mut std::collections::BTreeSet<usize>) {
        removed.extend(
            self.openers
                .iter()
                .filter(|opener| opener.unclosed)
                .map(|opener| opener.index),
        );
        if self
            .path_runs
            .iter()
            .all(|index| removed.contains(index) || self.path_pairs.contains(index))
        {
            removed.extend(self.path_pairs.iter().copied());
        }
        self.openers.clear();
        self.path_pairs.clear();
        self.path_runs.clear();
    }
}

/// Removes the `**` pairs Markdown reads as bold and keeps code spans,
/// exponents (`2**3`) and globstars (`src/**`).
fn strip_bold(text: &str) -> String {
    if !text.contains("**") {
        return text.to_owned();
    }
    let spans = code_spans(text);
    let mut span = 0;
    let mut removed = std::collections::BTreeSet::new();
    let mut paragraph = Paragraph::default();
    let mut scanned = 0;
    let bytes = text.as_bytes();
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] != b'*' {
            at += 1;
            continue;
        }
        let index = at;
        while at < bytes.len() && bytes[at] == b'*' {
            at += 1;
        }
        let end = at;
        if !(2..=3).contains(&(end - index)) {
            continue;
        }
        while span < spans.len() && spans[span].1 <= index {
            span += 1;
        }
        if span < spans.len() && index > spans[span].0 {
            continue;
        }
        if BLANK_LINE.hits(&text[scanned..index]) {
            paragraph.end(&mut removed);
        }
        scanned = end;
        let prev = text[..index].chars().next_back();
        let next = text[end..].chars().next();
        if separator(prev) || separator(next) {
            paragraph.path_runs.push(index);
        }
        // A backslash escapes the asterisk after it.
        if prev == Some('\\') || prev == Some('/') && separator(next) {
            continue;
        }
        let left = !blank(next) && (!punctuation(next) || blank(prev) || punctuation(prev));
        let right = !blank(prev) && (!punctuation(prev) || blank(next) || punctuation(next));
        if right && let Some(opener) = paragraph.openers.last() {
            let inner = &text[opener.end..index];
            let certain = opener.certain || !left && prev != Some('/');
            let around_path = opener.path && prev == Some('/') && !inner.contains('*');
            if certain || !inner.contains(char::is_whitespace) || around_path {
                if !certain && around_path {
                    paragraph.path_pairs.extend([opener.index, index]);
                } else {
                    removed.extend([opener.index, index]);
                }
                paragraph.openers.pop();
                continue;
            }
        }
        if !left {
            continue;
        }
        paragraph.openers.push(Opener {
            index,
            end,
            // After a closing bracket it is an exponent: `(a+b)**2`.
            certain: !right && !separator(next) && !matches!(prev, Some(')' | ']' | '}')),
            path: !right && separator(next),
            unclosed: blank(prev) && next.is_some_and(|c| c.is_alphanumeric() || c == '`'),
        });
    }
    paragraph.end(&mut removed);
    let mut stripped = String::with_capacity(text.len());
    let mut from = 0;
    for index in removed {
        stripped.push_str(&text[from..index]);
        from = index + 2;
    }
    stripped.push_str(&text[from..]);
    stripped
}

/// Removes link syntax, keeping the label, and list and heading markers.
fn unlinked(markdown: &str) -> std::borrow::Cow<'_, str> {
    use std::borrow::Cow;
    let has_link = markdown.contains('[');
    let has_marker = markdown.split('\n').any(|line| {
        let trimmed = line.trim_start_matches([' ', '\t']);
        matches!(
            trimmed.as_bytes().first(),
            Some(b'#' | b'-' | b'*' | b'+' | b'0'..=b'9')
        )
    });
    if !has_link && !has_marker {
        return Cow::Borrowed(markdown);
    }
    let Some((link, marker)) = LINK.as_ref().zip(BLOCK_MARKER.as_ref()) else {
        return Cow::Borrowed(markdown);
    };
    let text = if has_link {
        link.replace_all(markdown, |found: &regex::Captures<'_>| {
            match found.get(2) {
                Some(_) => found.get(1),
                None => found.get(0),
            }
            .map(|m| m.as_str().to_owned())
            .unwrap_or_default()
        })
    } else {
        Cow::Borrowed(markdown)
    };
    if !has_marker {
        return text;
    }
    Cow::Owned(marker.replace_all(&text, "").into_owned())
}

fn word(c: Option<char>) -> bool {
    c.is_some_and(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// `*italic*` without its markers.
fn strip_star_italic(text: &str) -> std::borrow::Cow<'_, str> {
    if !text.contains('*') {
        return std::borrow::Cow::Borrowed(text);
    }
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    while at < chars.len() {
        let c = chars[at];
        let opens = c == '*'
            && at
                .checked_sub(1)
                .is_none_or(|i| !word(Some(chars[i])) && chars[i] != '*')
            && chars.get(at + 1).is_some_and(|c| !c.is_whitespace());
        if opens {
            let close = chars[at + 1..]
                .iter()
                .position(|c| matches!(c, '*' | '\n'))
                .map(|offset| at + 1 + offset)
                .filter(|&close| {
                    chars[close] == '*'
                        && close > at + 1
                        && !chars[close - 1].is_whitespace()
                        && !chars
                            .get(close + 1)
                            .is_some_and(|&c| word(Some(c)) || c == '*')
                });
            if let Some(close) = close {
                out.extend(&chars[at + 1..close]);
                at = close + 1;
                continue;
            }
        }
        out.push(c);
        at += 1;
    }
    std::borrow::Cow::Owned(out)
}

/// `_italic_` without its markers; underscores inside words stay.
fn strip_underscore_italic(text: &str) -> std::borrow::Cow<'_, str> {
    if !text.contains('_') {
        return std::borrow::Cow::Borrowed(text);
    }
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    while at < chars.len() {
        let c = chars[at];
        let opens = c == '_'
            && at.checked_sub(1).is_none_or(|i| !word(Some(chars[i])))
            && chars
                .get(at + 1)
                .is_some_and(|c| !c.is_whitespace() && *c != '_');
        if opens {
            let mut close = at + 1;
            let found = loop {
                let Some(&next) = chars.get(close) else {
                    break None;
                };
                if next == '\n' {
                    break None;
                }
                if next == '_' {
                    let inside_word =
                        word(Some(chars[close - 1])) && word(chars.get(close + 1).copied());
                    if inside_word {
                        close += 1;
                        continue;
                    }
                    let closes = !chars[close - 1].is_whitespace()
                        && chars[close - 1] != '_'
                        && !word(chars.get(close + 1).copied());
                    break closes.then_some(close);
                }
                close += 1;
            };
            if let Some(close) = found {
                out.extend(&chars[at + 1..close]);
                at = close + 1;
                continue;
            }
        }
        out.push(c);
        at += 1;
    }
    std::borrow::Cow::Owned(out)
}

fn plain(unlinked: &str) -> String {
    let bold_stripped = if unlinked.contains("**") {
        std::borrow::Cow::Owned(strip_bold(unlinked))
    } else {
        std::borrow::Cow::Borrowed(unlinked)
    };
    let clean_marks = if bold_stripped.contains('`') || bold_stripped.contains("~~") {
        std::borrow::Cow::Owned(bold_stripped.replace('`', "").replace("~~", ""))
    } else {
        bold_stripped
    };
    let star = strip_star_italic(&clean_marks);
    let text = strip_underscore_italic(&star);
    let mut out = String::with_capacity(text.len());
    let mut space = false;
    for c in text.chars() {
        if c.is_whitespace() {
            space = true;
            continue;
        }
        if space {
            out.push(' ');
            space = false;
        }
        out.push(c);
    }
    if space {
        out.push(' ');
    }
    out
}

fn first_sentence(text: &str) -> Option<&str> {
    let mut chars = text.char_indices().peekable();
    while let Some((at, c)) = chars.next() {
        let wide = matches!(c, '。' | '！' | '？');
        if !wide && !matches!(c, '.' | '?' | '!') {
            continue;
        }
        let mut end = at + c.len_utf8();
        let mut rest = chars.clone();
        if let Some(&(next_at, next)) = rest.peek() {
            let closing = matches!(next, '"' | '\'' | '”' | '’' | ')')
                || wide && matches!(next, '）' | '」' | '』');
            if closing {
                let after = next_at + next.len_utf8();
                rest.next();
                if wide || rest.peek().is_some_and(|(_, c)| c.is_whitespace()) {
                    end = after;
                    return Some(&text[..end]);
                }
                continue;
            }
        }
        if wide || rest.peek().is_some_and(|(_, c)| c.is_whitespace()) {
            return Some(&text[..end]);
        }
    }
    None
}

/// The newest completed `**Heading**` outside code fences, for providers that
/// join every section of a thought into one item.
fn latest_heading(markdown: &str) -> Option<&str> {
    let mut heading = LEADING_HEADING
        .as_ref()?
        .captures(markdown)?
        .get(1)?
        .as_str();
    let fence_line = FENCE_LINE.as_ref()?;
    let heading_line = HEADING_LINE.as_ref()?;
    let mut fence: Option<(&str, usize)> = None;
    // The last unterminated line may still be streaming.
    let mut lines = markdown.split('\n').peekable();
    while let Some(line) = lines.next() {
        if lines.peek().is_none() {
            break;
        }
        // A list item's fence ends when a nonblank line leaves the item.
        if let Some((_, indent)) = fence
            && indent > 0
            && !line
                .get(..indent.min(line.len()))
                .unwrap_or(line)
                .trim()
                .is_empty()
        {
            fence = None;
        }
        let content = line
            .get(fence.map_or(0, |f| f.1).min(line.len())..)
            .unwrap_or(line);
        let may_fence = content.contains('`') || content.contains('~');
        if may_fence && let Some(found) = fence_line.captures(content) {
            let marker = found.get(2).map_or("", |m| m.as_str());
            let indent = found.get(1).map_or(0, |m| m.len());
            let info = &content[found.get(0).map_or(0, |m| m.end())..];
            match fence {
                None => {
                    if marker.starts_with('~') || !info.contains('`') {
                        fence = Some((marker, indent));
                    }
                }
                Some((open, _)) => {
                    if indent == 0 && marker.starts_with(open) && info.trim().is_empty() {
                        fence = None;
                    }
                }
            }
        } else if fence.is_none()
            && line.contains("**")
            && let Some(found) = heading_line.captures(line).and_then(|c| c.get(1))
        {
            heading = found.as_str();
        }
    }
    Some(heading)
}

fn is_plain_sentence(sentence: &str) -> bool {
    if matches!(
        sentence.as_bytes().first(),
        Some(b'#' | b'-' | b'*' | b'+' | b'0'..=b'9')
    ) {
        return false;
    }
    let mut prev_space = false;
    for c in sentence.chars() {
        if matches!(c, '*' | '_' | '`' | '~' | '[') {
            return false;
        }
        if c.is_whitespace() {
            if c != ' ' || prev_space {
                return false;
            }
            prev_space = true;
        } else {
            prev_space = false;
        }
    }
    true
}

pub(crate) fn live_thought_line(detail: &str) -> String {
    if let Some(heading) = latest_heading(detail) {
        return plain(&unlinked(heading)).trim().to_owned();
    }
    // Plain leading prose avoids scanning the entire growing thought buffer.
    let trimmed = detail.trim_start();
    if let Some(sentence) = first_sentence(trimmed)
        && is_plain_sentence(sentence)
    {
        return sentence.to_owned();
    }
    // A streaming thought grows without bound, so read doubling prefixes that
    // end at a blank line until one shows the first sentence.
    if let Some(blank_line) = BLANK_LINE.as_ref() {
        let mut from = 0;
        while let Some(found) = blank_line.find_at(detail, from) {
            let end = found.end();
            if end > MAX_PREFIX || end * 2 >= detail.len() {
                break;
            }
            let prefix = &detail[..end];
            from = (end * 2).min(detail.len());
            while !detail.is_char_boundary(from) {
                from += 1;
            }
            if !SENTENCE_HINT.hits(prefix) {
                continue;
            }
            let text = unlinked(prefix);
            if text.contains('[') {
                continue;
            }
            // Code spans only decide which `**` are kept.
            if text.contains("**") {
                let mut outside = text.clone().into_owned();
                for (start, end) in code_spans(&text).into_iter().rev() {
                    outside.replace_range(start..end, "");
                }
                if outside.contains('`') {
                    continue;
                }
            }
            if let Some(sentence) = first_sentence(plain(&text).trim_start()) {
                return sentence.to_owned();
            }
        }
    }
    let text = plain(&unlinked(detail));
    let text = text.trim();
    first_sentence(text).unwrap_or(text).to_owned()
}

#[cfg(test)]
mod tests {
    use super::live_thought_line;

    #[test]
    fn a_thought_reads_as_its_first_sentence_or_latest_heading() {
        assert_eq!(
            live_thought_line("I should **check** the [log](a.md). Then fix it."),
            "I should check the log."
        );
        assert_eq!(
            live_thought_line("**Reading files**\n\nbody\n\n**Running tests**\n\nmore"),
            "Running tests"
        );
        assert_eq!(
            live_thought_line("Search src/**/*.ts for a_b"),
            "Search src/**/*.ts for a_b"
        );
    }
}
