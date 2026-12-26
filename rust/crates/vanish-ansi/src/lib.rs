//! The fold of command output into the text a terminal would show, shared by the server, the chat
//! rows and the app. See the README for what recorded tests accept as different.

mod feed;
mod line;
mod pen;
mod spans;
mod tail;
mod width;

use std::borrow::Cow;
use std::collections::VecDeque;

use feed::LIVE_LINES;
use line::Line;
use tail::Settled;

pub use pen::{Color, Pen};
pub use spans::{DARK_PALETTE, MAX_SPANS, Palette, Span, Style, plain_text, spans};

/// Default command tail, in UTF-16 code units.
pub const TERMINAL_OUTPUT_TAIL_CHARS: usize = 64 * 1024;

/// The largest tail a screen keeps; it bounds what one repeat or insert command can allocate.
pub const MAX_TAIL_CHARS: usize = 1 << 20;

/// A bounded tail as text containing only SGR escapes.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Output {
    pub text: String,
    /// Earlier output was left out.
    pub truncated: bool,
}

#[derive(Clone, Copy, Debug)]
struct Saved {
    row: usize,
    col: usize,
    /// Only `ESC 7` saves the pen.
    pen: Option<Pen>,
}

/// A command's screen: scrolled-out text plus the last 64 lines, which the cursor can still
/// reach. There is no wrapping.
#[derive(Clone, Debug)]
pub struct TerminalScreen {
    max_chars: usize,
    truncated: bool,
    /// An unfinished escape sequence awaiting the next chunk.
    pending: String,
    settled: Settled,
    /// Never empty.
    lines: VecDeque<Line>,
    row: usize,
    col: usize,
    pen: Pen,
    saved: Option<Saved>,
    /// Output was discarded on purpose during the current append.
    dropped: bool,
    /// A live line was trimmed, erased or deleted and may hold excess capacity.
    needs_shrink: bool,
    /// A scrolled-out line's buffers, for the next new line.
    spare: Option<Line>,
    /// Scratch for CSI parameters.
    params: Vec<u64>,
}

impl Default for TerminalScreen {
    fn default() -> Self {
        Self::with_tail_chars(TERMINAL_OUTPUT_TAIL_CHARS)
    }
}

impl TerminalScreen {
    /// An empty screen that keeps the last `max_chars` UTF-16 units, at most [`MAX_TAIL_CHARS`].
    pub fn with_tail_chars(max_chars: usize) -> Self {
        Self {
            max_chars: max_chars.min(MAX_TAIL_CHARS),
            truncated: false,
            pending: String::new(),
            settled: Settled::default(),
            lines: VecDeque::from([Line::default()]),
            row: 0,
            col: 0,
            pen: Pen::default(),
            saved: None,
            dropped: false,
            needs_shrink: false,
            spare: None,
            params: Vec::new(),
        }
    }

    /// Whether earlier output has been left out.
    pub fn truncated(&self) -> bool {
        self.truncated
    }

    /// Records that the output this screen is fed was already cut.
    pub fn mark_truncated(&mut self) {
        self.truncated = true;
    }

    /// Applies one chunk of raw output; an unfinished escape waits for the next.
    pub fn append(&mut self, chunk: &str) {
        if self.pending.is_empty() && chunk.is_empty() {
            return;
        }
        self.dropped = false;
        let mut input = Cow::Borrowed(chunk);
        if !self.pending.is_empty() {
            let mut joined = std::mem::take(&mut self.pending);
            joined.push_str(chunk);
            input = Cow::Owned(joined);
        }
        self.pending = self.feed(&input);
        self.enforce_budget();
    }

    fn enforce_budget(&mut self) {
        let max = self.max_chars;
        let mut window: usize = self.lines.iter().map(Line::units).sum();
        while window > max && self.row > 0 {
            window = window.saturating_sub(self.scroll_out());
        }
        // Lines below a cursor that moved up can't scroll out; they keep only their ends.
        if window > max {
            let mut budget = max;
            for (row, line) in self.lines.iter_mut().enumerate() {
                if row > self.row && line.units() > budget {
                    self.truncated = true;
                    let removed = line.trim_start(line.units() - budget);
                    if let Some(saved) = self.saved.as_mut().filter(|s| s.row == row) {
                        saved.col = saved.col.saturating_sub(removed);
                    }
                }
                budget = budget.saturating_sub(line.units());
            }
        }
        self.truncated |= self.dropped;
        self.truncated |= self.settled.cut(max);
        if !self.truncated {
            self.truncated = self.formatted_exceeds(max);
        }
        if self.needs_shrink {
            for line in &mut self.lines {
                line.shrink();
            }
            self.needs_shrink = false;
        }
    }

    /// Whether the whole text with its escapes is longer than `max`.
    fn formatted_exceeds(&self, max: usize) -> bool {
        let fixed = self.settled.units() + self.lines.len().saturating_sub(1);
        let bound: usize = self.lines.iter().map(Line::serialized_bound).sum();
        if fixed + bound <= max {
            return false;
        }
        self.settled.units() + self.window().1 > max
    }

    /// The live lines as text and their exact UTF-16 length.
    fn window(&self) -> (String, usize) {
        let mut out = String::new();
        let mut units = 0usize;
        for (row, line) in self.lines.iter().enumerate() {
            if row > 0 {
                out.push('\n');
                units += 1;
            }
            units += line.units() + line.serialize(&mut out);
        }
        (out, units)
    }

    /// The bounded tail of everything printed so far.
    pub fn format(&self) -> Output {
        let max = self.max_chars;
        let (window, window_units) = self.window();
        let settled = self.settled.as_str();
        let total = self.settled.units() + window_units;
        let over = total.saturating_sub(max);
        let text = if over == 0 {
            [settled, &window].concat()
        } else if over < self.settled.units() {
            let (prefix, start, _) = tail::cut(settled, over, max);
            [prefix, settled.get(start..).unwrap_or(""), &window].concat()
        } else if over == self.settled.units() {
            window
        } else {
            let (prefix, start, _) = tail::cut(&window, over - self.settled.units(), max);
            [prefix, window.get(start..).unwrap_or("")].concat()
        };
        Output {
            text,
            truncated: self.truncated || over > 0,
        }
    }

    /// Text that rebuilds this screen from empty, including the cursor, the pen and an unfinished
    /// escape, so that later raw chunks fold the same way for a viewer that starts here.
    pub fn resume_text(&self) -> String {
        let last = self.lines.len().saturating_sub(1);
        let width = |row: usize| self.lines.get(row).map_or(0, Line::width);
        // A full live window can hide scrollback from the display tail until the next redraw.
        let mut out = self.settled.as_str().to_owned();
        if !out.is_empty() && last < LIVE_LINES - 1 {
            // Scroll the history out with blank rows, then clear them before the live window.
            out.extend(std::iter::repeat_n('\n', LIVE_LINES - 1));
            out.push_str("\x1b[2J");
        }
        out.push_str(&self.window().0);

        let go_to = |out: &mut String, row: usize, col: usize| {
            let up = last.saturating_sub(row);
            if up > 0 {
                out.push_str(&format!("\x1b[{up}A"));
            }
            out.push_str(&format!("\x1b[{}G", col + 1));
        };
        let mut pen = Pen::default();
        if let Some(saved) = self.saved {
            let save = if saved.pen.is_none() {
                "\x1b[s"
            } else {
                "\x1b7"
            };
            if let Some(kept) = saved.pen.filter(|p| *p != pen) {
                kept.write_sgr(&mut out);
                pen = kept;
            }
            if saved.row > last {
                let extra = saved.row - last;
                out.extend(std::iter::repeat_n('\n', extra));
                out.push_str(&format!("\x1b[{}G{save}", saved.col + 1));
                out.push_str(&format!("\x1b[{extra}A\x1b[{}G\x1b[J", width(last) + 2));
            } else {
                go_to(&mut out, saved.row, saved.col);
                out.push_str(save);
                if last > saved.row {
                    out.push_str(&format!("\x1b[{}B", last - saved.row));
                }
            }
        }
        if self.saved.is_some() || self.row < last || self.col != width(self.row) {
            go_to(&mut out, self.row, self.col);
        }
        if self.pen != pen {
            self.pen.write_sgr(&mut out);
        }
        out.push_str(&self.pending);
        out
    }
}

/// What a viewer holds: a screen and its text, both current after every append.
#[derive(Clone, Debug, Default)]
pub struct TerminalOutput {
    screen: TerminalScreen,
    text: String,
}

impl TerminalOutput {
    /// An empty output that keeps the last `max_chars` UTF-16 units.
    pub fn with_tail_chars(max_chars: usize) -> Self {
        Self {
            screen: TerminalScreen::with_tail_chars(max_chars),
            text: String::new(),
        }
    }

    pub fn append(&mut self, chunk: &str) {
        if self.screen.pending.is_empty() && chunk.is_empty() {
            return;
        }
        self.screen.append(chunk);
        let output = self.screen.format();
        self.screen.truncated = output.truncated;
        self.text = output.text;
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn truncated(&self) -> bool {
        self.screen.truncated
    }

    pub fn mark_truncated(&mut self) {
        self.screen.mark_truncated();
    }
}

/// The text a terminal would show for a whole output.
pub fn normalize(text: &str) -> Output {
    let mut screen = TerminalScreen::default();
    screen.append(text);
    screen.format()
}
