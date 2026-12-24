//! A unified diff as its files and lines: read from what Git wrote, quoted in comments, opened
//! up with the unchanged lines around it, and written back for the diff view.

use std::fmt::Write as _;
use std::ops::Range;

/// Unchanged lines a step opens at one end of a gap.
pub const STEP: u32 = 100;
/// The unchanged lines Git puts around a change.
const CONTEXT: usize = 3;
/// Ends an excerpt that was cut.
pub const CUT: &str = "\n… truncated …";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    Context,
    Added,
    Deleted,
}

impl Change {
    fn marker(self) -> char {
        match self {
            Self::Context => ' ',
            Self::Added => '+',
            Self::Deleted => '-',
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Side {
    Old,
    New,
}

/// How a file changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Status {
    #[default]
    Modified,
    Added,
    Deleted,
    Renamed,
}

/// One shown line. `old` and `new` count from 1 and say where it stands on each side, also on
/// the one it is not part of.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    pub change: Change,
    pub old: u32,
    pub new: u32,
    text: Range<usize>,
    /// The file ends after it without a line break.
    ends: bool,
}

impl Line {
    #[must_use]
    pub fn on(&self, side: Side) -> bool {
        match side {
            Side::Old => self.change != Change::Added,
            Side::New => self.change != Change::Deleted,
        }
    }

    /// Its number on `side`, when it is part of it.
    #[must_use]
    pub fn number(&self, side: Side) -> Option<u32> {
        self.on(side).then_some(match side {
            Side::Old => self.old,
            Side::New => self.new,
        })
    }

    /// Where the line after it stands.
    fn next(&self) -> (u32, u32) {
        (
            self.old + u32::from(self.on(Side::Old)),
            self.new + u32::from(self.on(Side::New)),
        )
    }
}

/// A line by its number on one side.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Place {
    pub side: Side,
    pub line: u32,
}

/// Lines from one place to another, in the order they are shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Span {
    pub start: Place,
    pub end: Place,
}

/// Lines quoted from a file's diff.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Excerpt {
    /// Their places among the shown lines.
    pub first: usize,
    pub last: usize,
    pub span: Span,
    /// `+12`, `-3 to -5`, `12 to 18`.
    pub label: String,
    /// The lines as a unified diff without file names.
    pub diff: String,
}

impl Excerpt {
    /// Its short name in the composer: `worker.ts L12 to L18`.
    #[must_use]
    pub fn chip(&self, path: &str) -> String {
        let name = path.rsplit('/').next().unwrap_or(path);
        if self.label.ends_with(" lines") {
            return format!("{name} {}", self.label);
        }
        let numbers: Vec<String> = self
            .label
            .split(" to ")
            .map(|number| format!("L{}", number.trim_start_matches(['+', '-'])))
            .collect();
        let before = if self.label.starts_with('-') {
            " (before)"
        } else {
            ""
        };
        format!("{name} {}{before}", numbers.join(" to "))
    }
}

/// Unchanged lines that are not shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Gap {
    /// The shown line below it; the number of lines when it is the last.
    pub before: usize,
    /// How many; unknown after the last change until the whole file is there.
    pub lines: Option<u32>,
}

/// What of a gap to show.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Open {
    All,
    /// The lines just above the change below it.
    Up,
    /// The lines just below the change above it.
    Down,
}

/// The diff of one file.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct FileDiff {
    /// Its path now, or the last one of a deleted file.
    pub path: String,
    /// Its path before a rename.
    pub previous: Option<String>,
    pub status: Status,
    pub binary: bool,
    /// The texts of the lines, one after another.
    body: String,
    lines: Vec<Line>,
    /// The lines as Git gave them, once more are shown.
    changes: Option<Vec<Line>>,
    /// Where the lines of the whole file start in `body`, once it is there.
    whole: Option<Vec<Range<usize>>>,
}

/// The text is no unified diff.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unreadable {
    /// No file is named in it.
    Format,
    /// The number of the line that makes no sense.
    Line(usize),
}

/// Reads the files of a diff as `git diff` or `diff -u` write it. A diff that was cut gives what
/// is there.
pub fn read(text: &str) -> Result<Vec<FileDiff>, Unreadable> {
    let mut files: Vec<FileDiff> = Vec::new();
    let mut git = false;
    let mut lines = text.split('\n').enumerate().peekable();
    while let Some((at, raw)) = lines.next() {
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        if let Some(names) = line.strip_prefix("diff --git ") {
            git = true;
            let mut file = FileDiff::default();
            if let Some((old, new)) = git_names(names) {
                file.previous = (old != new).then_some(old);
                file.path = new;
            }
            files.push(file);
        } else if git
            && let Some(file) = files.last_mut()
            && file.lines.is_empty()
            && header(file, line)
        {
            // Said something about the file.
        } else if let Some(old) = line.strip_prefix("--- ")
            && let Some(new) = lines.peek().and_then(|(_, next)| next.strip_prefix("+++ "))
        {
            if !git || files.last().is_none_or(|file| !file.lines.is_empty()) {
                git = false;
                files.push(FileDiff::default());
            }
            let old = patch_name(old, git.then_some("a/"));
            let new = patch_name(new.strip_suffix('\r').unwrap_or(new), git.then_some("b/"));
            lines.next();
            let Some(file) = files.last_mut() else {
                continue;
            };
            match (old, new) {
                (None, Some(new)) => {
                    file.status = Status::Added;
                    file.path = new;
                    file.previous = None;
                }
                (Some(old), None) => {
                    file.status = Status::Deleted;
                    file.path = old;
                    file.previous = None;
                }
                (old, new) => {
                    if let Some(new) = new {
                        file.previous = old.filter(|old| *old != new);
                        file.path = new;
                    }
                }
            }
        } else if line.starts_with("@@ ") {
            if files.is_empty() {
                files.push(FileDiff::default());
            }
            let Some(file) = files.last_mut() else {
                continue;
            };
            let range = hunk_range(line).ok_or(Unreadable::Line(at + 1))?;
            let (mut old, mut new) = (range.old, range.new);
            let (old_end, new_end) = (old + range.old_count, new + range.new_count);
            while let Some((at, next)) = lines.peek().copied() {
                if old >= old_end && new >= new_end && !next.starts_with('\\') {
                    break;
                }
                let change = match next.as_bytes().first() {
                    Some(b'\\') => {
                        if let Some(last) = file.lines.last_mut() {
                            last.ends = true;
                        }
                        lines.next();
                        continue;
                    }
                    Some(b'+') => Change::Added,
                    Some(b'-') => Change::Deleted,
                    // A tool may have taken the space of an empty line.
                    Some(b' ' | b'\r') | None => Change::Context,
                    // Cut here, or the next file.
                    _ if lines.clone().count() <= 2 || next.starts_with("diff --git ") => break,
                    _ => return Err(Unreadable::Line(at + 1)),
                };
                lines.next();
                // The end of a text that was cut, not an empty line.
                if next.is_empty() && lines.peek().is_none() {
                    break;
                }
                let from = file.body.len();
                file.body.push_str(next.get(1..).unwrap_or(""));
                let line = Line {
                    change,
                    old,
                    new,
                    text: from..file.body.len(),
                    ends: false,
                };
                (old, new) = line.next();
                file.lines.push(line);
            }
        }
    }
    if files.is_empty() && !text.trim().is_empty() {
        return Err(Unreadable::Format);
    }
    Ok(files)
}

struct HunkRange {
    old: u32,
    old_count: u32,
    new: u32,
    new_count: u32,
}

fn hunk_range(line: &str) -> Option<HunkRange> {
    let rest = line.strip_prefix("@@ -")?;
    let (old, rest) = rest.split_once(" +")?;
    let (new, _) = rest.split_once(" @@")?;
    let side = |text: &str| -> Option<(u32, u32)> {
        let (start, count) = text.split_once(',').unwrap_or((text, "1"));
        let (start, count): (u32, u32) = (start.parse().ok()?, count.parse().ok()?);
        // A side without lines names the line before it.
        Some((start + u32::from(count == 0), count))
    };
    let ((old, old_count), (new, new_count)) = (side(old)?, side(new)?);
    Some(HunkRange {
        old,
        old_count,
        new,
        new_count,
    })
}

/// Reads one of Git's lines between the names and the first change.
fn header(file: &mut FileDiff, line: &str) -> bool {
    if line.starts_with("new file mode ") {
        file.status = Status::Added;
        file.previous = None;
    } else if line.starts_with("deleted file mode ") {
        file.status = Status::Deleted;
        file.previous = None;
    } else if let Some(name) = line.strip_prefix("rename from ") {
        file.status = Status::Renamed;
        file.previous = Some(unquoted(name));
    } else if let Some(name) = line.strip_prefix("rename to ") {
        file.status = Status::Renamed;
        file.path = unquoted(name);
    } else if line.starts_with("Binary files ") || line == "GIT binary patch" {
        file.binary = true;
    } else {
        return [
            "old mode ",
            "new mode ",
            "copy ",
            "similarity index ",
            "dissimilarity index ",
            "index ",
        ]
        .iter()
        .any(|known| line.starts_with(known));
    }
    true
}

/// The names of `diff --git a/x b/x`, without their prefixes.
fn git_names(names: &str) -> Option<(String, String)> {
    let strip = |name: &str, prefix: &str| name.strip_prefix(prefix).unwrap_or(name).to_owned();
    if names.starts_with('"') {
        let (old, rest) = unquote(names)?;
        let rest = rest.strip_prefix(' ')?;
        let new = unquote(rest).map_or_else(|| rest.to_owned(), |(name, _)| name);
        return Some((strip(&old, "a/"), strip(&new, "b/")));
    }
    if let Some(at) = names.find(" \"b/") {
        let (new, _) = unquote(&names[at + 1..])?;
        return Some((strip(&names[..at], "a/"), strip(&new, "b/")));
    }
    // Both names are the same unless `rename` lines say otherwise, which finds the space
    // between them when the names have spaces too.
    let half = names.len() / 2;
    if let (Some(old), Some(new)) = (names.get(..half), names.get(half + 1..))
        && names.as_bytes()[half] == b' '
        && strip(old, "a/") == strip(new, "b/")
    {
        return Some((strip(old, "a/"), strip(new, "b/")));
    }
    let (old, new) = names.split_once(" b/")?;
    Some((strip(old, "a/"), new.to_owned()))
}

/// The name after `---` or `+++`; none for `/dev/null`.
fn patch_name(name: &str, prefix: Option<&str>) -> Option<String> {
    let name = name.split('\t').next().unwrap_or(name).trim_end();
    if name == "/dev/null" {
        return None;
    }
    let name = unquoted(name);
    Some(match prefix.and_then(|prefix| name.strip_prefix(prefix)) {
        Some(bare) => bare.to_owned(),
        None => name,
    })
}

fn unquoted(name: &str) -> String {
    match unquote(name) {
        Some((plain, "")) => plain,
        _ => name.to_owned(),
    }
}

/// The C string `text` starts with, as Git quotes names, and what follows it.
fn unquote(text: &str) -> Option<(String, &str)> {
    let body = text.strip_prefix('"')?;
    let bytes = body.as_bytes();
    let mut name = Vec::with_capacity(bytes.len());
    let mut at = 0;
    loop {
        match *bytes.get(at)? {
            b'"' => return Some((String::from_utf8_lossy(&name).into_owned(), &body[at + 1..])),
            b'\\' => {
                at += 1;
                let byte = *bytes.get(at)?;
                name.push(match byte {
                    b'n' => b'\n',
                    b't' => b'\t',
                    b'r' => b'\r',
                    b'a' => 7,
                    b'b' => 8,
                    b'v' => 11,
                    b'f' => 12,
                    b'0'..=b'7' => {
                        let digits = body.get(at..at + 3)?;
                        at += 2;
                        u8::try_from(u32::from_str_radix(digits, 8).ok()?).ok()?
                    }
                    other => other,
                });
            }
            byte => name.push(byte),
        }
        at += 1;
    }
}

/// `name` as Git writes it in a diff.
fn quote(prefix: &str, name: &str) -> String {
    let plain = !name
        .chars()
        .any(|c| c.is_control() || matches!(c, '"' | '\\' | ' '));
    if plain {
        return format!("{prefix}{name}");
    }
    let mut quoted = format!("\"{prefix}");
    for c in name.chars() {
        match c {
            '"' | '\\' => {
                quoted.push('\\');
                quoted.push(c);
            }
            '\n' => quoted.push_str("\\n"),
            '\t' => quoted.push_str("\\t"),
            '\r' => quoted.push_str("\\r"),
            c => quoted.push(c),
        }
    }
    quoted.push('"');
    quoted
}

impl FileDiff {
    /// A file without lines.
    #[must_use]
    pub fn named(path: String, previous: Option<String>, status: Status) -> Self {
        Self {
            path,
            previous,
            status,
            ..Self::default()
        }
    }

    #[must_use]
    pub fn lines(&self) -> &[Line] {
        &self.lines
    }

    /// The text of a shown line, as it is in the file.
    #[must_use]
    pub fn text(&self, line: &Line) -> &str {
        &self.body[line.text.clone()]
    }

    fn quoted_text(&self, line: &Line) -> &str {
        let text = self.text(line);
        text.strip_suffix('\r').unwrap_or(text)
    }

    /// Lines added and deleted.
    #[must_use]
    pub fn totals(&self) -> (u32, u32) {
        let mut totals = (0, 0);
        for line in &self.lines {
            match line.change {
                Change::Added => totals.0 += 1,
                Change::Deleted => totals.1 += 1,
                Change::Context => {}
            }
        }
        totals
    }

    /// The index of the line at `place` among the shown ones. A line of the other side stands in
    /// when it is not shown there.
    #[must_use]
    pub fn find(&self, place: Place) -> Option<usize> {
        let other = match place.side {
            Side::Old => Side::New,
            Side::New => Side::Old,
        };
        [place.side, other].into_iter().find_map(|side| {
            self.lines
                .iter()
                .position(|line| line.number(side) == Some(place.line))
        })
    }

    /// The gaps between the shown lines, in order, whether they hide lines or not: one before
    /// each run of lines, and one at the end when `tail` says that more may follow.
    fn gaps(&self, tail: bool) -> Vec<Gap> {
        let mut gaps = Vec::new();
        let mut next = (1, 1);
        for (at, line) in self.lines.iter().enumerate() {
            let hidden = line
                .old
                .saturating_sub(next.0)
                .min(line.new.saturating_sub(next.1));
            if at == 0 || (line.old, line.new) != next {
                gaps.push(Gap {
                    before: at,
                    lines: Some(hidden),
                });
            }
            next = line.next();
        }
        let before = self.lines.len();
        let last = if !tail || before == 0 {
            None
        } else if let Some(whole) = &self.whole {
            let total = u32::try_from(whole.len()).unwrap_or(u32::MAX);
            Some((total + 1).saturating_sub(next.1))
                .filter(|hidden| *hidden > 0)
                .map(Some)
        } else {
            self.may_go_on().then_some(None)
        };
        gaps.extend(last.map(|lines| Gap { before, lines }));
        gaps
    }

    /// Git shows three lines after a change, unless the file ends before.
    fn may_go_on(&self) -> bool {
        self.status != Status::Added
            && self.status != Status::Deleted
            && self.lines.len() >= CONTEXT
            && self.lines[self.lines.len() - CONTEXT..]
                .iter()
                .all(|line| line.change == Change::Context && !line.ends)
    }

    /// Takes the whole file as it is now, so that gaps can be opened. False when it is not the
    /// file the diff was made of.
    pub fn complete(&mut self, text: &str) -> bool {
        if self.whole.is_some() {
            return true;
        }
        let whole: Vec<&str> = text.split_terminator('\n').collect();
        let same = |a: &str, b: &str| a.trim_end_matches('\r') == b.trim_end_matches('\r');
        let fits = self.lines.iter().all(|line| {
            line.number(Side::New).is_none_or(|number| {
                whole
                    .get(number as usize - 1)
                    .is_some_and(|text| same(text, self.text(line)))
            })
        });
        if !fits {
            return false;
        }
        self.body.reserve(text.len());
        let mut ranges = Vec::with_capacity(whole.len());
        for line in whole {
            let from = self.body.len();
            self.body.push_str(line);
            ranges.push(from..self.body.len());
        }
        self.whole = Some(ranges);
        true
    }

    #[must_use]
    pub fn is_complete(&self) -> bool {
        self.whole.is_some()
    }

    /// Shows lines of the gap above shown line `before`. Needs the whole file.
    pub fn open(&mut self, before: usize, open: Open) {
        let Some(whole) = &self.whole else {
            return;
        };
        let gaps = self.gaps(true);
        let Some(Gap {
            lines: Some(hidden),
            ..
        }) = gaps.iter().find(|gap| gap.before == before).copied()
        else {
            return;
        };
        let above = before
            .checked_sub(1)
            .map_or((1, 1), |at| self.lines[at].next());
        let shown = match open {
            Open::All => 0..hidden,
            Open::Down => 0..hidden.min(STEP),
            Open::Up => hidden.saturating_sub(STEP)..hidden,
        };
        let opened: Vec<Line> = shown
            .filter_map(|offset| {
                let (old, new) = (above.0 + offset, above.1 + offset);
                Some(Line {
                    change: Change::Context,
                    old,
                    new,
                    text: whole.get(new as usize - 1)?.clone(),
                    ends: false,
                })
            })
            .collect();
        if self.changes.is_none() {
            self.changes = Some(self.lines.clone());
        }
        self.lines.splice(before..before, opened);
    }

    /// Shows every line of the file.
    pub fn open_all(&mut self) {
        for gap in self.gaps(true).into_iter().rev() {
            self.open(gap.before, Open::All);
        }
    }

    /// Shows only the changes again.
    pub fn close(&mut self) {
        if let Some(changes) = self.changes.take() {
            self.lines = changes;
        }
    }

    /// More than the changes is shown.
    #[must_use]
    pub fn opened(&self) -> bool {
        self.changes.is_some()
    }

    /// Every line of the file is shown.
    #[must_use]
    pub fn is_whole(&self) -> bool {
        self.whole.is_some() && self.gaps(true).iter().all(|gap| gap.lines == Some(0))
    }

    /// Quotes the lines of `span`.
    #[must_use]
    pub fn excerpt(&self, span: Span) -> Option<Excerpt> {
        let (start, end) = (self.find(span.start)?, self.find(span.end)?);
        let (first, last, span) = if start <= end {
            (start, end, span)
        } else {
            let turned = Span {
                start: span.end,
                end: span.start,
            };
            (end, start, turned)
        };
        let lines = &self.lines[first..=last];
        Some(Excerpt {
            first,
            last,
            span,
            label: label(lines),
            diff: self.quote(lines),
        })
    }

    fn quote(&self, lines: &[Line]) -> String {
        let mut text = String::new();
        for run in lines.chunk_by(|a, b| a.next() == (b.old, b.new)) {
            if !text.is_empty() {
                text.push('\n');
            }
            write_range(&mut text, run);
            for line in run {
                text.push('\n');
                text.push(line.change.marker());
                text.push_str(self.quoted_text(line));
            }
        }
        text
    }

    /// Finds lines again that `diff` quotes and that were the shown lines `first` to `last`: where
    /// their numbers say when they are still there, else the copy nearest to it.
    #[must_use]
    pub fn relocate(&self, diff: &str, first: usize, last: usize) -> Option<Excerpt> {
        let place = |line: &Line| match line.change {
            Change::Deleted => Place {
                side: Side::Old,
                line: line.old,
            },
            Change::Added | Change::Context => Place {
                side: Side::New,
                line: line.new,
            },
        };
        let rows = |diff: &str| -> Vec<String> {
            diff.lines()
                .filter(|line| !line.starts_with("@@"))
                .map(str::to_owned)
                .collect()
        };
        if let Ok(quoted) = read(diff)
            && let [quoted] = quoted.as_slice()
            && let (Some(start), Some(end)) = (quoted.lines.first(), quoted.lines.last())
            && let Some(here) = self.excerpt(Span {
                start: place(start),
                end: place(end),
            })
            && rows(&here.diff) == rows(diff)
        {
            return Some(here);
        }
        let (first, last) = self.find_quoted(diff, first, last)?;
        self.excerpt(Span {
            start: place(&self.lines[first]),
            end: place(&self.lines[last]),
        })
    }

    fn find_quoted(&self, diff: &str, first: usize, last: usize) -> Option<(usize, usize)> {
        let cut = diff.strip_suffix(CUT);
        let mut rows: Vec<&str> = cut.unwrap_or(diff).split('\n').collect();
        // The cut may fall between two lines or into a line that names the numbers.
        let mut partial = cut.is_some();
        if partial
            && rows
                .last()
                .is_none_or(|row| row.is_empty() || row.starts_with('@'))
        {
            rows.pop();
            partial = false;
        }
        rows.retain(|row| !row.starts_with("@@"));
        if rows.is_empty() {
            return None;
        }
        let matches = |at: usize| {
            rows.iter().enumerate().all(|(offset, row)| {
                let line = &self.lines[at + offset];
                let mut row = row.chars();
                let marked = row.next() == Some(line.change.marker());
                let text = self.quoted_text(line);
                marked
                    && if partial && offset + 1 == rows.len() {
                        text.starts_with(row.as_str())
                    } else {
                        text == row.as_str()
                    }
            })
        };
        let wanted = if cut.is_some() {
            rows.len().max(last.saturating_sub(first) + 1)
        } else {
            rows.len()
        };
        let fits = |at: usize| at + wanted <= self.lines.len();
        // A copy with room for every line wins, then the nearest one.
        let found = (0..(self.lines.len() + 1).saturating_sub(rows.len()))
            .filter(|at| matches(*at))
            .min_by_key(|at| (!fits(*at), at.abs_diff(first)))?;
        Some((found, (found + wanted).min(self.lines.len()) - 1))
    }
}

fn label(lines: &[Line]) -> String {
    let number = |line: &Line| match line.change {
        Change::Deleted => line.old,
        Change::Added | Change::Context => line.new,
    };
    let (Some(first), Some(last)) = (lines.first(), lines.last()) else {
        return "line".to_owned();
    };
    let marker = match first.change {
        Change::Context => "",
        _ if lines.iter().any(|line| line.change != first.change) => "",
        Change::Added => "+",
        Change::Deleted => "-",
    };
    match (number(first), number(last)) {
        (first, last) if first > last => format!("{} lines", lines.len()),
        (first, last) if first == last => format!("{marker}{first}"),
        (first, last) => format!("{marker}{first} to {marker}{last}"),
    }
}

/// `@@ -a,b +c,d @@` for lines that follow one another.
fn write_range(text: &mut String, run: &[Line]) {
    let side = |side: Side, start: u32| {
        let count = run.iter().filter(|line| line.on(side)).count();
        // A side without lines names the line before it.
        (if count == 0 { start - 1 } else { start }, count)
    };
    let (old, new) = run.first().map_or((1, 1), |line| (line.old, line.new));
    let ((old, old_count), (new, new_count)) = (side(Side::Old, old), side(Side::New, new));
    // Writing to a string cannot fail.
    let _ = write!(text, "@@ -{old},{old_count} +{new},{new_count} @@");
}

/// What a row without code says in the diff view.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Row {
    /// Hidden lines of file `file`.
    Gap { file: usize, gap: Gap },
    /// In place of the lines of file `file`.
    Note { file: usize, text: String },
}

/// Files as one text for the diff view, and what stands where in it.
#[derive(Debug, Clone, Default)]
pub struct Drawing {
    pub text: String,
    rows: Vec<Row>,
    /// For each file, the lines of both sides above it.
    starts: Vec<(usize, usize)>,
    end: (usize, usize),
}

/// A file to draw.
#[derive(Debug, Clone, Copy)]
pub struct Drawn<'a> {
    pub diff: &'a FileDiff,
    /// The unchanged lines after the last change can be opened.
    pub tail: bool,
    /// A row to show in place of lines.
    pub note: Option<&'a str>,
}

impl Drawing {
    #[must_use]
    pub fn new<'a>(files: impl IntoIterator<Item = Drawn<'a>>) -> Self {
        let mut drawing = Self::default();
        for (file, drawn) in files.into_iter().enumerate() {
            drawing.starts.push(drawing.end);
            drawing.draw(file, drawn);
        }
        drawing
    }

    fn draw(&mut self, file: usize, drawn: Drawn<'_>) {
        let diff = drawn.diff;
        let text = &mut self.text;
        let previous = diff.previous.as_deref().unwrap_or(&diff.path);
        let _ = writeln!(
            text,
            "diff --git {} {}",
            quote("a/", previous),
            quote("b/", &diff.path)
        );
        match diff.status {
            Status::Added => text.push_str("new file mode 100644\n"),
            Status::Deleted => text.push_str("deleted file mode 100644\n"),
            Status::Renamed => {
                let _ = writeln!(
                    text,
                    "rename from {}\nrename to {}",
                    quote("", previous),
                    quote("", &diff.path)
                );
            }
            Status::Modified => {}
        }
        if diff.binary {
            text.push_str("Binary files differ\n");
        }
        if let Some(note) = drawn.note {
            text.push_str("@@ -0,0 +0,0 @@ ");
            text.extend(note.chars().map(|c| if c.is_control() { ' ' } else { c }));
            text.push('\n');
            self.rows.push(Row::Note {
                file,
                text: note.to_owned(),
            });
            return;
        }
        let gaps = diff.gaps(drawn.tail);
        for (at, gap) in gaps.iter().enumerate() {
            let until = gaps
                .get(at + 1)
                .map_or(diff.lines.len(), |next| next.before);
            let run = &diff.lines[gap.before..until];
            if let Some(last) = run.is_empty().then(|| diff.lines.last()).flatten() {
                let (old, new) = last.next();
                let _ = write!(text, "@@ -{},0 +{},0 @@", old - 1, new - 1);
            } else {
                write_range(text, run);
            }
            match gap.lines {
                Some(0) => {}
                Some(1) => text.push_str(" 1 unmodified line"),
                Some(lines) => {
                    let _ = write!(text, " {lines} unmodified lines");
                }
                None => text.push_str(" More unchanged lines"),
            }
            text.push('\n');
            self.rows.push(Row::Gap { file, gap: *gap });
            for line in run {
                text.push(line.change.marker());
                text.push_str(diff.text(line));
                text.push('\n');
                if line.ends {
                    text.push_str("\\ No newline at end of file\n");
                }
                self.end.0 += usize::from(line.on(Side::Old));
                self.end.1 += usize::from(line.on(Side::New));
            }
        }
    }

    /// Row `index` of those without code, as the diff view counts them.
    #[must_use]
    pub fn row(&self, index: usize) -> Option<&Row> {
        self.rows.get(index)
    }

    /// The file that line `line` of `side` (from 0, over all files) is in, and its line there.
    #[must_use]
    pub fn file_line(&self, side: Side, line: usize) -> Option<(usize, usize)> {
        let of = |start: &(usize, usize)| match side {
            Side::Old => start.0,
            Side::New => start.1,
        };
        if line >= of(&self.end) {
            return None;
        }
        let file = self
            .starts
            .partition_point(|start| of(start) <= line)
            .checked_sub(1)?;
        Some((file, line - of(&self.starts[file])))
    }

    /// The lines of `side` above file `file`.
    #[must_use]
    pub fn above(&self, side: Side, file: usize) -> Option<usize> {
        self.starts.get(file).map(|start| match side {
            Side::Old => start.0,
            Side::New => start.1,
        })
    }
}

impl FileDiff {
    /// The place of the `index`th shown line of `side`.
    #[must_use]
    pub fn place(&self, side: Side, index: usize) -> Option<Place> {
        self.lines
            .iter()
            .filter_map(|line| line.number(side))
            .nth(index)
            .map(|line| Place { side, line })
    }

    /// How many shown lines of its side stand above `place`. A context line counts on the side
    /// it was asked for.
    #[must_use]
    pub fn index(&self, place: Place) -> Option<usize> {
        let at = self
            .lines
            .iter()
            .position(|line| line.number(place.side) == Some(place.line))?;
        Some(
            self.lines[..at]
                .iter()
                .filter(|line| line.on(place.side))
                .count(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PATCH: &str = "\
diff --git a/src/a.rs b/src/a.rs
index 1..2 100644
--- a/src/a.rs
+++ b/src/a.rs
@@ -10,5 +10,6 @@ fn one() {
 ten
-eleven
+Eleven
+more
 twelve
 13
 14
@@ -30 +31,0 @@
-gone
diff --git a/new name.txt b/new name.txt
new file mode 100644
--- /dev/null
+++ b/new name.txt
@@ -0,0 +1,2 @@
+one
+two
\\ No newline at end of file
diff --git \"a/\\303\\251.txt\" b/e.txt
similarity index 100%
rename from \"\\303\\251.txt\"
rename to e.txt
diff --git a/pic.png b/pic.png
Binary files a/pic.png and b/pic.png differ
";

    fn files() -> Vec<FileDiff> {
        read(PATCH).unwrap()
    }

    fn at(side: Side, line: u32) -> Place {
        Place { side, line }
    }

    fn span(a: (Side, u32), b: (Side, u32)) -> Span {
        Span {
            start: at(a.0, a.1),
            end: at(b.0, b.1),
        }
    }

    fn drawing(files: &[FileDiff]) -> Drawing {
        Drawing::new(files.iter().map(|diff| Drawn {
            diff,
            tail: true,
            note: None,
        }))
    }

    #[test]
    fn a_patch_is_read_as_its_files() {
        let files = files();
        let names: Vec<_> = files
            .iter()
            .map(|file| (file.path.as_str(), file.status, file.totals()))
            .collect();
        assert_eq!(
            names,
            [
                ("src/a.rs", Status::Modified, (2, 2)),
                ("new name.txt", Status::Added, (2, 0)),
                ("e.txt", Status::Renamed, (0, 0)),
                ("pic.png", Status::Modified, (0, 0)),
            ]
        );
        assert_eq!(files[2].previous.as_deref(), Some("é.txt"));
        assert!(files[3].binary);
        assert_eq!(read(""), Ok(Vec::new()));
        assert_eq!(read("hello"), Err(Unreadable::Format));
        assert_eq!(read("@@ -x +1 @@\n"), Err(Unreadable::Line(1)));
    }

    #[test]
    fn a_patch_that_was_cut_keeps_what_is_there() {
        let cut = &PATCH[..PATCH.find("+more").unwrap() + 3];
        let files = read(cut).unwrap();
        assert_eq!(files[0].totals(), (2, 1));
        let ended = format!("{}\n[truncated]", &PATCH[..PATCH.find(" twelve").unwrap()]);
        assert_eq!(read(&ended).unwrap()[0].totals(), (2, 1));
    }

    #[test]
    fn what_is_written_reads_back_the_same() {
        let files = files();
        let drawing = drawing(&files);
        assert_eq!(read(&drawing.text).unwrap(), files);
        assert!(
            drawing
                .text
                .contains("@@ -10,5 +10,6 @@ 9 unmodified lines\n")
        );
        assert!(
            drawing
                .text
                .contains("@@ -30,1 +31,0 @@ 15 unmodified lines\n")
        );
    }

    #[test]
    fn lines_of_the_view_are_found_in_their_files_and_back() {
        let files = files();
        let drawing = drawing(&files);
        // Four new lines of the first file and three after them come before the second.
        assert_eq!(drawing.file_line(Side::New, 6), Some((1, 0)));
        assert_eq!(drawing.file_line(Side::New, 8), None);
        assert_eq!(drawing.file_line(Side::Old, 5), Some((0, 5)));
        assert_eq!(files[0].place(Side::Old, 5), Some(at(Side::Old, 30)));
        assert_eq!(files[0].index(at(Side::New, 12)), Some(2));
        assert_eq!(drawing.above(Side::New, 1), Some(6));
        assert_eq!(files[0].index(at(Side::New, 40)), None);
    }

    #[test]
    fn quotes_carry_their_lines_and_numbers() {
        let file = &files()[0];
        let quote = |a, b| file.excerpt(span(a, b)).unwrap();
        let added = quote((Side::New, 11), (Side::New, 12));
        assert_eq!(added.label, "+11 to +12");
        assert_eq!(added.diff, "@@ -11,0 +11,2 @@\n+Eleven\n+more");
        assert_eq!(quote((Side::Old, 11), (Side::Old, 11)).label, "-11");
        assert_eq!(quote((Side::New, 13), (Side::New, 14)).label, "13 to 14");
        let mixed = quote((Side::New, 15), (Side::Old, 30));
        assert_eq!(mixed.label, "15 to 30");
        assert_eq!(
            mixed.diff,
            "@@ -14,1 +15,1 @@\n 14\n@@ -30,1 +31,0 @@\n-gone"
        );
        let turned = quote((Side::New, 12), (Side::Old, 11));
        assert_eq!((turned.first, turned.last), (1, 3));
        assert_eq!(turned.span.start, at(Side::Old, 11));
    }

    #[test]
    fn a_quote_follows_its_lines() {
        let file = &files()[0];
        let quoted = file
            .excerpt(span((Side::New, 11), (Side::New, 12)))
            .unwrap();
        let follow = |file: &FileDiff, quoted: &Excerpt| {
            file.relocate(&quoted.diff, quoted.first, quoted.last)
        };
        assert_eq!(follow(file, &quoted).as_ref(), Some(&quoted));
        let moved = PATCH.replace("@@ -10,5 +10,6 @@", "@@ -60,5 +60,6 @@");
        let moved = &read(&moved).unwrap()[0];
        let found = follow(moved, &quoted).unwrap();
        assert_eq!(found.label, "+61 to +62");
        assert_eq!(follow(file, &found).unwrap(), quoted);
        let gone = PATCH.replace("+more", "+less");
        assert_eq!(follow(&read(&gone).unwrap()[0], &quoted), None);
        let cut = Excerpt {
            diff: format!("@@ -1,0 +1,2 @@\n+Eleven\n+mo{CUT}"),
            ..quoted
        };
        assert_eq!(follow(moved, &cut).unwrap().label, "+61 to +62");
    }

    #[test]
    fn gaps_open_in_steps_and_close_again() {
        let before: Vec<String> = (1..=400).map(|line| format!("line {line}")).collect();
        let mut after = before.clone();
        after[299] = "changed".to_owned();
        let patch = "--- a\n+++ a\n@@ -297,7 +297,7 @@\n line 297\n line 298\n line 299\n-line 300\n+changed\n line 301\n line 302\n line 303\n";
        let mut file = read(patch).unwrap().remove(0);
        assert_eq!(file.gaps(true)[0].lines, Some(296));
        assert_eq!(file.gaps(true)[1].lines, None);
        file.open(0, Open::Up);
        assert_eq!(file.lines().len(), 8);
        assert!(!file.complete(&before.join("\n")));
        assert!(file.complete(&(after.join("\n") + "\n")));
        assert_eq!(file.gaps(true)[1].lines, Some(97));
        file.open(0, Open::Up);
        assert_eq!((file.lines().len(), file.lines()[0].new), (108, 197));
        file.open(0, Open::Down);
        assert_eq!((file.lines()[99].new, file.lines()[100].new), (100, 197));
        assert_eq!(file.gaps(false)[1].lines, Some(96));
        file.open_all();
        assert_eq!((file.lines().len(), file.gaps(true).len()), (401, 1));
        assert_eq!(file.text(&file.lines()[0]), "line 1");
        file.close();
        assert_eq!(file.lines().len(), 8);
    }

    #[test]
    fn a_note_takes_the_place_of_lines() {
        let files = files();
        let drawing = Drawing::new(files.iter().map(|diff| Drawn {
            diff,
            tail: true,
            note: Some("Loading"),
        }));
        assert_eq!(
            drawing.row(1),
            Some(&Row::Note {
                file: 1,
                text: "Loading".to_owned()
            })
        );
        assert!(drawing.text.contains("@@ -0,0 +0,0 @@ Loading\n"));
        assert_eq!(drawing.file_line(Side::New, 0), None);
    }
}
