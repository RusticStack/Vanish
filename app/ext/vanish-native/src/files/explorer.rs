//! The tree of a folder.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};

use nsh_core::prelude::*;
use tokio::sync::Semaphore;
use vanish_client::ServerKey;
use vanish_client::contracts::{ProjectListEntriesInput, ProjectSearchEntriesInput, methods};
use vanish_client::files::tree::{Item, Tree, of_files};
use vanish_client::files::wire;

use super::shared;
use super::touched::{self, Touch};
use crate::ask::ask;
use crate::git::{FolderStatus, Hearing};
use crate::live::Listening;
use crate::work::{Listeners, Work};

/// Folders read at once.
const READS: usize = 4;
/// What the server gives and takes at most.
const FOUND: u64 = 200;
const QUERY: usize = 256;
/// A tree that comes back on screen is read again when it is older than this.
const OLD: Duration = Duration::from_secs(10);

/// How a tree stands.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct TreeState {
    /// Nothing is there yet.
    pub loading: bool,
    /// Folders are being read, also when there is something to show.
    pub busy: bool,
    /// Why the folder could not be read.
    pub problem: Option<SharedString>,
    /// A search has no answer yet.
    pub searching: bool,
    /// Some of the entries are not shown.
    pub truncated: bool,
    pub some_closed: bool,
    /// There is a folder to open or close.
    pub folders: bool,
    pub empty: bool,
    /// Another number whenever the rows or their marks changed.
    pub listing: u32,
}

/// What a row says besides its name.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct TreeRow {
    pub folder: bool,
    pub ignored: bool,
    pub loading: bool,
    /// It, or something in it, differs from the last commit.
    pub changed: bool,
    /// Why the folder could not be read.
    pub failure: Option<SharedString>,
}

/// A row of a tree of paths, with those under it.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct PathItem {
    pub id: SharedString,
    pub label: SharedString,
    pub children: Option<Vec<PathItem>>,
    /// It is a folder, also when nothing of it was read yet.
    pub expandable: Option<bool>,
}

impl From<&Item> for PathItem {
    fn from(item: &Item) -> Self {
        Self {
            id: shared(&item.path),
            label: shared(&item.label),
            children: item
                .folder
                .then(|| item.children.iter().map(Self::from).collect()),
            expandable: item.folder.then_some(true),
        }
    }
}

struct Shared {
    server: ServerKey,
    folder: String,
    tree: RefCell<Tree>,
    /// The rows as TSX has them.
    items: RefCell<Vec<Item>>,
    listing: Cell<u32>,
    query: RefCell<String>,
    searching: Cell<bool>,
    on_screen: Cell<bool>,
    /// Files changed while it was away.
    stale: Cell<bool>,
    read_at: Cell<Option<Instant>>,
    reads: Rc<Semaphore>,
    status: RefCell<Option<(Rc<FolderStatus>, Hearing)>>,
    touched: RefCell<Option<Listening>>,
    work: Rc<Work>,
    listeners: Listeners,
}

/// The tree of a folder on a server. Folders are read as they open.
#[class]
pub struct Explorer(Rc<Shared>);

impl Drop for Explorer {
    fn drop(&mut self) {
        self.0.work.end();
        self.0.touched.take();
        self.0.status.take();
    }
}

#[class]
impl Explorer {
    /// Makes a tree whose folders `open` are open.
    pub fn new(server: String, folder: String, open: Vec<String>) -> Self {
        Self(Rc::new(Shared {
            server: ServerKey::new(server),
            folder,
            tree: RefCell::new(Tree::new(open)),
            items: RefCell::default(),
            listing: Cell::new(0),
            query: RefCell::default(),
            searching: Cell::new(false),
            on_screen: Cell::new(false),
            stale: Cell::new(false),
            read_at: Cell::new(None),
            reads: Rc::new(Semaphore::new(READS)),
            status: RefCell::default(),
            touched: RefCell::default(),
            work: Rc::default(),
            listeners: Listeners::default(),
        }))
    }

    /// How it stands.
    pub fn state(&self) -> TreeState {
        let tree = self.0.tree.borrow();
        let items = self.0.items.borrow();
        TreeState {
            loading: tree.loading(),
            busy: tree.busy(),
            problem: tree.problem().map(shared),
            searching: self.0.searching.get(),
            truncated: tree.truncated(),
            some_closed: tree.some_closed(),
            folders: items.iter().any(|item| item.folder),
            empty: items.is_empty(),
            listing: self.0.listing.get(),
        }
    }

    /// Hears that the state changed.
    pub fn on_change(&self, listener: Callback<()>) {
        self.0.listeners.add(listener);
    }

    /// Reads for as long as the tree is used. Call it once and do not wait for it.
    pub async fn run(this: Instance<Self>) {
        let work = this.with(|tree| {
            tree.0.read_wanted();
            tree.0.listen();
            tree.0.work.clone()
        });
        drop(this);
        work.run().await;
    }

    /// The rows, those of closed folders left out.
    pub fn items(&self) -> Vec<PathItem> {
        self.0.items.borrow().iter().map(PathItem::from).collect()
    }

    /// The ids of the open rows.
    pub fn open_rows(&self) -> Vec<String> {
        self.0.tree.borrow().open_rows()
    }

    /// The open folders, to remember them.
    pub fn open_folders(&self) -> Vec<String> {
        self.0
            .tree
            .borrow()
            .open_folders()
            .map(str::to_owned)
            .collect()
    }

    /// What a row says.
    pub fn row(&self, path: String) -> TreeRow {
        let tree = self.0.tree.borrow();
        let row = tree.row(&path);
        TreeRow {
            folder: row.folder,
            ignored: row.ignored,
            loading: row.loading,
            changed: row.changed,
            failure: tree.failure(&path).map(shared),
        }
    }

    /// The id of the row that shows a path: folders drawn in one row have the last one's.
    pub fn row_of(&self, path: String) -> String {
        self.0.tree.borrow().row_of(&path)
    }

    /// Opens or closes a folder.
    pub fn set_open(&self, path: String, open: bool) {
        self.0.tree.borrow_mut().set_open(&path, open);
        self.0.moved();
    }

    /// Opens every folder that is known and not ignored.
    pub fn open_all(&self) {
        self.0.tree.borrow_mut().open_all();
        self.0.moved();
    }

    /// Closes every folder.
    pub fn close_all(&self) {
        self.0.tree.borrow_mut().close_all();
        self.0.moved();
    }

    /// Opens the folders above a path.
    pub fn reveal(&self, path: String) {
        self.0.tree.borrow_mut().reveal(&path);
        self.0.moved();
    }

    /// Shows what a search by name finds; an empty text shows the folders again.
    pub fn find(&self, text: String) {
        let query: String = text.trim().chars().take(QUERY).collect();
        if *self.0.query.borrow() == query {
            return;
        }
        let none = query.is_empty();
        self.0.query.replace(query);
        self.0.searching.set(!none);
        if none {
            self.0.tree.borrow_mut().show_found(None);
            self.0.moved();
        } else {
            self.0.search();
            self.0.listeners.post();
        }
    }

    /// Reads everything on screen again.
    pub fn refresh(&self) {
        self.0.refresh();
    }

    /// Says whether it is on screen: only then it follows what happens in the folder.
    pub fn watch(&self, on: bool) {
        self.0.on_screen.set(on);
        if !on {
            self.0.status.take();
            return;
        }
        self.0.follow_status();
        let old = self.0.read_at.get().is_some_and(|at| at.elapsed() >= OLD);
        if self.0.stale.take() || old {
            self.0.refresh();
        }
    }
}

impl Shared {
    fn listen(self: &Rc<Self>) {
        let me = Rc::downgrade(self);
        let heard = touched::listen(self.server.clone(), self.folder.clone(), move |touch| {
            let Some(me) = me.upgrade() else { return };
            // The first connection answers the reads that wait for it.
            if touch == Touch::Connected
                && me.read_at.get().is_none()
                && me.tree.borrow().problem().is_none()
            {
                return;
            }
            if me.on_screen.get() {
                me.refresh();
            } else {
                me.stale.set(true);
            }
        });
        self.touched.replace(Some(heard));
    }

    fn follow_status(self: &Rc<Self>) {
        let status = FolderStatus::of(&self.server, &self.folder);
        let me: Weak<Self> = Rc::downgrade(self);
        let hearing = status.listen(move || {
            if let Some(me) = me.upgrade() {
                me.mark();
            }
        });
        self.status.replace(Some((status, hearing)));
        self.mark();
    }

    /// Marks the files that differ from the last commit.
    fn mark(&self) {
        let files: Option<Vec<String>> = self.status.borrow().as_ref().and_then(|(status, _)| {
            let status = status.now()?;
            Some(
                status
                    .local
                    .files
                    .iter()
                    .map(|file| file.path.clone())
                    .collect(),
            )
        });
        let marked = files.is_some_and(|files| self.tree.borrow_mut().set_changed(files));
        if marked {
            self.listing.set(self.listing.get() + 1);
            self.listeners.post();
        }
    }

    /// The tree changed: reads what came on screen and tells TSX.
    fn moved(self: &Rc<Self>) {
        self.read_wanted();
        self.show();
    }

    fn show(&self) {
        let items = self.tree.borrow().items();
        self.items.replace(items);
        self.listing.set(self.listing.get() + 1);
        self.listeners.post();
    }

    fn refresh(self: &Rc<Self>) {
        let folders = self.tree.borrow_mut().refresh();
        for folder in folders {
            self.read(folder);
        }
        if !self.query.borrow().is_empty() {
            self.search();
        }
        self.listeners.post();
    }

    fn read_wanted(self: &Rc<Self>) {
        let wanted = self.tree.borrow_mut().wanted();
        for folder in wanted {
            self.read(folder);
        }
    }

    fn read(self: &Rc<Self>, path: String) {
        let me = self.clone();
        self.work.start(async move {
            // Closed never: the semaphore lives as long as the tree.
            let _place = me.reads.acquire().await;
            let input = ProjectListEntriesInput {
                cwd: me.folder.clone(),
                // Without a path the server lists every file, also those of closed folders.
                directory_path: Some(path.clone()),
            };
            let answer = ask::<methods::ProjectsListEntries>(&me.server, &input).await;
            if answer.is_ok() {
                me.read_at.set(Some(Instant::now()));
            }
            let answer = answer.map(|answer| (wire::entries(answer.entries), answer.truncated));
            me.tree.borrow_mut().listed(&path, answer);
            me.moved();
        });
    }

    fn search(self: &Rc<Self>) {
        let me = self.clone();
        let query = self.query.borrow().clone();
        self.work.start(async move {
            let input = ProjectSearchEntriesInput {
                cwd: me.folder.clone(),
                query: query.clone(),
                limit: FOUND,
                kind: None,
                image_only: None,
            };
            let answer = ask::<methods::ProjectsSearchEntries>(&me.server, &input).await;
            if *me.query.borrow() != query {
                return;
            }
            me.searching.set(false);
            // Without an answer the hits of the search before stay.
            if let Ok(answer) = answer {
                let found = (wire::entries(answer.entries), answer.truncated);
                me.tree.borrow_mut().show_found(Some(found));
            }
            me.moved();
        });
    }
}

/// Changed files as a tree of rows. The id of a folder ends with `/`: a file that became a folder
/// is in the same comparison.
pub fn paths<'a>(paths: impl IntoIterator<Item = &'a str>) -> Vec<PathItem> {
    fn row(item: &Item) -> PathItem {
        let folder = PathItem {
            id: shared(format!("{}/", item.path)),
            children: Some(item.children.iter().map(row).collect()),
            ..PathItem::from(&Item {
                children: Vec::new(),
                ..item.clone()
            })
        };
        if item.folder {
            folder
        } else {
            PathItem::from(item)
        }
    }
    of_files(paths).iter().map(row).collect()
}
