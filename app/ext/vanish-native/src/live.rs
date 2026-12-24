//! The one way live data reaches TSX. See README.md for how an area adds its own.
//!
//! `vanish-client` runs on its own thread and wakes the engine thread at most once per frame.
//! There [`run`] takes what changed and asks each [`LiveValue`], [`LiveList`] and [`LiveText`]
//! it concerns to read its snapshot again; only what differs is posted to TSX. Nothing runs
//! while nothing changes, and a part no screen listens to is not even read.

// The lint fires on Android although the values that can be `const` are.
#![cfg_attr(target_os = "android", allow(clippy::missing_const_for_thread_local))]

use std::cell::{Cell, RefCell};
use std::pin::Pin;
use std::rc::{Rc, Weak};
use std::sync::Arc;
use std::task::{Context, Poll, Waker};

use nsh_core::element::CallbackArgs;
use nsh_core::prelude::*;
use tokio::sync::{Notify, oneshot};
use vanish_client::contracts::Rpc;
use vanish_client::{
    Changes, ChatChanges, ChatKey, Client, Feed, FeedEvent, Options, Pending, ServerKey,
};

thread_local! {
    static CLIENT: RefCell<Option<Arc<Client>>> = const { RefCell::new(None) };
    static PARTS: RefCell<Vec<Weak<dyn Part>>> = const { RefCell::new(Vec::new()) };
    static WOKEN: Arc<Notify> = Arc::new(Notify::new());
    /// Handed over and not taken up yet.
    static HANDED: RefCell<Vec<Work>> = const { RefCell::new(Vec::new()) };
    static WORKER: RefCell<Option<Waker>> = const { RefCell::new(None) };
    /// Said by [`tell`] and not handed to nsh yet.
    static TOLD: RefCell<Vec<Box<dyn FnOnce()>>> = const { RefCell::new(Vec::new()) };
    static TELLER: RefCell<Option<Waker>> = const { RefCell::new(None) };
}

type Work = Pin<Box<dyn Future<Output = ()>>>;

/// Something that shows a piece of the client's state.
trait Part {
    fn changed(&self, client: &Client, changes: &Changes);
}

/// Starts the client, once. Fails only when the system gives no thread.
pub fn start(options: Options) -> Result<Arc<Client>, String> {
    if let Some(client) = client() {
        return Ok(client);
    }
    let woken = WOKEN.with(Arc::clone);
    let client = new_client(options, move || woken.notify_one())?;
    CLIENT.with(|slot| slot.replace(Some(client.clone())));
    Ok(client)
}

#[cfg(not(target_os = "android"))]
fn new_client(
    options: Options,
    wake: impl Fn() + Send + Sync + 'static,
) -> Result<Arc<Client>, String> {
    let options = Options {
        on_changes: Box::new(wake),
        ..options
    };
    Client::start(options)
        .map(Arc::new)
        .map_err(|error| error.to_string())
}

/// A phone's process has one client, which also outlives the screen (`android.rs`).
#[cfg(target_os = "android")]
fn new_client(_: Options, wake: impl Fn() + Send + 'static) -> Result<Arc<Client>, String> {
    crate::android::on_screen(wake).ok_or_else(|| "The system gave no thread.".to_owned())
}

/// Saves the cache and closes every connection. A phone keeps them for its service.
pub fn stop() {
    // Taken out first: the drop joins the client's thread.
    let client = CLIENT.with(RefCell::take);
    drop(client);
}

/// The running client; none while the app shows invented data.
#[must_use]
pub fn client() -> Option<Arc<Client>> {
    CLIENT.with(|slot| slot.borrow().clone())
}

/// Sends something to a server and waits for its answer, or gives the text that says why not.
pub async fn command<T>(ask: impl FnOnce(&Client) -> Pending<T>) -> Result<T, String> {
    let Some(client) = client() else {
        return Err("Not connected to a server.".to_owned());
    };
    ask(&client).await.map_err(|error| error.to_string())
}

/// Hands changes to the parts, for as long as the app runs.
pub async fn run() {
    let woken = WOKEN.with(Arc::clone);
    let deliveries = async {
        loop {
            woken.notified().await;
            deliver();
        }
    };
    tokio::join!(deliveries, work(), teller());
}

/// Calls a function of TSX with a value. Everything Rust says goes through here, because TSX must
/// hear it in the order it was said: the last value it hears is the one it keeps, and a change of
/// a list builds on the one before.
///
/// `Callback::post` alone does not keep that order. What a module function posts that TSX called
/// without waiting for a result comes in front of what a later call of the same turn posted. So
/// nothing is posted from inside such a call: a task of its own hands everything over.
pub(crate) fn tell<T: CallbackArgs + 'static>(listener: &Callback<T>, value: T) {
    let listener = listener.clone();
    #[expect(clippy::disallowed_methods, reason = "the one place that may")]
    let say = move || listener.post(value);
    TELLER.with_borrow(|teller| match teller {
        Some(teller) => {
            TOLD.with_borrow_mut(|told| told.push(Box::new(say)));
            teller.wake_by_ref();
        }
        // Invented data: nobody runs the task.
        None => say(),
    });
}

/// Hands over what [`tell`] was given.
async fn teller() {
    struct Ends;
    impl Drop for Ends {
        fn drop(&mut self) {
            TELLER.take();
            hand_over();
        }
    }
    let _ends = Ends;
    std::future::poll_fn(|cx| {
        TELLER.replace(Some(cx.waker().clone()));
        hand_over();
        Poll::<()>::Pending
    })
    .await;
}

fn hand_over() {
    for say in TOLD.take() {
        say();
    }
}

/// Work handed to [`keep_running`]; awaiting it gives what comes of it. Dropping it lets the
/// work go on.
pub struct Kept<T> {
    output: oneshot::Receiver<T>,
    cancel: oneshot::Sender<()>,
}

impl<T> Kept<T> {
    /// Ends the work now. Whoever waits for it waits forever.
    pub fn cancel(self) {
        // Refused only when the work is over already.
        let _ = self.cancel.send(());
    }
}

impl<T> Future for Kept<T> {
    type Output = T;

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<T> {
        match Pin::new(&mut self.output).poll(cx) {
            Poll::Ready(Ok(value)) => Poll::Ready(value),
            Poll::Ready(Err(_)) | Poll::Pending => Poll::Pending,
        }
    }
}

/// Runs work that goes on after a call from TSX, whatever becomes of the screen that asked.
/// Use this and not nsh's `spawn`, which panics there: it needs a component that runs.
pub fn keep_running<T: 'static>(work: impl Future<Output = T> + 'static) -> Kept<T> {
    let (done, output) = oneshot::channel();
    let (cancel, cancelled) = oneshot::channel();
    let work = async move {
        tokio::select! {
            biased;
            Ok(()) = cancelled => {}
            value = work => {
                // Nobody may be waiting for it.
                let _ = done.send(value);
            }
        }
    };
    HANDED.with(|handed| handed.borrow_mut().push(Box::pin(work)));
    if let Some(worker) = WORKER.with(RefCell::take) {
        worker.wake();
    }
    Kept { output, cancel }
}

/// Does what [`keep_running`] is given. There is never much of it at once, so all of it is
/// polled when any of it can go on.
async fn work() {
    let mut running: Vec<Work> = Vec::new();
    std::future::poll_fn(|cx| {
        WORKER.with(|worker| worker.replace(Some(cx.waker().clone())));
        loop {
            running.extend(HANDED.with(RefCell::take));
            running.retain_mut(|work| work.as_mut().poll(cx).is_pending());
            // Work may hand over more.
            if HANDED.with(|handed| handed.borrow().is_empty()) {
                return Poll::<()>::Pending;
            }
        }
    })
    .await;
}

fn deliver() {
    let Some(client) = client() else {
        return;
    };
    #[cfg(not(target_os = "android"))]
    let changes = client.take_changes();
    #[cfg(target_os = "android")]
    let changes = crate::android::changes(&client);
    if changes.is_empty() {
        return;
    }
    // Held outside the borrow: a part may add another one while it reads.
    let parts: Vec<Rc<dyn Part>> = PARTS.with(|parts| {
        let mut parts = parts.borrow_mut();
        parts.retain(|part| part.strong_count() > 0);
        parts.iter().filter_map(Weak::upgrade).collect()
    });
    for part in parts {
        part.changed(&client, &changes);
    }
}

/// Keeps a listener of [`listen`] or [`open_chat`]; dropping it stops it.
#[must_use]
pub struct Listening {
    _part: Rc<dyn Part>,
    chat: Option<ChatKey>,
}

impl Drop for Listening {
    fn drop(&mut self) {
        if let (Some(chat), Some(client)) = (self.chat.take(), client()) {
            client.close_chat(chat);
        }
    }
}

struct Hears<F>(F);

impl<F: Fn(&Client, &Changes)> Part for Hears<F> {
    fn changed(&self, client: &Client, changes: &Changes) {
        (self.0)(client, changes);
    }
}

/// Calls `hear` on the engine thread with whatever changed, for an area whose data is neither a
/// value, a list nor a text.
pub fn listen(hear: impl Fn(&Client, &Changes) + 'static) -> Listening {
    let part: Rc<dyn Part> = Rc::new(Hears(hear));
    attach(Rc::downgrade(&part));
    Listening {
        _part: part,
        chat: None,
    }
}

/// Opens a chat and calls `hear` with each of its changes, a `reset` first. The client counts
/// who has a chat open, so two views of one chat each hold their own.
pub fn open_chat(chat: ChatKey, hear: impl Fn(&Client, &ChatChanges) + 'static) -> Listening {
    let key = chat.clone();
    let mut listening = listen(move |client, changes| {
        if let Some(changes) = changes.chats.get(&key) {
            hear(client, changes);
        }
    });
    if let Some(client) = client() {
        client.open_chat(chat.clone());
        listening.chat = Some(chat);
    }
    listening
}

fn attach(part: Weak<dyn Part>) {
    PARTS.with(|parts| parts.borrow_mut().push(part));
}

/// The TSX functions that hear about one part.
pub(crate) struct Listeners<T> {
    next: Cell<u64>,
    all: RefCell<Vec<(u64, Callback<T>)>>,
}

impl<T> Default for Listeners<T> {
    fn default() -> Self {
        Self {
            next: Cell::new(0),
            all: RefCell::new(Vec::new()),
        }
    }
}

impl<T: JsValue + Clone + 'static> Listeners<T> {
    pub(crate) fn is_empty(&self) -> bool {
        self.all.borrow().is_empty()
    }

    pub(crate) fn add(&self, listener: Callback<T>) -> u64 {
        let id = self.next.get();
        self.next.set(id + 1);
        self.all.borrow_mut().push((id, listener));
        id
    }

    pub(crate) fn remove(&self, id: u64) {
        self.all.borrow_mut().retain(|(held, _)| *held != id);
    }

    pub(crate) fn post(&self, value: &T) {
        for (_, listener) in self.all.borrow().iter() {
            tell(listener, value.clone());
        }
    }
}

type Touches = Box<dyn Fn(&Changes) -> bool>;
type Read<T> = Box<dyn Fn(&Client) -> T>;

/// A small value of the client's state.
///
/// `touches` says which changes can alter it, `read` builds it. TSX hears about it only when
/// it differs. It is `T::default()` while no client runs.
pub struct LiveValue<T: 'static>(Rc<Value<T>>);

struct Value<T: 'static> {
    touches: Touches,
    read: Read<T>,
    /// None until somebody asks.
    held: RefCell<Option<T>>,
    stale: Cell<bool>,
    listeners: Listeners<T>,
}

impl<T: JsValue + Clone + PartialEq + Default + 'static> LiveValue<T> {
    pub fn new(
        touches: impl Fn(&Changes) -> bool + 'static,
        read: impl Fn(&Client) -> T + 'static,
    ) -> Self {
        Self(Rc::new(Value {
            touches: Box::new(touches),
            read: Box::new(read),
            held: RefCell::new(None),
            stale: Cell::new(false),
            listeners: Listeners::default(),
        }))
    }

    /// The value as TSX last heard it, or read now when it was not asked for before.
    pub fn now(&self) -> T {
        let part = &self.0;
        let first = part.held.borrow().is_none();
        if first || part.stale.replace(false) {
            let Some(client) = client() else {
                return T::default();
            };
            if first {
                attach(Rc::downgrade(part) as Weak<dyn Part>);
            }
            let value = (part.read)(&client);
            part.held.replace(Some(value));
        }
        part.held.borrow().clone().unwrap_or_default()
    }

    /// Reads the value again because something besides the client's state changed.
    pub fn refresh(&self) {
        let asked_for = self.0.held.borrow().is_some();
        if let (Some(client), true) = (client(), asked_for) {
            self.0.reread(&client);
        }
    }

    /// Calls `listener` with each later value until the returned function is called.
    pub fn on_change(&self, listener: Callback<T>) -> Stop {
        // Later values are compared with this one.
        self.now();
        let id = self.0.listeners.add(listener);
        let part = Rc::downgrade(&self.0);
        Stop::new(move || {
            if let Some(part) = part.upgrade() {
                part.listeners.remove(id);
            }
        })
    }
}

impl<T: JsValue + Clone + PartialEq + 'static> Part for Value<T> {
    fn changed(&self, client: &Client, changes: &Changes) {
        if (self.touches)(changes) {
            self.reread(client);
        }
    }
}

impl<T: JsValue + Clone + PartialEq + 'static> Value<T> {
    fn reread(&self, client: &Client) {
        if self.listeners.is_empty() {
            self.stale.set(true);
            return;
        }
        let value = (self.read)(client);
        if self.held.borrow().as_ref() == Some(&value) {
            return;
        }
        self.listeners.post(&value);
        self.held.replace(Some(value));
    }
}

/// The rows of a list in order, by key.
pub type Rows<R> = indexmap::IndexMap<SharedString, R>;

/// Keys put in place of others.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct Splice {
    /// Where, after the splices before this one.
    pub at: u32,
    /// How many keys go.
    pub removed: u32,
    /// The keys that come.
    pub keys: Vec<SharedString>,
}

/// How a list differs from what TSX has.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct ListChange {
    /// Applied one after another.
    pub splices: Vec<Splice>,
    /// Keys that stay and whose row reads differently.
    pub changed: Vec<SharedString>,
}

/// A list of the client's state. TSX holds its keys and asks for the rows it draws.
///
/// `R` is whatever is cheap to build for every row and to compare, usually an `Arc` of the
/// client's record in a [`Same`]; the area's `row` function turns one of them into what TSX sees.
pub struct LiveList<R: 'static>(Rc<List<R>>);

struct List<R: 'static> {
    touches: Touches,
    read: Read<Rows<R>>,
    held: RefCell<Option<Rows<R>>>,
    stale: Cell<bool>,
    listeners: Listeners<ListChange>,
}

impl<R: Clone + PartialEq + 'static> LiveList<R> {
    pub fn new(
        touches: impl Fn(&Changes) -> bool + 'static,
        read: impl Fn(&Client) -> Rows<R> + 'static,
    ) -> Self {
        Self(Rc::new(List {
            touches: Box::new(touches),
            read: Box::new(read),
            held: RefCell::new(None),
            stale: Cell::new(false),
            listeners: Listeners::default(),
        }))
    }

    fn with<T: Default>(&self, look: impl FnOnce(&Rows<R>) -> T) -> T {
        let part = &self.0;
        let first = part.held.borrow().is_none();
        if first || part.stale.replace(false) {
            let Some(client) = client() else {
                return T::default();
            };
            if first {
                attach(Rc::downgrade(part) as Weak<dyn Part>);
            }
            let rows = (part.read)(&client);
            part.held.replace(Some(rows));
        }
        part.held.borrow().as_ref().map(look).unwrap_or_default()
    }

    /// Every key, in order.
    pub fn keys(&self) -> Vec<SharedString> {
        self.with(|rows| rows.keys().cloned().collect())
    }

    /// The row under a key.
    pub fn row(&self, key: &str) -> Option<R> {
        self.with(|rows| rows.get(key).cloned())
    }

    /// Reads the rows again because something besides the client's state changed: a filter, a
    /// folded section. TSX hears the difference like any other.
    pub fn refresh(&self) {
        let asked_for = self.0.held.borrow().is_some();
        if let (Some(client), true) = (client(), asked_for) {
            self.0.reread(&client);
        }
    }

    /// Calls `listener` with each later change until the returned function is called.
    pub fn on_change(&self, listener: Callback<ListChange>) -> Stop {
        self.with(|_| ());
        let id = self.0.listeners.add(listener);
        let part = Rc::downgrade(&self.0);
        Stop::new(move || {
            if let Some(part) = part.upgrade() {
                part.listeners.remove(id);
            }
        })
    }
}

impl<R: PartialEq + 'static> List<R> {
    fn reread(&self, client: &Client) {
        if self.listeners.is_empty() {
            self.stale.set(true);
            return;
        }
        let rows = (self.read)(client);
        let change = self.held.borrow().as_ref().map_or_else(
            || difference(&Rows::new(), &rows),
            |old| difference(old, &rows),
        );
        // Kept even when nothing differs to TSX: the records behind equal rows may be new.
        self.held.replace(Some(rows));
        if change != ListChange::default() {
            self.listeners.post(&change);
        }
    }
}

impl<R: PartialEq + 'static> Part for List<R> {
    fn changed(&self, client: &Client, changes: &Changes) {
        if (self.touches)(changes) {
            self.reread(client);
        }
    }
}

/// A shared record that counts as unchanged while it is the same one. Comparing thousands of
/// records field by field would cost more than drawing the few that did change.
#[derive(Debug)]
pub struct Same<T>(pub Arc<T>);

impl<T> Clone for Same<T> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<T> PartialEq for Same<T> {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

pub(crate) fn difference<R: PartialEq>(old: &Rows<R>, new: &Rows<R>) -> ListChange {
    let key = |rows: &Rows<R>, index: usize| rows.get_index(index).map(|(key, _)| key.clone());
    let same = |a: usize, b: usize| {
        old.get_index(a).map(|(key, _)| key) == new.get_index(b).map(|(key, _)| key)
    };
    let shorter = old.len().min(new.len());
    let start = (0..shorter).take_while(|&i| same(i, i)).count();
    let end = (1..=shorter - start)
        .take_while(|&i| same(old.len() - i, new.len() - i))
        .count();
    let (old_end, new_end) = (old.len() - end, new.len() - end);
    let removed = old_end - start;
    let inserted = new_end - start;
    let count = |n: usize| u32::try_from(n).unwrap_or(u32::MAX);
    let mut splices = Vec::new();
    // One row that moved is two small splices, not every row it passed.
    let moved = removed == inserted && removed > 1;
    if moved && same(old_end - 1, start) && (start..old_end - 1).all(|i| same(i, i + 1)) {
        splices.push(Splice {
            at: count(old_end - 1),
            removed: 1,
            keys: Vec::new(),
        });
        splices.push(Splice {
            at: count(start),
            removed: 0,
            keys: key(new, start).into_iter().collect(),
        });
    } else if moved && same(start, new_end - 1) && (start + 1..old_end).all(|i| same(i, i - 1)) {
        splices.push(Splice {
            at: count(start),
            removed: 1,
            keys: Vec::new(),
        });
        splices.push(Splice {
            at: count(new_end - 1),
            removed: 0,
            keys: key(new, new_end - 1).into_iter().collect(),
        });
    } else if removed > 0 || inserted > 0 {
        splices.push(Splice {
            at: count(start),
            removed: count(removed),
            keys: (start..new_end).filter_map(|i| key(new, i)).collect(),
        });
    }
    let changed = new
        .iter()
        .filter(|(key, row)| old.get(*key).is_some_and(|before| before != *row))
        .map(|(key, _)| key.clone())
        .collect();
    ListChange { splices, changed }
}

/// Text that mostly grows at its end.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct TextChange {
    /// Everything from this UTF-16 offset on is replaced by `text`.
    pub at: u32,
    /// What is new.
    pub text: String,
}

/// A text of the client's state that streams: TSX is given what was added, not the whole again.
pub struct LiveText(Rc<Text>);

struct Text {
    touches: Touches,
    read: Read<String>,
    held: RefCell<Option<String>>,
    stale: Cell<bool>,
    listeners: Listeners<TextChange>,
}

impl LiveText {
    pub fn new(
        touches: impl Fn(&Changes) -> bool + 'static,
        read: impl Fn(&Client) -> String + 'static,
    ) -> Self {
        Self(Rc::new(Text {
            touches: Box::new(touches),
            read: Box::new(read),
            held: RefCell::new(None),
            stale: Cell::new(false),
            listeners: Listeners::default(),
        }))
    }

    /// The whole text.
    pub fn now(&self) -> String {
        let part = &self.0;
        let first = part.held.borrow().is_none();
        if first || part.stale.replace(false) {
            let Some(client) = client() else {
                return String::new();
            };
            if first {
                attach(Rc::downgrade(part) as Weak<dyn Part>);
            }
            let text = (part.read)(&client);
            part.held.replace(Some(text));
        }
        part.held.borrow().clone().unwrap_or_default()
    }

    /// Calls `listener` with each later change until the returned function is called.
    pub fn on_change(&self, listener: Callback<TextChange>) -> Stop {
        self.now();
        let id = self.0.listeners.add(listener);
        let part = Rc::downgrade(&self.0);
        Stop::new(move || {
            if let Some(part) = part.upgrade() {
                part.listeners.remove(id);
            }
        })
    }
}

impl Part for Text {
    fn changed(&self, client: &Client, changes: &Changes) {
        if !(self.touches)(changes) {
            return;
        }
        if self.listeners.is_empty() {
            self.stale.set(true);
            return;
        }
        let text = (self.read)(client);
        let change = appended(self.held.borrow().as_deref().unwrap_or_default(), &text);
        if let Some(change) = change {
            self.listeners.post(&change);
            self.held.replace(Some(text));
        }
    }
}

fn appended(old: &str, new: &str) -> Option<TextChange> {
    if old == new {
        return None;
    }
    let mut keep = old
        .bytes()
        .zip(new.bytes())
        .take_while(|(a, b)| a == b)
        .count();
    while !old.is_char_boundary(keep) || !new.is_char_boundary(keep) {
        keep -= 1;
    }
    let (kept, added) = new.split_at(keep);
    Some(TextChange {
        at: u32::try_from(kept.encode_utf16().count()).unwrap_or(u32::MAX),
        text: added.to_owned(),
    })
}

/// A subscription of the protocol, folded into a small state that TSX sees like a
/// [`LiveValue`]. Dropping it unsubscribes.
pub struct LiveFeed<S: 'static>(Rc<Folded<S>>);

type Drain<S> = Box<dyn Fn(&Changes, &S) -> Option<S>>;

struct Folded<S: 'static> {
    state: RefCell<S>,
    listeners: Listeners<S>,
    /// The state after the values that wait, if there are any.
    drain: Drain<S>,
}

impl<S: JsValue + Clone + PartialEq + Default + 'static> LiveFeed<S> {
    /// Subscribes. `fold` works each value into the state; on [`FeedEvent::Restarted`] the
    /// values that follow start over.
    pub fn new<M: Rpc + 'static>(
        server: ServerKey,
        input: &M::Input,
        fold: impl Fn(&mut S, FeedEvent<M::Output>) + 'static,
    ) -> Self
    where
        M::Output: serde::de::DeserializeOwned + Send + 'static,
    {
        let feed: Option<RefCell<Feed<M::Output>>> =
            client().map(|client| RefCell::new(client.watch::<M>(server, input)));
        let folded = Rc::new(Folded {
            state: RefCell::new(S::default()),
            listeners: Listeners::default(),
            drain: Box::new(move |changes, state| {
                let mut feed = feed.as_ref()?.borrow_mut();
                if !changes.feeds.contains(&feed.id) {
                    return None;
                }
                let mut state = state.clone();
                while let Some(event) = feed.try_next() {
                    fold(&mut state, event);
                }
                Some(state)
            }),
        });
        attach(Rc::downgrade(&folded) as Weak<dyn Part>);
        Self(folded)
    }

    /// The state so far.
    pub fn now(&self) -> S {
        self.0.state.borrow().clone()
    }

    /// Calls `listener` with each later state until the returned function is called.
    pub fn on_change(&self, listener: Callback<S>) -> Stop {
        let id = self.0.listeners.add(listener);
        let part = Rc::downgrade(&self.0);
        Stop::new(move || {
            if let Some(part) = part.upgrade() {
                part.listeners.remove(id);
            }
        })
    }
}

impl<S: JsValue + Clone + PartialEq + 'static> Part for Folded<S> {
    fn changed(&self, _client: &Client, changes: &Changes) {
        let next = (self.drain)(changes, &self.state.borrow());
        if let Some(next) = next
            && *self.state.borrow() != next
        {
            self.listeners.post(&next);
            self.state.replace(next);
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn rows(keys: &[&str]) -> Rows<u32> {
        keys.iter()
            .map(|key| (SharedString::from((*key).to_owned()), 0))
            .collect()
    }

    fn apply(old: &[&str], change: &ListChange) -> Vec<String> {
        let mut keys: Vec<String> = old.iter().map(|key| (*key).to_owned()).collect();
        for splice in &change.splices {
            let at = splice.at as usize;
            let new = splice.keys.iter().map(|key| key.as_str().to_owned());
            keys.splice(at..at + splice.removed as usize, new);
        }
        keys
    }

    #[test]
    fn splices_turn_the_old_keys_into_the_new_ones() {
        let cases: &[(&[&str], &[&str], usize)] = &[
            (&[], &["a", "b"], 2),
            (&["a", "b"], &[], 0),
            (&["a", "b", "c"], &["a", "x", "b", "c"], 1),
            (&["a", "b", "c", "d"], &["d", "a", "b", "c"], 1),
            (&["a", "b", "c", "d"], &["b", "c", "d", "a"], 1),
            (&["a", "b", "c", "d"], &["a", "d", "b", "c"], 1),
            (&["a", "b"], &["b", "a"], 1),
            (&["a", "b", "c", "d"], &["c", "d", "a", "b"], 4),
            (&["a", "b", "a2"], &["a2", "b"], 2),
            (&["a"], &["a"], 0),
        ];
        for (old, new, sent) in cases {
            let change = difference(&rows(old), &rows(new));
            assert_eq!(apply(old, &change), *new, "{old:?} to {new:?}");
            let keys: usize = change.splices.iter().map(|splice| splice.keys.len()).sum();
            assert_eq!(keys, *sent, "keys sent for {old:?} to {new:?}");
        }
    }

    #[tokio::test(flavor = "current_thread")]
    async fn work_goes_on_without_its_caller_until_it_is_cancelled() {
        let said: Rc<RefCell<Vec<&str>>> = Rc::default();
        let heard = said.clone();
        // Handed over before anything runs it, and it hands over more itself.
        drop(keep_running(async move {
            tokio::task::yield_now().await;
            heard.borrow_mut().push("first");
            let more = heard.clone();
            keep_running(async move { more.borrow_mut().push("second") }).await;
            heard.borrow_mut().push("third");
        }));
        let heard = said.clone();
        let (open, gate) = oneshot::channel::<()>();
        let stopped = keep_running(async move {
            let _ = gate.await;
            heard.borrow_mut().push("never");
        });
        let caller = async {
            assert_eq!(keep_running(async { 7 }).await, 7);
            stopped.cancel();
            tokio::task::yield_now().await;
            assert!(open.send(()).is_err(), "the cancelled work is gone");
            while said.borrow().len() < 3 {
                tokio::task::yield_now().await;
            }
        };
        tokio::select! {
            // The caller looks after its cancelled work had its turn.
            biased;
            () = work() => {}
            () = caller => {}
        }
        assert_eq!(*said.borrow(), ["first", "second", "third"]);
    }

    #[test]
    fn a_row_that_reads_differently_is_named_without_a_splice() {
        let mut new = rows(&["a", "b", "c"]);
        new.insert("b".into(), 1);
        let change = difference(&rows(&["a", "b", "c"]), &new);
        assert!(change.splices.is_empty());
        assert_eq!(change.changed, vec![SharedString::from("b")]);
    }

    #[test]
    fn text_that_grew_sends_the_end_and_counts_as_javascript_does() {
        assert_eq!(appended("ab", "ab"), None);
        let grown = appended("a😀", "a😀b").unwrap();
        assert_eq!((grown.at, grown.text.as_str()), (3, "b"));
        // Both start with the same three bytes; the character is replaced whole.
        let replaced = appended("x😀", "x😁").unwrap();
        assert_eq!((replaced.at, replaced.text.as_str()), (1, "😁"));
        let shorter = appended("hello", "help").unwrap();
        assert_eq!((shorter.at, shorter.text.as_str()), (3, "p"));
    }
}
