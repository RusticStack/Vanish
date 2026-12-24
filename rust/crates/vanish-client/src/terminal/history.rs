//! The lines that scrolled off the screen, kept as text with style spans.
//!
//! The emulator's own rows cost 24 bytes per cell, 30 MB for 10,000 lines. Here a line costs its
//! text and a few dozen bytes. Lines are whole: they wrap at whatever width the screen has.

use std::collections::VecDeque;

use super::row::{Link, Row, Span, byte_at, width};

const MAX_LINES: usize = 10_000;
/// Text and spans of all lines together.
const MAX_BYTES: usize = 4 * 1024 * 1024;

struct Line {
    text: Box<str>,
    /// None for text without any style.
    spans: Box<[Span]>,
    links: Option<Box<[Link]>>,
    width: u32,
    /// How many rows it takes at the history's width.
    rows: u32,
    /// The next line continues this one: it was too long to be kept as one.
    joined: bool,
}

impl Line {
    fn bytes(&self) -> usize {
        size_of::<Self>() + self.text.len() + size_of_val(&*self.spans)
    }

    /// Whether every character is one byte and one cell.
    fn is_plain(&self) -> bool {
        self.text.len() == self.width as usize
    }

    fn wrap(&mut self, cols: usize) -> usize {
        let rows = if self.width as usize <= cols {
            1
        } else if self.is_plain() {
            self.text.len().div_ceil(cols)
        } else {
            1 + breaks(&self.text, cols).count()
        };
        self.rows = u32::try_from(rows).unwrap_or(u32::MAX);
        self.rows()
    }

    fn rows(&self) -> usize {
        self.rows as usize
    }

    /// The byte where row `row` of this line starts.
    fn row_start(&self, row: usize, cols: usize) -> usize {
        if row == 0 {
            0
        } else if self.is_plain() {
            (row * cols).min(self.text.len())
        } else {
            breaks(&self.text, cols)
                .nth(row - 1)
                .unwrap_or(self.text.len())
        }
    }
}

/// The bytes where the second and later rows start when `text` wraps at `cols`.
fn breaks(text: &str, cols: usize) -> impl Iterator<Item = usize> {
    let mut used = 0;
    text.char_indices().filter_map(move |(byte, c)| {
        let cells = width(c);
        if used + cells > cols {
            used = cells;
            return Some(byte);
        }
        used += cells;
        None
    })
}

/// A place in the history that stays when the width changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Place {
    line: usize,
    byte: usize,
}

pub(super) struct History {
    lines: VecDeque<Line>,
    cols: usize,
    /// Rows of all lines at `cols`.
    rows: usize,
    bytes: usize,
}

impl History {
    pub fn new(cols: usize) -> Self {
        Self {
            lines: VecDeque::new(),
            cols,
            rows: 0,
            bytes: 0,
        }
    }

    pub fn rows(&self) -> usize {
        self.rows
    }

    pub fn clear(&mut self) {
        *self = Self::new(self.cols);
    }

    /// Adds a line and takes its text out of `row`. Returns how many rows the oldest lines took
    /// that had to go.
    pub fn push(&mut self, row: &mut Row) -> usize {
        let mut line = Line {
            text: row.text.as_str().into(),
            spans: match row.spans.as_slice() {
                [only] if only.style == Default::default() => Box::default(),
                spans => spans.into(),
            },
            links: (!row.links.is_empty()).then(|| row.links.as_slice().into()),
            width: u32::try_from(row.width).unwrap_or(u32::MAX),
            rows: 1,
            joined: row.wrapped,
        };
        row.clear();
        self.rows += line.wrap(self.cols);
        self.bytes += line.bytes();
        self.lines.push_back(line);
        let mut dropped = 0;
        while self.lines.len() > MAX_LINES || (self.bytes > MAX_BYTES && self.lines.len() > 1) {
            let Some(line) = self.lines.pop_front() else {
                break;
            };
            self.bytes -= line.bytes();
            dropped += line.rows();
        }
        self.rows -= dropped;
        dropped
    }

    pub fn resize(&mut self, cols: usize) {
        self.cols = cols;
        self.rows = self.lines.iter_mut().map(|line| line.wrap(cols)).sum();
    }

    /// The line that row `row` belongs to, and which of the line's rows it is.
    fn find(&self, row: usize) -> Option<(usize, usize)> {
        if row >= self.rows {
            return None;
        }
        // From the nearer end: the screen mostly shows the newest rows.
        if row > self.rows / 2 {
            let mut start = self.rows;
            for (index, line) in self.lines.iter().enumerate().rev() {
                start -= line.rows();
                if row >= start {
                    return Some((index, row - start));
                }
            }
        } else {
            let mut start = 0;
            for (index, line) in self.lines.iter().enumerate() {
                let rows = line.rows();
                if row < start + rows {
                    return Some((index, row - start));
                }
                start += rows;
            }
        }
        None
    }

    /// Reads row `row` into `out`. False when there is none.
    pub fn read(&self, row: usize, out: &mut Row) -> bool {
        out.clear();
        let Some((index, part)) = self.find(row) else {
            return false;
        };
        let line = &self.lines[index];
        let start = line.row_start(part, self.cols);
        let end = line.row_start(part + 1, self.cols);
        out.wrapped = end < line.text.len() || line.joined;
        out.text.push_str(&line.text[start..end]);
        out.width = if line.is_plain() {
            end - start
        } else {
            out.text.chars().map(width).sum()
        };
        let within = |byte: u32| (byte as usize).clamp(start, end) - start;
        if line.spans.is_empty() {
            out.spans.push(Span {
                end: u32::try_from(end - start).unwrap_or(u32::MAX),
                style: Default::default(),
            });
        }
        let mut covered = 0;
        for span in &line.spans {
            let span_end = within(span.end);
            if span_end > covered {
                covered = span_end;
                out.spans.push(Span {
                    end: u32::try_from(span_end).unwrap_or(u32::MAX),
                    style: span.style,
                });
            }
        }
        for link in line.links.iter().flatten() {
            let (from, to) = (within(link.start), within(link.end));
            if from < to {
                out.links.push(Link {
                    start: u32::try_from(from).unwrap_or(u32::MAX),
                    end: u32::try_from(to).unwrap_or(u32::MAX),
                    target: link.target.clone(),
                });
            }
        }
        true
    }

    pub fn place(&self, row: usize) -> Option<Place> {
        let (line, part) = self.find(row)?;
        Some(Place {
            line,
            byte: self.lines[line].row_start(part, self.cols),
        })
    }

    pub fn row_of(&self, place: Place) -> usize {
        let before: usize = self
            .lines
            .iter()
            .take(place.line)
            .map(Line::rows)
            .sum();
        before + self.position(place.line, place.byte).0
    }

    /// The row within line `line`, and the column, where `byte` is.
    pub fn position(&self, line: usize, byte: usize) -> (usize, usize) {
        let Some(line) = self.lines.get(line) else {
            return (0, 0);
        };
        if line.is_plain() {
            return (byte / self.cols, byte % self.cols);
        }
        let (mut row, mut start) = (0, 0);
        for at in breaks(&line.text, self.cols) {
            if at > byte {
                break;
            }
            row += 1;
            start = at;
        }
        let column = line.text[start..byte.max(start)].chars().map(width).sum();
        (row, column)
    }

    /// Every line's number, first row and text.
    pub fn lines_from_newest(&self) -> impl Iterator<Item = (usize, usize, &str)> {
        let mut start = self.rows;
        self.lines
            .iter()
            .enumerate()
            .rev()
            .map(move |(index, line)| {
                start -= line.rows();
                (index, start, &*line.text)
            })
    }

    #[cfg(test)]
    pub fn bytes(&self) -> usize {
        self.bytes
    }
}

/// Cuts `row` at `cells` cells.
pub(super) fn truncate(row: &mut Row, cells: usize) {
    let end = byte_at(&row.text, cells);
    row.text.truncate(end);
    row.width = row.width.min(cells);
}
