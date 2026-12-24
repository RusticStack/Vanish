//! A message as it reads: what search indexes, matches and quotes.

use std::borrow::Cow;
use std::sync::LazyLock;

use regex::Regex;
use unicode_normalization::UnicodeNormalization as _;

/// What a message with only attachments is sent with.
const PLACEHOLDER: &str = "[User attached one or more files without additional text. Respond using the conversation context and the attached files.]";
const CITATION_LINK: &str = "[Assistant quote](t3-citation://v1/";

/// Whether `text` is only the sentence sent with attachments, which nobody wrote.
pub(crate) fn is_placeholder(text: &str) -> bool {
    let rest = match text.get(..11) {
        Some(start) if start.eq_ignore_ascii_case("Ultrathink:") => {
            text.get(11..).unwrap_or("").trim_start()
        }
        _ => text,
    };
    rest == PLACEHOLDER
}

/// Curly apostrophes straight, as search folds a query.
pub(crate) fn fold_apostrophes(text: &str) -> Cow<'_, str> {
    if text.contains(['’', '‘']) {
        Cow::Owned(text.replace(['’', '‘'], "'"))
    } else {
        Cow::Borrowed(text)
    }
}

fn percent_decoded(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while let Some(&byte) = bytes.get(at) {
        let digit = |offset: usize| {
            bytes
                .get(at + offset)
                .and_then(|&digit| char::from(digit).to_digit(16))
        };
        match (byte, digit(1), digit(2)) {
            (b'%', Some(high), Some(low)) => {
                out.push(u8::try_from(high * 16 + low).unwrap_or(b'%'));
                at += 3;
            }
            _ => {
                out.push(if byte == b'+' { b' ' } else { byte });
                at += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// A quote of an earlier answer travels as a link; it reads as the quoted words and the comment.
fn citations(text: &str) -> Cow<'_, str> {
    if !text.contains(CITATION_LINK) {
        return Cow::Borrowed(text);
    }
    let mut out = String::new();
    let mut rest = text;
    while let Some(at) = rest.find(CITATION_LINK) {
        let (before, link) = rest.split_at(at);
        out.push_str(before);
        let target = link.get(CITATION_LINK.len()..).unwrap_or("");
        let end = target.find(|c: char| c == ')' || c.is_whitespace());
        let quoted = end.and_then(|end| {
            let (href, after) = target.split_at(end);
            let query = href.split_once('?')?.1;
            let value = |name: &str| {
                query
                    .split('&')
                    .filter_map(|pair| pair.split_once('='))
                    .find(|(key, _)| *key == name)
                    .map(|(_, value)| percent_decoded(value))
            };
            let text = value("text")?;
            Some((
                match value("comment") {
                    Some(comment) => format!("{text}\nComment: {comment}"),
                    None => text,
                },
                after.strip_prefix(')')?,
            ))
        });
        match quoted {
            Some((words, after)) => {
                out.push_str(&words);
                rest = after;
            }
            None => {
                out.push_str(CITATION_LINK);
                rest = target;
            }
        }
    }
    out.push_str(rest);
    Cow::Owned(out)
}

/// The end of the `(destination "title")` that starts `rest`, on one line.
fn destination_end(rest: &str) -> Option<usize> {
    let mut depth = 0_usize;
    let mut escaped = false;
    let mut angle = false;
    let mut quote = None;
    for (at, character) in rest.char_indices() {
        if character == '\n' || character == '\r' {
            return None;
        }
        if escaped {
            escaped = false;
            continue;
        }
        match character {
            '\\' => escaped = true,
            '>' if angle => angle = false,
            _ if angle => {}
            _ if quote == Some(character) => quote = None,
            _ if quote.is_some() => {}
            '<' => angle = true,
            '"' | '\'' if rest.get(..at).is_some_and(|before| before.ends_with(' ')) => {
                quote = Some(character);
            }
            '(' => depth += 1,
            ')' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(at + 1);
                }
            }
            _ => {}
        }
    }
    None
}

/// Backslash escapes and the composer's bracket entities, as a label reads.
fn decoded_label(label: &str) -> String {
    let mut out = String::with_capacity(label.len());
    let mut characters = label.chars().peekable();
    while let Some(character) = characters.next() {
        match (character, characters.peek()) {
            ('\\', Some(next)) if next.is_ascii_punctuation() => {}
            _ => out.push(character),
        }
    }
    out.replace("&#91;", "[").replace("&#93;", "]")
}

/// Markdown links and images as their labels; code spans are left as written.
fn links(text: &str) -> Cow<'_, str> {
    if !text.contains("](") {
        return Cow::Borrowed(text);
    }
    let mut out = String::with_capacity(text.len());
    // The `[` still open on this line: where each starts in `out`, and how long its mark is.
    let mut open: Vec<(usize, usize)> = Vec::new();
    let mut at = 0;
    while let Some(rest) = text.get(at..).filter(|rest| !rest.is_empty()) {
        let Some(character) = rest.chars().next() else {
            break;
        };
        let mut length = character.len_utf8();
        match character {
            '\\' => {
                if let Some(next) = rest.chars().nth(1).filter(|c| *c != '\n' && *c != '\r') {
                    length += next.len_utf8();
                }
                out.push_str(rest.get(..length).unwrap_or(rest));
            }
            '\n' | '\r' => {
                open.clear();
                out.push(character);
            }
            '`' => {
                let ticks = rest.len() - rest.trim_start_matches('`').len();
                let line = rest.find(['\n', '\r']).unwrap_or(rest.len());
                let mut search = ticks;
                length = ticks;
                while let Some(found) = rest.get(search..line).and_then(|part| part.find('`')) {
                    let start = search + found;
                    let run = rest
                        .get(start..)
                        .map_or(0, |part| part.len() - part.trim_start_matches('`').len());
                    if run == ticks {
                        length = start + run;
                        break;
                    }
                    search = start + run.max(1);
                }
                out.push_str(rest.get(..length).unwrap_or(rest));
            }
            '[' => {
                open.push((out.len(), 1));
                out.push('[');
            }
            '!' if rest.starts_with("![") => {
                open.push((out.len(), 2));
                out.push_str("![");
                length = 2;
            }
            ']' => {
                let target = open.pop().and_then(|start| {
                    let end = rest.get(1..).filter(|tail| tail.starts_with('('))?;
                    Some((start, destination_end(end)?))
                });
                match target {
                    Some(((start, mark), end)) => {
                        let label = decoded_label(out.get(start + mark..).unwrap_or(""));
                        out.truncate(start);
                        out.push_str(&label);
                        // A link holds no other link.
                        if mark == 1 {
                            open.retain(|(_, mark)| *mark == 2);
                        }
                        length = 1 + end;
                    }
                    None => out.push(']'),
                }
            }
            _ => out.push(character),
        }
        at += length;
    }
    Cow::Owned(out)
}

/// The text with quotes and links as the words they show.
pub(crate) fn readable_text(text: &str) -> Cow<'_, str> {
    let cited = citations(text);
    match links(&cited) {
        Cow::Owned(linked) => Cow::Owned(linked),
        Cow::Borrowed(_) => cited,
    }
}

fn is_cjk_letter(character: char) -> bool {
    matches!(character,
        '\u{3041}'..='\u{3096}' | '\u{309d}'..='\u{309f}' | '\u{30a1}'..='\u{30fa}'
        | '\u{30fc}'..='\u{30ff}' | '\u{3400}'..='\u{4dbf}' | '\u{4e00}'..='\u{9fff}'
        | '\u{ac00}'..='\u{d7af}' | '\u{f900}'..='\u{faff}')
}

/// Whether the pair index can look `token` up.
pub(crate) fn is_cjk_word(token: &str) -> bool {
    token.chars().nth(1).is_some() && token.chars().all(is_cjk_letter)
}

/// Every two adjacent CJK letters, once each: trigrams cannot find a two letter word.
pub(crate) fn cjk_pairs(text: &str) -> Option<String> {
    if !text.chars().any(|c| c >= '\u{1100}') {
        return None;
    }
    let mut seen = std::collections::HashSet::new();
    let mut pairs = String::new();
    let mut previous = None;
    for character in text.nfc() {
        if !is_cjk_letter(character) {
            previous = None;
            continue;
        }
        if let Some(previous) = previous
            && seen.insert((previous, character))
        {
            if !pairs.is_empty() {
                pairs.push(' ');
            }
            pairs.push(previous);
            pairs.push(character);
        }
        previous = Some(character);
    }
    (!pairs.is_empty()).then_some(pairs)
}

static WEBHOOK_TOKEN: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(
        r#"(/(?:v1\\*/hooks\\*/[0-9a-f]{16}|api\\*/hooks)\\*/[^/\s"'\\]+\\*/)(?:[A-Za-z0-9_-]|%[\da-fA-F]{2})+"#,
    )
    .ok()
});

/// A webhook URL with its secret last segment withheld: Settings is where the whole URL lives.
pub(crate) fn without_webhook_token(text: &str) -> Cow<'_, str> {
    if !text.contains("hooks") {
        return Cow::Borrowed(text);
    }
    match WEBHOOK_TOKEN.as_ref() {
        Some(pattern) => pattern.replace_all(text, "${1}[withheld]"),
        None => Cow::Borrowed(text),
    }
}
