//! Search over the messages of all chats: the index finds candidates, the words of each are graded
//! as written, one hit per thread, best threads first.

use std::borrow::Cow;
use std::collections::HashMap;

use serde::Deserialize;
use unicode_normalization::UnicodeNormalization as _;
use unicode_normalization::char::{decompose_canonical, is_combining_mark};
use unicode_segmentation::UnicodeSegmentation as _;
use vanish_contracts::{
    DateTimeUtc, MessageId, OrchestrationThreadSearchMatch as Match,
    OrchestrationThreadSearchSource as Source, OrchestrationV2Actor,
    OrchestrationV2LatestVisibleMessageSummaryRole as Role,
    OrchestrationV2SearchThreadsResult as SearchResult, OrchestrationV2ThreadOpens, ProjectId,
    ThreadId,
};
use vanish_db::rusqlite::{Connection, OptionalExtension as _, types::Value};

use super::text::{fold_apostrophes, is_cjk_word, readable_text, without_webhook_token};
use crate::model::Error;

/// Messages that may match which one search grades at most.
const HIT_LIMIT: usize = 2000;
const CANDIDATE_LIMIT: usize = 10_000;
/// Messages read when the index cannot serve the query.
const SCAN_LIMIT: usize = 20_000;
/// The most whitespace between two words of an exact query.
const EXACT_PHRASE_GAP: usize = 16;
const PHRASE_BONUS: f64 = 0.25;
const NEAR_BONUS: f64 = 0.1;
/// About what a result row shows.
const NEAR_SPAN: usize = 60;
/// A word shorter than this must start a word: "fts" is not in "drafts".
const WORD_START_LENGTH: usize = 4;
const PREFIX: f64 = 0.8;
const MID_WORD: f64 = 0.3;
/// In UTF-16 units, as clients measure.
const SNIPPET_LENGTH: usize = 240;
const SNIPPET_LEAD: usize = 24;
const DAY_MILLIS: f64 = 86_400_000.0;
const HALF_LIFE: f64 = 14.0 * DAY_MILLIS;

fn is_accent(c: char) -> bool {
    matches!(c, '\u{300}'..='\u{36f}' | '\u{1ab0}'..='\u{1aff}' | '\u{1dc0}'..='\u{1dff}'
        | '\u{fe20}'..='\u{fe2f}')
}

fn is_alnum(c: char) -> bool {
    c.is_alphanumeric() && !is_combining_mark(c)
}

/// Emoji and other symbols can be searched for, so they start words too.
fn is_symbol(c: char) -> bool {
    matches!(c, '\u{2190}'..='\u{2bff}' | '\u{1f000}'..='\u{1faff}' | '©' | '®' | '°')
}

fn is_cjk(c: char) -> bool {
    matches!(c, '\u{3040}'..='\u{30ff}' | '\u{3400}'..='\u{4dbf}' | '\u{4e00}'..='\u{9fff}'
        | '\u{f900}'..='\u{faff}')
}

/// Lower case, one character for one.
fn lower(c: char) -> char {
    let mut mapped = c.to_lowercase();
    match (mapped.next(), mapped.next()) {
        (Some(one), None) => one,
        _ => c,
    }
}

/// Lower case without Latin accents, one character for one.
fn fold(c: char) -> char {
    if c.is_ascii() {
        return c.to_ascii_lowercase();
    }
    let mut base = None;
    let mut only_accents = true;
    decompose_canonical(c, |part| match base {
        None => base = Some(part),
        Some(_) => only_accents &= is_accent(part),
    });
    match base {
        Some(base) if only_accents && base.is_ascii_alphabetic() => base.to_ascii_lowercase(),
        _ => lower(c),
    }
}

fn straight(c: char) -> char {
    if matches!(c, '‘' | '’') { '\'' } else { c }
}

/// A message text as characters, and as matching reads them. Buffers are reused across rows.
#[derive(Default)]
struct Text {
    chars: Vec<char>,
    plain: Vec<char>,
    folded: Vec<char>,
    ascii_lower: String,
    ascii: bool,
}

impl Text {
    #[cfg(test)]
    fn new(text: &str) -> Self {
        let mut out = Self::default();
        out.load_unicode(text);
        out
    }

    fn load_unicode(&mut self, text: &str) {
        self.chars.clear();
        self.plain.clear();
        self.folded.clear();
        self.chars.extend(text.chars());
        if text.is_ascii() {
            self.ascii = true;
            self.plain
                .extend(self.chars.iter().map(char::to_ascii_lowercase));
        } else {
            self.ascii = false;
            self.plain
                .extend(self.chars.iter().map(|c| straight(lower(*c))));
            self.folded
                .extend(self.chars.iter().map(|c| straight(fold(*c))));
        }
    }

    fn lower_ascii<'a>(&'a mut self, raw: &'a str) -> &'a str {
        if raw.bytes().all(|b| !b.is_ascii_uppercase()) {
            return raw;
        }
        self.ascii_lower.clear();
        self.ascii_lower.reserve(raw.len());
        self.ascii_lower
            .extend(raw.bytes().map(|b| char::from(b.to_ascii_lowercase())));
        &self.ascii_lower
    }

    fn is_ascii(&self) -> bool {
        self.ascii
    }

    fn folded(&self) -> &[char] {
        if self.ascii {
            &self.plain
        } else {
            &self.folded
        }
    }

    fn at(&self, index: usize) -> char {
        self.chars.get(index).copied().unwrap_or('\0')
    }

    fn accent(&self, index: usize) -> bool {
        is_accent(self.at(index))
    }

    fn accents_end(&self, mut index: usize) -> usize {
        while self.accent(index) {
            index += 1;
        }
        index
    }

    fn accents_start(&self, mut index: usize) -> usize {
        while index > 0 && self.accent(index) {
            index -= 1;
        }
        index
    }

    /// The one rule for where a word starts: after a non-letter, at a camel case or digit
    /// boundary, or at any Chinese or Japanese character.
    fn is_word_start(before: char, previous: char, c: char, next: char) -> bool {
        let after_apostrophe = matches!(previous, '\'' | '’') && is_alnum(before);
        let continues =
            is_alnum(previous) || (is_combining_mark(previous) && is_alnum(c) && !is_spaceless(c));
        (is_alnum(c) || is_symbol(c))
            && !after_apostrophe
            && (previous == '\0'
                || !continues
                || (previous.is_lowercase() && c.is_uppercase())
                || (previous.is_uppercase() && c.is_uppercase() && next.is_lowercase())
                || previous.is_numeric() != c.is_numeric()
                || is_cjk(c))
    }

    fn starts_word(&self, index: usize) -> bool {
        let c = self.at(index);
        // A word that opens with punctuation (such as ".ts") brings its own boundary.
        if !is_alnum(c) && !is_symbol(c) {
            return true;
        }
        let (previous, before) = if index == 0 {
            ('\0', '\0')
        } else {
            let previous = self.accents_start(index - 1);
            let before = if previous == 0 {
                '\0'
            } else {
                self.at(self.accents_start(previous - 1))
            };
            (self.at(previous), before)
        };
        Self::is_word_start(before, previous, c, self.at(self.accents_end(index + 1)))
    }

    /// A vowel sign, or a joiner before a letter, continues the word.
    fn marks_continue(&self, index: usize) -> bool {
        let c = self.at(index);
        (is_combining_mark(c) && !is_accent(c) && !matches!(c, '\u{fe00}'..='\u{fe0f}'))
            || (matches!(c, '\u{200c}' | '\u{200d}') && is_alnum(self.at(index + 1)))
    }

    fn ends_word(&self, end: usize) -> bool {
        let length = self.chars.len();
        if !self.accent(end) && (end == 0 || !self.accent(end - 1)) {
            return end >= length
                || (!self.marks_continue(end)
                    && (!is_alnum(self.at(end)) || self.starts_word(end)));
        }
        let mut start = end;
        while start > 0 && self.accent(start - 1) {
            start -= 1;
        }
        let after = self.accents_end(end);
        if after >= length {
            return true;
        }
        if self.marks_continue(after) {
            return false;
        }
        let next = self.at(after);
        let back = |by: usize| start.checked_sub(by).map_or('\0', |at| self.at(at));
        !is_alnum(next)
            || Self::is_word_start(back(2), back(1), next, self.at(self.accents_end(after + 1)))
    }

    /// Whether the hit sits past the start of a hex id: "cafe" in "7cafe52bb8".
    fn inside_hex(&self, index: usize, end: usize) -> bool {
        let mut start = index;
        while start > 0 && is_alnum(self.at(start - 1)) {
            start -= 1;
        }
        let mut stop = end;
        while stop < self.chars.len() && is_alnum(self.at(stop)) {
            stop += 1;
        }
        let run = self.chars.get(start..stop).unwrap_or_default();
        start < index
            && run.len() >= 7
            && run.iter().all(char::is_ascii_hexdigit)
            && run.iter().any(char::is_ascii_digit)
    }

    /// Where `token` ends when it starts at `start` of `searched`. With `accents`, marks on its
    /// letters are read over.
    fn token_end(
        &self,
        searched: &[char],
        start: usize,
        token: &[char],
        accents: bool,
    ) -> Option<usize> {
        let mut at = start;
        for (index, expected) in token.iter().enumerate() {
            if accents && index > 0 && is_alnum(self.at(at.saturating_sub(1))) {
                at = self.accents_end(at);
            }
            if searched.get(at) != Some(expected) {
                return None;
            }
            at += 1;
        }
        Some(at)
    }

    /// The places `token` sits best: as a whole word, else a word start, else inside a word.
    fn find(
        &self,
        searched: &[char],
        token: &[char],
        accents: bool,
        first: bool,
    ) -> Option<(f64, Vec<usize>)> {
        let mut quality = 0.0;
        let mut at = Vec::new();
        let head = *token.first()?;
        for index in 0..searched.len() {
            if searched.get(index) != Some(&head) {
                continue;
            }
            let Some(end) = self.token_end(searched, index, token, accents) else {
                continue;
            };
            if self.inside_hex(index, end) {
                continue;
            }
            let found = if !self.starts_word(index) {
                MID_WORD
            } else if self.ends_word(end) {
                1.0
            } else {
                PREFIX
            };
            if found > quality {
                quality = found;
                at = vec![index];
                if first && quality >= 1.0 {
                    break;
                }
            } else if !first && found >= quality {
                at.push(index);
            }
        }
        (!at.is_empty()).then_some((quality, at))
    }

    /// Where the words stand side by side as whole words within a paragraph.
    fn phrase(&self, searched: &[char], words: &[Vec<char>], exact: bool) -> Option<usize> {
        'start: for start in 0..searched.len() {
            let mut at = start;
            for (index, word) in words.iter().enumerate() {
                if index > 0 {
                    at = self.accents_end(at);
                    let gap = searched
                        .get(at..)
                        .unwrap_or_default()
                        .iter()
                        .take_while(|c| c.is_whitespace());
                    let (count, lines) = gap.fold((0, 0), |(count, lines), c| {
                        (count + 1, lines + usize::from(*c == '\n'))
                    });
                    if count == 0 || lines > 1 || (exact && count > EXACT_PHRASE_GAP) {
                        continue 'start;
                    }
                    at += count;
                }
                match self.token_end(searched, at, word, true) {
                    Some(end) => at = end,
                    None => continue 'start,
                }
            }
            if self.starts_word(start) && self.ends_word(self.accents_end(at)) {
                return Some(start);
            }
        }
        None
    }
}

fn is_ascii_word_start(before: u8, previous: u8, c: u8, next: u8) -> bool {
    let after_apostrophe = previous == b'\'' && before.is_ascii_alphanumeric();
    c.is_ascii_alphanumeric()
        && !after_apostrophe
        && (previous == 0
            || !previous.is_ascii_alphanumeric()
            || (previous.is_ascii_lowercase() && c.is_ascii_uppercase())
            || (previous.is_ascii_uppercase()
                && c.is_ascii_uppercase()
                && next.is_ascii_lowercase())
            || previous.is_ascii_digit() != c.is_ascii_digit())
}

fn ascii_starts_word(raw: &[u8], index: usize) -> bool {
    let c = raw.get(index).copied().unwrap_or(0);
    if !c.is_ascii_alphanumeric() {
        return true;
    }
    let previous = index
        .checked_sub(1)
        .and_then(|i| raw.get(i))
        .copied()
        .unwrap_or(0);
    let before = index
        .checked_sub(2)
        .and_then(|i| raw.get(i))
        .copied()
        .unwrap_or(0);
    let next = raw.get(index + 1).copied().unwrap_or(0);
    is_ascii_word_start(before, previous, c, next)
}

fn ascii_ends_word(raw: &[u8], end: usize) -> bool {
    match raw.get(end) {
        None => true,
        Some(&next) => !next.is_ascii_alphanumeric() || ascii_starts_word(raw, end),
    }
}

fn ascii_inside_hex(raw: &[u8], index: usize, end: usize) -> bool {
    let mut start = index;
    while start > 0 && raw[start - 1].is_ascii_alphanumeric() {
        start -= 1;
    }
    let mut stop = end;
    while stop < raw.len() && raw[stop].is_ascii_alphanumeric() {
        stop += 1;
    }
    let run = &raw[start..stop];
    start < index
        && run.len() >= 7
        && run.iter().all(u8::is_ascii_hexdigit)
        && run.iter().any(u8::is_ascii_digit)
}

fn ascii_find(raw: &[u8], lower: &str, needle: &str, first: bool) -> Option<(f64, Vec<usize>)> {
    if needle.is_empty() {
        return None;
    }
    let mut quality = 0.0;
    let mut at = Vec::new();
    let mut offset = 0;
    while let Some(rel) = lower.get(offset..).and_then(|tail| tail.find(needle)) {
        let index = offset + rel;
        let end = index + needle.len();
        offset = index + 1;
        if ascii_inside_hex(raw, index, end) {
            continue;
        }
        let found = if !ascii_starts_word(raw, index) {
            MID_WORD
        } else if ascii_ends_word(raw, end) {
            1.0
        } else {
            PREFIX
        };
        if found > quality {
            quality = found;
            at.clear();
            at.push(index);
            if first && quality >= 1.0 {
                break;
            }
        } else if !first && found >= quality {
            at.push(index);
        }
    }
    (!at.is_empty()).then_some((quality, at))
}

fn ascii_phrase(raw: &[u8], lower: &str, words: &[String], exact: bool) -> Option<usize> {
    let first = words.first()?;
    let rest = &words[1..];
    let bytes = lower.as_bytes();
    let mut offset = 0;
    'start: while let Some(rel) = lower
        .get(offset..)
        .and_then(|tail| tail.find(first.as_str()))
    {
        let start = offset + rel;
        offset = start + 1;
        if !ascii_starts_word(raw, start) {
            continue;
        }
        let mut at = start + first.len();
        for word in rest {
            let mut count = 0_usize;
            let mut lines = 0_usize;
            while let Some(&b) = bytes.get(at + count) {
                if !b.is_ascii_whitespace() {
                    break;
                }
                lines += usize::from(b == b'\n');
                count += 1;
            }
            if count == 0 || lines > 1 || (exact && count > EXACT_PHRASE_GAP) {
                continue 'start;
            }
            at += count;
            if bytes.get(at..at + word.len()) != Some(word.as_bytes()) {
                continue 'start;
            }
            at += word.len();
        }
        if ascii_ends_word(raw, at) {
            return Some(start);
        }
    }
    None
}

fn is_spaceless(c: char) -> bool {
    matches!(c, '\u{e00}'..='\u{eff}' | '\u{1000}'..='\u{109f}' | '\u{1780}'..='\u{17ff}')
}

fn is_quote_or_space(c: char) -> bool {
    matches!(c, '"' | '\'' | '`' | '“' | '”' | '‘' | '’') || c.is_whitespace()
}

struct Token {
    plain: Vec<char>,
    plain_ascii: Option<String>,
    folded: Vec<char>,
    folded_ascii: Option<String>,
    ascii: bool,
    /// Long enough to search with: it grades the match.
    grades: bool,
}

struct Query {
    /// The long words first, then the short ones.
    tokens: Vec<Token>,
    long: Vec<String>,
    /// Every word in the order typed, for finding them together.
    words: Vec<Vec<char>>,
    words_ascii: Option<Vec<String>>,
    folded_words: Vec<Vec<char>>,
    folded_words_ascii: Option<Vec<String>>,
    exact: bool,
    ascii: bool,
}

fn ascii_words(words: &[Vec<char>]) -> Option<Vec<String>> {
    if words.len() <= 1
        || words
            .iter()
            .any(|w| w.is_empty() || w.iter().any(|c| !c.is_ascii()))
    {
        return None;
    }
    Some(words.iter().map(|w| w.iter().collect::<String>()).collect())
}

impl Query {
    fn new(query: &str) -> Self {
        let trimmed = query.trim();
        let quote = |c: Option<char>| matches!(c, Some('"' | '“' | '”'));
        let exact = trimmed.chars().count() > 2
            && quote(trimmed.chars().next())
            && quote(trimmed.chars().next_back());
        let normalized: String = fold_apostrophes(query.trim_matches(is_quote_or_space))
            .nfc()
            .collect::<String>()
            .to_lowercase();
        let words: Vec<&str> = normalized.split_whitespace().collect();
        let searchable = |word: &str| {
            let length = word.chars().count();
            length >= 3
                || (length == 2
                    && word
                        .chars()
                        .any(|c| is_cjk(c) || matches!(c, '\u{ac00}'..='\u{d7af}')))
        };
        let token = |word: &str, grades: bool| {
            let plain: Vec<char> = word.chars().collect();
            let folded: Vec<char> = word.chars().map(fold).filter(|c| !is_accent(*c)).collect();
            let plain_ascii = word.is_ascii().then(|| word.to_owned());
            let folded_ascii = (!folded.is_empty() && folded.iter().all(char::is_ascii))
                .then(|| folded.iter().collect());
            Token {
                plain,
                plain_ascii,
                folded,
                folded_ascii,
                ascii: word.is_ascii(),
                grades,
            }
        };
        let long = words.iter().filter(|word| searchable(word));
        let short = words.iter().filter(|word| !searchable(word));
        let word_chars: Vec<Vec<char>> = words.iter().map(|word| word.chars().collect()).collect();
        let folded_chars: Vec<Vec<char>> = words
            .iter()
            .map(|word| word.chars().map(fold).filter(|c| !is_accent(*c)).collect())
            .collect();
        let words_ascii = ascii_words(&word_chars);
        let folded_words_ascii = ascii_words(&folded_chars);
        Self {
            tokens: long
                .clone()
                .map(|word| token(word, true))
                .chain(short.map(|word| token(word, false)))
                .collect(),
            long: long.map(|word| (*word).to_owned()).collect(),
            words: word_chars,
            words_ascii,
            folded_words: folded_chars,
            folded_words_ascii,
            exact,
            ascii: query.is_ascii(),
        }
    }

    fn together(&self, text: &Text) -> Option<usize> {
        let whole = |words: &[Vec<char>]| words.len() > 1 && words.iter().all(|w| !w.is_empty());
        if !whole(&self.words) {
            return None;
        }
        text.phrase(&text.plain, &self.words, self.exact)
            .or_else(|| {
                let folds = !(self.ascii && text.is_ascii()) && whole(&self.folded_words);
                folds
                    .then(|| text.phrase(text.folded(), &self.folded_words, self.exact))
                    .flatten()
            })
    }

    fn together_ascii(&self, raw: &[u8], lower: &str) -> Option<usize> {
        if let Some(words) = &self.words_ascii
            && let Some(start) = ascii_phrase(raw, lower, words, self.exact)
        {
            return Some(start);
        }
        if !self.ascii
            && let Some(words) = &self.folded_words_ascii
        {
            return ascii_phrase(raw, lower, words, self.exact);
        }
        None
    }

    fn grade_ascii(&self, raw: &str, text: &mut Text) -> Option<(f64, usize)> {
        let raw_bytes = raw.as_bytes();
        let lower = text.lower_ascii(raw);
        let mut quality: f64 = 1.0;
        let mut positions = Vec::with_capacity(self.tokens.len());
        let single = self.tokens.len() == 1;
        for token in &self.tokens {
            let mut found = token
                .plain_ascii
                .as_deref()
                .and_then(|needle| ascii_find(raw_bytes, lower, needle, single));
            if found.as_ref().is_none_or(|(quality, _)| *quality < 1.0)
                && !token.ascii
                && let Some(needle) = token.folded_ascii.as_deref()
                && let Some(folded) = ascii_find(raw_bytes, lower, needle, single)
                && found
                    .as_ref()
                    .is_none_or(|(quality, _)| folded.0 >= *quality)
            {
                found = Some(folded);
            }
            let (found, at) = found?;
            if found <= MID_WORD && token.plain.len() < WORD_START_LENGTH {
                return None;
            }
            if token.grades {
                quality = quality.min(found);
            }
            positions.push(at);
        }
        if let Some(start) = self.together_ascii(raw_bytes, lower) {
            return Some((quality + PHRASE_BONUS, start));
        }
        if self.exact && (self.words.len() > 1 || quality < 1.0) {
            return None;
        }
        let (start, length) = shortest_span(&positions);
        let long = self.long.len();
        let near = long > 1 && length <= NEAR_SPAN;
        let start = if long < self.words.len() && long > 0 && length > NEAR_SPAN {
            shortest_span(positions.get(..long).unwrap_or_default()).0
        } else {
            start
        };
        Some((if near { quality + NEAR_BONUS } else { quality }, start))
    }

    fn grade_text(&self, raw: &str, text: &mut Text) -> Option<(f64, usize)> {
        if raw.is_ascii() {
            return self.grade_ascii(raw, text);
        }
        text.load_unicode(raw);
        self.grade(text)
    }

    /// The quality of a message and where its snippet should start, or `None` when a word is
    /// missing or a short one never starts a word.
    fn grade(&self, text: &Text) -> Option<(f64, usize)> {
        let mut quality: f64 = 1.0;
        let mut positions = Vec::with_capacity(self.tokens.len());
        let single = self.tokens.len() == 1;
        for token in &self.tokens {
            let mut found = text.find(&text.plain, &token.plain, false, single);
            if found.as_ref().is_none_or(|(quality, _)| *quality < 1.0)
                && !token.folded.is_empty()
                && !(token.ascii && text.is_ascii())
                && let Some(folded) = text.find(text.folded(), &token.folded, true, single)
                && found
                    .as_ref()
                    .is_none_or(|(quality, _)| folded.0 >= *quality)
            {
                found = Some(folded);
            }
            let (found, at) = found?;
            if found <= MID_WORD && token.plain.len() < WORD_START_LENGTH {
                return None;
            }
            if token.grades {
                quality = quality.min(found);
            }
            positions.push(at);
        }
        if let Some(start) = self.together(text) {
            return Some((quality + PHRASE_BONUS, start));
        }
        if self.exact && (self.words.len() > 1 || quality < 1.0) {
            return None;
        }
        let (start, length) = shortest_span(&positions);
        let long = self.long.len();
        let near = long > 1 && length <= NEAR_SPAN;
        // A short word far from the rest would push the others out of the snippet.
        let start = if long < self.words.len() && long > 0 && length > NEAR_SPAN {
            shortest_span(positions.get(..long).unwrap_or_default()).0
        } else {
            start
        };
        Some((if near { quality + NEAR_BONUS } else { quality }, start))
    }
}

/// The shortest stretch holding one place of each word: its start and length.
fn shortest_span(places: &[Vec<usize>]) -> (usize, usize) {
    let mut hits: Vec<(usize, usize)> = places
        .iter()
        .enumerate()
        .flat_map(|(word, at)| at.iter().map(move |index| (*index, word)))
        .collect();
    hits.sort_unstable();
    let mut counts = vec![0_usize; places.len()];
    let mut covered = 0;
    let mut best = (hits.first().map_or(0, |hit| hit.0), usize::MAX);
    let mut left = 0;
    for &(index, word) in &hits {
        let Some(count) = counts.get_mut(word) else {
            continue;
        };
        *count += 1;
        covered += usize::from(*count == 1);
        while covered == places.len() {
            let Some(&(first, first_word)) = hits.get(left) else {
                break;
            };
            if index - first < best.1 {
                best = (first, index - first);
            }
            if let Some(count) = counts.get_mut(first_word) {
                *count -= 1;
                covered -= usize::from(*count == 0);
            }
            left += 1;
        }
    }
    best
}

/// The text without the bold and code marks a thread hides.
fn without_marks(text: &str) -> String {
    text.split("\n\n")
        .map(|paragraph| {
            let mut paragraph = paragraph.to_owned();
            for mark in ["**", "```", "`"] {
                let pairs = paragraph.matches(mark).count() / 2 * 2;
                // An unmatched mark is literal text.
                paragraph = paragraph.replacen(mark, "", pairs);
            }
            paragraph
        })
        .collect::<Vec<_>>()
        .join("\n\n")
}

/// The longest prefix of whole graphemes that is at most `limit` UTF-16 units.
fn clip(text: &str, limit: usize) -> &str {
    let mut units = 0;
    for (at, grapheme) in text.grapheme_indices(true) {
        units += grapheme.encode_utf16().count();
        if units > limit {
            return text.get(..at).unwrap_or(text);
        }
    }
    text
}

/// Up to 240 characters starting a few words before the match at character `offset`.
fn snippet(text: &str, offset: usize) -> String {
    let matched = text
        .char_indices()
        .nth(offset)
        .map_or(text.len(), |(at, _)| at);
    let before = text.get(..matched).unwrap_or(text);
    let mut start = before
        .char_indices()
        .rev()
        .take(SNIPPET_LEAD)
        .last()
        .map_or(matched, |(at, _)| at);
    if start > 0
        && let Some(space) = text
            .get(start..matched)
            .and_then(|lead| lead.find(char::is_whitespace))
    {
        start += space;
        start += text
            .get(start..)
            .and_then(|rest| rest.chars().next())
            .map_or(0, char::len_utf8);
    }
    // Between characters, not inside a joined emoji or before a detached mark.
    let line = text
        .get(..start)
        .and_then(|head| head.rfind('\n'))
        .map_or(0, |at| at + 1);
    if let Some((at, grapheme)) = text
        .get(line..)
        .into_iter()
        .flat_map(|rest| rest.grapheme_indices(true))
        .map(|(at, grapheme)| (line + at, grapheme))
        .take_while(|(at, _)| *at < start)
        .last()
        && at + grapheme.len() > start
    {
        start = if at + grapheme.len() <= matched {
            at + grapheme.len()
        } else {
            at
        };
    }
    let rest = text.get(start..).unwrap_or_default();
    // Collapsing whitespace shortens the text, so read more of it.
    let raw = clip(rest, SNIPPET_LENGTH * 2);
    let shown = without_marks(raw)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let cut = clip(&shown, SNIPPET_LENGTH - 2);
    let more = cut.len() < shown.len() || raw.len() < rest.len();
    let head = if start > 0 { "…" } else { "" };
    let tail = if more { "…" } else { "" };
    format!("{head}{cut}{tail}")
}

fn decode_borrowed<'a, T: Deserialize<'a>>(body: &'a str) -> Result<T, Error> {
    serde_json::from_str(body).map_err(|error| Error::StoredRecord {
        table: "message",
        cause: error.to_string(),
    })
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SearchMessage<'a> {
    #[serde(borrow)]
    id: Cow<'a, str>,
    #[serde(borrow)]
    thread_id: Cow<'a, str>,
    #[serde(default, borrow)]
    run_id: Option<Cow<'a, str>>,
    role: Role,
    #[serde(borrow)]
    text: Cow<'a, str>,
    streaming: bool,
    created_at: DateTimeUtc,
}

#[derive(Deserialize)]
struct SnippetMessage<'a> {
    #[serde(borrow)]
    text: Cow<'a, str>,
}

struct Hit {
    order: usize,
    rowid: i64,
    project_id: ProjectId,
    message_id: MessageId,
    thread_id: ThreadId,
    created_at: DateTimeUtc,
    user: bool,
    quality: f64,
    offset: usize,
    hits: i64,
}

/// Whether thread search may show this message: not an answer inside a question card, nor one of a
/// turn that was rolled back or stopped before it ran.
fn shown(
    conn: &Connection,
    message: &SearchMessage<'_>,
    runs: &mut HashMap<String, Option<(String, bool)>>,
) -> Result<bool, Error> {
    if message.id.starts_with("async-answer:") {
        return Ok(false);
    }
    let Some(run_id) = message.run_id.as_deref() else {
        return Ok(true);
    };
    let run = match runs.get(run_id) {
        Some(run) => run.clone(),
        None => {
            let found = conn
                .prepare_cached(
                    "SELECT json_extract(body, '$.status'),
                       json_extract(body, '$.startedAt') IS NOT NULL
                     FROM runs WHERE id = ?1",
                )?
                .query_row([run_id], |row| Ok((row.get(0)?, row.get(1)?)))
                .optional()?;
            runs.insert(run_id.to_owned(), found.clone());
            found
        }
    };
    let Some((status, started)) = run else {
        return Ok(true);
    };
    if status != "cancelled" {
        return Ok(status != "rolled_back");
    }
    Ok(conn
        .prepare_cached(
            "SELECT EXISTS (SELECT 1 FROM items WHERE thread_id = ?1
               AND json_extract(body, '$.messageId') = ?2
               AND type IN ('user_message', 'assistant_message') AND run_id = ?3
               AND (json_extract(body, '$.inputIntent') IS NOT 'queued_turn' OR ?4))",
        )?
        .query_row(
            (
                message.thread_id.as_ref(),
                message.id.as_ref(),
                run_id,
                started,
            ),
            |row| row.get(0),
        )?)
}

/// Grades the candidates the index finds, keeping the best message of each thread.
fn hits(
    conn: &Connection,
    query: &Query,
    projects: Option<&[ProjectId]>,
) -> Result<Vec<Hit>, Error> {
    let quoted = |words: &[String]| {
        words
            .iter()
            .map(|word| format!("\"{}\"", word.replace('"', "\"\"")))
            .collect::<Vec<_>>()
            .join(" ")
    };
    let indexed = query.long.iter().all(|word| word.chars().count() >= 3);
    let pairs: Vec<String> = if indexed {
        Vec::new()
    } else {
        query
            .long
            .iter()
            .filter(|word| is_cjk_word(word))
            .flat_map(|word| {
                let chars: Vec<char> = word.chars().collect();
                chars
                    .windows(2)
                    .map(|pair| pair.iter().collect::<String>())
                    .collect::<Vec<_>>()
            })
            .collect()
    };
    let candidates = if indexed {
        format!(
            "SELECT rowid FROM search WHERE search MATCH ?1 ORDER BY rowid DESC LIMIT {CANDIDATE_LIMIT}"
        )
    } else if pairs.is_empty() {
        format!(
            "SELECT row AS rowid FROM messages WHERE ?1 = '' ORDER BY row DESC LIMIT {SCAN_LIMIT}"
        )
    } else {
        "SELECT rowid FROM search_cjk WHERE search_cjk MATCH ?1 ORDER BY rowid DESC".to_owned()
    };
    let needle = if indexed {
        quoted(&query.long)
    } else if pairs.is_empty() {
        String::new()
    } else {
        quoted(&pairs)
    };
    let mut values = vec![Value::Text(needle)];
    let scope = match projects {
        Some([only]) => {
            values.push(Value::Text(only.as_str().to_owned()));
            "AND t.project_id = ?2"
        }
        Some(projects) => {
            let names = serde_json::to_string(projects).map_err(|error| Error::StoredRecord {
                table: "projects",
                cause: error.to_string(),
            })?;
            values.push(Value::Text(names));
            "AND t.project_id IN (SELECT value FROM json_each(?2))"
        }
        None => "",
    };
    // Only threads that search reads are in the index; a scan has to ask again.
    let sql = if !indexed && pairs.is_empty() {
        format!(
            "SELECT m.body, m.thread_id, t.project_id, m.row FROM (
               SELECT row, body, thread_id FROM messages WHERE ?1 = '' ORDER BY row DESC LIMIT {SCAN_LIMIT}
             ) m
             JOIN threads t ON t.id = m.thread_id
             JOIN projects p ON p.id = t.project_id
             WHERE p.deleted_at IS NULL {scope}"
        )
    } else {
        format!(
            "SELECT m.body, m.thread_id, t.project_id, m.row FROM ({candidates}) h
             CROSS JOIN messages m ON m.row = h.rowid
             JOIN threads t ON t.id = m.thread_id
             JOIN projects p ON p.id = t.project_id
             WHERE p.deleted_at IS NULL {scope}"
        )
    };
    let mut statement = conn.prepare_cached(&sql)?;
    let mut rows = statement.query(vanish_db::rusqlite::params_from_iter(values))?;
    // In the order the threads were first met: it decides between equals.
    let mut best: Vec<Hit> = Vec::new();
    let mut of_thread: HashMap<String, usize> = HashMap::new();
    let mut runs = HashMap::new();
    let mut graded = 0;
    let mut searchable: HashMap<String, bool> = HashMap::new();
    let mut text_buf = Text::default();
    while graded < HIT_LIMIT
        && let Some(row) = rows.next()?
    {
        let body = row
            .get_ref(0)?
            .as_str()
            .map_err(vanish_db::rusqlite::Error::from)?;
        let message: SearchMessage<'_> = decode_borrowed(body)?;
        let readable = readable_text(&message.text);
        let readable = without_webhook_token(&readable);
        let Some((quality, offset)) = query.grade_text(&readable, &mut text_buf) else {
            continue;
        };
        let thread_id = row
            .get_ref(1)?
            .as_str()
            .map_err(vanish_db::rusqlite::Error::from)?;
        if !indexed && pairs.is_empty() {
            let known = match searchable.get(thread_id) {
                Some(known) => *known,
                None => {
                    let parsed_thread = ThreadId::new(message.thread_id.as_ref()).map_err(|e| {
                        Error::StoredRecord {
                            table: "message",
                            cause: e.to_string(),
                        }
                    })?;
                    let found = super::search::is_searchable(conn, &parsed_thread)?;
                    searchable.insert(thread_id.to_owned(), found);
                    found
                }
            };
            if !known || message.streaming {
                continue;
            }
        }
        if !shown(conn, &message, &mut runs)? {
            continue;
        }
        graded += 1;
        let rowid: i64 = row.get(3)?;
        let user = message.role.as_str() == "user";
        let make_hit = |order, hits| -> Result<Hit, Error> {
            let project_id =
                ProjectId::new(row.get::<_, String>(2)?).map_err(|error| Error::StoredRecord {
                    table: "threads",
                    cause: error.to_string(),
                })?;
            let message_id =
                MessageId::new(message.id.as_ref()).map_err(|error| Error::StoredRecord {
                    table: "message",
                    cause: error.to_string(),
                })?;
            let parsed_thread =
                ThreadId::new(message.thread_id.as_ref()).map_err(|error| Error::StoredRecord {
                    table: "message",
                    cause: error.to_string(),
                })?;
            Ok(Hit {
                order,
                rowid,
                project_id,
                quality,
                offset,
                hits,
                message_id,
                thread_id: parsed_thread,
                created_at: message.created_at,
                user,
            })
        };
        match of_thread
            .get(thread_id)
            .and_then(|index| best.get_mut(*index))
        {
            None => {
                let order = best.len();
                let hit = make_hit(order, 1)?;
                of_thread.insert(thread_id.to_owned(), order);
                best.push(hit);
            }
            Some(current) if quality > current.quality => {
                *current = make_hit(current.order, 1)?;
            }
            Some(current) if quality >= current.quality => {
                let count = current.hits + 1;
                let better = (user && !current.user)
                    || (user == current.user && current.created_at < message.created_at);
                if better {
                    *current = make_hit(current.order, count)?;
                } else {
                    current.hits = count;
                }
            }
            Some(_) => {}
        }
    }
    Ok(best)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ThreadRank<'a> {
    created_by: OrchestrationV2Actor,
    created_at: DateTimeUtc,
    #[serde(default)]
    opens: Option<OrchestrationV2ThreadOpens>,
    #[serde(default, borrow)]
    settled_override: Option<Cow<'a, str>>,
    #[serde(default)]
    pinned_at: Option<serde::de::IgnoredAny>,
}

const RANK_SQL: &str = "SELECT t.body,
       (SELECT json_extract(m.body, '$.updatedAt') FROM messages m
        WHERE m.thread_id = t.id AND json_extract(m.body, '$.role') = 'user'
          AND coalesce(json_extract(m.body, '$.createdBy'), 'user') = 'user'
          AND json_extract(m.body, '$.scheduledTaskId') IS NULL
        ORDER BY json_extract(m.body, '$.updatedAt') DESC, m.id DESC LIMIT 1)
     FROM threads t WHERE t.id = ?1";

const MAX_BOOST: f64 = 2.5;

fn decay(age: f64) -> f64 {
    (-age.max(0.0) / HALF_LIFE).exp2()
}

/// What ranking adds for a thread the user uses much.
fn usage(
    conn: &Connection,
    thread_id: &str,
    thread: &ThreadRank<'_>,
    last_message: Option<&str>,
    now: f64,
) -> Result<f64, Error> {
    let opens = thread.opens.as_ref();
    let untouched = last_message.is_none() && opens.is_none() && {
        thread.created_by.as_str() != "user"
            || conn
                .prepare_cached(
                    "SELECT EXISTS (SELECT 1 FROM messages
                     WHERE thread_id = ?1 AND json_extract(body, '$.role') = 'user')",
                )?
                .query_row([thread_id], |row| row.get(0))?
    };
    let boost = if untouched {
        0.65
    } else {
        let active = last_message
            .and_then(DateTimeUtc::parse)
            .map_or(thread.created_at.epoch_millis() as f64, |at| {
                at.epoch_millis() as f64
            });
        let opened = opens.map_or(0.0, |opens| {
            opens.score * decay(now - opens.scored_at.unwrap_or(opens.opened_at))
        });
        let opened = if opened > 0.0 {
            0.5 * (1.0 + opened).log2()
        } else {
            0.0
        };
        let settled = thread.settled_override.as_deref() == Some("settled");
        let pinned = thread.pinned_at.is_some();
        let lifecycle = if pinned { 0.15 } else { 0.0 } - if settled { 0.15 } else { 0.0 };
        1.0 + decay(now - active) + opened + lifecycle
    };
    Ok(boost.min(MAX_BOOST))
}

fn rank_order(a: &(u8, f64, Hit), b: &(u8, f64, Hit)) -> std::cmp::Ordering {
    b.0.cmp(&a.0)
        .then_with(|| b.2.quality.total_cmp(&a.2.quality))
        .then_with(|| b.1.total_cmp(&a.1))
        .then_with(|| b.2.created_at.cmp(&a.2.created_at))
        .then_with(|| a.2.order.cmp(&b.2.order))
}

fn tier_of(quality: f64) -> u8 {
    if quality >= 1.0 + PHRASE_BONUS {
        2
    } else {
        u8::from(quality >= PREFIX)
    }
}

fn upper_score(hit: &Hit) -> f64 {
    let source = if hit.user { 1.35 } else { 1.0 };
    #[allow(clippy::cast_precision_loss)]
    let factor = 1.0 + (1.0 + hit.hits as f64).log2();
    (factor * MAX_BOOST) * source
}

/// The best message of each matching thread, best threads first.
pub(super) fn search(
    conn: &Connection,
    query_text: &str,
    limit: usize,
    projects: Option<&[ProjectId]>,
    now: i64,
) -> Result<SearchResult, Error> {
    let query = Query::new(query_text);
    let mut result = SearchResult {
        matches: Vec::new(),
    };
    if query.long.is_empty() || limit == 0 {
        return Ok(result);
    }
    let mut candidates = hits(conn, &query, projects)?;
    candidates.sort_by(|a, b| {
        tier_of(b.quality)
            .cmp(&tier_of(a.quality))
            .then_with(|| b.quality.total_cmp(&a.quality))
            .then_with(|| upper_score(b).total_cmp(&upper_score(a)))
            .then_with(|| b.created_at.cmp(&a.created_at))
            .then_with(|| a.order.cmp(&b.order))
    });
    let now = now as f64;
    let mut ranked: Vec<(u8, f64, Hit)> = Vec::with_capacity(limit.min(candidates.len()));
    let mut rank_stmt = conn.prepare_cached(RANK_SQL)?;
    for hit in candidates {
        let tier = tier_of(hit.quality);
        if ranked.len() == limit
            && let Some(worst) = ranked.last()
        {
            match tier
                .cmp(&worst.0)
                .then_with(|| hit.quality.total_cmp(&worst.2.quality))
            {
                std::cmp::Ordering::Less => break,
                std::cmp::Ordering::Equal if upper_score(&hit) < worst.1 => break,
                _ => {}
            }
        }
        let mut found = rank_stmt.query([hit.thread_id.as_str()])?;
        let Some(row) = found.next()? else {
            continue;
        };
        let body = row
            .get_ref(0)?
            .as_str()
            .map_err(vanish_db::rusqlite::Error::from)?;
        let thread: ThreadRank<'_> =
            serde_json::from_str(body).map_err(|error| Error::StoredRecord {
                table: "thread",
                cause: error.to_string(),
            })?;
        let last_message = match row.get_ref(1)? {
            vanish_db::rusqlite::types::ValueRef::Null => None,
            value => Some(value.as_str().map_err(vanish_db::rusqlite::Error::from)?),
        };
        let boost = usage(conn, hit.thread_id.as_str(), &thread, last_message, now)?;
        let source = if hit.user { 1.35 } else { 1.0 };
        #[allow(clippy::cast_precision_loss)]
        let score = (1.0 + (1.0 + hit.hits as f64).log2()) * boost * source;
        let entry = (tier, score, hit);
        if ranked.len() < limit {
            ranked.push(entry);
            if ranked.len() == limit {
                ranked.sort_by(rank_order);
            }
        } else if let Some(worst) = ranked.last()
            && rank_order(&entry, worst) == std::cmp::Ordering::Less
        {
            ranked.pop();
            let pos = ranked
                .binary_search_by(|item| rank_order(item, &entry))
                .unwrap_or_else(|pos| pos);
            ranked.insert(pos, entry);
        }
    }
    if ranked.len() < limit {
        ranked.sort_by(rank_order);
    }
    let mut snippet_stmt = conn.prepare_cached("SELECT body FROM messages WHERE row = ?1")?;
    for (_, _, hit) in ranked {
        let mut snippet_rows = snippet_stmt.query([hit.rowid])?;
        let Some(row) = snippet_rows.next()? else {
            continue;
        };
        let body = row
            .get_ref(0)?
            .as_str()
            .map_err(vanish_db::rusqlite::Error::from)?;
        let message: SnippetMessage<'_> = decode_borrowed(body)?;
        let readable = readable_text(&message.text);
        let readable = without_webhook_token(&readable);
        result.matches.push(Match {
            source: if hit.user {
                Source::User
            } else {
                Source::Assistant
            },
            snippet: snippet(&readable, hit.offset),
            message_created_at: Some(hit.created_at.to_string()),
            quality: Some(hit.quality),
            hits: Some(hit.hits),
            message_id: Some(hit.message_id),
            thread_id: hit.thread_id,
            project_id: hit.project_id,
        });
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accented_queries_match_an_unaccented_phrase_at_the_same_position() {
        let text = Text::new("Try Cafe Noir");
        let expected = Some((1.0 + PHRASE_BONUS, 4));
        assert_eq!(Query::new(r#""cafe noir""#).grade(&text), expected);
        assert_eq!(Query::new(r#""café noir""#).grade(&text), expected);
        let mut buf = Text::default();
        assert_eq!(
            Query::new(r#""cafe noir""#).grade_text("Try Cafe Noir", &mut buf),
            expected
        );
        assert_eq!(
            Query::new(r#""café noir""#).grade_text("Try Cafe Noir", &mut buf),
            expected
        );
    }
}
