//! Small text rules the tools share.

use unicode_normalization::UnicodeNormalization as _;

/// The first line that says something.
#[must_use]
pub fn first_line(text: Option<&str>) -> Option<&str> {
    text?
        .split(['\r', '\n', '\u{2028}', '\u{2029}'])
        .map(str::trim)
        .find(|line| !line.is_empty())
}

#[must_use]
pub fn utf16_len(text: &str) -> usize {
    text.chars().map(char::len_utf16).sum()
}

/// Lower case without accents, for a search.
#[must_use]
pub fn fold(text: &str) -> String {
    text.to_lowercase()
        .nfd()
        .filter(|c| !('\u{300}'..='\u{36f}').contains(c))
        .map(|c| if c == 'ς' { 'σ' } else { c })
        .collect()
}

/// At most `limit` characters as JavaScript counts them, never half of what a reader sees as one.
#[must_use]
pub fn prefix(text: &str, limit: usize) -> &str {
    vanish_core::sessions::bridge::grapheme_prefix(text, limit)
}

/// The title of a chat made of its prompt.
#[must_use]
pub fn thread_title(
    parent: &str,
    prompt: Option<&str>,
    title: Option<&str>,
    index: usize,
) -> String {
    let detail = first_line(title).or_else(|| {
        prompt?
            .trim()
            .split(['\r', '\n', '\u{2028}', '\u{2029}'])
            .next()
            .map(str::trim)
            .filter(|line| !line.is_empty())
    });
    match detail {
        None => format!("{parent} thread {}", index + 1),
        Some(detail) if utf16_len(detail) <= 80 => detail.to_owned(),
        Some(detail) => format!("{}...", prefix(detail, 77)),
    }
}

/// Where the character at `unit` starts, in bytes; `unit` counts as JavaScript does. A place
/// inside a character gives that character's start.
fn byte_at(text: &str, unit: usize) -> usize {
    if text.is_ascii() {
        return unit.min(text.len());
    }
    let mut at = 0;
    for (byte, c) in text.char_indices() {
        if at + c.len_utf16() > unit {
            return byte;
        }
        at += c.len_utf16();
    }
    text.len()
}

/// `text.slice(start, end)`.
#[must_use]
pub fn slice(text: &str, start: usize, end: usize) -> &str {
    let (start, end) = (byte_at(text, start), byte_at(text, end));
    text.get(start..end).unwrap_or_default()
}

/// The bounds of a page of a text that never cut a character in half, and whether more follows.
#[must_use]
pub fn page(text: &str, offset: usize, limit: usize) -> (usize, usize, bool) {
    let inside = |unit: usize| {
        let before = text.get(..byte_at(text, unit)).unwrap_or_default();
        unit < utf16_len(text) && utf16_len(before) != unit
    };
    let start = if inside(offset) { offset - 1 } else { offset };
    let mut end = start.saturating_add(limit);
    if inside(end) {
        end = if end - 1 > start { end - 1 } else { end + 1 };
    }
    (start, end, end < utf16_len(text))
}

#[cfg(test)]
mod tests {
    use super::{page, slice};

    #[test]
    fn a_page_keeps_characters_whole() {
        let text = "ab😀cd";
        assert_eq!(page(text, 0, 3), (0, 2, true));
        assert_eq!(slice(text, 0, 2), "ab");
        assert_eq!(page(text, 2, 1), (2, 4, true));
        assert_eq!(slice(text, 2, 4), "😀");
        assert_eq!(page(text, 3, 9), (2, 11, false));
        assert_eq!(slice(text, 2, 11), "😀cd");
        assert_eq!(page(text, 20, 5), (20, 25, false));
        assert_eq!(slice(text, 20, 25), "");
    }
}
