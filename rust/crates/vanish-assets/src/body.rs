//! Request and response bodies, a piece at a time between the network and a blocking disk call.

use std::fmt::Display;
use std::fs::File;
use std::io::{self, Read};
use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::Duration;

use bytes::{Buf as _, Bytes};
use http_body_util::BodyExt as _;
use hyper::body::{Body, Frame, SizeHint};
use tokio::runtime::Handle;
use tokio::task::JoinHandle;
use tokio::time::{Instant, timeout_at};

const PIECE: usize = 128 * 1024;

enum State {
    Idle(io::Take<File>),
    Reading(JoinHandle<io::Result<(Bytes, io::Take<File>)>>),
    Done,
}

/// Part of a file, and then `tail`. Each piece is read when the client has taken the last one.
pub struct FileBody {
    state: State,
    left: u64,
    tail: Bytes,
}

impl FileBody {
    /// The first `size` bytes of a file.
    #[must_use]
    pub fn of(file: File, size: u64) -> Self {
        Self::new(file.take(size), "")
    }

    pub(crate) fn new(file: io::Take<File>, tail: &'static str) -> Self {
        Self {
            left: file.limit(),
            state: State::Idle(file),
            tail: Bytes::from_static(tail.as_bytes()),
        }
    }
}

fn read_piece(mut file: io::Take<File>) -> io::Result<(Bytes, io::Take<File>)> {
    let size = usize::try_from(file.limit()).map_or(PIECE, |left| left.min(PIECE));
    let mut piece = vec![0; size];
    let read = file.read(&mut piece)?;
    piece.truncate(read);
    Ok((piece.into(), file))
}

impl Body for FileBody {
    type Data = Bytes;
    type Error = io::Error;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<io::Result<Frame<Bytes>>>> {
        loop {
            match std::mem::replace(&mut self.state, State::Done) {
                State::Idle(file) if self.left > 0 => {
                    self.state =
                        State::Reading(tokio::task::spawn_blocking(move || read_piece(file)));
                }
                State::Idle(_) => {}
                State::Reading(mut reading) => {
                    let Poll::Ready(read) = Pin::new(&mut reading).poll(cx) else {
                        self.state = State::Reading(reading);
                        return Poll::Pending;
                    };
                    let (piece, file) = match read.map_err(io::Error::other).flatten() {
                        Ok(read) => read,
                        Err(error) => return Poll::Ready(Some(Err(error))),
                    };
                    if piece.is_empty() {
                        // The file shrank after its length was promised.
                        return Poll::Ready(Some(Err(io::ErrorKind::UnexpectedEof.into())));
                    }
                    self.left = self.left.saturating_sub(piece.len() as u64);
                    self.state = State::Idle(file);
                    return Poll::Ready(Some(Ok(Frame::data(piece))));
                }
                State::Done if self.tail.has_remaining() => {
                    let tail = std::mem::take(&mut self.tail);
                    return Poll::Ready(Some(Ok(Frame::data(tail))));
                }
                State::Done => return Poll::Ready(None),
            }
        }
    }

    fn size_hint(&self) -> SizeHint {
        SizeHint::with_exact(self.left + self.tail.len() as u64)
    }
}

/// How long the client may take to send a body.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Patience {
    Whole(Duration),
    /// For a body too large to put a time on: only a pause this long ends it.
    Pause(Duration),
}

/// Reads a request body from a blocking thread. Nothing is taken from the network before the
/// first read.
pub(crate) struct BodyReader<B> {
    pub(crate) body: B,
    pub(crate) timed_out: bool,
    runtime: Handle,
    patience: Patience,
    deadline: Option<Instant>,
    piece: Bytes,
}

impl<B> BodyReader<B> {
    /// Must be called on the runtime.
    pub(crate) fn new(body: B, patience: Patience) -> Self {
        Self {
            body,
            timed_out: false,
            runtime: Handle::current(),
            patience,
            deadline: None,
            piece: Bytes::new(),
        }
    }
}

impl<B> Read for BodyReader<B>
where
    B: Body<Data = Bytes> + Unpin,
    B::Error: Display,
{
    fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
        while self.piece.is_empty() {
            let deadline = match self.patience {
                Patience::Whole(limit) => {
                    *self.deadline.get_or_insert_with(|| Instant::now() + limit)
                }
                Patience::Pause(limit) => Instant::now() + limit,
            };
            let body = &mut self.body;
            let frame = self
                .runtime
                .block_on(async { timeout_at(deadline, body.frame()).await });
            match frame {
                Err(_) => {
                    self.timed_out = true;
                    return Err(io::ErrorKind::TimedOut.into());
                }
                Ok(None) => return Ok(0),
                Ok(Some(Err(error))) => return Err(io::Error::other(error.to_string())),
                Ok(Some(Ok(frame))) => {
                    if let Ok(piece) = frame.into_data() {
                        self.piece = piece;
                    }
                }
            }
        }
        let length = into.len().min(self.piece.len());
        self.piece
            .split_to(length)
            .copy_to_slice(&mut into[..length]);
        Ok(length)
    }
}

/// Reads and drops what is left of a refused body, if that is little: a client still sending when
/// the connection closes may never see why it was refused.
pub(crate) async fn drain<B: Body<Data = Bytes> + Unpin>(body: &mut B) {
    const LIMIT: u64 = 1024 * 1024;
    const PATIENCE: Duration = Duration::from_secs(5);
    if body.size_hint().lower() > LIMIT {
        return;
    }
    let read = async {
        let mut total = 0_u64;
        while let Some(Ok(frame)) = body.frame().await {
            total += frame.data_ref().map_or(0, |data| data.len() as u64);
            if total > LIMIT {
                break;
            }
        }
    };
    let _ = timeout_at(Instant::now() + PATIENCE, read).await;
}
