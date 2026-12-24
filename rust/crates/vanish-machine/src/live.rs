//! Readings that are taken only while somebody watches them.

use std::future::Future;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use tokio::sync::watch;
use tokio::task::AbortHandle;

pub(crate) type Publisher<T> = watch::Sender<Option<Arc<T>>>;

#[derive(Default)]
struct Watchers {
    count: usize,
    task: Option<AbortHandle>,
}

pub(crate) struct Live<T> {
    sender: Publisher<T>,
    watchers: Mutex<Watchers>,
}

/// A running watch. Dropping the last one of a kind ends the readings.
pub struct Watch<T> {
    receiver: watch::Receiver<Option<Arc<T>>>,
    live: Arc<Live<T>>,
}

impl<T: Send + Sync + 'static> Live<T> {
    pub(crate) fn new() -> Arc<Self> {
        Arc::new(Self {
            sender: watch::Sender::new(None),
            watchers: Mutex::default(),
        })
    }

    fn watchers(&self) -> MutexGuard<'_, Watchers> {
        self.watchers.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn is_watched(&self) -> bool {
        self.watchers().count > 0
    }

    /// The newest reading while somebody watches.
    pub(crate) fn latest(&self) -> Option<Arc<T>> {
        self.sender.borrow().clone()
    }

    /// Joins the readings, starting them with `run` for the first watcher.
    pub(crate) fn watch<F>(self: &Arc<Self>, run: impl FnOnce(Publisher<T>) -> F) -> Watch<T>
    where
        F: Future<Output = ()> + Send + 'static,
    {
        let mut receiver = self.sender.subscribe();
        let mut watchers = self.watchers();
        watchers.count += 1;
        if watchers.task.is_none() {
            watchers.task = Some(tokio::spawn(run(self.sender.clone())).abort_handle());
        } else if self.sender.borrow().is_some() {
            receiver.mark_changed();
        }
        drop(watchers);
        Watch {
            receiver,
            live: self.clone(),
        }
    }
}

impl<T> Watch<T> {
    /// The newest reading that this watch has not returned yet. Readings missed in between are
    /// skipped. `None` when there will be no more.
    pub async fn next(&mut self) -> Option<Arc<T>> {
        loop {
            self.receiver.changed().await.ok()?;
            if let Some(value) = self.receiver.borrow_and_update().clone() {
                return Some(value);
            }
        }
    }
}

impl<T> Drop for Watch<T> {
    fn drop(&mut self) {
        let mut watchers = self
            .live
            .watchers
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        watchers.count -= 1;
        if watchers.count == 0 {
            if let Some(task) = watchers.task.take() {
                task.abort();
            }
            self.live.sender.send_replace(None);
        }
    }
}
