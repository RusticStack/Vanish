//! Text limits in UTF-16 units, as the contracts count them.

use unicode_segmentation::UnicodeSegmentation as _;

/// Up to `limit` UTF-16 units without splitting a flag, joined emoji or accented letter. A first
/// cluster longer than `limit` is cut between code points so some text is always kept.
pub(crate) fn grapheme_prefix(text: &str, limit: usize) -> &str {
    let mut units = 0;
    let cut = text
        .char_indices()
        .find(|(_, char)| {
            units += char.len_utf16();
            units > limit
        })
        .map_or(text.len(), |(at, _)| at);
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

/// `text` within `limit`, with an ellipsis when something is left out.
pub(crate) fn clamp(text: &str, limit: usize) -> String {
    if text.encode_utf16().count() <= limit {
        return text.to_owned();
    }
    format!("{}…", grapheme_prefix(text, limit.saturating_sub(1)))
}
