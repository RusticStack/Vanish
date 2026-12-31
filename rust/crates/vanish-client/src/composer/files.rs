//! Files on their way into a message: read, checked and made small enough, never on the screen's
//! thread.

use std::borrow::Cow;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::links::file_link;
use super::picture::{self, MAX_SOURCE};
use super::wire::{Reply, run};
use crate::{Client, CommandError};

pub const MAX_ATTACHMENTS: usize = 100;
/// All pictures of a message together.
pub const MAX_PICTURES: u64 = 80 * 1024 * 1024;
/// A larger file of this computer is linked instead of copied.
const MAX_FILE: u64 = 50 * 1024 * 1024;
/// What a server on another machine takes at most.
const MAX_REMOTE_FILE: u64 = 2 * 1024 * 1024 * 1024;

/// A file the user picked, dropped or pasted.
#[derive(Clone)]
pub enum NewFile {
    Path(PathBuf),
    Bytes {
        name: String,
        bytes: Vec<u8>,
        window: Option<CapturedWindow>,
    },
}

/// The window of another program that a picture shows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CapturedWindow {
    pub app: String,
    pub title: String,
    /// ISO time.
    pub taken_at: String,
}

impl std::fmt::Debug for NewFile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Path(path) => f.debug_tuple("Path").field(path).finish(),
            Self::Bytes { name, bytes, .. } => f
                .debug_struct("Bytes")
                .field("name", name)
                .field("bytes", &bytes.len())
                .finish(),
        }
    }
}

/// Where the server of the message runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ServerPlace {
    /// Its agents can open the files of this computer.
    ThisComputer,
    Elsewhere,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FileKind {
    Image,
    File,
}

/// A file ready to be uploaded.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Prepared {
    pub id: String,
    pub name: String,
    pub kind: FileKind,
    pub mime: String,
    pub path: PathBuf,
    /// The file is a copy of ours and goes when the attachment goes.
    pub owned: bool,
    pub size: u64,
    /// Of the source, to notice the same file twice.
    pub digest: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window: Option<CapturedWindow>,
}

impl Prepared {
    /// Whether it may have text to look at. Many files of code have no kind of their own.
    #[must_use]
    pub fn may_be_text(&self) -> bool {
        let other = [
            "application/json",
            "application/xml",
            "application/octet-stream",
        ];
        self.mime.starts_with("text/") || other.contains(&self.mime.as_str())
    }

    /// Whether two attachments are the same file.
    #[must_use]
    pub fn same_as(&self, other: &Self) -> bool {
        self.name == other.name && self.digest.is_some() && self.digest == other.digest
    }
}

/// What became of a new file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Intake {
    Attached(Prepared),
    /// A link for the message: the agent opens it where it is.
    Linked(String),
}

fn told(message: String) -> CommandError {
    CommandError::Refused { tag: None, message }
}

fn mime_of(name: &str) -> &'static str {
    let extension = Path::new(name)
        .extension()
        .and_then(|extension| extension.to_str())
        .map(str::to_ascii_lowercase);
    match extension.as_deref() {
        Some("txt" | "log" | "text") => "text/plain",
        Some("md" | "markdown") => "text/markdown",
        Some("csv") => "text/csv",
        Some("html" | "htm") => "text/html",
        Some("json") => "application/json",
        Some("xml") => "application/xml",
        Some("pdf") => "application/pdf",
        Some("zip") => "application/zip",
        Some("svg") => "image/svg+xml",
        Some("heic") => "image/heic",
        Some("mp3") => "audio/mpeg",
        Some("wav") => "audio/wav",
        Some("mp4") => "video/mp4",
        Some("mov") => "video/quicktime",
        Some("docx") => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        Some("xlsx") => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        Some("pptx") => "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        _ => "application/octet-stream",
    }
}

fn digest(bytes: &[u8]) -> String {
    let hash = Sha256::digest(bytes);
    hash.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Writes a new file completely or not at all.
pub(super) fn write_file(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let partial = path.with_extension("partial");
    let mut file = File::create(&partial)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    fs::rename(partial, path)
}

/// A name for a copy that no file system objects to.
fn copy_name(id: &str, name: &str) -> String {
    let extension: String = Path::new(name)
        .extension()
        .and_then(|extension| extension.to_str())
        .filter(|extension| extension.len() <= 10)
        .filter(|extension| extension.bytes().all(|byte| byte.is_ascii_alphanumeric()))
        .map(|extension| format!(".{}", extension.to_ascii_lowercase()))
        .unwrap_or_default();
    format!("{id}{extension}")
}

fn with_extension(name: &str, extension: &str) -> String {
    let stem = Path::new(name).file_stem().and_then(|stem| stem.to_str());
    format!("{}.{extension}", stem.unwrap_or("image"))
}

fn attach_picture(
    folder: &Path,
    name: &str,
    bytes: &[u8],
    format: image::ImageFormat,
    resize: bool,
) -> Result<Prepared, CommandError> {
    let fitted =
        picture::fit(bytes, format, resize).map_err(|why| told(format!("'{name}': {why}.")))?;
    let digest = Some(digest(bytes));
    let (bytes, format, name) = match &fitted {
        Some((smaller, format)) => (
            smaller.as_slice(),
            *format,
            with_extension(name, picture::extension(*format)),
        ),
        None => (bytes, format, name.to_owned()),
    };
    let id = crate::new_id();
    let path = folder.join(format!("{id}.{}", picture::extension(format)));
    write_file(&path, bytes).map_err(|_| told(format!("'{name}' could not be copied.")))?;
    Ok(Prepared {
        id: id.to_string(),
        name,
        kind: FileKind::Image,
        mime: format.to_mime_type().to_owned(),
        path,
        owned: true,
        size: bytes.len() as u64,
        digest,
        window: None,
    })
}

fn read_all(path: &Path, limit: u64) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    File::open(path)?.take(limit).read_to_end(&mut bytes)?;
    Ok(bytes)
}

fn intake(
    folder: &Path,
    file: impl std::borrow::Borrow<NewFile>,
    place: ServerPlace,
    resize: bool,
) -> Result<Intake, CommandError> {
    let (name, bytes, window, path) = match file.borrow() {
        NewFile::Bytes {
            name,
            bytes,
            window,
        } => (
            name.clone(),
            Some(Cow::Borrowed(bytes.as_slice())),
            window.clone(),
            None,
        ),
        NewFile::Path(path) => {
            let name = path
                .file_name()
                .map_or_else(|| path.to_string_lossy(), |name| name.to_string_lossy())
                .into_owned();
            (name, None, None, Some(path.clone()))
        }
    };
    let unreadable = || told(format!("'{name}' is empty or could not be read."));
    let size = match (&bytes, &path) {
        (Some(bytes), _) => bytes.len() as u64,
        (None, Some(path)) => {
            let about = fs::metadata(path).map_err(|_| unreadable())?;
            if about.is_dir() {
                return match place {
                    ServerPlace::ThisComputer => {
                        Ok(Intake::Linked(file_link(&path.to_string_lossy())))
                    }
                    ServerPlace::Elsewhere => Err(told(format!(
                        "'{name}' is a folder of this computer, and this chat works on another one. Attach its files instead."
                    ))),
                };
            }
            about.len()
        }
        (None, None) => 0,
    };
    if size == 0 {
        return Err(unreadable());
    }
    let bytes = match (bytes, &path) {
        (Some(bytes), _) => bytes,
        (None, Some(path)) if size > MAX_FILE => {
            if place == ServerPlace::ThisComputer {
                return Ok(Intake::Linked(file_link(&path.to_string_lossy())));
            }
            if size > MAX_REMOTE_FILE {
                return Err(told(format!(
                    "'{name}' is too large to send to another computer. A file can have up to 2 GB."
                )));
            }
            return Ok(Intake::Attached(Prepared {
                id: crate::new_id().to_string(),
                mime: mime_of(&name).to_owned(),
                name,
                kind: FileKind::File,
                path: path.clone(),
                owned: false,
                size,
                digest: None,
                window: None,
            }));
        }
        (None, path) => {
            let read = path.as_ref().map(|path| read_all(path, MAX_FILE + 1));
            Cow::Owned(
                read.transpose()
                    .ok()
                    .flatten()
                    .filter(|bytes| !bytes.is_empty())
                    .ok_or_else(unreadable)?,
            )
        }
    };
    if bytes.len() as u64 <= MAX_SOURCE
        && let Some(format) = picture::kind(&bytes)
    {
        let picture = attach_picture(folder, &name, &bytes, format, resize)?;
        return Ok(Intake::Attached(Prepared { window, ..picture }));
    }
    if bytes.len() as u64 > MAX_FILE {
        return Err(told(format!(
            "'{name}' is too large. A file can have up to 50 MB."
        )));
    }
    let id = crate::new_id();
    let (path, owned) = match path {
        Some(path) => (path, false),
        None => {
            let path = folder.join(copy_name(&id, &name));
            write_file(&path, &bytes).map_err(|_| told(format!("'{name}' could not be saved.")))?;
            (path, true)
        }
    };
    Ok(Intake::Attached(Prepared {
        id: id.to_string(),
        mime: mime_of(&name).to_owned(),
        name,
        kind: FileKind::File,
        path,
        owned,
        size: bytes.len() as u64,
        digest: Some(digest(&bytes)),
        window: None,
    }))
}

/// Runs file work where waiting for the disk blocks nobody.
pub(super) async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, CommandError> + Send + 'static,
) -> Result<T, CommandError> {
    tokio::task::spawn_blocking(work)
        .await
        .unwrap_or(Err(CommandError::Stopped))
}

/// Reads a new file. Copies and smaller pictures go into `folder`. Without `resize` only a picture
/// too large for a message is made smaller.
pub fn prepare(
    client: &Client,
    folder: PathBuf,
    file: impl Into<Arc<NewFile>>,
    place: ServerPlace,
    resize: bool,
) -> Reply<Intake> {
    let file = file.into();
    run(client, move |_| {
        blocking(move || intake(&folder, file, place, resize))
    })
}

/// Only an offline send that catches preparation in flight has to save the original input.
#[derive(Debug, Clone)]
pub struct Preparing {
    pub id: String,
    pub source: Arc<NewFile>,
    pub place: ServerPlace,
    pub resize: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedInput {
    pub id: String,
    pub(super) path: PathBuf,
    /// Only pasted bytes need a private copy and the original name next to it.
    name: Option<String>,
    window: Option<CapturedWindow>,
    place: ServerPlace,
    resize: bool,
}

impl Preparing {
    pub(super) fn save(self, copies: &Path) -> Result<SavedInput, CommandError> {
        let (path, name, window) = match &*self.source {
            NewFile::Path(path) => (path.clone(), None, None),
            NewFile::Bytes {
                name,
                bytes,
                window,
            } => {
                if bytes.len() as u64 > MAX_FILE {
                    return Err(told(format!("'{name}' is too large to save.")));
                }
                let path = copies.join(format!("{}.input", crate::new_id()));
                write_file(&path, bytes)
                    .map_err(|_| told(format!("'{name}' could not be saved.")))?;
                (path, Some(name.clone()), window.clone())
            }
        };
        Ok(SavedInput {
            id: self.id,
            path,
            name,
            window,
            place: self.place,
            resize: self.resize,
        })
    }
}

impl SavedInput {
    pub(super) fn finish(&self, copies: &Path) -> Option<Prepared> {
        let source = match &self.name {
            None => NewFile::Path(self.path.clone()),
            Some(name) => NewFile::Bytes {
                name: name.clone(),
                bytes: read_all(&self.path, MAX_FILE + 1).ok()?,
                window: self.window.clone(),
            },
        };
        let Intake::Attached(mut file) = intake(copies, source, self.place, self.resize).ok()?
        else {
            return None;
        };
        file.id.clone_from(&self.id);
        Some(file)
    }
}

pub fn save_inputs(
    client: &Client,
    copies: PathBuf,
    inputs: Vec<Preparing>,
) -> Reply<Vec<SavedInput>> {
    run(client, move |_| {
        blocking(move || {
            inputs
                .into_iter()
                .map(|input| input.save(&copies))
                .collect()
        })
    })
}

/// The start of a file that has text in it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileText {
    pub text: String,
    /// The file goes on.
    pub cut: bool,
}

/// What is shown of a text at most.
const MAX_SHOWN: u64 = 1024 * 1024;

/// Reads an attached file to look at.
pub fn file_text(client: &Client, path: PathBuf) -> Reply<FileText> {
    run(client, move |_| {
        blocking(move || {
            let mut bytes = Vec::new();
            let read = File::open(&path).and_then(|file| {
                let size = file.metadata()?.len();
                file.take(MAX_SHOWN).read_to_end(&mut bytes)?;
                Ok(size > MAX_SHOWN)
            });
            let refused = |message: String| CommandError::Refused { tag: None, message };
            let cut =
                read.map_err(|error| refused(format!("The file cannot be read: {error}.")))?;
            let text = text_in(bytes, cut)
                .ok_or_else(|| refused("This file has no text to show.".to_owned()))?;
            Ok(FileText { text, cut })
        })
    })
}

/// The text of a file, or none for anything else. The end of a cut one can be half a letter.
fn text_in(mut bytes: Vec<u8>, cut: bool) -> Option<String> {
    if bytes.contains(&0) {
        return None;
    }
    if let Err(error) = std::str::from_utf8(&bytes) {
        if !cut || error.error_len().is_some() {
            return None;
        }
        bytes.truncate(error.valid_up_to());
    }
    let text = String::from_utf8(bytes).ok()?;
    Some(text.trim_start_matches('\u{feff}').to_owned())
}

/// Removes a copy that is no longer needed.
pub fn discard(client: &Client, prepared: &Prepared) {
    if !prepared.owned {
        return;
    }
    let path = prepared.path.clone();
    // Whoever removes it does not wait, and a file that is gone already is as good.
    drop(run(client, move |_| {
        blocking(move || {
            let _ = fs::remove_file(path);
            Ok(())
        })
    }));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bytes(name: &str, bytes: &[u8]) -> NewFile {
        NewFile::Bytes {
            name: name.to_owned(),
            bytes: bytes.to_vec(),
            window: None,
        }
    }

    #[test]
    fn a_pasted_text_is_kept_and_a_picked_file_stays_where_it_is() {
        let folder = tempfile::tempdir().unwrap();
        let place = ServerPlace::ThisComputer;
        let Intake::Attached(pasted) =
            intake(folder.path(), bytes("note.txt", b"hello"), place, true).unwrap()
        else {
            panic!("linked");
        };
        assert_eq!((pasted.size, pasted.mime.as_str()), (5, "text/plain"));
        assert!(pasted.owned && pasted.path.starts_with(folder.path()));

        let source = folder.path().join("own.bin");
        fs::write(&source, b"hello").unwrap();
        let Intake::Attached(picked) =
            intake(folder.path(), NewFile::Path(source.clone()), place, true).unwrap()
        else {
            panic!("linked");
        };
        assert!(!picked.owned);
        assert_eq!(picked.path, source);
        assert!(!picked.same_as(&pasted), "the names differ");
    }

    #[test]
    fn a_folder_is_linked_only_where_the_agent_can_open_it() {
        let folder = tempfile::tempdir().unwrap();
        let path = NewFile::Path(folder.path().to_owned());
        let take = |file, place| intake(folder.path(), file, place, true);
        let linked = take(path.clone(), ServerPlace::ThisComputer).unwrap();
        assert!(matches!(linked, Intake::Linked(link) if link.starts_with('[')));
        assert!(take(path, ServerPlace::Elsewhere).is_err());
        assert!(take(bytes("a.txt", b""), ServerPlace::Elsewhere).is_err());
    }

    #[test]
    fn only_text_is_shown_and_a_cut_end_loses_half_a_letter() {
        assert_eq!(text_in(b"a\xc3".to_vec(), true).as_deref(), Some("a"));
        assert_eq!(text_in(b"a\xc3".to_vec(), false), None);
        assert_eq!(text_in(b"MZ\0\x01".to_vec(), true), None);
    }
}
