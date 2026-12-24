//! What is inside a ZIP or TAR file.

use std::collections::BTreeMap;
use std::collections::btree_map::Entry as Slot;
use std::io::{Cursor, Read};
use std::ops::Range;
use std::sync::Arc;

use flate2::read::MultiGzDecoder;
use zip::ZipArchive;
use zip::result::ZipError;

use super::order::natural;

/// The largest file that is looked into.
pub const MOST_FILE: u64 = 50 * 1024 * 1024;
/// The largest file inside it that is shown.
pub const MOST_ENTRY: u64 = 10 * 1024 * 1024;
const MOST_ENTRIES: usize = 2048;
const MOST_PATH: usize = 1024;
/// How many times larger than its file an unpacked TAR may be.
const MOST_RATIO: usize = 200;

/// Why something is not shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum Refusal {
    #[error("Preview limited to files under 50 MB.")]
    FileTooLarge,
    #[error("Entry previews are limited to 10 MB.")]
    EntryTooLarge,
    #[error("This archive contains more than 2,048 entries.")]
    TooManyEntries,
    #[error("An archive path is too long to preview.")]
    PathTooLong,
    #[error("The expanded archive exceeds the preview size or compression ratio limit.")]
    ExpandsTooFar,
    #[error("This file requires a password.")]
    NeedsPassword,
    #[error("Incorrect password. Try again.")]
    WrongPassword,
    #[error("This file uses encryption that the preview cannot open.")]
    UnknownEncryption,
    #[error("This is not a readable ZIP archive.")]
    DamagedZip,
    #[error("This is not a readable TAR archive.")]
    DamagedTar,
    #[error("This archive entry is damaged or packed in a way the preview cannot open.")]
    DamagedEntry,
    #[error("This archive has no readable entries.")]
    Empty,
    #[error("This archive entry is unavailable.")]
    NoSuchEntry,
}

/// When a file was changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Changed {
    /// Seconds since 1970.
    At(i64),
    /// A day of a calendar, in whatever place it was packed.
    Day { year: u16, month: u8, day: u8 },
}

/// One line of a folder inside an archive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub name: String,
    pub path: String,
    pub folder: bool,
    pub size: u64,
    pub changed: Option<Changed>,
}

#[derive(Debug, Clone, Copy)]
struct Item {
    place: Place,
    size: u64,
    changed: Option<Changed>,
}

#[derive(Debug, Clone, Copy)]
enum Place {
    Folder,
    /// The number of an entry of the ZIP.
    Zip(usize),
    /// Where its bytes start in the unpacked TAR.
    Bytes(usize),
}

type Zip = ZipArchive<Cursor<Arc<[u8]>>>;

enum Held {
    Zip(Zip, Option<Vec<u8>>),
    Plain(Arc<[u8]>),
}

pub struct Archive {
    held: Held,
    /// By path without slashes at its ends; folders that are only named by their files are here
    /// too.
    items: BTreeMap<String, Item>,
    files: usize,
}

/// Reads at most `limit` bytes; more is `refusal`.
fn read_up_to(
    source: impl Read,
    limit: usize,
    refusal: Refusal,
    damaged: Refusal,
) -> Result<Vec<u8>, Refusal> {
    let mut bytes = Vec::new();
    source
        .take(limit as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| damaged)?;
    if bytes.len() > limit {
        return Err(refusal);
    }
    Ok(bytes)
}

fn ends_with(name: &str, endings: &[&str]) -> bool {
    let name = name.to_lowercase();
    endings.iter().any(|ending| name.ends_with(ending))
}

fn is_tar(bytes: &[u8]) -> bool {
    bytes.get(257..262) == Some(b"ustar")
        || bytes.get(..512).is_some_and(|block| {
            let header = tar::Header::from_byte_slice(block);
            let sum = block
                .iter()
                .enumerate()
                .map(|(at, byte)| {
                    if (148..156).contains(&at) {
                        32
                    } else {
                        u32::from(*byte)
                    }
                })
                .sum::<u32>();
            header.cksum().is_ok_and(|stored| stored == sum)
        })
}

impl Archive {
    /// Reads what is inside; `name` is the name of the file.
    pub fn read(name: &str, bytes: Arc<[u8]>, password: Option<&str>) -> Result<Self, Refusal> {
        if bytes.len() as u64 > MOST_FILE {
            return Err(Refusal::FileTooLarge);
        }
        let zip = [b"PK\x03\x04".as_slice(), b"PK\x05\x06"];
        if ends_with(name, &[".zip", ".jar"]) || zip.iter().any(|mark| bytes.starts_with(mark)) {
            return Self::zip(bytes, password);
        }
        if ends_with(name, &[".gz", ".tgz"]) || bytes.starts_with(&[0x1f, 0x8b]) {
            let limit = (MOST_FILE as usize).min(bytes.len().saturating_mul(MOST_RATIO));
            let unpacked = read_up_to(
                MultiGzDecoder::new(&*bytes),
                limit,
                Refusal::ExpandsTooFar,
                Refusal::DamagedEntry,
            )?;
            if ends_with(name, &[".tar.gz", ".tgz"]) || is_tar(&unpacked) {
                return Self::tar(unpacked.into());
            }
            let inner = name.strip_suffix(".gz").filter(|inner| !inner.is_empty());
            return Ok(Self::one(inner.unwrap_or("contents"), unpacked.into()));
        }
        Self::tar(bytes)
    }

    fn new(held: Held) -> Self {
        Self {
            held,
            items: BTreeMap::new(),
            files: 0,
        }
    }

    /// A single packed file.
    fn one(name: &str, bytes: Arc<[u8]>) -> Self {
        let item = Item {
            place: Place::Bytes(0),
            size: bytes.len() as u64,
            changed: None,
        };
        let mut archive = Self::new(Held::Plain(bytes));
        archive.items.insert(name.to_owned(), item);
        archive.files = 1;
        archive
    }

    fn zip(bytes: Arc<[u8]>, password: Option<&str>) -> Result<Self, Refusal> {
        let mut zip = ZipArchive::new(Cursor::new(bytes)).map_err(|_| Refusal::DamagedZip)?;
        if zip.len() > MOST_ENTRIES {
            return Err(Refusal::TooManyEntries);
        }
        let mut found = Vec::new();
        let mut locked: Option<(u64, usize)> = None;
        for index in 0..zip.len() {
            let entry = zip.by_index_raw(index).map_err(|_| Refusal::DamagedZip)?;
            if entry.encrypted() && locked.is_none_or(|(size, _)| entry.size() < size) {
                locked = Some((entry.size(), index));
            }
            let changed = entry.last_modified().map(|time| Changed::Day {
                year: time.year(),
                month: time.month(),
                day: time.day(),
            });
            let place = if entry.is_dir() {
                Place::Folder
            } else {
                Place::Zip(index)
            };
            let name = entry.name().map_err(|_| Refusal::DamagedZip)?.into_owned();
            found.push((
                name,
                Item {
                    place,
                    size: entry.size(),
                    changed,
                },
            ));
        }
        let password = password.map(|text| text.as_bytes().to_vec());
        if let Some((_, index)) = locked {
            let Some(password) = &password else {
                return Err(Refusal::NeedsPassword);
            };
            // One check byte lets one wrong password of 256 through, so the smallest file is read.
            unpack(&mut zip, index, Some(password))?;
        }
        let mut archive = Self::new(Held::Zip(zip, password));
        for (name, item) in found {
            archive.add(&name, item)?;
        }
        archive.checked()
    }

    fn tar(bytes: Arc<[u8]>) -> Result<Self, Refusal> {
        let mut found: Vec<(String, Item)> = Vec::new();
        let mut tar = tar::Archive::new(&*bytes);
        let entries = tar.entries().map_err(|_| Refusal::DamagedTar)?;
        for entry in entries {
            let entry = entry.map_err(|_| Refusal::DamagedTar)?;
            if found.len() == MOST_ENTRIES {
                return Err(Refusal::TooManyEntries);
            }
            let kind = entry.header().entry_type();
            let name = String::from_utf8_lossy(&entry.path_bytes()).into_owned();
            let changed = entry
                .header()
                .mtime()
                .ok()
                .and_then(|time| i64::try_from(time).ok());
            let start =
                usize::try_from(entry.raw_file_position()).map_err(|_| Refusal::DamagedTar)?;
            let mut item = Item {
                place: Place::Bytes(start),
                size: entry.size(),
                changed: changed.map(Changed::At),
            };
            // Old archives mark a folder only by the slash at its end.
            if kind.is_dir() || (!kind.is_hard_link() && name.ends_with('/')) {
                item.place = Place::Folder;
                item.size = 0;
            } else if kind.is_hard_link() {
                // It shares the bytes of a file before it.
                let target = entry.link_name_bytes().unwrap_or_default();
                let target = String::from_utf8_lossy(&target);
                let Some((_, held)) = found.iter().rev().find(|(name, _)| *name == target) else {
                    continue;
                };
                item.place = held.place;
                item.size = held.size;
            } else if !kind.is_file() && !kind.is_contiguous() {
                continue;
            }
            found.push((name, item));
        }
        drop(tar);
        let mut archive = Self::new(Held::Plain(bytes));
        for (name, item) in found {
            archive.add(&name, item)?;
        }
        archive.checked()
    }

    fn checked(self) -> Result<Self, Refusal> {
        if self.items.is_empty() {
            return Err(Refusal::Empty);
        }
        Ok(self)
    }

    /// A later entry takes the place of one with its path, as unpacking does.
    fn add(&mut self, name: &str, item: Item) -> Result<(), Refusal> {
        if name.len() > MOST_PATH {
            return Err(Refusal::PathTooLong);
        }
        let parts: Vec<&str> = name
            .split('/')
            .filter(|part| !part.is_empty() && *part != ".")
            .collect();
        for count in 1..parts.len() {
            let above = Item {
                place: Place::Folder,
                size: 0,
                changed: None,
            };
            if let Slot::Vacant(slot) = self.items.entry(parts[..count].join("/")) {
                slot.insert(above);
            }
        }
        if parts.is_empty() {
            return Ok(());
        }
        let file = !matches!(item.place, Place::Folder);
        let old = self.items.insert(parts.join("/"), item);
        self.files -= usize::from(old.is_some_and(|old| !matches!(old.place, Place::Folder)));
        self.files += usize::from(file);
        Ok(())
    }

    /// How many files it holds.
    #[must_use]
    pub fn files(&self) -> usize {
        self.files
    }

    /// What is in a folder, folders first; `""` is the top.
    #[must_use]
    pub fn list(&self, folder: &str) -> Vec<Row> {
        let start = if folder.is_empty() {
            String::new()
        } else {
            format!("{folder}/")
        };
        let mut rows: Vec<Row> = self
            .items
            .range(start.clone()..)
            .take_while(|(path, _)| path.starts_with(&start))
            .filter(|(path, _)| !path[start.len()..].contains('/'))
            .map(|(path, item)| {
                let folder = matches!(item.place, Place::Folder);
                Row {
                    name: path[start.len()..].to_owned(),
                    path: path.clone(),
                    folder,
                    size: if folder {
                        self.size_of(path)
                    } else {
                        item.size
                    },
                    changed: item.changed,
                }
            })
            .collect();
        rows.sort_by(|a, b| {
            b.folder
                .cmp(&a.folder)
                .then_with(|| natural(&a.name, &b.name))
        });
        rows
    }

    /// All that is in a folder.
    fn size_of(&self, folder: &str) -> u64 {
        let start = format!("{folder}/");
        let inside = self.items.range(start.clone()..);
        inside
            .take_while(|(path, _)| path.starts_with(&start))
            .map(|(_, item)| item.size)
            .sum()
    }

    /// The bytes of a file inside it.
    pub fn open(&mut self, path: &str) -> Result<Vec<u8>, Refusal> {
        let item = self.items.get(path).ok_or(Refusal::NoSuchEntry)?;
        if item.size > MOST_ENTRY {
            return Err(Refusal::EntryTooLarge);
        }
        match (&mut self.held, item.place) {
            (Held::Zip(zip, password), Place::Zip(index)) => {
                unpack(zip, index, password.as_deref())
            }
            (Held::Plain(bytes), Place::Bytes(start)) => {
                let size = usize::try_from(item.size).map_err(|_| Refusal::EntryTooLarge)?;
                let range: Range<usize> = start..start.saturating_add(size);
                bytes
                    .get(range)
                    .map(<[u8]>::to_vec)
                    .ok_or(Refusal::DamagedEntry)
            }
            _ => Err(Refusal::NoSuchEntry),
        }
    }
}

fn unpack(zip: &mut Zip, index: usize, password: Option<&[u8]>) -> Result<Vec<u8>, Refusal> {
    let entry = match password {
        Some(password) => zip.by_index_decrypt(index, password),
        None => zip.by_index(index),
    };
    let entry = entry.map_err(|error| match error {
        ZipError::InvalidPassword => Refusal::WrongPassword,
        ZipError::UnsupportedArchive(ZipError::PASSWORD_REQUIRED) => Refusal::NeedsPassword,
        ZipError::UnsupportedArchive(_) => Refusal::UnknownEncryption,
        _ => Refusal::DamagedEntry,
    })?;
    // With a password, what cannot be read was most likely the wrong one.
    let damaged = if entry.encrypted() {
        Refusal::WrongPassword
    } else {
        Refusal::DamagedEntry
    };
    read_up_to(entry, MOST_ENTRY as usize, Refusal::EntryTooLarge, damaged)
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use zip::write::SimpleFileOptions;
    use zip::{AesMode, ZipWriter};

    use super::*;

    fn zip(files: &[(&str, &[u8])], options: SimpleFileOptions) -> Vec<u8> {
        let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
        for (name, bytes) in files {
            writer.start_file(*name, options).unwrap();
            writer.write_all(bytes).unwrap();
        }
        writer.finish().unwrap().into_inner()
    }

    fn tar(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut builder = tar::Builder::new(Vec::new());
        for (name, bytes) in files {
            let mut header = tar::Header::new_gnu();
            header.set_size(bytes.len() as u64);
            header.set_mode(0o644);
            header.set_mtime(1_700_000_000);
            header.set_cksum();
            builder.append_data(&mut header, name, *bytes).unwrap();
        }
        builder.into_inner().unwrap()
    }

    fn gzip(bytes: &[u8]) -> Vec<u8> {
        let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        encoder.write_all(bytes).unwrap();
        encoder.finish().unwrap()
    }

    fn read(name: &str, bytes: Vec<u8>, password: Option<&str>) -> Result<Archive, Refusal> {
        Archive::read(name, bytes.into(), password)
    }

    fn names(archive: &Archive, folder: &str) -> Vec<String> {
        archive
            .list(folder)
            .into_iter()
            .map(|row| row.name)
            .collect()
    }

    #[test]
    fn folders_that_only_their_files_name_are_listed_first() {
        let files: &[(&str, &[u8])] = &[
            ("b10.txt", b"x"),
            ("b2.txt", b"y"),
            ("src/deep/a.rs", b"fn"),
        ];
        for bytes in [
            zip(files, SimpleFileOptions::default()),
            tar(files),
            gzip(&tar(files)),
        ] {
            let mut archive = read("files", bytes, None).unwrap();
            assert_eq!(names(&archive, ""), ["src", "b2.txt", "b10.txt"]);
            assert_eq!(names(&archive, "src"), ["deep"]);
            assert_eq!(archive.open("src/deep/a.rs").unwrap(), b"fn");
            assert_eq!(archive.open("src"), Err(Refusal::NoSuchEntry));
            assert_eq!(archive.files(), 3);
        }
    }

    #[test]
    fn a_single_packed_file_is_shown_under_its_name() {
        let mut archive = read("notes.txt.gz", gzip(b"hello"), None).unwrap();
        assert_eq!(names(&archive, ""), ["notes.txt"]);
        assert_eq!(archive.open("notes.txt").unwrap(), b"hello");
        // Two packed files one after the other are one.
        let two = [gzip(b"a"), gzip(b"b")].concat();
        assert_eq!(read("x.gz", two, None).unwrap().open("x").unwrap(), b"ab");
    }

    #[test]
    fn a_locked_archive_opens_with_its_password() {
        let options = SimpleFileOptions::default().with_aes_encryption(AesMode::Aes256, "secret");
        let bytes = zip(&[("a.txt", b"hello")], options);
        let tried = |password| read("a.zip", bytes.clone(), password).map(|_| ());
        assert_eq!(tried(None), Err(Refusal::NeedsPassword));
        assert_eq!(tried(Some("wrong")), Err(Refusal::WrongPassword));
        let mut archive = read("a.zip", bytes.clone(), Some("secret")).unwrap();
        assert_eq!(archive.open("a.txt").unwrap(), b"hello");
    }

    #[test]
    fn what_unpacks_too_far_is_refused() {
        let zeros = vec![0; 11 * 1024 * 1024];
        let mut archive = read(
            "a.zip",
            zip(&[("zeros", &zeros)], SimpleFileOptions::default()),
            None,
        )
        .unwrap();
        assert_eq!(archive.open("zeros"), Err(Refusal::EntryTooLarge));
        assert_eq!(
            read("a.gz", gzip(&zeros), None).map(|_| ()),
            Err(Refusal::ExpandsTooFar)
        );
        let damaged = read("a.zip", b"PK\x03\x04 and no more".to_vec(), None);
        assert_eq!(damaged.map(|_| ()), Err(Refusal::DamagedZip));
        assert_eq!(
            read("a.tar", vec![1; 2048], None).map(|_| ()),
            Err(Refusal::DamagedTar)
        );
    }
}
