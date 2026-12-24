//! What is known about the folders Git works in, shared by every screen that shows one.

use std::cell::{Cell, OnceCell, RefCell};
use std::collections::HashMap;
use std::rc::{Rc, Weak};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use nsh_core::prelude::*;
use tokio::sync::Notify;
use vanish_client::contracts::{VcsStatusStreamEvent, VcsStatusSubscriptionInput, methods};
use vanish_client::files::wire::may_have_written;
use vanish_client::git::progress::{DONE_FOR_MS, Done, Running, said};
use vanish_client::git::selection::Selection;
use vanish_client::git::status::{ChangedFile, Status, StatusEvent};
use vanish_client::git::{status::Local, wire};
use vanish_client::{Changes, Client, Feed, FeedEvent, ServerKey};

use super::views::Hearing;
use super::{ask, invented, queries, views, world};
pub use crate::live::keep_running as to_the_end;
use crate::live::{self, Listening};

/// How long the changes of an agent gather before they are read.
const AFTER_WORK: Duration = Duration::from_millis(400);

/// A folder of a server.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Folder {
    pub server: ServerKey,
    pub path: String,
}

/// Everything known about a folder. It stays when nobody looks, so that what was read last is
/// there at once the next time.
#[derive(Debug, Default)]
pub struct State {
    /// None until it was read. Its files are left out; see `files`.
    pub status: Option<Status>,
    /// The changed files as they were read last.
    pub files: Option<Vec<ChangedFile>>,
    /// Why the status cannot be read.
    pub error: Option<String>,
    pub running: Option<Running>,
    /// Ends the running command.
    pub cancel: Option<Rc<Notify>>,
    /// What was done, and when.
    pub done: Option<(Done, i64)>,
    /// The branch that is being checked out.
    pub switching: Option<String>,
    pub initializing: bool,
    pub selection: Selection,
}

impl State {
    pub fn branch(&self) -> Option<&str> {
        self.status.as_ref()?.local.branch.as_deref()
    }

    /// The changed files, when they are those of the present status.
    pub fn present_files(&self) -> Option<&[ChangedFile]> {
        let local = &self.status.as_ref()?.local;
        let files = self.files.as_deref()?;
        let sum = |lines: fn(&ChangedFile) -> u64| files.iter().map(lines).sum::<u64>();
        let same = sum(|file| file.insertions) == local.insertions
            && sum(|file| file.deletions) == local.deletions;
        same.then_some(files)
    }

    /// Takes over what a server read. Without `files` the ones known stay.
    pub fn read(&mut self, event: StatusEvent, files: bool) {
        let keep = |state: &mut Self, mut local: Local| {
            let read = std::mem::take(&mut local.files);
            if files {
                state.files = Some(read);
            }
            local
        };
        let event = match event {
            StatusEvent::All(local, remote) => StatusEvent::All(keep(self, local), remote),
            StatusEvent::Local(local) => StatusEvent::Local(keep(self, local)),
            remote @ StatusEvent::Remote(_) => remote,
        };
        self.status = Some(Status::after(self.status.take(), event));
        self.error = None;
        let branch = self.branch().map(str::to_owned);
        self.selection.on(branch.as_deref());
    }
}

/// How much of a folder's status is needed. Each has what the one before it has.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Detail {
    /// Its branch and how much changed.
    Local,
    /// And how far it is from the remote, which the server has to ask.
    Remote,
    /// And which files changed.
    Files,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Want {
    pub folder: Folder,
    pub detail: Detail,
}

/// The one subscription to the status of a folder. It asks for as much as its holders want, and
/// ends with the last of them.
struct Following {
    folder: Folder,
    /// None over invented repositories.
    feed: RefCell<Option<Feed<VcsStatusStreamEvent>>>,
    /// What the feed asked for.
    detail: Cell<Detail>,
    wanted: RefCell<Vec<Detail>>,
}

/// One who needs the status of a folder.
pub struct Hold {
    following: Rc<Following>,
    detail: Detail,
}

impl Hold {
    pub fn serves(&self, want: &Want) -> bool {
        self.detail == want.detail && self.following.folder == want.folder
    }
}

impl Drop for Hold {
    fn drop(&mut self) {
        let mut wanted = self.following.wanted.borrow_mut();
        if let Some(at) = wanted.iter().position(|detail| *detail == self.detail) {
            wanted.swap_remove(at);
        }
        drop(wanted);
        self.following.settle();
    }
}

thread_local! {
    static FOLDERS: RefCell<HashMap<Folder, State>> = RefCell::new(HashMap::new());
    static FOLLOWING: RefCell<HashMap<Folder, Weak<Following>>> = RefCell::new(HashMap::new());
    /// The folders that are read again in a moment. True: once more after that.
    static SOON: RefCell<HashMap<Folder, bool>> = RefCell::new(HashMap::new());
    static LISTENING: OnceCell<Listening> = const { OnceCell::new() };
}

/// Looks at a folder. One nobody asked about yet looks empty.
pub fn with<T>(folder: &Folder, look: impl FnOnce(&State) -> T) -> T {
    FOLDERS.with(|all| match all.borrow().get(folder) {
        Some(state) => look(state),
        None => look(&State::default()),
    })
}

/// Changes what is known about a folder, and shows it.
pub fn update<T>(folder: &Folder, change: impl FnOnce(&mut State) -> T) -> T {
    let result = quietly(folder, change);
    views::changed();
    result
}

/// The same for several folders at once: the caller says when it is to be shown.
pub fn quietly<T>(folder: &Folder, change: impl FnOnce(&mut State) -> T) -> T {
    FOLDERS.with(|all| change(all.borrow_mut().entry(folder.clone()).or_default()))
}

impl Following {
    /// Subscribes, also again after it failed.
    fn start(&self) {
        let Some(client) = live::client() else {
            return;
        };
        let detail = self.detail.get();
        let input = VcsStatusSubscriptionInput {
            cwd: self.folder.path.clone(),
            include_remote: Some(detail >= Detail::Remote),
            omit_working_tree_files: Some(detail < Detail::Files),
        };
        let server = self.folder.server.clone();
        let feed = client.watch::<methods::SubscribeVcsStatus>(server, &input);
        let ended = self.feed.replace(Some(feed));
        drop(ended);
    }

    /// Asks for more, or for less, when the holders want something else than before.
    fn settle(&self) {
        let most = self.wanted.borrow().iter().max().copied();
        if let Some(most) = most.filter(|most| *most != self.detail.get()) {
            self.detail.set(most);
            self.start();
        }
    }

    /// Takes what arrived. True when there was something.
    fn hear(&self, changes: &Changes) -> bool {
        let mut events = Vec::new();
        if let Some(feed) = self.feed.borrow_mut().as_mut()
            && changes.feeds.contains(&feed.id)
        {
            while let Some(event) = feed.try_next() {
                events.push(event);
            }
        }
        let heard = !events.is_empty();
        let detail = self.detail.get();
        quietly(&self.folder, |state| {
            for event in events {
                match event {
                    FeedEvent::Value(event) => {
                        let event = match wire::status_event(event) {
                            // Nothing about the remote was asked, so this is no news of it.
                            StatusEvent::All(local, _) if detail < Detail::Remote => {
                                StatusEvent::Local(local)
                            }
                            StatusEvent::Remote(_) if detail < Detail::Remote => continue,
                            event => event,
                        };
                        state.read(event, detail == Detail::Files);
                    }
                    // A whole status follows.
                    FeedEvent::Restarted => {}
                    FeedEvent::Failed(error) => {
                        state.status = None;
                        state.files = None;
                        state.error = Some(said(&error.to_string()).to_owned());
                    }
                }
            }
        });
        heard
    }
}

fn found(folder: &Folder) -> Option<Rc<Following>> {
    FOLLOWING.with(|all| all.borrow().get(folder).and_then(Weak::upgrade))
}

/// Subscribes to a folder, or joins who did already.
pub fn follow(want: Want) -> Hold {
    let Want { folder, detail } = want;
    let following = if let Some(following) = found(&folder) {
        following.wanted.borrow_mut().push(detail);
        following.settle();
        following
    } else {
        let following = Rc::new(Following {
            folder: folder.clone(),
            feed: RefCell::new(None),
            detail: Cell::new(detail),
            wanted: RefCell::new(vec![detail]),
        });
        following.start();
        FOLLOWING.with(|all| all.borrow_mut().insert(folder, Rc::downgrade(&following)));
        following
    };
    Hold { following, detail }
}

fn all_following() -> Vec<Rc<Following>> {
    FOLLOWING.with(|all| {
        let mut all = all.borrow_mut();
        all.retain(|_, held| held.strong_count() > 0);
        all.values().filter_map(Weak::upgrade).collect()
    })
}

/// The Git status of a folder, for whoever else in the app shows the folder. Everything that
/// shows it shares one subscription, which ends with the last.
pub struct FolderStatus {
    folder: Folder,
    _hold: Hold,
}

impl FolderStatus {
    /// Follows a folder with its changed files.
    pub fn of(server: &ServerKey, folder: &str) -> Rc<Self> {
        Self::holding(server, folder, Detail::Files)
    }

    /// Joins only when somebody follows the folder already, with what they asked for.
    pub fn held(server: &ServerKey, folder: &str) -> Option<Rc<Self>> {
        let key = Folder {
            server: server.clone(),
            path: folder.to_owned(),
        };
        // Over invented repositories nobody subscribes.
        let invented = || live::client().is_none() && with(&key, |state| state.status.is_some());
        let known = found(&key).is_some() || invented();
        known.then(|| Self::holding(server, folder, Detail::Local))
    }

    fn holding(server: &ServerKey, folder: &str, detail: Detail) -> Rc<Self> {
        begin();
        let folder = Folder {
            server: server.clone(),
            path: folder.to_owned(),
        };
        let hold = follow(Want {
            folder: folder.clone(),
            detail,
        });
        Rc::new(Self {
            folder,
            _hold: hold,
        })
    }

    /// The status. None: nothing arrived yet, or it cannot be read.
    pub fn now(&self) -> Option<Status> {
        with(&self.folder, |state| {
            let mut status = state.status.clone()?;
            status.local.files = state.present_files().unwrap_or_default().to_vec();
            Some(status)
        })
    }

    /// The status with its files. None: one of them did not arrive yet.
    pub fn whole(&self) -> Option<Status> {
        with(&self.folder, |state| {
            let files = state.present_files()?.to_vec();
            let mut status = state.status.clone()?;
            status.local.files = files;
            Some(status)
        })
    }

    /// Why the status cannot be read.
    pub fn error(&self) -> Option<String> {
        with(&self.folder, |state| state.error.clone())
    }

    /// Calls `hear` on the engine's thread after each change, until the result is dropped.
    pub fn listen(self: &Rc<Self>, hear: impl Fn() + 'static) -> Hearing {
        let status = self.clone();
        views::hear(move || (status.now(), status.error()), hear)
    }
}

/// Starts to listen to the client, once.
pub fn begin() {
    LISTENING.with(|listening| {
        listening.get_or_init(|| {
            live::listen(|client, changes| {
                hear(changes);
                follow_work(client, changes);
            })
        });
    });
}

fn hear(changes: &Changes) {
    let mut news = false;
    for following in all_following() {
        news |= following.hear(changes);
    }
    let servers = || changes.servers.values();
    if servers().any(|server| server.connection) {
        queries::retry();
    }
    news |= changes.server_list
        || servers().any(|server| {
            server.connection
                || server.config
                || server.projects
                || server.chats_reset
                || !server.chats.is_empty()
                || !server.chats_removed.is_empty()
        })
        || changes
            .chats
            .values()
            .any(|chat| chat.reset || chat.activity);
    if news {
        views::changed();
    }
}

/// Reads the folders again in which an agent just finished something that may have changed files.
/// The server notices commits and checkouts by itself, but no edits.
fn follow_work(client: &Client, changes: &Changes) {
    for (key, chat) in &changes.chats {
        if chat.reset || chat.items.is_empty() {
            continue;
        }
        let known = client.chat(key);
        let data = known.as_ref().and_then(|chat| chat.data.as_deref());
        if data.is_some_and(|data| may_have_written(data, &chat.items)) {
            for folder in world::folders_of(key) {
                read_soon(folder);
            }
        }
    }
}

/// Reads a folder again in a moment. An agent does many small things in a row: what comes until
/// the server has read is read with the next one.
fn read_soon(folder: Folder) {
    if found(&folder).is_none() {
        return;
    }
    let waits = SOON.with(|soon| soon.borrow_mut().insert(folder.clone(), true));
    if waits.is_some() {
        return;
    }
    drop(to_the_end(async move {
        loop {
            timer(AFTER_WORK).await;
            SOON.with(|soon| soon.borrow_mut().insert(folder.clone(), false));
            if found(&folder).is_some() {
                ask::read_again(&folder, true).await;
            }
            if !SOON.with(|soon| soon.borrow().get(&folder) == Some(&true)) {
                break;
            }
        }
        SOON.with(|soon| soon.borrow_mut().remove(&folder));
    }));
}

/// Reads everything on screen again: the user was elsewhere, where files may have changed.
pub fn look_again() {
    invented::note("lookAgain", &serde_json::Value::Null);
    for following in all_following() {
        refresh(&following.folder);
    }
    queries::read_again();
    views::changed();
}

/// Asks the server to look at the folder again. Whoever follows it hears what it found.
pub fn refresh(folder: &Folder) {
    if live::client().is_none() {
        return;
    }
    if with(folder, |state| state.error.is_some())
        && let Some(following) = found(folder)
    {
        following.start();
    }
    ask::refresh(folder);
}

/// Subscribes again after the status could not be read.
pub fn retry(folder: &Folder) {
    if live::client().is_none() {
        invented::readable();
        return;
    }
    update(folder, |state| state.error = None);
    if let Some(following) = found(folder) {
        following.start();
    }
}

/// Epoch milliseconds.
pub fn now() -> i64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    since.map_or(0, |since| {
        i64::try_from(since.as_millis()).unwrap_or(i64::MAX)
    })
}

/// Says for a while what was done.
pub fn finished(folder: &Folder, done: Done) {
    let at = now();
    update(folder, |state| state.done = Some((done, at)));
    let folder = folder.clone();
    drop(to_the_end(async move {
        timer(Duration::from_millis(DONE_FOR_MS)).await;
        if with(&folder, |state| {
            state.done.as_ref().is_some_and(|done| done.1 == at)
        }) {
            update(&folder, |state| state.done = None);
        }
    }));
}
