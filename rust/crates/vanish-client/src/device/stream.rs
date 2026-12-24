//! What goes over the connection of a shown screen, both ways.

use std::sync::Arc;
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncWrite};
use tokio::sync::watch;
use tokio::time::Instant;
use vanish_device_wire::{CLOSE_GONE, CLOSE_UNAVAILABLE, FromServer, FromViewer, Open, Size};
use vanish_rpc::ws::{Compression, Message, Reader, Writer};

use super::screen::{ScreenLink, Shared};
use crate::core::Core;
use crate::mode::Mode;
use crate::pictures::{Decoder, Picture};
use crate::viewing::{End, Viewed, at, open};
use crate::{ServerKey, ServerTarget};

/// Larger than any picture of the server.
const MAX_MESSAGE: usize = 32 * 1024 * 1024;
/// Moves and wheel turns within this time go out as one.
const INPUT_EVERY: Duration = Duration::from_millis(8);
/// Pictures of another size restart them, so they wait until the size stays.
const SIZE_SETTLES: Duration = Duration::from_millis(300);
/// A view that became only a little smaller keeps its pixels.
const SHRINKS: f64 = 0.85;
/// The first picture usually comes sooner; until then nothing is said.
const LATE: Duration = Duration::from_secs(2);

impl Viewed for Shared {
    fn server(&self) -> &ServerKey {
        &self.server
    }

    async fn sized(&self) -> bool {
        let mut size = self.size.subscribe();
        size.wait_for(Option::is_some).await.is_ok()
    }

    async fn connect(&self, core: &Core, target: &ServerTarget, failures: &mut u32) -> End {
        let Some(size) = *self.size.borrow() else {
            return End::Lost;
        };
        let paused = !core.mode.borrow().is_foreground();
        let wanted = Open {
            device_id: self.device.clone(),
            size,
            paused,
        };
        let socket = match open(target, &wanted.path()).await {
            Ok(socket) => socket,
            Err(end) => return end,
        };
        let (reader, writer) = socket.max_message_bytes(MAX_MESSAGE).split();
        self.change(|state| state.link = ScreenLink::Live);
        Viewer {
            shared: self,
            writer,
            paused,
            size,
            decoder: Decoder::new(self.pool.clone()),
            size_at: None,
            input_waits: false,
            input_at: Instant::now(),
            late_at: None,
            failures,
        }
        .run(reader, core.mode.subscribe())
        .await
    }

    fn disconnected(&self) {
        Self::disconnected(self);
    }

    fn removed(&self) {
        let told = "This server is not connected any more.";
        self.change(|state| state.link = ScreenLink::Gone(told.to_owned()));
    }

    fn refused(&self) {
        let told = "The server refused the connection to the device.";
        self.change(|state| state.link = ScreenLink::Unavailable(told.to_owned()));
    }
}

struct Viewer<'a, W> {
    shared: &'a Shared,
    writer: Writer<W>,
    /// The server sends no pictures: nobody sees them.
    paused: bool,
    /// The size the server was told.
    size: Size,
    decoder: Decoder,
    size_at: Option<Instant>,
    /// Input waits to go out, which it may from `input_at` on.
    input_waits: bool,
    input_at: Instant,
    /// Without a picture until then the user is told.
    late_at: Option<Instant>,
    /// Attempts since the last connection that worked.
    failures: &'a mut u32,
}

impl<W: AsyncWrite + Unpin> Viewer<'_, W> {
    async fn run<R: AsyncRead + Unpin>(
        mut self,
        mut reader: Reader<R>,
        mut mode: watch::Receiver<Mode>,
    ) -> End {
        let mut size = self.shared.size.subscribe();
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
                changed = size.changed() => {
                    if changed.is_err() {
                        return End::Lost;
                    }
                    size.borrow_and_update();
                    self.size_at = Some(Instant::now() + SIZE_SETTLES);
                    Ok(())
                }
                () = at(self.size_at) => {
                    self.size_at = None;
                    self.send_size().await
                }
                () = at(self.late_at) => {
                    self.late_at = None;
                    self.shared.change(|state| state.late = true);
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
        self.late_at = (!self.paused && !drawn).then(|| Instant::now() + LATE);
    }

    async fn send(&mut self, message: &FromViewer) -> std::io::Result<()> {
        let text = serde_json::to_string(message)?;
        self.writer.push_text(&text, Compression::Off)?;
        self.writer.flush().await
    }

    async fn send_input(&mut self) -> std::io::Result<()> {
        let waiting = std::mem::take(&mut self.shared.lock().outgoing);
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

    async fn send_size(&mut self) -> std::io::Result<()> {
        let Some(wanted) = *self.shared.size.borrow() else {
            return Ok(());
        };
        let keeps = |now: u32, wanted: u32| {
            wanted <= now && f64::from(wanted) > f64::from(now) * SHRINKS
        };
        if keeps(self.size.width, wanted.width) && keeps(self.size.height, wanted.height) {
            return Ok(());
        }
        self.size = wanted;
        self.send(&FromViewer::Size(wanted)).await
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
                if let Ok(FromServer::Waiting { message }) = serde_json::from_str(&text) {
                    self.shared.change(|state| state.waiting = Some(message));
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
                    CLOSE_GONE => ScreenLink::Gone(reason),
                    CLOSE_UNAVAILABLE => ScreenLink::Unavailable(reason),
                    _ => return Ok(Some(End::Lost)),
                };
                self.shared.change(|state| state.link = link);
                return Ok(Some(End::Over));
            }
        }
        Ok(None)
    }

    /// Shows a decoded picture, and only then asks for more: a slow computer sets the pace.
    async fn show(&mut self, picture: Option<Picture>) -> std::io::Result<()> {
        if let Some(picture) = picture {
            self.late_at = None;
            let old = {
                let mut inner = self.shared.lock();
                inner.state.late = false;
                inner.state.waiting = None;
                inner.picture.replace(Arc::new(picture))
            };
            drop(old);
            self.shared.wake();
        }
        self.send(&FromViewer::Ack).await
    }
}
