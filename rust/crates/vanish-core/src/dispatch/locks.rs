//! Locks by key, held only while a command runs: nothing stays in memory for an idle thread.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use tokio::sync::{Mutex as AsyncMutex, OwnedMutexGuard};

type Table = Arc<Mutex<HashMap<String, Arc<AsyncMutex<()>>>>>;

/// One lock per key, in the order callers ask for it.
#[derive(Debug, Clone, Default)]
pub(crate) struct KeyedLocks {
    table: Table,
}

/// A held lock. Dropping it releases the key.
#[derive(Debug)]
pub(crate) struct KeyedGuard {
    table: Table,
    key: String,
    guard: Option<OwnedMutexGuard<()>>,
}

impl KeyedLocks {
    pub async fn lock(&self, key: &str) -> KeyedGuard {
        let lock = Arc::clone(
            self.table
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .entry(key.to_owned())
                .or_default(),
        );
        // Made before the wait, so that a caller who gives up still lets the key go.
        let mut held = KeyedGuard {
            table: Arc::clone(&self.table),
            key: key.to_owned(),
            guard: None,
        };
        held.guard = Some(lock.lock_owned().await);
        held
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.table
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .len()
    }
}

impl Drop for KeyedGuard {
    fn drop(&mut self) {
        self.guard = None;
        let mut table = self.table.lock().unwrap_or_else(PoisonError::into_inner);
        if table
            .get(&self.key)
            .is_some_and(|lock| Arc::strong_count(lock) == 1)
        {
            table.remove(&self.key);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_key_is_forgotten_once_nobody_holds_or_waits_for_it() {
        let locks = KeyedLocks::default();
        let first = locks.lock("thread").await;
        let waiting = tokio::spawn({
            let locks = locks.clone();
            async move { drop(locks.lock("thread").await) }
        });
        // A caller that gives up while it waits must not leak the key either.
        let abandoned = tokio::time::timeout(std::time::Duration::ZERO, locks.lock("thread")).await;
        assert!(abandoned.is_err());
        drop(first);
        waiting.await.expect("the waiting caller gets the lock");
        assert_eq!(locks.len(), 0);
    }
}
