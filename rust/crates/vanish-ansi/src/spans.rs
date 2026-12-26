//! Formatted output as styled runs, for drawing.

use std::borrow::Cow;

use crate::pen::{Color, Pen, number};

/// Styled runs stop here so that a view's node count stays bounded.
pub const MAX_SPANS: usize = 2_000;

/// A run of text written with one pen. Its text may contain newlines.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Span<'a> {
    pub pen: Pen,
    pub text: Cow<'a, str>,
}

/// Parses semicolon-separated SGR numbers into `stack` without allocating; falls back to
/// `scratch` for more than 16 parameters.
fn parse_sgr_params(params: &str, pen: &mut Pen, scratch: &mut Vec<u64>) {
    let mut stack = [0u64; 16];
    let mut count = 0usize;
    let mut value = 0u64;
    let mut valid = true;
    for byte in params.bytes() {
        match byte {
            b'0'..=b'9' if valid => {
                value = value
                    .saturating_mul(10)
                    .saturating_add(u64::from(byte - b'0'));
            }
            b';' => {
                let stored = if valid { value } else { 0 };
                if let Some(slot) = stack.get_mut(count) {
                    *slot = stored;
                    count += 1;
                    value = 0;
                    valid = true;
                } else {
                    scratch.clear();
                    scratch.extend(params.split(';').map(number));
                    pen.apply(scratch);
                    return;
                }
            }
            _ => valid = false,
        }
    }
    let stored = if valid { value } else { 0 };
    if let Some(slot) = stack.get_mut(count) {
        *slot = stored;
        count += 1;
        pen.apply(&stack[..count]);
    } else {
        scratch.clear();
        scratch.extend(params.split(';').map(number));
        pen.apply(scratch);
    }
}

/// Splits formatted text at its SGR escapes. Past `max_spans` the rest is one plain span.
pub fn spans(text: &str, max_spans: usize) -> Vec<Span<'_>> {
    let mut out = Vec::new();
    let mut pen = Pen::default();
    let mut scratch = Vec::new();
    let mut rest = text;
    while out.len() < max_spans {
        let Some((before, escape)) = rest.split_once("\x1b[") else {
            break;
        };
        let Some((params, after)) = escape.split_once('m') else {
            break;
        };
        if !before.is_empty() {
            out.push(Span {
                pen,
                text: before.into(),
            });
        }
        pen = Pen::default();
        if !params.is_empty() {
            parse_sgr_params(params, &mut pen, &mut scratch);
        }
        rest = after;
    }
    if !rest.is_empty() {
        out.push(if out.len() >= max_spans {
            Span {
                pen: Pen::default(),
                text: plain_text(rest),
            }
        } else {
            Span {
                pen,
                text: rest.into(),
            }
        });
    }
    out
}

/// Removes colors and the cursor, erase and mode controls a saved transcript cannot replay, plus
/// charset designations (`tput sgr0` emits `ESC ( B`) and cursor save/restore and keypad modes.
pub fn plain_text(text: &str) -> Cow<'_, str> {
    if !text.contains('\x1b') {
        return Cow::Borrowed(text);
    }
    let mut out = String::with_capacity(text.len());
    let mut parts = text.split('\x1b');
    out.push_str(parts.next().unwrap_or(""));
    for part in parts {
        match after_escape(part) {
            Some(rest) => out.push_str(rest),
            None => {
                out.push('\x1b');
                out.push_str(part);
            }
        }
    }
    Cow::Owned(out)
}

/// What follows the sequence at the start of `text`, if it is one [`plain_text`] removes.
fn after_escape(text: &str) -> Option<&str> {
    let intermediate = |c: char| (' '..='/').contains(&c);
    if let Some(body) = text.strip_prefix('[') {
        body.trim_start_matches(|c| ('0'..='?').contains(&c))
            .trim_start_matches(intermediate)
            .strip_prefix(|c| ('@'..='~').contains(&c))
    } else if text.starts_with(intermediate) {
        text.trim_start_matches(intermediate)
            .strip_prefix(|c| ('0'..='~').contains(&c))
    } else {
        text.strip_prefix(['7', '8', '=', '>'])
    }
}

/// The terminal's 16 colors as RGB.
pub type Palette = [[u8; 3]; 16];

const fn rgb(value: u32) -> [u8; 3] {
    let [_, r, g, b] = value.to_be_bytes();
    [r, g, b]
}

const fn palette(values: [u32; 16]) -> Palette {
    let mut out = [[0; 3]; 16];
    let mut i = 0;
    while i < 16 {
        out[i] = rgb(values[i]);
        i += 1;
    }
    out
}

pub const DARK_PALETTE: Palette = palette([
    0x3b4048, 0xf47067, 0x57ab5a, 0xc69026, 0x539bf5, 0xb083f0, 0x39c5cf, 0xadbac7, 0x768390,
    0xff938a, 0x6bc46d, 0xdaaa3f, 0x6cb6ff, 0xdcbdfb, 0x56d4dd, 0xcdd9e5,
]);

/// A pen resolved against a palette; `None` colors are the view's own.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Style {
    pub color: Option<[u8; 3]>,
    pub background: Option<[u8; 3]>,
    pub bold: bool,
    /// Drawn at 0.65 opacity.
    pub dim: bool,
    pub italic: bool,
    pub underline: bool,
    pub strike: bool,
}

fn resolve(color: Color, palette: &Palette) -> [u8; 3] {
    let named = |n: u8| palette.get(usize::from(n)).copied().unwrap_or_default();
    match color {
        Color::Named(n) => named(n),
        Color::Indexed(n) if n < 16 => named(n),
        Color::Indexed(n) if n >= 232 => [8 + (n - 232) * 10; 3],
        Color::Indexed(n) => {
            let cube = n - 16;
            [cube / 36, cube / 6 % 6, cube % 6].map(|v| if v == 0 { 0 } else { 55 + v * 40 })
        }
        Color::Rgb(r, g, b) => [r, g, b],
    }
}

fn luminance(color: [u8; 3]) -> f64 {
    let [r, g, b] = color.map(|value| {
        let scaled = f64::from(value) / 255.0;
        if scaled <= 0.03928 {
            scaled / 12.92
        } else {
            ((scaled + 0.055) / 1.055).powf(2.4)
        }
    });
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

fn contrast(a: [u8; 3], b: [u8; 3]) -> f64 {
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

impl Pen {
    /// The colors and attributes to draw with.
    pub fn style(self, palette: &Palette) -> Style {
        let mut color = self.fg().map(|c| resolve(c, palette));
        let mut background = self.bg().map(|c| resolve(c, palette));
        if self.inverse() {
            let [_, _, _, _, _, _, _, white, ..] = *palette;
            (color, background) = (background, Some(color.unwrap_or(white)));
        }
        // Badges like "PASS" on green assume a terminal's own palette; keep their text readable.
        if let Some(behind) = background
            && color.is_none_or(|front| contrast(front, behind) < 3.0)
        {
            color = Some(if luminance(behind) > 0.3 {
                rgb(0x1f2328)
            } else {
                rgb(0xffffff)
            });
        }
        Style {
            color,
            background,
            bold: self.bold(),
            dim: self.dim(),
            italic: self.italic(),
            underline: self.underline(),
            strike: self.strike(),
        }
    }
}
