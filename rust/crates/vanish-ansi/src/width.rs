use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

/// Cells a printed character takes: 0, 1 or 2.
pub(crate) fn char_width(c: char) -> usize {
    if c.is_ascii() {
        1
    } else {
        // A few characters claim three columns; the screen has no such cell.
        c.width().unwrap_or(0).min(2)
    }
}

pub(crate) fn text_width(text: &str) -> usize {
    if text.is_ascii() {
        text.len()
    } else {
        text.chars().map(char_width).sum()
    }
}

/// Length in UTF-16 code units, the unit of every output budget.
pub(crate) fn utf16_len(text: &str) -> usize {
    if text.is_ascii() {
        return text.len();
    }
    text.bytes()
        .map(|b| usize::from(b & 0xC0 != 0x80) + usize::from(b >= 0xF0))
        .sum()
}

fn is_emoji_modifier(c: char) -> bool {
    matches!(c, '\u{1F3FB}'..='\u{1F3FF}')
}

fn is_regional_indicator(c: char) -> bool {
    matches!(c, '\u{1F1E6}'..='\u{1F1FF}')
}

fn is_variation_selector(c: char) -> bool {
    matches!(c, '\u{180B}'..='\u{180D}' | '\u{180F}' | '\u{FE00}'..='\u{FE0F}' | '\u{E0100}'..='\u{E01EF}')
}

/// Whether a skin tone modifier joins `c` into one glyph, which makes the pair two cells wide.
fn is_emoji_modifier_base(c: char) -> bool {
    if c.is_ascii() || char_width(c) == 0 {
        return false;
    }
    let mut buffer = [0; 8];
    let first = c.encode_utf8(&mut buffer).len();
    let Some(rest) = buffer.get_mut(first..) else {
        return false;
    };
    let second = '\u{1F3FB}'.encode_utf8(rest).len();
    buffer
        .get(..first + second)
        .and_then(|pair| std::str::from_utf8(pair).ok())
        .is_some_and(|pair| pair.width() == 2)
}

/// Whether a tail must not start at `c`, given the characters before it, nearest first.
pub(crate) fn is_detached(c: char, mut preceding: impl Iterator<Item = char>) -> bool {
    if c.is_ascii() {
        false
    } else if char_width(c) == 0 {
        true
    } else if is_emoji_modifier(c) {
        preceding
            .find(|&p| !is_variation_selector(p))
            .is_some_and(is_emoji_modifier_base)
    } else if is_regional_indicator(c) {
        preceding.take_while(|&p| is_regional_indicator(p)).count() % 2 == 1
    } else {
        false
    }
}
