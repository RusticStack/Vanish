//! What earlier scans read, kept in memory and in one file, so only new bytes are read again.
//! A deleted transcript stays counted from here until the retention period ends.

use std::collections::{HashMap, VecDeque};
use std::fs::File;
use std::io::{self, BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};

use indexmap::IndexMap;
use serde::{Deserialize, Serialize};

use crate::antigravity::Databases;
use crate::codex;
use crate::reader::{Format, Parsed, Position, Previous};
use crate::records::{Record, Strings, Totals, name};

pub(crate) const FILE_NAME: &str = "usage-scan-cache-rs-v1.bin";
const MAGIC: &[u8; 8] = b"vusage01";

#[derive(Debug, Default, Serialize, Deserialize)]
pub(crate) struct FileEntry {
    pub size: u64,
    pub mtime_ns: i64,
    pub format: Format,
    pub strings: Strings,
    pub records: Vec<Record>,
    /// From an unterminated last line.
    pub tail: Vec<Record>,
    /// Times of lines that reported usage which could not be trusted.
    pub malformed: Vec<i64>,
    position: Position,
    state: codex::State,
}

/// A request with its names, to find it again after a file was read from the start.
type Identity = (i64, String, String, [u32; 5], u64);

fn identity(record: &Record, strings: &Strings) -> Identity {
    let Totals {
        uncached,
        cached,
        cache_creation,
        output,
        reasoning,
    } = record.totals;
    (
        record.at_ms,
        name(strings, record.model).to_owned(),
        name(strings, record.session).to_owned(),
        [uncached, cached, cache_creation, output, reasoning],
        record.key,
    )
}

/// Claude writes one message several times as it grows; count it once.
fn append_deduplicated(records: &mut Vec<Record>, new: Vec<Record>) {
    if new.is_empty() {
        return;
    }
    let mut first: HashMap<u64, usize> = records
        .iter()
        .enumerate()
        .filter(|(_, record)| record.key != 0)
        .map(|(index, record)| (record.key, index))
        .collect();
    for record in new {
        if record.key != 0 {
            if let Some(&index) = first.get(&record.key) {
                records[index].merge(&record);
                continue;
            }
            first.insert(record.key, records.len());
        }
        records.push(record);
    }
}

impl FileEntry {
    pub fn previous(&self) -> Previous<'_> {
        Previous {
            position: &self.position,
            state: &self.state,
            strings: &self.strings,
        }
    }

    pub fn all_records(&self) -> impl Iterator<Item = &Record> + Clone {
        self.records.iter().chain(&self.tail)
    }

    /// The entry after reading the file again, built on `previous`.
    pub fn new(
        previous: Option<FileEntry>,
        mut parsed: Parsed,
        size: u64,
        mtime_ns: i64,
        format: Format,
    ) -> Self {
        let mut records = Vec::new();
        if let Some(mut previous) = previous.filter(|previous| previous.format == format) {
            keep_corrections(&previous, &mut parsed);
            if parsed.resumed {
                records = std::mem::take(&mut previous.records);
            }
        }
        append_deduplicated(&mut records, parsed.records);
        records.shrink_to_fit();
        Self {
            size,
            mtime_ns,
            format,
            strings: parsed.strings,
            records,
            tail: parsed.tail,
            malformed: parsed.malformed,
            position: parsed.position,
            state: parsed.state,
        }
    }
}

/// A parse emits Codex requests without their service tier. Keep the tiers already found in
/// the stored threads, since that history may be gone by now.
fn keep_corrections(previous: &FileEntry, parsed: &mut Parsed) {
    let reparsed = parsed.records.iter_mut().chain(&mut parsed.tail);
    let mut unresolved = reparsed.filter(|record| record.turn != 0).peekable();
    if unresolved.peek().is_none() {
        return;
    }
    // After a resume only the unterminated line is read twice.
    let saved: &mut dyn Iterator<Item = &Record> = if parsed.resumed {
        &mut previous.tail.iter()
    } else {
        &mut previous.all_records()
    };
    let mut speeds: HashMap<Identity, VecDeque<(u32, crate::records::Speed)>> = HashMap::new();
    for record in saved {
        speeds
            .entry(identity(record, &previous.strings))
            .or_default()
            .push_back((record.turn, record.speed));
    }
    for record in unresolved {
        let saved = speeds
            .get_mut(&identity(record, &parsed.strings))
            .and_then(VecDeque::pop_front);
        if let Some((0, speed)) = saved {
            record.speed = speed;
            record.turn = 0;
        }
    }
}

/// How a transcript folder was last found, so a folder that is gone keeps its identity.
#[derive(Debug, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct CachedSource {
    pub dir: PathBuf,
    pub volume_id: String,
    pub roots: Vec<(PathBuf, PathBuf)>,
}

#[derive(Debug, Default)]
pub(crate) struct ScanCache {
    pub files: IndexMap<PathBuf, FileEntry>,
    pub sources: IndexMap<(Format, PathBuf), CachedSource>,
    pub antigravity: Databases,
    pub dirty: bool,
}

fn write_block<T: Serialize>(
    out: &mut impl Write,
    buffer: &mut Vec<u8>,
    value: &T,
) -> io::Result<()> {
    buffer.clear();
    *buffer = postcard::to_extend(value, std::mem::take(buffer)).map_err(io::Error::other)?;
    let length = u32::try_from(buffer.len()).map_err(io::Error::other)?;
    out.write_all(&length.to_le_bytes())?;
    out.write_all(buffer)
}

fn read_block(input: &mut impl Read, buffer: &mut Vec<u8>) -> io::Result<bool> {
    let mut length = [0; 4];
    match input.read_exact(&mut length) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => return Ok(false),
        Err(error) => return Err(error),
    }
    buffer.resize(u32::from_le_bytes(length) as usize, 0);
    input.read_exact(buffer)?;
    Ok(true)
}

impl ScanCache {
    /// An unreadable cache is read again from the transcripts.
    pub fn load(path: &Path) -> Self {
        match Self::try_load(path) {
            Ok(cache) => cache,
            Err(error) => {
                if error.kind() != io::ErrorKind::NotFound {
                    tracing::warn!(%error, "the usage scan cache is unreadable; scanning again");
                }
                Self::default()
            }
        }
    }

    fn try_load(path: &Path) -> io::Result<Self> {
        let mut input = BufReader::new(File::open(path)?);
        let mut magic = [0; 8];
        input.read_exact(&mut magic)?;
        if &magic != MAGIC {
            return Err(io::Error::from(io::ErrorKind::InvalidData));
        }
        let mut buffer = Vec::new();
        let mut cache = Self::default();
        if read_block(&mut input, &mut buffer)? {
            cache.sources = postcard::from_bytes::<Vec<_>>(&buffer)
                .map_err(io::Error::other)?
                .into_iter()
                .collect();
        }
        if read_block(&mut input, &mut buffer)? {
            cache.antigravity = postcard::from_bytes::<Vec<_>>(&buffer)
                .map_err(io::Error::other)?
                .into_iter()
                .collect();
        }
        while read_block(&mut input, &mut buffer)? {
            let (path, entry) = postcard::from_bytes(&buffer).map_err(io::Error::other)?;
            cache.files.insert(path, entry);
        }
        Ok(cache)
    }

    pub fn save(&mut self, path: &Path) -> io::Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let temporary = path.with_extension("tmp");
        let mut out = BufWriter::new(File::create(&temporary)?);
        out.write_all(MAGIC)?;
        let mut buffer = Vec::new();
        let sources: Vec<_> = self.sources.iter().collect();
        write_block(&mut out, &mut buffer, &sources)?;
        let databases: Vec<_> = self
            .antigravity
            .iter()
            .filter(|(path, _)| path.to_str().is_some())
            .collect();
        write_block(&mut out, &mut buffer, &databases)?;
        // Paths that are not Unicode cannot be written; those files are read again.
        for (path, entry) in self
            .files
            .iter()
            .filter(|(path, _)| path.to_str().is_some())
        {
            write_block(&mut out, &mut buffer, &(path, entry))?;
        }
        out.into_inner().map_err(io::IntoInnerError::into_error)?;
        std::fs::rename(&temporary, path)?;
        self.dirty = false;
        Ok(())
    }
}
