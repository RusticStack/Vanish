//! Content search over the indexed files with ripgrep's engine. Filter words
//! (`*.rs`, `src/`, `!test/`) narrow the files; the rest is searched as typed.

use std::path::Path;
use std::sync::LazyLock;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use fff_query_parser::{GrepConfig, QueryParser};
use grep_matcher::{LineTerminator, Matcher};
use grep_regex::{RegexMatcher, RegexMatcherBuilder};
use grep_searcher::{BinaryDetection, Searcher, SearcherBuilder, Sink, SinkMatch};
use regex::Regex;

use crate::index::{Index, Item};
use crate::rank::Filters;
use crate::types::{ContentMatch, ContentMatches, ContentQuery, MatchRange};

const PER_FILE: usize = 100;
const LINE_BYTES: usize = 512;
const MAX_FILE_BYTES: u64 = 10 * 1024 * 1024;
const TIME_BUDGET: Duration = Duration::from_secs(5);
const BATCH: usize = 256;

static WORD: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new(r"^[\p{L}\p{M}\p{N}_]").ok());
static ASSERTIONS: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"^(?:[$^]|\\[AbBz])*$").ok());
static BARE_WORD: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"^[\p{L}\p{M}\p{N}_]+$").ok());
static WORD_BRANCH: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"^(?:[\p{L}\p{M}\p{N}_]\+?)+$").ok());

fn matches(pattern: &LazyLock<Option<Regex>>, text: &str) -> bool {
    pattern.as_ref().is_some_and(|regex| regex.is_match(text))
}

/// Alternations of plain words are tried longest first, so a prefix that fails the
/// whole-word check does not hide the longer word. `Some("")` matches nothing.
fn simplify_whole_word(query: &str) -> Option<String> {
    let mut branches: Vec<&str> = query
        .split('|')
        .filter(|branch| !matches(&ASSERTIONS, branch))
        .collect();
    if branches.len() > 1 && branches.iter().all(|b| matches(&BARE_WORD, b)) {
        branches.sort_by_key(|b| std::cmp::Reverse(b.encode_utf16().count()));
        return Some(branches.join("|"));
    }
    branches
        .iter()
        .all(|b| matches(&WORD_BRANCH, b))
        .then(|| branches.join("|"))
}

fn is_glob_word(word: &str) -> bool {
    let braces = word
        .find('{')
        .zip(word.rfind('}'))
        .filter(|(open, close)| open < close)
        .map_or("", |(open, close)| &word[open + 1..close]);
    word.contains(['*', '?', '[', '{'])
        && (word.contains('/')
            || (braces.contains(',') && braces.chars().any(|c| c.is_ascii_alphabetic())))
}

/// fff's filter grammar. A word starting with `\` is always text.
fn is_filter_word(word: &str) -> bool {
    if word.starts_with('\\') {
        return false;
    }
    if let Some(rest) = word.strip_prefix("*.") {
        return (!rest.is_empty() && !rest.contains(['*', '?', '[', '{'])) || is_glob_word(word);
    }
    if word.starts_with('*') {
        return is_glob_word(word);
    }
    if let Some(inner) = word.strip_prefix('!') {
        return is_filter_word(inner)
            || (inner.len() >= 3 && inner.chars().any(char::is_alphanumeric));
    }
    if word.starts_with('/') {
        return word.chars().any(|c| c != '/');
    }
    word.ends_with('/') || word.starts_with("type:") || is_glob_word(word)
}

/// Splits a query into the text to find and the filter words. Without filters the
/// text is the query as typed, its spaces included.
fn split_query(query: &str, regex: bool) -> (String, String) {
    let words: Vec<(usize, &str)> = query
        .split(char::is_whitespace)
        .filter(|word| !word.is_empty())
        .map(|word| (word.as_ptr() as usize - query.as_ptr() as usize, word))
        .collect();
    let lone_path = |word: &str| {
        words.len() == 1
            && ((word.starts_with('/') && word.chars().any(|c| c != '/'))
                || (word.ends_with('/') && word.len() > 1 && !word.starts_with(['*', '!'])))
    };
    let is_filter = |word: &str| {
        !lone_path(word)
            && is_filter_word(word)
            // Plain mode reads a brace glob without a `/` as text.
            && (regex
                || !is_glob_word(word)
                || word.contains('/')
                || word.starts_with('!')
                || word.starts_with("*."))
    };
    let mut text = String::new();
    let mut filters = Vec::new();
    let mut copied = 0;
    for &(at, word) in &words {
        if is_filter(word) {
            filters.push(word);
            text.push_str(&query[copied..at]);
            copied = at + word.len();
            // Drop the one space that separated the filter from the text.
            if let Some(space) = query[copied..].chars().next() {
                copied += space.len_utf8();
            }
        } else if word.len() > 1 && word.starts_with('\\') && word[1..].starts_with(['*', '/', '!'])
        {
            text.push_str(&query[copied..at]);
            copied = at + 1;
        }
    }
    text.push_str(&query[copied..]);
    if !filters.is_empty() {
        text = text.trim().to_owned();
    }
    (text, filters.join(" "))
}

fn matcher(pattern: &str, case_sensitive: bool, literal: bool) -> Result<RegexMatcher, String> {
    RegexMatcherBuilder::new()
        .case_insensitive(!case_sensitive)
        .multi_line(true)
        .crlf(true)
        .fixed_strings(literal)
        .build(pattern)
        .map_err(|error| error.to_string())
}

fn is_word_at(text: &str) -> bool {
    matches(&WORD, text)
}

/// A boundary is an edge of the line, a neighbour that is not a word character, or a
/// match that itself begins (ends) with one that is not.
fn is_whole_word(line: &str, start: usize, end: usize) -> bool {
    let before = |at: usize| {
        line[..at]
            .char_indices()
            .next_back()
            .map_or("", |(i, _)| &line[i..])
    };
    end > start
        && (start == 0 || !is_word_at(before(start)) || !is_word_at(&line[start..]))
        && (end >= line.len() || !is_word_at(&line[end..]) || !is_word_at(before(end)))
}

fn cut_at(bytes: &[u8]) -> usize {
    if bytes.len() <= LINE_BYTES {
        return bytes.len();
    }
    let mut cut = LINE_BYTES;
    while cut > 0 && bytes[cut] & 0xC0 == 0x80 {
        cut -= 1;
    }
    cut
}

fn utf16_length(bytes: &[u8]) -> usize {
    String::from_utf8_lossy(bytes).encode_utf16().count()
}

struct Lines<'a> {
    matcher: &'a RegexMatcher,
    whole_word: bool,
    path: &'a str,
    found: Vec<ContentMatch>,
    binary: bool,
}

impl Lines<'_> {
    fn ranges(&self, line: &[u8]) -> Vec<(usize, usize)> {
        let mut ranges = Vec::new();
        if !self.whole_word {
            let _ = self.matcher.find_iter(line, |found| {
                ranges.push((found.start(), found.end()));
                found.start() < LINE_BYTES
            });
            return ranges;
        }
        // Whole words are judged on the line as text, then searched on past a rejection.
        let text = String::from_utf8_lossy(line);
        let haystack = text.as_bytes();
        let mut at = 0;
        while at <= haystack.len() {
            let Ok(Some(found)) = self.matcher.find_at(haystack, at) else {
                break;
            };
            if is_whole_word(&text, found.start(), found.end()) {
                ranges.push((found.start(), found.end()));
                at = found.end();
            } else {
                at = found.start() + 1;
                while at < haystack.len() && !text.is_char_boundary(at) {
                    at += 1;
                }
            }
            if found.start() > line.len() {
                break;
            }
        }
        ranges
    }
}

impl Sink for Lines<'_> {
    type Error = std::io::Error;

    fn matched(&mut self, _: &Searcher, line: &SinkMatch<'_>) -> Result<bool, Self::Error> {
        let bytes = line.bytes();
        let bytes = bytes.strip_suffix(b"\n").unwrap_or(bytes);
        let bytes = bytes.strip_suffix(b"\r").unwrap_or(bytes);
        let ranges = self.ranges(bytes);
        if self.whole_word && ranges.is_empty() {
            return Ok(true);
        }
        let content = &bytes[..cut_at(bytes)];
        // Whole-word offsets index the lossy text, which equals the line when it is UTF-8.
        let lossy = self.whole_word.then(|| String::from_utf8_lossy(bytes));
        let source = lossy.as_deref().map_or(bytes, str::as_bytes);
        let length = utf16_length(content);
        let match_ranges = ranges
            .into_iter()
            .map(|(start, end)| MatchRange {
                start: utf16_length(&source[..start.min(source.len())]),
                end: utf16_length(&source[..end.min(source.len())]).min(length),
            })
            .filter(|range| range.start < length || length == 0)
            .collect();
        self.found.push(ContentMatch {
            path: self.path.to_owned(),
            line_number: line.line_number().unwrap_or(0),
            line_content: String::from_utf8_lossy(content).into_owned(),
            match_ranges,
        });
        // One past the cap tells that the file had more.
        Ok(self.found.len() <= PER_FILE)
    }

    fn binary_data(&mut self, _: &Searcher, _: u64) -> Result<bool, Self::Error> {
        self.binary = true;
        Ok(false)
    }
}

fn search_file(
    searcher: &mut Searcher,
    root: &Path,
    item: &Item,
    matcher: &RegexMatcher,
    whole_word: bool,
) -> Vec<ContentMatch> {
    let path = root.join(&*item.path);
    if !std::fs::symlink_metadata(&path)
        .is_ok_and(|info| info.is_file() && info.len() <= MAX_FILE_BYTES)
    {
        return Vec::new();
    }
    let mut lines = Lines {
        matcher,
        whole_word,
        path: &item.path,
        found: Vec::new(),
        binary: false,
    };
    if let Err(error) = searcher.search_path(matcher, &path, &mut lines) {
        tracing::debug!(%error, path = %path.display(), "skipped a file");
        return Vec::new();
    }
    if lines.binary {
        Vec::new()
    } else {
        lines.found
    }
}

/// Searches `files` in order, stopping once `limit` matches are in hand.
fn run(
    root: &Path,
    files: &[&Item],
    matcher: &RegexMatcher,
    query: &ContentQuery,
) -> ContentMatches {
    let deadline = Instant::now() + TIME_BUDGET;
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get().min(8));
    let mut result = ContentMatches::default();
    let mut capped = false;
    let mut searched = 0;
    for batch in files.chunks(BATCH) {
        let next = AtomicUsize::new(0);
        let mut found: Vec<(usize, Vec<ContentMatch>)> = std::thread::scope(|scope| {
            let workers: Vec<_> = (0..threads.min(batch.len()))
                .map(|_| {
                    scope.spawn(|| {
                        let mut searcher = SearcherBuilder::new()
                            .binary_detection(BinaryDetection::quit(0))
                            .line_number(true)
                            .line_terminator(LineTerminator::crlf())
                            .build();
                        let mut found = Vec::new();
                        loop {
                            let at = next.fetch_add(1, Ordering::Relaxed);
                            let Some(item) = batch.get(at) else {
                                break found;
                            };
                            let lines =
                                search_file(&mut searcher, root, item, matcher, query.whole_word);
                            if !lines.is_empty() {
                                found.push((at, lines));
                            }
                        }
                    })
                })
                .collect();
            workers
                .into_iter()
                .flat_map(|worker| worker.join().unwrap_or_default())
                .collect()
        });
        found.sort_unstable_by_key(|(at, _)| *at);
        let mut last = batch.len();
        for (at, mut lines) in found {
            if result.matches.len() >= query.limit {
                break;
            }
            capped |= lines.len() > PER_FILE;
            lines.truncate(PER_FILE);
            result.matches.append(&mut lines);
            last = at + 1;
        }
        searched += if result.matches.len() >= query.limit {
            last
        } else {
            batch.len()
        };
        if result.matches.len() >= query.limit || Instant::now() > deadline {
            break;
        }
    }
    result.truncated = capped || result.matches.len() > query.limit || searched < files.len();
    result.matches.truncate(query.limit);
    result
}

pub(crate) fn search(root: &str, index: &Index, query: &ContentQuery) -> ContentMatches {
    let simplified = (query.whole_word && query.use_regex)
        .then(|| simplify_whole_word(&query.query))
        .flatten();
    let typed = simplified.as_deref().unwrap_or(&query.query);
    let (text, filter_words) = split_query(typed, query.use_regex);
    if text.is_empty() || query.limit == 0 {
        return ContentMatches::default();
    }
    let mut fallback_error = None;
    let compiled = if query.use_regex {
        matcher(&text, query.case_sensitive, false).or_else(|error| {
            fallback_error = Some(error);
            matcher(&text, query.case_sensitive, true)
        })
    } else {
        matcher(&text, query.case_sensitive, true)
    };
    let Ok(compiled) = compiled else {
        // A literal holding a line break can match no line.
        return ContentMatches::default();
    };
    let mut files: Vec<&Item> = index.files.iter().filter(|item| !item.link).collect();
    // Newest first, as fff read them.
    files.sort_by(|a, b| {
        b.modified
            .cmp(&a.modified)
            .then_with(|| a.path.cmp(&b.path))
    });
    let parser = QueryParser::new(GrepConfig);
    let filters = Filters::new(&parser.parse_constraints(&filter_words));
    let narrowed: Vec<&Item> = files
        .iter()
        .copied()
        .filter(|item| filters.accepts(&item.path, item.file_name()))
        .collect();
    let mut result = run(Path::new(root), &narrowed, &compiled, query);
    // A word read as a filter may have been meant literally (`!==`): if the narrowed
    // search finds nothing, the whole query is searched as text.
    if result.matches.is_empty()
        && !result.truncated
        && !filters.is_empty()
        && let Ok(literal) = matcher(query.query.trim(), query.case_sensitive, true)
    {
        let fallback = run(Path::new(root), &files, &literal, query);
        if !fallback.matches.is_empty() {
            result = fallback;
        }
    }
    result.truncated |= index.truncated;
    result.regex_fallback_error = fallback_error;
    result
}
