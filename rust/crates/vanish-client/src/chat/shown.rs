//! What a reader sees of a Markdown, and where each letter of it stands in the source.

use std::ops::Range;

use pulldown_cmark::{BlockQuoteKind, CowStr, Event, Options, Parser, Tag};

/// Looking for a selection ends after so many steps: a long text of equal letters would take hours.
const STEPS: usize = 4_000_000;

/// A stretch of the source that is shown as one thing under a name of its own: a file, a chat.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chip {
    pub source: Range<usize>,
    pub label: String,
}

/// A Markdown as it is read.
pub struct Shown<'a> {
    pub(super) source: &'a str,
    pub(super) events: Vec<(Event<'a>, Range<usize>)>,
    /// For the start of an element, where its end is among the events; for others, their own place.
    pub(super) ends: Vec<usize>,
    /// Its words, blocks on lines of their own, without the marks of lists.
    text: String,
    letters: Vec<Letter>,
}

/// A character that is not blank, as a copy of the shown text gives it.
/// Offsets fit in `u32` for any message under 4 GiB; `NO_AT` marks no text span.
const NO_AT: u32 = u32::MAX;

struct Letter {
    c: char,
    source_start: u32,
    source_end: u32,
    at_start: u32,
    at_end: u32,
    /// Where it stands in a copy, in UTF-16 units: near enough to tell equal words apart.
    copied: u32,
    /// A copy may leave out the letters from this one to that: 0 for none.
    skip: u32,
}

fn to_u32(value: usize) -> u32 {
    u32::try_from(value).unwrap_or(u32::MAX)
}

fn fmt_item_mark(number: u64, buf: &mut [u8; 21]) -> &str {
    let mut value = number;
    let mut at = 20;
    loop {
        at -= 1;
        buf[at] = b'0' + (value % 10) as u8;
        value /= 10;
        if value == 0 {
            break;
        }
    }
    buf[20] = b'.';
    std::str::from_utf8(&buf[at..]).unwrap_or(".")
}

fn fmt_u64(mut value: u64, buf: &mut [u8; 20]) -> &str {
    let mut at = 20;
    loop {
        at -= 1;
        buf[at] = b'0' + (value % 10) as u8;
        value /= 10;
        if value == 0 {
            break;
        }
    }
    std::str::from_utf8(&buf[at..]).unwrap_or("0")
}

/// A selection of a text: its first and last letter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Selected {
    first: usize,
    last: usize,
}

impl<'a> Shown<'a> {
    /// `chips` in the order of the source.
    #[must_use]
    pub fn read(source: &'a str, chips: &[Chip], math: bool) -> Self {
        let mut options = Options::ENABLE_TABLES
            | Options::ENABLE_FOOTNOTES
            | Options::ENABLE_STRIKETHROUGH
            | Options::ENABLE_TASKLISTS
            | Options::ENABLE_GFM;
        options.set(Options::ENABLE_MATH, math);
        let mut events = Vec::with_capacity(source.len() / 8 + 16);
        events.extend(Parser::new_ext(source, options).into_offset_iter());
        let mut ends: Vec<usize> = (0..events.len()).collect();
        let mut open = Vec::new();
        for (at, (event, _)) in events.iter().enumerate() {
            match event {
                Event::Start(_) => open.push(at),
                Event::End(_) => {
                    if let Some(start) = open.pop() {
                        ends[start] = at;
                    }
                }
                _ => {}
            }
        }
        let mut reader = Reader {
            source,
            chips,
            covered: 0,
            text: String::with_capacity(source.len()),
            letters: Vec::with_capacity(source.len()),
            copied: 0,
            apart: false,
        };
        if source.len() < NO_AT as usize {
            reader.read(&events, &ends);
        }
        let Reader { text, letters, .. } = reader;
        Self {
            source,
            events,
            ends,
            text,
            letters,
        }
    }

    /// Finds a text that was selected, blanks aside. Of several places the one nearest to `near`,
    /// the place in a copy of the whole text in UTF-16 units.
    #[must_use]
    pub fn find(&self, selected: &str, near: Option<usize>) -> Option<Selected> {
        let wanted: Vec<char> = selected.chars().filter(|c| !c.is_whitespace()).collect();
        let first_wanted = *wanted.first()?;
        let mut steps = STEPS;
        let mut others: Vec<(usize, usize)> = Vec::new();
        let mut best: Option<(usize, Selected)> = None;
        let target = near.unwrap_or(0);
        for first in 0..self.letters.len() {
            if !same(self.letters[first].c, first_wanted) {
                steps = steps.checked_sub(1)?;
                continue;
            }
            let Some(found) = self.matched(first, &wanted, &mut others, &mut steps) else {
                break;
            };
            let Some(last) = found else { continue };
            let off = (self.letters[first].copied as usize).abs_diff(target);
            if best.is_none_or(|(before, _)| off < before) {
                best = Some((off, Selected { first, last }));
            }
        }
        best.map(|(_, selected)| selected)
    }

    /// The last letter of the wanted ones when they begin at `first`. None when it takes too long.
    #[allow(clippy::option_option, reason = "found, not here, given up")]
    fn matched(
        &self,
        first: usize,
        wanted: &[char],
        others: &mut Vec<(usize, usize)>,
        steps: &mut usize,
    ) -> Option<Option<usize>> {
        others.clear();
        let (mut at, mut found) = (first, 0);
        loop {
            *steps = steps.checked_sub(1)?;
            let letter = self.letters.get(at);
            if let Some(skip) = letter.map(|letter| letter.skip as usize)
                && skip > 0
                && at > first
            {
                others.push((skip, found));
            }
            if letter.is_some_and(|letter| same(letter.c, wanted[found])) {
                found += 1;
                if found == wanted.len() {
                    return Some(Some(at));
                }
                at += 1;
            } else if let Some(other) = others.pop() {
                (at, found) = other;
            } else {
                return Some(None);
            }
        }
    }

    pub(super) fn source_of(&self, selected: Selected) -> Range<usize> {
        self.letters[selected.first].source_start as usize
            ..self.letters[selected.last].source_end as usize
    }

    /// The words of a selection: where they stand in the text.
    pub(super) fn words_of(&self, selected: Selected) -> Option<Range<usize>> {
        let mut letters = self.letters[selected.first..=selected.last]
            .iter()
            .filter(|letter| letter.at_start != NO_AT)
            .map(|letter| letter.at_start as usize..letter.at_end as usize);
        let first = letters.next()?;
        Some(first.start..letters.next_back().unwrap_or(first).end)
    }

    pub(super) fn text(&self) -> &str {
        &self.text
    }
}

/// The marks of a list differ by its depth.
fn same(shown: char, selected: char) -> bool {
    shown == selected || shown == '•' && matches!(selected, '◦' | '▪' | '☐' | '☑')
}

struct Reader<'a, 'c> {
    source: &'a str,
    /// Those that are still to come.
    chips: &'c [Chip],
    /// The source is read up to here: the rest of a chip is not shown.
    covered: usize,
    text: String,
    letters: Vec<Letter>,
    copied: usize,
    /// The next word stands on a line of its own.
    apart: bool,
}

impl<'a> Reader<'a, '_> {
    fn read(&mut self, events: &[(Event<'a>, Range<usize>)], ends: &[usize]) {
        // The number of the next item of each open list.
        let mut lists: Vec<Option<u64>> = Vec::new();
        let mut notes: Vec<&CowStr> = Vec::new();
        let mut at = 0;
        while let Some((event, range)) = events.get(at) {
            let end = ends[at];
            at += 1;
            match event {
                Event::Start(tag) => {
                    if !inline(tag) {
                        self.apart = true;
                    }
                    match tag {
                        Tag::List(start) => lists.push(*start),
                        Tag::Item => {
                            let mut buf = [0u8; 21];
                            let mark = match lists.last_mut() {
                                Some(Some(number)) => {
                                    *number += 1;
                                    fmt_item_mark(*number - 1, &mut buf)
                                }
                                _ => "•",
                            };
                            self.extra(mark, range.start..range.start + 1);
                        }
                        Tag::BlockQuote(Some(kind)) => {
                            self.extra(title(*kind), range.start..range.start + 1);
                        }
                        Tag::CodeBlock(_) => {
                            let from = self.letters.len();
                            for (event, range) in &events[at..end] {
                                if let Event::Text(text) = event {
                                    self.words(text, range.clone());
                                }
                            }
                            self.may_miss(from);
                            at = end;
                        }
                        Tag::Image { .. } => {
                            if !self.chip(range) {
                                let from = self.letters.len();
                                for (event, range) in &events[at..end] {
                                    if let Event::Text(text) = event {
                                        self.letters_of(text, range, None);
                                    }
                                }
                                self.may_miss(from);
                            }
                            at = end;
                        }
                        Tag::Link { .. } => {
                            self.chip(range);
                        }
                        _ => {}
                    }
                }
                Event::End(tag) => {
                    use pulldown_cmark::TagEnd as End;
                    match tag {
                        End::List(_) => {
                            lists.pop();
                        }
                        End::Emphasis
                        | End::Strong
                        | End::Strikethrough
                        | End::Superscript
                        | End::Subscript
                        | End::Link
                        | End::Image => continue,
                        _ => {}
                    }
                    self.apart = true;
                }
                Event::Text(text) => self.words(text, range.clone()),
                Event::Code(text) => {
                    if !self.chip(range) {
                        let inside = self.source[range.clone()]
                            .find(&**text)
                            .map(|from| range.start + from..range.start + from + text.len());
                        self.words(text, inside.unwrap_or_else(|| range.clone()));
                    }
                }
                Event::InlineMath(tex) => self.formula(&format!("${tex}$"), range),
                Event::DisplayMath(tex) => self.formula(&format!("$${tex}$$"), range),
                Event::Html(_) => self.markup(range.clone()),
                Event::InlineHtml(tag) => {
                    if tag.starts_with("<br") {
                        self.apart = true;
                    }
                }
                Event::FootnoteReference(label) => {
                    let known = notes.iter().position(|note| *note == label);
                    let number = known.unwrap_or_else(|| {
                        notes.push(label);
                        notes.len() - 1
                    });
                    let mut buf = [0u8; 20];
                    self.extra(fmt_u64(number as u64 + 1, &mut buf), range.clone());
                }
                Event::SoftBreak => {
                    if !self.text.is_empty() {
                        self.text.push('\n');
                        self.copied += 1;
                    }
                }
                Event::HardBreak | Event::Rule => self.apart = true,
                Event::TaskListMarker(_) => {}
            }
        }
    }

    /// Shown words; `range` is where they stand in the source, exactly so or written otherwise.
    fn words(&mut self, words: &str, range: Range<usize>) {
        let exact = self.source.get(range.clone()) == Some(words);
        let mut from = range.start;
        loop {
            from = from.max(self.covered);
            if from >= range.end {
                return;
            }
            while let [passed, rest @ ..] = self.chips
                && passed.source.end <= from
            {
                self.chips = rest;
            }
            let next = self
                .chips
                .first()
                .map(|chip| chip.source.clone())
                .filter(|chip| chip.start < range.end && (exact || chip.start <= from));
            let to = next.as_ref().map_or(range.end, |chip| chip.start.max(from));
            if from < to {
                self.line();
                let shown = if exact { &self.source[from..to] } else { words };
                let start = self.text.len();
                self.text.push_str(shown);
                self.letters_of(shown, &(from..to), Some(start));
            }
            let Some(chip) = next else { return };
            self.chip(&chip);
            from = to;
        }
    }

    /// Shows the chip that begins here. False when there is none.
    fn chip(&mut self, range: &Range<usize>) -> bool {
        let Some(chip) = self
            .chips
            .iter()
            .find(|chip| chip.source.end > range.start)
            .filter(|chip| chip.source.start == range.start && self.covered <= range.start)
        else {
            return self.covered > range.start;
        };
        self.line();
        let start = self.text.len();
        self.text.push_str(&chip.label);
        // A copy has what the chip was made from.
        let place = start..self.text.len();
        for c in self.source[chip.source.clone()].chars() {
            self.letter(c, chip.source.clone(), Some(place.clone()));
        }
        self.covered = chip.source.end;
        true
    }

    fn line(&mut self) {
        if self.apart && !self.text.is_empty() {
            self.text.push('\n');
            self.copied += 1;
        }
        self.apart = false;
    }

    /// `start`: where the words begin in the text.
    fn letters_of(&mut self, words: &str, range: &Range<usize>, start: Option<usize>) {
        let exact = range.len() == words.len();
        for (at, c) in words.char_indices() {
            let source = if exact {
                range.start + at..range.start + at + c.len_utf8()
            } else {
                range.clone()
            };
            self.letter(
                c,
                source,
                start.map(|start| start + at..start + at + c.len_utf8()),
            );
        }
    }

    fn letter(&mut self, c: char, source: Range<usize>, at: Option<Range<usize>>) {
        if !c.is_whitespace() {
            let (at_start, at_end) = match at {
                Some(at) => (to_u32(at.start), to_u32(at.end)),
                None => (NO_AT, NO_AT),
            };
            self.letters.push(Letter {
                c,
                source_start: to_u32(source.start),
                source_end: to_u32(source.end),
                at_start,
                at_end,
                copied: to_u32(self.copied),
                skip: 0,
            });
        }
        self.copied += c.len_utf16();
    }

    /// Letters that are no words of the text and that a copy may lack.
    fn extra(&mut self, letters: &str, source: Range<usize>) {
        let from = self.letters.len();
        for c in letters.chars() {
            self.letter(c, source.clone(), None);
        }
        self.copied += 1;
        self.may_miss(from);
    }

    fn formula(&mut self, tex: &str, range: &Range<usize>) {
        let from = self.letters.len();
        self.words(tex, range.clone());
        self.may_miss(from);
    }

    /// The words between the tags of a piece of HTML.
    fn markup(&mut self, range: Range<usize>) {
        let mut at = range.start;
        while at < range.end {
            let rest = &self.source[at..range.end];
            let words = rest.find('<').unwrap_or(rest.len());
            if words > 0 {
                let from = self.letters.len();
                self.words(&rest[..words], at..at + words);
                self.may_miss(from);
            }
            let tag = rest[words..]
                .find('>')
                .map_or(rest.len(), |end| words + end + 1);
            self.apart = true;
            at += tag;
        }
    }

    fn may_miss(&mut self, from: usize) {
        let to = to_u32(self.letters.len());
        if let Some(first) = self.letters.get_mut(from) {
            first.skip = to;
        }
    }
}

/// Whether an element stands in a line of text.
pub(super) fn inline(tag: &Tag) -> bool {
    matches!(
        tag,
        Tag::Emphasis
            | Tag::Strong
            | Tag::Strikethrough
            | Tag::Superscript
            | Tag::Subscript
            | Tag::Link { .. }
            | Tag::Image { .. }
    )
}

pub(super) fn title(kind: BlockQuoteKind) -> &'static str {
    match kind {
        BlockQuoteKind::Note => "Note",
        BlockQuoteKind::Tip => "Tip",
        BlockQuoteKind::Important => "Important",
        BlockQuoteKind::Warning => "Warning",
        BlockQuoteKind::Caution => "Caution",
    }
}
