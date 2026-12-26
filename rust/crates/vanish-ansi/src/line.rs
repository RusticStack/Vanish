//! One cursor-addressable row, indexed by column.

use std::collections::VecDeque;

use crate::pen::{Pen, RESET};
use crate::width::{char_width, is_detached};

// Strip the oldest styles to bound work and memory on color-per-character output.
const MAX_LINE_RUNS: usize = 2_048;
const SPACES: &str = "                                                                                                                                ";

#[derive(Clone, Copy, Debug)]
struct Cell {
    /// NUL marks the second cell of a wide glyph; NUL itself is never printed.
    ch: char,
    pen: Pen,
}

const CONTINUATION: char = '\0';
const BLANK: Cell = Cell {
    ch: ' ',
    pen: Pen::DEFAULT,
};

impl Cell {
    fn units(self) -> usize {
        if self.ch == CONTINUATION {
            0
        } else {
            self.ch.len_utf16()
        }
    }
}

/// A zero-width character, kept beside the cells so that a column is a cell index.
#[derive(Clone, Copy, Debug)]
struct Mark {
    /// Cells before it, plus the line's `base`.
    at: usize,
    ch: char,
    pen: Pen,
}

#[derive(Clone, Copy, Debug)]
struct Run {
    /// Exclusive byte offset into `FlatLine::text`.
    end: usize,
    pen: Pen,
}

/// Compact representation for append-only lines: UTF-8 bytes plus coalesced pen runs.
/// Falls back to [`CellLine`] on cursor-backward edits, non-ASCII front trims, or `text_in`.
#[derive(Clone, Debug, Default)]
struct FlatLine {
    text: String,
    /// Trimmed prefix bytes so front trims on endless lines are O(1) amortized.
    start: usize,
    /// Non-empty coalesced runs covering `text[start..]`; adjacent runs have distinct pens.
    runs: Vec<Run>,
    cols: usize,
    units: usize,
    /// True iff `text[start..]` contains only ASCII bytes (1 byte == 1 column == 1 UTF-16 unit).
    ascii_only: bool,
    /// True iff `text[start..]` may contain a zero-width combining mark.
    has_marks: bool,
    /// Exclusive byte offset of a flattened `limit_runs` prefix that still counts as one extra run.
    seam_end: usize,
}

impl FlatLine {
    fn is_empty(&self) -> bool {
        self.start == self.text.len()
    }

    fn is_plain(&self) -> bool {
        self.runs.is_empty() || (self.runs.len() == 1 && self.runs[0].pen == Pen::DEFAULT)
    }

    fn serialized_bound(&self) -> usize {
        if self.is_plain() {
            self.units
        } else {
            self.units + (self.runs.len() + 2) * 52
        }
    }

    fn clear(&mut self) {
        self.text.clear();
        self.start = 0;
        self.runs.clear();
        self.cols = 0;
        self.units = 0;
        self.ascii_only = true;
        self.has_marks = false;
        self.seam_end = 0;
    }

    fn shrink(&mut self) {
        if self.text.capacity() > 2 * self.text.len() + 256 {
            if self.start > 0 {
                self.compact();
            }
            self.text.shrink_to_fit();
        }
        if self.runs.capacity() > 2 * self.runs.len() + 64 {
            self.runs.shrink_to_fit();
        }
    }

    fn compact(&mut self) {
        let drop = self.start;
        if drop == 0 {
            return;
        }
        self.text.drain(..drop);
        for run in &mut self.runs {
            run.end -= drop;
        }
        self.seam_end = self.seam_end.saturating_sub(drop);
        self.start = 0;
    }

    fn extend_run(&mut self, end: usize, pen: Pen) {
        if let Some(last) = self.runs.last_mut()
            && last.pen == pen
        {
            last.end = end;
        } else {
            self.runs.push(Run { end, pen });
        }
    }

    fn push_spaces(&mut self, mut count: usize) {
        if count == 0 {
            return;
        }
        if self.is_empty() {
            self.ascii_only = true;
        }
        self.text.reserve(count);
        self.cols += count;
        self.units += count;
        while count > 0 {
            let chunk = count.min(SPACES.len());
            self.text.push_str(&SPACES[..chunk]);
            count -= chunk;
        }
        self.extend_run(self.text.len(), Pen::DEFAULT);
    }

    fn write_end(&mut self, column: usize, text: &str, pen: Pen) -> usize {
        if self.is_empty() {
            self.ascii_only = true;
            self.has_marks = false;
        }
        if column > self.cols {
            self.push_spaces(column - self.cols);
        }
        if text.is_empty() {
            return 0;
        }
        if text.is_ascii() {
            let len = text.len();
            self.text.push_str(text);
            self.extend_run(self.text.len(), pen);
            self.cols += len;
            self.units += len;
            return len;
        }
        let mut added_cols = 0usize;
        let mut added_units = 0usize;
        let mut saw_mark = false;
        for ch in text.chars() {
            let w = char_width(ch);
            added_cols += w;
            added_units += ch.len_utf16();
            saw_mark |= w == 0;
        }
        self.ascii_only = false;
        self.has_marks |= saw_mark;
        self.text.push_str(text);
        self.extend_run(self.text.len(), pen);
        self.cols += added_cols;
        self.units += added_units;
        added_cols
    }

    fn erase_end_ascii(&mut self, column: usize) {
        let target = self.start + column;
        self.text.truncate(target);
        while let Some((last, rest)) = self.runs.split_last_mut() {
            if last.end <= target {
                break;
            }
            if rest.last().is_none_or(|prev| prev.end < target) {
                last.end = target;
                break;
            }
            self.runs.pop();
        }
        if self.seam_end >= target {
            self.seam_end = 0;
        }
        self.cols = column;
        self.units = column;
    }

    fn trim_start_ascii(&mut self, count: usize) -> usize {
        let drop = count.min(self.cols);
        if drop == 0 {
            return 0;
        }
        let new_start = self.start + drop;
        self.start = new_start;
        self.cols -= drop;
        self.units -= drop;
        if self.seam_end <= new_start {
            self.seam_end = 0;
        }
        let mut dead = 0;
        while dead < self.runs.len() && self.runs[dead].end <= new_start {
            dead += 1;
        }
        if dead > 0 {
            self.runs.drain(..dead);
        }
        if self.start == self.text.len() {
            self.clear();
        } else if self.start > 4096 && self.start > self.text.len() / 2 {
            self.compact();
        }
        drop
    }

    fn limit_runs_no_marks(&mut self) {
        let total = self.runs.len() + usize::from(self.seam_end > self.start);
        if total <= MAX_LINE_RUNS {
            return;
        }
        let keep = MAX_LINE_RUNS / 8;
        if self.runs.len() <= keep {
            return;
        }
        let flatten = self.runs.len() - keep;
        let flat_end = self.runs[flatten - 1].end;
        let joined = self.runs[flatten].pen == Pen::DEFAULT;
        if joined {
            self.runs.drain(..flatten);
            self.seam_end = flat_end;
        } else {
            self.runs[flatten - 1].pen = Pen::DEFAULT;
            if flatten > 1 {
                self.runs.drain(..flatten - 1);
            }
            self.seam_end = 0;
        }
    }

    /// Returns the number of SGR escape bytes written (all ASCII, so bytes == UTF-16 units).
    fn serialize(&self, out: &mut String) -> usize {
        if self.is_plain() {
            out.push_str(&self.text[self.start..]);
            return 0;
        }
        let start = out.len();
        out.reserve(self.units);
        let mut current = Pen::DEFAULT;
        let mut pos = self.start;
        for run in &self.runs {
            if run.pen != current {
                run.pen.write_sgr(out);
                current = run.pen;
            }
            out.push_str(&self.text[pos..run.end]);
            pos = run.end;
        }
        if current != Pen::DEFAULT {
            out.push_str(RESET);
        }
        (out.len() - start) - (self.text.len() - self.start)
    }

    fn to_cell_line(&self) -> CellLine {
        let mut cells = CellLine::default();
        if self.is_empty() {
            return cells;
        }
        cells.cells.reserve(self.cols);
        let mut pos = self.start;
        let mut seam_cols = 0usize;
        for run in &self.runs {
            if self.seam_end > pos && self.seam_end <= run.end {
                seam_cols =
                    cells.width() + crate::width::text_width(&self.text[pos..self.seam_end]);
            }
            let slice = &self.text[pos..run.end];
            cells.write(cells.width(), slice, run.pen);
            pos = run.end;
        }
        cells.seam = seam_cols;
        cells
    }
}

#[derive(Clone, Debug, Default)]
struct CellLine {
    cells: VecDeque<Cell>,
    /// In print order.
    marks: VecDeque<Mark>,
    /// Cells ever trimmed from the start, so that a trim need not renumber the marks.
    base: usize,
    units: usize,
    /// Neighboring cells with different pens.
    turns: usize,
    /// Length of a flattened prefix that still counts as its own run.
    seam: usize,
}

impl CellLine {
    /// Columns in use.
    fn width(&self) -> usize {
        self.cells.len()
    }

    /// UTF-16 units of its text, without escapes.
    fn units(&self) -> usize {
        self.units
    }

    fn is_empty(&self) -> bool {
        self.cells.is_empty() && self.marks.is_empty()
    }

    /// No escape is needed to serialize it.
    fn is_plain(&self) -> bool {
        self.turns == 0
            && self.marks.is_empty()
            && self.cells.front().is_none_or(|c| c.pen == Pen::default())
    }

    /// An upper bound on the serialized length that costs nothing to compute.
    fn serialized_bound(&self) -> usize {
        // The longest escape, two truecolors and every attribute, is under 52 units.
        if self.is_plain() {
            self.units
        } else {
            self.units + (self.turns + self.marks.len() + 2) * 52
        }
    }

    fn clear(&mut self) {
        self.cells.clear();
        self.marks.clear();
        self.base = 0;
        self.units = 0;
        self.turns = 0;
        self.seam = 0;
    }

    /// Returns memory a flood left behind.
    fn shrink(&mut self) {
        if self.cells.capacity() > 2 * self.cells.len() + 256 {
            self.cells.shrink_to_fit();
        }
        if self.marks.capacity() > 2 * self.marks.len() + 64 {
            self.marks.shrink_to_fit();
        }
    }

    /// The cells in `from..to`, as far as they exist.
    fn span(&self, from: usize, to: usize) -> impl Iterator<Item = &Cell> {
        let to = to.min(self.cells.len());
        self.cells.range(from.min(to)..to)
    }

    /// Pen changes between neighbors inside `from..to`.
    fn turns_within(&self, from: usize, to: usize) -> usize {
        let mut cells = self.span(from, to);
        let Some(mut last) = cells.next().map(|c| c.pen) else {
            return 0;
        };
        cells.fold(0, |turns, cell| {
            turns + usize::from(std::mem::replace(&mut last, cell.pen) != cell.pen)
        })
    }

    fn push(&mut self, cell: Cell) {
        if self.cells.back().is_some_and(|last| last.pen != cell.pen) {
            self.turns += 1;
        }
        self.units += cell.units();
        self.cells.push_back(cell);
    }

    /// The one way cells change other than by appending: `from..to` becomes `new`.
    fn replace(&mut self, from: usize, to: usize, new: impl ExactSizeIterator<Item = Cell>) {
        let len = self.cells.len();
        let to = to.min(len);
        let from = from.min(to);
        let count = new.len();
        if from == len {
            for cell in new {
                self.push(cell);
            }
            return;
        }
        self.seam = 0;
        let before = self.turns_within(from.saturating_sub(1), (to + 1).min(len));
        self.units -= self.span(from, to).map(|c| c.units()).sum::<usize>();
        if count == to - from {
            for (i, cell) in (from..to).zip(new) {
                self.units += cell.units();
                if let Some(slot) = self.cells.get_mut(i) {
                    *slot = cell;
                }
            }
        } else if count == 0 {
            self.cells.drain(from..to);
        } else {
            let mut rest = self.cells.split_off(to);
            self.cells.truncate(from);
            for cell in new {
                self.units += cell.units();
                self.cells.push_back(cell);
            }
            self.cells.append(&mut rest);
        }
        let after = self.turns_within(
            from.saturating_sub(1),
            (from + count + 1).min(self.cells.len()),
        );
        self.turns = self.turns + after - before;
    }

    /// Index of the first mark that follows more than `column` cells.
    fn marks_past(&self, column: usize) -> usize {
        let key = self.base + column;
        self.marks.partition_point(|m| m.at <= key)
    }

    /// Removes the marks at indices `from..to`.
    fn remove_marks(&mut self, from: usize, to: usize) {
        if from >= to || to > self.marks.len() {
            return;
        }
        for mark in self.marks.range(from..to) {
            self.units -= mark.ch.len_utf16();
        }
        self.marks.drain(from..to);
    }

    /// Turns a wide glyph that `column` would cut in half into two blanks, without its marks.
    fn split(&mut self, column: usize) {
        if column == 0 || self.cells.get(column).is_none_or(|c| c.ch != CONTINUATION) {
            return;
        }
        let Some(pen) = self.cells.get(column).map(|c| c.pen) else {
            return;
        };
        self.remove_marks(self.marks_past(column), self.marks_past(column + 1));
        self.replace(
            column - 1,
            column + 1,
            [Cell { ch: ' ', pen }; 2].into_iter(),
        );
    }

    fn pad(&mut self, column: usize) {
        while self.cells.len() < column {
            self.push(BLANK);
        }
    }

    fn push_mark(&mut self, ch: char, pen: Pen) {
        self.units += ch.len_utf16();
        let at = self.base + self.cells.len();
        self.marks.push_back(Mark { at, ch, pen });
    }

    /// Prints `text` from `column` over what is there; returns the columns it took.
    fn write(&mut self, column: usize, text: &str, pen: Pen) -> usize {
        if column >= self.cells.len() {
            self.pad(column);
            self.cells.reserve(text.len());
            if text.is_ascii() {
                if self.cells.back().is_some_and(|last| last.pen != pen) && !text.is_empty() {
                    self.turns += 1;
                }
                self.units += text.len();
                self.cells.extend(text.bytes().map(|byte| Cell {
                    ch: char::from(byte),
                    pen,
                }));
                return text.len();
            }
            for ch in text.chars() {
                match char_width(ch) {
                    0 => self.push_mark(ch, pen),
                    width => {
                        self.push(Cell { ch, pen });
                        if width == 2 {
                            self.push(Cell {
                                ch: CONTINUATION,
                                pen,
                            });
                        }
                    }
                }
            }
            return self.cells.len() - column;
        }

        let mut cells = Vec::with_capacity(text.len());
        let mut marks = Vec::new();
        for ch in text.chars() {
            match char_width(ch) {
                0 => marks.push(Mark {
                    at: self.base + column + cells.len(),
                    ch,
                    pen,
                }),
                width => {
                    cells.push(Cell { ch, pen });
                    if width == 2 {
                        cells.push(Cell {
                            ch: CONTINUATION,
                            pen,
                        });
                    }
                }
            }
        }
        let width = cells.len();
        self.split(column);
        if width > 0 {
            self.split(column + width);
            self.remove_marks(self.marks_past(column), self.marks_past(column + width));
        }
        self.replace(column, column + width, cells.into_iter());
        if !marks.is_empty() {
            let at = self.marks_past(column);
            let mut rest = self.marks.split_off(at);
            for mark in marks {
                self.units += mark.ch.len_utf16();
                self.marks.push_back(mark);
            }
            self.marks.append(&mut rest);
        }
        width
    }

    /// Opens `count` blank cells at `column`, which must be inside the line.
    fn insert(&mut self, column: usize, count: usize, pen: Pen) {
        self.split(column);
        let from = self.marks_past(column);
        for mark in self.marks.iter_mut().skip(from) {
            mark.at += count;
        }
        self.replace(
            column,
            column,
            std::iter::repeat_n(Cell { ch: ' ', pen }, count),
        );
    }

    /// Deletes `count` cells at `column`, pulling the rest left.
    fn delete(&mut self, column: usize, count: usize) {
        if column >= self.cells.len() {
            return;
        }
        let end = column.saturating_add(count).min(self.cells.len());
        self.split(column);
        self.split(end);
        self.remove_marks(self.marks_past(column), self.marks_past(end));
        let from = self.marks_past(column);
        for mark in self.marks.iter_mut().skip(from) {
            mark.at -= end - column;
        }
        if column == 0 {
            self.remove_marks(0, self.marks_past(0));
        }
        self.replace(column, end, std::iter::empty());
    }

    /// Erases from `column` to the end.
    fn erase_end(&mut self, column: usize) {
        self.split(column);
        if column < self.cells.len() {
            self.remove_marks(self.marks_past(column), self.marks.len());
            self.replace(column, self.cells.len(), std::iter::empty());
        }
        if column == 0 {
            self.remove_marks(0, self.marks.len());
        }
    }

    /// Blanks the start of the line through `column`.
    fn erase_start(&mut self, column: usize) {
        let end = column.saturating_add(1).min(self.cells.len());
        self.split(end);
        self.remove_marks(0, self.marks_past(end));
        self.replace(0, end, std::iter::repeat_n(BLANK, end));
    }

    /// The text printed in columns `from..to`, a cut wide glyph reading as blanks.
    fn text_in(&self, from: usize, to: usize) -> String {
        let to = to.min(self.cells.len());
        let mut out = String::new();
        let mut column = from.min(to);
        while column < to {
            let Some(cell) = self.cells.get(column) else {
                break;
            };
            let wide = self
                .cells
                .get(column + 1)
                .is_some_and(|c| c.ch == CONTINUATION);
            let end = column + if wide { 2 } else { 1 };
            if cell.ch == CONTINUATION || end > to {
                out.push(' ');
                column += 1;
                continue;
            }
            out.push(cell.ch);
            let marks = self.marks_past(end - 1)..self.marks_past(end);
            out.extend(self.marks.range(marks).map(|m| m.ch));
            column = end;
        }
        out
    }

    /// Characters and their widths in print order; a mark is zero wide.
    fn walk(&self) -> impl Iterator<Item = (char, usize)> {
        let mut marks = self.marks.iter().peekable();
        let mut column = 0;
        std::iter::from_fn(move || {
            if let Some(mark) = marks.next_if(|m| m.at <= self.base + column) {
                return Some((mark.ch, 0));
            }
            let cell = self.cells.get(column)?;
            column += 1;
            let mut width = 1;
            if self.cells.get(column).is_some_and(|c| c.ch == CONTINUATION) {
                column += 1;
                width = 2;
            }
            Some((cell.ch, width))
        })
    }

    /// Drops at least `count` UTF-16 units from the start, ending before a whole glyph; returns the
    /// columns removed.
    fn trim_start(&mut self, count: usize) -> usize {
        // An unmarked ASCII stretch cuts anywhere.
        if self.marks.is_empty()
            && self
                .span(0, count + 1)
                .all(|c| c.ch.is_ascii() && c.ch != CONTINUATION)
        {
            let columns = count.min(self.cells.len());
            self.remove_start(columns);
            return columns;
        }
        let (mut units, mut columns, mut marks) = (0, 0, 0);
        // What `is_detached` looks back at: the last character that could carry a modifier, and
        // whether a regional indicator is waiting for its pair.
        let mut base = None;
        let mut odd_flag = false;
        for (ch, width) in self.walk() {
            let flag = matches!(ch, '\u{1F1E6}'..='\u{1F1FF}');
            if units >= count {
                let preceding = if flag {
                    odd_flag.then_some('\u{1F1E6}')
                } else {
                    base
                };
                if !is_detached(ch, preceding.into_iter()) {
                    break;
                }
            }
            units += ch.len_utf16();
            columns += width;
            marks += usize::from(width == 0);
            odd_flag = flag && !odd_flag;
            if !matches!(ch, '\u{180B}'..='\u{180F}' | '\u{FE00}'..='\u{FE0F}' | '\u{E0100}'..='\u{E01EF}')
            {
                base = Some(ch);
            }
        }
        self.remove_marks(0, marks);
        self.remove_start(columns);
        columns
    }

    fn remove_start(&mut self, columns: usize) {
        let seam = self.seam.saturating_sub(columns);
        self.replace(0, columns, std::iter::empty());
        self.seam = seam;
        self.base += columns;
    }

    /// Unstyles all but the newest runs once there are too many.
    fn limit_runs(&mut self) {
        if self.turns + 1 + usize::from(self.seam > 0) <= MAX_LINE_RUNS {
            return;
        }
        let mut start = self.cells.len().saturating_sub(1);
        let mut runs = 1;
        while start > 0 {
            if self.turns_within(start - 1, start + 1) == 1 {
                if runs == MAX_LINE_RUNS / 8 {
                    break;
                }
                runs += 1;
            }
            start -= 1;
        }
        for cell in self.cells.iter_mut().take(start) {
            cell.pen = Pen::default();
        }
        let past = self.marks_past(start);
        for mark in self.marks.iter_mut().take(past) {
            mark.pen = Pen::default();
        }
        self.turns = self.turns_within(0, self.cells.len());
        let joined = self
            .cells
            .get(start)
            .is_some_and(|c| c.pen == Pen::default());
        self.seam = if joined { start } else { 0 };
    }

    /// Appends the text with an SGR escape at each change of pen and a reset after the last;
    /// returns the escape bytes written (all ASCII, so bytes == UTF-16 units).
    fn serialize(&self, out: &mut String) -> usize {
        let mut current = Pen::default();
        let mut esc_bytes = 0usize;
        let mut put = |ch: char, pen: Pen, out: &mut String| {
            if pen != current {
                let before = out.len();
                pen.write_sgr(out);
                esc_bytes += out.len() - before;
                current = pen;
            }
            out.push(ch);
        };
        if self.is_plain() {
            out.reserve(self.units);
            out.extend(
                self.cells
                    .iter()
                    .map(|c| c.ch)
                    .filter(|&c| c != CONTINUATION),
            );
            return 0;
        } else if self.marks.is_empty() {
            for cell in &self.cells {
                if cell.ch != CONTINUATION {
                    put(cell.ch, cell.pen, out);
                }
            }
        } else {
            let mut marks = self.marks.iter().peekable();
            for column in 0..=self.cells.len() {
                while let Some(mark) = marks.next_if(|m| m.at <= self.base + column) {
                    put(mark.ch, mark.pen, out);
                }
                if let Some(cell) = self.cells.get(column)
                    && cell.ch != CONTINUATION
                {
                    put(cell.ch, cell.pen, out);
                }
            }
        }
        if current != Pen::default() {
            out.push_str(RESET);
            esc_bytes += RESET.len();
        }
        esc_bytes
    }
}

#[derive(Clone, Debug)]
enum Repr {
    Flat(FlatLine),
    Cells(CellLine),
}

#[derive(Clone, Debug)]
pub(crate) struct Line(Repr);

impl Default for Line {
    fn default() -> Self {
        Self(Repr::Flat(FlatLine {
            ascii_only: true,
            ..FlatLine::default()
        }))
    }
}

impl Line {
    fn with_cells<R>(&mut self, f: impl FnOnce(&mut CellLine) -> R) -> R {
        if let Repr::Flat(flat) = &self.0 {
            self.0 = Repr::Cells(flat.to_cell_line());
        }
        if let Repr::Cells(cells) = &mut self.0 {
            f(cells)
        } else {
            // Unreachable after replacing Flat with Cells above.
            let mut cells = CellLine::default();
            f(&mut cells)
        }
    }

    /// Columns in use.
    pub(crate) fn width(&self) -> usize {
        match &self.0 {
            Repr::Flat(f) => f.cols,
            Repr::Cells(c) => c.width(),
        }
    }

    /// UTF-16 units of its text, without escapes.
    pub(crate) fn units(&self) -> usize {
        match &self.0 {
            Repr::Flat(f) => f.units,
            Repr::Cells(c) => c.units(),
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        match &self.0 {
            Repr::Flat(f) => f.is_empty(),
            Repr::Cells(c) => c.is_empty(),
        }
    }

    /// An upper bound on the serialized length that costs nothing to compute.
    pub(crate) fn serialized_bound(&self) -> usize {
        match &self.0 {
            Repr::Flat(f) => f.serialized_bound(),
            Repr::Cells(c) => c.serialized_bound(),
        }
    }

    pub(crate) fn clear(&mut self) {
        match &mut self.0 {
            Repr::Flat(f) => f.clear(),
            Repr::Cells(c) => {
                c.clear();
                *self = Self::default();
            }
        }
    }

    /// Returns memory a flood left behind.
    pub(crate) fn shrink(&mut self) {
        match &mut self.0 {
            Repr::Flat(f) => f.shrink(),
            Repr::Cells(c) => c.shrink(),
        }
    }

    /// Prints `text` from `column` over what is there; returns the columns it took.
    pub(crate) fn write(&mut self, column: usize, text: &str, pen: Pen) -> usize {
        if let Repr::Flat(f) = &mut self.0
            && column >= f.cols
        {
            return f.write_end(column, text, pen);
        }
        self.with_cells(|c| c.write(column, text, pen))
    }

    /// Opens `count` blank cells at `column`, which must be inside the line.
    pub(crate) fn insert(&mut self, column: usize, count: usize, pen: Pen) {
        self.with_cells(|c| c.insert(column, count, pen));
    }

    /// Deletes `count` cells at `column`, pulling the rest left.
    pub(crate) fn delete(&mut self, column: usize, count: usize) {
        if let Repr::Flat(f) = &self.0
            && column >= f.cols
        {
            return;
        }
        self.with_cells(|c| c.delete(column, count));
    }

    /// Erases from `column` to the end.
    pub(crate) fn erase_end(&mut self, column: usize) {
        match &mut self.0 {
            Repr::Flat(f) if column == 0 => f.clear(),
            Repr::Flat(f) if column >= f.cols => {}
            Repr::Flat(f) if f.ascii_only => f.erase_end_ascii(column),
            Repr::Flat(_) => self.with_cells(|c| c.erase_end(column)),
            Repr::Cells(c) => c.erase_end(column),
        }
    }

    /// Blanks the start of the line through `column`.
    pub(crate) fn erase_start(&mut self, column: usize) {
        self.with_cells(|c| c.erase_start(column));
    }

    /// The text printed in columns `from..to`, a cut wide glyph reading as blanks.
    pub(crate) fn text_in(&self, from: usize, to: usize) -> String {
        match &self.0 {
            Repr::Flat(f) => {
                if f.ascii_only {
                    let from = from.min(f.cols);
                    let to = to.min(f.cols);
                    return f.text[f.start + from..f.start + to].to_owned();
                }
                f.to_cell_line().text_in(from, to)
            }
            Repr::Cells(c) => c.text_in(from, to),
        }
    }

    /// Drops at least `count` UTF-16 units from the start, ending before a whole glyph; returns the
    /// columns removed.
    pub(crate) fn trim_start(&mut self, count: usize) -> usize {
        if let Repr::Flat(f) = &mut self.0
            && f.ascii_only
        {
            return f.trim_start_ascii(count);
        }
        self.with_cells(|c| c.trim_start(count))
    }

    /// Unstyles all but the newest runs once there are too many.
    pub(crate) fn limit_runs(&mut self) {
        match &mut self.0 {
            Repr::Flat(f) => {
                if f.runs.len() + usize::from(f.seam_end > f.start) <= MAX_LINE_RUNS {
                    return;
                }
                if !f.has_marks {
                    f.limit_runs_no_marks();
                } else {
                    self.with_cells(CellLine::limit_runs);
                }
            }
            Repr::Cells(c) => c.limit_runs(),
        }
    }

    /// Appends the text with an SGR escape at each change of pen and a reset after the last;
    /// returns the escape bytes written (all ASCII, so bytes == UTF-16 units).
    pub(crate) fn serialize(&self, out: &mut String) -> usize {
        match &self.0 {
            Repr::Flat(f) => f.serialize(out),
            Repr::Cells(c) => c.serialize(out),
        }
    }
}
