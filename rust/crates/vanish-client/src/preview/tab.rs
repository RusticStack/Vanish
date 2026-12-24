//! One tab as its viewer holds it.

use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use parking_lot::{Mutex, MutexGuard};
use tokio::sync::{Notify, watch};
use vanish_contracts::PreviewStreamHostSetup;
use vanish_preview_wire::stream::{
    ConsoleLine, Controller, Dialog, Found, FromServer, FromViewer, MouseAction, Note, NoteMarks,
    NoteTool, Place, Pointer, SelectMenu,
};

use crate::pictures::{Picture, Pool};
use crate::viewing::{Handle, Running};
use crate::{Client, Id, ServerKey};

/// Input waiting for the connection. A connection that takes none for so long is as good as gone.
const WAITING_INPUT: usize = 1024;
/// One-time messages a view has not taken.
const WAITING_EVENTS: usize = 64;

/// How the page is reached.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum Link {
    #[default]
    Connecting,
    Live,
    /// The tab was closed.
    Gone,
    /// The server has no browser now, and why.
    Unavailable(String),
    /// The server's computer lacks something, and the command that adds it.
    HostSetup(PreviewStreamHostSetup),
}

/// The page asks for files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chooser {
    pub id: String,
    pub multiple: bool,
    /// The kinds it wants, as the page's `accept` attribute has them.
    pub accept: String,
}

/// Everything about a shown tab but its picture and its address.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TabState {
    pub link: Link,
    /// The size of the page in CSS pixels.
    pub page: Option<(u32, u32)>,
    /// Who has the page; `None` until the server said it.
    pub controller: Option<Controller>,
    /// This viewer may take the page.
    pub can_operate: bool,
    pub dialog: Option<Dialog>,
    pub chooser: Option<Chooser>,
    pub menu: Option<SelectMenu>,
    /// The note about the page that is being written, and its tool.
    pub note: Option<(NoteTool, NoteMarks)>,
    /// What the search on the page found last.
    pub found: Option<Found>,
    /// The page is recorded for the user.
    pub recording: bool,
    /// The browser loaded the page and draws nothing.
    pub stalled: bool,
}

impl TabState {
    /// Whether mouse and keys reach the page.
    #[must_use]
    pub fn is_ours(&self) -> bool {
        self.can_operate && self.controller == Some(Controller::You)
    }
}

/// What happens once.
#[derive(Debug, Clone, PartialEq)]
pub enum TabEvent {
    /// An agent moves or clicks there.
    Pointed(Pointer),
    /// The page opened this other tab.
    Popup(String),
    /// The page downloaded a file; [`Client::save_browser_download`] brings it here.
    Downloaded {
        id: String,
        name: String,
        bytes: u64,
    },
    /// The user copied this text in the page.
    Copied(String),
    /// Whether the page takes text at a place that was asked about.
    TakesText { x: f64, y: f64, editable: bool },
    /// The user finished a note about the page.
    Noted(Box<Note>),
    /// What is where the user clicked with the right button.
    Place(Place),
    /// The picture of the page that was asked for, PNG or JPEG in base64.
    Shot(String),
    /// Why there is no picture or no video.
    Failed(String),
    /// New lines of the console.
    Logged(Vec<ConsoleLine>),
}

/// The view's size and the most pixels it can show.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Layout {
    /// In points; the page takes this size when it follows its viewer.
    pub size: (f64, f64),
    /// In pixels of the screen.
    pub cap: (u32, u32),
}

type Wake = Arc<dyn Fn() + Send + Sync>;

pub(super) struct Inner {
    pub state: TabState,
    pub events: VecDeque<TabEvent>,
    pub picture: Option<Arc<Picture>>,
    pub outgoing: VecDeque<FromViewer>,
    /// The view shows the console.
    pub console: bool,
    /// The last line of it that the view got.
    pub logged: u64,
}

pub(super) struct Shared {
    pub server: ServerKey,
    pub thread: Id,
    pub tab: String,
    pub pool: Arc<Pool>,
    pub layout: watch::Sender<Option<Layout>>,
    /// The page takes the size of the view.
    pub follow_size: AtomicBool,
    /// Input waits.
    pub out: Notify,
    inner: Mutex<Inner>,
    wake: Mutex<Option<Wake>>,
    /// The view was woken and has not looked yet.
    woken: AtomicBool,
}

/// A tab of the server's browser. It costs nothing while it is not shown.
pub struct BrowserTab {
    shared: Arc<Shared>,
    client: Handle,
    /// The connection, while the tab is shown.
    showing: Mutex<Option<Running>>,
}

impl Client {
    /// A tab of a chat's browser. Nothing is asked of the server until it is shown.
    #[must_use]
    pub fn browser_tab(&self, server: ServerKey, thread: Id, tab: String) -> BrowserTab {
        BrowserTab {
            shared: Arc::new(Shared::new(server, thread, tab)),
            client: Handle::new(self),
            showing: Mutex::new(None),
        }
    }
}

impl BrowserTab {
    #[must_use]
    pub fn server(&self) -> &ServerKey {
        &self.shared.server
    }

    #[must_use]
    pub fn thread(&self) -> &Id {
        &self.shared.thread
    }

    #[must_use]
    pub fn tab(&self) -> &str {
        &self.shared.tab
    }

    /// Follows the page. The connection starts with the first [`BrowserTab::resize`]. `wake` is
    /// called from another thread when there is something new, and then not again before
    /// [`BrowserTab::take`]. With `follow_size` the page takes the size of the view while the user
    /// has it and its size is not fixed.
    pub fn show(&self, follow_size: bool, wake: impl Fn() + Send + Sync + 'static) {
        self.shared
            .follow_size
            .store(follow_size, Ordering::Relaxed);
        *self.shared.wake.lock() = Some(Arc::new(wake));
        self.shared.woken.store(false, Ordering::Release);
        self.shared.lock().state.link = Link::Connecting;
        *self.showing.lock() = Some(self.client.follow(self.shared.clone()));
    }

    /// Stops following and gives the page back. The last picture stays.
    pub fn hide(&self) {
        *self.showing.lock() = None;
        *self.shared.wake.lock() = None;
        self.shared.disconnected();
    }

    #[must_use]
    pub fn is_shown(&self) -> bool {
        self.showing.lock().is_some()
    }

    /// The view has this size in points, on a screen with `scale` pixels a point.
    pub fn resize(&self, size: (f64, f64), scale: f64) {
        if size.0 < 1.0 || size.1 < 1.0 {
            return;
        }
        let layout = Some(Layout {
            size: (size.0.round(), size.1.round()),
            cap: (pixels(size.0 * scale), pixels(size.1 * scale)),
        });
        self.shared
            .layout
            .send_if_modified(|held| std::mem::replace(held, layout) != layout);
    }

    /// Sends input or a wish. False when the page is not this viewer's: then nothing is sent, but
    /// for the wish to take it.
    pub fn send(&self, message: FromViewer) -> bool {
        let sent = self.shared.lock().push(message);
        if sent {
            self.shared.out.notify_one();
        }
        sent
    }

    /// Follows the page's console, or no longer. Whoever follows it again gets what came meanwhile.
    pub fn follow_console(&self, on: bool) {
        self.shared.lock().console = on;
        self.shared.out.notify_one();
    }

    /// The user closed the dropdown or chose from it.
    pub fn close_menu(&self) {
        self.shared.lock().state.menu = None;
    }

    /// What changed since the last call; the state and the picture are read beside it.
    #[must_use]
    pub fn take(&self) -> Vec<TabEvent> {
        self.shared.woken.store(false, Ordering::Release);
        self.shared.lock().events.drain(..).collect()
    }

    #[must_use]
    pub fn state(&self) -> TabState {
        self.shared.lock().state.clone()
    }

    /// The page as it was drawn last.
    #[must_use]
    pub fn picture(&self) -> Option<Arc<Picture>> {
        self.shared.lock().picture.clone()
    }
}

#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn pixels(points: f64) -> u32 {
    points.round().clamp(1.0, 16_384.0) as u32
}

impl Shared {
    pub fn new(server: ServerKey, thread: Id, tab: String) -> Self {
        Self {
            server,
            thread,
            tab,
            pool: Arc::default(),
            layout: watch::Sender::new(None),
            follow_size: AtomicBool::new(true),
            out: Notify::new(),
            inner: Mutex::new(Inner {
                state: TabState::default(),
                events: VecDeque::new(),
                picture: None,
                outgoing: VecDeque::new(),
                console: false,
                logged: 0,
            }),
            wake: Mutex::new(None),
            woken: AtomicBool::new(false),
        }
    }

    pub fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock()
    }

    /// Tells the view that there is something new.
    pub fn wake(&self) {
        if self.woken.swap(true, Ordering::AcqRel) {
            return;
        }
        let wake = self.wake.lock().clone();
        if let Some(wake) = wake {
            wake();
        }
    }

    /// Changes the state, and wakes the view when that made a difference.
    pub fn change(&self, change: impl FnOnce(&mut Inner)) {
        let changed = {
            let mut inner = self.lock();
            let (before, events) = (inner.state.clone(), inner.events.len());
            change(&mut inner);
            inner.state != before || inner.events.len() != events
        };
        if changed {
            self.wake();
        }
    }

    /// Nothing of a connection outlives it: who had the page, its questions and waiting input.
    pub fn disconnected(&self) {
        self.change(|inner| {
            inner.outgoing.clear();
            let state = &mut inner.state;
            *state = TabState {
                link: std::mem::take(&mut state.link),
                page: state.page,
                stalled: state.stalled,
                ..TabState::default()
            };
            if state.link == Link::Live {
                state.link = Link::Connecting;
            }
        });
    }
}

impl Inner {
    /// Queues a message; see [`BrowserTab::send`]. Mouse moves and wheel turns that wait together
    /// become one.
    pub fn push(&mut self, message: FromViewer) -> bool {
        let allowed = match message {
            FromViewer::TakeControl | FromViewer::Shoot | FromViewer::Record { .. } => {
                self.state.can_operate
            }
            _ => self.state.is_ours(),
        };
        if !allowed || self.outgoing.len() >= WAITING_INPUT {
            return false;
        }
        match (self.outgoing.back_mut(), &message) {
            (
                Some(
                    last @ FromViewer::Mouse {
                        action: MouseAction::Move,
                        ..
                    },
                ),
                FromViewer::Mouse {
                    action: MouseAction::Move,
                    ..
                },
            ) => *last = message,
            (
                Some(FromViewer::Wheel {
                    x,
                    y,
                    delta_x,
                    delta_y,
                    modifiers,
                }),
                FromViewer::Wheel {
                    x: new_x,
                    y: new_y,
                    delta_x: more_x,
                    delta_y: more_y,
                    modifiers: held,
                },
            ) if modifiers == held => {
                (*x, *y) = (*new_x, *new_y);
                *delta_x += more_x;
                *delta_y += more_y;
            }
            _ => self.outgoing.push_back(message),
        }
        true
    }

    fn event(&mut self, event: TabEvent) {
        // A view that takes nothing has no use for old ones.
        if self.events.len() == WAITING_EVENTS {
            self.events.pop_front();
        }
        self.events.push_back(event);
    }

    /// Takes a message of the server. True when the page became this viewer's with it.
    pub fn receive(&mut self, message: FromServer) -> bool {
        let state = &mut self.state;
        match message {
            FromServer::Viewport { width, height } => state.page = Some((width, height)),
            FromServer::Control {
                can_operate,
                controller,
                dialog,
                ..
            } => {
                let was_ours = state.is_ours();
                state.can_operate = can_operate;
                state.controller = Some(controller);
                state.dialog = dialog;
                if !state.is_ours() {
                    state.menu = None;
                    state.note = None;
                    state.found = None;
                    self.outgoing.clear();
                }
                return !was_ours && self.state.is_ours();
            }
            FromServer::Pointer(pointer) => self.event(TabEvent::Pointed(pointer)),
            FromServer::Probe { x, y, editable } => {
                self.event(TabEvent::TakesText { x, y, editable });
            }
            FromServer::Clipboard { text } => self.event(TabEvent::Copied(text)),
            FromServer::Popup { tab_id } => self.event(TabEvent::Popup(tab_id)),
            FromServer::Download {
                id,
                file_name,
                size_bytes,
            } => self.event(TabEvent::Downloaded {
                id,
                name: file_name,
                bytes: size_bytes,
            }),
            FromServer::FileChooser {
                id,
                multiple,
                accept,
            } => {
                state.chooser = Some(Chooser {
                    id,
                    multiple,
                    accept,
                });
            }
            FromServer::FileChooserClosed { id } => {
                state.chooser.take_if(|chooser| chooser.id == id);
            }
            FromServer::SelectMenu(menu) => state.menu = Some(menu),
            FromServer::SelectMenuClosed { id } => {
                state.menu.take_if(|menu| menu.id == id);
            }
            FromServer::Note { tool, marks } => state.note = tool.map(|tool| (tool, marks)),
            FromServer::Noted(note) => self.event(TabEvent::Noted(note)),
            FromServer::Found(found) => state.found = Some(found).filter(|it| !it.query.is_empty()),
            FromServer::Recording { on } => state.recording = on,
            FromServer::Place(place) => self.event(TabEvent::Place(place)),
            FromServer::Shot { picture } => self.event(TabEvent::Shot(picture)),
            FromServer::Console { mut lines } => {
                lines.retain(|line| line.number > self.logged);
                let Some(last) = lines.last() else {
                    return false;
                };
                self.logged = last.number;
                // The view was woken for what waits.
                if let Some(TabEvent::Logged(waiting)) = self.events.back_mut() {
                    waiting.append(&mut lines);
                } else {
                    self.event(TabEvent::Logged(lines));
                }
            }
            FromServer::Failed { message } => self.event(TabEvent::Failed(message)),
            // These are the connection's business.
            FromServer::FrameCapSupported
            | FromServer::HostSetup { .. }
            | FromServer::Unavailable { .. }
            | FromServer::Unknown => {}
        }
        false
    }
}
