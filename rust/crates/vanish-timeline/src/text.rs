//! Small text helpers shared by the modules.

use std::fmt::{self, Write};

use serde::Serialize;

/// The trimmed text, unless it is blank.
pub(crate) fn trimmed(value: &str) -> Option<&str> {
    let value = value.trim();
    (!value.is_empty()).then_some(value)
}

/// A short text on the stack; a longer one goes to the heap.
#[derive(Debug, Clone, Default)]
pub(crate) struct Word {
    short: [u8; 32],
    len: usize,
    long: String,
}

impl Word {
    pub(crate) fn as_str(&self) -> &str {
        if self.long.is_empty() {
            str::from_utf8(&self.short[..self.len]).unwrap_or_default()
        } else {
            &self.long
        }
    }
}

impl Write for Word {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        let end = self.len + text.len();
        if self.long.is_empty()
            && let Some(free) = self.short.get_mut(self.len..end)
        {
            free.copy_from_slice(text.as_bytes());
            self.len = end;
        } else {
            if self.long.is_empty() {
                self.long = self.as_str().to_owned();
            }
            self.long.push_str(text);
        }
        Ok(())
    }
}

impl std::ops::Deref for Word {
    type Target = str;

    fn deref(&self) -> &str {
        self.as_str()
    }
}

impl PartialEq<&str> for Word {
    fn eq(&self, other: &&str) -> bool {
        self.as_str() == *other
    }
}

impl From<Word> for String {
    fn from(word: Word) -> Self {
        word.as_str().to_owned()
    }
}

/// The wire spelling of a contracts enum value. It is asked for several times per item on every
/// pass, so it does not go through a JSON value.
pub(crate) fn wire<T: Serialize>(value: &T) -> Word {
    struct Spelled<'a, T>(&'a T);
    impl<T: Serialize> fmt::Display for Spelled<'_, T> {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            self.0.serialize(f)
        }
    }
    let mut word = Word::default();
    match write!(word, "{}", Spelled(value)) {
        Ok(()) => word,
        Err(fmt::Error) => Word::default(),
    }
}

/// Whitespace runs become one space, ends trimmed.
pub(crate) fn collapse_whitespace(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for part in text.split_whitespace() {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(part);
    }
    out
}

/// At most `max` UTF-16 units, as JavaScript counts string length.
pub(crate) fn utf16_prefix(text: &str, max: usize) -> &str {
    let mut units = 0;
    for (at, c) in text.char_indices() {
        units += c.len_utf16();
        if units > max {
            return &text[..at];
        }
    }
    text
}

pub(crate) fn utf16_len(text: &str) -> usize {
    text.chars().map(char::len_utf16).sum()
}
