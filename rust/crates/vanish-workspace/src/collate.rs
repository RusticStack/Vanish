//! The orders JavaScript gives names, for ASCII; other characters follow by their
//! lowercase code points. From `vanish-git`, with numeric collation added.

use std::cmp::Ordering;

use unicode_normalization::UnicodeNormalization;
use unicode_normalization::char::is_combining_mark;

/// DUCET order of the ASCII punctuation and symbols.
const PUNCTUATION: &str = "_-,;:!?.'\"()[]{}@*/\\&#%`^+<=>|~$";

fn primary(c: char) -> u32 {
    match c {
        'a'..='z' | 'A'..='Z' => 300 + u32::from(c.to_ascii_lowercase()) - u32::from('a'),
        '0'..='9' => 200 + u32::from(c) - u32::from('0'),
        '\t' => 1,
        '\n' => 2,
        '\r' => 3,
        ' ' => 4,
        _ => match PUNCTUATION.find(c) {
            Some(at) => 100 + at as u32,
            None => 1000 + c.to_lowercase().next().map_or(0, u32::from),
        },
    }
}

fn case_order(left: &str, right: &str) -> Ordering {
    // Lowercase sorts before uppercase when the letters are otherwise equal.
    left.chars()
        .map(char::is_uppercase)
        .cmp(right.chars().map(char::is_uppercase))
        .then_with(|| left.cmp(right))
}

/// `left.localeCompare(right)`.
pub(crate) fn locale_compare(left: &str, right: &str) -> Ordering {
    // Compared as they are read: a listing sorts tens of thousands of paths.
    fn weights(chars: impl Iterator<Item = char>) -> impl Iterator<Item = u32> {
        chars
            .filter(|c| !is_combining_mark(*c) && (!c.is_control() || c.is_whitespace()))
            .map(primary)
    }
    if left.is_ascii() && right.is_ascii() {
        // Paths under one folder share a long start, which decides nothing.
        let shared = left
            .bytes()
            .zip(right.bytes())
            .take_while(|(a, b)| a == b)
            .count();
        let (left, right) = (&left[shared..], &right[shared..]);
        return weights(left.chars())
            .cmp(weights(right.chars()))
            .then_with(|| case_order(left, right));
    }
    // An accented letter sorts as its base letter, after the plain one.
    weights(left.nfd())
        .cmp(weights(right.nfd()))
        .then_with(|| {
            let marks = |text: &str| {
                text.nfd()
                    .filter(|c| is_combining_mark(*c))
                    .collect::<String>()
            };
            marks(left).cmp(&marks(right))
        })
        .then_with(|| case_order(left, right))
}

/// `new Intl.Collator(undefined, { numeric: true })`: digit runs compare as numbers.
pub(crate) fn numeric_compare(left: &str, right: &str) -> Ordering {
    let weights = |text: &str| {
        let mut out: Vec<(u32, usize, String)> = Vec::new();
        let mut chars = text.chars().peekable();
        while let Some(c) = chars.next() {
            if !c.is_ascii_digit() {
                out.push((primary(c), 0, String::new()));
                continue;
            }
            let mut digits = String::from(c);
            while let Some(next) = chars.next_if(char::is_ascii_digit) {
                digits.push(next);
            }
            let digits = digits.trim_start_matches('0').to_owned();
            out.push((200, digits.len(), digits));
        }
        out
    };
    weights(left)
        .cmp(&weights(right))
        .then_with(|| case_order(left, right))
}
