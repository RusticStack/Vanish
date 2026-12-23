//! A bounded cache with a lifetime per entry, where concurrent readers of one key share one load.

use std::collections::HashMap;
use std::future::Future;
use std::hash::Hash;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use tokio::time::Instant;

pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    // Every guarded value is replaced whole, so a panic elsewhere cannot leave it half written.
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A map that forgets the entry written longest ago once it is over its capacity.
#[derive(Debug)]
pub(crate) struct Bounded<K, V> {
    capacity: usize,
    sequence: u64,
    entries: HashMap<K, (u64, V)>,
}

impl<K: Hash + Eq + Clone, V> Bounded<K, V> {
    pub(crate) fn new(capacity: usize) -> Self {
        Self {
            capacity,
            sequence: 0,
            entries: HashMap::new(),
        }
    }

    pub(crate) fn get<Q>(&self, key: &Q) -> Option<&V>
    where
        K: std::borrow::Borrow<Q>,
        Q: Hash + Eq + ?Sized,
    {
        self.entries.get(key).map(|(_, value)| value)
    }

    pub(crate) fn each_mut(&mut self, mut change: impl FnMut(&mut V)) {
        self.entries
            .values_mut()
            .for_each(|(_, value)| change(value));
    }

    pub(crate) fn insert(&mut self, key: K, value: V) {
        self.sequence += 1;
        self.entries.insert(key, (self.sequence, value));
        if self.entries.len() > self.capacity {
            let oldest = self
                .entries
                .iter()
                .min_by_key(|(_, (sequence, _))| *sequence)
                .map(|(key, _)| key.clone());
            if let Some(oldest) = oldest {
                self.entries.remove(&oldest);
            }
        }
    }

    pub(crate) fn remove<Q>(&mut self, key: &Q) -> Option<V>
    where
        K: std::borrow::Borrow<Q>,
        Q: Hash + Eq + ?Sized,
    {
        self.entries.remove(key).map(|(_, value)| value)
    }
}

type Slot<V> = Arc<tokio::sync::Mutex<Option<(V, Instant)>>>;

#[derive(Debug)]
pub(crate) struct Cache<K, V> {
    slots: Mutex<Bounded<K, Slot<V>>>,
}

impl<K: Hash + Eq + Clone, V: Clone> Cache<K, V> {
    pub(crate) fn new(capacity: usize) -> Self {
        Self {
            slots: Mutex::new(Bounded::new(capacity)),
        }
    }

    fn slot(&self, key: &K) -> Slot<V> {
        let mut slots = lock(&self.slots);
        if let Some(slot) = slots.get(key) {
            return Arc::clone(slot);
        }
        let slot = Slot::<V>::default();
        slots.insert(key.clone(), Arc::clone(&slot));
        slot
    }

    /// The cached value, or what `load` answers, kept for `lifetime(value)`. A failed load is
    /// not kept.
    pub(crate) async fn get_or_load<E>(
        &self,
        key: &K,
        lifetime: impl FnOnce(&V) -> Duration,
        load: impl Future<Output = Result<V, E>>,
    ) -> Result<V, E> {
        let slot = self.slot(key);
        let mut entry = slot.lock().await;
        if let Some((value, expires)) = entry.as_ref()
            && Instant::now() < *expires
        {
            return Ok(value.clone());
        }
        *entry = None;
        let value = load.await?;
        *entry = Some((value.clone(), Instant::now() + lifetime(&value)));
        Ok(value)
    }

    /// The value already loaded and still alive.
    pub(crate) fn peek(&self, key: &K) -> Option<V> {
        let slot = lock(&self.slots).get(key).cloned()?;
        let entry = slot.try_lock().ok()?;
        entry
            .as_ref()
            .filter(|(_, expires)| Instant::now() < *expires)
            .map(|(value, _)| value.clone())
    }

    pub(crate) fn set(&self, key: K, value: V, lifetime: Duration) {
        let slot: Slot<V> = Arc::new(tokio::sync::Mutex::new(Some((
            value,
            Instant::now() + lifetime,
        ))));
        lock(&self.slots).insert(key, slot);
    }

    /// A load under way still answers its own callers, and is not kept.
    pub(crate) fn invalidate(&self, key: &K) {
        lock(&self.slots).remove(key);
    }
}
