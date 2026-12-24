//! The text of Word, Excel and PowerPoint files as Markdown, for agents that cannot open them.

mod package;
mod sheets;
mod slides;
mod table;
mod word;

use std::fs::{self, File};
use std::io::{BufReader, Read, Seek};
use std::path::{Path, PathBuf};

use package::Package;

/// A larger file is not read.
const MAX_FILE: u64 = 16 * 1024 * 1024;
/// A small archive must not expand without bound.
const MAX_EXPANDED: u64 = 64 * 1024 * 1024;
/// Of all parts together, as one can be named many times.
const MAX_READ: u64 = 2 * MAX_EXPANDED;
const MAX_TEXT: usize = 1024 * 1024;
/// Of a table.
const MAX_COLUMNS: usize = 512;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("the file cannot be read: {0}")]
    Io(#[from] std::io::Error),
    #[error("this is no Office document: {0}")]
    Archive(#[from] zip::result::ZipError),
    #[error("the document is damaged: {0}")]
    Xml(#[from] quick_xml::Error),
    #[error("the document is damaged: {0} is missing")]
    Missing(&'static str),
    #[error("the document is too large")]
    TooLarge,
    #[error("the document has no text")]
    Empty,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Word,
    Excel,
    PowerPoint,
}

impl Format {
    /// By the ending of the file's name.
    #[must_use]
    pub fn of(path: &Path) -> Option<Self> {
        let extension = path.extension()?.to_str()?;
        [
            ("docx", Self::Word),
            ("xlsx", Self::Excel),
            ("pptx", Self::PowerPoint),
        ]
        .into_iter()
        .find(|(known, _)| extension.eq_ignore_ascii_case(known))
        .map(|(_, format)| format)
    }
}

/// What a reader collects: stops at [`MAX_TEXT`].
#[derive(Default)]
struct Text {
    text: String,
    is_cut: bool,
    has_empty_formulas: bool,
}

impl Text {
    /// Adds a block after an empty line. False when there is no more room.
    fn block(&mut self, block: &str) -> bool {
        let block = block.trim_end();
        if block.is_empty() || self.is_cut {
            return !self.is_cut;
        }
        if !self.text.is_empty() {
            self.text.push_str("\n\n");
        }
        let room = MAX_TEXT.saturating_sub(self.text.len());
        self.is_cut = block.len() > room;
        self.text
            .push_str(&block[..block.floor_char_boundary(room)]);
        !self.is_cut
    }
}

/// The text of a document.
///
/// # Errors
///
/// The file is no such document, too large, or has no text.
pub fn text(document: impl Read + Seek, format: Format) -> Result<String, Error> {
    let mut package = Package::open(document)?;
    let mut out = Text::default();
    match format {
        Format::Word => word::read(&mut package, &mut out)?,
        Format::Excel => sheets::read(&mut package, &mut out)?,
        Format::PowerPoint => slides::read(&mut package, &mut out)?,
    }
    if out.text.trim().is_empty() {
        return Err(Error::Empty);
    }
    if out.has_empty_formulas {
        out.text
            .push_str("\n\n[Some formulas have no saved result and appear as empty cells.]");
    }
    if out.is_cut {
        out.text.push_str("\n\n[Extracted text truncated.]");
    }
    Ok(out.text)
}

/// Writes the text of `document` to `target`, which exists only once it is complete.
///
/// # Errors
///
/// As [`text`], or `target` cannot be written.
pub fn write_text(document: &Path, format: Format, target: &Path) -> Result<(), Error> {
    let file = File::open(document)?;
    if file.metadata()?.len() > MAX_FILE {
        return Err(Error::TooLarge);
    }
    let text = text(BufReader::new(file), format)?;
    let mut unfinished = target.as_os_str().to_owned();
    unfinished.push(".part");
    let unfinished = PathBuf::from(unfinished);
    let written = fs::write(&unfinished, text).and_then(|()| fs::rename(&unfinished, target));
    if written.is_err() {
        let _ = fs::remove_file(&unfinished);
    }
    Ok(written?)
}
