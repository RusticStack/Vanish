//! What a subscription has yet to be told: the committed events it cares about, bounded while it is
//! busy sending.

use std::collections::VecDeque;
use std::future::Future;
use std::sync::Arc;

use tokio::sync::broadcast;
use vanish_rpc::{Disconnected, Json, Sink};

use crate::model::{Error, Publication};

/// What may wait for a subscriber that is not reading.
const MAX_PENDING_ITEMS: usize = 1000;
const MAX_PENDING_BYTES: usize = 8 * 1024 * 1024;

/// Where a stream's values go: the connection, or a test.
pub(crate) trait Outlet: Send {
    fn send(&mut self, values: &[Json]) -> impl Future<Output = Result<(), Disconnected>> + Send;
}

impl Outlet for Sink {
    fn send(&mut self, values: &[Json]) -> impl Future<Output = Result<(), Disconnected>> + Send {
        Sink::send(self, values)
    }
}

/// Why a stream ended early.
#[derive(Debug)]
pub(crate) enum Stop {
    /// The client is gone.
    Gone,
    /// The client fell too far behind and has to resubscribe.
    Behind,
    Failed(Error),
}

impl From<Error> for Stop {
    fn from(error: Error) -> Self {
        Self::Failed(error)
    }
}

impl From<vanish_db::rusqlite::Error> for Stop {
    fn from(error: vanish_db::rusqlite::Error) -> Self {
        Self::Failed(error.into())
    }
}

impl From<Disconnected> for Stop {
    fn from(_: Disconnected) -> Self {
        Self::Gone
    }
}

/// Committed events on their way to one subscriber. `pick` takes what it cares about from each
/// commit; the rest costs it nothing.
pub(crate) struct Feed<T, P> {
    commits: broadcast::Receiver<Arc<Publication>>,
    pick: P,
    pending: VecDeque<T>,
    /// Bytes that piled up while the subscriber was not reading.
    bytes: usize,
    cost: fn(&T) -> usize,
}

impl<T: Send, P: FnMut(&Publication, &mut VecDeque<T>) + Send> Feed<T, P> {
    /// Subscribe before reading what was already committed, so that nothing falls between.
    pub(crate) fn new(
        commits: broadcast::Receiver<Arc<Publication>>,
        cost: fn(&T) -> usize,
        pick: P,
    ) -> Self {
        Self {
            commits,
            pick,
            pending: VecDeque::new(),
            bytes: 0,
            cost,
        }
    }

    fn take_commit(&mut self, commit: &Publication) {
        (self.pick)(commit, &mut self.pending);
    }

    /// Waits until something is pending. Cancel safe.
    pub(crate) async fn ready(&mut self) -> Result<(), Stop> {
        while self.pending.is_empty() {
            match self.commits.recv().await {
                Ok(commit) => self.take_commit(&commit),
                Err(broadcast::error::RecvError::Lagged(_)) => return Err(Stop::Behind),
                Err(broadcast::error::RecvError::Closed) => return Err(Stop::Gone),
            }
        }
        Ok(())
    }

    pub(crate) fn drain(&mut self) -> std::collections::vec_deque::Drain<'_, T> {
        self.bytes = 0;
        self.pending.drain(..)
    }

    /// Sends `values`, taking commits meanwhile.
    pub(crate) async fn send<O: Outlet>(
        &mut self,
        out: &mut O,
        values: &[Json],
    ) -> Result<(), Stop> {
        if values.is_empty() {
            return Ok(());
        }
        let send = out.send(values);
        tokio::pin!(send);
        loop {
            tokio::select! {
                biased;
                sent = &mut send => return Ok(sent?),
                commit = self.commits.recv() => {
                    let commit = match commit {
                        Ok(commit) => commit,
                        Err(broadcast::error::RecvError::Lagged(_)) => return Err(Stop::Behind),
                        Err(broadcast::error::RecvError::Closed) => return Err(Stop::Gone),
                    };
                    let before = self.pending.len();
                    self.take_commit(&commit);
                    self.bytes += self.pending.iter().skip(before).map(self.cost).sum::<usize>();
                    if self.pending.len() > MAX_PENDING_ITEMS || self.bytes > MAX_PENDING_BYTES {
                        return Err(Stop::Behind);
                    }
                }
            }
        }
    }
}

/// One value as the JSON a stream sends.
pub(crate) fn json<T: serde::Serialize + ?Sized>(value: &T) -> Result<Json, Stop> {
    serde_json::value::to_raw_value(value).map_err(|error| {
        Stop::Failed(Error::StoredRecord {
            table: "stream",
            cause: error.to_string(),
        })
    })
}

/// JSON written by hand.
pub(crate) fn raw(text: String) -> Result<Json, Stop> {
    serde_json::value::RawValue::from_string(text).map_err(|error| {
        Stop::Failed(Error::StoredRecord {
            table: "stream",
            cause: error.to_string(),
        })
    })
}
