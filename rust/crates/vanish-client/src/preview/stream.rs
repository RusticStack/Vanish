//! What goes over the connection of a shown tab, both ways.

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncWrite};
use tokio::sync::watch;
use tokio::time::Instant;
use vanish_contracts::PreviewStreamHostSetup;
use vanish_preview_wire::stream::{
    CLOSE_GONE, CLOSE_HOST_SETUP, CLOSE_RECONNECT, CLOSE_UNAVAILABLE, FromServer, FromViewer, Open,
};
use vanish_rpc::ws::{Compression, Message, Reader, Writer};

use super::tab::{Layout, Link, Shared};
use crate::core::Core;
use crate::mode::Mode;
use crate::pictures::{Decoder, Picture};
use crate::viewing::{End, Viewed, at, open};
use crate::{ServerKey, ServerTarget};

const QUALITY: u32 = 70;
/// Larger than any picture of the server.
const MAX_MESSAGE: usize = 64 * 1024 * 1024;
/// Moves and wheel turns within this time go out as one.
const INPUT_EVERY: Duration = Duration::from_millis(8);
/// The page follows a view that is dragged larger at this pace.
const RESIZE_EVERY: Duration = Duration::from_millis(150);
/// More or fewer pixels restart the pictures, so they wait until the size stays.
const CAP_SETTLES: Duration = Duration::from_millis(300);
/// A view that became only a little smaller keeps its pixels.
const CAP_SHRINKS: f64 = 0.85;
/// A new viewer gets a picture within seconds; after this the browser does not draw.
const NO_PICTURE: Duration = Duration::from_secs(10);

impl Viewed for Shared {
    fn server(&self) -> &ServerKey {
        &self.server
    }

    async fn sized(&self) -> bool {
        let mut layout = self.layout.subscribe();
        layout.wait_for(Option::is_some).await.is_ok()
    }

    async fn connect(&self, core: &Core, target: &ServerTarget, failures: &mut u32) -> End {
        let Some(layout) = *self.layout.borrow() else {
            return End::Lost;
        };
        let paused = !core.mode.borrow().is_foreground();
        let wanted = Open {
            thread_id: self.thread.to_string(),
            tab_id: self.tab.clone(),
            max_width: layout.cap.0,
            max_height: layout.cap.1,
            quality: QUALITY,
            interactive: true,
            paused,
        };
        let socket = match open(target, &wanted.path()).await {
            Ok(socket) => socket,
            Err(end) => return end,
        };
        let (reader, writer) = socket.max_message_bytes(MAX_MESSAGE).split();
        self.change(|inner| inner.state.link = Link::Live);
        // Not in the expression below: the lock would be held as long as the connection lives.
        let console = self.lock().console;
        Viewer {
            shared: self,
            writer,
            paused,
            cap: layout.cap,
            size: None,
            caps: false,
            decoder: Decoder::new(self.pool.clone()),
            setup: None,
            unavailable: None,
            resize_at: None,
            cap_at: None,
            input_waits: console,
            input_at: Instant::now(),
            console: false,
            picture_by: None,
            failures,
        }
        .run(reader, core.mode.subscribe())
        .await
    }

    fn disconnected(&self) {
        Self::disconnected(self);
    }

    fn removed(&self) {
        self.change(|inner| inner.state.link = Link::Gone);
    }

    fn refused(&self) {
        let told = "The server refused the connection to its browser.";
        self.change(|inner| inner.state.link = Link::Unavailable(told.to_owned()));
    }
}

struct Viewer<'a, W> {
    shared: &'a Shared,
    writer: Writer<W>,
    /// The server sends no pictures: nobody sees them.
    paused: bool,
    /// The most pixels the server was told.
    cap: (u32, u32),
    /// The size of the view the page was told.
    size: Option<(f64, f64)>,
    /// The server takes another `cap` without a new connection.
    caps: bool,
    decoder: Decoder,
    setup: Option<PreviewStreamHostSetup>,
    unavailable: Option<String>,
    resize_at: Option<Instant>,
    cap_at: Option<Instant>,
    /// Input waits to go out, which it may from `input_at` on.
    input_waits: bool,
    input_at: Instant,
    /// The server was asked for the page's console.
    console: bool,
    /// Without a picture until then the browser does not draw.
    picture_by: Option<Instant>,
    /// Attempts since the last connection that worked.
    failures: &'a mut u32,
}

impl<W: AsyncWrite + Unpin> Viewer<'_, W> {
    async fn run<R: AsyncRead + Unpin>(
        mut self,
        mut reader: Reader<R>,
        mut mode: watch::Receiver<Mode>,
    ) -> End {
        let mut layout = self.shared.layout.subscribe();
        self.expect_picture();
        loop {
            let sent = tokio::select! {
                message = reader.next() => match message {
                    Ok(message) => match self.receive(message).await {
                        Ok(None) => Ok(()),
                        Ok(Some(end)) => return end,
                        Err(error) => Err(error),
                    },
                    Err(_) => return End::Lost,
                },
                () = self.shared.out.notified(), if !self.input_waits => {
                    self.input_waits = true;
                    Ok(())
                }
                () = tokio::time::sleep_until(self.input_at), if self.input_waits => {
                    self.send_input().await
                }
                picture = self.decoder.next() => self.show(picture).await,
                changed = mode.changed() => {
                    if changed.is_err() {
                        return End::Lost;
                    }
                    let paused = !mode.borrow_and_update().is_foreground();
                    self.pause(paused).await
                }
                changed = layout.changed() => {
                    if changed.is_err() {
                        return End::Lost;
                    }
                    layout.borrow_and_update();
                    let now = Instant::now();
                    self.resize_at.get_or_insert(now + RESIZE_EVERY);
                    self.cap_at = Some(now + CAP_SETTLES);
                    Ok(())
                }
                () = at(self.resize_at) => {
                    self.resize_at = None;
                    self.send_size().await
                }
                () = at(self.cap_at) => {
                    self.cap_at = None;
                    match self.send_cap().await {
                        Ok(true) => Ok(()),
                        Ok(false) => return End::Again,
                        Err(error) => Err(error),
                    }
                }
                () = at(self.picture_by) => {
                    self.picture_by = None;
                    self.shared.change(|inner| inner.state.stalled = true);
                    Ok(())
                }
            };
            if sent.is_err() {
                return End::Lost;
            }
        }
    }

    fn expect_picture(&mut self) {
        let drawn = self.shared.lock().picture.is_some();
        self.picture_by = (!self.paused && !drawn).then(|| Instant::now() + NO_PICTURE);
    }

    async fn send(&mut self, message: &FromViewer) -> std::io::Result<()> {
        let text = serde_json::to_string(message)?;
        self.writer.push_text(&text, Compression::Off)?;
        self.writer.flush().await
    }

    async fn send_input(&mut self) -> std::io::Result<()> {
        let (mut waiting, console, logged) = {
            let mut inner = self.shared.lock();
            let waiting = std::mem::take(&mut inner.outgoing);
            (waiting, inner.console, inner.logged)
        };
        if std::mem::replace(&mut self.console, console) != console {
            let after = console.then_some(logged);
            waiting.push_back(FromViewer::Console { after });
        }
        for message in &waiting {
            let text = serde_json::to_string(message)?;
            self.writer.push_text(&text, Compression::Off)?;
        }
        self.input_waits = false;
        self.input_at = Instant::now() + INPUT_EVERY;
        self.writer.flush().await
    }

    async fn pause(&mut self, paused: bool) -> std::io::Result<()> {
        if paused == self.paused {
            return Ok(());
        }
        self.paused = paused;
        self.expect_picture();
        self.send(if paused {
            &FromViewer::Pause
        } else {
            &FromViewer::Resume
        })
        .await
    }

    fn layout(&self) -> Option<Layout> {
        *self.shared.layout.borrow()
    }

    async fn send_size(&mut self) -> std::io::Result<()> {
        let Some(layout) = self.layout() else {
            return Ok(());
        };
        let follows = self.shared.follow_size.load(Ordering::Relaxed);
        if !follows || self.size == Some(layout.size) || !self.shared.lock().state.is_ours() {
            return Ok(());
        }
        self.size = Some(layout.size);
        let (width, height) = layout.size;
        self.send(&FromViewer::Resize { width, height }).await
    }

    /// False when the server needs a new connection for it.
    async fn send_cap(&mut self) -> std::io::Result<bool> {
        let Some(layout) = self.layout() else {
            return Ok(true);
        };
        let side = |now: u32, wanted: u32| {
            let keeps = wanted <= now && f64::from(wanted) > f64::from(now) * CAP_SHRINKS;
            if keeps { now } else { wanted }
        };
        let cap = (
            side(self.cap.0, layout.cap.0),
            side(self.cap.1, layout.cap.1),
        );
        if cap == self.cap {
            return Ok(true);
        }
        self.cap = cap;
        if !self.caps {
            return Ok(false);
        }
        let message = FromViewer::FrameCap {
            max_width: cap.0.into(),
            max_height: cap.1.into(),
        };
        self.send(&message).await?;
        Ok(true)
    }

    async fn receive(&mut self, message: Message) -> std::io::Result<Option<End>> {
        match message {
            Message::Binary(jpeg) if jpeg.is_empty() => self.send(&FromViewer::Ack).await?,
            Message::Binary(jpeg) => {
                *self.failures = 0;
                if self.decoder.take(jpeg) {
                    self.send(&FromViewer::Ack).await?;
                }
            }
            Message::Text(text) => {
                // What cannot be read is of a newer server, and this app does without it.
                if let Ok(message) = serde_json::from_str(&text) {
                    self.take(message).await?;
                }
            }
            Message::Ping(payload) => {
                self.writer.push_pong(&payload)?;
                self.writer.flush().await?;
            }
            Message::Pong => {}
            Message::Close(close) => {
                let (code, reason) = close.unwrap_or_default();
                let link = match code {
                    CLOSE_GONE => Link::Gone,
                    CLOSE_HOST_SETUP => match self.setup.take() {
                        Some(setup) => Link::HostSetup(setup),
                        None => Link::Unavailable(reason),
                    },
                    CLOSE_UNAVAILABLE => {
                        Link::Unavailable(self.unavailable.take().unwrap_or(reason))
                    }
                    CLOSE_RECONNECT => return Ok(Some(End::Again)),
                    _ => return Ok(Some(End::Lost)),
                };
                self.shared.change(|inner| inner.state.link = link);
                return Ok(Some(End::Over));
            }
        }
        Ok(None)
    }

    async fn take(&mut self, message: FromServer) -> std::io::Result<()> {
        match message {
            FromServer::FrameCapSupported => self.caps = true,
            FromServer::HostSetup { need, command } => {
                self.setup = Some(PreviewStreamHostSetup { need, command });
            }
            FromServer::Unavailable { message } => self.unavailable = Some(message),
            message => {
                *self.failures = 0;
                let mut ours = false;
                self.shared.change(|inner| ours = inner.receive(message));
                if ours {
                    // Whoever had the page before gave it the size of another view.
                    self.size = None;
                    self.send_size().await?;
                }
            }
        }
        Ok(())
    }

    /// Shows a decoded picture, and only then asks for more: a slow computer sets the pace.
    async fn show(&mut self, picture: Option<Picture>) -> std::io::Result<()> {
        if let Some(picture) = picture {
            self.picture_by = None;
            let old = {
                let mut inner = self.shared.lock();
                inner.state.stalled = false;
                inner.picture.replace(Arc::new(picture))
            };
            drop(old);
            self.shared.wake();
        }
        self.send(&FromViewer::Ack).await
    }
}
