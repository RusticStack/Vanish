//! Who looks at a tab: the pictures and messages they are sent, and what they do in it.

mod console;
mod find;
mod input;
mod keep;
mod note;
mod outbox;
mod picture;
mod place;
mod select;
mod socket;

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde::Deserialize;
use serde_json::json;
use serde_json::value::RawValue;
use tokio::sync::Notify;
use tokio::time::Instant;
use vanish_preview_wire::stream::{FromServer, FromViewer, MAX_FRAME_HEIGHT, MAX_FRAME_WIDTH};

pub(crate) use picture::{Format, Still, capture, capture_encoded, encoded_size, shrink};
pub(crate) use socket::serve;

use crate::cdp::{CdpError, Events, Nothing};
use crate::control::ViewerId;
use crate::page::{OwnSession, PageError, Size};
use crate::tabs::{Needed, Tab};
use console::Console;
use input::Hands;
use outbox::{Outbox, Picture};

/// The browser gets its next picture acknowledged no sooner: at most thirty a second.
const ACK_INTERVAL: Duration = Duration::from_millis(33);
/// The browser may drop the last picture of a burst, so a still follows when it settles.
const SETTLE: Duration = Duration::from_millis(200);
/// This many pictures in this time are motion, which is sent smaller.
const MOTION_FRAMES: usize = 4;
const MOTION_TIME: Duration = Duration::from_millis(300);
const MOTION_SCALE: f64 = 0.5;
const MOTION_QUALITY: u32 = 50;
const STILL_TIMEOUT: Duration = Duration::from_secs(2);
/// When the browser is asked again for pictures it refused or did not take.
pub(crate) const AGAIN: Duration = Duration::from_millis(200);

/// Why a viewer's stream ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum End {
    /// The tab is closed.
    Gone,
    /// The tab has a new page: connect again.
    Reconnect,
}

/// How a viewer wants its pictures.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Look {
    pub(crate) max: Size,
    pub(crate) quality: u32,
    pub(crate) paused: bool,
    pub(crate) can_operate: bool,
}

pub(crate) struct Viewer {
    pub(crate) id: ViewerId,
    pub(crate) can_operate: bool,
    tab: Weak<Tab>,
    this: Weak<Self>,
    session: OwnSession,
    video: Mutex<Video>,
    outbox: Mutex<Outbox>,
    /// Something waits in the outbox.
    ready: Notify,
    hands: Mutex<Hands>,
    console: Mutex<Console>,
    /// The size it has room for, with a number that grows with every wish of any viewer.
    wanted: Mutex<Option<(u64, Size)>>,
}

struct Video {
    max: Size,
    quality: u32,
    paused: bool,
    closed: bool,
    /// The page draws while this viewer looks.
    needed: Option<Needed>,
    /// Pictures come so fast that they are sent smaller.
    motion: bool,
    may_have_dropped: bool,
    recent: VecDeque<Instant>,
    /// The viewer has no picture of what it should see now.
    owes: bool,
    /// Counts how often the pictures were started.
    casts: u64,
    /// Pictures the browser waits to hear about.
    waiting: u32,
    next_ack: Option<Instant>,
    /// Counts the live pictures.
    live: u64,
    /// Counts the pauses.
    stream: u64,
    last: Option<Arc<[u8]>>,
    settle_at: Option<Instant>,
    settling: bool,
    scrolled: Option<Instant>,
}

/// Listens to the pictures of a viewer's own session.
struct Cast(Weak<Viewer>);

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Frame<'a> {
    #[serde(borrow)]
    data: std::borrow::Cow<'a, str>,
    session_id: i64,
}

impl Events for Cast {
    fn event(&self, method: &str, params: &RawValue) {
        if method != "Page.screencastFrame" {
            return;
        }
        let Some(viewer) = self.0.upgrade() else {
            return;
        };
        match serde_json::from_str::<Frame<'_>>(params.get()) {
            Ok(frame) => viewer.painted(&frame),
            Err(error) => tracing::warn!(%error, "a picture of the preview browser is unreadable"),
        }
    }
}

/// A viewer at its tab. Leaves it when dropped.
pub(crate) struct Seat(pub(crate) Arc<Viewer>);

impl Drop for Seat {
    fn drop(&mut self) {
        self.0.leave();
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Viewer {
    pub(crate) async fn attach(tab: &Arc<Tab>, id: ViewerId, look: Look) -> Result<Seat, CdpError> {
        let session = tab.page.new_session().await?;
        let viewer = Arc::new_cyclic(|this| Self {
            id,
            can_operate: look.can_operate,
            tab: Arc::downgrade(tab),
            this: this.clone(),
            session,
            video: Mutex::new(Video {
                max: look.max,
                quality: look.quality.clamp(1, 100),
                paused: look.paused,
                closed: false,
                needed: (!look.paused).then(|| tab.painting.need()),
                motion: false,
                may_have_dropped: false,
                recent: VecDeque::new(),
                owes: false,
                casts: 0,
                waiting: 0,
                next_ack: None,
                live: 0,
                stream: 0,
                last: None,
                settle_at: None,
                settling: false,
                scrolled: None,
            }),
            outbox: Mutex::default(),
            ready: Notify::new(),
            hands: Mutex::default(),
            console: Mutex::default(),
            wanted: Mutex::new(None),
        });
        viewer.session.listen(Arc::new(Cast(viewer.this.clone())));
        let seat = Seat(Arc::clone(&viewer));
        let watching = {
            let mut state = tab.state();
            if state.closing {
                return Err(CdpError::Closed);
            }
            state.viewers.push(Arc::clone(&viewer));
            state.viewers.len()
        };
        tab.watched.send_replace(watching);
        if look.can_operate && tab.control.agent_id().is_none() {
            // Whoever else controls it keeps it.
            let _ = tab.control.take(id);
        }
        let size = tab.page.layout();
        viewer.push(FromServer::FrameCapSupported);
        viewer.push(FromServer::Viewport {
            width: size.width,
            height: size.height,
        });
        tab.tell_control();
        tab.tell_chooser();
        if tab.is_recorded() {
            viewer.push(FromServer::Recording { on: true });
        }
        if !look.paused {
            viewer.start(tab);
        }
        Ok(seat)
    }

    fn leave(&self) {
        {
            let mut video = lock(&self.video);
            video.closed = true;
            video.settle_at = None;
            video.needed = None;
        }
        self.session.post("Page.stopScreencast", Nothing {});
        let (Some(tab), Some(viewer)) = (self.tab.upgrade(), self.this.upgrade()) else {
            return;
        };
        let watching = {
            let mut state = tab.state();
            state.viewers.retain(|known| known.id != self.id);
            state.viewers.len()
        };
        tab.watched.send_replace(watching);
        let runtime = tab.runtime.clone();
        runtime.spawn(async move {
            // It may not control the tab, or the tab is closed.
            if let Ok(_turn) = tab.control.release(viewer.id, || tab.tell_control()).await {
                viewer.let_go().await;
            }
        });
    }

    pub(crate) fn push(&self, message: FromServer) {
        lock(&self.outbox).push(message);
        self.ready.notify_one();
    }

    pub(crate) fn end(&self, end: End) {
        lock(&self.video).closed = true;
        lock(&self.outbox).end(end);
        self.ready.notify_one();
    }

    pub(crate) fn is_paused(&self) -> bool {
        lock(&self.video).paused
    }

    pub(crate) fn wanted_size(&self) -> Option<(u64, Size)> {
        *lock(&self.wanted)
    }

    /// Tells the browser that a picture arrived, thirty times a second at most.
    fn acknowledge(&self, picture: Option<i64>) {
        let Some(picture) = picture else { return };
        let at = {
            let mut video = lock(&self.video);
            let at = video
                .next_ack
                .map_or_else(Instant::now, |at| at.max(Instant::now()));
            video.next_ack = Some(at + ACK_INTERVAL);
            at
        };
        let acknowledge = move |viewer: &Self| {
            let mut video = lock(&viewer.video);
            video.waiting = video.waiting.saturating_sub(1);
            drop(video);
            viewer
                .session
                .post("Page.screencastFrameAck", json!({ "sessionId": picture }));
        };
        if at <= Instant::now() {
            acknowledge(self);
            return;
        }
        let viewer = self.this.clone();
        if let Some(tab) = self.tab.upgrade() {
            tab.runtime.spawn(async move {
                tokio::time::sleep_until(at).await;
                if let Some(viewer) = viewer.upgrade() {
                    acknowledge(&viewer);
                }
            });
        }
    }

    /// Starts the pictures again with what is wanted now, and sees to it that they come.
    fn cast(&self, video: &mut Video, tab: &Tab) {
        if let Some(started) = self.start_cast(video, tab) {
            video.casts += 1;
            let casting = Self::casting(self.this.clone(), started, video.casts);
            tab.runtime.spawn(casting);
        }
    }

    /// The browser takes its commands in order.
    fn start_cast(
        &self,
        video: &Video,
        tab: &Tab,
    ) -> Option<crate::cdp::Answer<crate::cdp::Ignored>> {
        if video.closed || video.paused || tab.state().captures > 0 {
            return None;
        }
        let scale = if video.motion { MOTION_SCALE } else { 1.0 };
        let quality = if video.motion {
            video.quality.min(MOTION_QUALITY)
        } else {
            video.quality
        };
        let part = |length: u32| (f64::from(length) * scale).round().max(1.0);
        self.session.post("Page.stopScreencast", Nothing {});
        Some(self.session.call(
            "Page.startScreencast",
            json!({
                "format": "jpeg",
                "quality": quality,
                "maxWidth": part(video.max.width),
                "maxHeight": part(video.max.height),
            }),
        ))
    }

    /// The browser refuses pictures while one page takes the place of another, which lasts as long
    /// as the new page's process is busy, and then never sends any: so it is asked again. An idle
    /// page draws nothing for a new viewer, so it gets a still, unless a live picture was faster.
    async fn casting(
        viewer: Weak<Self>,
        mut started: crate::cdp::Answer<crate::cdp::Ignored>,
        cast: u64,
    ) {
        let mut wait = AGAIN;
        loop {
            let started_now = started.await;
            let Some(this) = viewer.upgrade() else { return };
            let owes = {
                let mut video = lock(&this.video);
                if video.casts != cast {
                    return;
                }
                video.owes |= started_now.is_err();
                video.owes
            };
            match started_now {
                Err(error) if error.is_closed() => return,
                Err(_) => {}
                Ok(_) if !owes => return,
                Ok(_) => match this.still(false).await {
                    // A page that hangs is not asked for ever more pictures at once.
                    Err(error) if error.may_retry() => wait = (wait * 2).min(STILL_TIMEOUT),
                    _ => return,
                },
            }
            drop(this);
            tokio::time::sleep(wait).await;
            let Some(this) = viewer.upgrade() else { return };
            let Some(tab) = this.tab.upgrade() else {
                return;
            };
            let video = lock(&this.video);
            if video.casts != cast {
                return;
            }
            match this.start_cast(&video, &tab) {
                Some(again) => started = again,
                None => return,
            }
        }
    }

    fn start(&self, tab: &Tab) {
        let mut video = lock(&self.video);
        video.owes = true;
        self.cast(&mut video, tab);
    }

    /// Stops the pictures while a snapshot is taken.
    pub(crate) fn hold(&self) {
        self.session.post("Page.stopScreencast", Nothing {});
    }

    pub(crate) fn go_on(&self) {
        if let Some(tab) = self.tab.upgrade() {
            self.cast(&mut lock(&self.video), &tab);
        }
    }

    fn painted(&self, frame: &Frame<'_>) {
        let Some(tab) = self.tab.upgrade() else {
            return;
        };
        let refuse = || {
            self.session.post(
                "Page.screencastFrameAck",
                json!({ "sessionId": frame.session_id }),
            );
        };
        let mut video = lock(&self.video);
        if video.closed || video.paused {
            drop(video);
            return refuse();
        }
        let Ok(data) = STANDARD.decode(frame.data.as_bytes()) else {
            drop(video);
            return refuse();
        };
        let now = Instant::now();
        if video.waiting > 0 {
            video.may_have_dropped = true;
        }
        video.waiting += 1;
        video.live += 1;
        video.owes = false;
        let duplicate = video.last.as_deref() == Some(data.as_slice());
        if duplicate {
            if !video.motion || video.settle_at.is_none() {
                self.settle_later(&mut video, &tab);
            }
            drop(video);
            self.acknowledge(Some(frame.session_id));
            return;
        }
        video.recent.push_back(now);
        while video
            .recent
            .front()
            .is_some_and(|at| now.duration_since(*at) > MOTION_TIME)
        {
            video.recent.pop_front();
        }
        let frames = video.recent.len();
        let scrolling = video
            .scrolled
            .is_some_and(|at| now.duration_since(at) <= SETTLE);
        if !video.motion && frames >= MOTION_FRAMES {
            video.motion = true;
            self.cast(&mut video, &tab);
        } else if video.motion && frames <= 2 && !scrolling {
            video.motion = false;
            // This picture is still a small one.
            video.may_have_dropped = true;
            video.recent.clear();
            self.cast(&mut video, &tab);
        }
        let data: Arc<[u8]> = data.into();
        video.last = Some(Arc::clone(&data));
        self.settle_later(&mut video, &tab);
        drop(video);
        let replaced = lock(&self.outbox).put(Picture {
            data,
            ack: Some(frame.session_id),
        });
        self.ready.notify_one();
        self.acknowledge(replaced);
    }

    fn settle_later(&self, video: &mut Video, tab: &Tab) {
        if video.closed || video.paused {
            return;
        }
        video.settle_at = Some(Instant::now() + SETTLE);
        if std::mem::replace(&mut video.settling, true) {
            return;
        }
        let viewer = self.this.clone();
        tab.runtime.spawn(async move {
            loop {
                let next = {
                    let Some(viewer) = viewer.upgrade() else {
                        return;
                    };
                    let mut video = lock(&viewer.video);
                    match video.settle_at {
                        Some(at) if at > Instant::now() => Some(at),
                        due => {
                            video.settle_at = None;
                            video.settling = false;
                            if due.is_none()
                                || video.closed
                                || video.paused
                                || !video.motion && !video.may_have_dropped
                            {
                                return;
                            }
                            video.may_have_dropped = false;
                            if video.motion {
                                video.motion = false;
                                video.recent.clear();
                                if let Some(tab) = viewer.tab.upgrade() {
                                    viewer.cast(&mut video, &tab);
                                }
                            }
                            None
                        }
                    }
                };
                match next {
                    Some(at) => tokio::time::sleep_until(at).await,
                    None => break,
                }
            }
            let Some(viewer) = viewer.upgrade() else {
                return;
            };
            if viewer
                .still(true)
                .await
                .is_err_and(|error| error.may_retry())
                && let Some(tab) = viewer.tab.upgrade()
            {
                viewer.start(&tab);
            }
        });
    }

    /// Sends a sharp picture of the page as it is now. A `crisp` one is taken again when the page
    /// changed meanwhile.
    async fn still(&self, crisp: bool) -> Result<(), PageError> {
        let Some(tab) = self.tab.upgrade() else {
            return Ok(());
        };
        let (requested, stream) = {
            let video = lock(&self.video);
            (video.live, video.stream)
        };
        loop {
            let turn = tab.capture.lock().await;
            let (captured, still) = {
                let video = lock(&self.video);
                if video.closed
                    || video.paused
                    || video.stream != stream
                    || (!crisp && video.live != requested)
                {
                    return Ok(());
                }
                let still = Still {
                    format: Format::Jpeg(video.quality),
                    max: tab.state().dialog.is_none().then_some(video.max),
                    timeout: STILL_TIMEOUT,
                };
                (video.live, still)
            };
            let data = capture(&tab.page, &self.session, still).await;
            drop(turn);
            let data = data?;
            let mut video = lock(&self.video);
            if video.closed || video.paused || video.stream != stream {
                return Ok(());
            }
            if video.live != captured {
                if !crisp {
                    return Ok(());
                }
                if video.settle_at.is_some() {
                    video.may_have_dropped = true;
                    return Ok(());
                }
                continue;
            }
            video.owes = false;
            if video.last.as_deref() == Some(data.as_slice()) {
                return Ok(());
            }
            let data: Arc<[u8]> = data.into();
            video.last = Some(Arc::clone(&data));
            drop(video);
            let replaced = lock(&self.outbox).put(Picture { data, ack: None });
            self.ready.notify_one();
            self.acknowledge(replaced);
            return Ok(());
        }
    }

    fn set_paused(&self, paused: bool) {
        let Some(tab) = self.tab.upgrade() else {
            return;
        };
        {
            let mut video = lock(&self.video);
            if video.closed || video.paused == paused {
                return;
            }
            video.paused = paused;
            video.needed = (!paused).then(|| tab.painting.need());
            video.stream += 1;
            video.last = None;
            if paused {
                video.settle_at = None;
                video.motion = false;
                video.may_have_dropped = false;
                video.recent.clear();
            }
        }
        if !paused {
            self.start(&tab);
            return;
        }
        self.session.post("Page.stopScreencast", Nothing {});
        let dropped = lock(&self.outbox).clear();
        self.acknowledge(dropped);
        if tab.control.controller() == Some(self.id)
            && let Some(viewer) = self.this.upgrade()
        {
            let runtime = tab.runtime.clone();
            runtime.spawn(async move {
                if let Ok(_turn) = tab.control.human(viewer.id).await {
                    viewer.let_go().await;
                }
            });
        }
    }

    // Clamped to sizes far below the limits.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    fn set_cap(&self, width: f64, height: f64) {
        let part = |length: f64, limit: u32| {
            (length.is_finite() && length > 0.0)
                .then(|| length.round().clamp(1.0, f64::from(limit)) as u32)
        };
        let (Some(width), Some(height)) =
            (part(width, MAX_FRAME_WIDTH), part(height, MAX_FRAME_HEIGHT))
        else {
            return;
        };
        let max = Size { width, height };
        {
            let mut video = lock(&self.video);
            if video.closed || video.max == max {
                return;
            }
            video.max = max;
            if video.paused {
                return;
            }
        }
        if let Some(tab) = self.tab.upgrade() {
            self.start(&tab);
        }
    }

    /// Takes a message of the viewer. It never waits: a dialog's answer or a change of the control
    /// must reach a tab whose page does not answer.
    pub(super) fn receive(&self, message: FromViewer) {
        match message {
            FromViewer::Ack => {
                let released = lock(&self.outbox).acked(Instant::now());
                self.ready.notify_one();
                self.acknowledge(released);
            }
            FromViewer::Pause => self.set_paused(true),
            FromViewer::Resume => self.set_paused(false),
            FromViewer::FrameCap {
                max_width,
                max_height,
            } => self.set_cap(max_width, max_height),
            FromViewer::Console { after } => self.follow_console(after),
            _ if !self.can_operate => {}
            message => self.act(message),
        }
    }
}

/// Numbers the marks of the agents' pointers, so that a late one is not drawn over a newer one.
pub(crate) fn next_mark() -> u64 {
    static MARKS: AtomicU64 = AtomicU64::new(0);
    MARKS.fetch_add(1, Ordering::Relaxed) + 1
}
