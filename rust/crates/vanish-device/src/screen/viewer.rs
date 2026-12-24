//! One viewer of a screen, over its WebSocket.

use std::sync::Arc;
use std::sync::Mutex;
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncWrite};
use tokio::sync::{Notify, mpsc};
use tokio::time::Instant;
use vanish_contracts::DeviceErrorReason as Reason;
use vanish_device_wire::{CLOSE_GONE, CLOSE_UNAVAILABLE, FromServer, FromViewer, Open, Size};
use vanish_rpc::ws::{
    Compression, Message, PictureWindow, ReadError, Reader, WebSocket, Writer, close_code,
};

use super::{Screen, lock};
use crate::act::Act;
use crate::service::Devices;

/// Longer than any text a viewer pastes at once.
const MAX_MESSAGE: usize = 1024 * 1024;
/// A viewer that takes nothing for so long is gone.
const WRITE_TIMEOUT: Duration = Duration::from_secs(20);
/// A still screen sends nothing, so a viewer that vanished is found by asking.
const PING: Duration = Duration::from_secs(30);

/// A viewer counts until this is dropped.
pub(super) struct Seat {
    pub(super) screen: Arc<Screen>,
    number: u64,
}

impl Seat {
    pub(super) fn take(screen: Arc<Screen>, look: Option<Size>) -> Self {
        let mut number = 0;
        screen.change(|looks| {
            number = looks.next;
            looks.next += 1;
            looks.of.insert(number, look);
        });
        Self { screen, number }
    }

    fn look(&self, look: Option<Size>) {
        self.screen.change(|looks| {
            looks.of.insert(self.number, look);
        });
    }
}

impl Drop for Seat {
    fn drop(&mut self) {
        self.screen.change(|looks| {
            looks.of.remove(&self.number);
        });
    }
}

fn push<W: AsyncWrite + Unpin>(
    writer: &mut Writer<W>,
    message: &FromServer,
) -> std::io::Result<()> {
    let text = serde_json::to_string(message).map_err(std::io::Error::other)?;
    writer.push_text(&text, Compression::Off)
}

async fn flush<W: AsyncWrite + Unpin>(writer: &mut Writer<W>) -> std::io::Result<()> {
    tokio::time::timeout(WRITE_TIMEOUT, writer.flush())
        .await
        .map_err(|_| std::io::Error::from(std::io::ErrorKind::TimedOut))?
}

/// Serves one viewer until it leaves, the device is gone or `stopped` ends.
pub(crate) async fn serve<S: AsyncRead + AsyncWrite + Send>(
    devices: &Devices,
    open: Open,
    socket: WebSocket<S>,
    stopped: impl Future<Output = ()>,
) {
    let (mut reader, mut writer) = socket.max_message_bytes(MAX_MESSAGE).split();
    let ended = match devices.known(&open.device_id).await {
        Ok(()) => stream(devices, &open, &mut reader, &mut writer, stopped).await,
        Err(error) => {
            let gone = matches!(error.reason, Reason::Off | Reason::NotFound);
            let code = if gone { CLOSE_GONE } else { CLOSE_UNAVAILABLE };
            writer.push_close_reason(code, &error.message)
        }
    };
    if ended.is_ok() && flush(&mut writer).await.is_ok() {
        // The other side may have gone first.
        let _ = writer.shutdown().await;
    }
}

/// Buffers the frame that closes the socket, or fails when it is broken.
async fn stream<R: AsyncRead + Unpin, W: AsyncWrite + Unpin>(
    devices: &Devices,
    open: &Open,
    reader: &mut Reader<R>,
    writer: &mut Writer<W>,
    stopped: impl Future<Output = ()>,
) -> std::io::Result<()> {
    let screen = devices.screen(&open.device_id);
    let seat = Seat::take(Arc::clone(&screen), (!open.paused).then_some(open.size));
    let window = Mutex::new(PictureWindow::default());
    let acked = Notify::new();
    let (pongs, mut waiting) = mpsc::channel(4);
    let heard = Mutex::new(Instant::now());
    let read = async {
        let mut size = open.size;
        let mut paused = open.paused;
        loop {
            let message = reader.next().await;
            *lock(&heard) = Instant::now();
            match message {
                Ok(Message::Text(text)) => match serde_json::from_str(&text) {
                    Ok(FromViewer::Ack) => {
                        lock(&window).acked(Instant::now());
                        acked.notify_one();
                    }
                    Ok(
                        message @ (FromViewer::Pause | FromViewer::Resume | FromViewer::Size(_)),
                    ) => {
                        match message {
                            FromViewer::Size(new) => size = new.limited(),
                            other => paused = matches!(other, FromViewer::Pause),
                        }
                        seat.look((!paused).then_some(size));
                    }
                    Ok(message) => {
                        if let Some(act) = Act::of(message) {
                            screen.act(act);
                        }
                    }
                    // Of a newer app.
                    Err(error) => tracing::debug!(%error, "a viewer's message was not understood"),
                },
                // Nobody sends so many that some would have to wait.
                Ok(Message::Ping(payload)) => drop(pongs.try_send(payload)),
                Ok(Message::Binary(_) | Message::Pong) => {}
                Ok(Message::Close(_)) => return Some(close_code::NORMAL),
                Err(ReadError::Protocol { code, .. }) => return Some(code),
                Err(ReadError::Lost(_)) => return None,
            }
        }
    };
    let write = async {
        let mut ping = tokio::time::interval_at(Instant::now() + PING, PING);
        let mut pictures = screen.picture.subscribe();
        let mut statuses = screen.status.subscribe();
        // The last picture there was is better than none.
        let mut fresh = pictures.borrow().is_some();
        if statuses.borrow().is_some() {
            statuses.mark_changed();
        }
        loop {
            let can_send = lock(&window).can_send(Instant::now());
            if fresh && can_send {
                fresh = false;
                let picture = pictures.borrow_and_update().clone();
                if let Some(picture) = picture {
                    if lock(&window).sent(Instant::now()) {
                        writer.push_binary(&[])?;
                    }
                    writer.push_binary(&picture)?;
                    flush(writer).await?;
                }
                continue;
            }
            if can_send {
                screen.hungry.notify_one();
            }
            flush(writer).await?;
            tokio::select! {
                changed = pictures.changed() => {
                    if changed.is_err() {
                        return Ok(());
                    }
                    fresh = true;
                }
                changed = statuses.changed() => {
                    if changed.is_err() {
                        return Ok(());
                    }
                    let message = statuses.borrow_and_update().clone();
                    if let Some(message) = message {
                        push(writer, &FromServer::Waiting { message })?;
                    }
                }
                () = acked.notified() => {}
                Some(payload) = waiting.recv() => writer.push_pong(&payload)?,
                _ = ping.tick() => {
                    if lock(&heard).elapsed() > PING + WRITE_TIMEOUT {
                        return Err(std::io::ErrorKind::TimedOut.into());
                    }
                    writer.push_ping()?;
                }
            }
        }
    };
    let code = tokio::select! {
        written = write => return written,
        code = read => code,
        () = devices.lost(&open.device_id) => {
            return writer.push_close_reason(CLOSE_GONE, "The device is gone.");
        }
        () = stopped => Some(close_code::GOING_AWAY),
    };
    match code {
        Some(code) => writer.push_close(Some(code)),
        None => Err(std::io::ErrorKind::ConnectionReset.into()),
    }
}
