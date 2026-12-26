//! Which bytes of terminal output are kept as history, and where the parser of a replaying terminal
//! stands.

use std::borrow::Cow;

/// Clients keep this much output, so none of them could replay a longer string or CSI whole.
pub const MAX_CLIENT_BUFFER_BYTES: usize = 512 * 1024;
const MAX_HELD_UNITS: usize = MAX_CLIENT_BUFFER_BYTES;
/// ESC and four intermediates: libghostty ignores every intermediate past the fourth.
const MAX_HELD_ESCAPE_LENGTH: usize = 5;
/// Bound on the unfinished sequence in a snapshot, so it cannot push history out.
const MAX_SNAPSHOT_SEQUENCE_UNITS: usize = 4_096;
/// Leads the held text of a string or CSI that outgrew its limit and stays out of history.
const OVERSIZED: char = '\u{18}';
/// Stands in for the ESC of an oversized sequence, which ended any string history left open.
const ST: &str = "\u{1b}\\";
const ESC: u8 = 0x1b;

/// libghostty-vt's parser states, merged where the same input takes them back to ground. These
/// numbers are on the wire as `historySequenceState`.
pub type State = u32;
pub const GROUND: State = 0;
const ESCAPE: State = 1;
const INTERMEDIATE: State = 2;
const CSI: State = 3;
const DCS: State = 4;
const SOS_PM_APC: State = 5;
const OSC: State = 6;

/// The continuation bytes of a code point's UTF-8 form, which the parser reads one at a time.
fn continuation_bytes(c: char) -> impl Iterator<Item = (u8, u32)> {
    let code = u32::from(c);
    let top: u32 = if code > 0xffff {
        2
    } else if code > 0x7ff {
        1
    } else {
        0
    };
    (0..=top)
        .rev()
        .map(move |remaining| (0x80 | ((code >> (remaining * 6)) & 0x3f) as u8, remaining))
}

fn next_state(state: State, c: char, on_c1_ground: &mut dyn FnMut(u8, u32)) -> State {
    if c == '\u{1b}' {
        return ESCAPE;
    }
    if state == GROUND || c == '\u{18}' || c == '\u{1a}' {
        return GROUND;
    }
    if c.is_ascii() {
        let unit = c as u8;
        return match state {
            ESCAPE => match unit {
                0x00..=0x1f | 0x7f => ESCAPE,
                0x20..=0x2f => INTERMEDIATE,
                b'[' => CSI,
                b']' => OSC,
                b'P' => DCS,
                b'X' | b'^' | b'_' => SOS_PM_APC,
                _ => GROUND,
            },
            INTERMEDIATE if unit >= 0x30 && unit != 0x7f => GROUND,
            CSI if unit >= 0x40 && unit != 0x7f => GROUND,
            OSC if unit == 0x07 => GROUND,
            _ => state,
        };
    }
    if state == OSC {
        return state;
    }
    // Outside ground and OSC a continuation byte in 0x80-0x9F acts as a C1 control: most end the
    // sequence, five start another.
    let mut mode = state;
    for (byte, remaining) in continuation_bytes(c) {
        match byte {
            0xa0.. => {}
            0x9d => return OSC,
            0x90 => mode = DCS,
            0x9b => mode = CSI,
            0x98 | 0x9e.. => mode = SOS_PM_APC,
            _ => {
                on_c1_ground(byte, remaining);
                return GROUND;
            }
        }
    }
    mode
}

/// The parser state after `text`, for a terminal that entered it in `state`.
pub fn state_after(state: State, text: &str) -> State {
    // ESC enters the escape state from every state, so only what follows the last one matters.
    let (mut state, rest) = match text.rfind('\u{1b}') {
        Some(escape) => (ESCAPE, &text[escape + 1..]),
        None => (state, text),
    };
    let bytes = rest.as_bytes();
    let mut index = 0;
    while let Some(&unit) = bytes.get(index) {
        if state == GROUND {
            break;
        }
        if unit < 0x80 {
            if unit == 0x18 || unit == 0x1a {
                state = GROUND;
            } else {
                state = match state {
                    ESCAPE => match unit {
                        0x00..=0x1f | 0x7f => ESCAPE,
                        0x20..=0x2f => INTERMEDIATE,
                        b'[' => CSI,
                        b']' => OSC,
                        b'P' => DCS,
                        b'X' | b'^' | b'_' => SOS_PM_APC,
                        _ => GROUND,
                    },
                    INTERMEDIATE if unit >= 0x30 && unit != 0x7f => GROUND,
                    CSI if unit >= 0x40 && unit != 0x7f => GROUND,
                    OSC if unit == 0x07 => GROUND,
                    _ => state,
                };
            }
            index += 1;
            continue;
        }
        let Some(c) = rest.get(index..).and_then(|s| s.chars().next()) else {
            break;
        };
        state = next_state(state, c, &mut |_, _| {});
        index += c.len_utf8();
    }
    state
}

/// Where in `text` a terminal that entered it in `state` is first back in ground state.
pub fn sequence_end(mut state: State, text: &str) -> usize {
    for (index, c) in text.char_indices() {
        if state == GROUND {
            return index;
        }
        state = next_state(state, c, &mut |_, _| {});
    }
    text.len()
}

struct Continuation {
    state: State,
    end: usize,
    control: String,
    replacements: usize,
}

fn scan_continuation(mut state: State, data: &str, limit: usize) -> Continuation {
    let mut control = None;
    let mut replacements = 0;
    let mut executed = String::new();
    let mut end = 0;
    for c in data[..limit].chars() {
        if state == GROUND {
            break;
        }
        // Inside a CSI 0x00-0x0F are executed as they arrive, so a dropped CSI keeps them.
        if state == CSI && u32::from(c) < 0x10 {
            executed.push(c);
        }
        state = next_state(state, c, &mut |byte, remaining| {
            if matches!(byte, 0x84 | 0x85 | 0x88 | 0x8d) {
                control = Some(char::from(byte - 0x40));
            }
            replacements = remaining as usize;
        });
        end += c.len_utf8();
    }
    if let Some(control) = control {
        executed.push('\u{1b}');
        executed.push(control);
    }
    Continuation {
        state,
        end,
        control: executed,
        replacements,
    }
}

/// The final `max_bytes` of UTF-8 a client retains, starting at a code point boundary and
/// outside any control sequence the cut went through.
pub fn retained_history(history: &str, max_bytes: usize) -> Cow<'_, str> {
    if max_bytes == 0 {
        return Cow::Borrowed("");
    }
    if history.len() <= max_bytes {
        return Cow::Borrowed(history);
    }
    let mut start = history.len() - max_bytes;
    while !history.is_char_boundary(start) {
        start += 1;
    }
    let retained = &history[start..];
    let state = state_after(GROUND, &history[..start]);
    if state == GROUND {
        return Cow::Borrowed(retained);
    }
    let limit = retained.find('\u{1b}').unwrap_or(retained.len());
    let scan = scan_continuation(state, retained, limit);
    let skip_terminator =
        scan.state != GROUND && retained.as_bytes().get(scan.end + 1) == Some(&b'\\');
    let from = if skip_terminator {
        scan.end + 2
    } else {
        scan.end
    };
    let tail = retained.get(from..).unwrap_or("");
    let mut out = scan.control;
    if scan.replacements > 0 {
        let available = max_bytes.saturating_sub(tail.len() + out.len());
        for _ in 0..scan.replacements.min(available / 3) {
            out.push('\u{fffd}');
        }
    }
    out.push_str(tail);
    Cow::Owned(out)
}

/// [`retained_history`], plus the parser state when the cut left an unfinished sequence out.
pub fn retain_snapshot_history(history: &str, max_bytes: usize) -> (Cow<'_, str>, Option<State>) {
    let retained = retained_history(history, max_bytes);
    let Some(start) = history.rfind('\u{1b}') else {
        return (retained, None);
    };
    if retained.contains('\u{1b}') {
        return (retained, None);
    }
    let state = state_after(GROUND, &history[start..]);
    (retained, (state != GROUND).then_some(state))
}

/// An escape sequence still waiting for its end.
#[derive(Debug, Default, Clone)]
pub struct Pending {
    text: String,
    /// Length in UTF-16 code units, the unit of the limits the clients share.
    units: usize,
}

fn units(text: &str) -> usize {
    text.encode_utf16().count()
}

impl Pending {
    fn new(text: String) -> Self {
        let units = units(&text);
        Self { text, units }
    }

    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    #[cfg(test)]
    pub fn held(&self) -> &str {
        &self.text
    }

    /// Controls embedded in an unfinished CSI have already run, so a clear must not repeat them.
    pub fn drop_executed_controls(&mut self) {
        if self.text.starts_with("\u{1b}[") {
            self.text.retain(|c| u32::from(c) > 0x0f);
            self.units = units(&self.text);
        }
    }

    /// Holds `data` when the string already held goes on past it, without scanning it again.
    fn extend_string(&mut self, data: &str) -> bool {
        let head = self.text.as_bytes();
        if head.len() < 2 || head[0] != ESC || !matches!(head[1], b']' | b'P' | b'^' | b'_') {
            return false;
        }
        let added = units(data);
        if self.units + added > MAX_HELD_UNITS {
            return false;
        }
        let is_osc = head[1] == b']';
        // Only the held text's final character, an ESC, can begin an end.
        let ends = match self.text.chars().next_back() {
            Some('\u{1b}') => find_string_end(&format!("\u{1b}{data}"), 0, is_osc).is_some(),
            _ => find_string_end(data, 0, is_osc).is_some(),
        };
        if ends {
            return false;
        }
        self.text.push_str(data);
        self.units += added;
        true
    }

    /// What a client that starts from a snapshot needs, or it prints the rest as text.
    pub fn replay(&self) -> Cow<'_, str> {
        let held = self.text.as_str();
        if let Some(rest) = held.strip_prefix(OVERSIZED) {
            return Cow::Borrowed(rest);
        }
        if self.units <= MAX_SNAPSHOT_SEQUENCE_UNITS {
            return Cow::Borrowed(held);
        }
        let introducer = &held[..2];
        let tail = if held.ends_with('\u{1b}') {
            "\u{1b}"
        } else {
            ""
        };
        if introducer != "\u{1b}[" {
            return Cow::Owned(format!("{introducer}{tail}"));
        }
        // Only intermediates, parameters and executed non-NUL controls affect a CSI's replay.
        let mut body = String::new();
        for c in held[2..held.len() - tail.len()].chars() {
            if matches!(c, '\u{1}'..='\u{f}' | ' '..='?') && !(c == '\r' && body.ends_with('\r')) {
                body.push(c);
            }
        }
        let budget = MAX_SNAPSHOT_SEQUENCE_UNITS - introducer.len() - tail.len();
        if body.len() <= budget {
            return Cow::Owned(format!("{introducer}{body}{tail}"));
        }
        // Controls execute as they arrive, independently of the parameters dispatched at the end.
        let parameters: String = body.chars().filter(|c| matches!(c, ' '..='?')).collect();
        let parameters = if parameters.len() <= budget {
            parameters
        } else {
            String::new()
        };
        let controls: String = body
            .chars()
            .filter(|c| matches!(c, '\u{1}'..='\u{f}'))
            .collect();
        let skip = controls.len().saturating_sub(budget - parameters.len());
        Cow::Owned(format!(
            "{introducer}{parameters}{}{tail}",
            &controls[skip..]
        ))
    }

    /// The history of a snapshot and, when the unfinished sequence is left out of it, the state
    /// the viewer's parser has to be in.
    pub fn snapshot(&self, mut history: String, with_state: bool) -> (String, Option<State>) {
        let oversized = self.text.starts_with(OVERSIZED);
        if !with_state
            || (!oversized
                && (self.units <= MAX_SNAPSHOT_SEQUENCE_UNITS || self.text.starts_with("\u{1b}[")))
        {
            history.push_str(&self.replay());
            return (history, None);
        }
        let state = state_after(GROUND, &self.text[usize::from(oversized)..]);
        // The omitted prefix's ESC may also have ended the preceding string in history.
        if state_after(GROUND, &history) != GROUND {
            history.push_str(ST);
        }
        (history, (state != GROUND).then_some(state))
    }
}

struct C1 {
    /// ESC form of the sequence the code point starts, or "" when it returns to ground.
    next: String,
    /// Its 0x9A byte ran DECID, which replies with device attributes.
    query: bool,
    /// What replays its visible effect from ground.
    safe: String,
}

fn c1_effect(c: char) -> Option<C1> {
    let mut next: Option<String> = None;
    let mut query = false;
    let mut safe = String::new();
    for (byte, _) in continuation_bytes(c) {
        match &mut next {
            Some(next) if next.is_empty() => safe.push('\u{fffd}'),
            Some(next) if next.starts_with("\u{1b}]") => next.push('\u{fffd}'),
            _ => match byte {
                0x9b => next = Some("\u{1b}[".into()),
                0x9d => next = Some("\u{1b}]".into()),
                0x90 => next = Some("\u{1b}P".into()),
                0x98 | 0x9e | 0x9f => next = Some("\u{1b}_".into()),
                ..0xa0 => {
                    next = Some(String::new());
                    query = byte == 0x9a;
                    // Any other C1 control but ST runs as ESC plus the byte less 0x40.
                    safe = if query || byte == 0x9c {
                        String::new()
                    } else {
                        format!("\u{1b}{}", char::from(byte - 0x40))
                    };
                }
                _ => {}
            },
        }
    }
    next.map(|next| C1 { next, query, safe })
}

struct StringEnd {
    end: usize,
    c1: Option<(C1, usize)>,
}

/// BEL ends only OSC; inside DCS, PM and APC it is payload. Non-ASCII stays inside OSC, while a
/// C1 byte in it ends the other strings.
fn find_string_end(input: &str, start: usize, is_osc: bool) -> Option<StringEnd> {
    let bytes = input.as_bytes();
    let mut index = start;
    let plain = |end| Some(StringEnd { end, c1: None });
    while index < bytes.len() {
        let byte = bytes[index];
        if (is_osc && byte == 0x07) || byte == 0x18 || byte == 0x1a {
            return plain(index + 1);
        }
        // An ESC that does not start ST ends the string and begins the next sequence.
        if byte == ESC {
            return match bytes.get(index + 1) {
                None => None,
                Some(b'\\') => plain(index + 2),
                Some(_) => plain(index),
            };
        }
        if byte >= 0x80 && !is_osc {
            let c = input[index..].chars().next()?;
            let end = index + c.len_utf8();
            if let Some(effect) = c1_effect(c) {
                return Some(StringEnd {
                    end,
                    c1: Some((effect, index)),
                });
            }
            index = end;
            continue;
        }
        index += 1;
    }
    None
}

/// Where an escape sequence that is neither CSI nor a string ends.
fn escape_end(bytes: &[u8], start: usize) -> Option<usize> {
    let mut cursor = start;
    while cursor < bytes.len() && (0x20..=0x2f).contains(&bytes[cursor]) {
        cursor += 1;
    }
    match *bytes.get(cursor)? {
        // A second ESC restarts the sequence, so leave it for the next pass.
        ESC => Some(cursor),
        0x30..=0x7e => Some(cursor + 1),
        _ => Some(start + 1),
    }
}

/// Safe SWAR search for ESC (0x1b), working at any byte offset.
fn find_esc(bytes: &[u8], from: usize) -> Option<usize> {
    const LO: u64 = 0x0101_0101_0101_0101;
    const HI: u64 = 0x8080_8080_8080_8080;
    const MASK: u64 = (ESC as u64) * LO;
    let rest = bytes.get(from..)?;
    let (chunks, tail) = rest.as_chunks::<8>();
    let mut offset = 0usize;
    for chunk in chunks {
        let word = u64::from_ne_bytes(*chunk);
        let x = word ^ MASK;
        if x.wrapping_sub(LO) & !x & HI != 0 {
            for (i, &b) in chunk.iter().enumerate() {
                if b == ESC {
                    return Some(from + offset + i);
                }
            }
        }
        offset += 8;
    }
    for (i, &b) in tail.iter().enumerate() {
        if b == ESC {
            return Some(from + offset + i);
        }
    }
    None
}

/// Keeps only the controls a CSI executes while it is being read.
fn executed_controls(text: &str) -> Cow<'_, str> {
    if !text.bytes().any(|b| b <= 0x0f) {
        return Cow::Borrowed("");
    }
    Cow::Owned(text.chars().filter(|&c| u32::from(c) <= 0x0f).collect())
}

fn only(text: &str, allowed: &str) -> bool {
    text.bytes().all(|b| allowed.as_bytes().contains(&b))
}

fn strips_csi(body: &str, final_byte: u8) -> bool {
    match final_byte {
        b'n' => true,
        b'R' => only(body, "0123456789;?"),
        b'c' => only(body, ">=0123456789;?"),
        // DECRQM/DECRPM; the $ guards preserve setters.
        b'p' | b'y' => body
            .strip_suffix('$')
            .is_some_and(|body| only(body, "0123456789;?")),
        // XTVERSION query. DECSCUSR (space-intermediate q) stays.
        b'q' => body
            .strip_prefix('>')
            .is_some_and(|body| only(body, "0123456789;")),
        // Kitty keyboard query or reply. Restore-cursor (bare u) stays.
        b'u' => body.starts_with('?'),
        _ => false,
    }
}

fn strips_dcs(content: &str) -> bool {
    let rest = content.strip_prefix(['0', '1']).unwrap_or(content);
    matches!(rest.as_bytes(), [b'$' | b'+', b'q' | b'r', ..])
}

/// Ghostty reports colours as `rgb:rrrr/gggg/bbbb`; a lone shorter value only sets one.
fn lone_short_rgb_setter(content: &str) -> bool {
    let Some((code, rest)) = content.split_once(';') else {
        return false;
    };
    let Some((prefix, value)) = rest.split_at_checked(4) else {
        return false;
    };
    if code.is_empty()
        || !code.bytes().all(|b| b.is_ascii_digit())
        || !prefix.eq_ignore_ascii_case("rgb:")
    {
        return false;
    }
    let parts: Vec<&str> = value.split('/').collect();
    parts.len() == 3
        && parts.iter().all(|part| {
            (1..=4).contains(&part.len()) && part.bytes().all(|b| b.is_ascii_hexdigit())
        })
        && !parts.iter().all(|part| part.len() == 4)
}

fn strips_osc(content: &str) -> bool {
    ["10;", "11;", "12;"].iter().any(|code| {
        content
            .strip_prefix(code)
            .is_some_and(|rest| rest.starts_with('?') || rest.starts_with("rgb:"))
    }) && !lone_short_rgb_setter(content)
}

/// An OSC 4 whose every colour is "?" reports palette entries and sets none.
fn is_palette_query(content: &str) -> bool {
    let skipped = content.trim_start_matches(|c| u32::from(c) <= 0x1f);
    if !skipped.starts_with('4') || !content.contains('?') {
        return false;
    }
    let joined: String = content.chars().filter(|&c| u32::from(c) > 0x1f).collect();
    let fields: Vec<&str> = joined.split(';').filter(|f| !f.is_empty()).collect();
    let Some((code, pairs)) = fields.split_first() else {
        return false;
    };
    *code == "4"
        && pairs.len() > 1
        && pairs
            .iter()
            .enumerate()
            .all(|(at, f)| at % 2 == 0 || *f == "?")
}

fn strip_terminator(value: &str) -> &str {
    value
        .strip_suffix(ST)
        .or_else(|| value.strip_suffix('\u{7}'))
        .or_else(|| value.strip_suffix('\u{9c}'))
        .unwrap_or(value)
}

fn terminated(span: &str) -> bool {
    span.ends_with(['\u{7}', '\u{18}', '\u{1a}']) || span.ends_with(ST)
}

/// Most output only colours text: a chunk whose every sequence is a whole CSI that history keeps
/// passes through as it came.
fn all_kept(data: &str) -> bool {
    let bytes = data.as_bytes();
    let mut at = 0;
    while let Some(found) = data[at..].find('\u{1b}') {
        let escape = at + found;
        if bytes.get(escape + 1) != Some(&b'[') {
            return false;
        }
        let mut cursor = escape + 2;
        while cursor < bytes.len() && (0x20..=0x3f).contains(&bytes[cursor]) {
            cursor += 1;
        }
        match bytes.get(cursor) {
            Some(b'n' | b'R' | b'c' | b'p' | b'y' | b'q' | b'u') => return false,
            Some(0x40..=0x7e) => at = cursor + 1,
            _ => return false,
        }
    }
    true
}

struct Output<'a> {
    input: &'a str,
    visible: String,
    kept_start: usize,
    modified: bool,
}

impl Output<'_> {
    fn ensure_capacity(&mut self) {
        if self.visible.capacity() == 0 {
            self.visible.reserve(self.input.len());
        }
    }

    fn flush(&mut self, end: usize) {
        if end > self.kept_start {
            self.ensure_capacity();
            self.visible.push_str(&self.input[self.kept_start..end]);
        }
    }

    fn replace(&mut self, start: usize, next: usize, value: &str) {
        self.modified = true;
        self.ensure_capacity();
        self.flush(start);
        self.visible.push_str(value);
        self.kept_start = next;
    }
}

/// Returns the part of `data` that history keeps and updates `pending`. `omitted` collects the
/// complete sequences history leaves out, such as queries.
pub fn sanitize<'d>(
    pending: &mut Pending,
    data: &'d str,
    mut omitted: Option<&mut String>,
) -> Cow<'d, str> {
    if pending.is_empty() && all_kept(data) {
        return Cow::Borrowed(data);
    }
    if pending.extend_string(data) {
        return Cow::Borrowed("");
    }
    let held = std::mem::take(pending).text;
    let resumes_oversized = held.starts_with(OVERSIZED);
    let held = &held[usize::from(resumes_oversized)..];
    let joined;
    let input = if held.is_empty() {
        data
    } else {
        joined = format!("{held}{data}");
        joined.as_str()
    };
    // Only the held text's final character can begin an end split across chunks.
    let scan_start = held.char_indices().next_back().map_or(0, |(at, _)| at);
    let bytes = input.as_bytes();
    let mut out = Output {
        input,
        visible: String::new(),
        kept_start: 0,
        modified: false,
    };
    let mut index = 0;
    // Set when a C1 code point began the sequence at `index`: the ESC form that stands in for it.
    let mut introducer = String::new();

    while index < bytes.len() {
        if introducer.is_empty() && bytes[index] != ESC {
            index = find_esc(bytes, index + 1).unwrap_or(input.len());
            continue;
        }
        // Empty for a sequence the input introduces itself, which starts with ESC at `index`.
        let prefix = std::mem::take(&mut introducer);
        let oversized = resumes_oversized && index == 0;
        let content_start = if prefix.is_empty() { index + 2 } else { index };
        let kind = if prefix.is_empty() {
            bytes.get(index + 1).copied()
        } else {
            prefix.as_bytes().get(1).copied()
        };
        let Some(kind) = kind else {
            out.flush(index);
            *pending = Pending::new(input[index..].to_owned());
            return Cow::Owned(out.visible);
        };

        if kind == b'[' {
            // A held CSI has not ended, so only its last character is scanned again.
            let mut cursor = if index == 0 {
                content_start.max(scan_start)
            } else {
                content_start
            };
            while cursor < bytes.len() {
                let byte = bytes[cursor];
                let cancelled = byte == 0x18 || byte == 0x1a;
                if cancelled || (0x40..=0x7e).contains(&byte) {
                    let strip = oversized
                        || (!cancelled && {
                            let body = &input[content_start..cursor];
                            if body.bytes().all(|b| (b' '..=b'~').contains(&b)) {
                                strips_csi(body, byte)
                            } else {
                                let cleaned: String =
                                    body.chars().filter(|c| matches!(c, ' '..='~')).collect();
                                strips_csi(&cleaned, byte)
                            }
                        });
                    let end = cursor + 1;
                    if !strip {
                        if !prefix.is_empty() {
                            let kept = format!("{prefix}{}", &input[index..end]);
                            out.replace(index, end, &kept);
                        }
                    } else {
                        if !oversized && let Some(omitted) = omitted.as_deref_mut() {
                            // History keeps the executed controls, so the replay copy must not
                            // run them again.
                            omitted.push_str(&prefix);
                            omitted
                                .extend(input[index..end].chars().filter(|&c| u32::from(c) > 0x0f));
                        }
                        let controls = executed_controls(&input[content_start..cursor]);
                        out.replace(index, end, &controls);
                    }
                    index = end;
                    break;
                }
                if byte >= 0x80 {
                    let Some(c) = input[cursor..].chars().next() else {
                        break;
                    };
                    let end = cursor + c.len_utf8();
                    if let Some(c1) = c1_effect(c) {
                        // The CSI ends here undispatched, so it is kept only when the terminal
                        // is back in ground with nothing to answer.
                        if !oversized && c1.next.is_empty() && !c1.query {
                            if !prefix.is_empty() {
                                let kept = format!("{prefix}{}", &input[index..end]);
                                out.replace(index, end, &kept);
                            }
                        } else {
                            let controls = executed_controls(&input[content_start..cursor]);
                            let mut replaced = controls.into_owned();
                            replaced.push_str(&c1.safe);
                            out.replace(index, end, &replaced);
                        }
                        introducer = c1.next;
                        index = end;
                        break;
                    }
                    cursor = end;
                    continue;
                }
                // An ESC abandons the CSI and starts the next sequence, which may be stripped.
                if byte == ESC {
                    let controls = executed_controls(&input[content_start..cursor]);
                    out.replace(index, cursor, &controls);
                    index = cursor;
                    break;
                }
                cursor += 1;
            }
            if cursor >= bytes.len() {
                let unfinished = format!("{prefix}{}", &input[index..]);
                if oversized
                    || (unfinished.len() > MAX_HELD_UNITS && units(&unfinished) > MAX_HELD_UNITS)
                {
                    // The terminal has run these controls already, so history takes them.
                    let st = if oversized { "" } else { ST };
                    let controls = executed_controls(&input[content_start.min(cursor)..cursor]);
                    out.replace(index, input.len(), &format!("{st}{controls}"));
                    *pending = Pending::new(format!("{OVERSIZED}\u{1b}["));
                } else {
                    out.flush(index);
                    *pending = Pending::new(unfinished);
                }
                return Cow::Owned(out.visible);
            }
            continue;
        }

        if matches!(kind, b']' | b'P' | b'^' | b'_') {
            let start = content_start.max(scan_start).min(input.len());
            let Some(StringEnd { end, c1 }) = find_string_end(input, start, kind == b']') else {
                let unfinished = format!("{prefix}{}", &input[index..]);
                if oversized
                    || (unfinished.len() > MAX_HELD_UNITS && units(&unfinished) > MAX_HELD_UNITS)
                {
                    out.replace(index, input.len(), if oversized { "" } else { ST });
                    let tail = if unfinished.ends_with('\u{1b}') {
                        "\u{1b}"
                    } else {
                        ""
                    };
                    let head = &unfinished[..2];
                    *pending = Pending::new(format!("{OVERSIZED}{head}{tail}"));
                } else {
                    out.flush(index);
                    *pending = Pending::new(unfinished);
                }
                return Cow::Owned(out.visible);
            };
            let content_end = c1.as_ref().map_or(end, |(_, at)| *at);
            let raw_owned;
            let raw = if prefix.len() <= 2 {
                input.get(content_start..content_end).unwrap_or("")
            } else {
                raw_owned = format!(
                    "{}{}",
                    prefix.get(2..).unwrap_or(""),
                    input.get(content_start..content_end).unwrap_or("")
                );
                raw_owned.as_str()
            };
            let content = strip_terminator(raw);
            let span = &input[index..end];
            // ST ends what the query's ESC cut short and leaves ground state, as the query does
            // when it has its own terminator. Without one the query stays.
            if !oversized && kind == b']' && is_palette_query(content) && terminated(span) {
                if let Some(omitted) = omitted.as_deref_mut() {
                    omitted.push_str(&prefix);
                    omitted.push_str(span);
                }
                out.replace(index, end, ST);
                index = end;
                continue;
            }
            let strip = oversized
                || (kind == b']' && strips_osc(content))
                || (kind == b'P' && strips_dcs(content));
            match c1 {
                Some((c1, at)) if strip || !c1.next.is_empty() || c1.query => {
                    // ST stands in for a code point that cannot be replayed as it came.
                    let mut closed = if strip {
                        String::new()
                    } else {
                        format!("{prefix}{}\u{9c}", &input[index..at])
                    };
                    closed.push_str(&c1.safe);
                    out.replace(index, end, &closed);
                    introducer = c1.next;
                }
                _ if strip => {
                    // Only dispatched queries: a colour setter would repaint the viewer, and a
                    // string an ESC cut short would leave its parser inside the string.
                    if !oversized
                        && (kind == b'P' || content.contains('?'))
                        && terminated(span)
                        && let Some(omitted) = omitted.as_deref_mut()
                    {
                        omitted.push_str(&prefix);
                        omitted.push_str(span);
                    }
                    out.replace(index, end, "");
                }
                _ => {
                    if !prefix.is_empty() {
                        let kept = format!("{prefix}{span}");
                        out.replace(index, end, &kept);
                    }
                }
            }
            index = end;
            continue;
        }

        let Some(end) = escape_end(bytes, index + 1) else {
            out.flush(index);
            let held_end = input.len().min(index + MAX_HELD_ESCAPE_LENGTH);
            *pending = Pending::new(input[index..held_end].to_owned());
            return Cow::Owned(out.visible);
        };
        // ESC Z (DECID) is the legacy primary device attributes query.
        if kind == b'Z' {
            if let Some(omitted) = omitted.as_deref_mut() {
                omitted.push_str(&input[index..end]);
            }
            out.replace(index, end, "");
        }
        index = end;
    }

    *pending = Pending::new(introducer);
    if !out.modified && held.is_empty() {
        return Cow::Borrowed(data);
    }
    out.flush(input.len());
    Cow::Owned(out.visible)
}
