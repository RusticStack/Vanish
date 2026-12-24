//! The folder a chat works in.

use std::cell::RefCell;
use std::rc::Rc;

use nsh_core::prelude::*;
use vanish_client::contracts::ExecutionEnvironmentPlatformOs as Os;
use vanish_client::files::wire::{self, Turn};
use vanish_client::{ChatKey, Client, ServerKey};

use super::touched::folder_of;
use super::{invented, shared, small};
use crate::git::{FolderStatus, Hearing};
use crate::live::{self, Listening};
use crate::work::Listeners;

/// A turn of a chat with changes to compare.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct TurnRow {
    pub number: u32,
    /// Its end in epoch milliseconds.
    pub at: f64,
    /// Changed files, and lines in them.
    pub files: u32,
    pub lines: u32,
}

impl From<Turn> for TurnRow {
    fn from(turn: Turn) -> Self {
        Self {
            number: turn.number,
            #[expect(
                clippy::cast_precision_loss,
                reason = "exact for the next 285,000 years"
            )]
            at: turn.at as f64,
            files: u32::try_from(turn.files).unwrap_or(u32::MAX),
            lines: u32::try_from(turn.lines).unwrap_or(u32::MAX),
        }
    }
}

/// Where a chat works.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct ChatFolderState {
    /// Null: the chat has no folder.
    pub path: Option<SharedString>,
    /// Null: not known yet.
    pub repository: Option<bool>,
    pub branch: Option<SharedString>,
    /// The server runs on this computer.
    pub local: bool,
    /// The server runs on Windows.
    pub windows: bool,
    /// Files that differ from the last commit.
    pub changes: u32,
    /// The chat was read: its turns are known.
    pub ready: bool,
    /// Newest first.
    pub turns: Vec<TurnRow>,
}

struct Shared {
    server: ServerKey,
    thread: Option<String>,
    project: Option<String>,
    told: RefCell<Option<ChatFolderState>>,
    /// The folder whose status is followed.
    status: RefCell<Option<(String, Hearing)>>,
    chat: RefCell<Option<Listening>>,
    lists: RefCell<Option<Listening>>,
    listeners: Rc<Listeners>,
}

/// Follows where a chat works; without a chat, where a new one of the project would.
#[class]
pub struct ChatFolder(Rc<Shared>);

#[class]
impl ChatFolder {
    /// Reads what is known. It follows changes once somebody listens.
    pub fn new(server: String, thread: Option<String>, project: Option<String>) -> Self {
        Self(Rc::new(Shared {
            server: ServerKey::new(server),
            thread,
            project,
            told: RefCell::default(),
            status: RefCell::default(),
            chat: RefCell::default(),
            lists: RefCell::default(),
            listeners: Rc::default(),
        }))
    }

    /// Where it works now.
    pub fn now(&self) -> ChatFolderState {
        self.0.now()
    }

    /// Hears that it changed.
    pub fn on_change(&self, #[args()] listener: Callback<()>) -> Stop {
        self.0.follow();
        self.0.listeners.add(listener)
    }
}

impl Shared {
    fn path(&self) -> Option<String> {
        let Some(client) = live::client() else {
            return invented::folder(self.thread.as_deref(), self.project.as_deref());
        };
        if let Some(thread) = &self.thread {
            return folder_of(&client, &self.server, thread);
        }
        let server = client.server(&self.server)?;
        let project = server.chats.projects.get(self.project.as_deref()?)?;
        Some(project.workspace_root.clone())
    }

    fn chat_key(&self) -> Option<ChatKey> {
        Some(ChatKey::new(self.server.clone(), self.thread.as_deref()?))
    }

    /// Nothing while the chat was not read.
    fn turns(&self, client: Option<&Client>) -> Option<Vec<TurnRow>> {
        let turns = match (client, self.chat_key()) {
            (Some(client), Some(key)) => wire::turns(client.chat(&key)?.data.as_ref()?),
            (None, _) => invented::turns(self.thread.as_deref()),
            _ => Vec::new(),
        };
        Some(turns.into_iter().map(TurnRow::from).collect())
    }

    fn now(&self) -> ChatFolderState {
        let client = live::client();
        let path = self.path();
        let status = path
            .as_deref()
            .and_then(|path| FolderStatus::held(&self.server, path))
            .and_then(|status| status.now());
        let server = client
            .as_ref()
            .and_then(|client| client.server(&self.server));
        let config = server.as_ref().and_then(|server| server.config.clone());
        let local = status.as_ref().map(|status| &status.local);
        let named = self.thread.as_deref().and_then(|thread| {
            let shell = server.as_ref()?.chats.threads.get(thread)?;
            shell.branch.clone()
        });
        let turns = self.turns(client.as_deref());
        ChatFolderState {
            path: path.map(shared),
            repository: local.map(|local| local.repository),
            branch: match local {
                Some(local) => local.branch.as_ref().map(shared),
                None => named.map(shared),
            },
            local: server.as_ref().is_none_or(|server| server.this_machine),
            windows: config.map_or(cfg!(windows), |config| {
                config.environment.platform.os == Os::Windows
            }),
            changes: local.map_or(0, |local| small(local.files.len())),
            ready: turns.is_some(),
            turns: turns.unwrap_or_default(),
        }
    }

    /// Follows the lists of the server, the chat and the status of the folder.
    fn follow(self: &Rc<Self>) {
        if self.lists.borrow().is_some() {
            return;
        }
        let me = Rc::downgrade(self);
        let server = self.server.clone();
        let lists = live::listen(move |_, changes| {
            let Some(changes) = changes.servers.get(&server) else {
                return;
            };
            let listed = changes.projects
                || changes.config
                || changes.chats_reset
                || !changes.chats.is_empty();
            if let Some(me) = me.upgrade().filter(|_| listed) {
                me.changed();
            }
        });
        self.lists.replace(Some(lists));
        if let Some(key) = self.chat_key() {
            let me = Rc::downgrade(self);
            let chat = live::open_chat(key, move |_, changes| {
                if let Some(me) = me.upgrade().filter(|_| changes.reset || changes.activity) {
                    me.changed();
                }
            });
            self.chat.replace(Some(chat));
        }
        self.changed();
    }

    fn changed(self: &Rc<Self>) {
        let path = self.path();
        let followed = self.status.borrow().as_ref().map(|(path, _)| path.clone());
        if followed != path {
            let hearing = path.map(|path| {
                let me = Rc::downgrade(self);
                let hearing = FolderStatus::of(&self.server, &path).listen(move || {
                    if let Some(me) = me.upgrade() {
                        me.post();
                    }
                });
                (path, hearing)
            });
            self.status.replace(hearing);
        }
        self.post();
    }

    fn post(&self) {
        let now = self.now();
        if self.told.borrow().as_ref() != Some(&now) {
            self.told.replace(Some(now));
            self.listeners.post();
        }
    }
}
