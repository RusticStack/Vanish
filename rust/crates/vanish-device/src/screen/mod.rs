//! The screen of a device for everybody who looks at it: one source, started by the first viewer
//! and ended after the last. Of the pictures only the newest is kept, and none is made before a
//! viewer can take it.

mod picture;
mod source;
mod viewer;

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::Duration;

use tokio::sync::{Notify, mpsc, oneshot, watch};
use vanish_device_wire::Size;

use crate::act::Act;
use crate::service::Devices;

pub(crate) use picture::Raw;
pub(crate) use viewer::serve;

/// Another tab is looked at for a moment, or a window is moved.
const LINGER: Duration = Duration::from_secs(5);
/// After a source ended by itself.
const PAUSE: Duration = Duration::from_secs(2);
/// What somebody asks for who needs no picture.
const HARDLY: Size = Size {
    width: 240,
    height: 540,
};
const PERFORM_WITHIN: Duration = Duration::from_secs(20);
/// More than a hand does before the device answers.
const ACTS: usize = 256;

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// All screens somebody looks at.
#[derive(Default)]
pub(crate) struct Screens(Mutex<HashMap<String, Weak<Screen>>>);

impl Screens {
    /// The screen of a device; the first caller starts it.
    pub(crate) fn of(&self, devices: &Devices, device: &str) -> Arc<Screen> {
        let mut screens = lock(&self.0);
        if let Some(screen) = screens.get(device).and_then(Weak::upgrade) {
            return screen;
        }
        screens.retain(|_, screen| screen.strong_count() > 0);
        let (acts, taken) = mpsc::channel(ACTS);
        let screen = Arc::new(Screen {
            picture: watch::Sender::new(None),
            status: watch::Sender::new(None),
            wanted: watch::Sender::new(None),
            looks: Mutex::default(),
            hungry: Notify::new(),
            acts,
        });
        screens.insert(device.to_owned(), Arc::downgrade(&screen));
        tokio::spawn(run(
            devices.clone(),
            device.to_owned(),
            Arc::downgrade(&screen),
            screen.wanted.subscribe(),
            taken,
        ));
        screen
    }
}

pub(crate) struct Screen {
    picture: watch::Sender<Option<Arc<[u8]>>>,
    /// Why there are no pictures.
    status: watch::Sender<Option<String>>,
    /// The largest size a viewer has a use for; none while nobody looks.
    wanted: watch::Sender<Option<Size>>,
    looks: Mutex<Looks>,
    /// A viewer can take a picture.
    hungry: Notify,
    acts: mpsc::Sender<Order>,
}

pub(crate) enum Order {
    Act(Act),
    /// Everything before it is done.
    Tell(oneshot::Sender<()>),
}

#[derive(Default)]
struct Looks {
    next: u64,
    /// None while a viewer paused.
    of: HashMap<u64, Option<Size>>,
}

impl Screen {
    fn change(&self, change: impl FnOnce(&mut Looks)) {
        let mut looks = lock(&self.looks);
        change(&mut looks);
        let largest = looks
            .of
            .values()
            .flatten()
            .copied()
            .reduce(|a, b| Size {
                width: a.width.max(b.width),
                height: a.height.max(b.height),
            });
        self.wanted.send_if_modified(|wanted| {
            let changed = *wanted != largest;
            *wanted = largest;
            changed
        });
    }

    /// Hands on what a viewer did. A device that takes nothing loses it.
    fn act(&self, act: Act) {
        if self.acts.try_send(Order::Act(act)).is_err() {
            tracing::debug!("a device takes no input");
        }
    }

    /// Does this for somebody who sees no pictures. False when the device did not take it.
    pub(crate) async fn perform(self: Arc<Self>, acts: Vec<Act>) -> bool {
        let seat = viewer::Seat::take(self, Some(HARDLY));
        let (done, told) = oneshot::channel();
        for order in acts.into_iter().map(Order::Act).chain([Order::Tell(done)]) {
            if seat.screen.acts.send(order).await.is_err() {
                return false;
            }
        }
        tokio::time::timeout(PERFORM_WITHIN, told).await.is_ok_and(|told| told.is_ok())
    }

    fn say(&self, status: Option<String>) {
        self.status.send_if_modified(|said| {
            let changed = *said != status;
            *said = status;
            changed
        });
    }
}

/// Shows the device while somebody looks, until every viewer is gone.
async fn run(
    devices: Devices,
    device: String,
    screen: Weak<Screen>,
    mut wanted: watch::Receiver<Option<Size>>,
    mut acts: mpsc::Receiver<Order>,
) {
    loop {
        let size = tokio::select! {
            biased;
            size = wanted.wait_for(Option::is_some) => match size {
                Ok(size) => *size,
                Err(_) => return,
            },
            // Nobody looks: what was done before is old.
            _ = acts.recv() => continue,
        };
        let Some(size) = size else { continue };
        let ended = match devices.ready(&device).await {
            Ok(target) => {
                source::show(&devices, &target, &screen, size, &mut wanted, &mut acts).await
            }
            Err(error) => Err(error),
        };
        let Err(error) = ended else { continue };
        let Some(viewers) = screen.upgrade() else {
            return;
        };
        tracing::debug!(%device, error = error.message, details = error.details, "a screen ended");
        viewers.say(Some(error.message));
        drop(viewers);
        // The device may be gone for hours: its next change says when to look again.
        let mut states = devices.subscribe();
        states.mark_unchanged();
        let ready = devices.is_ready(&device);
        tokio::select! {
            () = tokio::time::sleep(PAUSE), if ready => {}
            changed = states.changed() => if changed.is_err() { return },
            gone = gone(&mut wanted) => if gone { return },
        }
    }
}

/// Ends when nobody looks any more; true when nobody is left at all.
async fn gone(wanted: &mut watch::Receiver<Option<Size>>) -> bool {
    wanted.wait_for(Option::is_none).await.is_err()
}
