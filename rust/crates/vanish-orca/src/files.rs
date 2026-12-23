//! Bounded reading. Transcripts reach a gigabyte and single records many megabytes.

use std::fs::File;
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::Path;
use std::time::UNIX_EPOCH;

use ruzstd::decoding::{FrameDecoder, StreamingDecoder};

/// Calls `line` for every line of at most `max_line` bytes until it returns `false`. A longer line
/// is skipped without being held.
pub(crate) fn each_line(
    reader: &mut impl BufRead,
    max_line: usize,
    mut line: impl FnMut(&[u8]) -> bool,
) -> io::Result<()> {
    let mut buffer = Vec::new();
    let mut skipping = false;
    loop {
        let available = reader.fill_buf()?;
        if available.is_empty() {
            if !skipping && !buffer.is_empty() {
                line(&buffer);
            }
            return Ok(());
        }
        let end = available.iter().position(|byte| *byte == b'\n');
        let taken = end.unwrap_or(available.len());
        if !skipping {
            if buffer.len() + taken > max_line {
                skipping = true;
                buffer = Vec::new();
            } else {
                buffer.extend_from_slice(&available[..taken]);
            }
        }
        reader.consume(taken + usize::from(end.is_some()));
        if end.is_some() {
            if !skipping && !buffer.is_empty() && !line(&buffer) {
                return Ok(());
            }
            skipping = false;
            buffer.clear();
        }
    }
}

/// A transcript from byte `start`, at most `limit` (decompressed) bytes of it. `.zst` files can only
/// be read from the beginning.
pub(crate) fn open(path: &Path, start: u64, limit: u64) -> io::Result<Box<dyn BufRead>> {
    let mut file = File::open(path)?;
    if is_compressed(path) {
        let frames = Frames(Some(decoder(BufReader::new(file))?));
        return Ok(Box::new(BufReader::with_capacity(
            64 * 1024,
            frames.take(limit),
        )));
    }
    if start > 0 {
        // One byte back, so a start on a line boundary does not lose that line.
        file.seek(SeekFrom::Start(start - 1))?;
        let mut reader = BufReader::with_capacity(64 * 1024, file.take(limit.saturating_add(1)));
        reader.skip_until(b'\n')?;
        return Ok(Box::new(reader));
    }
    Ok(Box::new(BufReader::with_capacity(
        64 * 1024,
        file.take(limit),
    )))
}

type Decoder = StreamingDecoder<BufReader<File>, FrameDecoder>;

fn decoder(input: BufReader<File>) -> io::Result<Decoder> {
    StreamingDecoder::new(input)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error.to_string()))
}

/// Every frame of a `.zst` file, one after the other.
struct Frames(Option<Decoder>);

impl Read for Frames {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        while let Some(current) = &mut self.0 {
            let read = current.read(out)?;
            if read > 0 || out.is_empty() {
                return Ok(read);
            }
            if let Some(finished) = self.0.take() {
                let mut rest = finished.into_inner();
                if !rest.fill_buf()?.is_empty() {
                    self.0 = Some(decoder(rest)?);
                }
            }
        }
        Ok(0)
    }
}

pub(crate) fn is_compressed(path: &Path) -> bool {
    path.extension().is_some_and(|extension| extension == "zst")
}

/// Modification time in milliseconds since 1970.
pub(crate) fn modified_ms(path: &Path) -> i64 {
    std::fs::metadata(path)
        .and_then(|metadata| metadata.modified())
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .and_then(|age| i64::try_from(age.as_millis()).ok())
        .unwrap_or(0)
}

/// `2026-01-02T03:04:05.006Z`, as `Date.toISOString` writes it.
pub(crate) fn iso(ms: i64) -> String {
    let (days, rest) = (ms.div_euclid(86_400_000), ms.rem_euclid(86_400_000));
    // Howard Hinnant's civil-from-days.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{:03}Z",
        rest / 3_600_000,
        rest / 60_000 % 60,
        rest / 1000 % 60,
        rest % 1000,
    )
}

/// The directory entries of `path`; a missing or unreadable directory has none.
pub(crate) fn entries(path: &Path) -> Vec<std::fs::DirEntry> {
    let mut entries: Vec<_> = std::fs::read_dir(path)
        .into_iter()
        .flatten()
        .flatten()
        .collect();
    entries.sort_by_key(std::fs::DirEntry::file_name);
    entries
}

/// The path with links resolved, or as given when it does not exist.
pub(crate) fn real(path: &Path) -> std::path::PathBuf {
    dunce::canonicalize(path).unwrap_or_else(|_| path.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn iso_matches_javascript() {
        assert_eq!(iso(0), "1970-01-01T00:00:00.000Z");
        assert_eq!(iso(1_709_208_000_123), "2024-02-29T12:00:00.123Z");
    }

    #[test]
    fn long_lines_are_skipped() {
        let mut input = io::Cursor::new(b"ab\n123456789\ncd".to_vec());
        let mut lines = Vec::new();
        each_line(&mut BufReader::with_capacity(3, &mut input), 4, |line| {
            lines.push(line.to_vec());
            true
        })
        .unwrap();
        assert_eq!(lines, [b"ab".to_vec(), b"cd".to_vec()]);
    }
}
