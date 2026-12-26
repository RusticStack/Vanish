//! Finding transcripts and reading them: line by line, only the bytes added since the last
//! read, and `.jsonl.zst` archives whole.

use std::collections::HashSet;
use std::ffi::OsString;
use std::fs::File;
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use memchr::memmem::Finder;
use ruzstd::decoding::StreamingDecoder;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::records::{Record, Strings};
use crate::{claude, codex};

const GUARD_LENGTH: u64 = 64;
const LONG_LINE_BYTES: u64 = 8 * 1024 * 1024;
const READ_BYTES: usize = 256 * 1024;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub(crate) enum Format {
    #[default]
    Claude,
    Codex,
}

static CLAUDE_MARKERS: LazyLock<Vec<Finder<'static>>> =
    LazyLock::new(|| claude::MARKERS.iter().map(Finder::new).collect());
static CODEX_MARKERS: LazyLock<Vec<Finder<'static>>> =
    LazyLock::new(|| codex::MARKERS.iter().map(Finder::new).collect());

/// One line. A very long one is decoded as it is read, so tool output never fills memory.
pub(crate) enum Line<'a> {
    Whole(&'a [u8]),
    Long(&'a mut dyn Read),
}

impl Line<'_> {
    /// `None` for a line that is not the JSON a record needs; agents write logs while they
    /// run, so a broken line is normal and skipped.
    pub fn decode<T: DeserializeOwned>(self) -> Option<T> {
        match self {
            Line::Whole(bytes) => serde_json::from_slice(bytes).ok().or_else(|| {
                if std::str::from_utf8(bytes).is_ok() {
                    return None;
                }
                serde_json::from_str(&String::from_utf8_lossy(bytes)).ok()
            }),
            Line::Long(reader) => serde_json::from_reader(BufReader::new(reader)).ok(),
        }
    }
}

/// Reads up to and including the next newline.
struct UntilNewline<'a, R: BufRead> {
    inner: &'a mut R,
    consumed: u64,
    terminated: bool,
    failed: Option<io::Error>,
}

impl<R: BufRead> Read for UntilNewline<'_, R> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if self.terminated {
            return Ok(0);
        }
        let available = match self.inner.fill_buf() {
            Ok(available) => available,
            Err(error) => {
                let kind = error.kind();
                self.failed = Some(error);
                return Err(kind.into());
            }
        };
        let take = available.len().min(out.len());
        let newline = memchr::memchr(b'\n', &available[..take]);
        let copied = newline.unwrap_or(take);
        out[..copied].copy_from_slice(&available[..copied]);
        let used = copied + usize::from(newline.is_some());
        self.inner.consume(used);
        self.consumed += used as u64;
        self.terminated = newline.is_some();
        Ok(copied)
    }
}

/// Where the next read of a grown file starts, and what proves it is the same file.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct Position {
    file_id: String,
    offset: u64,
    guard_length: u8,
    guard_hash: u32,
}

#[derive(Debug)]
pub(crate) struct Parsed {
    /// From complete lines. When `resumed`, only the ones after the previous read.
    pub records: Vec<Record>,
    /// From an unterminated last line, which the next read parses again.
    pub tail: Vec<Record>,
    pub strings: Strings,
    pub malformed: Vec<i64>,
    pub position: Position,
    /// The Codex state after the last complete line.
    pub state: codex::State,
    pub resumed: bool,
}

/// What an earlier read of a file left behind.
pub(crate) struct Previous<'a> {
    pub position: &'a Position,
    pub state: &'a codex::State,
    pub strings: &'a Strings,
}

struct Parser {
    format: Format,
    state: codex::State,
    strings: Strings,
}

impl Parser {
    fn line(&mut self, line: Line<'_>, out: &mut Vec<Record>) {
        if let Line::Whole(bytes) = &line {
            let markers = match self.format {
                Format::Claude => &CLAUDE_MARKERS,
                Format::Codex => &CODEX_MARKERS,
            };
            if !markers.iter().any(|marker| marker.find(bytes).is_some()) {
                return;
            }
        }
        match self.format {
            Format::Claude => claude::parse(line, &mut self.strings, out),
            Format::Codex => self.state.parse(line, &mut self.strings, out),
        }
    }

    /// Returns the bytes of complete lines, and the records of an unterminated last one.
    fn run(
        &mut self,
        mut reader: impl BufRead,
        records: &mut Vec<Record>,
    ) -> io::Result<(u64, Vec<Record>, codex::State)> {
        let mut committed = 0;
        let mut tail = Vec::new();
        let mut buffer = Vec::new();
        loop {
            buffer.clear();
            let read = (&mut reader)
                .take(LONG_LINE_BYTES)
                .read_until(b'\n', &mut buffer)?;
            if read == 0 {
                break;
            }
            if buffer.last() == Some(&b'\n') {
                self.line(Line::Whole(&buffer[..read - 1]), records);
                committed += read as u64;
                continue;
            }
            let before = self.state.clone();
            if (read as u64) < LONG_LINE_BYTES {
                self.line(Line::Whole(&buffer), &mut tail);
            } else {
                let mut rest = UntilNewline {
                    inner: &mut reader,
                    consumed: 0,
                    terminated: false,
                    failed: None,
                };
                let mut long = Vec::new();
                self.line(
                    Line::Long(&mut buffer.as_slice().chain(&mut rest)),
                    &mut long,
                );
                io::copy(&mut rest, &mut io::sink())?;
                if let Some(error) = rest.failed {
                    return Err(error);
                }
                if rest.terminated {
                    records.append(&mut long);
                    committed += read as u64 + rest.consumed;
                    continue;
                }
                tail = long;
            }
            let after = std::mem::replace(&mut self.state, before);
            return Ok((committed, tail, after));
        }
        Ok((committed, tail, self.state.clone()))
    }
}

fn file_id(path: &Path) -> io::Result<String> {
    Ok(format!("{:?}", file_id::get_file_id(path)?))
}

fn fnv1a(bytes: &[u8]) -> u32 {
    bytes.iter().fold(0x811c_9dc5, |hash, byte| {
        (hash ^ u32::from(*byte)).wrapping_mul(0x0100_0193)
    })
}

fn guard(file: &mut File, offset: u64, length: u64) -> io::Result<u32> {
    let mut window = vec![0; length as usize];
    file.seek(SeekFrom::Start(offset - length))?;
    file.read_exact(&mut window)?;
    Ok(fnv1a(&window))
}

pub(crate) fn is_archive(path: &Path) -> bool {
    path.to_string_lossy().ends_with(".jsonl.zst")
}

/// Reads `path`, from where `previous` stopped when the file still starts the same.
///
/// A failure is not an empty transcript: the caller keeps what it had and tries again.
pub(crate) fn read(
    path: &Path,
    format: Format,
    previous: Option<Previous<'_>>,
) -> io::Result<Parsed> {
    let archive = is_archive(path);
    let mut file = File::open(path)?;
    let id = file_id(path)?;
    let resume = previous.filter(|previous| {
        let position = previous.position;
        !archive
            && position.file_id == id
            && position.offset > 0
            && (1..=GUARD_LENGTH).contains(&u64::from(position.guard_length))
            && guard(&mut file, position.offset, u64::from(position.guard_length))
                .is_ok_and(|hash| hash == position.guard_hash)
    });
    let resumed = resume.is_some();
    let (start, state, strings) = match resume {
        Some(previous) => (
            previous.position.offset,
            previous.state.clone(),
            previous.strings.clone(),
        ),
        None => (0, codex::State::default(), crate::records::strings()),
    };
    let mut parser = Parser {
        format,
        state,
        strings,
    };
    let mut records = Vec::new();
    file.seek(SeekFrom::Start(start))?;
    let (committed, tail, tail_state, guard_hash) = if archive {
        let frames = frames(&mut file)?;
        let reader = Frames {
            file,
            frames: frames.into_iter(),
            current: None,
        };
        let (committed, tail, tail_state) =
            parser.run(BufReader::with_capacity(READ_BYTES, reader), &mut records)?;
        (committed, tail, tail_state, 0)
    } else {
        let (committed, tail, tail_state) = parser.run(
            BufReader::with_capacity(READ_BYTES, &mut file),
            &mut records,
        )?;
        let offset = start + committed;
        let guard_length = offset.min(GUARD_LENGTH);
        let guard_hash = if guard_length > 0 {
            guard(&mut file, offset, guard_length)?
        } else {
            0
        };
        (committed, tail, tail_state, guard_hash)
    };
    let offset = if archive { 0 } else { start + committed };
    let guard_length = offset.min(GUARD_LENGTH);
    Ok(Parsed {
        records,
        tail,
        malformed: tail_state.malformed.clone(),
        strings: parser.strings,
        state: parser.state,
        position: Position {
            file_id: id,
            offset,
            guard_length: guard_length as u8,
            guard_hash,
        },
        resumed,
    })
}

/// Where each data frame of an archive starts and how long it is (RFC 8878). Fails unless
/// the file is a whole number of frames, which the decoder alone does not check.
fn frames(file: &mut File) -> io::Result<Vec<(u64, u64)>> {
    const FRAME: u32 = 0xfd2f_b528;
    const SKIPPABLE: u32 = 0x184d_2a50;
    fn bad(what: &str) -> io::Error {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("{what} Zstandard archive"),
        )
    }
    fn bytes<const N: usize>(file: &mut File, at: u64) -> io::Result<[u8; N]> {
        let mut out = [0; N];
        file.seek(SeekFrom::Start(at))?;
        file.read_exact(&mut out)?;
        Ok(out)
    }
    let size = file.metadata()?.len();
    if size == 0 {
        return Err(bad("empty"));
    }
    let mut frames = Vec::new();
    let mut at = 0;
    while at < size {
        let start = at;
        let magic = u32::from_le_bytes(bytes(file, at)?);
        if magic & 0xffff_fff0 == SKIPPABLE {
            at += 8 + u64::from(u32::from_le_bytes(bytes(file, at + 4)?));
        } else if magic == FRAME {
            let [descriptor] = bytes(file, at + 4)?;
            let single_segment = descriptor & 0x20 != 0;
            let content_size = descriptor >> 6;
            let dictionary = [0, 1, 2, 4][usize::from(descriptor & 3)];
            let content_bytes = match content_size {
                0 => u64::from(single_segment),
                flag => 1 << flag,
            };
            at += 5 + u64::from(!single_segment) + dictionary + content_bytes;
            loop {
                let [a, b, c] = bytes(file, at)?;
                let block = u32::from_le_bytes([a, b, c, 0]);
                let kind = (block >> 1) & 3;
                if kind == 3 {
                    return Err(bad("reserved block in"));
                }
                // A run-length block stores one byte, whatever it expands to.
                at += 3 + if kind == 1 { 1 } else { u64::from(block >> 3) };
                if block & 1 == 1 {
                    break;
                }
            }
            if descriptor & 4 != 0 {
                at += 4;
            }
            frames.push((start, at - start));
        } else {
            return Err(bad("unknown frame in"));
        }
        if at > size {
            return Err(bad("truncated"));
        }
    }
    Ok(frames)
}

type FrameReader = StreamingDecoder<BufReader<io::Take<File>>, ruzstd::decoding::FrameDecoder>;

/// The decompressed bytes of all frames, one after the other.
struct Frames {
    file: File,
    frames: std::vec::IntoIter<(u64, u64)>,
    current: Option<FrameReader>,
}

impl Read for Frames {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        loop {
            if let Some(current) = &mut self.current {
                let read = current.read(out)?;
                if read > 0 || out.is_empty() {
                    return Ok(read);
                }
                self.current = None;
            }
            let Some((start, length)) = self.frames.next() else {
                return Ok(0);
            };
            let mut file = self.file.try_clone()?;
            file.seek(SeekFrom::Start(start))?;
            self.current = Some(
                StreamingDecoder::new(BufReader::new(file.take(length)))
                    .map_err(io::Error::other)?,
            );
        }
    }
}

#[derive(Debug, Default)]
pub(crate) struct Listing {
    pub files: Vec<PathBuf>,
    /// Directories and links that could not be read.
    pub failed: usize,
}

/// Every transcript below `roots`, in a fixed order so the first of two copies is always the
/// same one. Linked directories come after the roots; a directory reached twice is read once.
pub(crate) fn walk(roots: &[PathBuf]) -> Listing {
    let mut listing = Listing::default();
    let mut walked = HashSet::new();
    let mut pending: Vec<PathBuf> = roots.to_vec();
    let mut next = 0;
    while next < pending.len() {
        let dir = pending[next].clone();
        next += 1;
        match dunce::canonicalize(&dir) {
            Ok(real) => walk_dir(&dir, &real, &mut walked, &mut pending, &mut listing),
            Err(_) => listing.failed += 1,
        }
    }
    listing
}

fn walk_dir(
    dir: &Path,
    real: &Path,
    walked: &mut HashSet<PathBuf>,
    links: &mut Vec<PathBuf>,
    listing: &mut Listing,
) {
    if !walked.insert(real.to_path_buf()) {
        return;
    }
    let entries = std::fs::read_dir(dir).and_then(Iterator::collect::<io::Result<Vec<_>>>);
    let Ok(entries) = entries else {
        listing.failed += 1;
        return;
    };
    let mut entries: Vec<(OsString, std::io::Result<std::fs::FileType>)> = entries
        .iter()
        .map(|entry| (entry.file_name(), entry.file_type()))
        .collect();
    entries.sort_by(|a, b| a.0.cmp(&b.0));
    for (name, kind) in entries {
        let child = dir.join(&name);
        let Ok(kind) = kind else {
            listing.failed += 1;
            continue;
        };
        let text = name.to_string_lossy();
        if kind.is_dir() {
            walk_dir(&child, &real.join(&name), walked, links, listing);
        } else if text.ends_with(".jsonl") || text.ends_with(".jsonl.zst") {
            listing.files.push(child);
        } else if kind.is_symlink() {
            match std::fs::metadata(&child) {
                Ok(target) if target.is_dir() => links.push(child),
                Ok(_) => {}
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(_) => listing.failed += 1,
            }
        }
    }
}

/// Modification time in nanoseconds since 1970.
pub(crate) fn mtime_ns(metadata: &std::fs::Metadata) -> i64 {
    let since = metadata
        .modified()
        .ok()
        .and_then(|at| at.duration_since(std::time::UNIX_EPOCH).ok());
    since.map_or(0, |since| {
        i64::try_from(since.as_nanos()).unwrap_or(i64::MAX)
    })
}
