//! Content search over the indexed files with ripgrep's engine. Filter words
//! (`*.rs`, `src/`, `!test/`) narrow the files; the rest is searched as typed. Files go
//! newest first, a page at a time, and only those that can hold the text are opened.

use std::borrow::Cow;
use std::cmp::Reverse;
use std::collections::BTreeMap;
use std::fs::OpenOptions;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, SyncSender};
use std::sync::{Arc, LazyLock, Mutex, PoisonError, Weak};
use std::time::{Duration, Instant};

use fff_query_parser::{GrepConfig, QueryParser};
use grep_matcher::{LineTerminator, Matcher};
use grep_regex::{RegexMatcher, RegexMatcherBuilder};
use grep_searcher::{Searcher, SearcherBuilder, Sink, SinkMatch};
use regex::Regex;

use crate::grams::{self, Grams, Place, SigKind};
use crate::index::{Index, View};
use crate::rank::Filters;
use crate::types::{Cancel, ContentCursor, ContentMatch, ContentMatches, ContentQuery, MatchRange};

const PER_FILE: usize = 100;
const LINE_BYTES: usize = 512;
const MAX_FILE_BYTES: u64 = 10 * 1024 * 1024;
const KEEP_READ_BUFFER_BYTES: usize = 256 * 1024;
const SHRUNK_READ_BUFFER_BYTES: usize = 64 * 1024;
const LEARN_BATCH: usize = 32;
/// A page's time, once it has found something.
const PAGE_BUDGET: Duration = Duration::from_millis(250);
/// The time of a page while the files are not yet known, and the most any page takes,
/// however slow the disk.
const COLD_BUDGET: Duration = Duration::from_secs(5);
/// With this many files never read, a page has to read a good part of the workspace.
const COLD_FILES: usize = 1000;
/// Readers of one search; the server shares the machine with agents.
const READERS: usize = 8;
/// Readers of all searches, those stuck on a hung disk included.
const READERS_IN_ALL: usize = 32;
/// Readers that learn the files in the background after a first search.
const LEARNERS: usize = 4;

static READING: AtomicUsize = AtomicUsize::new(0);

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
    if bytes.is_ascii() {
        return bytes.len();
    }
    String::from_utf8_lossy(bytes).encode_utf16().count()
}

struct Lines<'a> {
    matcher: &'a RegexMatcher,
    whole_word: bool,
    path: &'a str,
    found: Vec<ContentMatch>,
}

impl Lines<'_> {
    fn ranges<'b>(&self, line: &'b [u8]) -> (Vec<(usize, usize)>, Option<Cow<'b, str>>) {
        let mut ranges = Vec::new();
        if !self.whole_word {
            let _ = self.matcher.find_iter(line, |found| {
                ranges.push((found.start(), found.end()));
                found.start() < LINE_BYTES
            });
            return (ranges, None);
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
        (ranges, Some(text))
    }
}

impl Sink for Lines<'_> {
    type Error = std::io::Error;

    fn matched(&mut self, _: &Searcher, line: &SinkMatch<'_>) -> Result<bool, Self::Error> {
        let bytes = line.bytes().trim_suffix(b"\n").trim_suffix(b"\r");
        let (ranges, lossy) = self.ranges(bytes);
        if self.whole_word && ranges.is_empty() {
            return Ok(true);
        }
        let content = &bytes[..cut_at(bytes)];
        // Whole-word offsets index the lossy text, which equals the line when it is UTF-8.
        let source = lossy.as_deref().map_or(bytes, str::as_bytes);
        let length = utf16_length(content);
        let match_ranges = ranges
            .into_iter()
            .map(|(start, end)| MatchRange {
                start: utf16_length(&source[..start.min(source.len())]) as u64,
                end: utf16_length(&source[..end.min(source.len())]).min(length) as u64,
            })
            .filter(|range| range.start < length as u64 || length == 0)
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
}

fn lock(grams: &Mutex<Grams>) -> std::sync::MutexGuard<'_, Grams> {
    grams.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Opens `path` without following symlinks and reads it into `buf`.
fn read_into(path: &Path, buf: &mut Vec<u8>) -> bool {
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
        options.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    }
    let file = match options.open(path) {
        Ok(file) => file,
        Err(error) => {
            tracing::debug!(%error, path = %path.display(), "skipped a file");
            return false;
        }
    };
    let Ok(info) = file.metadata() else {
        return false;
    };
    if !info.is_file() || info.file_type().is_symlink() || info.len() > MAX_FILE_BYTES {
        return false;
    }
    buf.clear();
    let expected = usize::try_from(info.len()).unwrap_or(0);
    if buf.capacity() < expected {
        buf.reserve(expected - buf.capacity());
    }
    match file.take(MAX_FILE_BYTES + 1).read_to_end(buf) {
        Ok(_) if buf.len() as u64 <= MAX_FILE_BYTES => true,
        Ok(_) => false,
        Err(error) => {
            tracing::debug!(%error, path = %path.display(), "skipped a file");
            false
        }
    }
}

fn trim_buffer(buf: &mut Vec<u8>) {
    if buf.capacity() > KEEP_READ_BUFFER_BYTES {
        buf.clear();
        buf.shrink_to(SHRUNK_READ_BUFFER_BYTES);
    }
}

fn matching_lines(
    searcher: &mut Searcher,
    bytes: &[u8],
    path: &str,
    matcher: &RegexMatcher,
    whole_word: bool,
) -> Vec<ContentMatch> {
    // UTF-16 with a byte order mark is read as text; other files with a NUL are binary.
    let utf16 = bytes.starts_with(&[0xff, 0xfe]) || bytes.starts_with(&[0xfe, 0xff]);
    if !utf16 && memchr::memchr(0, bytes).is_some() {
        return Vec::new();
    }
    let mut lines = Lines {
        matcher,
        whole_word,
        path,
        found: Vec::new(),
    };
    if let Err(error) = searcher.search_slice(matcher, bytes, &mut lines) {
        tracing::debug!(%error, path, "skipped a file");
        return Vec::new();
    }
    lines.found
}

struct Target {
    /// Index into the files of the workspace.
    file: usize,
    place: Option<Place>,
}

/// One page's work, shared with its readers. They are not joined: a reader stuck on a
/// hung disk must not keep the answer back.
struct Job {
    root: PathBuf,
    index: Arc<Index>,
    targets: Vec<Target>,
    matcher: RegexMatcher,
    whole_word: bool,
    grams: Arc<Mutex<Grams>>,
    next: AtomicUsize,
    stop: AtomicBool,
    cancel: Cancel,
}

struct PendingSig {
    place: Place,
    kind: SigKind,
    buckets: Option<Box<[u16]>>,
}

impl Job {
    fn read_targets(&self, found: &SyncSender<(usize, Vec<ContentMatch>)>) {
        let mut searcher = SearcherBuilder::new()
            .line_number(true)
            .line_terminator(LineTerminator::crlf())
            .build();
        let mut buf = Vec::new();
        let mut scratch = grams::Scratch::default();
        let mut buckets = Vec::new();
        let mut pending: Vec<PendingSig> = Vec::new();
        let flush = |pending: &mut Vec<PendingSig>| {
            if pending.is_empty() {
                return;
            }
            let mut grams = lock(&self.grams);
            for entry in pending.drain(..) {
                grams.store_buckets(entry.place, entry.kind, entry.buckets.as_deref());
            }
        };
        while !self.stop.load(Ordering::Relaxed) && !self.cancel.is_cancelled() {
            let at = self.next.fetch_add(1, Ordering::Relaxed);
            let Some(target) = self.targets.get(at) else {
                break;
            };
            let Some(item) = self.index.files.get(target.file) else {
                break;
            };
            let ok = read_into(&self.root.join(&*item.path), &mut buf);
            let lines = if ok {
                if let Some(place) = target.place
                    && place.unread
                {
                    let kind = grams::signature_into(&buf, &mut scratch, &mut buckets);
                    let stored = (kind == SigKind::Listed).then(|| buckets.as_slice().into());
                    pending.push(PendingSig {
                        place,
                        kind,
                        buckets: stored,
                    });
                    if pending.len() >= 16 {
                        flush(&mut pending);
                    }
                }
                let lines = matching_lines(
                    &mut searcher,
                    &buf,
                    &item.path,
                    &self.matcher,
                    self.whole_word,
                );
                trim_buffer(&mut buf);
                lines
            } else {
                Vec::new()
            };
            if found.send((at, lines)).is_err() {
                break;
            }
        }
        flush(&mut pending);
    }
}

struct Found {
    matches: Vec<ContentMatch>,
    /// A file had more lines than a page takes from one file.
    capped: bool,
    /// How many targets were searched, all from the start of the list.
    searched: usize,
}

/// Searches the targets in order until the page is full or its time is up.
fn run(job: Job, limit: usize, budget: Duration) -> Found {
    let job = Arc::new(job);
    let mut page = Found {
        matches: Vec::new(),
        capped: false,
        searched: 0,
    };
    let cores = std::thread::available_parallelism().map_or(4, std::num::NonZero::get);
    let (sender, receiver) = mpsc::sync_channel(256);
    for _ in 0..cores.min(READERS).min(job.targets.len()) {
        if READING.fetch_add(1, Ordering::AcqRel) >= READERS_IN_ALL {
            READING.fetch_sub(1, Ordering::AcqRel);
            break;
        }
        let (job, sender) = (Arc::clone(&job), sender.clone());
        let spawned = std::thread::Builder::new().spawn(move || {
            job.read_targets(&sender);
            READING.fetch_sub(1, Ordering::AcqRel);
        });
        if spawned.is_err() {
            READING.fetch_sub(1, Ordering::AcqRel);
        }
    }
    drop(sender);
    let started = Instant::now();
    let mut early = BTreeMap::new();
    while page.matches.len() < limit && page.searched < job.targets.len() {
        match receiver.recv_timeout(Duration::from_millis(5)) {
            Ok((at, lines)) => {
                early.insert(at, lines);
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
        while page.matches.len() < limit
            && let Some(mut lines) = early.remove(&page.searched)
        {
            page.capped |= lines.len() > PER_FILE;
            lines.truncate(PER_FILE);
            page.matches.append(&mut lines);
            page.searched += 1;
        }
        let elapsed = started.elapsed();
        if job.cancel.is_cancelled()
            || elapsed > COLD_BUDGET
            || (elapsed > budget && page.matches.len() > 1)
        {
            break;
        }
    }
    job.stop.store(true, Ordering::Relaxed);
    page
}

/// Reads the files not yet known, so that later searches open only what can match.
fn learn(root: PathBuf, index: Arc<Index>, grams: Weak<Mutex<Grams>>) {
    let next = AtomicUsize::new(0);
    std::thread::scope(|scope| {
        for _ in 0..LEARNERS {
            let root = &root;
            let index = &index;
            let grams = &grams;
            let next = &next;
            scope.spawn(move || {
                let mut buf = Vec::new();
                let mut scratch = grams::Scratch::default();
                let mut buckets = Vec::new();
                let mut to_read: Vec<(usize, Place)> = Vec::with_capacity(LEARN_BATCH);
                let mut learned: Vec<PendingSig> = Vec::with_capacity(LEARN_BATCH);
                loop {
                    let start = next.fetch_add(LEARN_BATCH, Ordering::Relaxed);
                    if start >= index.files.len() {
                        break;
                    }
                    let end = (start + LEARN_BATCH).min(index.files.len());
                    // Gone when the workspace has been dropped.
                    let Some(grams_arc) = grams.upgrade() else {
                        break;
                    };
                    to_read.clear();
                    let mut full = false;
                    {
                        let mut held = lock(&grams_arc);
                        for (at, item) in index.files[start..end].iter().enumerate() {
                            if item.link {
                                continue;
                            }
                            let Some(place) = held.place(&item.path) else {
                                full = true;
                                break;
                            };
                            if place.unread {
                                to_read.push((start + at, place));
                            }
                        }
                    }
                    learned.clear();
                    for &(at, place) in &to_read {
                        let item = &index.files[at];
                        if read_into(&root.join(&*item.path), &mut buf) {
                            let kind = grams::signature_into(&buf, &mut scratch, &mut buckets);
                            let stored =
                                (kind == SigKind::Listed).then(|| buckets.as_slice().into());
                            learned.push(PendingSig {
                                place,
                                kind,
                                buckets: stored,
                            });
                            trim_buffer(&mut buf);
                        }
                    }
                    if !learned.is_empty() {
                        let mut held = lock(&grams_arc);
                        for entry in learned.drain(..) {
                            held.store_buckets(entry.place, entry.kind, entry.buckets.as_deref());
                        }
                    }
                    if full {
                        break;
                    }
                }
            });
        }
    });
    if let Some(grams) = grams.upgrade() {
        lock(&grams).reading = false;
    }
}

/// Positions of the files a search reads, newest first, from `after` on.
fn ordered_after<'a>(view: &'a View, after: Option<&ContentCursor>) -> &'a [(u32, usize)] {
    let ordered = view.by_modified();
    let Some(after) = after else {
        return ordered;
    };
    let key = (Reverse(after.modified), after.path.as_str());
    let start = ordered.partition_point(|&(modified, file)| {
        view.index
            .files
            .get(file)
            .is_some_and(|item| (Reverse(modified), &*item.path) <= key)
    });
    &ordered[start..]
}

struct Search<'a> {
    root: &'a str,
    view: &'a View,
    grams: &'a Arc<Mutex<Grams>>,
    query: &'a ContentQuery,
    after: Option<&'a ContentCursor>,
    cancel: &'a Cancel,
}

impl Search<'_> {
    fn page(
        &self,
        files: impl Iterator<Item = usize>,
        matcher: RegexMatcher,
        required: &grams::Required,
    ) -> (ContentMatches, Option<ContentCursor>) {
        let index = &self.view.index;
        let (targets, unread, learning) = {
            let mut grams = lock(self.grams);
            let slots = self.view.gram_slots.get_or_init(|| {
                index
                    .files
                    .iter()
                    .map(|item| {
                        if item.link {
                            u32::MAX
                        } else {
                            grams.place(&item.path).map_or(u32::MAX, |place| place.slot)
                        }
                    })
                    .collect()
            });
            let candidates = grams.candidates(required);
            let mut unread = 0;
            let targets: Vec<Target> = files
                .filter_map(|file| {
                    let place = slots
                        .get(file)
                        .copied()
                        .filter(|&slot| slot != u32::MAX)
                        .and_then(|slot| grams.place_at(slot));
                    unread += usize::from(place.is_some_and(|place| place.unread));
                    place
                        .is_none_or(|place| grams.may_match(place, candidates.as_deref()))
                        .then_some(Target { file, place })
                })
                .collect();
            let learning = !std::mem::replace(&mut grams.reading, true);
            (targets, unread, learning)
        };
        let budget = if unread < COLD_FILES {
            PAGE_BUDGET
        } else {
            COLD_BUDGET
        };
        let total = targets.len();
        let cursors: Vec<usize> = targets.iter().map(|target| target.file).collect();
        let job = Job {
            root: PathBuf::from(self.root),
            index: Arc::clone(index),
            targets,
            matcher,
            whole_word: self.query.whole_word,
            grams: Arc::clone(self.grams),
            next: AtomicUsize::new(0),
            stop: AtomicBool::new(false),
            cancel: self.cancel.clone(),
        };
        let found = run(job, self.query.limit, budget);
        // Only now, so that the page's own readers are not slowed.
        if learning {
            let (root, index) = (PathBuf::from(self.root), Arc::clone(index));
            let grams = Arc::downgrade(self.grams);
            if std::thread::Builder::new()
                .spawn(move || learn(root, index, grams))
                .is_err()
            {
                lock(self.grams).reading = false;
            }
        }
        let next = (found.searched < total).then(|| {
            let last = found
                .searched
                .checked_sub(1)
                .and_then(|at| index.files.get(cursors[at]));
            match (last, self.after) {
                (Some(item), _) => ContentCursor {
                    modified: item.modified(),
                    path: item.path.to_string(),
                },
                (None, Some(after)) => after.clone(),
                (None, None) => ContentCursor {
                    modified: u32::MAX,
                    path: String::new(),
                },
            }
        });
        let mut matches = found.matches;
        let truncated = found.capped || matches.len() > self.query.limit || next.is_some();
        matches.truncate(self.query.limit);
        (
            ContentMatches {
                matches,
                truncated,
                regex_fallback_error: None,
            },
            next,
        )
    }
}

fn none_found() -> ContentMatches {
    ContentMatches {
        matches: Vec::new(),
        truncated: false,
        regex_fallback_error: None,
    }
}

pub(crate) fn search(
    root: &str,
    view: &View,
    grams: &Arc<Mutex<Grams>>,
    query: &ContentQuery,
    after: Option<&ContentCursor>,
    cancel: &Cancel,
) -> (ContentMatches, Option<ContentCursor>) {
    let simplified = (query.whole_word && query.use_regex)
        .then(|| simplify_whole_word(&query.query))
        .flatten();
    let typed = simplified.as_deref().unwrap_or(&query.query);
    let (text, filter_words) = split_query(typed, query.use_regex);
    if text.is_empty() || query.limit == 0 {
        return (none_found(), None);
    }
    let mut fallback_error = None;
    let mut literal = !query.use_regex;
    let compiled = matcher(&text, query.case_sensitive, literal).or_else(|error| {
        if literal {
            return Err(error);
        }
        fallback_error = Some(error);
        literal = true;
        matcher(&text, query.case_sensitive, true)
    });
    let Ok(compiled) = compiled else {
        // A literal holding a line break can match no line.
        return (none_found(), None);
    };
    let search = Search {
        root,
        view,
        grams,
        query,
        after,
        cancel,
    };
    let files = ordered_after(view, after);
    let parser = QueryParser::new(GrepConfig);
    let filters = Filters::new(&parser.parse_constraints(&filter_words));
    let (mut result, mut next) = if filters.is_empty() {
        search.page(
            files.iter().map(|&(_, at)| at),
            compiled,
            &grams::required(&text, literal),
        )
    } else {
        let accepts = filters.file_filter(&view.facts);
        let narrowed = files
            .iter()
            .map(|&(_, at)| at)
            .filter(|&at| view.index.files.get(at).is_some_and(&accepts));
        search.page(narrowed, compiled, &grams::required(&text, literal))
    };
    // A word read as a filter may have been meant literally (`!==`): if the narrowed
    // search finds nothing, the whole query is searched as text.
    let typed = query.query.trim();
    if result.matches.is_empty()
        && !result.truncated
        && !filters.is_empty()
        && after.is_none()
        && !cancel.is_cancelled()
        && let Ok(whole) = matcher(typed, query.case_sensitive, true)
    {
        let fallback = search.page(
            files.iter().map(|&(_, at)| at),
            whole,
            &grams::required(typed, true),
        );
        if !fallback.0.matches.is_empty() {
            (result, next) = fallback;
        }
    }
    result.truncated |= view.partial() || (view.facts.status_unknown && filters.reads_status());
    result.regex_fallback_error = fallback_error;
    (result, next)
}
