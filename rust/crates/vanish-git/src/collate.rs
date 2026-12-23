//! The ordering JavaScript's `localeCompare` gives paths and branch names (ICU root collation),
//! for ASCII; other characters sort after it by their lowercase code points.

use std::cmp::Ordering;

/// DUCET order of the ASCII punctuation and symbols.
const PUNCTUATION: &str = "_-,;:!?.'\"()[]{}@*/\\&#%`^+<=>|~$";

fn primary(c: char) -> u32 {
    if let Some(at) = PUNCTUATION.find(c) {
        return 100 + at as u32;
    }
    match c {
        '\t' => 1,
        '\n' => 2,
        '\r' => 3,
        ' ' => 4,
        '0'..='9' => 200 + u32::from(c) - u32::from('0'),
        'a'..='z' | 'A'..='Z' => 300 + u32::from(c.to_ascii_lowercase()) - u32::from('a'),
        _ => 1000 + c.to_lowercase().next().map_or(0, u32::from),
    }
}

/// Compares two strings as `left.localeCompare(right)` does.
#[must_use]
pub fn locale_compare(left: &str, right: &str) -> Ordering {
    let weights = |text: &str| {
        text.chars()
            .filter(|c| !c.is_control() || c.is_whitespace())
            .map(primary)
            .collect::<Vec<_>>()
    };
    weights(left)
        .cmp(&weights(right))
        // Lowercase sorts before uppercase when the letters are otherwise equal.
        .then_with(|| {
            left.chars()
                .map(char::is_uppercase)
                .cmp(right.chars().map(char::is_uppercase))
        })
        .then_with(|| left.cmp(right))
}
