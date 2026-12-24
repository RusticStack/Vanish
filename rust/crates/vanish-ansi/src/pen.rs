//! SGR state as plain data.

/// A foreground or background color.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Color {
    /// One of the terminal's own 16 colors (SGR 30-37, 90-97, 40-47, 100-107).
    Named(u8),
    /// The xterm 256 color table (SGR 38;5;n).
    Indexed(u8),
    Rgb(u8, u8, u8),
}

// Both words hold a color in the low 26 bits; the attribute flags sit above the foreground.
const COLOR_MASK: u32 = (1 << 26) - 1;
const BOLD: u32 = 1 << 26;
const DIM: u32 = 1 << 27;
const ITALIC: u32 = 1 << 28;
const UNDERLINE: u32 = 1 << 29;
const INVERSE: u32 = 1 << 30;
const STRIKE: u32 = 1 << 31;

/// The style a character was written with. The default is the terminal's own.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Pen {
    fg: u32,
    bg: u32,
}

fn pack(color: Option<Color>) -> u32 {
    match color {
        None => 0,
        Some(Color::Named(n)) => (1 << 24) | u32::from(n),
        Some(Color::Indexed(n)) => (2 << 24) | u32::from(n),
        Some(Color::Rgb(r, g, b)) => (3 << 24) | u32::from_be_bytes([0, r, g, b]),
    }
}

fn unpack(word: u32) -> Option<Color> {
    let [tag, r, g, b] = (word & COLOR_MASK).to_be_bytes();
    match tag {
        1 => Some(Color::Named(b)),
        2 => Some(Color::Indexed(b)),
        3 => Some(Color::Rgb(r, g, b)),
        _ => None,
    }
}

fn push_number(out: &mut String, value: u8) {
    if value >= 100 {
        out.push(char::from(b'0' + value / 100));
    }
    if value >= 10 {
        out.push(char::from(b'0' + value / 10 % 10));
    }
    out.push(char::from(b'0' + value % 10));
}

impl Pen {
    pub(crate) const DEFAULT: Pen = Pen { fg: 0, bg: 0 };

    pub fn bold(self) -> bool {
        self.fg & BOLD != 0
    }
    pub fn dim(self) -> bool {
        self.fg & DIM != 0
    }
    pub fn italic(self) -> bool {
        self.fg & ITALIC != 0
    }
    pub fn underline(self) -> bool {
        self.fg & UNDERLINE != 0
    }
    pub fn inverse(self) -> bool {
        self.fg & INVERSE != 0
    }
    pub fn strike(self) -> bool {
        self.fg & STRIKE != 0
    }
    pub fn fg(self) -> Option<Color> {
        unpack(self.fg)
    }
    pub fn bg(self) -> Option<Color> {
        unpack(self.bg)
    }

    fn set_fg(&mut self, color: Option<Color>) {
        self.fg = (self.fg & !COLOR_MASK) | pack(color);
    }

    /// Canonical SGR parameters, such as `1;38;5;208`; empty for the default pen.
    pub fn params(self) -> String {
        let mut out = String::new();
        self.write_params(&mut out);
        out
    }

    fn write_params(self, out: &mut String) {
        let start = out.len();
        let separate = |out: &mut String| {
            if out.len() > start {
                out.push(';');
            }
        };
        for (flag, code) in [
            (BOLD, '1'),
            (DIM, '2'),
            (ITALIC, '3'),
            (UNDERLINE, '4'),
            (INVERSE, '7'),
            (STRIKE, '9'),
        ] {
            if self.fg & flag != 0 {
                separate(out);
                out.push(code);
            }
        }
        for (color, base) in [(self.fg(), 30), (self.bg(), 40)] {
            let Some(color) = color else { continue };
            separate(out);
            match color {
                Color::Named(n) if n < 8 => push_number(out, base + n),
                Color::Named(n) => push_number(out, base + 52 + (n & 15)),
                Color::Indexed(n) => {
                    push_number(out, base + 8);
                    out.push_str(";5;");
                    push_number(out, n);
                }
                Color::Rgb(r, g, b) => {
                    push_number(out, base + 8);
                    out.push_str(";2");
                    for channel in [r, g, b] {
                        out.push(';');
                        push_number(out, channel);
                    }
                }
            }
        }
    }

    /// Writes the escape that selects this pen from any other.
    pub(crate) fn write_sgr(self, out: &mut String) {
        if self == Pen::default() {
            out.push_str(RESET);
        } else {
            out.push_str("\x1b[0;");
            self.write_params(out);
            out.push('m');
        }
    }

    /// Applies SGR parameters; an empty list resets.
    pub(crate) fn apply(&mut self, params: &[u64]) {
        if params.is_empty() {
            *self = Pen::default();
        }
        let mut index = 0;
        while let Some(&code) = params.get(index) {
            match code {
                0 => *self = Pen::default(),
                1 => self.fg |= BOLD,
                2 => self.fg |= DIM,
                3 => self.fg |= ITALIC,
                4 => self.fg |= UNDERLINE,
                7 => self.fg |= INVERSE,
                9 => self.fg |= STRIKE,
                22 => self.fg &= !(BOLD | DIM),
                23 => self.fg &= !ITALIC,
                24 => self.fg &= !UNDERLINE,
                27 => self.fg &= !INVERSE,
                29 => self.fg &= !STRIKE,
                30..=37 => self.set_fg(Some(Color::Named((code - 30) as u8))),
                90..=97 => self.set_fg(Some(Color::Named((code - 82) as u8))),
                40..=47 => self.bg = pack(Some(Color::Named((code - 40) as u8))),
                100..=107 => self.bg = pack(Some(Color::Named((code - 92) as u8))),
                39 => self.set_fg(None),
                49 => self.bg = 0,
                38 | 48 | 58 => {
                    let (color, next) = extended_color(params, index);
                    // 58 (underline color) is consumed but not kept: nothing draws it.
                    match color {
                        Some(color) if code == 38 => self.set_fg(Some(color)),
                        Some(color) if code == 48 => self.bg = pack(Some(color)),
                        _ => {}
                    }
                    index = next;
                    continue;
                }
                _ => {}
            }
            index += 1;
        }
    }
}

pub(crate) const RESET: &str = "\x1b[0m";

/// Reads `5;n` or `2;r;g;b` after `index`; returns the color and the next index.
fn extended_color(params: &[u64], index: usize) -> (Option<Color>, usize) {
    let at = |offset: usize| params.get(index + offset).copied();
    match at(1) {
        Some(5) => (
            at(2).and_then(|n| u8::try_from(n).ok()).map(Color::Indexed),
            index + 3,
        ),
        Some(2) => {
            let color = match (at(2), at(3), at(4)) {
                (Some(r), Some(g), Some(b)) => Some(Color::Rgb(r as u8, g as u8, b as u8)),
                _ => None,
            };
            (color, index + 5)
        }
        _ => (None, index + 2),
    }
}

/// A CSI parameter; empty and non-numeric ones count as zero.
pub(crate) fn number(text: &str) -> u64 {
    let mut value: u64 = 0;
    for byte in text.bytes() {
        if !byte.is_ascii_digit() {
            return 0;
        }
        value = value
            .saturating_mul(10)
            .saturating_add(u64::from(byte - b'0'));
    }
    value
}

/// Splits CSI parameters into numbers. Colon color sub-parameters carry an optional color space
/// id that the semicolon form lacks.
pub(crate) fn csi_params(params: &str, out: &mut Vec<u64>) {
    enum Pending {
        Code,
        Mode,
        Values(u8),
    }
    out.clear();
    // After a semicolon-form 38/48/58 the next part is its mode, then that many color values;
    // tracking them keeps a value from being read as a code.
    let mut pending = Pending::Code;
    let mut sub = Vec::new();
    for part in params.split(';') {
        if !part.contains(':') {
            let value = number(part);
            out.push(value);
            pending = match pending {
                Pending::Values(left) if left > 1 => Pending::Values(left - 1),
                Pending::Values(_) => Pending::Code,
                Pending::Mode if value == 5 => Pending::Values(1),
                Pending::Mode if value == 2 => Pending::Values(3),
                Pending::Mode => Pending::Code,
                Pending::Code if matches!(value, 38 | 48 | 58) => Pending::Mode,
                Pending::Code => Pending::Code,
            };
            continue;
        }
        sub.clear();
        sub.extend(part.split(':').map(number));
        let head = sub.first().copied().unwrap_or(0);
        match pending {
            Pending::Values(left) => {
                out.push(head);
                pending = if left > 1 {
                    Pending::Values(left - 1)
                } else {
                    Pending::Code
                };
                continue;
            }
            // xterm also takes the mode's fields after colons (`38;2:255:0:0`).
            Pending::Mode => {
                pending = Pending::Code;
                if head == 2 && sub.len() >= 5 {
                    sub.remove(1);
                }
                let keep = match head {
                    5 => 2,
                    2 => 4,
                    _ => 1,
                };
                out.extend(sub.iter().take(keep));
                continue;
            }
            Pending::Code => {}
        }
        if !matches!(head, 38 | 48 | 58) {
            // Other sub-parameters pick a style variant (`4:3` curly underline); keep only the
            // head, except that `4:0` turns underline off.
            out.push(if head == 4 && sub.get(1) == Some(&0) {
                24
            } else {
                head
            });
            continue;
        }
        if sub.get(1) == Some(&2) && sub.len() >= 6 {
            sub.remove(2);
        }
        // Fields past the mode's length must not leak out as SGR codes of their own.
        let keep = match sub.get(1) {
            Some(5) => 3,
            Some(2) => 5,
            _ => 2,
        };
        out.extend(sub.iter().take(keep));
    }
}
