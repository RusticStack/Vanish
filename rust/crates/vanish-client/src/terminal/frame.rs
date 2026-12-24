//! What one paint of a terminal shows: rows of runs with their final colors.

use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::color::Colors;
use alacritty_terminal::vte::ansi::NamedColor;

use super::row::{Ink, Row, Style, width};

/// 0xRRGGBB.
pub type Rgb = u32;

/// The app's terminal colors.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Theme {
    pub foreground: Rgb,
    pub background: Rgb,
    pub cursor: Rgb,
    /// Black to white, then the bright ones.
    pub palette: [Rgb; 16],
}

impl Default for Theme {
    fn default() -> Self {
        Self {
            foreground: 0xe5_e5e5,
            background: 0x00_0000,
            cursor: 0xe5_e5e5,
            palette: [
                0x00_0000, 0xcd_3131, 0x0d_bc79, 0xe5_e510, 0x24_72c8, 0xbc_3fbc, 0x11_a8cd,
                0xe5_e5e5, 0x66_6666, 0xf1_4c4c, 0x23_d18b, 0xf5_f543, 0x3b_8eea, 0xd6_70d6,
                0x29_b8db, 0xe5_e5e5,
            ],
        }
    }
}

/// The colors in force: the app's, with what the program changed.
pub(super) struct Palette<'a> {
    pub theme: &'a Theme,
    pub changed: &'a Colors,
}

const FOREGROUND: usize = NamedColor::Foreground as usize;
const BACKGROUND: usize = NamedColor::Background as usize;
const CURSOR: usize = NamedColor::Cursor as usize;

impl Palette<'_> {
    /// The color at an index of the emulator's table (0 to 255, then the named ones).
    pub fn at(&self, index: usize) -> Rgb {
        if let Some(changed) = self.changed[index] {
            return rgb(changed.r, changed.g, changed.b);
        }
        match index {
            0..=15 => self.theme.palette[index],
            16..=231 => {
                let index = index - 16;
                let level = |step: usize| if step == 0 { 0 } else { 55 + 40 * step as u32 };
                (level(index / 36) << 16) | (level(index / 6 % 6) << 8) | level(index % 6)
            }
            232..=255 => (8 + 10 * (index as u32 - 232)) * 0x01_0101,
            BACKGROUND => self.theme.background,
            CURSOR => self.theme.cursor,
            _ => self.theme.foreground,
        }
    }

    fn ink(&self, ink: Ink, default: usize) -> Rgb {
        match ink {
            Ink::Default => self.at(default),
            Ink::Palette(index) => self.at(usize::from(index)),
            Ink::Rgb(r, g, b) => rgb(r, g, b),
        }
    }

    pub fn background(&self) -> Rgb {
        self.at(BACKGROUND)
    }

    pub fn cursor(&self) -> Rgb {
        self.at(CURSOR)
    }
}

fn rgb(r: u8, g: u8, b: u8) -> Rgb {
    (u32::from(r) << 16) | (u32::from(g) << 8) | u32::from(b)
}

/// `a` moved two fifths of the way to `b`.
fn dimmed(a: Rgb, b: Rgb) -> Rgb {
    let channel = |shift: u32| {
        let (a, b) = ((a >> shift) & 0xff, (b >> shift) & 0xff);
        ((a * 3 + b * 2) / 5) << shift
    };
    channel(16) | channel(8) | channel(0)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Underline {
    #[default]
    None,
    Single,
    Double,
    Curly,
    Dotted,
    Dashed,
}

/// How a run is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Look {
    pub foreground: Rgb,
    /// None: the terminal's own background.
    pub background: Option<Rgb>,
    pub bold: bool,
    pub italic: bool,
    pub strike: bool,
    pub underline: Underline,
    pub underline_color: Rgb,
}

/// Text that starts at cell `column` and takes `cells` cells. Characters that a font may draw at
/// another width than a cell are runs of their own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Run {
    pub column: u16,
    pub cells: u16,
    /// Bytes of [`FrameRow::text`].
    pub start: u32,
    pub end: u32,
    pub look: Look,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FrameRow {
    pub text: String,
    pub runs: Vec<Run>,
    /// The selected cells, from and up to.
    pub selected: Option<(u16, u16)>,
    /// Cells of matches of the search; true for the current one.
    pub found: Vec<(u16, u16, bool)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CursorShape {
    Block,
    Underline,
    Bar,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cursor {
    pub row: u16,
    pub column: u16,
    pub cells: u16,
    pub shape: CursorShape,
}

/// Reused from paint to paint: reading a frame allocates only what grew.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Frame {
    pub rows: Vec<FrameRow>,
    pub columns: u16,
    pub cursor: Option<Cursor>,
    pub background: Rgb,
    pub cursor_color: Rgb,
    /// Rows above the first one shown.
    pub above: usize,
    /// Rows there are in all.
    pub total: usize,
}

impl Style {
    fn look(&self, palette: &Palette<'_>) -> Look {
        let mut foreground = palette.ink(self.fg, FOREGROUND);
        let mut background = (self.bg != Ink::Default).then(|| palette.ink(self.bg, BACKGROUND));
        if self.flags.contains(Flags::INVERSE) {
            let text = background.unwrap_or_else(|| palette.background());
            background = Some(foreground);
            foreground = text;
        }
        let behind = background.unwrap_or_else(|| palette.background());
        if self.flags.contains(Flags::DIM) {
            foreground = dimmed(foreground, behind);
        }
        if self.flags.contains(Flags::HIDDEN) {
            foreground = behind;
        }
        let underline = if self.flags.contains(Flags::UNDERCURL) {
            Underline::Curly
        } else if self.flags.contains(Flags::DOUBLE_UNDERLINE) {
            Underline::Double
        } else if self.flags.contains(Flags::DOTTED_UNDERLINE) {
            Underline::Dotted
        } else if self.flags.contains(Flags::DASHED_UNDERLINE) {
            Underline::Dashed
        } else if self.flags.contains(Flags::UNDERLINE) {
            Underline::Single
        } else {
            Underline::None
        };
        Look {
            foreground,
            background,
            bold: self.flags.contains(Flags::BOLD),
            italic: self.flags.contains(Flags::ITALIC),
            strike: self.flags.contains(Flags::STRIKEOUT),
            underline,
            underline_color: match self.underline {
                Ink::Default => foreground,
                ink => palette.ink(ink, FOREGROUND),
            },
        }
    }
}

fn cell(cells: usize) -> u16 {
    u16::try_from(cells).unwrap_or(u16::MAX)
}

fn offset(byte: usize) -> u32 {
    u32::try_from(byte).unwrap_or(u32::MAX)
}

/// Splits a row into the runs a painter draws.
pub(super) fn paint_row(row: &Row, palette: &Palette<'_>, out: &mut FrameRow) {
    out.text.clear();
    out.text.push_str(&row.text);
    out.runs.clear();
    let (mut byte, mut column) = (0, 0);
    for span in &row.spans {
        let look = span.style.look(palette);
        let bare = look.background.is_none() && look.underline == Underline::None && !look.strike;
        let mut open = false;
        let end = (span.end as usize).min(row.text.len());
        for c in row.text.get(byte..end).unwrap_or_default().chars() {
            let cells = width(c);
            let next = byte + c.len_utf8();
            let plain = c.is_ascii();
            match out.runs.last_mut() {
                // A mark belongs to the character before it.
                Some(run) if cells == 0 || (open && plain) => {
                    run.end = offset(next);
                    run.cells += cell(cells);
                }
                _ => {
                    if !(bare && c == ' ') {
                        out.runs.push(Run {
                            column: cell(column),
                            cells: cell(cells),
                            start: offset(byte),
                            end: offset(next),
                            look,
                        });
                    }
                    open = plain && !(bare && c == ' ');
                }
            }
            if cells > 0 && !plain {
                open = false;
            }
            byte = next;
            column += cells;
        }
    }
}
