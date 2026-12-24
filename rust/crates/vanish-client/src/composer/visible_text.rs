//! A text to approve, with every character that a screen would not draw shown by its name.
//!
//! A command can hide a part of itself behind characters that draw as nothing or that turn the
//! direction of the text. The user has to see all of it, also when it is very long.

use std::borrow::Cow;
use std::ops::Range;
use std::sync::LazyLock;

use regex::Regex;

/// UTF-16 units shown at most, the beginning and the end together.
const MAX_UNITS: usize = 100_000;
const TAIL_UNITS: usize = 4_000;
/// Runs of named characters shown at most.
const HEAD_RUNS: usize = 2_000;
const TAIL_RUNS: usize = 200;

const JOINER: char = '\u{200D}';
const TEXT_SELECTOR: char = '\u{FE0E}';
const EMOJI_SELECTOR: char = '\u{FE0F}';
const KEYCAP: char = '\u{20E3}';

struct Classes {
    undrawn: Regex,
    picture: Regex,
    skin_tone_base: Regex,
}

static CLASSES: LazyLock<Option<Classes>> = LazyLock::new(|| {
    let class = |pattern: &str| Regex::new(pattern).ok();
    Some(Classes {
        // A line feed and a tab draw as themselves.
        undrawn: class(
            r"[\x00-\x08\x0B-\x1F\x7F-\x9F\p{Zl}\p{Zp}\p{Cf}\p{Default_Ignorable_Code_Point}]",
        )?,
        picture: class(r"^[\p{Extended_Pictographic}&&\p{Emoji}]$")?,
        skin_tone_base: class(r"^\p{Emoji_Modifier_Base}$")?,
    })
});

/// A part of a text shown as a label. Lines count from 0, columns in UTF-16 units.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextMark {
    pub line: usize,
    pub start: usize,
    pub end: usize,
    pub label: String,
}

/// A text without a character that hides, and where a name took its place.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct VisibleText {
    pub text: String,
    pub marks: Vec<TextMark>,
}

impl VisibleText {
    fn end(&self) -> (usize, usize) {
        let line = self.text.matches('\n').count();
        let last = self.text.rsplit('\n').next().unwrap_or_default();
        (line, last.encode_utf16().count())
    }
}

/// Appends to a text and knows its line and column.
#[derive(Default)]
struct Writer {
    shown: VisibleText,
    line: usize,
    column: usize,
}

impl Writer {
    fn plain(&mut self, text: &str) {
        self.shown.text.push_str(text);
        let breaks = text.bytes().filter(|byte| *byte == b'\n').count();
        self.line += breaks;
        let last = text.rsplit('\n').next().unwrap_or_default();
        let units = last.encode_utf16().count();
        self.column = if breaks > 0 {
            units
        } else {
            self.column + units
        };
    }

    fn mark(&mut self, label: String) {
        let start = self.column;
        self.plain(&label);
        self.shown.marks.push(TextMark {
            line: self.line,
            start,
            end: self.column,
            label,
        });
    }

    fn parts(&mut self, text: &str, parts: Vec<Part>) {
        for part in parts {
            match part.name {
                Some(name) => self.mark(name),
                None => self.plain(&text[part.range]),
            }
        }
    }
}

struct Part {
    range: Range<usize>,
    /// Set for a run of characters shown by their names.
    name: Option<String>,
}

fn name_of(character: char) -> Cow<'static, str> {
    match character {
        '\r' => "\\r".into(),
        '\u{8}' => "\\b".into(),
        '\u{1B}' => "\\e".into(),
        other => format!("U+{:04X}", u32::from(other)).into(),
    }
}

fn is_skin_tone(character: char) -> bool {
    ('\u{1F3FB}'..='\u{1F3FF}').contains(&character)
}

impl Classes {
    fn is(class: &Regex, character: char) -> bool {
        class.is_match(character.encode_utf8(&mut [0; 4]))
    }

    /// An emoji that is not a skin tone, which only colors the emoji before it.
    fn is_picture(&self, character: char) -> bool {
        !is_skin_tone(character) && Self::is(&self.picture, character)
    }

    /// A joiner directly between two emoji, or a selector directly after one or in a keycap.
    fn inside_emoji(&self, text: &str, at: usize, character: char) -> bool {
        if !matches!(character, JOINER | EMOJI_SELECTOR | TEXT_SELECTOR) {
            return false;
        }
        let mut before = text[..at].chars().rev();
        let after = text[at + character.len_utf8()..].chars().next();
        let Some(previous) = before.next() else {
            return false;
        };
        if character != JOINER {
            let keycap = matches!(previous, '0'..='9' | '#' | '*') && after == Some(KEYCAP);
            return self.is_picture(previous) || (character == EMOJI_SELECTOR && keycap);
        }
        if !after.is_some_and(|after| self.is_picture(after)) {
            return false;
        }
        // The emoji before the joiner may end in its selector or its skin tone.
        let base = before.next();
        self.is_picture(previous)
            || (previous == EMOJI_SELECTOR && base.is_some_and(|base| self.is_picture(base)))
            || (is_skin_tone(previous)
                && base.is_some_and(|base| Self::is(&self.skin_tone_base, base)))
    }

    /// Splits a text at the characters to name. Stops before the run after `max_runs`.
    fn scan(&self, text: &str, max_runs: usize) -> (Vec<Part>, usize) {
        let mut parts: Vec<Part> = Vec::new();
        let mut end = 0;
        let mut runs = 0;
        for found in self.undrawn.find_iter(text) {
            let Some(character) = found.as_str().chars().next() else {
                continue;
            };
            if self.inside_emoji(text, found.start(), character) {
                continue;
            }
            let joins = found.start() == end;
            if let Some(Part {
                range,
                name: Some(name),
            }) = parts.last_mut().filter(|_| joins)
            {
                name.push_str(&name_of(character));
                range.end = found.end();
            } else {
                if runs == max_runs {
                    return (parts, found.start());
                }
                if !joins {
                    parts.push(Part {
                        range: end..found.start(),
                        name: None,
                    });
                }
                runs += 1;
                parts.push(Part {
                    range: found.range(),
                    name: Some(name_of(character).into_owned()),
                });
            }
            end = found.end();
        }
        if end < text.len() {
            parts.push(Part {
                range: end..text.len(),
                name: None,
            });
        }
        (parts, text.len())
    }
}

/// The byte offset after at most `units` UTF-16 units.
fn offset_after(text: &str, units: usize) -> usize {
    let mut left = units;
    for (at, character) in text.char_indices() {
        match left.checked_sub(character.len_utf16()) {
            Some(rest) => left = rest,
            None => return at,
        }
    }
    text.len()
}

/// The byte offset where the last `units` UTF-16 units begin.
fn offset_before_end(text: &str, units: usize) -> usize {
    let mut left = units;
    for (at, character) in text.char_indices().rev() {
        match left.checked_sub(character.len_utf16()) {
            Some(rest) => left = rest,
            None => return at + character.len_utf8(),
        }
    }
    0
}

/// `text` with names in place of what a screen would not draw. A very long text is cut in the
/// middle and says so: how it ends is always shown.
#[must_use]
pub fn visible_text(text: &str) -> VisibleText {
    let Some(classes) = CLASSES.as_ref() else {
        return VisibleText {
            text: text.to_owned(),
            marks: Vec::new(),
        };
    };
    let units = text.encode_utf16().count();
    let head_end = if units > MAX_UNITS {
        offset_after(text, MAX_UNITS - TAIL_UNITS)
    } else {
        text.len()
    };
    let mut writer = Writer::default();
    let (head, stop) = classes.scan(&text[..head_end], HEAD_RUNS);
    writer.parts(text, head);
    if stop == text.len() {
        return writer.shown;
    }
    let tail_start = stop.max(offset_before_end(text, TAIL_UNITS));
    let tail_text = &text[tail_start..];
    let (mut tail, _) = classes.scan(tail_text, usize::MAX);
    // Of too many names the last ones stay.
    let named: Vec<usize> = tail
        .iter()
        .enumerate()
        .filter(|(_, part)| part.name.is_some())
        .map(|(index, _)| index)
        .collect();
    if let Some(over) = named.len().checked_sub(TAIL_RUNS + 1) {
        tail.drain(..=named[over]);
    }
    let shown_from = tail_start
        + tail
            .first()
            .map_or(tail_text.len(), |part| part.range.start);
    let hidden = text[stop..shown_from].encode_utf16().count();
    if hidden > 0 {
        let what = if hidden == 1 {
            "1 character in the middle is not shown".to_owned()
        } else {
            format!("{hidden} characters in the middle are not shown")
        };
        writer.plain("\n\n");
        writer.mark(format!("{what}. The text ends with:"));
        writer.plain("\n\n");
    }
    writer.parts(tail_text, tail);
    debug_assert_eq!(writer.shown.end(), (writer.line, writer.column));
    writer.shown
}
