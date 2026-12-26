//! Cutting a text down to its last UTF-16 units.

use crate::pen::RESET;
use crate::width::{is_detached, utf16_len};

/// The characters before `end`, nearest first, skipping SGR escapes.
fn before(text: &str, mut end: usize) -> impl Iterator<Item = char> {
    std::iter::from_fn(move || {
        loop {
            let head = text.get(..end)?;
            if let Some(params) = head.strip_suffix('m') {
                let open = params
                    .trim_end_matches(|c: char| c.is_ascii_digit() || c == ';' || c == ':')
                    .strip_suffix("\x1b[");
                if let Some(open) = open {
                    end = open.len();
                    continue;
                }
            }
            let ch = head.chars().next_back()?;
            end -= ch.len_utf8();
            return Some(ch);
        }
    })
}

/// The pen escape in force at `index` and where a cut there may safely start.
fn style_at(text: &str, index: usize) -> (usize, &str) {
    let mut cursor = text
        .get(..index)
        .and_then(|head| head.rfind('\n'))
        .map_or(0, |newline| newline + 1);
    let mut prefix = "";
    while cursor < index {
        let Some(found) = text.get(cursor..).and_then(|s| s.find("\x1b[")) else {
            break;
        };
        let found = found + cursor;
        if found >= index {
            break;
        }
        let Some(end) = text.get(found..).and_then(|s| s.find('m')) else {
            break;
        };
        let end = end + found;
        let sequence = text.get(found..=end).unwrap_or("");
        if end >= index {
            return (end + 1, sequence);
        }
        prefix = sequence;
        cursor = end + 1;
    }
    (index, if prefix == RESET { "" } else { prefix })
}

/// Where `text` starts once its first `drop` units are gone, preferring a fresh line within a tail
/// of `max`, the escape that must precede it, and the UTF-16 units dropped.
pub(crate) fn cut(text: &str, drop: usize, max: usize) -> (&str, usize, usize) {
    // Bytes are units over ASCII, which most output is.
    let ascii = text.as_bytes().get(..drop).is_some_and(<[u8]>::is_ascii);
    let (mut start, mut passed) = if ascii { (drop, drop) } else { (0, 0) };
    for ch in text.get(start..).unwrap_or("").chars() {
        if passed >= drop {
            break;
        }
        passed += ch.len_utf16();
        start += ch.len_utf8();
    }
    // A cut inside a surrogate pair drops the whole character.
    let straddles = passed > drop;
    let head = text.get(..start).unwrap_or("");
    if !straddles && head.ends_with('\n') {
        return ("", start, passed);
    }
    let rest = text.get(start..).unwrap_or("");
    // Drop the partial first line unless that would discard most of the tail.
    if let Some(newline) = rest.find('\n') {
        let skipped = utf16_len(rest.get(..newline).unwrap_or(""));
        let distance = passed - drop + skipped;
        if distance.saturating_mul(4) < max {
            return ("", start + newline + 1, passed + skipped + 1);
        }
    }
    // Cutting inside a line: never split an escape, keep the color in force, and skip detached
    // marks and modifiers.
    let orig_start = start;
    let (mut start, mut prefix) = style_at(text, start);
    if start != orig_start {
        passed += utf16_len(text.get(orig_start..start).unwrap_or(""));
    }
    while let Some(rest) = text.get(start..).filter(|rest| !rest.is_empty()) {
        if rest.starts_with("\x1b[") {
            let Some(end) = rest.find('m') else { break };
            let sequence = rest.get(..=end).unwrap_or("");
            prefix = if sequence == RESET { "" } else { sequence };
            passed += if sequence.is_ascii() {
                sequence.len()
            } else {
                utf16_len(sequence)
            };
            start += end + 1;
            continue;
        }
        let Some(ch) = rest.chars().next() else { break };
        if !is_detached(ch, before(text, start)) {
            break;
        }
        passed += ch.len_utf16();
        start += ch.len_utf8();
    }
    (if start < text.len() { prefix } else { "" }, start, passed)
}

/// Scrolled-out lines, each ending in a newline. A cut moves `start` instead of copying, so that
/// appends to a full scrollback stay cheap.
#[derive(Clone, Debug, Default)]
pub(crate) struct Settled {
    buffer: String,
    start: usize,
    units: usize,
}

impl Settled {
    pub(crate) fn as_str(&self) -> &str {
        self.buffer.get(self.start..).unwrap_or("")
    }

    pub(crate) fn units(&self) -> usize {
        self.units
    }

    pub(crate) fn clear(&mut self) {
        *self = Settled::default();
    }

    /// Appends one line; `write` adds its text without the newline and returns its UTF-16 units.
    pub(crate) fn push_line(&mut self, write: impl FnOnce(&mut String) -> usize) {
        self.units += write(&mut self.buffer) + 1;
        self.buffer.push('\n');
    }

    /// Appends already-newline-terminated lines with their known UTF-16 length.
    pub(crate) fn push_raw(&mut self, text: &str, units: usize) {
        self.buffer.push_str(text);
        self.units += units;
    }

    /// Keeps the last `max` units; true when something was dropped.
    pub(crate) fn cut(&mut self, max: usize) -> bool {
        if self.units <= max {
            return false;
        }
        let (prefix, from, dropped_units) = cut(self.as_str(), self.units - max, max);
        let prefix_len = prefix.len();
        let mut prefix_buf = [0u8; 64];
        let prefix_overflow = if prefix_len <= prefix_buf.len() {
            prefix_buf[..prefix_len].copy_from_slice(prefix.as_bytes());
            None
        } else {
            Some(prefix.to_owned())
        };
        let from = self.start + from;
        self.units -= dropped_units;
        self.start = from;
        if prefix_len > 0 {
            // Written over dropped text, so that nothing kept has to move. The padding up to a
            // character boundary stays before `start`.
            let mut at = from.saturating_sub(prefix_len);
            while !self.buffer.is_char_boundary(at) {
                at -= 1;
            }
            let padding = (from - at).saturating_sub(prefix_len);
            let total_fill = padding + prefix_len;
            if let Some(owned) = prefix_overflow {
                let fill = " ".repeat(padding) + &owned;
                self.buffer.replace_range(at..from, &fill);
            } else if total_fill <= 64 {
                let mut fill_buf = [b' '; 64];
                fill_buf[padding..total_fill].copy_from_slice(&prefix_buf[..prefix_len]);
                if let Ok(fill) = std::str::from_utf8(&fill_buf[..total_fill]) {
                    self.buffer.replace_range(at..from, fill);
                }
            } else {
                let mut fill = String::with_capacity(total_fill);
                fill.extend(std::iter::repeat_n(' ', padding));
                if let Ok(p) = std::str::from_utf8(&prefix_buf[..prefix_len]) {
                    fill.push_str(p);
                }
                self.buffer.replace_range(at..from, &fill);
            }
            self.start = at + padding;
            // Escapes are ASCII: their bytes are their units.
            self.units += prefix_len;
        }
        if self.start > 4096 && self.start > self.buffer.len() / 2 {
            self.buffer.drain(..self.start);
            self.start = 0;
            if self.buffer.capacity() > 4 * self.buffer.len() + 4096 {
                self.buffer.shrink_to(2 * self.buffer.len());
            }
        }
        true
    }
}
