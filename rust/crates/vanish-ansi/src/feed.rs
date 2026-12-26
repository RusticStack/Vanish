//! Applies raw output to the screen.

use std::borrow::Cow;

use crate::line::Line;
use crate::pen::{Pen, csi_params, number};
use crate::width::{text_width, utf16_len};
use crate::{Saved, TerminalScreen};

pub(crate) const LIVE_LINES: usize = 64;

const MAX_PENDING_ESCAPE: usize = 64;
const MAX_COLUMN: usize = 2 * crate::TERMINAL_OUTPUT_TAIL_CHARS;
const TAB_WIDTH: usize = 8;

const ESC: char = '\x1b';

fn tab_stop_after(column: usize) -> usize {
    (column / TAB_WIDTH + 1) * TAB_WIDTH
}

/// A whole row's text with the cells each tab skips left blank, as writing its fields would.
fn expand_tabs(text: &str) -> Cow<'_, str> {
    if !text.contains('\t') {
        return Cow::Borrowed(text);
    }
    let mut expanded = String::new();
    let (mut width, mut column) = (0, 0);
    for field in text.split('\t') {
        if !field.is_empty() {
            expanded.extend(std::iter::repeat_n(' ', column - width));
            expanded.push_str(field);
            column += text_width(field);
            width = column;
        }
        column = tab_stop_after(column);
    }
    Cow::Owned(expanded)
}

/// Where the next control character other than a tab starts, and the character.
fn next_control(input: &str, from: usize) -> Option<(usize, char)> {
    let bytes = input.as_bytes();
    let mut at = from;
    while let Some(&byte) = bytes.get(at) {
        if (byte < 0x20 && byte != b'\t') || byte == 0x7f {
            return Some((at, char::from(byte)));
        }
        // U+0080 to U+009F are C2 80 to C2 9F.
        if byte == 0xC2
            && let Some(&low @ 0x80..=0x9F) = bytes.get(at + 1)
        {
            return Some((at, char::from(low)));
        }
        at += 1;
    }
    None
}

/// Whether the input is only printable text, tabs and line breaks.
fn is_plain_lines(input: &str) -> bool {
    let mut newlines = false;
    let mut from = 0;
    while let Some((at, control)) = next_control(input, from) {
        match control {
            '\n' => newlines = true,
            '\r' if input.as_bytes().get(at + 1) == Some(&b'\n') => {}
            _ => return false,
        }
        from = at + control.len_utf8();
    }
    newlines
}

fn is_string_introducer(c: char) -> bool {
    matches!(c, ']' | 'P' | 'X' | '_' | '^')
}

/// How many bytes of `body` belong to the sequence that `intro` opened; `None` while unfinished.
fn escape_length(intro: char, body: &str) -> Option<usize> {
    if intro == '[' {
        for (i, c) in body.char_indices() {
            match c {
                // Like xterm.js, a new ESC cancels an unfinished CSI.
                ESC => return Some(i),
                // CAN and SUB cancel it and are consumed.
                '\x18' | '\x1a' => return Some(i + 1),
                '\x40'..='\x7e' => return Some(i + 1),
                // So is a non-ASCII character, which aborts it.
                c if !c.is_ascii() => return Some(i + c.len_utf8()),
                _ => {}
            }
        }
        None
    } else if is_string_introducer(intro) {
        // ST (and BEL for OSC) ends string sequences; also stop at newlines so that stray binary
        // introducers cannot hide later output.
        for (i, c) in body.char_indices() {
            match c {
                '\x07' if intro == ']' => return Some(i + 1),
                '\x18' | '\x1a' | '\u{9c}' => return Some(i + c.len_utf8()),
                '\n' => return Some(i),
                ESC => {
                    return match body.as_bytes().get(i + 1) {
                        None => None,
                        Some(b'\\') => Some(i + 2),
                        Some(_) => Some(i),
                    };
                }
                _ => {}
            }
        }
        None
    } else {
        // ECMA-35: intermediates (0x20-0x2F) precede one final byte; NUL padding is skipped.
        let intermediate = |c: char| c == '\0' || ('\x20'..='\x2f').contains(&c);
        if !intermediate(intro) {
            return Some(0);
        }
        let (at, last) = body.char_indices().find(|&(_, c)| !intermediate(c))?;
        // A control or ESC is not a final byte; end before it so that it is still processed.
        Some(if ('\x30'..='\x7e').contains(&last) {
            at + last.len_utf8()
        } else {
            at
        })
    }
}

/// A CSI at the start of `text` without intermediates: its parameters, final byte and length.
fn plain_csi(text: &str) -> Option<(&str, char, usize)> {
    let body = if let Some(rest) = text.strip_prefix(ESC) {
        rest.trim_start_matches('\0').strip_prefix('[')?
    } else {
        text.strip_prefix('\u{9b}')?
    };
    let rest = body.trim_start_matches(|c| matches!(c, '0'..='?' | '\0'));
    let params = body.get(..body.len() - rest.len())?;
    let last = rest.chars().next().filter(|c| ('@'..='~').contains(c))?;
    Some((params, last, text.len() - rest.len() + 1))
}

/// Consecutive deletes leave the cursor in place, so they are added up and the line shifts once.
fn delete_run(input: &str, mut end: usize, mut count: usize) -> (usize, usize) {
    while let Some((params, last, length)) = input.get(end..).and_then(plain_csi) {
        if last != 'P' || !params.bytes().all(|b| matches!(b, b'0'..=b'9' | b';' | 0)) {
            break;
        }
        let first: String = params
            .split(';')
            .next()
            .unwrap_or("")
            .chars()
            .filter(|&c| c != '\0')
            .collect();
        count = count.saturating_add(to_count(number(&first)));
        end += length;
    }
    (end, count)
}

/// A missing or zero CSI count means one.
fn to_count(value: u64) -> usize {
    usize::try_from(value).unwrap_or(usize::MAX).max(1)
}

impl TerminalScreen {
    fn line_mut(&mut self) -> Option<&mut Line> {
        self.pad_lines(self.row);
        self.lines.get_mut(self.row)
    }

    fn pad_lines(&mut self, row: usize) {
        while self.lines.len() <= row {
            let line = self.blank_line();
            self.lines.push_back(line);
        }
    }

    fn blank_line(&mut self) -> Line {
        self.spare.take().unwrap_or_default()
    }

    fn line_width(&self) -> usize {
        self.lines.get(self.row).map_or(0, Line::width)
    }

    fn write(&mut self, text: &str) {
        let (column, pen) = (self.col, self.pen);
        let Some(line) = self.line_mut() else { return };
        let width = line.write(column, text, pen);
        self.col = column.saturating_add(width);
        self.bound();
    }

    /// Keeps the cursor's line within the run and output budgets.
    fn bound(&mut self) {
        let max = self.max_chars;
        let Some(line) = self.lines.get_mut(self.row) else {
            return;
        };
        line.limit_runs();
        if line.units() <= max {
            return;
        }
        let removed = line.trim_start(line.units() - max);
        self.dropped = true;
        self.needs_shrink = true;
        self.col = self.col.saturating_sub(removed);
        if let Some(saved) = self.saved.as_mut().filter(|s| s.row == self.row) {
            saved.col = saved.col.saturating_sub(removed);
        }
    }

    fn newline(&mut self) {
        self.row += 1;
        self.col = 0;
        self.pad_lines(self.row);
        while self.lines.len() > LIVE_LINES {
            self.scroll_out();
        }
    }

    /// Moves the top line to the scrollback; returns its length.
    pub(crate) fn scroll_out(&mut self) -> usize {
        let Some(mut line) = self.lines.pop_front() else {
            return 0;
        };
        let units = line.units();
        self.settle(|out| units + line.serialize(out));
        self.row = self.row.saturating_sub(1);
        if let Some(saved) = self.saved.as_mut() {
            saved.row = saved.row.saturating_sub(1);
        }
        line.clear();
        line.shrink();
        self.spare = Some(line);
        units
    }

    fn settle(&mut self, write: impl FnOnce(&mut String) -> usize) {
        self.settled.push_line(write);
        if self.settled.units() > self.max_chars.saturating_mul(2) {
            self.settled.cut(self.max_chars);
            self.dropped = true;
        }
    }

    fn move_to(&mut self, row: usize, column: usize) {
        self.row = row.min(LIVE_LINES - 1);
        self.pad_lines(self.row);
        // A huge column (ESC[999999999C) would otherwise pad a line past any limit.
        self.col = column.min(MAX_COLUMN);
    }

    fn tab(&mut self) {
        self.move_to(self.row, tab_stop_after(self.col));
    }

    fn csi(&mut self, params: &str, command: char) {
        if !params
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b';' | b':'))
            || (command != 'm' && params.contains(':'))
        {
            return;
        }
        let mut numbers = std::mem::take(&mut self.params);
        if params.is_empty() {
            numbers.clear();
        } else {
            csi_params(params, &mut numbers);
        }
        if command == 'm' {
            self.pen.apply(&numbers);
        } else {
            self.command(&numbers, command);
        }
        // A flood of parameters is not worth keeping room for.
        if numbers.capacity() <= 64 {
            self.params = numbers;
        }
    }

    fn command(&mut self, numbers: &[u64], command: char) {
        let first = numbers.first().copied();
        let count = to_count(first.unwrap_or(0));
        let (row, col) = (self.row, self.col);
        match command {
            'C' | 'a' => self.move_to(row, col.saturating_add(count)),
            'D' => self.move_to(row, col.saturating_sub(count)),
            'G' | '`' => self.move_to(row, count - 1),
            'H' | 'f' => {
                let column = to_count(numbers.get(1).copied().unwrap_or(0)) - 1;
                self.move_to(count - 1, column);
            }
            'I' => self.move_to(
                row,
                (col / TAB_WIDTH)
                    .saturating_add(count)
                    .saturating_mul(TAB_WIDTH),
            ),
            'Z' => self.move_to(
                row,
                col.div_ceil(TAB_WIDTH)
                    .saturating_sub(count)
                    .saturating_mul(TAB_WIDTH),
            ),
            'A' => self.move_to(row.saturating_sub(count), col),
            'B' | 'e' => self.move_to(row.saturating_add(count), col),
            'E' => self.move_to(row.saturating_add(count), 0),
            'F' => self.move_to(row.saturating_sub(count), 0),
            'd' => self.move_to(count - 1, col),
            '@' => {
                if col < self.line_width() {
                    let count = count.min(self.max_chars);
                    let pen = self.pen;
                    if let Some(line) = self.line_mut() {
                        line.insert(col, count, pen);
                    }
                    self.bound();
                }
            }
            'b' => self.repeat(count),
            'X' => {
                let width = count.min(self.line_width().saturating_sub(col));
                if width > 0
                    && let Some(line) = self.line_mut()
                {
                    line.write(col, &" ".repeat(width), Pen::DEFAULT);
                }
            }
            'K' => {
                if let Some(line) = self.line_mut() {
                    match first.unwrap_or(0) {
                        0 => line.erase_end(col),
                        1 => line.erase_start(col),
                        2 => line.clear(),
                        _ => {}
                    }
                    self.needs_shrink = true;
                }
            }
            'J' => self.erase_display(first.unwrap_or(0)),
            'M' => {
                // Rows below move up and blank rows refill the bottom, keeping the height.
                let end = row.saturating_add(count).min(self.lines.len());
                let deleted = end.saturating_sub(row);
                if deleted > 0 {
                    self.lines.drain(row..end);
                    self.pad_lines(self.lines.len() + deleted - 1);
                }
                self.col = 0;
            }
            'S' | 'T' => {
                // Only the single-parameter forms scroll; a five-parameter CSI T is mouse tracking.
                if numbers.len() > 1 {
                    return;
                }
                let rows = count.min(LIVE_LINES);
                if command == 'S' {
                    self.lines.drain(..rows.min(self.lines.len()));
                } else {
                    for _ in 0..rows {
                        self.lines.push_front(Line::default());
                    }
                    self.lines.truncate(LIVE_LINES);
                }
                // Blanks below the cursor need not materialize.
                while self.lines.len() > self.row + 1
                    && self.lines.back().is_some_and(Line::is_empty)
                {
                    self.lines.pop_back();
                }
                self.move_to(self.row, self.col);
            }
            'L' => {
                // Lines pushed past the live window fall off, as below a screen's bottom.
                let at = row.min(self.lines.len());
                for _ in 0..count.min(LIVE_LINES) {
                    self.lines.insert(at, Line::default());
                }
                self.lines.truncate(LIVE_LINES);
                self.col = 0;
            }
            's' => {
                self.saved = Some(Saved {
                    row,
                    col,
                    pen: None,
                });
            }
            'u' => {
                if let Some(saved) = self.saved {
                    self.move_to(saved.row, saved.col);
                }
            }
            _ => {}
        }
    }

    /// REP: repeats the cell left of the cursor, two columns for a wide glyph. A cell may hold many
    /// combining marks, so the copies are capped near the output budget.
    fn repeat(&mut self, count: usize) {
        let col = self.col;
        let Some(line) = self.lines.get(self.row) else {
            return;
        };
        let mut character = line.text_in(col.saturating_sub(2), col);
        if character
            .chars()
            .next()
            .is_none_or(|c| crate::width::char_width(c) != 2)
        {
            character = line.text_in(col.saturating_sub(1), col);
        }
        if character.is_empty() {
            return;
        }
        let copies = count.min(self.max_chars.div_ceil(utf16_len(&character)));
        self.write(&character.repeat(copies));
    }

    fn erase_display(&mut self, mode: u64) {
        let (row, col) = (self.row, self.col);
        match mode {
            0 => {
                if let Some(line) = self.line_mut() {
                    line.erase_end(col);
                }
                self.lines.truncate(row + 1);
                self.needs_shrink = true;
            }
            1 => {
                for line in self.lines.iter_mut().take(row) {
                    line.clear();
                }
                if let Some(line) = self.line_mut() {
                    line.erase_start(col);
                }
                self.needs_shrink = true;
            }
            2 => {
                self.lines.clear();
                self.row = 0;
                self.col = 0;
                self.pad_lines(0);
            }
            3 => {
                if self.settled.units() > 0 {
                    self.dropped = true;
                }
                self.settled.clear();
            }
            _ => {}
        }
    }

    /// Applies a complete sequence other than CSI; `rest` is what follows `intro`.
    fn escape(&mut self, intro: char, rest: &str) {
        if !rest.is_empty() {
            return;
        }
        match intro {
            // RIS clears like `clear` and also resets the pen and saved cursor.
            'c' => {
                self.erase_display(3);
                self.erase_display(2);
                self.pen = Pen::DEFAULT;
                self.saved = None;
            }
            '7' => {
                self.saved = Some(Saved {
                    row: self.row,
                    col: self.col,
                    pen: Some(self.pen),
                });
            }
            '8' => {
                if let Some(saved) = self.saved {
                    self.move_to(saved.row, saved.col);
                    self.pen = saved.pen.unwrap_or(self.pen);
                }
            }
            'M' => {
                if self.row > 0 {
                    self.move_to(self.row - 1, self.col);
                } else {
                    // At the top, reverse index scrolls the rows down and keeps the cursor.
                    self.lines.push_front(Line::default());
                    if self.lines.len() > LIVE_LINES
                        || self.lines.back().is_some_and(Line::is_empty)
                    {
                        self.lines.pop_back();
                    }
                }
            }
            'E' => self.newline(),
            'D' => {
                let column = self.col;
                self.newline();
                self.col = column;
            }
            _ => {}
        }
    }

    /// Applies a control character; false when it is not one that may sit inside a sequence.
    fn control(&mut self, c: char) -> bool {
        match c {
            '\n' | '\x0b' | '\x0c' => self.newline(),
            '\r' => self.col = 0,
            '\x08' => self.col = self.col.saturating_sub(1),
            '\t' => self.tab(),
            // BEL and NUL padding have no screen effect.
            '\x07' | '\0' => {}
            _ => return false,
        }
        true
    }

    /// Writes text whose only controls are tabs.
    fn write_tabbed(&mut self, text: &str) {
        for (i, field) in text.split('\t').enumerate() {
            if i > 0 {
                self.tab();
            }
            if !field.is_empty() {
                self.write(field);
            }
        }
    }

    /// Whole lines that only append, which can go straight to the scrollback. False when a line
    /// is long enough to need the parser's trimming.
    fn feed_plain_lines(&mut self, input: &str) -> bool {
        // Tabs widen a line up to eightfold.
        let (budget, factor) = if input.contains('\t') {
            (self.max_chars.min(MAX_COLUMN), TAB_WIDTH)
        } else {
            (self.max_chars, 1)
        };
        let lines = || {
            input
                .split('\n')
                .map(|line| line.strip_suffix('\r').unwrap_or(line))
        };
        let too_long = |line: &str| {
            line.len().saturating_mul(factor) > budget
                && utf16_len(line).saturating_mul(factor) > budget
        };
        let mut total = 0;
        for line in lines() {
            if too_long(line) {
                return false;
            }
            total += 1;
        }
        let mut lines = lines();

        // Only the first line can overwrite cells, and only the last leaves the cursor.
        self.write_tabbed(lines.next().unwrap_or(""));
        let overflow = (self.lines.len() + total - 1).saturating_sub(LIVE_LINES);
        for _ in 0..overflow.min(self.lines.len()) {
            self.scroll_out();
        }
        for i in 1..total - 1 {
            let text = expand_tabs(lines.next().unwrap_or(""));
            if i + LIVE_LINES < total {
                self.settle(|out| {
                    out.push_str(&text);
                    if text.is_ascii() {
                        text.len()
                    } else {
                        utf16_len(&text)
                    }
                });
            } else {
                let mut line = self.blank_line();
                if !text.is_empty() {
                    line.write(0, &text, Pen::DEFAULT);
                }
                self.lines.push_back(line);
            }
        }
        let line = self.blank_line();
        self.lines.push_back(line);
        self.row = self.lines.len() - 1;
        self.col = 0;
        self.write_tabbed(lines.next().unwrap_or(""));
        true
    }

    /// Applies `input`; returns the unfinished escape left at its end.
    #[optimize(speed)]
    pub(crate) fn feed(&mut self, input: &str) -> String {
        if self.pen == Pen::DEFAULT
            && self.saved.is_none()
            && self.row + 1 == self.lines.len()
            && is_plain_lines(input)
            && self.feed_plain_lines(input)
        {
            return String::new();
        }
        let mut printable = 0;
        while let Some((at, c)) = next_control(input, printable) {
            if at > printable {
                self.write_tabbed(input.get(printable..at).unwrap_or(""));
            }
            printable = at + c.len_utf8();
            // A C1 introducer stands for ESC and its 7-bit form.
            let c1 = match c {
                '\u{90}' => Some('P'),
                '\u{98}' => Some('X'),
                '\u{9b}' => Some('['),
                '\u{9d}' => Some(']'),
                '\u{9e}' => Some('^'),
                '\u{9f}' => Some('_'),
                _ => None,
            };
            if c != ESC && c1.is_none() {
                match c {
                    // NEL, IND and RI are the C1 forms of ESC E, ESC D and ESC M.
                    '\u{85}' => self.newline(),
                    '\u{84}' => self.escape('D', ""),
                    '\u{8d}' => self.escape('M', ""),
                    _ => {
                        self.control(c);
                    }
                }
                continue;
            }

            let (intro, body) = match c1 {
                Some(intro) => (Some(intro), printable),
                None => {
                    // Controls right after ESC act at once.
                    while let Some(next) = input.get(printable..).and_then(|s| s.chars().next())
                        && self.control(next)
                    {
                        printable += next.len_utf8();
                    }
                    match input.get(printable..).and_then(|s| s.chars().next()) {
                        Some(intro) => (Some(intro), printable + intro.len_utf8()),
                        None => (None, printable),
                    }
                }
            };
            let Some(intro) = intro else {
                return ESC.into();
            };
            // A second ESC restarts the sequence.
            if intro == ESC && c1.is_none() {
                continue;
            }
            let tail = input.get(body..).unwrap_or("");
            let length = escape_length(intro, tail);
            let rest = tail.get(..length.unwrap_or(tail.len())).unwrap_or("");
            let rest = if intro == '[' {
                self.strip_controls(rest)
            } else if !is_string_introducer(intro) {
                if rest.contains('\0') {
                    Cow::Owned(rest.replace('\0', ""))
                } else {
                    Cow::Borrowed(rest)
                }
            } else {
                Cow::Borrowed(rest)
            };
            let Some(length) = length else {
                return pending_escape(intro, &rest);
            };
            let end = body + length;
            printable = end;
            if intro != '[' {
                self.escape(intro, &rest);
                continue;
            }
            let Some(last) = rest.chars().next_back() else {
                continue;
            };
            let params = rest.get(..rest.len() - last.len_utf8()).unwrap_or("");
            if last == 'P' && params.bytes().all(|b| matches!(b, b'0'..=b'9' | b';')) {
                let first = to_count(number(params.split(';').next().unwrap_or("")));
                let (end, count) = delete_run(input, end, first);
                let column = self.col;
                if let Some(line) = self.line_mut() {
                    line.delete(column, count);
                }
                self.needs_shrink = true;
                printable = end;
            } else {
                self.csi(params, last);
            }
        }
        if printable < input.len() {
            self.write_tabbed(input.get(printable..).unwrap_or(""));
        }
        String::new()
    }

    /// Applies the controls inside a CSI now and leaves them out of it.
    fn strip_controls<'a>(&mut self, rest: &'a str) -> Cow<'a, str> {
        let inside = |c: char| matches!(c, '\0' | '\x07'..='\r');
        if !rest.contains(inside) {
            return Cow::Borrowed(rest);
        }
        let mut kept = String::with_capacity(rest.len());
        for c in rest.chars() {
            if inside(c) {
                self.control(c);
            } else {
                kept.push(c);
            }
        }
        Cow::Owned(kept)
    }
}

/// What to carry to the next chunk of a sequence that has not ended.
fn pending_escape(intro: char, rest: &str) -> String {
    let mut sequence = String::from(ESC);
    sequence.push(intro);
    let length = utf16_len(&sequence) + utf16_len(rest);
    if length <= MAX_PENDING_ESCAPE {
        sequence.push_str(rest);
    } else if !is_string_introducer(intro) {
        sequence.clear();
    } else if rest.ends_with(ESC) {
        // Keep the introducer and a possible ST prefix so a long payload stays hidden.
        sequence.push(ESC);
    }
    sequence
}
