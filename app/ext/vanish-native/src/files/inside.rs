//! Files that are looked into instead of read: archives and databases.

use std::cell::RefCell;
use std::sync::{Arc, Mutex, PoisonError};

use jiff::{Timestamp, tz::TimeZone};
use nsh_core::prelude::*;
use vanish_client::ServerKey;
use vanish_client::files::archive::{self, Archive, Changed, Refusal, Row};
use vanish_client::files::database::{self, Cell as Value, Database};
use vanish_client::files::text;

use super::{as_url, bytes_up_to, shared, small};

/// As much of a text inside an archive as is shown.
const TEXT: usize = 1024 * 1024;

const GONE: &str = "The file is not open.";

/// How an archive stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PropEnum)]
pub enum ArchivePhase {
    Ready,
    /// `open` needs a password, or another one.
    Locked,
    Failed,
}

/// What an archive says after it was opened.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ArchiveInfo {
    pub phase: ArchivePhase,
    /// What is wrong, or asked for.
    pub message: Option<String>,
    pub files: u32,
    pub bytes: f64,
}

/// One line of a folder inside an archive.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ArchiveRow {
    pub name: SharedString,
    pub path: SharedString,
    pub folder: bool,
    pub bytes: f64,
    /// `2026-12-24`.
    pub changed: Option<SharedString>,
}

/// A file inside an archive: its text, or where to load it as a picture.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ArchiveEntry {
    pub text: Option<String>,
    pub image: Option<String>,
    /// Only the start of the text is here.
    pub cut: bool,
}

#[expect(clippy::cast_precision_loss, reason = "no file has that many bytes")]
fn size(bytes: u64) -> f64 {
    bytes as f64
}

fn day(changed: Changed) -> Option<SharedString> {
    let text = match changed {
        Changed::Day { year, month, day } => format!("{year:04}-{month:02}-{day:02}"),
        Changed::At(seconds) => {
            let time = Timestamp::from_second(seconds).ok()?;
            time.to_zoned_datetime(TimeZone::system())
                .date()
                .to_string()
        }
    };
    Some(shared(text))
}

impl From<Row> for ArchiveRow {
    fn from(row: Row) -> Self {
        Self {
            name: shared(&row.name),
            path: shared(&row.path),
            folder: row.folder,
            bytes: size(row.size),
            changed: row.changed.and_then(day),
        }
    }
}

fn picture(path: &str) -> Option<&'static str> {
    let (_, ending) = path.rsplit_once('.')?;
    Some(match ending.to_lowercase().as_str() {
        "png" | "apng" => "image/png",
        "jpg" | "jpeg" | "jfif" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "bmp" => "image/bmp",
        "svg" => "image/svg+xml",
        _ => return None,
    })
}

/// Text or a picture; `None` is anything else.
fn shown(path: &str, bytes: Vec<u8>) -> Option<ArchiveEntry> {
    if let Some(kind) = picture(path) {
        return Some(ArchiveEntry {
            text: None,
            image: Some(as_url(kind, &bytes)),
            cut: false,
        });
    }
    let mut text = text::decode(bytes)?;
    let cut = text.len() > TEXT;
    if cut {
        text.truncate(text.floor_char_boundary(TEXT));
    }
    Some(ArchiveEntry {
        text: Some(text),
        image: None,
        cut,
    })
}

/// An archive of a folder on a server.
#[class]
pub struct ArchiveFile {
    server: ServerKey,
    folder: String,
    path: String,
    /// The file as it was loaded, for another password.
    bytes: RefCell<Option<Arc<[u8]>>>,
    archive: RefCell<Option<Arc<Mutex<Archive>>>>,
}

#[class]
impl ArchiveFile {
    /// A path is relative to the folder, or absolute.
    pub fn new(server: String, folder: String, path: String) -> Self {
        Self {
            server: ServerKey::new(server),
            folder,
            path,
            bytes: RefCell::default(),
            archive: RefCell::default(),
        }
    }

    /// Loads it and reads what is inside, with a password when it asked for one.
    pub async fn open(this: Instance<Self>, password: Option<String>) -> ArchiveInfo {
        let (server, folder, path, held) = this.with(|file| {
            let held = file.bytes.borrow().clone();
            (
                file.server.clone(),
                file.folder.clone(),
                file.path.clone(),
                held,
            )
        });
        let failed = |message: String| ArchiveInfo {
            phase: ArchivePhase::Failed,
            message: Some(message),
            files: 0,
            bytes: 0.0,
        };
        let bytes: Arc<[u8]> = match held {
            Some(held) => held,
            None => match bytes_up_to(&server, &folder, &path, archive::MOST_FILE).await {
                Ok(Some(bytes)) => bytes.into(),
                Ok(None) => return failed(Refusal::FileTooLarge.to_string()),
                Err(why) => return failed(why),
            },
        };
        let length = size(bytes.len() as u64);
        let work = {
            let bytes = bytes.clone();
            let name = path.rsplit(['/', '\\']).next().unwrap_or(&path).to_owned();
            blocking(move || Archive::read(&name, bytes, password.as_deref()))
        };
        match work.await {
            Ok(Ok(archive)) => {
                let files = small(archive.files());
                this.with(|file| {
                    file.bytes.take();
                    file.archive.replace(Some(Arc::new(Mutex::new(archive))));
                });
                ArchiveInfo {
                    phase: ArchivePhase::Ready,
                    message: None,
                    files,
                    bytes: length,
                }
            }
            Ok(Err(why @ (Refusal::NeedsPassword | Refusal::WrongPassword))) => {
                this.with(|file| file.bytes.replace(Some(bytes)));
                ArchiveInfo {
                    phase: ArchivePhase::Locked,
                    message: Some(why.to_string()),
                    files: 0,
                    bytes: length,
                }
            }
            Ok(Err(why)) => failed(why.to_string()),
            Err(why) => failed(why.to_string()),
        }
    }

    /// What is in a folder of it; the top is an empty path.
    pub fn list(&self, folder: String) -> Vec<ArchiveRow> {
        let archive = self.archive.borrow();
        let Some(archive) = archive.as_ref() else {
            return Vec::new();
        };
        let archive = archive.lock().unwrap_or_else(PoisonError::into_inner);
        archive
            .list(&folder)
            .into_iter()
            .map(ArchiveRow::from)
            .collect()
    }

    /// A text or a picture inside it.
    pub async fn show(this: Instance<Self>, path: String) -> Result<ArchiveEntry, String> {
        let archive = this.with(|file| file.archive.borrow().clone());
        let archive = archive.ok_or(GONE)?;
        let work = blocking(move || {
            let bytes = archive
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .open(&path)
                .map_err(|why| why.to_string())?;
            shown(&path, bytes).ok_or_else(|| {
                "Only UTF-8 text and images can be opened inside an archive.".to_owned()
            })
        });
        work.await.map_err(|why| why.to_string())?
    }
}

/// A table of a database.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct DatabaseTable {
    pub name: String,
    pub rows: f64,
}

/// What a database holds.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct DatabaseInfo {
    pub tables: Vec<DatabaseTable>,
    pub bytes: f64,
    /// Rows of one page.
    pub page: u32,
}

/// One cell of a database.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct DatabaseCell {
    pub text: String,
    /// The text says what is there and is not from the file.
    pub note: bool,
}

/// Some rows of a table.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct DatabasePage {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<DatabaseCell>>,
}

impl From<Value> for DatabaseCell {
    fn from(value: Value) -> Self {
        let (text, note) = match value {
            Value::Null => ("NULL".to_owned(), true),
            Value::Blob(size) => (format!("[blob: {size} bytes]"), true),
            Value::Text(text) => (text, false),
        };
        Self { text, note }
    }
}

/// An SQLite file of a folder on a server, only to read.
#[class]
pub struct DatabaseFile {
    server: ServerKey,
    folder: String,
    path: String,
    database: RefCell<Option<Arc<Mutex<Database>>>>,
}

#[class]
impl DatabaseFile {
    /// A path is relative to the folder, or absolute.
    pub fn new(server: String, folder: String, path: String) -> Self {
        Self {
            server: ServerKey::new(server),
            folder,
            path,
            database: RefCell::default(),
        }
    }

    /// Loads it and says what it holds.
    pub async fn open(this: Instance<Self>) -> Result<DatabaseInfo, String> {
        let (server, folder, path) =
            this.with(|file| (file.server.clone(), file.folder.clone(), file.path.clone()));
        let bytes = bytes_up_to(&server, &folder, &path, database::MOST_FILE)
            .await?
            .ok_or("Preview limited to files under 50 MB.")?;
        let length = size(bytes.len() as u64);
        let work = blocking(move || Database::open(bytes));
        let database = work.await.map_err(|why| why.to_string())??;
        let table = |table: &database::TableInfo| DatabaseTable {
            name: table.name.clone(),
            rows: size(table.rows),
        };
        let tables = database.tables().iter().map(table).collect();
        this.with(|file| file.database.replace(Some(Arc::new(Mutex::new(database)))));
        Ok(DatabaseInfo {
            tables,
            bytes: length,
            page: database::PAGE,
        })
    }

    /// The rows of one page of a table, counted from 0.
    pub async fn page(
        this: Instance<Self>,
        table: String,
        page: u32,
    ) -> Result<DatabasePage, String> {
        let database = this.with(|file| file.database.borrow().clone());
        let database = database.ok_or(GONE)?;
        let work = blocking(move || {
            let database = database.lock().unwrap_or_else(PoisonError::into_inner);
            database.page(&table, page)
        });
        let page = work.await.map_err(|why| why.to_string())??;
        let row = |row: Vec<Value>| row.into_iter().map(DatabaseCell::from).collect();
        Ok(DatabasePage {
            columns: page.columns,
            rows: page.rows.into_iter().map(row).collect(),
        })
    }
}
