//! String arithmetic as the TypeScript server does it: its limits count UTF-16 units.

use std::fmt::Write as _;
use std::sync::LazyLock;

use regex::Regex;
use unicode_segmentation::UnicodeSegmentation;

/// JavaScript's `trim`, whose white space differs from Rust's by U+0085 and U+FEFF.
pub(crate) fn js_trim(text: &str) -> &str {
    text.trim_matches(is_js_space)
}

pub(crate) fn js_trim_end(text: &str) -> &str {
    text.trim_end_matches(is_js_space)
}

pub(crate) fn is_js_space(c: char) -> bool {
    c != '\u{85}' && (c.is_whitespace() || c == '\u{feff}')
}

/// Trims ASCII whitespace only: git allows other Unicode spaces in names.
pub(crate) fn trim_ascii(text: &str) -> &str {
    text.trim_matches([' ', '\t', '\n', '\r', '\x0b', '\x0c'])
}

/// Lowercase hexadecimal.
pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes
        .iter()
        .fold(String::with_capacity(bytes.len() * 2), |mut hex, byte| {
            let _ = write!(hex, "{byte:02x}");
            hex
        })
}

/// JavaScript's `length`.
pub(crate) fn utf16_len(text: &str) -> usize {
    text.chars().map(char::len_utf16).sum()
}

/// The byte offset of the last character boundary at or before `units` UTF-16 units.
pub(crate) fn utf16_floor(text: &str, units: usize) -> usize {
    let mut used = 0;
    for (index, character) in text.char_indices() {
        used += character.len_utf16();
        if used > units {
            return index;
        }
    }
    text.len()
}

/// Up to `limit` UTF-16 units without splitting a flag, joined emoji or accented letter. A first
/// cluster longer than `limit` is cut between code points so some text is always kept.
pub(crate) fn grapheme_prefix(text: &str, limit: usize) -> &str {
    let cut = utf16_floor(text, limit);
    if cut == text.len() {
        return text;
    }
    // Only the clusters up to the cut matter; the tail can be huge.
    let window = utf16_floor(text, limit + 2).max(cut);
    let window = text[window..]
        .chars()
        .next()
        .map_or(window, |next| window + next.len_utf8());
    static MARK: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new(r"^\p{M}").ok());
    let starts: Vec<usize> = text[..window]
        .grapheme_indices(true)
        .map(|(start, _)| start)
        .take_while(|&start| start <= cut)
        .collect();
    // A dependent vowel sign can sit in a cluster of its own; it stays with its base.
    let end = starts
        .iter()
        .rev()
        .copied()
        .find(|&start| {
            !MARK
                .as_ref()
                .is_some_and(|mark| mark.is_match(&text[start..]))
        })
        .unwrap_or(0);
    if end > 0 { &text[..end] } else { &text[..cut] }
}
