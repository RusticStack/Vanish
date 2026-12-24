//! One device's screen as its viewer holds it.

use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use parking_lot::{Mutex, MutexGuard};
use tokio::sync::{Notify, watch};
use vanish_device_wire::{FromViewer, Size};

use super::input;
use crate::pictures::{Picture, Pool};
use crate::viewing::{Handle, Running};
use crate::{Client, ServerKey};

/// Input waiting for the connection. A connection that takes none for so long is as good as gone.
const WAITING_INPUT: usize = 1024;

/// How the screen is reached.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum ScreenLink {
    #[default]
    Connecting,
    Live,
    /// There is no such device any more, or devices are switched off.
    Gone(String),
    /// It shows nothing now, and why.
    Unavailable(String),
}

/// Everything about a shown screen but its picture.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ScreenState {
    pub link: ScreenLink,
    /// Why no pictures come for now; they come back by themselves.
    pub waiting: Option<String>,
    /// The first picture takes longer than usual.
    pub late: bool,
}

type Wake = Arc<dyn Fn() + Send + Sync>;

pub(super) struct Inner {
    pub state: ScreenState,
    pub picture: Option<Arc<Picture>>,
    pub outgoing: VecDeque<FromViewer>,
}

pub(super) struct Shared {
    pub server: ServerKey,
    pub device: String,
    pub pool: Arc<Pool>,
    /// The size of the view in pixels of the user's screen.
    pub size: watch::Sender<Option<Size>>,
    /// Input waits.
    pub out: Notify,
    inner: Mutex<Inner>,
    wake: Mutex<Option<Wake>>,
    /// The view was woken and has not looked yet.
    woken: AtomicBool,
}

/// The screen of a device. It costs nothing while it is not shown.
pub struct DeviceScreen {
    shared: Arc<Shared>,
    client: Handle,
    /// The connection, while the screen is shown.
    showing: Mutex<Option<Running>>,
}

impl Client {
    /// The screen of a device. Nothing is asked of the server until it is shown.
    #[must_use]
    pub fn device_screen(&self, server: ServerKey, device: String) -> DeviceScreen {
        DeviceScreen {
            shared: Arc::new(Shared {
                server,
                device,
                pool: Arc::default(),
                size: watch::Sender::new(None),
                out: Notify::new(),
                inner: Mutex::new(Inner {
                    state: ScreenState::default(),
                    picture: None,
                    outgoing: VecDeque::new(),
                }),
                wake: Mutex::new(None),
                woken: AtomicBool::new(false),
            }),
            client: Handle::new(self),
            showing: Mutex::new(None),
        }
    }
}

impl DeviceScreen {
    /// Follows the screen. The connection starts with the first [`DeviceScreen::resize`]. `wake`
    /// is called from another thread when there is something new, and then not again before
    /// [`DeviceScreen::take`].
    pub fn show(&self, wake: impl Fn() + Send + Sync + 'static) {
        *self.shared.wake.lock() = Some(Arc::new(wake));
        self.shared.woken.store(false, Ordering::Release);
        self.shared.lock().state = ScreenState::default();
        *self.showing.lock() = Some(self.client.follow(self.shared.clone()));
    }

    /// Stops following. The last picture stays.
    pub fn hide(&self) {
        *self.showing.lock() = None;
        *self.shared.wake.lock() = None;
        self.shared.disconnected();
    }

    /// The view has this size in points, on a screen with `scale` pixels a point.
    pub fn resize(&self, size: (f64, f64), scale: f64) {
        if size.0 < 1.0 || size.1 < 1.0 {
            return;
        }
        let size = Size {
            width: pixels(size.0 * scale),
            height: pixels(size.1 * scale),
        };
        let size = Some(size.limited());
        self.shared
            .size
            .send_if_modified(|held| std::mem::replace(held, size) != size);
    }

    /// Sends what the user did. False while the screen is not reached or not seen.
    pub fn send(&self, message: FromViewer) -> bool {
        {
            let mut inner = self.shared.lock();
            let sees = inner.state.link == ScreenLink::Live && inner.picture.is_some();
            if !sees || inner.outgoing.len() >= WAITING_INPUT {
                return false;
            }
            input::queue(&mut inner.outgoing, message);
        }
        self.shared.out.notify_one();
        true
    }

    /// The state now. The view is woken for what comes after.
    #[must_use]
    pub fn take(&self) -> ScreenState {
        self.shared.woken.store(false, Ordering::Release);
        self.shared.lock().state.clone()
    }

    /// The screen as it was drawn last.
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
    pub fn change(&self, change: impl FnOnce(&mut ScreenState)) {
        let changed = {
            let mut inner = self.lock();
            let before = inner.state.clone();
            change(&mut inner.state);
            inner.state != before
        };
        if changed {
            self.wake();
        }
    }

    pub fn disconnected(&self) {
        self.lock().outgoing.clear();
        self.change(|state| {
            state.waiting = None;
            if state.link == ScreenLink::Live {
                state.link = ScreenLink::Connecting;
            }
        });
    }
}
