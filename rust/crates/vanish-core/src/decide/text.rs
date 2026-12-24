//! Cuts that count like JavaScript: limits of today's server are in UTF-16 code units. Package D.

use unicode_segmentation::UnicodeSegmentation;

pub(crate) use vanish_contracts::check::utf16_len;

/// The longest start of `text` within `units` code units that splits no character.
pub(crate) fn utf16_prefix(text: &str, units: usize) -> &str {
    let mut used = 0;
    for (index, character) in text.char_indices() {
        used += character.len_utf16();
        if used > units {
            return &text[..index];
        }
    }
    text
}

/// The longest end of `text` within `units` code units that splits no character.
pub(crate) fn utf16_suffix(text: &str, units: usize) -> &str {
    let mut used = 0;
    for (index, character) in text.char_indices().rev() {
        used += character.len_utf16();
        if used > units {
            return &text[index + character.len_utf8()..];
        }
    }
    text
}

/// Up to `limit` code units without splitting a flag, joined emoji or accented letter. A first
/// cluster longer than `limit` is cut between code points so that some text is kept.
pub(crate) fn grapheme_prefix(text: &str, limit: usize) -> &str {
    let cut = utf16_prefix(text, limit).len();
    if cut == text.len() {
        return text;
    }
    let end = text
        .grapheme_indices(true)
        .map(|(start, _)| start)
        .take_while(|&start| start <= cut)
        .last()
        .unwrap_or(0);
    if end > 0 { &text[..end] } else { &text[..cut] }
}

/// Whether a monogram has at most two characters as a reader counts them.
pub(crate) fn is_monogram(text: &str) -> bool {
    text.graphemes(true).nth(2).is_none()
}

/// Every run of white space as one space, none at the ends.
pub(crate) fn collapse_whitespace(text: &str) -> String {
    text.split(|c: char| c.is_whitespace() || c == '\u{feff}')
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cuts_count_utf16_units_and_split_no_character() {
        assert_eq!(utf16_prefix("a😀b", 2), "a");
        assert_eq!(utf16_prefix("a😀b", 3), "a😀");
        assert_eq!(utf16_suffix("a😀b", 2), "b");
        assert_eq!(utf16_suffix("a😀b", 3), "😀b");
        assert_eq!(grapheme_prefix("ae\u{301}b", 2), "a");
        assert_eq!(grapheme_prefix("e\u{301}b", 1), "e");
        assert_eq!(collapse_whitespace("  a \n\t b "), "a b");
    }
}
