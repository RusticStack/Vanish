//! A small map with a capacity and, optionally, an age limit.

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use tokio::time::Instant;

/// Takes a lock; a panic elsewhere leaves plain data that stays usable.
pub fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[derive(Debug)]
struct Entry<V> {
    at: Instant,
    used: u64,
    value: V,
}

/// Drops the least recently written entry when full. Holds at most `capacity` entries.
#[derive(Debug)]
pub struct Bounded<V> {
    capacity: usize,
    age: Option<Duration>,
    clock: u64,
    entries: HashMap<String, Entry<V>>,
}

impl<V: Clone> Bounded<V> {
    pub fn new(capacity: usize, age: Option<Duration>) -> Self {
        Self {
            capacity,
            age,
            clock: 0,
            entries: HashMap::new(),
        }
    }

    pub fn get(&mut self, key: &str) -> Option<V> {
        self.entry(key).map(|(value, _)| value)
    }

    /// The value and how long ago it was written.
    pub fn entry(&mut self, key: &str) -> Option<(V, Duration)> {
        let entry = self.entries.get(key)?;
        let held = entry.at.elapsed();
        if self.age.is_some_and(|age| held >= age) {
            self.entries.remove(key);
            return None;
        }
        Some((entry.value.clone(), held))
    }

    pub fn put(&mut self, key: impl Into<String>, value: V) {
        let key = key.into();
        if self.entries.len() >= self.capacity
            && !self.entries.contains_key(&key)
            && let Some(oldest) = self
                .entries
                .iter()
                .min_by_key(|(_, entry)| entry.used)
                .map(|(key, _)| key.clone())
        {
            self.entries.remove(&oldest);
        }
        self.clock += 1;
        self.entries.insert(
            key,
            Entry {
                at: Instant::now(),
                used: self.clock,
                value,
            },
        );
    }

    pub fn remove(&mut self, key: &str) {
        self.entries.remove(key);
    }

    pub fn clear(&mut self) {
        self.entries.clear();
    }
}
