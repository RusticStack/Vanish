//! The handle the UI thread holds. Every method returns at once; the work happens on the client's
//! own thread.

use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::task::{Context, Poll};
use std::thread::JoinHandle;
use std::time::Duration;

use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use tokio::sync::{mpsc, oneshot, watch};
use vanish_contracts::{AssetResource, Rpc};

use crate::activity;
use crate::cache;
use crate::chat_sync::{self, ChatEntry, History};
use crate::commands::{self, Receipt, SendMessage, ThreadCommand};
use crate::core::{Control, Core, Server, Settings, Shared, Task};
use crate::errors::CommandError;
use crate::feed::{self, FeedEvent};
use crate::mode::Mode;
use crate::ports::{self, ForwardedPort};
use crate::reach::{self, Found, Reach, Trouble};
use crate::rewind;
use crate::shell::ShellStore;
use crate::snapshot::{ChatSnapshot, ServerSnapshot};
use crate::terminal::{self, Printer};
use crate::transfers::{self, AssetAddress, Piece, SaveStep};
use crate::{
    Changes, ChatKey, ConnectionStatus, Id, ServerKey, ServerTarget, Wake, attention, connection,
    lend, shell_sync,
};

mod local;
mod queue;

pub(crate) use queue::Subscription;
use queue::{Edits, Readers, Work, reserve};

pub(crate) type Job = Box<dyn FnOnce(&Rc<Core>) + Send>;

pub struct Options {
    /// Where the list, config, opened chats and the place in the notifications are kept between
    /// runs. `None` keeps nothing: after a restart open questions are told again, and what
    /// finished meanwhile is not.
    pub cache_dir: Option<PathBuf>,
    /// Durable offline choices, outside the replaceable cache. With only a cache root configured,
    /// older embedders get a separate pending folder there.
    pub state_dir: Option<PathBuf>,
    /// Changes are published at most this often.
    pub frame: Duration,
    /// How messages say where they were written: `web` (desktop) or `mobile`.
    pub creation_source: &'static str,
    /// Whether the device saves its battery now, when it can say. Asked with each report to a
    /// server, which then does less in the background.
    pub saves_power: fn() -> Option<bool>,
    /// Called from the client thread when changes wait to be taken; it must only signal the UI.
    pub on_changes: Box<dyn Fn() + Send + Sync>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            cache_dir: None,
            state_dir: None,
            frame: Duration::from_millis(16),
            creation_source: "web",
            saves_power: || None,
            on_changes: Box::new(|| {}),
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum StartError {
    #[error("could not start the client thread: {0}")]
    Thread(#[from] std::io::Error),
}

/// The answer to a command, when it arrives: after the snapshots show what the command did, a
/// rollback included. Await it, or call [`Pending::wait`].
pub struct Pending<T>(pub(crate) oneshot::Receiver<Result<T, CommandError>>);

impl<T> Pending<T> {
    /// Blocks this thread until the answer arrives. Not from async code.
    ///
    /// # Errors
    /// Why the command did not succeed.
    pub fn wait(self) -> Result<T, CommandError> {
        self.0.blocking_recv().unwrap_or(Err(CommandError::Stopped))
    }

    /// The answer, if it is here.
    pub fn try_take(&mut self) -> Option<Result<T, CommandError>> {
        match self.0.try_recv() {
            Ok(answer) => Some(answer),
            Err(oneshot::error::TryRecvError::Empty) => None,
            Err(oneshot::error::TryRecvError::Closed) => Some(Err(CommandError::Stopped)),
        }
    }
}

impl<T> Future for Pending<T> {
    type Output = Result<T, CommandError>;

    fn poll(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Self::Output> {
        Pin::new(&mut self.0)
            .poll(context)
            .map(|answer| answer.unwrap_or(Err(CommandError::Stopped)))
    }
}

/// A subscription's values. Dropping it unsubscribes.
pub struct Feed<T> {
    /// The id in [`Changes::feeds`].
    pub id: u64,
    values: mpsc::Receiver<FeedEvent<T>>,
    _subscription: Subscription,
}

impl<T> Feed<T> {
    /// The next value waiting, if any.
    pub fn try_next(&mut self) -> Option<FeedEvent<T>> {
        self.values.try_recv().ok()
    }

    /// Waits for the next value; `None` once the feed is over.
    pub async fn next(&mut self) -> Option<FeedEvent<T>> {
        self.values.recv().await
    }
}

/// A machine card's interest in pressure readings. Its release is reserved before it opens.
#[must_use]
pub struct GaugeWatch(Option<(ServerKey, mpsc::OwnedPermit<Job>)>);

impl Drop for GaugeWatch {
    fn drop(&mut self) {
        if let Some((server, end)) = self.0.take() {
            end.send(Box::new(move |core| activity::gauge(core, server, false)));
        }
    }
}

/// The client side of Vanish. Dropping it saves the cache and closes every connection.
pub struct Client {
    jobs: Option<mpsc::Sender<Job>>,
    shared: Arc<Shared>,
    stop: watch::Sender<bool>,
    readers: Readers,
    edits: Edits,
    mode: watch::Sender<Mode>,
    focus: watch::Sender<bool>,
    used: Arc<tokio::sync::Notify>,
    thread: Option<JoinHandle<()>>,
    feeds: Arc<AtomicU64>,
    /// Starts with the first terminal.
    printer: OnceLock<Option<Printer>>,
    #[cfg(test)]
    runtime: tokio::runtime::Handle,
}

impl Client {
    /// Starts the client thread. No server is connected until one is added.
    ///
    /// # Errors
    /// When the thread or its runtime cannot be created.
    pub fn start(options: Options) -> Result<Self, StartError> {
        let shared = Arc::new(Shared::new(options.on_changes));
        let settings = Settings {
            state_dir: options
                .state_dir
                .or_else(|| options.cache_dir.as_ref().map(|dir| dir.join("pending"))),
            cache_dir: options.cache_dir,
            frame: options.frame,
            creation_source: options.creation_source,
            saves_power: options.saves_power,
        };
        let (jobs, mut queue) = mpsc::channel::<Job>(queue::CAPACITY);
        let (mode, mut modes) = watch::channel(Mode::default());
        let (focus, mut focus_changes) = watch::channel(true);
        let used = Arc::<tokio::sync::Notify>::default();
        let usage = used.clone();
        let (stop, mut stopped) = watch::channel(false);
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        let published = shared.clone();
        #[cfg(test)]
        let handle = runtime.handle().clone();
        let thread = std::thread::Builder::new()
            .name("vanish-client".to_owned())
            .spawn(move || {
                let local = tokio::task::LocalSet::new();
                local.block_on(&runtime, async move {
                    let core = Rc::new(Core::new(published, settings));
                    let publisher = Task::spawn(core.clone().publish());
                    loop {
                        tokio::select! {
                            // A phone can start with no screen. Apply its mode before a queued
                            // server addition can open the first socket.
                            biased;
                            _ = stopped.wait_for(|stop| *stop) => break,
                            Ok(()) = modes.changed() => {
                                let mode = modes.borrow_and_update().clone();
                                set_mode(&core, mode);
                            }
                            job = queue.recv() => match job {
                                Some(job) => job(&core),
                                None => break,
                            },
                            Ok(()) = focus_changes.changed() => {
                                let focused = *focus_changes.borrow_and_update();
                                activity::set_focused(&core, focused);
                            }
                            () = usage.notified() => activity::note_use(&core),
                        }
                    }
                    drop(publisher);
                    shut_down(&core).await;
                });
            })?;
        Ok(Self {
            jobs: Some(jobs),
            shared,
            stop,
            mode,
            edits: Edits::default(),
            focus,
            used,
            readers: Readers::default(),
            thread: Some(thread),
            feeds: Arc::new(AtomicU64::new(0)),
            printer: OnceLock::new(),
            #[cfg(test)]
            runtime: handle,
        })
    }

    /// How often the client thread has gone to sleep; it grows once per wake-up.
    #[cfg(test)]
    pub(crate) fn wakeups(&self) -> u64 {
        self.runtime.metrics().worker_park_count(0)
    }

    /// The queue of the client thread, for handles that outlive a borrow of the client.
    pub(crate) fn jobs(&self) -> mpsc::Sender<Job> {
        self.jobs.clone().unwrap_or_else(|| mpsc::channel(1).0)
    }

    pub(crate) fn feed_ids(&self) -> Arc<AtomicU64> {
        self.feeds.clone()
    }

    pub(crate) fn printer(&self) -> Option<Printer> {
        self.printer.get_or_init(terminal::start_printer).clone()
    }

    fn run(&self, job: impl FnOnce(&Rc<Core>) + Send + 'static) {
        match reserve(&self.jobs(), Work::Control) {
            Ok(permit) => {
                permit.send(Box::new(job));
            }
            Err(error) => self.shared.refused(error),
        }
    }

    pub(crate) fn answer<T, F>(
        &self,
        work: impl FnOnce(Rc<Core>) -> F + Send + 'static,
    ) -> Pending<T>
    where
        T: Send + 'static,
        F: Future<Output = Result<T, CommandError>> + 'static,
    {
        self.answer_with(Work::Command, work)
    }

    pub(crate) fn interrupt<T, F>(
        &self,
        work: impl FnOnce(Rc<Core>) -> F + Send + 'static,
    ) -> Pending<T>
    where
        T: Send + 'static,
        F: Future<Output = Result<T, CommandError>> + 'static,
    {
        self.answer_with(Work::Interrupt, work)
    }

    fn answer_with<T, F>(
        &self,
        priority: Work,
        work: impl FnOnce(Rc<Core>) -> F + Send + 'static,
    ) -> Pending<T>
    where
        T: Send + 'static,
        F: Future<Output = Result<T, CommandError>> + 'static,
    {
        let (send, receive) = oneshot::channel();
        let permit = match reserve(&self.jobs(), priority) {
            Ok(permit) => permit,
            Err(error) => {
                let _ = send.send(Err(error));
                return Pending(receive);
            }
        };
        permit.send(Box::new(move |core| {
            let core = core.clone();
            let work = work(core.clone());
            tokio::task::spawn_local(async move {
                let result = work.await;
                // Whoever reads a snapshot on hearing the outcome sees it, rollbacks included.
                core.flush();
                // The caller may have stopped caring; the command ran all the same.
                let _ = send.send(result);
            });
        }));
        Pending(receive)
    }

    /// Connects to a server and keeps it connected. A server with this key is replaced.
    pub fn add_server(&self, target: ServerTarget) {
        self.run(move |core| {
            add_server(core, target);
        });
    }

    /// Reconcile the complete set of remote connections on their owning thread. The UI's
    /// published snapshots can be a frame behind a tunnel that has already started opening.
    pub fn set_remote_servers(&self, targets: Vec<ServerTarget>) {
        self.run(move |core| {
            let gone = core.with(|state| {
                state
                    .servers
                    .iter()
                    .filter(|(key, server)| {
                        !server.target.this_machine
                            && !targets.iter().any(|target| target.key == **key)
                    })
                    .map(|(key, _)| key.clone())
                    .collect::<Vec<_>>()
            });
            for key in gone {
                remove_server(core, key);
            }
            for target in targets {
                let existing = core.with(|state| {
                    let Some(server) = state.servers.get_mut(&target.key) else {
                        return Some(target);
                    };
                    if !server.target.this_machine {
                        update_target(
                            server,
                            target,
                            &mut state.changes,
                            core.mode.borrow().lists_live(),
                        );
                    }
                    None
                });
                if let Some(target) = existing {
                    add_server(core, target);
                }
            }
        });
    }

    /// Reads an address on a worker while restoring the saved list. The client can connect
    /// before the UI asks for the rest of the result. Select the address on the client
    /// thread in case the server was stopped while the worker was looking for it.
    pub fn add_server_with_lookup<T: Send + 'static>(
        &self,
        target: ServerTarget,
        find: impl FnOnce() -> T + Send + 'static,
        address: impl FnOnce(&T) -> Option<String> + Send + 'static,
    ) -> Pending<T> {
        self.answer_with(Work::Control, move |core| {
            let added = add_server(&core, target);
            async move {
                let info = tokio::task::spawn_blocking(find)
                    .await
                    .map_err(|error| CommandError::Unreadable(error.to_string()))?;
                core.with(|state| {
                    let server = state
                        .servers
                        .get_mut(&added.key)
                        .filter(|server| Rc::ptr_eq(&server.target, &added))
                        .ok_or(CommandError::Stopped)?;
                    if let Some(url) = address(&info) {
                        set_address(
                            server,
                            url,
                            &mut state.changes,
                            core.mode.borrow().lists_live(),
                        );
                    }
                    Ok(info)
                })
            }
        })
    }

    /// The server is now at another address: connects there and keeps everything it has. A
    /// server added with an empty address waits for this.
    pub fn move_server(&self, key: ServerKey, url: String) {
        self.run(move |core| {
            core.with(|state| {
                if let Some(server) = state.servers.get_mut(&key) {
                    set_address(
                        server,
                        url,
                        &mut state.changes,
                        core.mode.borrow().lists_live(),
                    );
                }
            });
        });
    }

    /// Disconnects and forgets a server, its cache included.
    pub fn remove_server(&self, key: ServerKey) {
        self.run(move |core| remove_server(core, key));
    }

    /// Tries now instead of waiting out the backoff, or checks a connection that looks fine.
    pub fn retry(&self, key: ServerKey) {
        self.run(move |core| {
            core.with(|state| {
                if let Some(server) = state.servers.get(&key) {
                    signal(server, Control::Retry);
                }
            });
        });
    }

    /// Asks an address (`ws://host:port`) once whether Vanish answers there, and what is in the
    /// way if not. No server is added.
    pub fn look(&self, url: String, reach: Reach) -> Pending<Result<Found, Trouble>> {
        self.answer(move |core| reach::look(core, url, reach))
    }

    /// Ask the VPN's individual routes and listen for Vanish on the phone's own addresses.
    /// Dropping the receiver immediately closes the sockets and outstanding requests.
    pub fn discover(
        &self,
        routes: crate::discovery::Routes,
    ) -> mpsc::Receiver<crate::discovery::Computer> {
        let (send, receive) = mpsc::channel(16);
        self.run(move |_| {
            tokio::task::spawn_local(crate::discovery::discover(routes, send));
        });
        receive
    }

    /// Tells every connection that the app or the network changed.
    pub fn wake(&self, wake: Wake) {
        self.run(move |core| {
            core.with(|state| {
                for server in state.servers.values() {
                    signal(server, Control::Wake(wake));
                }
            });
        });
    }

    /// Whether the app shows alerts while it is in front too. Without this they come only while
    /// nobody looks ([`Mode::Minimized`], [`Mode::Background`]). Asked for in front, they start
    /// from now: what happened before is in the lists.
    pub fn set_alerts(&self, wanted: bool) {
        self.run(move |core| {
            core.alerts.set(wanted);
            follow_attention(core);
        });
    }

    /// Says how much to follow: everything, only the lists and notifications (minimised window),
    /// one quiet connection for notifications, or no connection on a parked phone. Coming back to
    /// [`Mode::Foreground`] catches up from where each list and chat stopped. An app that starts
    /// in the background says so before it adds a server.
    pub fn set_mode(&self, mode: Mode) {
        self.mode.send_if_modified(|old| {
            if *old == mode {
                return false;
            }
            *old = mode;
            true
        });
    }

    /// Whether the app has the keyboard. A window that is seen but was left some minutes ago
    /// counts as looked at by nobody. True until it is said.
    pub fn set_focused(&self, focused: bool) {
        self.focus
            .send_if_modified(|previous| std::mem::replace(previous, focused) != focused);
    }

    /// The user did something in a window. While one is in front and used, servers keep the phone
    /// quiet. Once in half a minute is often enough.
    pub fn note_use(&self) {
        self.used.notify_one();
    }

    /// Each editor that opens successfully must close once. The server holds the message
    /// while any editor remains. False means the editor must not open.
    pub fn set_editing(&self, chat: ChatKey, run: Id, editing: bool) -> bool {
        if let Err(error) = self.edits.change(&self.jobs(), chat, run, editing) {
            self.shared.refused(error);
            return false;
        }
        true
    }

    /// Ask for detailed pressure on this server while the card and app are visible.
    pub fn watch_gauge(&self, server: ServerKey) -> GaugeWatch {
        let jobs = self.jobs();
        let open = || {
            let start = reserve(&jobs, Work::Control)?;
            let end = reserve(&jobs, Work::Control)?;
            let key = server.clone();
            start.send(Box::new(move |core| activity::gauge(core, key, true)));
            Ok((server, end))
        };
        match open() {
            Ok(held) => GaugeWatch(Some(held)),
            Err(error) => {
                self.shared.refused(error);
                GaugeWatch(None)
            }
        }
    }

    /// Every successful open needs one close. Returns false if the client is full or stopped.
    pub fn open_chat(&self, key: ChatKey) -> bool {
        if let Err(error) = self.readers.open(&self.jobs(), key) {
            self.shared.refused(error);
            return false;
        }
        true
    }

    /// Retry a failed subscription without adding another reader.
    pub fn retry_chat(&self, key: ChatKey) {
        self.run(move |core| {
            core.with(|state| {
                if let Some(server) = state.servers.get(&key.server) {
                    signal(server, Control::Retry);
                    if let Some(entry) = server.chats.get(&key.thread) {
                        entry.wake.notify_one();
                    }
                }
            });
        });
    }

    /// The reader left. After the last one the chat is kept for a while, then released.
    pub fn close_chat(&self, key: ChatKey) {
        self.readers.close(key);
    }

    /// Loads history before the oldest row held. Its rows appear together when all are here.
    pub fn load_earlier(&self, key: ChatKey, until: History) {
        self.run(move |core| chat_sync::load_earlier(core, &key, until));
    }

    /// Every server, in key order.
    #[must_use]
    pub fn servers(&self) -> Vec<Arc<ServerSnapshot>> {
        self.shared
            .read(|published| published.servers.values().cloned().collect())
    }

    #[must_use]
    pub fn server(&self, key: &ServerKey) -> Option<Arc<ServerSnapshot>> {
        self.shared
            .read(|published| published.servers.get(key).cloned())
    }

    #[must_use]
    pub fn connection(&self, key: &ServerKey) -> Option<ConnectionStatus> {
        self.server(key).map(|server| server.connection.clone())
    }

    #[must_use]
    pub fn chat(&self, key: &ChatKey) -> Option<Arc<ChatSnapshot>> {
        self.shared
            .read(|published| published.chats.get(key).cloned())
    }

    /// What changed since the last call.
    #[must_use]
    pub fn take_changes(&self) -> Changes {
        self.shared
            .read(|published| std::mem::take(&mut published.changes))
    }

    /// Sends a message, creating the chat first when it is a new one. The message is in the
    /// chat's `pending` list at once. On error it is removed and the text is the caller's to keep.
    pub fn send_message(&self, server: ServerKey, message: SendMessage) -> (Id, Pending<()>) {
        let message_id = crate::new_id();
        let id = message_id.clone();
        let pending = self.answer(move |core| commands::send_message(core, server, message, id));
        (message_id, pending)
    }

    /// Runs a command on a thread. The list shows its effect at once and takes it back on error.
    pub fn thread_command(&self, chat: ChatKey, command: ThreadCommand) -> Pending<Receipt> {
        let priority = match &command {
            ThreadCommand::Interrupt { .. }
            | ThreadCommand::CancelQueued { .. }
            | ThreadCommand::Approve { .. }
            | ThreadCommand::Answer { .. }
            | ThreadCommand::DismissQuestion { .. } => Work::Interrupt,
            _ => Work::Command,
        };
        self.answer_with(priority, move |core| {
            commands::thread_command(core, chat, command)
        })
    }

    /// Goes back to the checkpoint after `turn` turns, and is done when the server has. Gives the
    /// repositories whose files it could not bring back.
    pub fn rewind(&self, chat: ChatKey, turn: u64, command: ThreadCommand) -> Pending<Vec<String>> {
        self.answer(move |core| async move {
            // How it went stands only in the chat: it stays loaded, whoever leaves it meanwhile.
            let held = core.with(|state| {
                let (entry, _) = state.chat(&chat)?;
                entry.readers += 1;
                Some(())
            });
            let done = rewind::rewind(core.clone(), chat.clone(), turn, command).await;
            if held.is_some() {
                close_chat(&core, chat);
            }
            done
        })
    }

    /// Any request of the protocol.
    pub fn call<M: Rpc>(&self, server: ServerKey, input: &M::Input) -> Pending<M::Output>
    where
        M::Output: DeserializeOwned + Send + 'static,
    {
        let input = serde_json::to_value(input);
        self.answer(move |core| async move {
            let input: Value =
                input.map_err(|error| CommandError::Unreadable(error.to_string()))?;
            let session = commands::current_session(&core, &server)?;
            let answer = commands::request::<M>(&core, &server, session, &input, false).await?;
            vanish_contracts::json::from_str(answer.get())
                .map_err(|error| CommandError::Unreadable(error.to_string()))
        })
    }

    /// Opens a port of the server's computer here, as when a dev server runs there. It stays open
    /// until [`Self::close_port`], until the server is removed or the app ends.
    pub fn open_port(&self, server: ServerKey, port: u16) -> Pending<ForwardedPort> {
        self.answer(move |core| ports::open(core, server, port))
    }

    pub fn close_port(&self, server: ServerKey, port: u16) {
        self.run(move |core| ports::close(core, &server, port));
    }

    /// Where a view can read a picture or file of the server.
    pub fn asset_address(
        &self,
        server: ServerKey,
        resource: AssetResource,
    ) -> Pending<AssetAddress> {
        self.answer(move |core| transfers::address(core, server, resource))
    }

    /// Saves a picture or file of the server to this computer, over whatever has that name.
    /// Dropping the feed before its last step leaves nothing behind.
    pub fn save_asset(
        &self,
        server: ServerKey,
        resource: AssetResource,
        to: PathBuf,
    ) -> Feed<SaveStep> {
        self.transfer(move |core, id, out| transfers::save(core, server, id, resource, to, out))
    }

    /// Reads what a path of the server gives, from the byte `from`. The feed does not wake the
    /// app: whoever reads it waits for it, on a thread of their own.
    pub fn read_path(&self, server: ServerKey, path: String, from: u64) -> Feed<Piece> {
        self.transfer(move |core, _, out| transfers::read_path(core, server, path, from, out))
    }

    /// Unlike a subscription it is not stopped from outside: it notices when nobody listens and
    /// then cleans up.
    pub(crate) fn transfer<T, F>(
        &self,
        work: impl FnOnce(Rc<Core>, u64, mpsc::Sender<FeedEvent<T>>) -> F + Send + 'static,
    ) -> Feed<T>
    where
        T: Send + 'static,
        F: Future<Output = ()> + 'static,
    {
        let id = self.feeds.fetch_add(1, Ordering::Relaxed) + 1;
        let (out, values) = mpsc::channel(feed::BUFFER);
        match reserve(&self.jobs(), Work::Command) {
            Ok(permit) => {
                permit.send(Box::new(move |core| {
                    tokio::task::spawn_local(work(core.clone(), id, out));
                }));
            }
            Err(error) => {
                let _ = out.try_send(FeedEvent::Failed(error));
                self.shared.feed_ready(id);
            }
        }
        Feed {
            id,
            values,
            _subscription: Subscription::default(),
        }
    }

    /// Any subscription of the protocol, kept up across reconnects.
    pub fn watch<M: Rpc + 'static>(&self, server: ServerKey, input: &M::Input) -> Feed<M::Output>
    where
        M::Output: DeserializeOwned + Send + 'static,
    {
        self.feed(server, input, feed::run::<M>)
    }

    /// A stream of the protocol that changes something, such as a Git action. It is sent once:
    /// after a lost connection it fails and is never asked for again. Dropping it stops it.
    pub fn perform<M: Rpc + 'static>(&self, server: ServerKey, input: &M::Input) -> Feed<M::Output>
    where
        M::Output: DeserializeOwned + Send + 'static,
    {
        self.feed(server, input, feed::once::<M>)
    }

    fn feed<I: Serialize, T, F>(
        &self,
        server: ServerKey,
        input: &I,
        work: impl FnOnce(Rc<Core>, ServerKey, u64, Value, mpsc::Sender<FeedEvent<T>>) -> F
        + Send
        + 'static,
    ) -> Feed<T>
    where
        T: Send + 'static,
        F: Future<Output = ()> + 'static,
    {
        let id = self.feeds.fetch_add(1, Ordering::Relaxed) + 1;
        let (out, values) = mpsc::channel(feed::BUFFER);
        let start = serde_json::to_value(input)
            .map_err(|error| CommandError::Unreadable(error.to_string()))
            .and_then(|input| {
                let sender = out.clone();
                Subscription::start(&self.jobs(), server.clone(), id, move |core| {
                    work(core, server, id, input, sender)
                })
            });
        let subscription = start.unwrap_or_else(|error| {
            let _ = out.try_send(FeedEvent::Failed(error));
            self.shared.feed_ready(id);
            Subscription::default()
        });
        Feed {
            id,
            values,
            _subscription: subscription,
        }
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        // Feeds still hold the queue, so closing it alone would not end the thread.
        self.stop.send_replace(true);
        self.jobs = None;
        if let Some(thread) = self.thread.take() {
            // A panic on the client thread has already been printed.
            let _ = thread.join();
        }
    }
}

fn signal(server: &Server, control: Control) {
    // A full queue already holds a signal that will be acted on.
    let _ = server.control.try_send(control);
}

fn remove_server(core: &Rc<Core>, key: ServerKey) {
    let disposable = core.with(|state| {
        let Some(server) = state.servers.remove(&key) else {
            return false;
        };
        state.feeds.retain(|_, (server, _)| *server != key);
        state.changes.server_list = true;
        state.changes.server(&key).connection = true;
        // A pre-migration list may still hold the only copy of a command.
        !server.tasks.is_empty() && !server.later_dirty && server.later_error.is_none()
    });
    if disposable {
        let core = core.clone();
        tokio::task::spawn_local(async move { cache::remove_server(&core, &key).await });
    }
}

fn update_target(
    server: &mut Server,
    mut target: ServerTarget,
    changes: &mut Changes,
    lists_live: bool,
) {
    let previous = &server.target;
    if previous.environment_id.is_some() {
        target.environment_id.clone_from(&previous.environment_id);
    }
    let pin_changed = previous.environment_id != target.environment_id;
    let moved = !previous.same_route(&target)
        || (pin_changed
            && target
                .environment_id
                .as_deref()
                .zip(server.bound.as_ref())
                .is_some_and(|(new, bound)| new != bound.as_str()));
    let renamed = previous.label != target.label;
    if !moved && !pin_changed && !renamed {
        return;
    }
    server.target = Rc::new(target);
    if !moved && !renamed {
        return;
    }
    let key = &server.target.key;
    changes.server_list = true;
    changes.server(key).connection = true;
    // While restoring, the supervisor has yet to read its first address.
    if moved && !server.tasks.is_empty() {
        if let Some(session) = server.session.send_replace(None) {
            session.client.close();
            server.connection.phase = if server.target.url.is_empty() {
                crate::Phase::Available
            } else {
                crate::Phase::Connecting
            };
        }
        server.unsynced(lists_live);
        if server.shell.view.status == crate::SyncStatus::Live {
            server
                .shell
                .set_status(crate::SyncStatus::Cached, changes.server(key));
        }
        for (thread, entry) in &mut server.chats {
            if entry.status == crate::SyncStatus::Live {
                entry.status = crate::SyncStatus::Cached;
                let chat = ChatKey {
                    server: key.clone(),
                    thread: thread.clone(),
                };
                changes.chat(&chat).status = true;
            }
        }
        signal(server, Control::Moved);
    }
}

fn set_address(server: &mut Server, url: String, changes: &mut Changes, lists_live: bool) {
    if server.target.url == url {
        // The local launcher may have started a replacement on the same port.
        if server.target.this_machine && !server.tasks.is_empty() {
            signal(server, Control::Retry);
        }
        return;
    }
    let target = ServerTarget {
        url,
        ..(*server.target).clone()
    };
    update_target(server, target, changes, lists_live);
}

fn add_server(core: &Rc<Core>, target: ServerTarget) -> Rc<ServerTarget> {
    let key = target.key.clone();
    let target = Rc::new(target);
    let (control, signals) = mpsc::channel(16);
    core.with(|state| {
        state.feeds.retain(|_, (server, _)| *server != key);
        let bound = state
            .servers
            .get(&key)
            .and_then(|server| server.bound.clone());
        state.servers.insert(
            key.clone(),
            Server {
                target: target.clone(),
                bound,
                restored: Rc::default(),
                connection: ConnectionStatus::default(),
                config: None,
                clock_ahead: 0,
                shell: ShellStore::default(),
                session: watch::Sender::new(None),
                commands: watch::Sender::new(crate::core::CommandSession::Waiting),
                control,
                chats: Default::default(),
                pending: Default::default(),
                launching: Default::default(),
                later: Vec::new(),
                later_dirty: false,
                later_error: None,
                lanes: Default::default(),
                folders: Default::default(),
                resubscribe: Default::default(),
                list_unsaved: Default::default(),
                attention_cursor: None,
                notifications_error: None,
                forwards: Vec::new(),
                tasks: Vec::new(),
            },
        );
        state.changes.server_list = true;
        state.changes.server(&key).connection = true;
    });
    let start = {
        let core = core.clone();
        let target = target.clone();
        async move {
            // The cache shows first; it must not overwrite what a fast connection brings.
            if !cache::restore_server(&core, &key).await {
                return;
            }
            let tasks = vec![
                Task::spawn(connection::supervise(
                    core.clone(),
                    key.clone(),
                    target,
                    signals,
                )),
                Task::spawn(shell_sync::run(core.clone(), key.clone())),
                Task::spawn(attention::run(core.clone(), key.clone())),
                Task::spawn(lend::run(core.clone(), key.clone())),
                Task::spawn(activity::run(core.clone(), key.clone())),
                Task::spawn(cache::keep_server(core.clone(), key.clone())),
            ];
            core.with(|state| {
                if let Some(server) = state.servers.get_mut(&key) {
                    server.tasks = tasks;
                    server.restored.notify_waiters();
                }
            });
        }
    };
    tokio::task::spawn_local(start);
    target
}

fn open_chat(core: &Rc<Core>, key: ChatKey) {
    let start = core.with(|state| {
        let server = state.servers.get_mut(&key.server)?;
        let entry = server
            .chats
            .entry(key.thread.clone())
            .or_insert_with(ChatEntry::default);
        entry.readers += 1;
        entry.closed_at = None;
        entry.release = None;
        let start = entry.task.is_none();
        *state.changes.chat(&key) = crate::ChatChanges::reset();
        Some(start)
    });
    if start == Some(true) {
        let task = Task::spawn(chat_sync::run(core.clone(), key.clone()));
        core.with(|state| {
            if let Some((entry, _)) = state.chat(&key) {
                entry.task = Some(task);
            }
        });
    }
}

fn close_chat(core: &Rc<Core>, key: ChatKey) {
    let last = core.with(|state| {
        let (entry, changes) = state.chat(&key)?;
        entry.readers = entry.readers.saturating_sub(1);
        if entry.readers > 0 {
            return None;
        }
        // Keep a small window for a quick return after the subscription ends.
        entry.closed_at = Some(tokio::time::Instant::now());
        entry.task = None;
        entry.history = None;
        entry.loading_history = false;
        if entry.status != crate::SyncStatus::Deleted && entry.data.is_some() {
            entry.status = crate::SyncStatus::Cached;
            changes.status = true;
        }
        // No stream will echo a receipt until the next open. An acknowledged message
        // must not keep this snapshot alive in the meantime.
        let server = state.servers.get_mut(&key.server)?;
        if let Some(pending) = server.pending.get_mut(&key.thread)
            && pending.visible.len() > pending.sending.len()
        {
            if pending.sending.is_empty() {
                server.pending.remove(&key.thread);
            } else {
                Arc::make_mut(&mut pending.visible)
                    .retain(|message| pending.sending.contains(&message.message_id));
            }
            state.changes.chat(&key).status = true;
        }
        Some(())
    });
    if last.is_none() {
        return;
    }
    let release = {
        let core = core.clone();
        let key = key.clone();
        async move {
            cache::save_chat(&core, &key).await;
            cache::trim(&core, false);
            // Out of the foreground there is no timer to wait with: released at once.
            let mut mode = core.mode.subscribe();
            tokio::select! {
                () = tokio::time::sleep(chat_sync::RELEASE_AFTER) => {}
                _ = mode.wait_for(|mode| !mode.is_foreground()) => {}
            }
            core.with(|state| {
                if let Some(server) = state.servers.get_mut(&key.server)
                    && server
                        .chats
                        .get(&key.thread)
                        .is_some_and(|entry| entry.readers == 0)
                    && !server.pending.contains_key(&key.thread)
                    && !server.launching.contains(&key.thread)
                {
                    server.chats.remove(&key.thread);
                    state.changes.chat(&key).reset = true;
                }
            });
        }
    };
    let release = Task::spawn(release);
    core.with(|state| {
        if let Some((entry, _)) = state.chat(&key) {
            entry.release = Some(release);
        }
    });
    cache::trim(core, false);
}

fn follow_attention(core: &Core) {
    let mode = core.mode.borrow();
    let wanted = mode.notifies() || (mode.is_foreground() && core.alerts.get());
    core.attention
        .send_if_modified(|now| std::mem::replace(now, wanted) != wanted);
}

fn set_mode(core: &Rc<Core>, mode: Mode) {
    let old = core.mode.borrow().clone();
    if old == mode {
        return;
    }
    core.with(|state| {
        for server in state.servers.values_mut() {
            // A quiet connection is a different one. Forgetting the session here keeps
            // anything from subscribing on the old one.
            if !mode.accepts_socket(old.quiet()) {
                if let Some(session) = server.session.send_replace(None) {
                    session.client.close();
                }
                server.unsynced(mode.lists_live());
            }
            if old.is_foreground()
                && mode.notifies()
                && !core.alerts.get()
                && server.shell.view.status == crate::SyncStatus::Live
            {
                // What was on screen needs no notification.
                server.attention_cursor = server
                    .attention_cursor
                    .max(Some(server.shell.view.sequence));
            }
        }
    });
    core.mode.send_replace(mode);
    follow_attention(core);
    if old.is_foreground() {
        let core = core.clone();
        tokio::task::spawn_local(async move { save_all(&core).await });
    }
}

async fn save_all(core: &Rc<Core>) {
    let (servers, chats) = core.with(|state| {
        let chats: Vec<ChatKey> = state
            .servers
            .iter()
            .flat_map(|(key, server)| {
                server.chats.keys().map(|thread| ChatKey {
                    server: key.clone(),
                    thread: thread.clone(),
                })
            })
            .collect();
        (state.servers.keys().cloned().collect::<Vec<_>>(), chats)
    });
    for server in &servers {
        if let Err(error) = crate::later::save(core, server).await {
            eprintln!("vanish-client: {error}");
        }
    }
    for chat in &chats {
        cache::save_chat(core, chat).await;
    }
    for server in &servers {
        cache::save_server(core, server).await;
    }
}

async fn shut_down(core: &Rc<Core>) {
    core.with(|state| {
        for server in state.servers.values_mut() {
            for entry in server.chats.values_mut() {
                entry.task = None;
            }
        }
    });
    save_all(core).await;
    core.with(|state| {
        state.feeds.clear();
        state.servers.clear();
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finding_the_address_during_restore_does_not_restart_the_first_connection() {
        let folder = tempfile::tempdir().unwrap();
        let client = Client::start(Options {
            cache_dir: Some(folder.path().to_owned()),
            ..Options::default()
        })
        .unwrap();
        let cache = client
            .answer(|core| async move { Ok(core.cache_reads.clone()) })
            .wait()
            .unwrap();
        let paused = cache
            .try_acquire_many(cache.available_permits() as u32)
            .unwrap();
        let key = ServerKey::new("desk");
        let target = ServerTarget::new(key.clone(), "Desk", "");
        let lookup = client.add_server_with_lookup(
            target,
            || std::thread::current().id(),
            |_| Some("ws://127.0.0.1:0".to_owned()),
        );
        let worker = lookup.wait().unwrap();
        let (url, restoring, restart, owner) = client
            .answer(move |core| async move {
                Ok(core.with(|state| {
                    let server = &state.servers[&key];
                    (
                        server.target.url.clone(),
                        server.tasks.is_empty(),
                        server.control.capacity() < server.control.max_capacity(),
                        std::thread::current().id(),
                    )
                }))
            })
            .wait()
            .unwrap();
        assert_ne!(worker, std::thread::current().id());
        assert_ne!(worker, owner);
        assert!(restoring && !restart);
        assert_eq!(url, "ws://127.0.0.1:0");
        drop(client);
        drop(paused);
    }

    #[test]
    fn a_late_address_cannot_redirect_a_replacement_server() {
        let client = Client::start(Options::default()).unwrap();
        let (release, waiting) = std::sync::mpsc::channel();
        let key = ServerKey::new("desk");
        let original = ServerTarget::new(key.clone(), "Old", "");
        let lookup = client.add_server_with_lookup(
            original,
            move || waiting.recv_timeout(Duration::from_secs(10)).unwrap(),
            |_: &()| Some("ws://127.0.0.1:0".to_owned()),
        );
        client.add_server(ServerTarget::new(key.clone(), "New", ""));
        client.answer(|_| async { Ok(()) }).wait().unwrap();
        release.send(()).unwrap();
        assert_eq!(lookup.wait(), Err(CommandError::Stopped));
        let current = client.server(&key).unwrap();
        assert_eq!(current.label, "New");
        assert!(current.url.is_empty());
    }

    #[tokio::test]
    async fn losing_the_local_pressure_feed_restores_the_remote_chat_cache() {
        tokio::task::LocalSet::new()
            .run_until(async {
                let core = Rc::new(Core::new(
                    Arc::new(Shared::new(Box::new(|| {}))),
                    Settings {
                        cache_dir: None,
                        state_dir: None,
                        frame: Duration::ZERO,
                        creation_source: "web",
                        saves_power: || None,
                    },
                ));
                let local = ServerKey::new("desk");
                let mut here = ServerTarget::new(local.clone(), "Desk", "");
                here.this_machine = true;
                add_server(&core, here);
                let chat = ChatKey {
                    server: ServerKey::new("other"),
                    thread: Id::from("chat"),
                };
                add_server(&core, ServerTarget::new(chat.server.clone(), "Other", ""));
                let mut config: crate::ServerConfig = vanish_contracts::json::from_str(
                    include_str!("../tests/fixtures/server-config.json"),
                )
                .unwrap();
                config.settings.protect_this_pc = true;
                config.host_pressure = Some(
                    serde_json::from_value(serde_json::json!({
                        "memory": "severe", "disk": "none", "cpu": "none", "io": "none",
                        "diskFreeBytes": null, "heaviestAgents": [],
                    }))
                    .unwrap(),
                );
                core.with(|state| {
                    state.servers.get_mut(&local).unwrap().config = Some(Arc::new(config));
                });
                let kept = || {
                    open_chat(&core, chat.clone());
                    close_chat(&core, chat.clone());
                    core.with(|state| state.servers[&chat.server].chats.contains_key(&chat.thread))
                };
                assert!(!kept());
                let report = serde_json::value::to_raw_value(&serde_json::json!({
                    "version": 1, "type": "agentSessionsUpdated", "payload": [{
                        "threadId": "one", "providerThreadId": "p1",
                        "providerSessionId": "s1", "state": "attached"
                    }]
                }))
                .unwrap();
                let sessions =
                    || core.with(|state| state.servers[&local].shell.view.agent_sessions.clone());
                let receive = || {
                    crate::config::apply(&core, &local, "Desk", std::slice::from_ref(&report))
                        .unwrap()
                };
                receive();
                let previous = sessions().unwrap();
                assert_eq!(previous.len(), 1);
                receive();
                assert!(Arc::ptr_eq(&previous, &sessions().unwrap()));
                crate::config::forget_live(&core, &local);
                assert!(sessions().is_none());
                assert!(kept());
                shut_down(&core).await;
            })
            .await;
    }
}
