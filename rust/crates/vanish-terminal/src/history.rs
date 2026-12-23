//! The scrollback a terminal keeps: bounded by lines and bytes, never starting inside a control
//! sequence, saved to one file per terminal.

use std::collections::VecDeque;
use std::fs;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::Path;

use crate::sanitize::{self, GROUND, State};
use crate::utf8::Utf8Decoder;

const MAX_CHUNK_BYTES: usize = 16 * 1024;

#[derive(Debug)]
struct Chunk {
    text: String,
    /// Bytes at the front that have been trimmed away.
    start: usize,
    line_breaks: usize,
}

impl Chunk {
    fn live(&self) -> &str {
        &self.text[self.start..]
    }
}

/// Where the file on disk stands, to append only what is new.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PersistCursor {
    generation: u64,
    offset: u64,
    file_bytes: u64,
}

#[derive(Debug)]
pub struct PersistUpdate {
    pub data: String,
    pub append: bool,
    pub cursor: PersistCursor,
}

fn line_breaks(text: &str) -> usize {
    text.bytes().filter(|&b| b == b'\n').count()
}

#[derive(Debug)]
pub struct History {
    max_lines: usize,
    max_bytes: usize,
    chunks: VecDeque<Chunk>,
    bytes: usize,
    line_breaks: usize,
    /// The parser state at the first retained byte, which is where a replay starts.
    state: State,
    generation: u64,
    appended: u64,
}

impl History {
    pub fn new(max_lines: usize, max_bytes: usize, initial: &str) -> Self {
        let mut history = Self {
            max_lines,
            max_bytes,
            chunks: VecDeque::new(),
            bytes: 0,
            line_breaks: 0,
            state: GROUND,
            generation: 0,
            appended: 0,
        };
        history.append(initial);
        history
    }

    pub fn len(&self) -> usize {
        self.bytes
    }

    pub fn append(&mut self, data: &str) {
        self.appended += data.len() as u64;
        let mut rest = data;
        while !rest.is_empty() {
            let mut end = rest.len().min(MAX_CHUNK_BYTES);
            while !rest.is_char_boundary(end) {
                end -= 1;
            }
            let (piece, after) = rest.split_at(end);
            self.push(piece);
            self.trim();
            rest = after;
        }
    }

    fn push(&mut self, piece: &str) {
        let breaks = line_breaks(piece);
        match self.chunks.back_mut() {
            Some(last) if last.text.len() + piece.len() <= MAX_CHUNK_BYTES => {
                last.text.push_str(piece);
                last.line_breaks += breaks;
            }
            _ => {
                let mut text = String::with_capacity(MAX_CHUNK_BYTES);
                text.push_str(piece);
                self.chunks.push_back(Chunk {
                    text,
                    start: 0,
                    line_breaks: breaks,
                });
            }
        }
        self.bytes += piece.len();
        self.line_breaks += breaks;
    }

    /// Drops `count` bytes from the first chunk.
    fn trim_front(&mut self, count: usize) {
        let Some(first) = self.chunks.front_mut() else {
            return;
        };
        let dropped = &first.text[first.start..first.start + count];
        let breaks = line_breaks(dropped);
        self.state = sanitize::state_after(self.state, dropped);
        self.bytes -= count;
        self.line_breaks -= breaks;
        first.line_breaks -= breaks;
        first.start += count;
        if first.start == first.text.len() {
            self.chunks.pop_front();
        }
    }

    fn trim(&mut self) {
        let trailing_newline = self.chunks.back().is_some_and(|c| c.live().ends_with('\n'));
        let lines = self.line_breaks + usize::from(!trailing_newline);
        let mut to_drop = lines.saturating_sub(self.max_lines);
        while to_drop > 0 {
            let Some(first) = self.chunks.front() else {
                break;
            };
            if first.line_breaks < to_drop {
                to_drop -= first.line_breaks;
                let count = first.live().len();
                self.trim_front(count);
                continue;
            }
            let offset = first
                .live()
                .match_indices('\n')
                .nth(to_drop - 1)
                .map_or(first.live().len(), |(at, _)| at + 1);
            self.trim_front(offset);
            to_drop = 0;
        }
        while self.bytes > self.max_bytes {
            let excess = self.bytes - self.max_bytes;
            let Some(first) = self.chunks.front() else {
                break;
            };
            let live = first.live();
            let mut count = excess.min(live.len());
            while !live.is_char_boundary(count) {
                count += 1;
            }
            self.trim_front(count);
        }
        // A cut inside a control sequence would replay the rest of it as text.
        while self.state != GROUND {
            let Some(first) = self.chunks.front() else {
                break;
            };
            let count = sanitize::sequence_end(self.state, first.live());
            self.trim_front(count);
        }
    }

    pub fn clear(&mut self) {
        self.generation += 1;
        self.appended = 0;
        self.chunks = VecDeque::new();
        self.bytes = 0;
        self.line_breaks = 0;
        self.state = GROUND;
    }

    pub fn value(&self) -> String {
        let mut value = String::with_capacity(self.bytes);
        for chunk in &self.chunks {
            value.push_str(chunk.live());
        }
        value
    }

    /// The last `count` bytes, when they are all still retained.
    fn suffix(&self, count: usize) -> Option<String> {
        if count > self.bytes {
            return None;
        }
        let mut skip = self.bytes - count;
        let mut out = String::with_capacity(count);
        for chunk in &self.chunks {
            let live = chunk.live();
            if skip >= live.len() {
                skip -= live.len();
                continue;
            }
            out.push_str(live.get(skip..)?);
            skip = 0;
        }
        Some(out)
    }

    /// What to write to bring the file up to date. The file may grow to twice the limit before
    /// it is compacted, so that small updates do not rewrite it.
    pub fn persist_update(&self, previous: Option<PersistCursor>) -> PersistUpdate {
        let appended = previous
            .filter(|p| p.generation == self.generation)
            .and_then(|p| {
                let data = usize::try_from(self.appended - p.offset)
                    .ok()
                    .and_then(|count| self.suffix(count))?;
                (p.file_bytes + data.len() as u64 <= self.max_bytes as u64 * 2)
                    .then_some((p.file_bytes, data))
            });
        let (append, before, data) = match appended {
            Some((before, data)) => (true, before, data),
            None => (false, 0, self.value()),
        };
        let cursor = PersistCursor {
            generation: self.generation,
            offset: self.appended,
            file_bytes: before + data.len() as u64,
        };
        PersistUpdate {
            data,
            append,
            cursor,
        }
    }
}

/// Pop beyond Ghostty's eight-entry Kitty stacks on both screens before clearing flags. A 1049
/// round trip preserves the main cursor, text and scrollback.
const INHERITED_INPUT_RESET: &str = concat!(
    "\u{1b}[?1049h\u{1b}[<100u\u{1b}[=0;1u\u{1b}[?1049l",
    "\u{1b}[?1;9;66;67;1000;1002;1003;1004;1005;1006;1015;2004l",
    "\u{1b}[?25;1035;1036h\u{1b}[<100u\u{1b}[=0;1u\u{1b}[>4m"
);

/// The alternate-screen mode the history leaves the terminal in.
fn alternate_screen(history: &str) -> Option<u32> {
    let bytes = history.as_bytes();
    let mut screen = None;
    for (at, _) in history.match_indices('\u{1b}') {
        match bytes.get(at + 1) {
            Some(b'c') => screen = None,
            Some(b'[') if bytes.get(at + 2) == Some(&b'?') => {
                let mut end = at + 3;
                while end < bytes.len() && (bytes[end].is_ascii_digit() || bytes[end] == b';') {
                    end += 1;
                }
                let set = bytes.get(end);
                if end == at + 3 || !matches!(set, Some(b'h' | b'l')) {
                    continue;
                }
                for mode in history[at + 3..end].split(';') {
                    let Ok(mode) = mode.parse::<u32>() else {
                        continue;
                    };
                    if matches!(mode, 47 | 1047 | 1049) {
                        screen = (set == Some(&b'h')).then(|| screen.unwrap_or(mode));
                    }
                }
            }
            _ => {}
        }
    }
    screen
}

/// History of a previous shell, made safe to show under a new one: the input modes it left on
/// are switched off.
pub fn neutralize_inherited(history: &str, max_lines: usize, max_bytes: usize) -> String {
    let escapes = history.contains('\u{1b}');
    // Reserve the longest reset, so that neither side can trim away the entry to the alternate
    // screen after we have chosen how to leave it.
    let reserved = if escapes {
        INHERITED_INPUT_RESET.len() + "\u{1b}7\u{1b}[?1049l".len()
    } else {
        0
    };
    // The suffix occupies the empty line after a trailing newline, too.
    let lines = if escapes && history.ends_with('\n') {
        max_lines.saturating_sub(1)
    } else {
        max_lines
    };
    let mut history = History::new(lines, max_bytes.saturating_sub(reserved), history).value();
    if !history.contains('\u{1b}') {
        return history;
    }
    // A client may trim away the entry, leaving us on main: save its cursor before leaving.
    if let Some(mode) = alternate_screen(&history) {
        history.push_str(&format!("\u{1b}7\u{1b}[?{mode}l"));
    }
    history.push_str(INHERITED_INPUT_RESET);
    history
}

/// The last `limit` bytes of a history file, starting outside any sequence, and whether the
/// file was longer.
fn read_tail(path: &Path, limit: u64) -> io::Result<(String, bool)> {
    let mut file = fs::File::open(path)?;
    let size = file.metadata()?.len();
    let offset = size.saturating_sub(limit);
    // The tail can start inside a control sequence; only the bytes before it say which.
    let mut decoder = Utf8Decoder::default();
    let mut state = GROUND;
    let mut remaining = offset;
    let mut buffer = vec![0; usize::try_from(offset.min(64 * 1024)).unwrap_or(64 * 1024)];
    while remaining > 0 {
        let want = buffer
            .len()
            .min(usize::try_from(remaining).unwrap_or(usize::MAX));
        let read = file.read(&mut buffer[..want])?;
        if read == 0 {
            break;
        }
        remaining -= read as u64;
        state = sanitize::state_after(state, &decoder.decode(&buffer[..read]));
    }
    file.seek(SeekFrom::Start(offset))?;
    let mut bytes = Vec::new();
    file.take(limit).read_to_end(&mut bytes)?;
    let mut start = 0;
    if offset > 0 {
        while start < bytes.len() && bytes[start] & 0xc0 == 0x80 {
            start += 1;
        }
    }
    state = sanitize::state_after(state, &decoder.decode(&bytes[..start]));
    let mut history = String::from_utf8_lossy(&bytes[start..]).into_owned();
    history.drain(..sanitize::sequence_end(state, &history));
    Ok((history, offset > 0))
}

/// Reads a history file into memory, compacting one that has outgrown the limits. A missing
/// file is an empty history.
pub(crate) fn load(path: &Path, max_lines: usize, max_bytes: usize) -> io::Result<History> {
    let (raw, truncated) = match read_tail(path, max_bytes as u64) {
        Ok(read) => read,
        Err(error) if error.kind() == io::ErrorKind::NotFound => (String::new(), false),
        Err(error) => return Err(error),
    };
    let history = History::new(max_lines, max_bytes, &raw);
    if (truncated || history.len() != raw.len())
        && let Err(error) = replace(path, &history.value())
    {
        tracing::warn!(%error, path = %path.display(), "failed to compact terminal history");
    }
    Ok(history)
}

fn replace(path: &Path, data: &str) -> io::Result<()> {
    let temporary = path.with_extension("tmp");
    fs::write(&temporary, data)?;
    fs::rename(&temporary, path).inspect_err(|_| {
        let _ = fs::remove_file(&temporary);
    })
}

pub(crate) fn write(path: &Path, update: &PersistUpdate) -> io::Result<()> {
    if update.append {
        fs::OpenOptions::new()
            .append(true)
            .create(true)
            .open(path)?
            .write_all(update.data.as_bytes())
    } else {
        fs::write(path, &update.data)
    }
}
