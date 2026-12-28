//! The composer's long drafts. A field keeps one index for as long as it shows the text.
//! The editor owns the spelling, including any lone surrogates. All positions are UTF-16.

use std::ops::Range;
use std::sync::{LazyLock, OnceLock};

use fancy_regex::{Regex, RegexBuilder};

const LIMIT: usize = 500;
const AROUND: usize = 40;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Mark,
    Strong,
    Emphasis,
    Strike,
    Code,
    Heading,
    Quote,
    Block,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Span {
    pub line: usize,
    pub start: usize,
    pub end: usize,
    pub kind: Kind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chip {
    pub line: usize,
    pub start: usize,
    pub end: usize,
    /// Where the link starts in the editor's text. TSX draws its label from that text.
    pub offset: usize,
    /// Zero for a colored skill or model.
    pub label_length: usize,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Fence {
    mark: u8,
    length: usize,
}

fn after(line: &str, before: Option<Fence>) -> Option<Fence> {
    let head = line.trim_start();
    if line.len() - head.len() > 3 || !head.starts_with(['`', '~']) {
        return before;
    }
    let mark = head.as_bytes()[0];
    let length = head.bytes().take_while(|&b| b == mark).count();
    match before {
        Some(open)
            if mark == open.mark && length >= open.length && head[length..].trim().is_empty() =>
        {
            None
        }
        None if length >= 3 => Some(Fence { mark, length }),
        _ => before,
    }
}

// One byte per UTF-16 unit. The patterns distinguish ASCII, whitespace and line terminators.
// In particular an astral letter takes two columns and neither unit is a JS \w character.
fn syntax(text: &str) -> String {
    let mut result = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '\u{2028}' | '\u{2029}' => result.push('\r'),
            '\u{b}' | '\u{feff}' => result.push('\t'),
            _ if c.is_ascii() => result.push(c),
            _ if c.is_whitespace() && c != '\u{85}' => result.push('\t'),
            _ => result.push_str(if c.len_utf16() == 2 { "!!" } else { "!" }),
        }
    }
    result
}

#[derive(Clone, Default)]
struct Line {
    start: usize,
    fence: Option<Fence>,
    chips: OnceLock<Vec<Hit>>,
}

#[derive(Clone)]
struct Hit {
    start: usize,
    end: usize,
    label_length: usize,
}

#[derive(Clone)]
pub struct Draft {
    pub revision: u32,
    text: String,
    lines: Vec<Line>,
    chips: OnceLock<Vec<Chip>>,
}

impl Default for Draft {
    fn default() -> Self {
        Self {
            revision: 0,
            text: String::new(),
            lines: vec![Line::default()],
            chips: OnceLock::new(),
        }
    }
}

impl Draft {
    /// Replace a range in the previous revision. A stale or invalid edit leaves it untouched.
    pub fn edit(&mut self, revision: u32, range: Range<usize>, insert: &str) -> bool {
        if self.revision.checked_add(1) != Some(revision)
            || range.start > range.end
            || range.end > self.text.len()
        {
            return false;
        }
        let first = self.lines.partition_point(|line| line.start <= range.start) - 1;
        let next = self.lines.partition_point(|line| line.start <= range.end);
        let added = syntax(insert);
        let start = range.start;
        let removed = range.len();
        self.text.replace_range(range, &added);
        self.revision = revision;
        self.chips = OnceLock::new();
        self.lines[first].chips = OnceLock::new();
        let new_lines = added.match_indices('\n').map(|(at, _)| Line {
            start: start + at + 1,
            ..Line::default()
        });
        let old_count = self.lines.len();
        self.lines.splice(first + 1..next, new_lines);
        let tail = self.lines.len() - (old_count - next);
        if added.len() != removed {
            for line in &mut self.lines[tail..] {
                line.start = line.start - removed + added.len();
            }
        }
        // Opening or deleting a fence can change later lines until the old state rejoins.
        let mut fence = self.before(first);
        for at in first..self.lines.len() {
            let updated = after(self.line(at), fence);
            if at >= tail && self.lines[at].fence == updated {
                break;
            }
            self.lines[at].fence = updated;
            fence = updated;
        }
        true
    }

    fn before(&self, line: usize) -> Option<Fence> {
        line.checked_sub(1).and_then(|at| self.lines[at].fence)
    }

    fn line(&self, at: usize) -> &str {
        let end = self
            .lines
            .get(at + 1)
            .map_or(self.text.len(), |line| line.start - 1);
        &self.text[self.lines[at].start..end]
    }

    pub fn line_start(&self, line: usize) -> usize {
        self.lines
            .get(line)
            .map_or(self.text.len(), |line| line.start)
    }

    pub fn word_start(&self, line: usize, column: usize) -> usize {
        if line >= self.lines.len() {
            return 0;
        }
        let whole = self.line(line);
        whole[..column.min(whole.len())]
            .rfind(char::is_whitespace)
            .map_or(0, |at| at + 1)
    }

    /// A chip keeps replacing its text even while scrolled away. Reuse unchanged lines and
    /// the complete list between scrolls, including when there are no chips at all.
    pub fn chips(&self) -> &[Chip] {
        self.chips.get_or_init(|| {
            let mut found = Vec::new();
            for (line, row) in self.lines.iter().enumerate() {
                let hits = row.chips.get_or_init(|| chips_in(self.line(line)));
                for hit in hits {
                    found.push(Chip {
                        line,
                        start: hit.start,
                        end: hit.end,
                        offset: row.start + hit.start,
                        label_length: hit.label_length,
                    });
                    if found.len() == LIMIT {
                        return found;
                    }
                }
            }
            found
        })
    }

    /// Give the rows on screen first claim on the budget, then a margin for scrolling.
    pub fn markdown(&self, first: usize, last: usize) -> Vec<Span> {
        let mut out = Vec::new();
        let start = first.min(self.lines.len() - 1);
        let end = last.max(start).min(self.lines.len() - 1) + 1;
        let rows = (start..end)
            .chain((start.saturating_sub(AROUND)..start).rev())
            .chain(end..(end + AROUND).min(self.lines.len()));
        for line in rows {
            if out.len() == LIMIT {
                break;
            }
            let whole = self.line(line);
            if whole.is_empty() {
                continue;
            }
            let mut spans = Spans {
                line,
                out: &mut out,
            };
            match (self.before(line), self.lines[line].fence) {
                (Some(_), Some(_)) => spans.add(0, whole.len(), Kind::Block),
                (Some(_), None) | (None, Some(_)) => spans.add(0, whole.len(), Kind::Mark),
                (None, None) => {
                    if !spans.inline(whole) {
                        break;
                    }
                }
            }
        }
        out.sort_by_key(|span| span.line);
        out
    }
}

fn chips_in(line: &str) -> Vec<Hit> {
    if !line.contains(['[', '$']) && !line.contains("model:") {
        return Vec::new();
    }
    static CHIPS: LazyLock<regex::Regex> = LazyLock::new(|| {
        #[expect(clippy::expect_used, reason = "a constant pattern covered by the composer tests")]
        regex::Regex::new(r"\[((?:[^\]\\]|\\[^\r]){1,200})\]\([^\s)]+\)|(?:^|[\s(])(\$[A-Za-z][\w:-]*|model:[\w-]+/[\w./-]*\w)")
            .expect("valid chip pattern")
    });
    CHIPS
        .captures_iter(line)
        .take(LIMIT)
        .filter_map(|hit| {
            let whole = hit.get(2).or_else(|| hit.get(0))?;
            Some(Hit {
                start: whole.start(),
                end: whole.end(),
                label_length: hit.get(1).map_or(0, |label| label.as_str().len()),
            })
        })
        .collect()
}

fn pattern(source: &str) -> Regex {
    #[expect(
        clippy::expect_used,
        reason = "constant patterns covered by the composer tests"
    )]
    RegexBuilder::new(source)
        .backtrack_limit(200_000)
        .build()
        .expect("valid composer pattern")
}

static HEADING: LazyLock<Regex> = LazyLock::new(|| pattern(r"^#{1,6} (?=\S)"));
static QUOTE: LazyLock<Regex> = LazyLock::new(|| pattern(r"^(?:> ?)+"));
static ITEM: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"^\s*(?:[-*+]|\d{1,9}[.)])\s+(?:\[[ xX]\]\s+)?"));

// Same precedence as the short text in composer/logic.ts. Code is masked once before
// looking for the other pairs. Emphasis can span a code fragment but cannot start inside it.
static PAIRS: LazyLock<[(Regex, usize, Kind); 4]> = LazyLock::new(|| {
    [
        (pattern(r"`[^`]+`"), 1, Kind::Code),
        (
            pattern(r"\*\*(?=\S)[^\r]+?(?<=\S)\*\*|(?<!\w)__(?=\S)[^\r]+?(?<=\S)__(?!\w)"),
            2,
            Kind::Strong,
        ),
        (pattern(r"~~(?=\S)[^\r]+?(?<=\S)~~"), 2, Kind::Strike),
        (
            pattern(
                r"(?<![*\w])\*(?=[^\s*])[^*]*[^\s*]\*(?![*\w])|(?<![_\w])_(?=[^\s_])[^_]*[^\s_]_(?![_\w])",
            ),
            1,
            Kind::Emphasis,
        ),
    ]
});

struct Spans<'a> {
    line: usize,
    out: &'a mut Vec<Span>,
}

impl Spans<'_> {
    fn add(&mut self, start: usize, end: usize, kind: Kind) {
        if start < end {
            self.out.push(Span {
                line: self.line,
                start,
                end,
                kind,
            });
        }
    }

    fn inline(&mut self, whole: &str) -> bool {
        let prefix = |regex: &Regex| regex.find(whole).ok().flatten().map(|m| m.end());
        if let Some(end) = prefix(&HEADING) {
            if self.out.len() + 2 > LIMIT {
                return false;
            }
            self.add(0, end, Kind::Mark);
            self.add(end, whole.len(), Kind::Heading);
        } else if let Some(end) = prefix(&QUOTE) {
            if end < whole.len() && self.out.len() + 2 > LIMIT {
                return false;
            }
            self.add(end, whole.len(), Kind::Quote);
            self.add(0, end, Kind::Mark);
        } else if let Some(end) = prefix(&ITEM) {
            self.add(0, end, Kind::Mark);
        }

        if !whole.contains(['`', '*', '_', '~']) {
            return true;
        }
        let mut masked = None;
        for (regex, size, kind) in PAIRS.iter() {
            let mut code = Vec::new();
            let text = masked.as_deref().unwrap_or(whole);
            for hit in regex.find_iter(text).map_while(Result::ok) {
                if self.out.len() + 3 > LIMIT {
                    return false;
                }
                let (start, end) = (hit.start(), hit.end());
                self.add(start, start + size, Kind::Mark);
                self.add(start + size, end - size, *kind);
                self.add(end - size, end, Kind::Mark);
                if *kind == Kind::Code {
                    code.push(start..end);
                }
            }
            if !code.is_empty() {
                let mut bytes = whole.as_bytes().to_vec();
                for range in code {
                    bytes[range].fill(b' ');
                }
                masked = String::from_utf8(bytes).ok();
            }
        }
        true
    }
}

#[cfg(test)]
mod tests;
