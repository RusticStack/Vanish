//! The time a request's head may take. hyper has one timer from "waiting for a request" to "head
//! read", which has to allow for an idle connection; this adds the shorter one that starts with
//! the head's first byte.

use std::io;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};
use std::task::{Context, Poll};
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::time::{Instant, Sleep};

const HEAD: u8 = 0;
const BUSY: u8 = 1;
const IDLE: u8 = 2;

/// Told by the request handler where the connection is.
#[derive(Debug, Default)]
pub(super) struct Phase(AtomicU8);

impl Phase {
    pub(super) fn request_read(&self) {
        self.0.store(BUSY, Ordering::Relaxed);
    }

    pub(super) fn request_answered(&self) {
        self.0.store(IDLE, Ordering::Relaxed);
    }
}

pub(super) struct Watched<T> {
    inner: T,
    phase: Arc<Phase>,
    limit: Duration,
    /// Set while a head is being read.
    deadline: Option<Pin<Box<Sleep>>>,
}

impl<T> Watched<T> {
    /// A new connection owes its first head at once.
    pub(super) fn new(inner: T, phase: Arc<Phase>, limit: Duration) -> Self {
        Self {
            inner,
            phase,
            limit,
            deadline: Some(Box::pin(tokio::time::sleep(limit))),
        }
    }
}

impl<T: AsyncRead + Unpin> AsyncRead for Watched<T> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buffer: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let before = buffer.filled().len();
        let read = Pin::new(&mut self.inner).poll_read(cx, buffer);
        let phase = self.phase.0.load(Ordering::Relaxed);
        if phase == BUSY {
            self.deadline = None;
            return read;
        }
        if phase == IDLE && buffer.filled().len() > before {
            self.phase.0.store(HEAD, Ordering::Relaxed);
            self.deadline = Some(Box::pin(tokio::time::sleep(self.limit)));
        }
        if let Some(deadline) = &mut self.deadline
            && (deadline.deadline() <= Instant::now() || deadline.as_mut().poll(cx).is_ready())
        {
            return Poll::Ready(Err(io::ErrorKind::TimedOut.into()));
        }
        read
    }
}

impl<T: AsyncWrite + Unpin> AsyncWrite for Watched<T> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        data: &[u8],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.inner).poll_write(cx, data)
    }

    fn poll_write_vectored(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        data: &[io::IoSlice<'_>],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.inner).poll_write_vectored(cx, data)
    }

    fn is_write_vectored(&self) -> bool {
        self.inner.is_write_vectored()
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_shutdown(cx)
    }
}
