//! Draws a screen on a canvas: colors behind the text, marks, the text, the cursor, the scroll bar.
//!
//! A terminal is a grid. Text goes to the platform in runs as long as possible, but only what the
//! font draws exactly as wide as its cells may share a run; anything else is placed by itself.
//! Lines and blocks are drawn without a font.

use std::collections::HashMap;

use nsh_core::color::rgb;
use nsh_core::css_font_families;
use nsh_core::element::{
    FONT_MONO, Os, font_scale, measure_text, os, pixel_ratio, text_metrics, tokens,
};
use nsh_core::prelude::*;
use vanish_client::terminal::{
    Cursor, CursorShape, Frame, FrameRow, LinkHit, Look, Rgb, Size, Theme, Underline,
};

use super::shapes::{self, Part};

/// Space around the grid.
const PAD: f32 = 8.0;
/// How near the right edge the pointer takes the scroll bar.
const BAR: f32 = 12.0;
const THUMB_WIDTH: f32 = 6.0;
const THUMB_LEAST: f32 = 24.0;

/// The font, as it was measured, and the cells it gives.
#[derive(Debug, Clone, PartialEq)]
pub struct Metrics {
    /// CSS fonts: plain, bold, italic, bold italic.
    fonts: [String; 4],
    /// The same for the canvas, whose units are this many points for text if not one.
    drawn: [String; 4],
    unit: Option<f32>,
    /// Whether that font draws every letter as wide as a cell.
    even: [bool; 4],
    pub cell: f32,
    pub line: f32,
    /// From a row's top.
    baseline: f32,
    /// The size of the text, for the marks around it.
    size: f32,
    /// One pixel of the display, in points.
    pixel: f32,
}

/// Where the pointer is on the grid.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Place {
    pub row: usize,
    pub cell: usize,
    /// The nearest place between two cells.
    pub boundary: usize,
}

/// How far a text goes. NSH rounds every width up to a whole point (NSH-ISSUES.md), so it is
/// measured many times in a row.
#[allow(clippy::cast_precision_loss)]
fn advance(font: &str, text: &str, times: usize) -> f32 {
    measure_text(font, &text.repeat(times)).0 / times as f32
}

fn variant(bold: bool, italic: bool) -> usize {
    usize::from(bold) + 2 * usize::from(italic)
}

impl Metrics {
    /// Measures the font. Reactive: the display's scale and the theme's font are read.
    pub fn read(family: Option<&str>, size: f32) -> Self {
        let size = size * font_scale();
        let pixel = 1.0 / pixel_ratio().max(0.1);
        let families = family.map(css_font_families).unwrap_or_default();
        let own = tokens().font(FONT_MONO).map(|font| css_font_families(font));
        // A font that is not installed falls back to the app's own, not to a proportional one.
        let families = [families, own.unwrap_or_default(), "monospace".to_owned()]
            .into_iter()
            .filter(|family| !family.is_empty())
            .collect::<Vec<_>>()
            .join(", ");
        // Android rounds the width of a letter: to pixels where it is measured, and to the units of
        // the canvas where it is drawn (NSH-ISSUES.md). Both are the same for a canvas in pixels
        // and a size of whole ones.
        let (size, unit) = if os() == Os::Android {
            ((size / pixel).round().max(1.0) * pixel, Some(pixel))
        } else {
            (size, None)
        };
        let styles = ["", "bold ", "italic ", "italic bold "];
        let fonts = styles.map(|style| format!("{style}{size}px {families}"));
        let drawn =
            styles.map(|style| format!("{style}{}px {families}", size / unit.unwrap_or(1.0)));
        let cell = advance(&fonts[0], "0", 1000);
        let even = std::array::from_fn(|index| {
            let drawn = advance(&fonts[index], "0iW@l.M_", 32) / 8.0;
            (drawn - cell).abs() <= cell * 0.01
        });
        let text = text_metrics(&fonts[0], "0");
        let height = text.ascent.0 + text.descent.0;
        let line = (height / pixel).ceil().max(1.0) * pixel;
        let baseline = ((line - height) / 2.0 + text.ascent.0) / pixel;
        Self {
            fonts,
            drawn,
            unit,
            even,
            cell,
            line,
            baseline: baseline.round() * pixel,
            size,
            pixel,
        }
    }

    /// The size in cells that fits a view. None when it has no room, as while it is hidden.
    pub fn fits(&self, width: f32, height: f32) -> Option<Size> {
        let cells = |space: f32, cell: f32| {
            let cells = ((space - 2.0 * PAD) / cell).floor();
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            (cell > 0.0 && cells >= 1.0).then_some(cells.min(1000.0) as u16)
        };
        Some(Size {
            cols: cells(width, self.cell)?,
            rows: cells(height, self.line)?,
        })
    }

    /// The pixels of a cell, for programs that ask.
    pub fn pixels(&self) -> (u16, u16) {
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let pixels = |points: f32| (points / self.pixel).round().clamp(1.0, 1000.0) as u16;
        (pixels(self.cell), pixels(self.line))
    }

    /// The place on the grid at a point of the view, kept inside `size`.
    pub fn place(&self, x: f32, y: f32, size: Size) -> Place {
        let column = ((x - PAD) / self.cell).clamp(0.0, f32::from(size.cols));
        let row = ((y - PAD) / self.line).clamp(0.0, f32::from(size.rows) - 1.0);
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        Place {
            row: row as usize,
            cell: (column as usize).min(usize::from(size.cols) - 1),
            boundary: column.round() as usize,
        }
    }

    /// How many rows a point is above (negative) or below the grid.
    pub fn beyond(&self, y: f32, height: f32) -> i64 {
        let past = if y < 0.0 { y } else { (y - height).max(0.0) };
        #[allow(clippy::cast_possible_truncation)]
        let rows = (past / self.line) as i64;
        rows + (past.signum() as i64) * i64::from(past != 0.0)
    }

    pub fn left(&self, column: u16) -> f32 {
        self.snap(PAD) + f32::from(column) * self.cell
    }

    #[allow(clippy::cast_precision_loss)]
    pub fn top(&self, row: usize) -> f32 {
        self.snap(PAD) + row as f32 * self.line
    }

    fn snap(&self, points: f32) -> f32 {
        (points / self.pixel).round() * self.pixel
    }
}

/// Where the scroll bar's thumb is: its top and its height. None while there is nothing to scroll.
#[allow(clippy::cast_precision_loss)]
pub fn thumb(above: usize, rows: usize, total: usize, height: f32) -> Option<(f32, f32)> {
    let hidden = total.checked_sub(rows).filter(|hidden| *hidden > 0)?;
    let long = (height * rows as f32 / total as f32)
        .max(THUMB_LEAST)
        .min(height);
    Some(((height - long) * above as f32 / hidden as f32, long))
}

/// The row to show first when the thumb's top is at `top`.
#[allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss
)]
pub fn above_at(top: f32, rows: usize, total: usize, height: f32) -> usize {
    let hidden = total.saturating_sub(rows);
    let room = thumb(0, rows, total, height).map_or(0.0, |(_, long)| height - long);
    if room <= 0.0 {
        return 0;
    }
    (top.clamp(0.0, room) / room * hidden as f32).round() as usize
}

/// Whether a point is over the scroll bar.
pub fn over_bar(x: f32, width: f32) -> bool {
    x >= width - BAR
}

/// The app's colors for a terminal.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Colors {
    pub theme: Theme,
    selection: Hsla,
    found: Hsla,
    thumb: Hsla,
    thumb_held: Hsla,
}

impl Colors {
    /// The colors of the theme. The app has a dark one only.
    pub fn read() -> Self {
        let tokens = tokens();
        let color = |name: &str, other: u32| {
            tokens
                .color(name)
                .map_or_else(|| rgb(other).into(), |color| color.dark)
        };
        let plain = |name: &str, other: u32| {
            let color = Rgba::from(color(name, other));
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let channel = |value: f32| (value.clamp(0.0, 1.0) * 255.0).round() as u32;
            (channel(color.r) << 16) | (channel(color.g) << 8) | channel(color.b)
        };
        Self {
            theme: Theme {
                foreground: plain("foreground", 0xf5_f5f5),
                background: plain("background", 0),
                cursor: plain("terminal-cursor", 0xb4_cbff),
                ..Theme::default()
            },
            selection: color("terminal-selection", 0x3a_4560),
            found: color("warning", 0xfe_9a00),
            thumb: color("scrollbar-thumb", 0x5c_5c5c),
            thumb_held: color("scrollbar-thumb-hover", 0x73_7373),
        }
    }
}

/// The widths of what the font does not draw one cell wide, as they were measured.
/// Indexed by font style (`0..4`) so lookups borrow `&str` without allocating.
#[derive(Default)]
pub struct Widths([HashMap<Box<str>, f32>; 4]);

/// More different characters than a screen shows; then they are measured again.
const MOST_WIDTHS: usize = 8192;

impl Widths {
    fn of(&mut self, metrics: &Metrics, font: usize, text: &str) -> f32 {
        if let Some(width) = self.0[font].get(text) {
            return *width;
        }
        if self.0.iter().map(HashMap::len).sum::<usize>() >= MOST_WIDTHS {
            self.clear();
        }
        let width = advance(&metrics.fonts[font], text, 32);
        self.0[font].insert(Box::from(text), width);
        width
    }

    pub fn clear(&mut self) {
        for map in &mut self.0 {
            map.clear();
        }
    }
}

/// Text drawn at once.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Piece {
    column: u16,
    cells: u16,
    start: usize,
    end: usize,
    color: Rgb,
    font: usize,
    /// Its width, when that is not the width of its cells.
    width: Option<f32>,
    /// Drawn without the font.
    shape: Option<char>,
}

fn shape(text: &str) -> Option<char> {
    text.chars().next().filter(|c| shapes::is_shape(*c))
}

/// Cuts a row into pieces, as few as the font allows, reusing `out`.
fn pieces_into(
    row: &FrameRow,
    metrics: &Metrics,
    out: &mut Vec<Piece>,
    mut width: impl FnMut(usize, &str) -> f32,
) {
    out.clear();
    // Runs leave out blanks, which need no cut: a space is a cell wide like the rest.
    let blanks = |from: usize, to: usize, cells: u16| {
        let between = row.text.get(from..to);
        between
            .is_some_and(|text| text.len() == usize::from(cells) && text.bytes().all(|b| b == b' '))
    };
    let mut add = |piece: Piece| match out.last_mut() {
        Some(last)
            if last.width.is_none()
                && piece.width.is_none()
                && (last.shape, piece.shape) == (None, None)
                && metrics.even[piece.font]
                && (last.color, last.font) == (piece.color, piece.font)
                && blanks(
                    last.end,
                    piece.start,
                    piece.column - last.column - last.cells,
                ) =>
        {
            last.end = piece.end;
            last.cells = piece.column + piece.cells - last.column;
        }
        _ => out.push(piece),
    };
    for run in &row.runs {
        let (start, end) = (run.start as usize, run.end as usize);
        let Some(text) = row.text.get(start..end) else {
            continue;
        };
        let font = variant(run.look.bold, run.look.italic);
        let piece = Piece {
            column: run.column,
            cells: run.cells,
            start,
            end,
            color: run.look.foreground,
            font,
            width: None,
            shape: shape(text),
        };
        if piece.shape.is_some() || (text.is_ascii() && metrics.even[font]) {
            add(piece);
        } else if text.is_ascii() {
            // A proportional font: every letter in the middle of its cell.
            for (index, c) in (0_u16..).zip(0..text.len()) {
                if text.as_bytes()[c] != b' ' {
                    add(Piece {
                        column: run.column + index,
                        cells: 1,
                        start: start + c,
                        end: start + c + 1,
                        width: Some(width(font, &text[c..=c])),
                        ..piece
                    });
                }
            }
        } else {
            let drawn = width(font, text);
            let even = (drawn - f32::from(run.cells) * metrics.cell).abs() <= metrics.cell * 0.01;
            add(Piece {
                width: (!even).then_some(drawn),
                ..piece
            });
        }
    }
}

#[cfg(test)]
fn pieces(row: &FrameRow, metrics: &Metrics, width: impl FnMut(usize, &str) -> f32) -> Vec<Piece> {
    let mut out = Vec::new();
    pieces_into(row, metrics, &mut out, width);
    out
}

/// Everything a painting shows.
pub struct Scene<'a> {
    pub frame: &'a Frame,
    pub metrics: &'a Metrics,
    pub colors: &'a Colors,
    pub width: f32,
    pub height: f32,
    pub focused: bool,
    /// The link under the pointer.
    pub link: Option<&'a LinkHit>,
    /// What an input method composes at the cursor.
    pub composing: Option<&'a str>,
    /// The scroll bar is held.
    pub scrolling: bool,
}

/// Remembers what the canvas has set, so that only changes are recorded.
struct Pen {
    painter: Painter,
    color: Option<Hsla>,
    font: Option<usize>,
}

impl Pen {
    fn with(&mut self, draw: impl FnOnce(Painter) -> Painter) {
        self.painter = draw(std::mem::replace(&mut self.painter, Painter::new()));
    }

    fn color(&mut self, color: Hsla) {
        if self.color != Some(color) {
            self.color = Some(color);
            self.with(|painter| painter.fill_color(color));
        }
    }

    fn rect(&mut self, color: Hsla, x: f32, y: f32, width: f32, height: f32) {
        self.color(color);
        self.with(|painter| painter.fill_rect(Points(x), Points(y), Points(width), Points(height)));
    }

    fn shape(&mut self, metrics: &Metrics, c: char, column: u16, color: Hsla, row: usize) {
        let pixel = metrics.pixel;
        let left = metrics.snap(metrics.left(column));
        let top = metrics.top(row);
        #[allow(clippy::cast_possible_truncation)]
        let pixels = |points: f32| (points / pixel).round() as i32;
        let cell = shapes::Cell {
            width: pixels(metrics.left(column + 1)) - pixels(left),
            height: pixels(metrics.line),
            light: pixels(metrics.size / 14.0).max(1),
        };
        #[allow(clippy::cast_precision_loss)]
        let points = |pixels: i32| pixels as f32 * pixel;
        let at = |(x, y): (f32, f32)| (Points(left + x * pixel), Points(top + y * pixel));
        shapes::draw(c, cell, |part| match part {
            Part::Rect {
                left: from,
                top: over,
                right,
                bottom,
            } => self.rect(
                color,
                left + points(from),
                top + points(over),
                points(right - from),
                points(bottom - over),
            ),
            Part::Shade(much) => {
                let (width, height) = (points(cell.width), points(cell.height));
                self.rect(color.opacity(much), left, top, width, height);
            }
            Part::Bent(line) => self.with(|painter| {
                let [from, around, to] = line.map(at);
                painter
                    .stroke_color(color)
                    .line_width(Points(points(cell.light)))
                    .begin_path()
                    .move_to(from.0, from.1)
                    .quadratic_curve_to(point(around.0, around.1), point(to.0, to.1))
                    .stroke()
            }),
            Part::Triangle(corners) => {
                self.color(color);
                self.with(|painter| {
                    let [a, b, c] = corners.map(at);
                    painter
                        .begin_path()
                        .move_to(a.0, a.1)
                        .line_to(b.0, b.1)
                        .line_to(c.0, c.1)
                        .close_path()
                        .fill()
                });
            }
        });
    }

    fn text(&mut self, metrics: &Metrics, piece: &Piece, color: Hsla, text: &str, row: usize) {
        if let Some(c) = piece.shape {
            self.shape(metrics, c, piece.column, color, row);
            return;
        }
        self.color(color);
        if self.font != Some(piece.font) {
            self.font = Some(piece.font);
            self.with(|painter| painter.font(&metrics.drawn[piece.font]));
        }
        let (x, y) = (
            metrics.left(piece.column),
            metrics.top(row) + metrics.baseline,
        );
        let room = f32::from(piece.cells) * metrics.cell;
        let at = |points: f32| Points(points / metrics.unit.unwrap_or(1.0));
        let write = |painter: Painter| match piece.width {
            Some(width) if width > room => {
                painter.fill_text_max_width(text, at(x), at(y), at(room))
            }
            Some(width) => painter.fill_text(text, at(x + (room - width) / 2.0), at(y)),
            None => painter.fill_text(text, at(x), at(y)),
        };
        self.with(|painter| match metrics.unit {
            Some(unit) => write(painter.save().scale(unit, unit)).restore(),
            None => write(painter),
        });
    }

    fn cells(&mut self, metrics: &Metrics, color: Hsla, row: usize, from: u16, to: u16) {
        let (left, right) = (
            metrics.snap(metrics.left(from)),
            metrics.snap(metrics.left(to)),
        );
        self.rect(color, left, metrics.top(row), right - left, metrics.line);
    }

    /// A line under or through cells.
    fn line(&mut self, metrics: &Metrics, look: &Look, row: usize, from: u16, to: u16) {
        let thick = metrics.snap(metrics.size / 14.0).max(metrics.pixel);
        let base = metrics.top(row) + metrics.baseline;
        let (left, right) = (metrics.left(from), metrics.left(to));
        let under = metrics.snap(base + thick).min(metrics.top(row + 1) - thick);
        let color: Hsla = rgb(look.underline_color).into();
        match look.underline {
            Underline::None => {}
            Underline::Single => self.rect(color, left, under, right - left, thick),
            Underline::Double => {
                let second = (under + 2.0 * thick).min(metrics.top(row + 1) - thick);
                self.rect(color, left, second - 2.0 * thick, right - left, thick);
                self.rect(color, left, second, right - left, thick);
            }
            Underline::Dotted | Underline::Dashed => {
                let dash = match look.underline {
                    Underline::Dotted => thick,
                    _ => metrics.cell / 2.0,
                };
                let mut x = left;
                while x < right {
                    self.rect(color, x, under, dash.min(right - x), thick);
                    x += 2.0 * dash;
                }
            }
            Underline::Curly => {
                let step = metrics.cell / 2.0;
                let low = metrics.top(row + 1) - thick;
                let high = (low - 2.0 * thick).max(base);
                self.with(|painter| {
                    let mut painter = painter
                        .stroke_color(color)
                        .line_width(Points(thick))
                        .begin_path()
                        .move_to(Points(left), Points(low));
                    let mut x = left;
                    let mut up = true;
                    while x + step <= right + 0.1 {
                        x += step;
                        painter = painter.line_to(Points(x), Points(if up { high } else { low }));
                        up = !up;
                    }
                    painter.stroke()
                });
            }
        }
        if look.strike {
            let through = metrics.snap(base - metrics.size * 0.3);
            let color = rgb(look.foreground).into();
            self.rect(color, left, through, right - left, thick);
        }
    }
}

/// What is written in the cell of the cursor.
fn under_cursor(
    row: &FrameRow,
    cursor: Cursor,
    metrics: &Metrics,
    widths: &mut Widths,
) -> Option<Piece> {
    let run = row
        .runs
        .iter()
        .find(|run| (run.column..run.column + run.cells).contains(&cursor.column))?;
    let (start, end) = (run.start as usize, run.end as usize);
    let text = row.text.get(start..end)?;
    let font = variant(run.look.bold, run.look.italic);
    let (start, end) = if text.is_ascii() {
        let at = start + usize::from(cursor.column - run.column);
        (at, at + 1)
    } else {
        (start, end)
    };
    let even = text.is_ascii() && metrics.even[font];
    Some(Piece {
        column: cursor.column,
        cells: cursor.cells,
        start,
        end,
        color: run.look.foreground,
        font,
        width: (!even).then(|| widths.of(metrics, font, &row.text[start..end])),
        shape: shape(text),
    })
}

fn cursor(pen: &mut Pen, scene: &Scene<'_>, widths: &mut Widths) {
    let Some(cursor) = scene.frame.cursor else {
        return;
    };
    let metrics = scene.metrics;
    let row = usize::from(cursor.row);
    let to = cursor.column + cursor.cells;
    let color: Hsla = rgb(scene.frame.cursor_color).into();
    let (left, right) = (
        metrics.snap(metrics.left(cursor.column)),
        metrics.snap(metrics.left(to)),
    );
    let (top, line, pixel) = (metrics.top(row), metrics.line, metrics.pixel);
    let thin = metrics.snap(2.0).max(pixel);
    if let Some(text) = scene.composing {
        // Over the cells that follow, underlined, as input methods show it.
        let width = measure_text(&metrics.fonts[0], text).0;
        pen.rect(rgb(scene.frame.background).into(), left, top, width, line);
        pen.rect(color, left, top + line - pixel, width, pixel);
        let piece = Piece {
            column: cursor.column,
            cells: cursor.cells,
            start: 0,
            end: text.len(),
            color: 0,
            font: 0,
            width: None,
            shape: None,
        };
        let foreground = rgb(scene.colors.theme.foreground).into();
        pen.text(metrics, &piece, foreground, text, row);
        return;
    }
    if !scene.focused {
        pen.rect(color, left, top, right - left, pixel);
        pen.rect(color, left, top + line - pixel, right - left, pixel);
        pen.rect(color, left, top, pixel, line);
        pen.rect(color, right - pixel, top, pixel, line);
        return;
    }
    match cursor.shape {
        CursorShape::Bar => pen.rect(color, left, top, thin, line),
        CursorShape::Underline => {
            pen.rect(color, left, top + line - thin, right - left, thin);
        }
        CursorShape::Block => {
            pen.cells(metrics, color, row, cursor.column, to);
            if let Some(cells) = scene.frame.rows.get(row)
                && let Some(piece) = under_cursor(cells, cursor, metrics, widths)
            {
                let background = rgb(scene.frame.background).into();
                let text = &cells.text[piece.start..piece.end];
                pen.text(metrics, &piece, background, text, row);
            }
        }
    }
}

/// Records a painting of the screen.
pub fn paint(scene: &Scene<'_>, widths: &mut Widths) -> Painter {
    let Scene {
        frame,
        metrics,
        colors,
        ..
    } = *scene;
    let mut pen = Pen {
        painter: Painter::new(),
        color: None,
        font: None,
    };
    pen.rect(
        rgb(frame.background).into(),
        0.0,
        0.0,
        scene.width,
        scene.height,
    );
    for (index, row) in frame.rows.iter().enumerate() {
        let mut behind: Option<(Rgb, u16, u16)> = None;
        for run in &row.runs {
            let to = run.column + run.cells;
            behind = match (behind, run.look.background) {
                (Some((color, from, end)), Some(next)) if color == next && end == run.column => {
                    Some((color, from, to))
                }
                (before, next) => {
                    if let Some((color, from, end)) = before {
                        pen.cells(metrics, rgb(color).into(), index, from, end);
                    }
                    next.map(|color| (color, run.column, to))
                }
            };
        }
        if let Some((color, from, end)) = behind {
            pen.cells(metrics, rgb(color).into(), index, from, end);
        }
        for &(from, to, current) in &row.found {
            let color = colors.found.opacity(if current { 0.75 } else { 0.3 });
            pen.cells(metrics, color, index, from, to);
        }
        if let Some((from, to)) = row.selected {
            pen.cells(metrics, colors.selection, index, from, to);
        }
    }
    let mut row_pieces = Vec::new();
    for (index, row) in frame.rows.iter().enumerate() {
        pieces_into(row, metrics, &mut row_pieces, |font, text| {
            widths.of(metrics, font, text)
        });
        for piece in &row_pieces {
            let text = &row.text[piece.start..piece.end];
            pen.text(metrics, piece, rgb(piece.color).into(), text, index);
        }
        for run in &row.runs {
            if run.look.underline != Underline::None || run.look.strike {
                pen.line(
                    metrics,
                    &run.look,
                    index,
                    run.column,
                    run.column + run.cells,
                );
            }
        }
    }
    for &(row, from, to) in scene.link.iter().flat_map(|link| &link.cells) {
        let cell = |cell: usize| u16::try_from(cell).unwrap_or(u16::MAX);
        let left = metrics.left(cell(from));
        let color = rgb(colors.theme.foreground).into();
        let y = metrics.snap(metrics.top(row) + metrics.baseline) + metrics.pixel;
        pen.rect(color, left, y, metrics.left(cell(to)) - left, metrics.pixel);
    }
    cursor(&mut pen, scene, widths);
    if let Some((top, long)) = thumb(frame.above, frame.rows.len(), frame.total, scene.height) {
        let color = if scene.scrolling {
            colors.thumb_held
        } else {
            colors.thumb
        };
        let left = scene.width - THUMB_WIDTH - 2.0;
        pen.rect(color, left, top, THUMB_WIDTH, long);
    }
    pen.painter
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use vanish_client::terminal::Screen;

    fn metrics() -> Metrics {
        Metrics {
            fonts: std::array::from_fn(|_| "12px x".to_owned()),
            drawn: std::array::from_fn(|_| "12px x".to_owned()),
            unit: None,
            even: [true; 4],
            cell: 7.0,
            line: 14.0,
            baseline: 11.0,
            size: 12.0,
            pixel: 1.0,
        }
    }

    fn row(text: &str) -> FrameRow {
        let mut screen = Screen::new(Size { cols: 40, rows: 3 });
        screen.feed(text);
        let mut frame = Frame::default();
        screen.frame(&Theme::default(), &mut frame);
        frame.rows.swap_remove(0)
    }

    fn cut(text: &str, metrics: &Metrics, width: f32) -> Vec<(String, u16, bool)> {
        let row = row(text);
        pieces(&row, metrics, |_, _| width)
            .into_iter()
            .map(|piece| {
                let text = row.text[piece.start..piece.end].to_owned();
                (text, piece.column, piece.width.is_none())
            })
            .collect()
    }

    #[test]
    fn what_the_font_draws_a_cell_wide_is_drawn_at_once() {
        let all = |text: &str| vec![(text.to_owned(), 0, true)];
        assert_eq!(cut("a é ok", &metrics(), 7.0), all("a é ok"));
        let lines = ["│", "─", "é ok"].map(str::to_owned);
        let drawn = cut("│─é ok", &metrics(), 7.0);
        assert!(drawn.into_iter().map(|(text, ..)| text).eq(lines));
        let split = cut("ab→cd", &metrics(), 9.0);
        let expected = [("ab", 0, true), ("→", 2, false), ("cd", 3, true)];
        assert_eq!(
            split,
            expected.map(|(text, at, even)| (text.to_owned(), at, even))
        );
    }

    #[test]
    fn colors_cut_the_text_and_a_proportional_font_goes_letter_by_letter() {
        let colored = cut("a\x1b[31mb", &metrics(), 7.0);
        assert_eq!(
            colored,
            [("a".to_owned(), 0, true), ("b".to_owned(), 1, true)]
        );
        let uneven = Metrics {
            even: [false; 4],
            ..metrics()
        };
        let letters = cut("a b", &uneven, 5.0);
        assert_eq!(
            letters,
            [("a".to_owned(), 0, false), ("b".to_owned(), 2, false)]
        );
    }

    #[test]
    fn the_thumb_and_the_row_it_stands_for_agree() {
        assert_eq!(thumb(0, 24, 24, 300.0), None);
        for above in [0, 1, 5_000, 9_976] {
            let (top, long) = thumb(above, 24, 10_000, 300.0).unwrap();
            assert!(top >= 0.0 && top + long <= 300.1);
            assert!(above_at(top, 24, 10_000, 300.0).abs_diff(above) <= 1);
        }
    }

    #[test]
    fn the_grid_fits_the_view_and_a_hidden_view_has_none() {
        let metrics = metrics();
        let size = metrics.fits(16.0 + 70.5, 16.0 + 28.0).unwrap();
        assert_eq!((size.cols, size.rows), (10, 2));
        assert!(metrics.fits(0.0, 300.0).is_none());
        let place = metrics.place(PAD + 7.0 * 3.6, PAD + 15.0, size);
        assert_eq!((place.row, place.cell, place.boundary), (1, 3, 4));
        assert_eq!(metrics.beyond(-1.0, 100.0), -1);
        assert_eq!(metrics.beyond(130.0, 100.0), 3);
        assert_eq!(metrics.beyond(50.0, 100.0), 0);
    }
}
