//! Search over the messages of all chats (`ThreadSearch.ts`, `paletteSearch.ts`): the index finds
//! candidates, the words of each are graded as written, one hit per thread, best threads first.

use std::collections::HashMap;

use unicode_normalization::UnicodeNormalization as _;
use unicode_normalization::char::{decompose_canonical, is_combining_mark};
use unicode_segmentation::UnicodeSegmentation as _;
use vanish_contracts::{
    OrchestrationThreadSearchMatch as Match, OrchestrationThreadSearchSource as Source,
    OrchestrationV2AppThread, OrchestrationV2ConversationMessage as Message,
    OrchestrationV2SearchThreadsResult as SearchResult, ProjectId,
};
use vanish_db::rusqlite::{Connection, OptionalExtension as _, types::Value};

use super::text::{fold_apostrophes, is_cjk_word, readable_text, without_webhook_token};
use crate::model::Error;
use crate::store::{decode, reads};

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
const PICK_WINDOW: f64 = 21.0 * DAY_MILLIS;
const PICK_QUERY_LENGTH: usize = 32;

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

/// A message text as characters, and as matching reads them.
struct Text {
    chars: Vec<char>,
    plain: Vec<char>,
    folded: Vec<char>,
    ascii: bool,
}

impl Text {
    fn new(text: &str) -> Self {
        let chars: Vec<char> = text.chars().collect();
        Self {
            plain: chars.iter().map(|c| straight(lower(*c))).collect(),
            folded: chars.iter().map(|c| straight(fold(*c))).collect(),
            ascii: text.is_ascii(),
            chars,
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

fn is_spaceless(c: char) -> bool {
    matches!(c, '\u{e00}'..='\u{eff}' | '\u{1000}'..='\u{109f}' | '\u{1780}'..='\u{17ff}')
}

fn is_quote_or_space(c: char) -> bool {
    matches!(c, '"' | '\'' | '`' | '“' | '”' | '‘' | '’') || c.is_whitespace()
}

struct Token {
    plain: Vec<char>,
    folded: Vec<char>,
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
    folded_words: Vec<Vec<char>>,
    exact: bool,
    ascii: bool,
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
        let token = |word: &str, grades: bool| Token {
            plain: word.chars().collect(),
            folded: word.chars().map(fold).filter(|c| !is_accent(*c)).collect(),
            ascii: word.is_ascii(),
            grades,
        };
        let long = words.iter().filter(|word| searchable(word));
        let short = words.iter().filter(|word| !searchable(word));
        Self {
            tokens: long
                .clone()
                .map(|word| token(word, true))
                .chain(short.map(|word| token(word, false)))
                .collect(),
            long: long.map(|word| (*word).to_owned()).collect(),
            words: words.iter().map(|word| word.chars().collect()).collect(),
            folded_words: words
                .iter()
                .map(|word| word.chars().map(fold).filter(|c| !is_accent(*c)).collect())
                .collect(),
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
                let folds = !(self.ascii && text.ascii) && whole(&self.folded_words);
                folds
                    .then(|| text.phrase(&text.folded, &self.folded_words, self.exact))
                    .flatten()
            })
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
                && !(token.ascii && text.ascii)
                && let Some(folded) = text.find(&text.folded, &token.folded, true, single)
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

struct Hit {
    project_id: ProjectId,
    message: Message,
    /// The message as it reads, links as their text.
    text: String,
    quality: f64,
    offset: usize,
    hits: i64,
}

/// Whether thread search may show this message: not an answer inside a question card, nor one of a
/// turn that was rolled back or stopped before it ran.
fn shown(
    conn: &Connection,
    message: &Message,
    runs: &mut HashMap<String, Option<(String, bool)>>,
) -> Result<bool, Error> {
    if message.id.as_str().starts_with("async-answer:") {
        return Ok(false);
    }
    let Some(run_id) = &message.run_id else {
        return Ok(true);
    };
    let run = match runs.get(run_id.as_str()) {
        Some(run) => run.clone(),
        None => {
            let found = conn
                .prepare_cached(
                    "SELECT json_extract(body, '$.status'),
                       json_extract(body, '$.startedAt') IS NOT NULL
                     FROM runs WHERE id = ?1",
                )?
                .query_row([run_id.as_str()], |row| Ok((row.get(0)?, row.get(1)?)))
                .optional()?;
            runs.insert(run_id.to_string(), found.clone());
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
                message.thread_id.as_str(),
                message.id.as_str(),
                run_id.as_str(),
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
    let sql = format!(
        "SELECT m.body, m.thread_id, t.project_id FROM ({candidates}) h
         CROSS JOIN messages m ON m.row = h.rowid
         JOIN threads t ON t.id = m.thread_id
         JOIN projects p ON p.id = t.project_id
         WHERE json_extract(p.body, '$.deletedAt') IS NULL {scope}"
    );
    let mut statement = conn.prepare_cached(&sql)?;
    let mut rows = statement.query(vanish_db::rusqlite::params_from_iter(values))?;
    // In the order the threads were first met: it decides between equals.
    let mut best: Vec<Hit> = Vec::new();
    let mut of_thread: HashMap<String, usize> = HashMap::new();
    let mut runs = HashMap::new();
    let mut graded = 0;
    let mut searchable: HashMap<String, bool> = HashMap::new();
    while graded < HIT_LIMIT
        && let Some(row) = rows.next()?
    {
        let message: Message = decode("message", &row.get::<_, String>(0)?)?;
        let thread_id: String = row.get(1)?;
        let readable = readable_text(&message.text);
        let readable = without_webhook_token(&readable);
        let chars = Text::new(&readable);
        let Some((quality, offset)) = query.grade(&chars) else {
            continue;
        };
        if !indexed && pairs.is_empty() {
            let known = match searchable.get(&thread_id) {
                Some(known) => *known,
                None => {
                    let found = super::search::is_searchable(conn, &message.thread_id)?;
                    searchable.insert(thread_id.clone(), found);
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
        let project_id =
            ProjectId::new(row.get::<_, String>(2)?).map_err(|error| Error::StoredRecord {
                table: "threads",
                cause: error.to_string(),
            })?;
        let hit = |hits| Hit {
            project_id,
            text: readable.into_owned(),
            quality,
            offset,
            hits,
            message: message.clone(),
        };
        match of_thread
            .get(&thread_id)
            .and_then(|index| best.get_mut(*index))
        {
            None => {
                of_thread.insert(thread_id.clone(), best.len());
                best.push(hit(1));
            }
            Some(current) if quality > current.quality => *current = hit(1),
            Some(current) if quality >= current.quality => {
                let count = current.hits + 1;
                let user = |message: &Message| message.role.as_str() == "user";
                let better = (user(&message) && !user(&current.message))
                    || (user(&message) == user(&current.message)
                        && current.message.created_at < message.created_at);
                if better {
                    *current = hit(count);
                } else {
                    current.hits = count;
                }
            }
            Some(_) => {}
        }
    }
    Ok(best)
}

/// What ranking knows of a thread beside its matches: how much the user uses it.
struct Usage {
    boost: f64,
    picked_at: f64,
}

fn decay(age: f64) -> f64 {
    (-age.max(0.0) / HALF_LIFE).exp2()
}

fn usage(
    conn: &Connection,
    thread: &OrchestrationV2AppThread,
    query: &str,
    now: f64,
) -> Result<Usage, Error> {
    let last_message: Option<String> = conn
        .prepare_cached(
            "SELECT json_extract(body, '$.updatedAt') FROM messages
             WHERE thread_id = ?1 AND json_extract(body, '$.role') = 'user'
               AND coalesce(json_extract(body, '$.createdBy'), 'user') = 'user'
               AND json_extract(body, '$.scheduledTaskId') IS NULL
             ORDER BY json_extract(body, '$.updatedAt') DESC, id DESC LIMIT 1",
        )?
        .query_row([thread.id.as_str()], |row| row.get(0))
        .optional()?;
    let millis = |text: &str| {
        serde_json::from_value::<vanish_contracts::DateTimeUtc>(text.into())
            .ok()
            .map(|at| at.epoch_millis() as f64)
    };
    let opens = thread.opens.as_ref().and_then(Option::as_ref);
    let untouched = last_message.is_none() && opens.is_none() && {
        thread.created_by.as_str() != "user"
            || conn
                .prepare_cached(
                    "SELECT EXISTS (SELECT 1 FROM messages
                     WHERE thread_id = ?1 AND json_extract(body, '$.role') = 'user')",
                )?
                .query_row([thread.id.as_str()], |row| row.get(0))?
    };
    let picked_at = opens
        .into_iter()
        .flat_map(|opens| &opens.picks)
        .filter(|pick| now - pick.at <= PICK_WINDOW)
        .filter(|pick| {
            pick.query == query || (query.chars().count() >= 3 && pick.query.starts_with(query))
        })
        .map(|pick| (pick.query == query, pick.at))
        // The latest exact pick, else the latest the query starts.
        .max_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal))
        .map_or(0.0, |(_, at)| at);
    let boost = if untouched {
        0.65
    } else {
        let active = last_message
            .as_deref()
            .and_then(millis)
            .unwrap_or(thread.created_at.epoch_millis() as f64);
        let opened = opens.map_or(0.0, |opens| {
            opens.score * decay(now - opens.scored_at.unwrap_or(opens.opened_at))
        });
        let opened = if opened > 0.0 {
            0.5 * (1.0 + opened).log2()
        } else {
            0.0
        };
        let settled = thread
            .settled_override
            .as_ref()
            .is_some_and(|settled| settled.as_str() == "settled");
        let pinned = thread.pinned_at.as_ref().and_then(Option::as_ref).is_some();
        let lifecycle = if pinned { 0.15 } else { 0.0 } - if settled { 0.15 } else { 0.0 };
        1.0 + decay(now - active) + opened + lifecycle
    };
    Ok(Usage {
        boost: boost.min(2.5),
        picked_at,
    })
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
        snapshot_sequence: None,
        threads: None,
    };
    if query.long.is_empty() {
        return Ok(result);
    }
    let picked: String = query_text
        .trim_matches(is_quote_or_space)
        .nfc()
        .map(fold)
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(PICK_QUERY_LENGTH)
        .collect::<String>()
        .trim()
        .to_owned();
    let now = now as f64;
    let mut ranked = Vec::new();
    for hit in hits(conn, &query, projects)? {
        let Some(thread) = reads::thread(conn, &hit.message.thread_id)? else {
            continue;
        };
        let usage = usage(conn, &thread, &picked, now)?;
        let tier = if hit.quality >= 1.0 + PHRASE_BONUS {
            2
        } else {
            u8::from(hit.quality >= PREFIX)
        };
        let source = if hit.message.role.as_str() == "user" {
            1.35
        } else {
            1.0
        };
        #[allow(clippy::cast_precision_loss)]
        let score = (1.0 + (1.0 + hit.hits as f64).log2()) * usage.boost * source;
        ranked.push((tier, usage.picked_at, score, hit));
    }
    ranked.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then_with(|| b.1.total_cmp(&a.1))
            .then_with(|| b.3.quality.total_cmp(&a.3.quality))
            .then_with(|| b.2.total_cmp(&a.2))
            .then_with(|| b.3.message.created_at.cmp(&a.3.message.created_at))
    });
    for (_, _, _, hit) in ranked.into_iter().take(limit) {
        let created = serde_json::to_value(hit.message.created_at)
            .ok()
            .and_then(|value| value.as_str().map(str::to_owned));
        result.matches.push(Match {
            source: if hit.message.role.as_str() == "user" {
                Source::User
            } else {
                Source::Assistant
            },
            snippet: snippet(&hit.text, hit.offset),
            message_created_at: created,
            quality: Some(hit.quality),
            hits: Some(hit.hits),
            message_id: Some(hit.message.id),
            thread_id: hit.message.thread_id,
            project_id: hit.project_id,
        });
    }
    Ok(result)
}
