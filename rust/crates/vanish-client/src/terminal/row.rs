//! One row of cells as text with styled spans: what the screen, the history, search and copying
//! have in common.

use alacritty_terminal::grid::Row as GridRow;
use alacritty_terminal::index::Column;
use alacritty_terminal::term::cell::{Cell, Flags, Hyperlink};
use alacritty_terminal::vte::ansi::{Color, NamedColor};
use unicode_width::UnicodeWidthChar;

/// A color as the program asked for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum Ink {
    #[default]
    Default,
    Palette(u8),
    Rgb(u8, u8, u8),
}

impl From<Color> for Ink {
    fn from(color: Color) -> Self {
        match color {
            Color::Spec(rgb) => Self::Rgb(rgb.r, rgb.g, rgb.b),
            Color::Indexed(index) => Self::Palette(index),
            Color::Named(name) => match name as usize {
                index @ 0..=15 => Self::Palette(u8::try_from(index).unwrap_or(0)),
                _ => match name {
                    NamedColor::DimBlack => Self::Palette(0),
                    NamedColor::DimRed => Self::Palette(1),
                    NamedColor::DimGreen => Self::Palette(2),
                    NamedColor::DimYellow => Self::Palette(3),
                    NamedColor::DimBlue => Self::Palette(4),
                    NamedColor::DimMagenta => Self::Palette(5),
                    NamedColor::DimCyan => Self::Palette(6),
                    NamedColor::DimWhite => Self::Palette(7),
                    _ => Self::Default,
                },
            },
        }
    }
}

/// The flags that change how text looks; the others describe the grid.
const LOOKS: Flags = Flags::INVERSE
    .union(Flags::BOLD)
    .union(Flags::ITALIC)
    .union(Flags::DIM)
    .union(Flags::HIDDEN)
    .union(Flags::STRIKEOUT)
    .union(Flags::ALL_UNDERLINES);

/// Looks that show on a blank cell too.
const SHOWS_ON_BLANK: Flags = Flags::INVERSE
    .union(Flags::STRIKEOUT)
    .union(Flags::ALL_UNDERLINES);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Style {
    pub fg: Ink,
    pub bg: Ink,
    pub underline: Ink,
    pub flags: Flags,
}

impl Default for Style {
    fn default() -> Self {
        Self {
            fg: Ink::Default,
            bg: Ink::Default,
            underline: Ink::Default,
            flags: Flags::empty(),
        }
    }
}

impl Style {
    fn of(cell: &Cell) -> Self {
        Self {
            fg: cell.fg.into(),
            bg: cell.bg.into(),
            underline: cell.underline_color().map(Ink::from).unwrap_or_default(),
            flags: cell.flags & LOOKS,
        }
    }
}

/// Everything up to byte `end` that no earlier span covers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Span {
    pub end: u32,
    pub style: Style,
}

/// The bytes a program marked as a link (OSC 8).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Link {
    pub start: u32,
    pub end: u32,
    pub target: Hyperlink,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct Row {
    pub text: String,
    pub spans: Vec<Span>,
    pub links: Vec<Link>,
    /// Cells the text takes.
    pub width: usize,
    /// The next row continues this one.
    pub wrapped: bool,
}

pub(super) fn width(c: char) -> usize {
    c.width().unwrap_or(0)
}

fn offset(bytes: usize) -> u32 {
    u32::try_from(bytes).unwrap_or(u32::MAX)
}

impl Row {
    pub fn clear(&mut self) {
        self.text.clear();
        self.spans.clear();
        self.links.clear();
        self.width = 0;
        self.wrapped = false;
    }

    /// Adds text of one style.
    pub fn push(&mut self, text: &str, cells: usize, style: Style) {
        self.text.push_str(text);
        self.width += cells;
        self.extend_span(style);
    }

    fn extend_span(&mut self, style: Style) {
        let end = offset(self.text.len());
        match self.spans.last_mut() {
            Some(span) if span.style == style => span.end = end,
            _ => self.spans.push(Span { end, style }),
        }
    }

    pub fn link(&mut self, start: usize, target: &Hyperlink) {
        let (start, end) = (offset(start), offset(self.text.len()));
        match self.links.last_mut() {
            Some(link) if link.end == start && link.target == *target => link.end = end,
            _ => self.links.push(Link {
                start,
                end,
                target: target.clone(),
            }),
        }
    }

    /// Reads a row of the grid behind what is here. Blank cells at its end are left out, unless
    /// the row continues in the next one.
    pub fn read(&mut self, row: &GridRow<Cell>) {
        let cells = &row[..];
        self.wrapped = cells
            .last()
            .is_some_and(|cell| cell.flags.contains(Flags::WRAPLINE));
        let end = if self.wrapped {
            cells.len()
        } else {
            cells
                .iter()
                .rposition(|cell| !is_blank(cell))
                .map_or(0, |last| last + 1)
        };
        for cell in &row[..Column(end)] {
            if cell
                .flags
                .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER)
            {
                continue;
            }
            let start = self.text.len();
            self.text.push(match cell.c {
                '\t' | '\0' => ' ',
                c => c,
            });
            if let Some(marks) = cell.zerowidth() {
                self.text.extend(marks);
            }
            self.width += if cell.flags.contains(Flags::WIDE_CHAR) {
                2
            } else {
                1
            };
            self.extend_span(Style::of(cell));
            if let Some(target) = cell.hyperlink() {
                self.link(start, &target);
            }
        }
    }

    /// The byte where cell `column` starts; the text's end for columns behind it. A column inside
    /// a wide character gives that character.
    pub fn byte_at(&self, column: usize) -> usize {
        byte_at(&self.text, column)
    }

    /// The cell where the character at `byte` starts.
    pub fn column_at(&self, byte: usize) -> usize {
        self.text
            .get(..byte)
            .unwrap_or(&self.text)
            .chars()
            .map(width)
            .sum()
    }
}

pub(super) fn byte_at(text: &str, column: usize) -> usize {
    let mut cells = 0;
    for (byte, c) in text.char_indices() {
        let next = cells + width(c);
        if next > column {
            return byte;
        }
        cells = next;
    }
    text.len()
}

fn is_blank(cell: &Cell) -> bool {
    matches!(cell.c, ' ' | '\t' | '\0')
        && cell.bg == Color::Named(NamedColor::Background)
        && !cell
            .flags
            .intersects(SHOWS_ON_BLANK | Flags::WIDE_CHAR_SPACER)
        && cell.zerowidth().is_none_or(<[char]>::is_empty)
}
