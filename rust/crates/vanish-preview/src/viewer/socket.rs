//! A viewer's WebSocket.

use std::sync::Arc;
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncWrite};
use tokio::time::Instant;
use vanish_preview_wire::stream::{
    CLOSE_GONE, CLOSE_HOST_SETUP, CLOSE_RECONNECT, CLOSE_UNAVAILABLE, FromServer, Open,
};
use vanish_rpc::ws::{Compression, Message, ReadError, Reader, WebSocket, Writer, close_code};

use super::{End, Look, Seat, Viewer};
use crate::browsers::BrowserError;
use crate::page::Size;
use crate::tabs::Service;

/// Longer than any text a viewer may type at once.
const MAX_MESSAGE: usize = 1024 * 1024;
/// A viewer that takes nothing for so long is gone.
const WRITE_TIMEOUT: Duration = Duration::from_secs(20);
/// A still page sends nothing, so a viewer that vanished is found by asking.
const PING: Duration = Duration::from_secs(30);

/// Why a viewer gets no pictures.
pub(crate) enum Refused {
    /// There is no such tab.
    Gone,
    /// The browser cannot run, or not yet.
    Browser(BrowserError),
}

impl From<BrowserError> for Refused {
    fn from(error: BrowserError) -> Self {
        Self::Browser(error)
    }
}

/// The message that says why, and how the stream closes.
fn refusal(refused: &Refused) -> (Option<FromServer>, u16, String) {
    let error = match refused {
        Refused::Gone => return (None, CLOSE_GONE, "tab closed".to_owned()),
        Refused::Browser(error) => error,
    };
    let setup = match error {
        BrowserError::Host(problem) => problem.setup(),
        _ => None,
    };
    match setup {
        Some(setup) => {
            let reason = serde_json::to_string(&setup).unwrap_or_default();
            (
                Some(FromServer::HostSetup {
                    need: setup.need,
                    command: setup.command,
                }),
                CLOSE_HOST_SETUP,
                reason,
            )
        }
        None => {
            let message = error.to_string();
            (
                Some(FromServer::Unavailable {
                    message: message.clone(),
                }),
                CLOSE_UNAVAILABLE,
                message,
            )
        }
    }
}

fn push<W: AsyncWrite + Unpin>(
    writer: &mut Writer<W>,
    message: &FromServer,
) -> std::io::Result<()> {
    let text = serde_json::to_string(message).map_err(std::io::Error::other)?;
    writer.push_text(&text, Compression::Off)
}

/// Sends what is buffered to a viewer that takes it.
async fn flush<W: AsyncWrite + Unpin>(writer: &mut Writer<W>) -> std::io::Result<()> {
    tokio::time::timeout(WRITE_TIMEOUT, writer.flush())
        .await
        .map_err(|_| std::io::Error::from(std::io::ErrorKind::TimedOut))?
}

async fn attach(service: &Service, open: &Open, can_operate: bool) -> Result<Seat, Refused> {
    loop {
        let tab = service
            .find(&open.thread_id, &open.tab_id)
            .await?
            .ok_or(Refused::Gone)?;
        let look = Look {
            max: Size {
                width: open.max_width,
                height: open.max_height,
            },
            quality: open.quality,
            paused: open.paused,
            can_operate: can_operate && open.interactive,
        };
        match Viewer::attach(&tab, service.number(), look).await {
            Ok(seat) => return Ok(seat),
            // It crashed or closed meanwhile; the next look finds its new page, or none.
            Err(_) if tab.state().closing => {}
            Err(error) => return Err(Refused::Browser(error.into())),
        }
    }
}

/// Serves one viewer until it leaves, its tab closes or `stopped` ends.
pub(crate) async fn serve<S: AsyncRead + AsyncWrite + Send>(
    service: &Service,
    open: &Open,
    can_operate: bool,
    socket: WebSocket<S>,
    stopped: impl Future<Output = ()>,
) {
    let (mut reader, mut writer) = socket.max_message_bytes(MAX_MESSAGE).split();
    let ended = match attach(service, open, can_operate).await {
        Ok(seat) => stream(&seat.0, &mut reader, &mut writer, stopped).await,
        Err(refused) => {
            let (message, code, reason) = refusal(&refused);
            message
                .map_or(Ok(()), |message| push(&mut writer, &message))
                .and_then(|()| writer.push_close_reason(code, &reason))
        }
    };
    if ended.is_ok() && flush(&mut writer).await.is_ok() {
        // The other side may have gone first.
        let _ = writer.shutdown().await;
    }
}

/// Buffers the frame that closes the socket, or fails when it is broken.
async fn stream<R: AsyncRead + Unpin, W: AsyncWrite + Unpin>(
    viewer: &Arc<Viewer>,
    reader: &mut Reader<R>,
    writer: &mut Writer<W>,
    stopped: impl Future<Output = ()>,
) -> std::io::Result<()> {
    // The pictures wait for the viewer's answers, which must be read while a picture is written.
    let (pongs, mut waiting) = tokio::sync::mpsc::channel(4);
    let heard = std::sync::Mutex::new(Instant::now());
    let read = async {
        loop {
            let message = reader.next().await;
            *super::lock(&heard) = Instant::now();
            match message {
                Ok(Message::Text(text)) => match serde_json::from_str(&text) {
                    Ok(message) => viewer.receive(message),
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
        loop {
            let sending = super::lock(&viewer.outbox).take(Instant::now());
            for message in &sending.messages {
                push(writer, message)?;
            }
            if sending.probe {
                writer.push_binary(&[])?;
            }
            if let Some(picture) = &sending.picture {
                writer.push_binary(picture)?;
            }
            viewer.acknowledge(sending.release);
            match sending.end {
                Some(End::Gone) => {
                    return writer.push_close_reason(CLOSE_GONE, "tab closed");
                }
                Some(End::Reconnect) => {
                    return writer.push_close_reason(CLOSE_RECONNECT, "reconnect");
                }
                None => {}
            }
            flush(writer).await?;
            tokio::select! {
                () = viewer.ready.notified() => {}
                Some(payload) = waiting.recv() => writer.push_pong(&payload)?,
                _ = ping.tick() => {
                    if super::lock(&heard).elapsed() > PING + WRITE_TIMEOUT {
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
        () = stopped => Some(close_code::GOING_AWAY),
    };
    match code {
        Some(code) => writer.push_close(Some(code)),
        None => Err(std::io::ErrorKind::ConnectionReset.into()),
    }
}
