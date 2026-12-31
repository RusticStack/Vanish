//! What the diff panel shows: which files, which of them are open, what still has to be read,
//! and where a line of the view belongs. A search shares their lines with a worker, which
//! indexes matches for navigation and for the visible ranges on both sides.

use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;

use regex::{Regex, RegexBuilder};

use super::kind;
use super::order;
use super::patch::{Drawing, Drawn, Excerpt, FileDiff, Open, Place, Row, Side, Status};

/// The most files and changed lines the server is asked for at once.
const GROUP_FILES: usize = 32;
const GROUP_LINES: u32 = 3_000;
/// The most reads under way at once.
const READS: usize = 4;
/// The most hits a search gives.
const HITS: usize = 100_000;

/// A changed file as the server lists it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Listed {
    pub path: String,
    pub previous: Option<String>,
    pub status: Status,
    pub added: u32,
    pub deleted: u32,
    /// Differs when the change does.
    pub version: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
enum Reading {
    #[default]
    Idle,
    UnderWay(u64),
    Failed(String),
}

#[derive(Debug, Clone, Default)]
struct File {
    listed: Listed,
    diff: Option<Arc<FileDiff>>,
    reading: Reading,
    /// Its lines are older than the list.
    stale: bool,
    /// Too large to show in full.
    cut: bool,
    open: bool,
    /// Shown although tests are hidden: someone asked for it.
    asked_for: bool,
    /// The answer to a group left it out: it is read by itself.
    alone: bool,
}

/// What the header of a file shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Header {
    pub path: String,
    pub previous: Option<String>,
    pub status: Status,
    pub added: u32,
    pub deleted: u32,
    pub open: bool,
    pub cut: bool,
    /// Why its lines could not be read.
    pub failure: Option<String>,
    /// More than the changes is shown.
    pub whole: bool,
    /// The lines around its changes can be shown.
    pub expandable: bool,
}

/// A read to send. Its slot stays occupied even if every file disappears from the list.
#[derive(Debug)]
pub struct Group {
    id: u64,
    files: Vec<Listed>,
}

impl Group {
    #[must_use]
    pub fn files(&self) -> &[Listed] {
        &self.files
    }
}

/// The answer for one file of a group.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Answer {
    pub path: String,
    pub diff: FileDiff,
    pub cut: bool,
}

/// What to look for.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Query {
    pub text: String,
    pub case: bool,
    pub word: bool,
    pub regex: bool,
}

impl Query {
    /// Fails with what is wrong in the expression.
    pub fn compile(&self) -> Result<Regex, String> {
        let text = if self.regex {
            self.text.clone()
        } else {
            regex::escape(&self.text)
        };
        let text = if self.word {
            format!(r"\b(?:{text})\b")
        } else {
            text
        };
        RegexBuilder::new(&text)
            .case_insensitive(!self.case)
            .build()
            .map_err(|error| {
                let said = error.to_string();
                said.lines().last().unwrap_or_default().to_owned()
            })
    }
}

/// A place where the text was found: columns count in UTF-16 units.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Hit {
    /// The file among the shown ones.
    pub file: usize,
    pub place: Place,
    /// The numbers of the line, on each side it is part of.
    pub old: Option<u32>,
    pub new: Option<u32>,
    pub start: usize,
    pub end: usize,
}

/// Loaded files in the order of the comparison. The drawing stays on the UI thread.
pub struct Search(Vec<(usize, Arc<FileDiff>)>);

/// One entry per matching line, even on a line with thousands of matches.
struct FoundLine {
    number: u32,
    hits: Range<usize>,
}

#[derive(Default)]
struct Sides {
    old: Vec<FoundLine>,
    new: Vec<FoundLine>,
}

/// Each match has one place in navigation. Context lines belong to both sides.
#[derive(Default)]
pub struct Hits {
    order: Vec<Hit>,
    files: HashMap<String, Sides>,
    pub more: bool,
}

impl Hits {
    #[must_use]
    pub fn all(&self) -> &[Hit] {
        &self.order
    }

    /// Inclusive, zero-based visible ranges on one side. Each matching line gives its
    /// path, one-based number and range in `all`, once and in navigation order.
    pub fn visible<'a>(
        &self,
        side: Side,
        ranges: impl Iterator<Item = (&'a str, u32, u32)>,
    ) -> Vec<(&'a str, u32, Range<usize>)> {
        let mut ranges: Vec<_> = ranges.filter(|(_, start, end)| start <= end).collect();
        ranges.sort_unstable();
        let mut ranges = ranges.into_iter().peekable();
        let mut visible = Vec::new();
        while let Some((path, first, mut last)) = ranges.next() {
            while let Some((_, _, end)) =
                ranges.next_if(|&(next, start, _)| next == path && start <= last.saturating_add(1))
            {
                last = last.max(end);
            }
            let Some(file) = self.files.get(path) else {
                continue;
            };
            let lines = match side {
                Side::Old => &file.old,
                Side::New => &file.new,
            };
            let from = lines.partition_point(|line| line.number <= first);
            let through = last.saturating_add(1);
            for line in lines[from..]
                .iter()
                .take_while(|line| line.number <= through)
            {
                visible.push((path, line.number, line.hits.clone()));
            }
        }
        visible.sort_unstable_by_key(|(_, _, hits)| hits.start);
        visible
    }
}

/// What opening a gap came to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Opened {
    Done,
    /// The whole file has to be read first: then `complete` and ask again.
    Needs(Listed),
    Nothing,
}

/// The files of one comparison.
#[derive(Debug, Clone, Default)]
pub struct Diff {
    files: Vec<File>,
    fits_one_read: bool,
    next_read: u64,
    pending: Vec<u64>,
    /// Places in `files` of those that are shown.
    shown: Vec<usize>,
    hide_tests: bool,
    /// How a file that was not there before starts.
    open: bool,
    /// The server can give the whole files.
    expandable: bool,
    drawing: Drawing,
}

impl Diff {
    /// `open`: files start open. `expandable`: the lines around the changes can be read.
    #[must_use]
    pub fn new(open: bool, expandable: bool, hide_tests: bool) -> Self {
        Self {
            open,
            expandable,
            hide_tests,
            ..Self::default()
        }
    }

    /// Takes the changed files. What was read of a file that did not change again stays; what
    /// was read of one that did stays until it is read anew.
    pub fn list(&mut self, listed: Vec<Listed>) {
        let mut before = self.previous();
        self.files = listed
            .into_iter()
            .map(|listed| match before.remove_entry(&listed.path) {
                Some((path, mut file)) => {
                    file.listed.path = path;
                    if listed.version.is_none() || listed != file.listed {
                        file.stale = true;
                        file.reading = Reading::Idle;
                    }
                    file.listed = listed;
                    file
                }
                None => File {
                    listed,
                    open: self.open,
                    ..File::default()
                },
            })
            .collect();
        self.arrange();
    }

    /// Takes a comparison that came in one piece.
    pub fn whole(&mut self, diffs: Vec<FileDiff>) {
        let mut before = self.previous();
        self.files = diffs
            .into_iter()
            .map(|diff| {
                let (added, deleted) = diff.totals();
                let known = before.remove(&diff.path);
                File {
                    listed: Listed {
                        path: diff.path.clone(),
                        previous: diff.previous.clone(),
                        status: diff.status,
                        added,
                        deleted,
                        version: None,
                    },
                    diff: Some(Arc::new(diff)),
                    open: known.as_ref().map_or(self.open, |file| file.open),
                    asked_for: known.is_some_and(|file| file.asked_for),
                    ..File::default()
                }
            })
            .collect();
        self.arrange();
    }

    fn previous(&mut self) -> HashMap<String, File> {
        std::mem::take(&mut self.files)
            .into_iter()
            .map(|mut file| (std::mem::take(&mut file.listed.path), file))
            .collect()
    }

    fn arrange(&mut self) {
        self.fits_one_read = self.files.len() <= GROUP_FILES
            && self.files.iter().fold(0_u32, |lines, file| {
                lines
                    .saturating_add(file.listed.added)
                    .saturating_add(file.listed.deleted)
            }) <= GROUP_LINES;
        self.files
            .sort_by(|a, b| order::files(&a.listed.path, &b.listed.path));
        self.show();
    }

    fn show(&mut self) {
        self.shown = (0..self.files.len())
            .filter(|at| {
                let file = &self.files[*at];
                !self.hide_tests || file.asked_for || !kind::is_test(&file.listed.path)
            })
            .collect();
    }

    /// How many files are shown.
    #[must_use]
    pub fn len(&self) -> usize {
        self.shown.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.shown.is_empty()
    }

    fn file(&self, index: usize) -> Option<&File> {
        self.files.get(*self.shown.get(index)?)
    }

    fn file_mut(&mut self, index: usize) -> Option<&mut File> {
        self.files.get_mut(*self.shown.get(index)?)
    }

    /// The paths of the shown files, in order.
    pub fn paths(&self) -> impl Iterator<Item = &str> {
        self.shown
            .iter()
            .map(|at| self.files[*at].listed.path.as_str())
    }

    /// The path of one shown file.
    #[must_use]
    pub fn path(&self, index: usize) -> Option<&str> {
        Some(&self.file(index)?.listed.path)
    }

    #[must_use]
    pub fn index_of(&self, path: &str) -> Option<usize> {
        self.paths().position(|shown| shown == path)
    }

    #[must_use]
    pub fn header(&self, index: usize) -> Option<Header> {
        let file = self.file(index)?;
        Some(Header {
            path: file.listed.path.clone(),
            previous: file.listed.previous.clone(),
            status: file.listed.status,
            added: file.listed.added,
            deleted: file.listed.deleted,
            open: file.open,
            cut: file.cut,
            failure: match &file.reading {
                Reading::Failed(why) => Some(why.clone()),
                Reading::Idle | Reading::UnderWay(_) => None,
            },
            whole: file.diff.as_ref().is_some_and(|diff| diff.is_whole()),
            expandable: self.expandable
                && !file.cut
                && !matches!(file.listed.status, Status::Added | Status::Deleted)
                && file
                    .diff
                    .as_ref()
                    .is_some_and(|diff| !diff.lines().is_empty()),
        })
    }

    /// Lines added and deleted in the shown files.
    #[must_use]
    pub fn totals(&self) -> (u32, u32) {
        self.shown.iter().fold((0, 0), |(added, deleted), at| {
            let listed = &self.files[*at].listed;
            (added + listed.added, deleted + listed.deleted)
        })
    }

    /// How many of all files are tests.
    #[must_use]
    pub fn tests(&self) -> usize {
        self.files
            .iter()
            .filter(|file| kind::is_test(&file.listed.path))
            .count()
    }

    pub fn set_hide_tests(&mut self, hide: bool) {
        self.hide_tests = hide;
        if hide {
            for file in &mut self.files {
                file.asked_for = false;
            }
        }
        self.show();
    }

    pub fn set_open(&mut self, index: usize, open: bool) {
        if let Some(file) = self.file_mut(index) {
            file.open = open;
        }
    }

    /// Opens or closes every shown file.
    pub fn set_all_open(&mut self, open: bool) {
        for at in &self.shown {
            self.files[*at].open = open;
        }
    }

    #[must_use]
    pub fn any_open(&self) -> bool {
        self.shown.iter().any(|at| self.files[*at].open)
    }

    /// Opens the file at `path`, also when it is a hidden test. Its index.
    pub fn reveal(&mut self, path: &str) -> Option<usize> {
        let file = self
            .files
            .iter_mut()
            .find(|file| file.listed.path == path)?;
        file.open = true;
        if self.hide_tests && kind::is_test(path) {
            file.asked_for = true;
            self.show();
        }
        self.index_of(path)
    }

    /// Reads everything again that was read.
    pub fn refresh(&mut self) {
        for file in &mut self.files {
            file.stale = true;
            file.reading = Reading::Idle;
        }
    }

    /// Reads a file again after it failed.
    pub fn retry(&mut self, index: usize) {
        if let Some(file) = self.file_mut(index)
            && matches!(file.reading, Reading::Failed(_))
        {
            file.reading = Reading::Idle;
            file.stale = true;
        }
    }

    /// The reads to send now, those from the shown file `near` on first. They count as under way
    /// until `answered`, `failed` or `cancel`.
    pub fn reads(&mut self, near: usize) -> Vec<Group> {
        let mut groups = Vec::new();
        if self.pending.len() >= READS {
            return groups;
        }
        let start = near.min(self.shown.len());
        let mut wanted: Vec<usize> = self.shown[start..]
            .iter()
            .chain(&self.shown[..start])
            .copied()
            .filter(|at| {
                let file = &self.files[*at];
                file.reading == Reading::Idle
                    && if file.diff.is_none() {
                        file.open || self.fits_one_read
                    } else {
                        file.stale
                    }
            })
            .collect();
        while self.pending.len() < READS && !wanted.is_empty() {
            // Git takes much longer for a renamed file: the others do not wait for one.
            let renamed = self.files[wanted[0]].listed.previous.is_some();
            let mut lines = 0_u32;
            let alone = self.files[wanted[0]].alone;
            let mut group = Vec::new();
            wanted.retain(|at| {
                let File {
                    listed, alone: own, ..
                } = &self.files[*at];
                let more = lines
                    .saturating_add(listed.added)
                    .saturating_add(listed.deleted);
                let room = group.len() < GROUP_FILES && more <= GROUP_LINES;
                let fits = group.is_empty() || (room && !alone && !own);
                if listed.previous.is_some() != renamed || !fits {
                    return true;
                }
                lines = more;
                group.push(*at);
                false
            });
            let id = self.next_read;
            self.next_read = id.wrapping_add(1);
            self.pending.push(id);
            let files = group
                .into_iter()
                .map(|at| {
                    self.files[at].reading = Reading::UnderWay(id);
                    self.files[at].listed.clone()
                })
                .collect();
            groups.push(Group { id, files });
        }
        groups
    }

    /// The list can drop or replace files while a request is away. Only the files
    /// still waiting on this particular request can use its answer.
    fn finish(&mut self, group: &Group) -> impl Iterator<Item = &mut File> {
        if let Some(at) = self.pending.iter().position(|id| *id == group.id) {
            self.pending.swap_remove(at);
        }
        let id = group.id;
        self.files
            .iter_mut()
            .filter(move |file| file.reading == Reading::UnderWay(id))
    }

    /// The comparison left the screen before the request was sent.
    pub fn cancel(&mut self, group: &Group) {
        for file in self.finish(group) {
            file.reading = Reading::Idle;
        }
    }

    /// Takes the answer to a group. The server leaves a file out when the answer gets too long:
    /// that one is read by itself. True when the answer still belongs to this view.
    pub fn answered(&mut self, group: &Group, answers: Vec<Answer>) -> bool {
        let mut answers = answers;
        let mut changed = false;
        for file in self.finish(group) {
            changed = true;
            let asked = &file.listed;
            let answer = answers
                .iter()
                .position(|answer| answer.path == asked.path)
                .map(|at| answers.swap_remove(at));
            if answer.is_none() && (asked.added > 0 || asked.deleted > 0) {
                file.reading = if group.files.len() > 1 {
                    file.alone = true;
                    Reading::Idle
                } else {
                    Reading::Failed(GONE.to_owned())
                };
                continue;
            }
            let (diff, cut) = answer.map_or_else(
                || (without_lines(asked), false),
                |answer| (answer.diff, answer.cut),
            );
            file.stale = false;
            file.reading = Reading::Idle;
            file.cut = cut;
            file.diff = Some(Arc::new(diff));
        }
        changed
    }

    pub fn failed(&mut self, group: &Group, why: &str) -> bool {
        let mut changed = false;
        for file in self.finish(group) {
            changed = true;
            file.reading = Reading::Failed(why.to_owned());
        }
        changed
    }

    /// Every open file as one text for the view. Closed ones are only named in it, so that a
    /// large comparison costs what is open.
    pub fn draw(&mut self) -> &str {
        let names: Vec<FileDiff> = self
            .shown
            .iter()
            .map(|at| without_lines(&self.files[*at].listed))
            .collect();
        self.drawing = Drawing::new(self.shown.iter().zip(&names).map(|(at, name)| {
            let file = &self.files[*at];
            let bare = Drawn {
                diff: name,
                tail: false,
                note: None,
            };
            if !file.open {
                return bare;
            }
            match (&file.diff, &file.reading) {
                (Some(diff), _) => Drawn {
                    diff,
                    tail: self.expandable && !file.cut,
                    note: diff.lines().is_empty().then(|| nothing(diff)),
                },
                (None, Reading::Failed(why)) => Drawn {
                    note: Some(why),
                    ..bare
                },
                (None, Reading::Idle | Reading::UnderWay(_)) => Drawn {
                    note: Some(LOADING),
                    ..bare
                },
            }
        }));
        &self.drawing.text
    }

    /// Row `index` of those without code, as the view counts them.
    #[must_use]
    pub fn row(&self, index: usize) -> Option<&Row> {
        self.drawing.row(index)
    }

    /// Where line `line` of `side` of the whole view is.
    #[must_use]
    pub fn place(&self, side: Side, line: usize) -> Option<(usize, Place)> {
        let (file, line) = self.drawing.file_line(side, line)?;
        Some((file, self.lines(file)?.place(side, line)?))
    }

    /// The line of the view that shows `place` of a file, when it shows it.
    #[must_use]
    pub fn view_line(&self, file: usize, place: Place) -> Option<usize> {
        self.file(file)?.open.then_some(())?;
        Some(self.drawing.above(place.side, file)? + self.lines(file)?.index(place)?)
    }

    /// The shown file `path` when line `line` of `side`, or any above it, is among its lines.
    #[must_use]
    pub fn passed(&self, path: &str, side: Side, line: u32) -> Option<usize> {
        let index = self.index_of(path)?;
        let first = self.lines(index)?.place(side, 0)?;
        (first.line <= line).then_some(index)
    }

    /// The lines of a shown file, once they were read.
    #[must_use]
    pub fn lines(&self, index: usize) -> Option<&FileDiff> {
        self.file(index)?.diff.as_deref()
    }

    /// Which hidden lines row `index` stands for: the file, and the line below them.
    #[must_use]
    pub fn gap(&self, index: usize) -> Option<(String, usize)> {
        let Row::Gap { file, gap } = self.drawing.row(index)? else {
            return None;
        };
        Some((self.file(*file)?.listed.path.clone(), gap.before))
    }

    /// Opens lines above line `before` of a file.
    pub fn open_gap(&mut self, path: &str, before: usize, open: Open) -> Opened {
        let Some(file) = self.index_of(path) else {
            return Opened::Nothing;
        };
        self.with_whole(file, |diff| diff.open(before, open))
    }

    /// Shows the whole file, or only its changes again.
    pub fn show_whole(&mut self, index: usize, whole: bool) -> Opened {
        if whole {
            self.with_whole(index, FileDiff::open_all)
        } else {
            if let Some(diff) = self.file_mut(index).and_then(|file| file.diff.as_mut()) {
                Arc::make_mut(diff).close();
            }
            Opened::Done
        }
    }

    fn with_whole(&mut self, index: usize, act: impl FnOnce(&mut FileDiff)) -> Opened {
        let expandable = self.expandable;
        let Some(file) = self.file_mut(index).filter(|file| !file.cut) else {
            return Opened::Nothing;
        };
        let Some(diff) = &mut file.diff else {
            return Opened::Nothing;
        };
        if !diff.is_complete() {
            return if expandable {
                Opened::Needs(file.listed.clone())
            } else {
                Opened::Nothing
            };
        }
        act(Arc::make_mut(diff));
        Opened::Done
    }

    /// Takes the text of a whole file. Fails when it is not the one of the comparison.
    pub fn complete(&mut self, path: &str, text: &str) -> Result<(), &'static str> {
        let file = self.files.iter_mut().find(|file| file.listed.path == path);
        let Some(diff) = file.and_then(|file| file.diff.as_mut()) else {
            return Ok(());
        };
        if Arc::make_mut(diff).complete(text) {
            Ok(())
        } else {
            Err("This file changed since the diff was loaded. Refresh the diff to expand it.")
        }
    }

    /// Follows a quote to where its lines are now.
    #[must_use]
    pub fn relocate(
        &self,
        path: &str,
        diff: &str,
        first: usize,
        last: usize,
    ) -> Option<(usize, Excerpt)> {
        let index = self.index_of(path)?;
        let found = self.lines(index)?.relocate(diff, first, last)?;
        Some((index, found))
    }

    /// Shares the loaded files with a search worker, including closed ones.
    #[must_use]
    pub fn searchable(&self) -> Search {
        Search(
            self.shown
                .iter()
                .enumerate()
                .filter_map(|(index, at)| Some((index, self.files[*at].diff.clone()?)))
                .collect(),
        )
    }

    /// Looks in every loaded file. The second value says there are more hits than these.
    pub fn find(&self, query: &Query) -> Result<(Vec<Hit>, bool), String> {
        let hits = self.searchable().find(query, || false)?;
        Ok((hits.order, hits.more))
    }
}

impl Search {
    /// A superseded search stops without publishing partial results.
    pub fn find(&self, query: &Query, mut cancelled: impl FnMut() -> bool) -> Result<Hits, String> {
        let mut hits = Hits::default();
        if query.text.is_empty() || cancelled() {
            return Ok(hits);
        }
        let regex = query.compile()?;
        for (index, diff) in &self.0 {
            if cancelled() {
                return Ok(Hits::default());
            }
            let mut sides = Sides::default();
            for line in diff.lines() {
                if cancelled() {
                    return Ok(Hits::default());
                }
                let text = diff.text(line);
                let first = hits.order.len();
                let (mut byte, mut column) = (0, 0);
                for (n, found) in regex.find_iter(text).enumerate() {
                    if (n + 1).is_multiple_of(256) && cancelled() {
                        return Ok(Hits::default());
                    }
                    if found.is_empty() {
                        continue;
                    }
                    if hits.order.len() == HITS {
                        hits.more = true;
                        break;
                    }
                    let side = if line.on(Side::New) {
                        Side::New
                    } else {
                        Side::Old
                    };
                    let start = column + text[byte..found.start()].encode_utf16().count();
                    column = start + found.as_str().encode_utf16().count();
                    byte = found.end();
                    hits.order.push(Hit {
                        file: *index,
                        place: Place {
                            side,
                            line: line.number(side).unwrap_or_default(),
                        },
                        old: line.number(Side::Old),
                        new: line.number(Side::New),
                        start,
                        end: column,
                    });
                }
                if first < hits.order.len() {
                    let span = |number| FoundLine {
                        number,
                        hits: first..hits.order.len(),
                    };
                    if let Some(old) = line.number(Side::Old) {
                        sides.old.push(span(old));
                    }
                    if let Some(new) = line.number(Side::New) {
                        sides.new.push(span(new));
                    }
                }
                if hits.more {
                    break;
                }
            }
            if !sides.old.is_empty() || !sides.new.is_empty() {
                hits.files
                    .entry(diff.path.clone())
                    .and_modify(|prior| {
                        prior.old.append(&mut sides.old);
                        prior.new.append(&mut sides.new);
                    })
                    .or_insert(sides);
            }
            if hits.more {
                break;
            }
        }
        // A pasted patch can have repeated paths or hunks out of line order.
        for sides in hits.files.values_mut() {
            if cancelled() {
                return Ok(Hits::default());
            }
            sides.old.sort_unstable_by_key(|line| line.number);
            sides.new.sort_unstable_by_key(|line| line.number);
        }
        Ok(hits)
    }
}

const GONE: &str = "Diff no longer available. Refresh the comparison.";

/// Stands in for lines that are on their way.
pub const LOADING: &str = "Loading diff…";

fn without_lines(listed: &Listed) -> FileDiff {
    FileDiff::named(listed.path.clone(), listed.previous.clone(), listed.status)
}

fn nothing(diff: &FileDiff) -> &'static str {
    if diff.binary {
        "Binary file"
    } else if diff.status == Status::Renamed {
        "Renamed without changes"
    } else if diff.status == Status::Added || diff.status == Status::Deleted {
        "Empty file"
    } else {
        "No lines to show"
    }
}

#[cfg(test)]
mod tests {
    use super::super::patch;
    use super::*;

    fn listed(path: &str, added: u32) -> Listed {
        Listed {
            path: path.to_owned(),
            added,
            version: Some("1".to_owned()),
            ..Listed::default()
        }
    }

    fn one(path: &str, text: &str) -> FileDiff {
        let patch = format!("diff --git a/{path} b/{path}\n@@ -5,3 +5,4 @@\n a\n+{text}\n b\n c\n");
        patch::read(&patch).unwrap().remove(0)
    }

    fn answer(path: &str, text: &str) -> Answer {
        Answer {
            path: path.to_owned(),
            diff: one(path, text),
            cut: false,
        }
    }

    fn many() -> Diff {
        let mut diff = Diff::new(false, true, false);
        diff.list((0..100).map(|n| listed(&format!("f{n}"), 100)).collect());
        diff
    }

    #[test]
    fn singleton_reads_release_one_slot_even_on_retry_and_out_of_order_answers() {
        let mut diff = Diff::new(true, true, false);
        diff.list(
            (0..12)
                .map(|i| listed(&format!("f{i}"), GROUP_LINES))
                .collect(),
        );
        let groups = diff.reads(0);
        assert_eq!(groups.len(), READS);
        assert!(groups.iter().all(|group| group.files().len() == 1));
        assert!(diff.reads(0).is_empty());
        for (i, group) in groups.iter().enumerate().rev() {
            diff.failed(group, "offline");
            diff.retry(i);
            let again = diff.reads(i);
            assert_eq!(again.len(), 1);
            assert_eq!(again[0].files(), group.files());
            assert!(!diff.answered(group, vec![answer(&group.files()[0].path, "late")]));
            diff.retry(i);
            assert!(diff.reads(0).is_empty());
        }
        assert!(!diff.draw().contains("late"));
    }

    #[test]
    fn a_replaced_list_keeps_slots_until_the_old_reads_end() {
        let mut diff = Diff::new(true, true, false);
        let files = |version: &str| {
            (0..10)
                .map(|i| Listed {
                    version: Some(version.to_owned()),
                    ..listed(&format!("f{i}"), GROUP_LINES)
                })
                .collect()
        };
        diff.list(files("old"));
        let old = diff.reads(0);
        diff.list(Vec::new());
        diff.list(files("new"));
        assert!(diff.reads(7).is_empty());
        assert!(!diff.answered(&old[0], vec![answer("f0", "late")]));
        let near = diff.reads(7);
        assert_eq!(near.len(), 1);
        assert_eq!(near[0].files()[0].path, "f7");
        diff.cancel(&near[0]);
        diff.cancel(&near[0]);
        let back = diff.reads(0);
        assert_eq!(back.len(), 1);
        assert_eq!(back[0].files()[0].path, "f0");
        assert!(diff.answered(&back[0], vec![answer("f0", "fresh")]));
        assert!(!diff.failed(&old[0], "late"));
        assert!(diff.draw().contains("fresh"));
        assert_eq!(diff.header(0).unwrap().failure, None);
    }

    #[test]
    fn collapsed_prefetch_follows_the_size_of_the_current_list() {
        let mut diff = Diff::new(false, true, false);
        diff.list((0..5_000).map(|i| listed(&format!("f{i}"), 1)).collect());
        assert!(diff.reads(2_500).is_empty());
        diff.list(vec![listed("f7", GROUP_LINES), listed("f8", 1)]);
        assert!(diff.reads(0).is_empty());
        diff.list(vec![listed("f7", GROUP_LINES - 1), listed("f8", 1)]);
        assert_eq!(diff.reads(0)[0].files().len(), 2);
    }

    #[test]
    fn a_large_comparison_reads_only_what_is_open() {
        let mut diff = many();
        assert!(diff.reads(0).is_empty());
        assert_eq!(diff.draw().lines().count(), 100);
        diff.set_open(2, true);
        let groups = diff.reads(0);
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].files(), [listed("f2", 100)]);
        assert!(diff.draw().contains(LOADING));
        diff.answered(&groups[0], vec![answer("f2", "x")]);
        assert!(diff.draw().contains("\n+x\n"));
        assert!(diff.reads(0).is_empty());
        diff.set_all_open(true);
        let sizes: Vec<_> = diff
            .reads(50)
            .iter()
            .map(|group| group.files().len())
            .collect();
        assert_eq!(sizes, [30, 30, 30, 9]);
    }

    #[test]
    fn a_small_comparison_is_read_before_anyone_opens_it() {
        let mut diff = Diff::new(false, true, false);
        let renamed = Listed {
            previous: Some("old".to_owned()),
            ..listed("new", 1)
        };
        diff.list(vec![listed("b", 1), renamed, listed("a", 1)]);
        let groups = diff.reads(0);
        assert_eq!(groups[0].files(), [listed("a", 1), listed("b", 1)]);
        assert_eq!(groups[1].files().len(), 1);
        diff.failed(&groups[1], "gone");
        assert_eq!(diff.header(2).unwrap().failure.as_deref(), Some("gone"));
        assert!(diff.reads(0).is_empty());
        diff.retry(2);
        assert_eq!(diff.reads(0).len(), 1);
    }

    #[test]
    fn a_file_the_answer_left_out_is_read_by_itself() {
        let mut diff = Diff::new(true, true, false);
        diff.list(vec![listed("a", 1), listed("b", 1), listed("c", 1)]);
        let groups = diff.reads(0);
        diff.answered(&groups[0], vec![answer("a", "x")]);
        let groups = diff.reads(0);
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].files(), [listed("b", 1)]);
        assert_eq!(groups[1].files(), [listed("c", 1)]);
        diff.answered(&groups[0], vec![answer("b", "y")]);
        diff.answered(&groups[1], Vec::new());
        assert_eq!(diff.header(1).unwrap().failure, None);
        assert_eq!(diff.header(2).unwrap().failure.as_deref(), Some(GONE));
        assert!(diff.reads(0).is_empty());
        assert_eq!(diff.passed("b", Side::New, 5), Some(1));
        assert_eq!(diff.passed("b", Side::New, 4), None);
    }

    #[test]
    fn a_new_list_keeps_what_did_not_change() {
        let mut diff = Diff::new(true, true, false);
        diff.list(vec![listed("a", 1), listed("b", 1)]);
        let groups = diff.reads(0);
        diff.answered(&groups[0], vec![answer("a", "x"), answer("b", "y")]);
        diff.set_open(0, false);
        let changed = Listed {
            version: Some("2".to_owned()),
            ..listed("b", 2)
        };
        diff.list(vec![changed.clone(), listed("a", 1), listed("c", 1)]);
        assert!(!diff.header(0).unwrap().open && diff.header(2).unwrap().open);
        // The old lines stay until the new ones are there.
        assert!(diff.draw().contains("\n+y\n"));
        let groups = diff.reads(0);
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].files(), [changed, listed("c", 1)]);
    }

    #[test]
    fn a_revealed_file_keeps_its_pending_read_when_another_file_replaces_its_row() {
        let mut diff = Diff::new(false, true, true);
        let test = listed("b.test.ts", 1);
        diff.list(vec![test.clone(), listed("c.ts", 1)]);
        assert_eq!(diff.reveal(&test.path), Some(0));
        let reads = diff.reads(0);
        diff.list(vec![test.clone(), listed("a.ts", 1)]);
        assert!(diff.answered(
            &reads[0],
            vec![answer(&test.path, "kept"), answer("c.ts", "old")]
        ));
        assert_eq!(diff.index_of(&test.path), Some(1));
        assert!(diff.draw().contains("\n+kept\n"));
        let next = diff.reads(0);
        assert_eq!(next[0].files(), [listed("a.ts", 1)]);

        diff.whole(vec![one(&test.path, "new"), one("c.ts", "third")]);
        assert!(!diff.answered(&next[0], vec![answer("a.ts", "late")]));
        assert_eq!(diff.index_of(&test.path), Some(0));
        assert!(diff.draw().contains("\n+new\n"));
        assert!(!diff.header(1).unwrap().open);
    }

    #[test]
    fn hidden_tests_come_back_when_asked_for() {
        let mut diff = Diff::new(false, true, true);
        diff.list(vec![listed("a.ts", 1), listed("a.test.ts", 5)]);
        assert_eq!((diff.len(), diff.tests(), diff.totals()), (1, 1, (1, 0)));
        assert_eq!(diff.reveal("a.test.ts"), Some(0));
        assert!(diff.header(0).unwrap().open);
        diff.set_hide_tests(true);
        assert_eq!(diff.len(), 1);
    }

    #[test]
    fn lines_of_the_view_belong_to_files() {
        let mut diff = Diff::new(true, true, false);
        diff.whole(vec![one("b", "y"), one("a", "x")]);
        diff.set_open(0, false);
        diff.draw();
        let place = Place {
            side: Side::New,
            line: 6,
        };
        assert_eq!(diff.place(Side::New, 1), Some((1, place)));
        assert_eq!(diff.view_line(1, place), Some(1));
        assert_eq!(diff.view_line(0, place), None);
        diff.set_open(0, true);
        diff.draw();
        assert_eq!(diff.view_line(1, place), Some(5));
    }

    #[test]
    fn a_gap_opens_once_the_file_is_there() {
        let mut diff = Diff::new(true, true, false);
        diff.whole(vec![one("a", "x")]);
        diff.draw();
        let (path, before) = diff.gap(0).unwrap();
        assert_eq!((path.as_str(), before), ("a", 0));
        assert_eq!(
            diff.open_gap("a", 0, Open::All),
            Opened::Needs(Listed {
                version: None,
                ..listed("a", 1)
            })
        );
        assert!(diff.complete("a", "1\n2\n3\n4\nother\n").is_err());
        diff.complete("a", "1\n2\n3\n4\na\nx\nb\nc\n9\n").unwrap();
        assert_eq!(diff.open_gap("a", 0, Open::All), Opened::Done);
        assert!(diff.draw().contains("@@ -1,7 +1,8 @@\n 1\n"));
        assert!(diff.draw().contains(" 1 unmodified line\n"));
        assert_eq!(diff.show_whole(0, false), Opened::Done);
        assert_eq!(diff.lines(0).unwrap().lines().len(), 4);
    }

    #[test]
    fn a_search_looks_in_closed_files_too() {
        let mut diff = Diff::new(false, true, false);
        diff.whole(vec![one("a", "é foo Food"), one("b", "none")]);
        let query = |text: &str, case, word, regex| Query {
            text: text.to_owned(),
            case,
            word,
            regex,
        };
        let (hits, more) = diff.find(&query("foo", false, false, false)).unwrap();
        assert_eq!((hits.len(), more), (2, false));
        assert_eq!((hits[0].start, hits[0].end, hits[0].place.line), (2, 5, 6));
        assert_eq!(
            diff.find(&query("foo", false, true, false))
                .unwrap()
                .0
                .len(),
            1
        );
        assert_eq!(
            diff.find(&query("fo+d", true, false, true))
                .unwrap()
                .0
                .len(),
            0
        );
        assert_eq!(diff.find(&query("", true, false, true)).unwrap().0.len(), 0);
        assert!(diff.find(&query("(", true, false, true)).is_err());
    }

    #[test]
    fn a_viewport_finds_the_same_matches_as_walking_the_patch() {
        let mut diff = Diff::new(false, true, false);
        let mut files = patch::read(
            "diff --git a/a b/a\n@@ -5,3 +8,4 @@\n-x🙂x\n+éxжx\n+🙂x\n x🙂x\n x\n@@ -2 +2 @@\n x\n",
        )
        .unwrap();
        files.push(one("b", "𐐀x\u{301}x"));
        diff.whole(files);
        let query = Query {
            text: "x|🙂|$".to_owned(),
            regex: true,
            ..Query::default()
        };
        let hits = diff.searchable().find(&query, || false).unwrap();
        let regex = query.compile().unwrap();
        let mut expected = Vec::new();
        for file in 0..diff.len() {
            let patch = diff.lines(file).unwrap();
            for line in patch.lines() {
                let text = patch.text(line);
                for found in regex.find_iter(text).filter(|m| !m.is_empty()) {
                    let side = if line.on(Side::New) {
                        Side::New
                    } else {
                        Side::Old
                    };
                    expected.push(Hit {
                        file,
                        place: Place {
                            side,
                            line: line.number(side).unwrap(),
                        },
                        old: line.number(Side::Old),
                        new: line.number(Side::New),
                        start: text[..found.start()].encode_utf16().count(),
                        end: text[..found.end()].encode_utf16().count(),
                    });
                }
            }
        }
        assert_eq!(hits.all(), expected);
        assert!(!hits.more);
        for side in [Side::Old, Side::New] {
            let check = |runs: &[(&str, u32, u32)]| {
                let indexed: Vec<_> = hits
                    .visible(side, runs.iter().copied())
                    .into_iter()
                    .flat_map(|(path, line, indices)| indices.map(move |at| (at, path, line)))
                    .collect();
                let walked: Vec<_> = expected
                    .iter()
                    .enumerate()
                    .filter_map(|(at, hit)| {
                        let path = diff.path(hit.file)?;
                        let line = match side {
                            Side::Old => hit.old,
                            Side::New => hit.new,
                        }?;
                        runs.iter()
                            .any(|&(p, start, end)| {
                                path == p && start < line && line <= end.saturating_add(1)
                            })
                            .then_some((at, path, line))
                    })
                    .collect();
                assert_eq!(indexed, walked, "{side:?} {runs:?}");
            };
            for first in 0..=12 {
                for last in first..=12 {
                    check(&[("a", first, last)]);
                }
            }
            check(&[
                ("b", 5, 5),
                ("a", 9, 10),
                ("a", 0, 9),
                ("a", 1, 1),
                ("gone", 0, 9),
            ]);
            check(&[("a", 0, 1), ("a", 9, u32::MAX), ("a", 6, 3)]);
            check(&[]);
        }
    }

    #[test]
    fn the_last_match_is_indexed_even_when_a_long_line_reaches_the_limit() {
        let query = Query {
            text: "x".to_owned(),
            ..Query::default()
        };
        for count in [HITS, HITS + 1] {
            let mut diff = Diff::default();
            diff.whole(vec![one("a", &format!("🙂{}", "x".repeat(count)))]);
            let hits = diff.searchable().find(&query, || false).unwrap();
            assert_eq!(hits.all().len(), HITS);
            assert_eq!(hits.more, count > HITS);
            assert_eq!(hits.all()[HITS - 1].end, HITS + 2);
            assert_eq!(
                hits.visible(Side::New, [("a", 5, 5), ("a", 5, 6)].into_iter()),
                [("a", 6, 0..HITS)]
            );
        }
    }

    #[test]
    fn a_cancelled_search_stops_inside_a_long_line_and_discards_partial_matches() {
        let mut diff = Diff::default();
        diff.whole(vec![one("a", &"x".repeat(HITS))]);
        let mut checks = 0;
        let query = Query {
            text: "x".to_owned(),
            ..Query::default()
        };
        let hits = diff
            .searchable()
            .find(&query, || {
                checks += 1;
                checks >= 10
            })
            .unwrap();
        assert!(hits.all().is_empty());
        assert!(hits.files.is_empty());
        assert_eq!(checks, 10);
    }

    /// Metadata first, as in the comparison panel. Excludes Git, transport and parsing.
    #[test]
    #[ignore = "measures"]
    fn listed_comparisons() {
        use std::time::Instant;

        for (files, open, lines) in [(500, 500, 50), (5_000, 8, 50), (20, 20, 1_500)] {
            let patch = format!(
                "diff --git a/a b/a\n@@ -1,{lines} +1,{lines} @@\n{}",
                "-    return load(\"retry\", false);\n+    return load(\"retry\", true);\n"
                    .repeat(lines)
            );
            let sample = patch::read(&patch).unwrap().remove(0);
            let count = u32::try_from(lines).unwrap();
            let query = Query {
                text: "retry".to_owned(),
                ..Query::default()
            };
            let mut first = Vec::new();
            let mut drawing = Vec::new();
            let mut search = Vec::new();
            let mut batches = Vec::new();
            let mut pending = 0;
            for _ in 0..21 {
                let mut diff = Diff::new(false, true, false);
                diff.list(
                    (0..files)
                        .map(|i| Listed {
                            deleted: count,
                            ..listed(&format!("src/file{i}.rs"), count)
                        })
                        .collect(),
                );
                let near = files / 2;
                for i in 0..open {
                    diff.set_open((near + i) % files, true);
                }
                batches.clear();
                let start = Instant::now();
                let mut groups = diff.reads(near);
                while !groups.is_empty() {
                    pending = pending.max(groups.len());
                    let group = groups.remove(0);
                    let answers = group
                        .files()
                        .iter()
                        .map(|asked| {
                            let mut diff = sample.clone();
                            diff.path.clone_from(&asked.path);
                            Answer {
                                path: asked.path.clone(),
                                diff,
                                cut: false,
                            }
                        })
                        .collect();
                    diff.answered(&group, answers);
                    if batches.is_empty() {
                        let _ = std::hint::black_box(diff.draw());
                        first.push(start.elapsed());
                    }
                    batches.push(group.files().len());
                    groups.extend(diff.reads(near));
                }
                let start = Instant::now();
                let _ = std::hint::black_box(diff.draw());
                drawing.push(start.elapsed());
                let start = Instant::now();
                assert_eq!(diff.find(&query).unwrap().0.len(), open * lines * 2);
                search.push(start.elapsed());
            }
            first.sort();
            drawing.sort();
            search.sort();
            println!(
                "{files} files, {open} open, {lines} changes per side: groups {batches:?}, peak {pending}, p95 first {:?}, redraw {:?}, search {:?}",
                first[19], drawing[19], search[19]
            );
        }
    }

    /// 500 files and 50,000 changed lines: `cargo test --release -- --ignored --nocapture large`.
    #[test]
    #[ignore = "measures"]
    fn large() {
        let mut patch = String::new();
        for file in 0..500 {
            patch.push_str(&format!(
                "diff --git a/src/f{file}.rs b/src/f{file}.rs\n@@ -1,50 +1,50 @@\n"
            ));
            for line in 0..50 {
                patch.push_str(&format!("-    let value{line} = load(\"retry\", {line}, false);\n+    let value{line} = load(\"retry\", {line}, true);\n"));
            }
        }
        let clock = std::time::Instant::now();
        let files = patch::read(&patch).unwrap();
        println!("read {} bytes in {:?}", patch.len(), clock.elapsed());
        let mut diff = Diff::new(true, true, false);
        diff.whole(files);
        let clock = std::time::Instant::now();
        println!("drew {} bytes in {:?}", diff.draw().len(), clock.elapsed());
        let clock = std::time::Instant::now();
        let query = Query {
            text: "value4".to_owned(),
            ..Query::default()
        };
        println!(
            "found {} in {:?}",
            diff.find(&query).unwrap().0.len(),
            clock.elapsed()
        );
        let clock = std::time::Instant::now();
        let place = diff.place(Side::New, 24_999);
        println!("placed {place:?} in {:?}", clock.elapsed());
    }
}
