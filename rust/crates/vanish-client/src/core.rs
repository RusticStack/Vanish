//! Everything the client thread owns, and how it reaches the screen.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use tokio::sync::{Notify, mpsc, watch};
use tokio::task::JoinHandle;
use tokio::time::Instant;
use vanish_rpc::PingGroup;

use crate::activity::Looking;
use crate::changes::{Changes, ChatChanges, ServerChanges};
use crate::chat_sync::ChatEntry;
use crate::composer::Folders;
use crate::later::Later;
use crate::mode::Mode;
use crate::ports::{self, Forward};
use crate::shell::{ChatList, ShellStore};
use crate::snapshot::{ChatSnapshot, PendingMessage, ServerSnapshot};
use crate::{ChatKey, ConnectionStatus, Id, ServerConfig, ServerKey, ServerTarget, Wake};

/// One live, synchronised connection to a server.
pub(crate) struct Session {
    pub client: vanish_rpc::Client,
    pub generation: u64,
}

/// A notification socket or a new connection still catching up cannot replay commands.
pub(crate) enum CommandSession {
    Waiting,
    Unavailable,
    Ready(Rc<Session>),
}

#[derive(Default)]
pub(crate) struct PendingMessages {
    pub visible: Arc<Vec<PendingMessage>>,
    /// A receipt can precede the chat stream. Only these ids still need the chat when closed.
    pub sending: HashSet<Id>,
}

#[derive(Debug, Clone, Copy)]
pub(crate) enum Control {
    Retry,
    /// The target has another address.
    Moved,
    Wake(Wake),
}

/// Stops its task when dropped.
pub(crate) struct Task(JoinHandle<()>);

impl Task {
    pub fn spawn(future: impl Future<Output = ()> + 'static) -> Self {
        Self(tokio::task::spawn_local(future))
    }
}

impl Drop for Task {
    fn drop(&mut self) {
        self.0.abort();
    }
}

pub(crate) struct Server {
    pub target: Rc<ServerTarget>,
    /// The environment this saved key belongs to, also while no config or list is cached.
    pub bound: Option<vanish_contracts::EnvironmentId>,
    pub restored: Rc<Notify>,
    pub connection: ConnectionStatus,
    pub config: Option<Arc<ServerConfig>>,
    pub clock_ahead: i64,
    pub shell: ShellStore,
    pub session: watch::Sender<Option<Rc<Session>>>,
    pub commands: watch::Sender<CommandSession>,
    pub control: mpsc::Sender<Control>,
    pub chats: HashMap<Id, ChatEntry>,
    /// Messages sent and not yet in the chat, per thread.
    pub pending: HashMap<Id, PendingMessages>,
    /// Threads a launch is still creating.
    pub launching: HashSet<Id>,
    /// Settled or snoozed while the server was away.
    pub later: Vec<Later>,
    pub later_dirty: bool,
    pub later_error: Option<String>,
    /// Commands of one thread go to the server one after another.
    pub lanes: HashMap<Id, Rc<tokio::sync::Mutex<()>>>,
    /// The folders whose commands and skills the config has.
    pub folders: Folders,
    /// The app came to the front: subscriptions start over to be sure nothing was lost.
    pub resubscribe: Rc<Notify>,
    /// The list's cache is older than the rows.
    pub list_unsaved: Rc<Notify>,
    /// Notifications up to this sequence were seen.
    pub attention_cursor: Option<u64>,
    pub notifications_error: Option<String>,
    /// Ports of its computer that are open here.
    pub forwards: Vec<Forward>,
    pub tasks: Vec<Task>,
}

#[derive(Default)]
pub(crate) struct State {
    pub servers: BTreeMap<ServerKey, Server>,
    pub feeds: HashMap<u64, (ServerKey, Task)>,
    /// What changed since the last publication.
    pub changes: Changes,
}

impl State {
    /// The server and the place to note what changes about it.
    pub fn server(&mut self, key: &ServerKey) -> Option<(&mut Server, &mut ServerChanges)> {
        let server = self.servers.get_mut(key)?;
        Some((server, self.changes.server(key)))
    }

    pub fn chat(&mut self, key: &ChatKey) -> Option<(&mut ChatEntry, &mut ChatChanges)> {
        let entry = self
            .servers
            .get_mut(&key.server)?
            .chats
            .get_mut(&key.thread)?;
        Some((entry, self.changes.chat(key)))
    }
}

/// What the screen reads.
#[derive(Default)]
pub(crate) struct Published {
    pub servers: BTreeMap<ServerKey, Arc<ServerSnapshot>>,
    pub chats: HashMap<ChatKey, Arc<ChatSnapshot>>,
    pub changes: Changes,
}

pub(crate) struct Shared {
    published: Mutex<Published>,
    wake: Box<dyn Fn() + Send + Sync>,
}

impl Shared {
    pub fn new(wake: Box<dyn Fn() + Send + Sync>) -> Self {
        Self {
            published: Mutex::new(Published::default()),
            wake,
        }
    }

    /// Enqueue failures happen on the calling thread, before there is a client job to wake it.
    fn report(&self, change: impl FnOnce(&mut Changes)) {
        let first = self.read(|published| {
            let first = published.changes.is_empty();
            change(&mut published.changes);
            first
        });
        if first {
            (self.wake)();
        }
    }

    pub fn refused(&self, error: crate::CommandError) {
        if error == crate::CommandError::Busy {
            self.report(|changes| changes.busy = true);
        }
    }

    pub fn feed_ready(&self, id: u64) {
        self.report(|changes| {
            changes.feeds.insert(id);
        });
    }

    pub fn read<R>(&self, read: impl FnOnce(&mut Published) -> R) -> R {
        read(
            &mut self
                .published
                .lock()
                .unwrap_or_else(PoisonError::into_inner),
        )
    }
}

#[derive(Debug, Clone)]
pub(crate) struct Settings {
    pub cache_dir: Option<PathBuf>,
    pub state_dir: Option<PathBuf>,
    pub frame: Duration,
    pub creation_source: &'static str,
    pub saves_power: fn() -> Option<bool>,
}

pub(crate) struct Core {
    state: RefCell<State>,
    pub shared: Arc<Shared>,
    dirty: Notify,
    pub settings: Settings,
    /// Independent of the potentially much larger display cache.
    pub pending_writer: Arc<tokio::sync::Mutex<()>>,
    pub cache: Arc<tokio::sync::Mutex<crate::cache::DiskCache>>,
    pub cache_reads: Arc<tokio::sync::Semaphore>,
    pub cache_queue: tokio::sync::Mutex<()>,
    pub mode: watch::Sender<Mode>,
    /// Whether the app shows alerts in front too.
    pub alerts: Cell<bool>,
    /// Whether the attention streams are followed: asked for, or nobody is looking.
    pub attention: watch::Sender<bool>,
    /// Who looks at the app, for the servers.
    pub looking: watch::Sender<Looking>,
    /// The quiet connections ping together, so the radio wakes once for all of them.
    pub pings: PingGroup,
}

impl Core {
    pub fn new(shared: Arc<Shared>, settings: Settings) -> Self {
        Self {
            state: RefCell::default(),
            shared,
            dirty: Notify::new(),
            pending_writer: Arc::default(),
            cache: Arc::default(),
            cache_reads: Arc::new(tokio::sync::Semaphore::new(2)),
            cache_queue: Default::default(),
            settings,
            mode: watch::Sender::new(Mode::default()),
            alerts: Cell::new(false),
            attention: watch::Sender::new(false),
            looking: watch::Sender::default(),
            pings: PingGroup::default(),
        }
    }

    /// Reads or changes the state. The closure must not call back into `with`.
    pub fn with<R>(&self, change: impl FnOnce(&mut State) -> R) -> R {
        let mut state = self.state.borrow_mut();
        let result = change(&mut state);
        if !state.changes.is_empty() {
            self.dirty.notify_one();
        }
        result
    }

    /// Publishes changes, at most once per frame. Sleeps while nothing changes.
    pub async fn publish(self: Rc<Self>) {
        let mut last: Option<Instant> = None;
        loop {
            self.dirty.notified().await;
            if let Some(last) = last {
                tokio::time::sleep_until(last + self.settings.frame).await;
            }
            last = Some(Instant::now());
            self.flush();
        }
    }

    pub fn flush(&self) {
        let mut state = self.state.borrow_mut();
        let mut changes = std::mem::take(&mut state.changes);
        changes.chats.retain(|_, chat| !chat.is_empty());
        changes
            .servers
            .retain(|_, server| *server != ServerChanges::default());
        if changes.is_empty() {
            return;
        }
        let first = self.shared.read(|published| {
            for key in changes.servers.keys() {
                match state.servers.get(key) {
                    Some(server) => {
                        published
                            .servers
                            .insert(key.clone(), Arc::new(server.snapshot()));
                    }
                    None => {
                        published.servers.remove(key);
                        published.chats.retain(|chat, _| chat.server != *key);
                    }
                }
            }
            for key in changes.chats.keys() {
                let snapshot = state.servers.get(&key.server).and_then(|server| {
                    let entry = server.chats.get(&key.thread)?;
                    let pending = server.pending.get(&key.thread).map(|p| &p.visible);
                    Some(entry.snapshot(key, pending))
                });
                match snapshot {
                    Some(snapshot) => published.chats.insert(key.clone(), Arc::new(snapshot)),
                    None => published.chats.remove(key),
                };
            }
            let first = published.changes.is_empty();
            published.changes.merge(changes);
            first
        });
        drop(state);
        if first {
            (self.shared.wake)();
        }
    }
}

impl Server {
    pub fn is_current(&self, session: &Session) -> bool {
        self.session
            .borrow()
            .as_deref()
            .is_some_and(|live| std::ptr::eq(live, session))
    }

    pub fn ready_session(&self) -> Option<Rc<Session>> {
        match &*self.commands.borrow() {
            CommandSession::Ready(session) if self.is_current(session) => Some(session.clone()),
            _ => None,
        }
    }

    pub fn unsynced(&self, lists_live: bool) {
        let next = if lists_live
            && matches!(
                self.connection.phase,
                crate::Phase::Connecting | crate::Phase::Reconnecting | crate::Phase::Connected
            ) {
            CommandSession::Waiting
        } else {
            CommandSession::Unavailable
        };
        self.commands.send_if_modified(|old| {
            if std::mem::discriminant(old) == std::mem::discriminant(&next) {
                return false;
            }
            *old = next;
            true
        });
    }

    /// What the server calls itself, once it has answered.
    pub fn environment_id(&self) -> Option<String> {
        self.bound.as_ref().map(ToString::to_string)
    }

    fn snapshot(&self) -> ServerSnapshot {
        ServerSnapshot {
            key: self.target.key.clone(),
            label: self.target.label.clone(),
            this_machine: self.target.this_machine,
            url: self.target.url.clone(),
            connection: self.connection.clone(),
            config: self.config.clone(),
            clock_ahead: self.clock_ahead,
            chats: ChatList::clone(&self.shell.view),
            notifications_error: self.notifications_error.clone(),
            ports: ports::list(&self.target.key, &self.forwards),
        }
    }
}
