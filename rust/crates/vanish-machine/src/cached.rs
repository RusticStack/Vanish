//! A value that is expensive to find: read at once from the last lookup while a new one runs.

use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use tokio::sync::watch;
use tokio::time::Instant;

const LOOKUP_LIMIT: Duration = Duration::from_secs(30);

type Lookup<T> = dyn Fn() -> Pin<Box<dyn Future<Output = T> + Send>> + Send + Sync;

struct State<T> {
    value: Option<(T, Instant)>,
    /// Closes when the running lookup has ended.
    running: Option<watch::Receiver<()>>,
}

pub(crate) struct Cached<T> {
    state: Arc<Mutex<State<T>>>,
    lookup: Arc<Lookup<T>>,
    fresh_for: Duration,
}

impl<T> Clone for Cached<T> {
    fn clone(&self) -> Self {
        Self {
            state: self.state.clone(),
            lookup: self.lookup.clone(),
            fresh_for: self.fresh_for,
        }
    }
}

fn lock<T>(state: &Mutex<State<T>>) -> MutexGuard<'_, State<T>> {
    state.lock().unwrap_or_else(PoisonError::into_inner)
}

impl<T: Clone + Default + Send + 'static> Cached<T> {
    pub(crate) fn new<F>(
        fresh_for: Duration,
        lookup: impl Fn() -> F + Send + Sync + 'static,
    ) -> Self
    where
        F: Future<Output = T> + Send + 'static,
    {
        Self {
            state: Arc::new(Mutex::new(State {
                value: None,
                running: None,
            })),
            lookup: Arc::new(move || Box::pin(lookup())),
            fresh_for,
        }
    }

    /// The last value, however old, while an expired one is looked up again. The first call waits.
    pub(crate) async fn read(&self) -> T {
        self.get(false).await
    }

    /// Like `read`, but waits for the lookup that replaces an expired value.
    pub(crate) async fn settled(&self) -> T {
        self.get(true).await
    }

    async fn get(&self, settled: bool) -> T {
        let mut running = {
            let mut state = lock(&self.state);
            let known = state.value.clone();
            if let Some((value, at)) = &known
                && at.elapsed() < self.fresh_for
            {
                return value.clone();
            }
            let running = match &state.running {
                Some(running) => running.clone(),
                None => self.start(&mut state),
            };
            if let (Some((value, _)), false) = (known, settled) {
                return value;
            }
            running
        };
        while running.changed().await.is_ok() {}
        let state = lock(&self.state);
        state
            .value
            .as_ref()
            .map(|(value, _)| value.clone())
            .unwrap_or_default()
    }

    fn start(&self, state: &mut State<T>) -> watch::Receiver<()> {
        /// Releases the waiters also when the lookup panics or the runtime ends.
        struct Ended<T>(Arc<Mutex<State<T>>>, Option<watch::Sender<()>>);
        impl<T> Drop for Ended<T> {
            fn drop(&mut self) {
                lock(&self.0).running = None;
                self.1.take();
            }
        }
        let (sender, receiver) = watch::channel(());
        state.running = Some(receiver.clone());
        let ended = Ended(self.state.clone(), Some(sender));
        let lookup = (self.lookup)();
        tokio::spawn(async move {
            if let Ok(value) = tokio::time::timeout(LOOKUP_LIMIT, lookup).await {
                lock(&ended.0).value = Some((value, Instant::now()));
            }
        });
        receiver
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[tokio::test(start_paused = true)]
    async fn an_expired_value_is_served_while_one_lookup_replaces_it() {
        let count = Arc::new(AtomicUsize::new(0));
        let counted = count.clone();
        let cached = Cached::new(Duration::from_secs(60), move || {
            let count = counted.clone();
            async move {
                tokio::time::sleep(Duration::from_secs(1)).await;
                count.fetch_add(1, Ordering::Relaxed) + 1
            }
        });
        let first = tokio::join!(cached.read(), cached.read());
        assert_eq!(first, (1, 1));
        tokio::time::advance(Duration::from_secs(61)).await;
        assert_eq!((cached.read().await, cached.read().await), (1, 1));
        assert_eq!(cached.settled().await, 2);
        assert_eq!(count.load(Ordering::Relaxed), 2);
    }
}
