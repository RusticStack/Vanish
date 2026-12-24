//! What a phone's keyboard and a finger do at a terminal.

use nsh_core::prelude::*;

/// Modifiers that a key of the phone's own row holds for the next key.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, JsObject)]
pub struct TerminalHeld {
    /// Control.
    pub ctrl: bool,
    /// Alt.
    pub alt: bool,
}

impl TerminalHeld {
    pub fn any(self) -> bool {
        self.ctrl || self.alt
    }

    /// The key's name with what is held before it, as the bindings write it.
    pub fn name(self, key: &str) -> String {
        let ctrl = if self.ctrl { "ctrl+" } else { "" };
        let alt = if self.alt { "alt+" } else { "" };
        format!("{ctrl}{alt}{key}")
    }

    /// What typed text sends: the first character as if it was held with it.
    pub fn text(self, text: &str) -> String {
        let mut chars = text.chars();
        let Some(first) = chars.next().filter(|_| self.any()) else {
            return text.to_owned();
        };
        let first = if self.ctrl { control(first) } else { first };
        let escape = if self.alt { "\x1b" } else { "" };
        format!("{escape}{first}{}", chars.as_str())
    }
}

/// The control character of a key, or the key itself when it has none.
fn control(key: char) -> char {
    match key {
        'a'..='z' | 'A'..='Z' | '@' | '['..='_' => char::from(key as u8 & 0x1f),
        ' ' | '2' => '\0',
        '3'..='7' => char::from(key as u8 - b'3' + 0x1b),
        '/' => '\x1f',
        '8' | '?' => '\x7f',
        key => key,
    }
}

/// A phone's keyboard puts words together and hands them over whole. A shell wants every letter
/// as it is typed, so it gets them at once, and a word that changes is taken back in part.
#[derive(Debug, Default)]
pub struct Word {
    /// What the shell has of the word.
    sent: String,
}

impl Word {
    pub fn is_empty(&self) -> bool {
        self.sent.is_empty()
    }

    /// The word reads `text` now: how many characters go, and what comes after them.
    pub fn change(&mut self, text: &str) -> (usize, String) {
        let same = self
            .sent
            .char_indices()
            .zip(text.chars())
            .find(|((_, old), new)| old != new)
            .map_or(self.sent.len().min(text.len()), |((at, _), _)| at);
        let gone = self.sent.get(same..).unwrap_or_default().chars().count();
        let new = text.get(same..).unwrap_or_default().to_owned();
        text.clone_into(&mut self.sent);
        (gone, new)
    }

    /// The word is done: the next one is another.
    pub fn end(&mut self) {
        self.sent.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_word_goes_out_letter_by_letter() {
        let mut word = Word::default();
        assert_eq!(word.change("g"), (0, "g".into()));
        assert_eq!(word.change("gti"), (0, "ti".into()));
        assert_eq!(word.change("git "), (2, "it ".into()));
        word.end();
        assert_eq!(word.change("é"), (0, "é".into()));
        assert_eq!(word.change("è"), (1, "è".into()));
        assert_eq!(word.change(""), (1, String::new()));
    }

    #[test]
    fn held_keys_change_the_next_character_only() {
        let ctrl = TerminalHeld {
            ctrl: true,
            alt: false,
        };
        let alt = TerminalHeld {
            ctrl: false,
            alt: true,
        };
        assert_eq!(ctrl.text("c"), "\x03");
        assert_eq!(ctrl.text("["), "\x1b");
        assert_eq!(ctrl.text("4"), "\x1c");
        assert_eq!(alt.text("bc"), "\x1bbc");
        assert_eq!(TerminalHeld::default().text("c"), "c");
        assert_eq!(ctrl.name("up"), "ctrl+up");
    }
}
