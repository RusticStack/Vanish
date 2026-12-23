//! One cursor-addressable row, indexed by column.

use std::collections::VecDeque;

use crate::pen::{Pen, RESET};
use crate::width::{char_width, is_detached};

// Strip the oldest styles to bound work and memory on color-per-character output.
const MAX_LINE_RUNS: usize = 2_048;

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

#[derive(Clone, Debug, Default)]
pub(crate) struct Line {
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

impl Line {
    /// Columns in use.
    pub(crate) fn width(&self) -> usize {
        self.cells.len()
    }

    /// UTF-16 units of its text, without escapes.
    pub(crate) fn units(&self) -> usize {
        self.units
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.cells.is_empty() && self.marks.is_empty()
    }

    /// No escape is needed to serialize it.
    fn is_plain(&self) -> bool {
        self.turns == 0
            && self.marks.is_empty()
            && self.cells.front().is_none_or(|c| c.pen == Pen::default())
    }

    /// An upper bound on the serialized length that costs nothing to compute.
    pub(crate) fn serialized_bound(&self) -> usize {
        // The longest escape, two truecolors and every attribute, is under 52 units.
        if self.is_plain() {
            self.units
        } else {
            self.units + (self.turns + self.marks.len() + 2) * 52
        }
    }

    pub(crate) fn clear(&mut self) {
        self.cells.clear();
        self.marks.clear();
        self.base = 0;
        self.units = 0;
        self.turns = 0;
        self.seam = 0;
    }

    /// Returns memory a flood left behind.
    pub(crate) fn shrink(&mut self) {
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
    pub(crate) fn write(&mut self, column: usize, text: &str, pen: Pen) -> usize {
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
    pub(crate) fn insert(&mut self, column: usize, count: usize, pen: Pen) {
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
    pub(crate) fn delete(&mut self, column: usize, count: usize) {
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
    pub(crate) fn erase_end(&mut self, column: usize) {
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
    pub(crate) fn erase_start(&mut self, column: usize) {
        let end = column.saturating_add(1).min(self.cells.len());
        self.split(end);
        self.remove_marks(0, self.marks_past(end));
        self.replace(0, end, std::iter::repeat_n(BLANK, end));
    }

    /// The text printed in columns `from..to`, a cut wide glyph reading as blanks.
    pub(crate) fn text_in(&self, from: usize, to: usize) -> String {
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
    pub(crate) fn trim_start(&mut self, count: usize) -> usize {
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
    pub(crate) fn limit_runs(&mut self) {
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

    /// Appends the text with an SGR escape at each change of pen and a reset after the last.
    pub(crate) fn serialize(&self, out: &mut String) {
        let mut current = Pen::default();
        let mut put = |ch: char, pen: Pen, out: &mut String| {
            if pen != current {
                pen.write_sgr(out);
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
        }
    }
}
