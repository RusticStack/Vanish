//! What a settings page shows of one server, or of one project on it: subscriptions that run only
//! while a page listens, a state they are folded into, and the small value TSX gets of it.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::sync::Arc;
use std::thread::LocalKey;

use nsh_core::prelude::*;
use vanish_client::contracts::{
    ClientServerSettingsPatch, EditorId, LaunchEditorInput, Rpc, ServerUpdateSettingsInput, methods,
};
use vanish_client::{
    Client, Feed, FeedEvent, ServerChanges, ServerConfig, ServerKey, ServerSnapshot,
};

use crate::live::{self, Listening};

/// What the client knows of a server.
pub fn known(server: &ServerKey) -> Result<Arc<ServerSnapshot>, String> {
    live::client()
        .and_then(|client| client.server(server))
        .ok_or_else(|| "Not connected to a server.".to_owned())
}

/// How a server is set up.
pub fn config(server: &ServerKey) -> Result<Arc<ServerConfig>, String> {
    let known = known(server)?;
    known
        .config
        .clone()
        .ok_or_else(|| format!("{} has not said yet how it is set up.", known.label))
}

/// Opens a file of a server in an editor of its computer.
pub async fn open_file(
    server: ServerKey,
    path: fn(&ServerConfig) -> Option<String>,
) -> Result<(), String> {
    let config = config(&server)?;
    let mut editors = config.available_editors.iter().copied();
    let editor = editors.find(|editor| *editor != EditorId::FileManager);
    let input = LaunchEditorInput {
        cwd: path(&config).ok_or("There is nothing to open any more.")?,
        editor: editor.unwrap_or(EditorId::FileManager),
        position: None,
        project_root: None,
        // The file manager shows the file in its folder.
        reveal: editor.is_none().then_some(true),
    };
    live::command(|client| client.call::<methods::ShellOpenInEditor>(server, &input)).await
}

/// Changes a server's settings.
pub async fn save(server: ServerKey, patch: ClientServerSettingsPatch) -> Result<(), String> {
    let input = ServerUpdateSettingsInput {
        patch,
        provider_instance_mutation: None,
        sparse_result: None,
        settings_defaults_digest: None,
    };
    live::command(|client| client.call::<methods::ServerUpdateSettings>(server, &input)).await?;
    Ok(())
}

/// Whose data it is.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct At {
    pub server: ServerKey,
    pub project: Option<String>,
}

impl At {
    pub fn new(server: impl AsRef<str>, project: Option<String>) -> Self {
        Self {
            server: ServerKey::new(server),
            project,
        }
    }

    pub fn server(server: impl AsRef<str>) -> Self {
        Self::new(server, None)
    }
}

/// A subscription that is worked into the state.
pub trait Source<S> {
    fn id(&self) -> u64;
    fn drain(&mut self, state: &mut S);
}

struct Folding<M: Rpc, F> {
    feed: Feed<M::Output>,
    fold: F,
}

impl<S, M: Rpc, F: Fn(&mut S, FeedEvent<M::Output>)> Source<S> for Folding<M, F> {
    fn id(&self) -> u64 {
        self.feed.id
    }

    fn drain(&mut self, state: &mut S) {
        while let Some(event) = self.feed.try_next() {
            (self.fold)(state, event);
        }
    }
}

/// Subscribes to `M`. On [`FeedEvent::Restarted`] the values that follow start over.
pub fn source<M: Rpc + 'static, S: 'static>(
    client: &Client,
    server: &ServerKey,
    input: &M::Input,
    fold: impl Fn(&mut S, FeedEvent<M::Output>) + 'static,
) -> Box<dyn Source<S>>
where
    M::Output: serde::de::DeserializeOwned + Send + 'static,
{
    Box::new(Folding::<M, _> {
        feed: client.watch::<M>(server.clone(), input),
        fold,
    })
}

type Sources<S> = Vec<Box<dyn Source<S>>>;

struct Open<S, T> {
    state: S,
    sources: Sources<S>,
    shown: T,
    listeners: Vec<(u64, Callback<T>)>,
}

/// Lives in a `thread_local`. `S` is `()` for what the client's own state is enough for.
pub struct Area<S: 'static, T: 'static> {
    touches: fn(&ServerChanges) -> bool,
    open: fn(&Client, &At) -> Sources<S>,
    view: fn(&Client, &At, &S) -> T,
    entries: RefCell<BTreeMap<At, Open<S, T>>>,
    hears: RefCell<Option<Listening>>,
    next: Cell<u64>,
}

impl<S: 'static, T: 'static> Area<S, T> {
    /// `touches` says which changes of the server alter the view, `open` starts the
    /// subscriptions, `view` builds what TSX sees.
    pub fn new(
        touches: fn(&ServerChanges) -> bool,
        open: fn(&Client, &At) -> Sources<S>,
        view: fn(&Client, &At, &S) -> T,
    ) -> Self {
        Self {
            touches,
            open,
            view,
            entries: RefCell::default(),
            hears: RefCell::default(),
            next: Cell::new(0),
        }
    }
}

/// An area without subscriptions, read from the client's state.
pub fn plain<T: 'static>(
    touches: fn(&ServerChanges) -> bool,
    view: fn(&Client, &At, &()) -> T,
) -> Area<(), T> {
    Area::new(touches, |_, _| Vec::new(), view)
}

/// What TSX sees now: the default without a client.
pub fn now<S: Default + 'static, T: Clone + Default + 'static>(
    area: &'static LocalKey<Area<S, T>>,
    at: &At,
) -> T {
    area.with(|area| {
        if let Some(open) = area.entries.borrow().get(at) {
            return open.shown.clone();
        }
        live::client().map_or_else(T::default, |client| (area.view)(&client, at, &S::default()))
    })
}

/// Hears every later value. The subscriptions run from the first listener to the last.
pub fn on_change<S, T>(area: &'static LocalKey<Area<S, T>>, at: At, listener: Callback<T>) -> Stop
where
    S: Default + 'static,
    T: JsValue + Clone + PartialEq + Default + 'static,
{
    let id = area.with(|this| {
        let id = this.next.get();
        this.next.set(id + 1);
        follow(area, this);
        let mut entries = this.entries.borrow_mut();
        let open = entries.entry(at.clone()).or_insert_with(|| {
            let state = S::default();
            let client = live::client();
            Open {
                sources: client
                    .as_ref()
                    .map_or_else(Vec::new, |client| (this.open)(client, &at)),
                shown: client.map_or_else(T::default, |client| (this.view)(&client, &at, &state)),
                state,
                listeners: Vec::new(),
            }
        });
        open.listeners.push((id, listener));
        id
    });
    Stop::new(move || {
        // The subscriptions end outside the borrow.
        let ended = area.with(|this| {
            let mut entries = this.entries.borrow_mut();
            let open = entries.get_mut(&at)?;
            open.listeners.retain(|(held, _)| *held != id);
            if open.listeners.is_empty() {
                entries.remove(&at)
            } else {
                None
            }
        });
        drop(ended);
    })
}

fn follow<S, T>(area: &'static LocalKey<Area<S, T>>, this: &Area<S, T>)
where
    S: 'static,
    T: JsValue + Clone + PartialEq + 'static,
{
    if this.hears.borrow().is_some() {
        return;
    }
    let hears = live::listen(move |client, changes| {
        area.with(|this| {
            for (at, open) in this.entries.borrow_mut().iter_mut() {
                let mut touched = changes.server_list
                    || changes.servers.get(&at.server).is_some_and(this.touches);
                for source in &mut open.sources {
                    if changes.feeds.contains(&source.id()) {
                        source.drain(&mut open.state);
                        touched = true;
                    }
                }
                if touched {
                    open.show((this.view)(client, at, &open.state));
                }
            }
        });
    });
    this.hears.replace(Some(hears));
}

impl<S: 'static, T: JsValue + Clone + PartialEq + 'static> Open<S, T> {
    fn show(&mut self, value: T) {
        if self.shown == value {
            return;
        }
        for (_, listener) in &self.listeners {
            live::tell(listener, value.clone());
        }
        self.shown = value;
    }
}

/// Changes the state for what did not come from a subscription, such as a command's answer, and
/// shows it. Nothing happens while no page listens.
pub fn change<S, T>(area: &'static LocalKey<Area<S, T>>, at: &At, work: impl FnOnce(&mut S))
where
    S: 'static,
    T: JsValue + Clone + PartialEq + 'static,
{
    let Some(client) = live::client() else {
        return;
    };
    area.with(|this| {
        if let Some(open) = this.entries.borrow_mut().get_mut(at) {
            work(&mut open.state);
            open.show((this.view)(&client, at, &open.state));
        }
    });
}

/// Starts the subscriptions anew, after one failed for good.
pub fn again<S, T>(area: &'static LocalKey<Area<S, T>>, at: &At)
where
    S: Default + 'static,
    T: JsValue + Clone + PartialEq + 'static,
{
    let Some(client) = live::client() else {
        return;
    };
    let old = area.with(|this| {
        let mut entries = this.entries.borrow_mut();
        let open = entries.get_mut(at)?;
        let old = std::mem::replace(&mut open.sources, (this.open)(&client, at));
        open.state = S::default();
        open.show((this.view)(&client, at, &open.state));
        Some(old)
    });
    drop(old);
}

/// Reads `S` as it is, for a command that needs what the page knows.
pub fn with_state<S: Default + 'static, T: 'static, R>(
    area: &'static LocalKey<Area<S, T>>,
    at: &At,
    look: impl FnOnce(&S) -> R,
) -> R {
    area.with(|this| match this.entries.borrow().get(at) {
        Some(open) => look(&open.state),
        None => look(&S::default()),
    })
}
