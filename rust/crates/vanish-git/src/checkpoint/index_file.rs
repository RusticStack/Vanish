//! Reads SHA-1 v2 and v3 index files, so common questions cost no `git` process.
//!
//! Anything unusual (conflicts, version 4, split or sparse indexes) answers `None`, and callers
//! ask Git instead.

use std::collections::HashSet;

use sha1::{Digest, Sha1};

/// Larger indexes are left to Git when only their flags are wanted.
pub(crate) const MAX_BYTES: u64 = 16 * 1024 * 1024;
/// Larger pairs of indexes are left to Git when their paths are compared.
pub(crate) const MAX_DIFF_BYTES: u64 = 1024 * 1024;

const ENTRY_FIXED_BYTES: usize = 62;
const SHA1_BYTES: usize = 20;
const MODE_TYPE_MASK: u32 = 0o170_000;
const MODE_DIRECTORY: u32 = 0o040_000;
const FLAG_ASSUME_VALID: u16 = 0x8000;
const FLAG_EXTENDED: u16 = 0x4000;
const FLAG_STAGE: u16 = 0x3000;
const FLAG_NAME_LENGTH: u16 = 0x0fff;
const EXTENDED_SKIP_WORKTREE: u16 = 0x4000;
/// Extensions that omit or collapse tracked paths from the main entry list.
const UNSAFE_EXTENSIONS: [&[u8]; 2] = [b"link", b"sdir"];

struct Cursor<'a> {
    bytes: &'a [u8],
    version: u32,
    count: u32,
    body_end: usize,
    index: u32,
    offset: usize,
    name: (usize, usize),
    flagged: bool,
}

fn read_u32(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

fn read_u16(bytes: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes(bytes.get(at..at + 2)?.try_into().ok()?))
}

impl<'a> Cursor<'a> {
    fn open(bytes: &'a [u8]) -> Option<Self> {
        if bytes.len() < 12 + SHA1_BYTES || !bytes.starts_with(b"DIRC") {
            return None;
        }
        let version = read_u32(bytes, 4)?;
        if version != 2 && version != 3 {
            return None;
        }
        let body_end = bytes.len() - SHA1_BYTES;
        if Sha1::digest(&bytes[..body_end])[..] != bytes[body_end..] {
            return None;
        }
        Some(Self {
            bytes,
            version,
            count: read_u32(bytes, 8)?,
            body_end,
            index: 0,
            offset: 12,
            name: (0, 0),
            flagged: false,
        })
    }

    fn name(&self) -> &'a [u8] {
        &self.bytes[self.name.0..self.name.1]
    }

    fn advance(&mut self, reject_directory: bool) -> Option<()> {
        let offset = self.offset;
        if offset + ENTRY_FIXED_BYTES > self.body_end {
            return None;
        }
        if reject_directory && read_u32(self.bytes, offset + 24)? & MODE_TYPE_MASK == MODE_DIRECTORY
        {
            return None;
        }
        let flags = read_u16(self.bytes, offset + 60)?;
        if flags & FLAG_STAGE != 0 {
            return None;
        }
        if flags & FLAG_ASSUME_VALID != 0 {
            self.flagged = true;
        }
        let mut start = offset + ENTRY_FIXED_BYTES;
        if flags & FLAG_EXTENDED != 0 {
            if self.version < 3 || start + 2 > self.body_end {
                return None;
            }
            if read_u16(self.bytes, start)? & EXTENDED_SKIP_WORKTREE != 0 {
                self.flagged = true;
            }
            start += 2;
        }
        let length = flags & FLAG_NAME_LENGTH;
        let end = if length < FLAG_NAME_LENGTH {
            start + usize::from(length)
        } else {
            start + self.bytes.get(start..)?.iter().position(|&b| b == 0)?
        };
        if end >= self.body_end || self.bytes[end] != 0 {
            return None;
        }
        self.name = (start, end);
        // Entries are NUL-padded to a multiple of eight bytes, with at least one NUL.
        self.offset = offset + ((end - offset + 8) & !7);
        self.index += 1;
        Some(())
    }

    /// The next name, required to sort after the previous one.
    fn advance_sorted(&mut self) -> Option<&'a [u8]> {
        let previous = (self.index > 0).then(|| self.name());
        self.advance(true)?;
        let name = self.name();
        match previous {
            Some(previous) if previous >= name => None,
            _ => Some(name),
        }
    }

    fn extensions_are_safe(&self) -> Option<()> {
        let mut offset = self.offset;
        while offset < self.body_end {
            if offset + 8 > self.body_end {
                return None;
            }
            // Git treats any extension not starting with 'A'-'Z' as required.
            if !self.bytes[offset].is_ascii_uppercase()
                || UNSAFE_EXTENSIONS.contains(&&self.bytes[offset..offset + 4])
            {
                return None;
            }
            offset += 8 + read_u32(self.bytes, offset + 4)? as usize;
        }
        (offset == self.body_end).then_some(())
    }
}

/// Whether an entry is assume-unchanged or skip-worktree.
pub(crate) fn has_flagged_entries(bytes: &[u8]) -> Option<bool> {
    let mut cursor = Cursor::open(bytes)?;
    while cursor.index < cursor.count {
        cursor.advance(false)?;
    }
    cursor.extensions_are_safe()?;
    Some(cursor.flagged)
}

/// `Some(true)` only when a verified, non-split v2/v3 index holds no `.gitattributes` entry.
pub(crate) fn has_no_gitattributes(bytes: &[u8]) -> Option<bool> {
    let mut cursor = Cursor::open(bytes)?;
    while cursor.index < cursor.count {
        cursor.advance(false)?;
        let name = cursor.name();
        if name == b".gitattributes" || name.ends_with(b"/.gitattributes") {
            return Some(false);
        }
    }
    cursor.extensions_are_safe()?;
    Some(true)
}

#[derive(Default)]
pub(crate) struct Comparison<'a> {
    /// Only paths under this prefix count.
    pub prefix: &'a str,
    pub ignore_case: bool,
    pub ignore_paths: Option<&'a HashSet<String>>,
}

/// Whether `candidate` has a tracked path that `base` lacks.
pub(crate) fn has_additional_entries(
    candidate: &[u8],
    base: Option<&[u8]>,
    options: &Comparison<'_>,
) -> Option<bool> {
    if base == Some(candidate) {
        return Some(false);
    }
    let mut candidate = Cursor::open(candidate)?;
    let mut base = match base {
        Some(bytes) => Some(Cursor::open(bytes)?),
        None => None,
    };
    let prefix = (!options.ignore_case).then_some(options.prefix.as_bytes());
    let mut loaded: Option<&[u8]> = None;
    let mut additional = false;
    while candidate.index < candidate.count {
        let name = candidate.advance_sorted()?;
        if additional || prefix.is_some_and(|prefix| !name.starts_with(prefix)) {
            continue;
        }
        let mut matched = false;
        if let Some(base) = base.as_mut() {
            loop {
                let current = match loaded {
                    Some(current) => current,
                    None if base.index >= base.count => break,
                    None => *loaded.insert(base.advance_sorted()?),
                };
                match current.cmp(name) {
                    std::cmp::Ordering::Less => loaded = None,
                    std::cmp::Ordering::Equal => {
                        loaded = None;
                        matched = true;
                        break;
                    }
                    std::cmp::Ordering::Greater => break,
                }
            }
        }
        if matched
            || options.ignore_paths.is_some_and(|ignored| {
                !ignored.is_empty() && ignored.contains(String::from_utf8_lossy(name).as_ref())
            })
        {
            continue;
        }
        additional = true;
    }
    if let Some(mut base) = base {
        while base.index < base.count {
            base.advance_sorted()?;
        }
        base.extensions_are_safe()?;
    }
    candidate.extensions_are_safe()?;
    Some(additional)
}
