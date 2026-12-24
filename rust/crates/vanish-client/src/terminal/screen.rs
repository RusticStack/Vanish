//! A terminal without a window: what a program printed, as rows, with scrolling, selection,
//! search and links.
//!
//! `alacritty_terminal` emulates. It keeps only the newest rows of its history; older ones move to
//! [`History`], which costs a twentieth. Rows are numbered from the first one ever printed, so a
//! number stays valid while output arrives and only a new width changes it.

use std::sync::Arc;
use std::time::{Duration, Instant};

use alacritty_terminal::event::{Event, EventListener, WindowSize};
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line, Point};
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::{Config, Osc52, Term, TermMode};
use alacritty_terminal::vte::ansi::{
    ClearMode, CursorShape as Shape, Handler as _, Processor, Rgb as VteRgb,
};
use parking_lot::Mutex;

use super::find::{self, Found, Matches};
use super::frame::{Cursor, CursorShape, Frame, Palette, Theme, paint_row};
use super::history::{History, truncate};
use super::links::{self, LinkHit};
use super::program::Program;
use super::row::Row;

/// Rows of history the emulator keeps, and how many may gather before the rest moves on.
const HOT_KEPT: usize = 128;
const HOT_MOST: usize = 256;
/// The emulator is fed this much at a time. Each byte can scroll one row, so no row is lost
/// before it is moved.
const PIECE: usize = 2048;
const HOT_LIMIT: usize = HOT_MOST + PIECE;
/// A line that never ends is kept in parts of about this size.
const LONG_LINE: usize = 64 * 1024;
/// How far a line is followed over its wrapped rows for links and line selection.
const FOLLOWED_ROWS: usize = 256;
/// A search is repeated at most this often while output arrives.
const FIND_AGAIN: Duration = Duration::from_millis(200);
/// Clears the screen and keeps what was on it as history. A server on Windows has every new shell
/// begin with it; the parser does not know it.
const CLEAR_TO_HISTORY: &str = "\x1b[22J";
/// What ends a word, as in other terminals.
const WORD_ENDS: &str = ",│`|:\"' ()[]{}<>\t";

/// Cuts text into parts of at most `most` bytes, only between characters: vte 0.15 loses the
/// character behind one that it was given in two parts.
pub(super) fn pieces(mut text: &str, most: usize) -> impl Iterator<Item = &str> {
    std::iter::from_fn(move || {
        let (piece, rest) = text.split_at(text.floor_char_boundary(most));
        text = rest;
        (!piece.is_empty()).then_some(piece)
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Size {
    pub cols: u16,
    pub rows: u16,
}

impl Size {
    fn clamped(self) -> Self {
        Self {
            cols: self.cols.clamp(2, 1000),
            rows: self.rows.clamp(1, 500),
        }
    }
}

impl Dimensions for Size {
    fn total_lines(&self) -> usize {
        self.screen_lines()
    }

    fn screen_lines(&self) -> usize {
        usize::from(self.rows)
    }

    fn columns(&self) -> usize {
        usize::from(self.cols)
    }
}

/// What the program switched on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Modes {
    /// Arrows, Home and End are sent as `ESC O`.
    pub application_cursor: bool,
    pub bracketed_paste: bool,
    pub alternate_screen: bool,
    /// On the alternate screen the wheel is sent as arrows.
    pub alternate_scroll: bool,
    pub focus_reports: bool,
    pub mouse: MouseReports,
    pub sgr_mouse: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MouseReports {
    #[default]
    None,
    Clicks,
    Drags,
    Moves,
}

/// A boundary between cells: `column` cells of row `row` are before it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Spot {
    pub row: u64,
    pub column: usize,
}

/// What a press selects, and a drag adds to it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Grain {
    Character,
    Word,
    Line,
}

struct Selection {
    grain: Grain,
    /// What the press itself selected.
    origin: (Spot, Spot),
    start: Spot,
    end: Spot,
}

struct Find {
    query: String,
    matches: Matches,
    current: usize,
    stale: bool,
    searched: Instant,
}

/// Where a search stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct FindState {
    /// The current match, 1 for the newest; 0 without matches.
    pub current: usize,
    pub count: usize,
    /// There are more matches than are counted.
    pub more: bool,
}

#[derive(Clone, Default)]
struct Outbox(Arc<Mutex<Vec<Event>>>);

impl EventListener for Outbox {
    fn send_event(&self, event: Event) {
        if matches!(
            event,
            Event::PtyWrite(_) | Event::ColorRequest(..) | Event::TextAreaSizeRequest(_)
        ) {
            self.0.lock().push(event);
        }
    }
}

pub struct Screen {
    term: Term<Outbox>,
    parser: Processor,
    outbox: Outbox,
    history: History,
    size: Size,
    /// The number of the oldest row held.
    base: u64,
    /// The row shown first while the reader looks at older output.
    view: Option<u64>,
    selection: Option<Selection>,
    find: Option<Find>,
}

impl Screen {
    #[must_use]
    pub fn new(size: Size) -> Self {
        let size = size.clamped();
        let outbox = Outbox::default();
        let config = Config {
            scrolling_history: HOT_LIMIT,
            osc52: Osc52::Disabled,
            ..Config::default()
        };
        Self {
            term: Term::new(config, &size, outbox.clone()),
            parser: Processor::new(),
            outbox,
            history: History::new(usize::from(size.cols)),
            size,
            base: 0,
            view: None,
            selection: None,
            find: None,
        }
    }

    #[must_use]
    pub fn size(&self) -> Size {
        self.size
    }

    /// Starts over with an empty screen. The search stays.
    pub fn reset(&mut self) {
        let find = self.find.take();
        *self = Self::new(self.size);
        self.find = find;
        self.outdate_find();
    }

    /// Prints what a program wrote.
    pub fn feed(&mut self, text: &str) {
        for (index, text) in text.split(CLEAR_TO_HISTORY).enumerate() {
            if index > 0 {
                self.run(|_, program| program.term.clear_screen(ClearMode::All));
            }
            for piece in pieces(text, PIECE) {
                self.run(|parser, program| parser.advance(program, piece.as_bytes()));
            }
        }
    }

    /// When output that a program holds back for one paint has to be shown anyway.
    #[must_use]
    pub fn held_until(&self) -> Option<Instant> {
        self.parser.sync_timeout().sync_timeout()
    }

    /// Shows held output whose time is up.
    pub fn release(&mut self) {
        self.run(|parser, program| parser.stop_sync(program));
    }

    fn run(&mut self, print: impl FnOnce(&mut Processor, &mut Program<'_, Outbox>)) {
        let was_alternate = self.is_alternate();
        let mut program = Program {
            term: &mut self.term,
            cleared: false,
        };
        print(&mut self.parser, &mut program);
        let cleared = program.cleared;
        let alternate = self.is_alternate();
        if alternate != was_alternate {
            self.view = None;
            self.selection = None;
        }
        if !alternate {
            if cleared {
                self.base += self.history.rows() as u64;
                self.history.clear();
                self.selection = None;
                self.view = None;
            }
            self.move_old_rows();
        }
        self.outdate_find();
    }

    fn outdate_find(&mut self) {
        if let Some(find) = &mut self.find {
            find.stale = true;
        }
    }

    fn move_old_rows(&mut self) {
        let hot = self.hot();
        if hot <= HOT_MOST {
            return;
        }
        let last = Column(usize::from(self.size.cols) - 1);
        let grid = self.term.grid();
        let line = |index: usize| Line(i32::try_from(index).unwrap_or(0) - hot as i32);
        let most = hot - HOT_KEPT;
        // Whole lines, so that a new width wraps them right. One longer than that is cut.
        let whole = (0..most)
            .rev()
            .find(|&index| !grid[line(index)][last].flags.contains(Flags::WRAPLINE))
            .map_or(most, |index| index + 1);
        let before = self.history.rows() + hot;
        let mut dropped = 0;
        let mut row = Row::default();
        let mut rows = 0;
        for index in 0..whole {
            let started = row.width;
            row.read(&grid[line(index)]);
            rows += 1;
            if !row.wrapped || index + 1 == whole || row.text.len() > LONG_LINE {
                if rows > 1 && row.width == started {
                    // The last row is blank; without a cell it would be gone.
                    row.push(" ", 1, Default::default());
                }
                dropped += self.history.push(&mut row);
                rows = 0;
            }
        }
        let grid = self.term.grid_mut();
        grid.update_history(hot - whole);
        grid.update_history(HOT_LIMIT);
        // Should a line wrap differently here, the newer rows keep their numbers.
        let missing = before.saturating_sub(self.history.rows() + self.hot());
        debug_assert_eq!(
            missing, dropped,
            "a moved line takes as many rows as before"
        );
        self.base += missing as u64;
    }

    /// Gives back the memory a burst of output needed.
    pub fn rest(&mut self) {
        self.term.grid_mut().truncate();
    }

    /// Answers the program asked for, to be sent to it.
    pub fn take_replies(&mut self, theme: &Theme, cell: (u16, u16)) -> String {
        let events = std::mem::take(&mut *self.outbox.0.lock());
        let mut out = String::new();
        for event in events {
            match event {
                Event::PtyWrite(text) => out.push_str(&text),
                Event::ColorRequest(index, format) => {
                    let palette = Palette {
                        theme,
                        changed: self.term.colors(),
                    };
                    let color = palette.at(index);
                    let [_, r, g, b] = color.to_be_bytes();
                    out.push_str(&format(VteRgb { r, g, b }));
                }
                Event::TextAreaSizeRequest(format) => out.push_str(&format(WindowSize {
                    num_lines: self.size.rows,
                    num_cols: self.size.cols,
                    cell_width: cell.0,
                    cell_height: cell.1,
                })),
                _ => {}
            }
        }
        out
    }

    pub fn resize(&mut self, size: Size) {
        let size = size.clamped();
        if size == self.size {
            return;
        }
        enum Anchor {
            Place(super::history::Place),
            FromEnd(usize),
        }
        let anchor = self.view.map(|view| {
            let index = self.index(view);
            self.history.place(index).map_or(
                Anchor::FromEnd(self.total().saturating_sub(index)),
                Anchor::Place,
            )
        });
        self.term.resize(size);
        if size.cols != self.size.cols {
            self.history.resize(usize::from(size.cols));
            self.selection = None;
        }
        self.size = size;
        self.view = anchor.map(|anchor| {
            let index = match anchor {
                Anchor::Place(place) => self.history.row_of(place),
                Anchor::FromEnd(rows) => self.total().saturating_sub(rows),
            };
            self.base + index as u64
        });
        self.scroll_by(0);
        self.outdate_find();
    }

    #[must_use]
    pub fn modes(&self) -> Modes {
        let mode = self.term.mode();
        Modes {
            application_cursor: mode.contains(TermMode::APP_CURSOR),
            bracketed_paste: mode.contains(TermMode::BRACKETED_PASTE),
            alternate_screen: mode.contains(TermMode::ALT_SCREEN),
            alternate_scroll: mode.contains(TermMode::ALTERNATE_SCROLL),
            focus_reports: mode.contains(TermMode::FOCUS_IN_OUT),
            mouse: if mode.contains(TermMode::MOUSE_MOTION) {
                MouseReports::Moves
            } else if mode.contains(TermMode::MOUSE_DRAG) {
                MouseReports::Drags
            } else if mode.contains(TermMode::MOUSE_REPORT_CLICK) {
                MouseReports::Clicks
            } else {
                MouseReports::None
            },
            sgr_mouse: mode.contains(TermMode::SGR_MOUSE),
        }
    }

    fn is_alternate(&self) -> bool {
        self.term.mode().contains(TermMode::ALT_SCREEN)
    }

    /// Rows of history the emulator still holds.
    fn hot(&self) -> usize {
        self.term.grid().history_size()
    }

    /// Rows older than the screen.
    fn older(&self) -> usize {
        if self.is_alternate() {
            0
        } else {
            self.history.rows() + self.hot()
        }
    }

    fn total(&self) -> usize {
        self.older() + usize::from(self.size.rows)
    }

    fn index(&self, row: u64) -> usize {
        usize::try_from(row.saturating_sub(self.base)).unwrap_or(usize::MAX)
    }

    /// The number of the first row shown.
    fn top(&self) -> u64 {
        self.view
            .map_or(self.base + self.older() as u64, |view| view.max(self.base))
    }

    fn read(&self, index: usize, out: &mut Row) -> bool {
        out.clear();
        if index >= self.total() {
            return false;
        }
        let older = self.older();
        if !self.is_alternate() && index < self.history.rows() {
            return self.history.read(index, out);
        }
        let line = i32::try_from(index).unwrap_or(i32::MAX) - i32::try_from(older).unwrap_or(0);
        out.read(&self.term.grid()[Line(line)]);
        true
    }

    fn row(&self, index: usize) -> Row {
        let mut row = Row::default();
        self.read(index, &mut row);
        row
    }

    /// Whether the newest output shows.
    #[must_use]
    pub fn is_following(&self) -> bool {
        self.view.is_none()
    }

    /// Scrolls by rows; negative towards older output. True when something moved.
    pub fn scroll_by(&mut self, rows: i64) -> bool {
        let old = self.view;
        let bottom = self.base + self.older() as u64;
        let top = self
            .view
            .unwrap_or(bottom)
            .saturating_add_signed(rows)
            .clamp(self.base, bottom);
        self.view = (top < bottom).then_some(top);
        self.view != old
    }

    /// Shows the row that is `above` rows from the oldest one first.
    pub fn scroll_to(&mut self, above: usize) {
        let bottom = self.older();
        self.view = (above < bottom).then_some(self.base + above as u64);
    }

    pub fn scroll_to_end(&mut self) {
        self.view = None;
    }

    /// Fills `frame` with what shows now.
    pub fn frame(&mut self, theme: &Theme, frame: &mut Frame) {
        self.repeat_find();
        let palette = Palette {
            theme,
            changed: self.term.colors(),
        };
        let rows = usize::from(self.size.rows);
        let top = self.top();
        let first = self.index(top);
        frame.rows.resize_with(rows, Default::default);
        frame.columns = self.size.cols;
        frame.above = first;
        frame.total = self.total();
        frame.background = palette.background();
        frame.cursor_color = palette.cursor();
        let mut row = Row::default();
        for (offset, out) in frame.rows.iter_mut().enumerate() {
            self.read(first + offset, &mut row);
            truncate(&mut row, usize::from(self.size.cols));
            paint_row(&row, &palette, out);
            let number = top + offset as u64;
            out.selected = self.selected_in(number);
            out.found.clear();
        }
        if let Some(find) = &self.find {
            for (index, found) in find.matches.within(top, top + rows as u64) {
                for (number, from, to) in found.rows(usize::from(self.size.cols)) {
                    let Some(out) = number
                        .checked_sub(top)
                        .and_then(|offset| frame.rows.get_mut(usize::try_from(offset).ok()?))
                    else {
                        continue;
                    };
                    out.found
                        .push((from as u16, to as u16, index == find.current));
                }
            }
        }
        frame.cursor = self.cursor(first, rows);
    }

    fn cursor(&self, first: usize, rows: usize) -> Option<Cursor> {
        if !self.term.mode().contains(TermMode::SHOW_CURSOR) {
            return None;
        }
        let Point { line, column } = self.term.grid().cursor.point;
        let row = (self.older() + usize::try_from(line.0).ok()?).checked_sub(first)?;
        if row >= rows {
            return None;
        }
        let shape = match self.term.cursor_style().shape {
            Shape::Underline => CursorShape::Underline,
            Shape::Beam => CursorShape::Bar,
            Shape::Hidden => return None,
            Shape::Block | Shape::HollowBlock => CursorShape::Block,
        };
        let wide = self.term.grid()[line][column]
            .flags
            .contains(Flags::WIDE_CHAR);
        Some(Cursor {
            row: u16::try_from(row).ok()?,
            column: u16::try_from(column.0).ok()?,
            cells: if wide { 2 } else { 1 },
            shape,
        })
    }

    // Selection. Places come from the view as a row on the screen and a column.

    fn spot(&self, row: usize, column: usize) -> Spot {
        let last = self.total().saturating_sub(1) as u64 + self.base;
        Spot {
            row: (self.top() + row as u64).min(last),
            column: column.min(usize::from(self.size.cols)),
        }
    }

    /// Starts a selection at a cell. `boundary` is the nearest place between two cells, which is
    /// where a selection by characters starts.
    pub fn select(&mut self, row: usize, cell: usize, boundary: usize, grain: Grain) {
        let origin = match grain {
            Grain::Character => {
                let spot = self.spot(row, boundary);
                (spot, spot)
            }
            Grain::Word => self.word(self.spot(row, cell)),
            Grain::Line => self.line(self.spot(row, cell)),
        };
        self.selection = Some(Selection {
            grain,
            origin,
            start: origin.0,
            end: origin.1,
        });
    }

    /// Moves the end of the selection.
    pub fn select_to(&mut self, row: usize, cell: usize, boundary: usize) {
        let Some(selection) = &self.selection else {
            return;
        };
        let (origin, grain) = (selection.origin, selection.grain);
        let to = match grain {
            Grain::Character => {
                let spot = self.spot(row, boundary);
                (spot, spot)
            }
            Grain::Word => self.word(self.spot(row, cell)),
            Grain::Line => self.line(self.spot(row, cell)),
        };
        if let Some(selection) = &mut self.selection {
            selection.start = origin.0.min(to.0);
            selection.end = origin.1.max(to.1);
        }
    }

    pub fn select_all(&mut self) {
        let start = Spot {
            row: self.base,
            column: 0,
        };
        let end = Spot {
            row: self.base + self.total() as u64 - 1,
            column: usize::from(self.size.cols),
        };
        self.selection = Some(Selection {
            grain: Grain::Character,
            origin: (start, start),
            start,
            end,
        });
    }

    pub fn clear_selection(&mut self) {
        self.selection = None;
    }

    #[must_use]
    pub fn has_selection(&self) -> bool {
        self.selection
            .as_ref()
            .is_some_and(|selection| selection.start < selection.end)
    }

    fn selected_in(&self, row: u64) -> Option<(u16, u16)> {
        let selection = self.selection.as_ref()?;
        if row < selection.start.row || row > selection.end.row {
            return None;
        }
        let from = if row == selection.start.row {
            selection.start.column
        } else {
            0
        };
        let to = if row == selection.end.row {
            selection.end.column
        } else {
            usize::from(self.size.cols)
        };
        (from < to).then_some((from as u16, to as u16))
    }

    /// The first and the last row with something selected, from 1 for the oldest row.
    #[must_use]
    pub fn selected_rows(&self) -> Option<(usize, usize)> {
        let selection = self
            .selection
            .as_ref()
            .filter(|selection| selection.start < selection.end)?;
        let last = selection.end.row - u64::from(selection.end.column == 0);
        Some((
            self.index(selection.start.row) + 1,
            self.index(last.max(selection.start.row)) + 1,
        ))
    }

    /// The selected text. Rows that only wrapped are one line, and blanks at a line's end are
    /// left out.
    #[must_use]
    pub fn selected_text(&self) -> Option<String> {
        let selection = self
            .selection
            .as_ref()
            .filter(|selection| selection.start < selection.end)?;
        let mut out = String::new();
        let mut row = Row::default();
        let mut line = 0;
        let first = selection.start.row.max(self.base);
        for number in first..=selection.end.row {
            if !self.read(self.index(number), &mut row) {
                break;
            }
            let from = if number == selection.start.row {
                row.byte_at(selection.start.column)
            } else {
                0
            };
            let to = if number == selection.end.row {
                row.byte_at(selection.end.column)
            } else {
                row.text.len()
            };
            out.push_str(row.text.get(from..to).unwrap_or_default());
            if number < selection.end.row && !row.wrapped {
                out.truncate(line + out[line..].trim_end_matches(' ').len());
                out.push('\n');
                line = out.len();
            }
        }
        out.truncate(line + out[line..].trim_end_matches(' ').len());
        (!out.is_empty()).then_some(out)
    }

    /// The rows of the line that row `index` belongs to: the first one, and all of them joined.
    fn whole_line(&self, index: usize) -> (usize, Vec<Row>) {
        let mut first = index;
        while first > 0 && index - first < FOLLOWED_ROWS && self.row(first - 1).wrapped {
            first -= 1;
        }
        let mut rows = Vec::new();
        for index in first..first + 2 * FOLLOWED_ROWS {
            let row = self.row(index);
            let wrapped = row.wrapped;
            rows.push(row);
            if !wrapped {
                break;
            }
        }
        (first, rows)
    }

    fn line(&self, at: Spot) -> (Spot, Spot) {
        let (first, rows) = self.whole_line(self.index(at.row));
        let first = self.base + first as u64;
        (
            Spot {
                row: first,
                column: 0,
            },
            Spot {
                row: first + rows.len() as u64 - 1,
                column: usize::from(self.size.cols),
            },
        )
    }

    fn word(&self, at: Spot) -> (Spot, Spot) {
        let index = self.index(at.row);
        let (first, rows) = self.whole_line(index);
        let text: String = rows.iter().map(|row| row.text.as_str()).collect();
        let before: usize = rows[..index - first].iter().map(|row| row.text.len()).sum();
        let byte = before + rows[index - first].byte_at(at.column);
        let ends = |c: char| WORD_ENDS.contains(c);
        let Some(pressed) = text[byte..].chars().next() else {
            // Behind the text: nothing.
            return (at, at);
        };
        let (start, end) = if ends(pressed) {
            (byte, byte + pressed.len_utf8())
        } else {
            let start = text[..byte]
                .char_indices()
                .rev()
                .find(|(_, c)| ends(*c))
                .map_or(0, |(at, c)| at + c.len_utf8());
            let end = text[byte..].find(ends).map_or(text.len(), |at| byte + at);
            (start, end)
        };
        (
            self.spot_in(first, &rows, start, false),
            self.spot_in(first, &rows, end, true),
        )
    }

    /// Where a byte of a joined line is. An `end` belongs to the row it closes.
    fn spot_in(&self, first: usize, rows: &[Row], byte: usize, end: bool) -> Spot {
        let mut start = 0;
        for (offset, row) in rows.iter().enumerate() {
            let next = start + row.text.len();
            if byte < next || (end && byte == next) || offset + 1 == rows.len() {
                return Spot {
                    row: self.base + (first + offset) as u64,
                    column: row.column_at(byte - start),
                };
            }
            start = next;
        }
        Spot {
            row: self.base + first as u64,
            column: 0,
        }
    }

    /// The links under a cell of the screen, the most likely one first.
    #[must_use]
    pub fn links_at(&self, row: usize, cell: usize) -> Vec<LinkHit> {
        let at = self.spot(row, cell);
        let index = self.index(at.row);
        let (first, rows) = self.whole_line(index);
        let Some(pressed) = rows.get(index - first) else {
            return Vec::new();
        };
        if cell >= pressed.width {
            return Vec::new();
        }
        let before: usize = rows[..index - first].iter().map(|row| row.text.len()).sum();
        let byte = before + pressed.byte_at(cell);
        let top = self.top();
        let hit = |start: usize, end: usize| {
            let (from, to) = (
                self.spot_in(first, &rows, start, false),
                self.spot_in(first, &rows, end, true),
            );
            Found { from, to }
                .rows(usize::from(self.size.cols))
                .filter_map(|(row, from, to)| {
                    let row = usize::try_from(row.checked_sub(top)?).ok()?;
                    Some((row, from, to))
                })
                .collect()
        };
        let mut start = 0;
        let mut marked: Option<(usize, usize, String)> = None;
        for row in &rows {
            for link in &row.links {
                let (from, to) = (start + link.start as usize, start + link.end as usize);
                match &mut marked {
                    Some((_, end, uri)) if *end == from && *uri == link.target.uri() => *end = to,
                    Some((from, to, _)) if (*from..*to).contains(&byte) => {}
                    _ => marked = Some((from, to, link.target.uri().to_owned())),
                }
            }
            start += row.text.len();
        }
        if let Some((start, end, uri)) =
            marked.filter(|(start, end, _)| (*start..*end).contains(&byte))
        {
            return vec![LinkHit {
                url: links::is_url(&uri),
                target: uri,
                cells: hit(start, end),
            }];
        }
        let text: String = rows.iter().map(|row| row.text.as_str()).collect();
        links::extract(&text)
            .into_iter()
            .filter(|link| (link.start..link.end).contains(&byte))
            .map(|link| LinkHit {
                url: link.url,
                cells: hit(link.start, link.end),
                target: link.text,
            })
            .collect()
    }

    // Search.

    /// Looks for `query` everywhere, newest first, and shows the newest match.
    pub fn find(&mut self, query: &str) -> FindState {
        if query.is_empty() {
            self.stop_find();
            return FindState::default();
        }
        self.find = Some(Find {
            query: query.to_owned(),
            matches: self.search(query),
            current: 0,
            stale: false,
            searched: Instant::now(),
        });
        self.show_match();
        self.find_state()
    }

    /// Goes to the next match, older or newer, around the ends.
    pub fn find_next(&mut self, older: bool) -> FindState {
        if let Some(find) = &mut self.find {
            find.searched -= FIND_AGAIN;
        }
        self.repeat_find();
        if let Some(find) = &mut self.find {
            let count = find.matches.len();
            if count > 0 {
                find.current = if older {
                    (find.current + 1) % count
                } else {
                    (find.current + count - 1) % count
                };
            }
        }
        self.show_match();
        self.find_state()
    }

    /// Ends the search. The match that was current stays selected when `select` says so.
    pub fn stop_find(&mut self) {
        self.find = None;
    }

    #[must_use]
    pub fn find_state(&self) -> FindState {
        self.find
            .as_ref()
            .map_or_else(FindState::default, |find| FindState {
                current: if find.matches.len() == 0 {
                    0
                } else {
                    find.current + 1
                },
                count: find.matches.len(),
                more: find.matches.more(),
            })
    }

    /// When the search has to look at new output, if nobody reads the screen before.
    #[must_use]
    pub fn find_due(&self) -> Option<Instant> {
        self.find
            .as_ref()
            .filter(|find| find.stale)
            .map(|find| find.searched + FIND_AGAIN)
    }

    /// Looks again at what came since the last search, once that is due.
    pub fn repeat_find(&mut self) {
        if self.find_due().is_none_or(|due| due > Instant::now()) {
            return;
        }
        let Some(mut find) = self.find.take() else {
            return;
        };
        let at = find.matches.get(find.current).map(|found| found.from);
        find.matches = self.search(&find.query);
        find.current = at.map_or(0, |at| find.matches.nearest(at));
        find.stale = false;
        find.searched = Instant::now();
        self.find = Some(find);
    }

    fn search(&self, query: &str) -> Matches {
        let Some(pattern) = find::pattern(query) else {
            return Matches::default();
        };
        let mut matches = Matches::default();
        // The newest rows: the screen and what the emulator holds.
        let moved = if self.is_alternate() {
            0
        } else {
            self.history.rows()
        };
        let mut lines: Vec<(usize, Vec<Row>)> = Vec::new();
        let mut open = false;
        for index in moved..self.total() {
            let row = self.row(index);
            let wrapped = row.wrapped;
            match lines.last_mut() {
                Some((_, rows)) if open => rows.push(row),
                _ => lines.push((index, vec![row])),
            }
            open = wrapped;
        }
        let mut text = String::new();
        for (first, rows) in lines.iter().rev() {
            text.clear();
            text.extend(rows.iter().map(|row| row.text.as_str()));
            let within = pattern.find_iter(&text).map(|found| Found {
                from: self.spot_in(*first, rows, found.start(), false),
                to: self.spot_in(*first, rows, found.end(), true),
            });
            if !matches.add_line(within) {
                return matches;
            }
        }
        if moved == 0 {
            return matches;
        }
        for (line, row, text) in self.history.lines_from_newest() {
            let spot = |byte: usize, end: bool| {
                let (offset, column) = self.history.position(line, byte);
                // An end at a row's start closes the row before it.
                let (offset, column) = if end && column == 0 && offset > 0 {
                    (offset - 1, usize::from(self.size.cols))
                } else {
                    (offset, column)
                };
                Spot {
                    row: self.base + (row + offset) as u64,
                    column,
                }
            };
            let within = pattern.find_iter(text).map(|found| Found {
                from: spot(found.start(), false),
                to: spot(found.end(), true),
            });
            if !matches.add_line(within) {
                break;
            }
        }
        matches
    }

    /// Scrolls so that the current match is on the screen.
    fn show_match(&mut self) {
        let Some(found) = self
            .find
            .as_ref()
            .and_then(|find| find.matches.get(find.current))
        else {
            return;
        };
        let row = found.from.row;
        let top = self.top();
        let rows = u64::from(self.size.rows);
        if row >= top && row < top + rows {
            return;
        }
        let above = self
            .index(row)
            .saturating_sub(usize::from(self.size.rows) / 2);
        self.scroll_to(above);
    }

    #[cfg(test)]
    pub(super) fn text(&self) -> String {
        let mut out = String::new();
        for index in 0..self.total() {
            let row = self.row(index);
            out.push_str(&row.text);
            if !row.wrapped {
                out.truncate(out.trim_end_matches(' ').len());
                out.push('\n');
            }
        }
        out.truncate(out.trim_end_matches('\n').len());
        out
    }

    #[cfg(test)]
    pub(super) fn history_bytes(&self) -> usize {
        self.history.bytes()
    }
}
