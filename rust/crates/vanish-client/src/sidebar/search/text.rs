//! Text as the search compares it: folded in place, so that a place in the folded text is the same
//! place in the text itself. It counts UTF-16 units, as the server does.

use unicode_normalization::UnicodeNormalization as _;
use unicode_normalization::char::is_combining_mark;

use super::symbols::is_symbol;

/// The character a unit stands for; None for half of a pair, which is no letter to the search.
fn character(unit: u16) -> Option<char> {
    char::from_u32(u32::from(unit))
}

/// Circled letters are symbols that count as alphabetic.
fn is_letter(c: char) -> bool {
    c.is_ascii_alphabetic()
        || (!c.is_ascii()
            && c.is_alphabetic()
            && !c.is_numeric()
            && !is_combining_mark(c)
            && !is_symbol(c))
}

fn is_alnum_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || (!c.is_ascii() && (c.is_numeric() || is_letter(c)))
}

pub(super) fn is_alnum(unit: u16) -> bool {
    character(unit).is_some_and(is_alnum_char)
}

pub(super) fn has_letter(text: &[u16]) -> bool {
    char::decode_utf16(text.iter().copied())
        .flatten()
        .any(is_letter)
}

/// Whether a word that begins with this can also begin in the middle of another.
pub(super) fn is_punctuation(unit: u16) -> bool {
    !character(unit).is_some_and(|c| is_alnum_char(c) || is_symbol(c))
}

/// An accent written after its letter. Marks that spell other scripts' vowels are not in it.
pub(super) fn is_accent(unit: u16) -> bool {
    matches!(unit, 0x300..=0x36f | 0x1ab0..=0x1aff | 0x1dc0..=0x1dff | 0xfe20..=0xfe2f)
}

/// The marks that turn か into が, when written after it.
fn is_voicing(unit: u16) -> bool {
    matches!(unit, 0x3099 | 0x309a)
}

/// A mark that is part of a word: not a variation selector and not one that encloses.
fn is_letter_mark(c: char) -> bool {
    is_combining_mark(c)
        && !matches!(u32::from(c),
            0xfe00..=0xfe0f | 0xe0100..=0xe01ef
            | 0x488..=0x489 | 0x1abe | 0x20dd..=0x20e0 | 0x20e2..=0x20e4 | 0xa670..=0xa672)
}

/// Thai, Lao, Burmese and Khmer write words without spaces.
fn is_spaceless(c: char) -> bool {
    matches!(u32::from(c), 0xe00..=0xeff | 0x1000..=0x109f | 0x1780..=0x17ff)
}

/// Each of these can start a word: Chinese and Japanese have no spaces to go by.
fn is_cjk(c: char) -> bool {
    matches!(u32::from(c), 0x3040..=0x30ff | 0x3400..=0x4dbf | 0x4e00..=0x9fff | 0xf900..=0xfaff)
}

/// Whether two letters are enough to search for: Chinese, Japanese and Korean words are short.
pub(super) fn has_cjk(text: &str) -> bool {
    text.chars()
        .any(|c| is_cjk(c) || matches!(u32::from(c), 0xac00..=0xd7af))
}

pub(super) fn is_space(c: char) -> bool {
    c == '\u{feff}' || (c.is_whitespace() && c != '\u{85}')
}

/// Without case and accents, and as long as before: what would grow or vanish stays as it is.
fn fold(c: char) -> char {
    fn only(mut letters: impl Iterator<Item = char>, like: char) -> Option<char> {
        let letter = letters.next()?;
        (letters.next().is_none() && letter.len_utf16() == like.len_utf16()).then_some(letter)
    }
    if c.is_ascii() {
        return c.to_ascii_lowercase();
    }
    let bare = std::iter::once(c)
        .nfkd()
        .filter(|c| !is_combining_mark(*c))
        .flat_map(char::to_lowercase);
    let folded = (c.len_utf16() == 1).then(|| only(bare, c)).flatten();
    match folded {
        Some('ς') => 'σ',
        Some('‘' | '’') => '\'',
        Some('ł') => 'l',
        Some('ø') => 'o',
        Some('đ' | 'ð') => 'd',
        Some('ħ') => 'h',
        Some('ı') => 'i',
        Some(letter) => letter,
        None => only(c.to_lowercase(), c).unwrap_or(c),
    }
}

/// The folded words of a text with one space between them.
pub(super) fn fold_words(text: &str) -> String {
    let folded: String = text.nfc().map(fold).collect();
    let words: Vec<&str> = folded
        .split(is_space)
        .filter(|word| !word.is_empty())
        .collect();
    words.join(" ")
}

pub(super) fn units(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

/// A text to search in, and where its words start.
#[derive(Debug)]
pub(super) struct Field {
    pub text: Vec<u16>,
    pub starts: Vec<bool>,
    /// It has accents or voicing marks that stand after their letters.
    pub accented: bool,
}

impl Field {
    pub fn empty() -> Self {
        Self {
            text: Vec::new(),
            starts: Vec::new(),
            accented: false,
        }
    }

    pub fn new(source: &str) -> Self {
        let mut field = Self::empty();
        field.fill(source);
        field
    }

    pub fn fill(&mut self, source: &str) {
        self.text.clear();
        self.starts.clear();
        self.accented = false;
        if source.is_ascii() {
            let bytes = source.as_bytes();
            self.text.reserve(bytes.len());
            self.starts.reserve(bytes.len());
            let (mut before, mut previous) = (None, None);
            for (index, &byte) in bytes.iter().enumerate() {
                let next = bytes.get(index + 1).copied();
                self.starts
                    .push(starts_word_ascii(before, previous, byte, next));
                self.text.push(u16::from(byte.to_ascii_lowercase()));
                before = previous;
                previous = Some(byte);
            }
            return;
        }
        self.text.reserve(source.len());
        self.starts.reserve(source.len());
        let (mut before, mut previous) = (None, None);
        let mut rest = source.chars();
        while let Some(c) = rest.next() {
            self.starts
                .push(starts_word(before, previous, c, rest.as_str()));
            self.text
                .extend_from_slice(fold(c).encode_utf16(&mut [0; 2]));
            self.starts.resize(self.text.len(), false);
            let is_accent = is_accent_char(c);
            self.accented |= is_accent || matches!(c, '\u{3099}' | '\u{309a}');
            if !is_accent || previous.is_none() {
                before = previous;
                previous = Some(c);
            }
        }
    }

    pub fn len(&self) -> usize {
        self.text.len()
    }

    fn at(&self, at: usize) -> Option<u16> {
        self.text.get(at).copied()
    }

    fn is_alnum_at(&self, at: usize) -> bool {
        self.at(at).is_some_and(is_alnum)
    }

    pub fn skip_accents(&self, from: usize) -> usize {
        let accents = self.text.iter().skip(from);
        from + accents.take_while(|unit| is_accent(**unit)).count()
    }

    /// The place after a letter and what stands on it.
    fn after_letter(&self, at: usize) -> usize {
        if self.accented {
            self.skip_accents(at + 1)
        } else {
            at + 1
        }
    }

    /// Whether a mark goes on with the word before it.
    fn goes_on(&self, at: usize) -> bool {
        self.at(at).is_some_and(|unit| {
            (character(unit).is_some_and(is_letter_mark) && !is_accent(unit))
                || (matches!(unit, 0x200c | 0x200d) && self.is_alnum_at(at + 1))
        })
    }

    /// Whether a word can end before this place.
    pub fn ends_word(&self, end: usize) -> bool {
        end >= self.len() || (!self.goes_on(end) && (self.starts[end] || !self.is_alnum_at(end)))
    }

    /// Where the word from this place ends.
    pub fn word_end(&self, start: usize) -> usize {
        let mut end = self.after_letter(start);
        while end < self.len() && !self.starts[end] && self.is_alnum_at(end) {
            end = self.after_letter(end);
        }
        end
    }

    /// How many letters follow without a gap, across the starts of words.
    pub fn letters_from(&self, at: usize) -> usize {
        let (mut at, mut letters) = (at, 0);
        while self.is_alnum_at(at) || self.goes_on(at) {
            at = self.after_letter(at);
            letters += 1;
        }
        letters
    }

    /// Where a word ends when it stands at this place. Accents the word leaves out are passed
    /// over, and so is a voicing mark.
    pub fn match_at(&self, word: &[u16], at: usize) -> Option<usize> {
        if !self.accented {
            return self
                .text
                .get(at..)?
                .starts_with(word)
                .then_some(at + word.len());
        }
        let mut end = at;
        let mut after_letter = false;
        for (index, &unit) in word.iter().enumerate() {
            while after_letter && self.at(end).is_some_and(|at| at != unit && is_accent(at)) {
                end += 1;
            }
            if self.at(end) != Some(unit) {
                return None;
            }
            if !is_accent(unit) {
                after_letter = is_alnum(unit);
            }
            end += 1;
            if let Some(mark) = self.at(end)
                && is_voicing(mark)
                && word.get(index + 1) != Some(&mark)
                && composes(unit, mark)
            {
                end += 1;
            }
        }
        Some(if after_letter {
            self.skip_accents(end)
        } else {
            end
        })
    }

    /// The places where a text stands, in order.
    pub fn find<'a>(&'a self, word: &'a [u16]) -> impl Iterator<Item = (usize, usize)> + 'a {
        let first = word.first().copied();
        let limit = if self.accented || word.is_empty() {
            self.text.len()
        } else {
            self.text.len().saturating_sub(word.len() - 1)
        };
        let slice = if first.is_some() {
            &self.text[..limit]
        } else {
            &[]
        };
        let first = first.unwrap_or(0);
        slice
            .iter()
            .enumerate()
            .filter(move |(_, unit)| **unit == first)
            .filter_map(move |(at, _)| Some((at, self.match_at(word, at)?)))
    }

    /// A text without the accents after its letters.
    pub fn plain(&self, start: usize, end: usize) -> Vec<u16> {
        let units = self.text[start..end].iter().copied();
        units.filter(|unit| !is_accent(*unit)).collect()
    }

    /// Its letters without their accents, and for each place the letter that stands there.
    pub fn letters(&self) -> (Vec<u16>, Vec<usize>) {
        let mut letters = Vec::with_capacity(self.len());
        let mut places = vec![0; self.len()];
        let mut at = 0;
        while let Some(unit) = self.at(at) {
            places[at] = letters.len();
            letters.push(unit);
            at = self.skip_accents(at + 1);
            if self
                .at(at)
                .is_some_and(|mark| is_voicing(mark) && composes(unit, mark))
            {
                at += 1;
            }
        }
        (letters, places)
    }
}

fn is_accent_char(c: char) -> bool {
    u16::try_from(u32::from(c)).is_ok_and(is_accent)
}

fn composes(letter: u16, mark: u16) -> bool {
    match (character(letter), character(mark)) {
        (Some(letter), Some(mark)) => [letter, mark].into_iter().nfc().count() == 1,
        _ => false,
    }
}

/// Fast path of [`starts_word`] for pure ASCII input (no symbols, accents, marks, or CJK).
fn starts_word_ascii(before: Option<u8>, previous: Option<u8>, c: u8, next: Option<u8>) -> bool {
    if !c.is_ascii_alphanumeric() {
        return false;
    }
    let Some(previous) = previous else {
        return true;
    };
    if previous == b'\'' && before.is_some_and(|byte| byte.is_ascii_alphanumeric()) {
        return false;
    }
    !previous.is_ascii_alphanumeric()
        || (previous.is_ascii_lowercase() && c.is_ascii_uppercase())
        || (previous.is_ascii_uppercase()
            && c.is_ascii_uppercase()
            && next.is_some_and(|byte| byte.is_ascii_lowercase()))
        || previous.is_ascii_digit() != c.is_ascii_digit()
}

/// Whether a word starts at a character: also inside `camelCase`, `HTTPServer` and `v12`.
fn starts_word(before: Option<char>, previous: Option<char>, c: char, rest: &str) -> bool {
    if !is_alnum_char(c) && !is_symbol(c) {
        return false;
    }
    let Some(previous) = previous else {
        return true;
    };
    // The s of "it's" is no word.
    if matches!(previous, '\'' | '’') && before.is_some_and(is_alnum_char) {
        return false;
    }
    let continues = is_alnum_char(previous)
        || (is_letter_mark(previous) && is_alnum_char(c) && !is_spaceless(c));
    !continues
        || (previous.is_lowercase() && c.is_uppercase())
        || (previous.is_uppercase()
            && c.is_uppercase()
            && rest
                .chars()
                .find(|c| !is_accent_char(*c))
                .is_some_and(char::is_lowercase))
        || previous.is_numeric() != c.is_numeric()
        || is_cjk(c)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(text: &str) -> Vec<String> {
        let field = Field::new(text);
        let mut words: Vec<Vec<u16>> = Vec::new();
        for (unit, start) in field.text.iter().zip(&field.starts) {
            if *start {
                words.push(Vec::new());
            }
            if let Some(word) = words.last_mut() {
                word.push(*unit);
            }
        }
        words
            .iter()
            .map(|word| String::from_utf16_lossy(word))
            .collect()
    }

    #[test]
    fn words_start_where_a_reader_sees_one() {
        assert_eq!(words("fixLoginFlow"), ["fix", "login", "flow"]);
        assert_eq!(words("HTTPServer v12"), ["http", "server ", "v", "12"]);
        assert_eq!(words("HTTPE\u{301}ditor"), ["http", "e\u{301}ditor"]);
        assert_eq!(words("don't stop"), ["don't ", "stop"]);
        assert_eq!(words("🚀 ship"), ["🚀 ", "ship"]);
        assert_eq!(words("登录"), ["登", "录"]);
    }

    #[test]
    fn folding_keeps_every_place() {
        for (text, folded) in [
            ("Café", "cafe"),
            ("STRAßE ﬁn", "straße ﬁn"),
            ("Łódź İstanbul", "lodz istanbul"),
            ("ΟΔΟΣ", "οδοσ"),
            ("it’s", "it's"),
        ] {
            assert_eq!(String::from_utf16_lossy(&Field::new(text).text), folded);
            assert_eq!(folded.encode_utf16().count(), text.encode_utf16().count());
        }
        assert_eq!(fold_words("  Cafe\u{301}\n BAR "), "cafe bar");
    }
}
