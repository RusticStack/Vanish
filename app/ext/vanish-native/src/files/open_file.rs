//! A file that is open in the viewer or the editor.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

use nsh_core::prelude::*;
use vanish_client::contracts::{ProjectReadFileInput, ProjectWriteFileInput, methods};
use vanish_client::files::document::{Document, Read, SAVE_AFTER, Write};
use vanish_client::files::notebook::{self, Notebook};
use vanish_client::files::table::Table;
use vanish_client::files::viewer::{self, Viewer};
use vanish_client::files::wire::{self, Failure};
use vanish_client::files::{picture, text};
use vanish_client::{CommandError, ServerKey};

use super::touched::{self, Touch};
use super::{ATTACHED, Wanted, shared, small};
use crate::ask::try_ask;
use crate::live::Listening;
use crate::work::{Listeners, Work};

/// A text up to this size is loaded without a question. The server's read gives its first 1 MB;
/// the editor needs about seven times the size of what it shows.
const LOADED: u64 = 20 * 1024 * 1024;
/// Larger ones are not loaded at all.
const LOADABLE: u64 = 100 * 1024 * 1024;
/// The largest TIFF that is made into an image the app can draw.
const TIFF: u64 = 50 * 1024 * 1024;
const UNREADABLE: &str =
    "The file could not be accessed or read. It may be missing or inaccessible.";
/// A file that comes back on screen is read again when it is older than this.
const OLD: Duration = Duration::from_secs(10);

/// What shows a file, by its name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PropEnum)]
pub enum FileKind {
    Text,
    Markdown,
    Table,
    Notebook,
    Html,
    Diagram,
    Image,
    Video,
    Audio,
    Archive,
    Database,
    Font,
    Other,
}

impl From<Viewer> for FileKind {
    fn from(viewer: Viewer) -> Self {
        match viewer {
            Viewer::Text => Self::Text,
            Viewer::Markdown => Self::Markdown,
            Viewer::Table => Self::Table,
            Viewer::Notebook => Self::Notebook,
            Viewer::Html => Self::Html,
            Viewer::Diagram => Self::Diagram,
            Viewer::Image => Self::Image,
            Viewer::Video => Self::Video,
            Viewer::Audio => Self::Audio,
            Viewer::Archive => Self::Archive,
            Viewer::Database => Self::Database,
            Viewer::Font => Self::Font,
        }
    }
}

/// What there is of a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PropEnum)]
pub enum FilePhase {
    Loading,
    Text,
    Image,
    /// It is a folder.
    Folder,
    /// Nothing here shows it.
    #[prop(rename = "none")]
    Unknown,
    Failed,
}

/// The size of a table.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct TableSize {
    pub columns: Vec<String>,
    pub rows: u32,
    /// Not every row or column is shown.
    pub cut: bool,
}

/// What a notebook is.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct NotebookSize {
    /// The language of its code.
    pub language: String,
    pub cells: u32,
}

/// What a cell of a notebook holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PropEnum)]
pub enum NotebookCellKind {
    Markdown,
    Code,
    Raw,
}

impl From<notebook::CellKind> for NotebookCellKind {
    fn from(kind: notebook::CellKind) -> Self {
        match kind {
            notebook::CellKind::Markdown => Self::Markdown,
            notebook::CellKind::Code => Self::Code,
            notebook::CellKind::Raw => Self::Raw,
        }
    }
}

/// What a cell printed: a text, or where to load a picture.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct NotebookOutput {
    pub text: Option<String>,
    pub image: Option<String>,
}

/// A cell of a notebook.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct NotebookCell {
    pub kind: NotebookCellKind,
    pub source: String,
    pub outputs: Vec<NotebookOutput>,
}

impl From<&notebook::Cell> for NotebookCell {
    fn from(cell: &notebook::Cell) -> Self {
        let output = |output: &notebook::Output| match output {
            notebook::Output::Text(text) => NotebookOutput {
                text: Some(text.clone()),
                image: None,
            },
            notebook::Output::Picture(address) => NotebookOutput {
                text: None,
                image: Some(address.clone()),
            },
        };
        Self {
            kind: cell.kind.into(),
            source: cell.source.clone(),
            outputs: cell.outputs.iter().map(output).collect(),
        }
    }
}

/// A local copy of an edit and the exact file it began with.
#[derive(Debug, JsObject)]
pub struct FileDraft {
    pub original: String,
    pub text: String,
}

/// How an open file stands.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct FileState {
    pub phase: FilePhase,
    pub kind: FileKind,
    pub bytes: f64,
    pub lines: u32,
    /// Why it could not be loaded.
    pub message: Option<SharedString>,
    /// Another number whenever a text came from outside: the editor starts over with it.
    pub generation: u32,
    /// Only the start of the file is here.
    pub partial: bool,
    /// The rest is loaded when `loadAll` asks for it.
    pub offered: bool,
    pub editable: bool,
    pub read_only: bool,
    pub unsaved: bool,
    pub saving: bool,
    /// Somebody else changed the file: the user has to choose.
    pub conflict: bool,
    /// Why the last write failed.
    pub problem: Option<SharedString>,
    /// Where an image is loaded from.
    pub url: Option<SharedString>,
    pub table: Option<TableSize>,
    /// Missing for a notebook that cannot be read: it shows as text.
    pub notebook: Option<NotebookSize>,
}

/// Lines for a quote, with the name of their language for Markdown.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct TextQuote {
    pub text: String,
    pub language: String,
}

/// Lines from 0, both ends included.
#[derive(Debug, Clone, Copy, PartialEq, Eq, JsObject)]
pub struct LineSpan {
    pub first: u32,
    pub last: u32,
}

enum Found {
    Text(Read),
    Image(String),
    Folder,
    Unknown,
    Failed(String),
}

struct Shared {
    server: ServerKey,
    folder: String,
    path: String,
    viewer: Viewer,
    phase: Cell<FilePhase>,
    message: RefCell<Option<String>>,
    url: RefCell<Option<String>>,
    /// Counts the images.
    images: Cell<u32>,
    document: RefCell<Document>,
    /// The text the rows were found in, and the rows.
    table: RefCell<Option<(String, Table)>>,
    notebook: RefCell<Option<Notebook>>,
    /// Loaded whole although it is large, or on the way.
    asked_for: Cell<bool>,
    /// A large file is here to its end.
    whole: Cell<bool>,
    loads: Cell<u64>,
    save_at: Cell<Option<Instant>>,
    on_screen: Cell<bool>,
    stale: Cell<bool>,
    read_at: Cell<Option<Instant>>,
    told: RefCell<Option<FileState>>,
    touched: RefCell<Option<Listening>>,
    work: Rc<Work>,
    listeners: Listeners,
}

/// A file of a folder on a server. What is typed is written after a short rest.
#[class]
pub struct OpenFile(Rc<Shared>);

impl Drop for OpenFile {
    fn drop(&mut self) {
        self.0.work.end();
        self.0.touched.take();
    }
}

#[class]
impl OpenFile {
    /// A path is relative to the folder, or absolute. With `attachment:<id>` as the folder it is
    /// the name of a file that came with a message.
    pub fn new(server: String, folder: String, path: String) -> Self {
        Self(Rc::new(Shared {
            server: ServerKey::new(server),
            folder,
            viewer: viewer::of(&path),
            path,
            phase: Cell::new(FilePhase::Loading),
            message: RefCell::default(),
            url: RefCell::default(),
            images: Cell::new(0),
            document: RefCell::default(),
            table: RefCell::default(),
            notebook: RefCell::default(),
            asked_for: Cell::new(false),
            whole: Cell::new(false),
            loads: Cell::new(0),
            save_at: Cell::default(),
            on_screen: Cell::new(false),
            stale: Cell::new(false),
            read_at: Cell::new(None),
            told: RefCell::default(),
            touched: RefCell::default(),
            work: Rc::default(),
            listeners: Listeners::default(),
        }))
    }

    /// How it stands.
    pub fn state(&self) -> FileState {
        self.0.state()
    }

    /// The text to show.
    pub fn text(&self) -> String {
        self.0.document.borrow().text().to_owned()
    }

    /// Called only when the app is keeping a local copy, outside the typing path.
    pub fn draft(&self) -> Option<FileDraft> {
        let document = self.0.document.borrow();
        document.unsaved().then(|| FileDraft {
            original: document.disk().text.clone(),
            text: document.text().to_owned(),
        })
    }

    /// Before run, so a late reply cannot replace edits from the last session.
    pub fn recover(&self, draft: FileDraft) {
        if self.0.phase.get() != FilePhase::Loading || self.0.attached() {
            return;
        }
        self.0
            .document
            .replace(Document::recover(draft.original, draft.text));
        self.0.phase.set(FilePhase::Text);
        self.0.post();
    }

    /// Hears that the state changed.
    pub fn on_change(&self, listener: Callback<()>) {
        self.0.listeners.add(listener);
    }

    /// Loads it and works for as long as it is used. Call it once and do not wait for it.
    pub async fn run(this: Instance<Self>) {
        let work = this.with(|file| {
            if file.0.document.borrow().unsaved() {
                file.0.save();
            } else {
                file.0.load();
            }
            file.0.listen();
            file.0.work.clone()
        });
        drop(this);
        work.run().await;
    }

    /// The cells of a row of a table, from 0 below the names of the columns.
    pub fn cells(&self, row: u32) -> Vec<String> {
        let table = self.0.table.borrow();
        table
            .as_ref()
            .map(|(text, table)| table.cells(text, row as usize))
            .unwrap_or_default()
    }

    /// A cell of a notebook, from 0.
    pub fn notebook_cell(&self, index: u32) -> Option<NotebookCell> {
        let notebook = self.0.notebook.borrow();
        notebook
            .as_ref()?
            .cells
            .get(index as usize)
            .map(NotebookCell::from)
    }

    /// The text without its front matter, for reading.
    pub fn markdown(&self) -> String {
        text::without_front_matter(self.0.document.borrow().text()).to_owned()
    }

    /// Ticks the box of one task, counted from 0 over the document.
    pub fn toggle_task(&self, index: u32, checked: bool) {
        let next = text::toggle_task(self.0.document.borrow().text(), index as usize, checked);
        if let Some(next) = next {
            self.0.edit(|document| document.replace(next));
        }
    }

    /// Lines to quote, from 0.
    pub fn quote(&self, first: u32, last: u32) -> TextQuote {
        TextQuote {
            text: text::lines(
                self.0.document.borrow().text(),
                first as usize,
                last as usize,
            )
            .to_owned(),
            language: text::language(&self.0.path),
        }
    }

    /// Where lines that were quoted are now, the nearest first. Null: they are gone.
    pub fn relocate(&self, quoted: String, first: u32, last: u32) -> Option<LineSpan> {
        let document = self.0.document.borrow();
        let (first, last) =
            text::relocate(document.text(), &quoted, first as usize, last as usize)?;
        Some(LineSpan {
            first: small(first),
            last: small(last),
        })
    }

    /// Takes the text of the editor and says whether the tab has unsaved text.
    pub fn edit(&self, text: String) -> bool {
        self.0.edit(|document| document.edit(text))
    }

    /// Writes what is not on disk yet.
    pub fn save(&self) {
        self.0.save();
    }

    /// Writes over the file that somebody else changed.
    pub fn overwrite(&self) {
        let write = self.0.document.borrow_mut().overwrite();
        self.0.send(write);
    }

    /// Drops what is not on disk and shows what is.
    pub fn discard(&self) {
        self.0.document.borrow_mut().discard();
        self.0.load();
        self.0.post();
    }

    /// Loads the rest of a large file.
    pub fn load_all(&self) {
        self.0.asked_for.set(true);
        self.0.load();
        self.0.post();
    }

    /// Reads it again, unless there is something to save.
    pub fn refresh(&self) {
        self.0.load();
    }

    /// Says whether it is on screen: only then it follows what happens in the folder.
    pub fn watch(&self, on: bool) {
        self.0.on_screen.set(on);
        let old = self.0.read_at.get().is_some_and(|at| at.elapsed() >= OLD);
        if on && (self.0.stale.take() || old || self.0.document.borrow().needs_read()) {
            self.0.load();
        }
    }
}

impl Shared {
    fn state(&self) -> FileState {
        let document = self.document.borrow();
        let shows_text = self.phase.get() == FilePhase::Text;
        let disk = document.disk();
        let partial = shows_text && disk.truncated && !self.whole.get();
        FileState {
            phase: self.phase.get(),
            kind: if self.phase.get() == FilePhase::Unknown && self.viewer.reads_text() {
                FileKind::Other
            } else {
                self.viewer.into()
            },
            #[expect(clippy::cast_precision_loss, reason = "no file has that many bytes")]
            bytes: disk.bytes as f64,
            lines: if shows_text {
                small(document.lines())
            } else {
                0
            },
            message: self.message.borrow().as_ref().map(shared),
            generation: document.generation() + self.images.get(),
            partial,
            offered: partial && !self.asked_for.get() && (LOADED..LOADABLE).contains(&disk.bytes),
            editable: shows_text && document.editable(),
            read_only: shows_text && !document.editable() && !self.attached(),
            unsaved: document.unsaved(),
            saving: document.saving(),
            conflict: document.conflict(),
            problem: document.failure().map(shared),
            url: self.url.borrow().as_ref().map(shared),
            table: self.table.borrow().as_ref().map(|(_, table)| TableSize {
                columns: table.columns().to_vec(),
                rows: small(table.len()),
                cut: table.cut(),
            }),
            notebook: self
                .notebook
                .borrow()
                .as_ref()
                .map(|notebook| NotebookSize {
                    language: notebook.language.clone(),
                    cells: small(notebook.cells.len()),
                }),
        }
    }

    /// Tells TSX when there is something to tell: typing alone changes nothing here.
    fn post(&self) {
        let state = self.state();
        if self.told.borrow().as_ref() != Some(&state) {
            self.told.replace(Some(state));
            self.listeners.post();
        }
    }

    fn listen(self: &Rc<Self>) {
        let me = Rc::downgrade(self);
        let heard = touched::listen(self.server.clone(), self.folder.clone(), move |touch| {
            let Some(me) = me.upgrade() else { return };
            if touch == Touch::Connected && me.document.borrow().unsaved() {
                me.save();
            } else if touch == Touch::Connected
                && me.read_at.get().is_none()
                && me.phase.get() == FilePhase::Loading
            {
                // Its first read is under way.
            } else if me.on_screen.get() {
                me.load();
            } else {
                me.stale.set(true);
            }
        });
        self.touched.replace(Some(heard));
    }

    /// It came with a message: nobody changes it.
    fn attached(&self) -> bool {
        self.folder.starts_with(ATTACHED)
    }

    fn load(self: &Rc<Self>) {
        if self.document.borrow().needs_read() {
            self.verify(false);
            return;
        }
        // The address of an image ends after a while, its text stays what it is.
        let known = matches!(self.phase.get(), FilePhase::Text | FilePhase::Unknown);
        if self.document.borrow().unsaved() || (known && self.attached()) {
            return;
        }
        let load = self.loads.get() + 1;
        self.loads.set(load);
        let me = self.clone();
        self.work.start(async move {
            let found = me.find().await;
            if me.loads.get() == load {
                me.take(found, load).await;
            }
        });
    }

    /// Where the image is loaded from.
    async fn picture(&self) -> Result<String, String> {
        let name = self.path.to_lowercase();
        if !name.ends_with(".tif") && !name.ends_with(".tiff") {
            return super::address(&self.server, &self.folder, &self.path, Wanted::View).await;
        }
        let bytes = super::bytes_up_to(&self.server, &self.folder, &self.path, TIFF).await?;
        let bytes = bytes.ok_or("This file is too large to preview.")?;
        let work = blocking(move || {
            picture::from_tiff(&bytes).map(|png| super::as_url("image/png", &png))
        });
        work.await.map_err(|error| error.to_string())?
    }

    async fn find(&self) -> Found {
        if self.viewer == Viewer::Image {
            return match self.picture().await {
                Ok(url) => Found::Image(url),
                Err(why) => Found::Failed(why),
            };
        }
        if !self.viewer.reads_text() {
            return Found::Unknown;
        }
        if self.attached() {
            return self.full_text().await;
        }
        match self.read_text().await {
            Ok(Some(read)) => Found::Text(read),
            Ok(None) => Found::Failed(format!("'{}' does not exist.", self.path)),
            Err(error) => match wire::failure(&error) {
                Failure::NotAFile => Found::Folder,
                Failure::Binary => Found::Unknown,
                Failure::Failed => Found::Failed(UNREADABLE.to_owned()),
                Failure::Other(why) => Found::Failed(why),
                Failure::ChangedOnDisk | Failure::Unknown => Found::Failed(error.to_string()),
            },
        }
    }

    async fn read_text(&self) -> Result<Option<Read>, CommandError> {
        let input = ProjectReadFileInput {
            cwd: self.folder.clone(),
            relative_path: self.path.clone(),
            allow_missing: Some(true),
        };
        try_ask::<methods::ProjectsReadFile>(&self.server, &input)
            .await
            .map(wire::read)
    }

    async fn full_text(&self) -> Found {
        // The file can grow between the first read and this request.
        let limit = if self.attached() || self.asked_for.get() {
            LOADABLE
        } else {
            LOADED
        };
        let read = super::bytes_up_to(&self.server, &self.folder, &self.path, limit);
        let bytes = match read.await {
            Ok(Some(bytes)) => bytes,
            Ok(None) => return Found::Failed("This file is too large to preview.".to_owned()),
            Err(why) => return Found::Failed(why),
        };
        let size = bytes.len() as u64;
        match blocking(move || text::decode(bytes)).await {
            Ok(Some(text)) => Found::Text(Read {
                text,
                bytes: size,
                truncated: !self.attached(),
                read_only: true,
            }),
            Ok(None) => Found::Unknown,
            Err(error) => Found::Failed(error.to_string()),
        }
    }

    async fn take(self: &Rc<Self>, found: Found, load: u64) {
        let read = match found {
            Found::Text(read) => read,
            Found::Failed(why) => {
                // What is on screen is worth more than the reason why it could not be read again.
                let again = matches!(self.phase.get(), FilePhase::Text | FilePhase::Image);
                if !again || why.ends_with("does not exist.") {
                    self.message.replace(Some(why));
                    self.phase.set(FilePhase::Failed);
                }
                return self.post();
            }
            Found::Image(url) => {
                self.url.replace(Some(url));
                self.images.set(self.images.get() + 1);
                self.phase.set(FilePhase::Image);
                return self.loaded();
            }
            Found::Folder => {
                self.phase.set(FilePhase::Folder);
                return self.loaded();
            }
            Found::Unknown => {
                self.phase.set(FilePhase::Unknown);
                return self.loaded();
            }
        };
        self.show_text(read, load, self.full_text()).await;
    }

    async fn show_text(&self, read: Read, load: u64, complete: impl Future<Output = Found>) {
        let wanted = read.bytes < LOADED || (self.asked_for.get() && read.bytes < LOADABLE);
        if !read.truncated || !wanted {
            self.whole.set(false);
            return self.show(read).await;
        }
        // A matching prefix and length say nothing about the rest. Keep the existing
        // view in place during a refresh, with this read as a fallback if it fails.
        let fallback = if self.whole.get() && self.phase.get() == FilePhase::Text {
            Some(read)
        } else {
            self.whole.set(false);
            self.show(read).await;
            None
        };
        if self.loads.get() != load {
            return;
        }
        let full = complete.await;
        if self.loads.get() != load {
            return;
        }
        if let Found::Text(full) = full {
            if self.whole.get() && self.document.borrow().disk() == &full {
                return self.loaded();
            }
            self.whole.set(true);
            self.show(full).await;
        } else if let Some(read) = fallback {
            self.whole.set(false);
            self.show(read).await;
        }
    }

    async fn show(&self, read: Read) {
        let text =
            matches!(self.viewer, Viewer::Table | Viewer::Notebook).then(|| read.text.clone());
        self.document.borrow_mut().read(read);
        self.phase.set(FilePhase::Text);
        self.message.take();
        if let Some(text) = text {
            let load = self.loads.get();
            if self.viewer == Viewer::Table {
                let tabs = self.path.to_lowercase().ends_with(".tsv");
                let table = blocking(move || {
                    let table = Table::read(&text, tabs);
                    (text, table)
                })
                .await;
                if self.loads.get() != load {
                    return;
                }
                self.table.replace(table.ok());
            } else {
                let notebook = blocking(move || notebook::parse(&text)).await;
                if self.loads.get() != load {
                    return;
                }
                self.notebook.replace(notebook.ok().flatten());
            }
        }
        self.loaded();
    }

    fn loaded(&self) {
        self.read_at.set(Some(Instant::now()));
        self.post();
    }

    fn edit(self: &Rc<Self>, change: impl FnOnce(&mut Document)) -> bool {
        let mut document = self.document.borrow_mut();
        if self.phase.get() != FilePhase::Text || !document.editable() {
            return false;
        }
        let visible = |doc: &Document| (doc.unsaved(), doc.lines(), doc.generation());
        let before = visible(&document);
        change(&mut document);
        let changed = before != visible(&document);
        let dirty = document.unsaved();
        drop(document);
        // A refresh started before typing may arrive after the save. The editor
        // also echoes setValue on a reset, while the requested reload is in flight.
        if dirty || changed {
            self.loads.set(self.loads.get() + 1);
        }
        if changed {
            self.post();
        }
        if dirty {
            self.schedule_save();
        }
        dirty
    }

    fn schedule_save(self: &Rc<Self>) {
        let deadline = Instant::now() + Duration::from_millis(SAVE_AFTER);
        if self.save_at.replace(Some(deadline)).is_some() {
            return;
        }
        let me = self.clone();
        self.work.start(async move {
            while let Some(at) = me.save_at.get() {
                let remaining = at.saturating_duration_since(Instant::now());
                if remaining.is_zero() {
                    me.save_at.set(None);
                    me.save();
                    break;
                }
                timer(remaining).await;
            }
        });
    }

    fn save(self: &Rc<Self>) {
        if self.document.borrow().needs_read() {
            self.verify(true);
            return;
        }
        let write = self.document.borrow_mut().save();
        self.send(write);
    }

    fn verify(self: &Rc<Self>, retry: bool) {
        if !self.document.borrow_mut().verify(retry) {
            return;
        }
        self.post();
        let me = self.clone();
        self.work.start(async move {
            let retry = me.checked(me.read_text().await);
            me.post();
            if retry {
                me.save();
            }
        });
    }

    fn checked(&self, result: Result<Option<Read>, CommandError>) -> bool {
        let mut document = self.document.borrow_mut();
        match result {
            Ok(read) => document.verified(read),
            Err(error) if matches!(wire::failure(&error), Failure::NotAFile | Failure::Binary) => {
                document.verified(None)
            }
            Err(_) => {
                document.unavailable();
                false
            }
        }
    }

    fn send(self: &Rc<Self>, write: Option<Write>) {
        let Some(write) = write else { return };
        self.post();
        let me = self.clone();
        self.work.start(async move {
            let input = ProjectWriteFileInput {
                cwd: me.folder.clone(),
                relative_path: me.path.clone(),
                contents: write.text,
                if_revisions: write.replaces,
            };
            let answer = try_ask::<methods::ProjectsWriteFile>(&me.server, &input).await;
            let more = match answer {
                Ok(_) => me.document.borrow_mut().saved(),
                Err(error) => {
                    me.document
                        .borrow_mut()
                        .refused(wire::write_failure(&error));
                    false
                }
            };
            if me.viewer == Viewer::Table && !more {
                let text = me.document.borrow().text().to_owned();
                let table = Table::read(&text, me.path.to_lowercase().ends_with(".tsv"));
                me.table.replace(Some((text, table)));
            } else if me.viewer == Viewer::Notebook && !more {
                me.notebook
                    .replace(notebook::parse(me.document.borrow().text()));
            }
            me.post();
            if more {
                me.save();
            } else if me.document.borrow().needs_read() {
                me.verify(false);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resetting_the_editor_keeps_the_requested_disk_reload() {
        let file = OpenFile::new("local".to_owned(), "work".to_owned(), "notes.md".to_owned());
        file.0.phase.set(FilePhase::Text);
        file.0.document.borrow_mut().read(Read {
            text: "original".to_owned(),
            ..Read::default()
        });
        assert!(file.edit("mine".to_owned()));
        file.discard();
        let reload = file.0.loads.get();
        assert_eq!(file.text(), "original");
        // The editor reports setValue through the same callback as typing.
        assert!(!file.edit(file.text()));
        assert_eq!(file.0.loads.get(), reload);
        assert!(file.edit("new typing".to_owned()));
        assert_ne!(file.0.loads.get(), reload);
    }

    #[test]
    fn an_undo_stays_in_the_tab_when_the_file_cannot_be_read_back() {
        let file = OpenFile::new("local".to_owned(), "work".to_owned(), "notes.md".to_owned());
        let me = &file.0;
        me.phase.set(FilePhase::Text);
        let error = |tag: &str| CommandError::Refused {
            tag: Some(tag.to_owned()),
            message: "Disk full.".to_owned(),
        };
        {
            let mut document = me.document.borrow_mut();
            document.read(Read {
                text: "original".to_owned(),
                ..Read::default()
            });
            document.edit("second".to_owned());
            document.save().unwrap();
            document.edit("original".to_owned());
            document.refused(wire::write_failure(&error("operation_failed")));
            assert!(document.verify(false));
        }
        assert!(file.state().saving && file.state().unsaved);
        assert!(!me.checked(Err(CommandError::ConnectionLost)));
        assert!(file.state().problem.is_some() && file.state().unsaved);
        assert!(!file.state().saving && !file.state().conflict);
        assert!(me.document.borrow_mut().verify(true));
        assert!(!me.checked(Err(error("binary_file"))));
        assert!(file.state().conflict && file.state().unsaved);
        assert_eq!(file.text(), "original");
    }

    fn previously_loaded() -> OpenFile {
        let file = OpenFile::new("local".into(), "work".into(), "large.txt".into());
        file.0.phase.set(FilePhase::Text);
        file.0.whole.set(true);
        let text = "a".repeat(1024 * 1024) + "A";
        file.0.document.borrow_mut().read(Read {
            bytes: text.len() as u64,
            text,
            truncated: true,
            read_only: true,
        });
        file
    }
    fn refresh(file: &OpenFile, prefix: String, bytes: u64, complete: impl Future<Output = Found>) {
        let read = Read {
            text: prefix,
            bytes,
            truncated: true,
            read_only: false,
        };
        tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap()
            .block_on(file.0.show_text(read, 0, complete));
    }

    #[test]
    fn refresh_shows_the_new_last_byte_when_size_and_prefix_match() {
        let file = previously_loaded();
        let mut full = file.0.document.borrow().disk().clone();
        full.text.pop();
        full.text.push('B');
        refresh(
            &file,
            "a".repeat(1024 * 1024),
            full.bytes,
            std::future::ready(Found::Text(full)),
        );
        assert!(file.text().ends_with('B'), "the last byte stayed stale");
        assert!(!file.state().partial);
    }

    #[test]
    fn refresh_shows_a_new_preview_when_the_file_outgrows_the_auto_load_limit() {
        let file = previously_loaded();
        refresh(&file, "b".repeat(1024 * 1024), 21 * 1024 * 1024, async {
            panic!("large download needs consent")
        });
        assert!(file.state().partial && file.state().offered && file.text().starts_with('b'));
    }

    #[test]
    fn failed_refresh_leaves_the_new_prefix_marked_as_partial() {
        let file = previously_loaded();
        refresh(
            &file,
            "new prefix".into(),
            2 * 1024 * 1024,
            std::future::ready(Found::Failed("offline".into())),
        );
        assert_eq!(file.text(), "new prefix");
        assert!(file.state().partial);
    }

    #[test]
    fn a_late_download_cannot_replace_a_newer_read() {
        let file = previously_loaded();
        let mut old = file.0.document.borrow().disk().clone();
        old.text.push_str("outdated");
        refresh(&file, "old".into(), old.bytes, async {
            file.0.loads.set(1);
            file.0.whole.set(false);
            file.0
                .show(Read {
                    text: "new".into(),
                    bytes: 3,
                    ..Read::default()
                })
                .await;
            Found::Text(old)
        });
        assert_eq!(file.text(), "new");
        assert!(file.state().editable);
    }

    #[test]
    fn a_large_file_can_reappear_unchanged_after_removal() {
        let file = previously_loaded();
        file.0.phase.set(FilePhase::Failed);
        let full = file.0.document.borrow().disk().clone();
        refresh(
            &file,
            "a".repeat(1024 * 1024),
            full.bytes,
            std::future::ready(Found::Text(full)),
        );
        assert_eq!(file.state().phase, FilePhase::Text);
        assert!(!file.state().partial);
    }
}
