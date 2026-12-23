//! A bounded cache whose concurrent readers of one key share one read.

use std::collections::HashMap;
use std::hash::Hash;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::time::Instant;

use crate::cache::lock;

struct Held<V> {
    fetched: Instant,
    expires: Instant,
    used: u64,
    value: V,
}

struct State<K, V> {
    clock: u64,
    values: HashMap<K, Held<V>>,
    flights: HashMap<K, Arc<tokio::sync::Mutex<()>>>,
}

/// Failures are not kept. A value stays readable through [`Cache::peek`] after it expires, until it
/// is evicted or forgotten.
pub struct Cache<K, V> {
    capacity: usize,
    state: Mutex<State<K, V>>,
}

impl<K: Clone + Eq + Hash, V: Clone> Cache<K, V> {
    pub fn new(capacity: usize) -> Self {
        Self {
            capacity,
            state: Mutex::new(State {
                clock: 0,
                values: HashMap::new(),
                flights: HashMap::new(),
            }),
        }
    }

    pub fn peek(&self, key: &K) -> Option<V> {
        lock(&self.state)
            .values
            .get(key)
            .map(|held| held.value.clone())
    }

    /// The held value and how long ago it was read.
    pub fn peek_age(&self, key: &K) -> Option<(V, Duration)> {
        lock(&self.state)
            .values
            .get(key)
            .map(|held| (held.value.clone(), held.fetched.elapsed()))
    }

    pub fn peek_fresh(&self, key: &K) -> Option<V> {
        self.fresh(key)
    }

    /// Drops the oldest values until their total weight fits `budget`.
    pub fn trim(&self, budget: usize, weigh: impl Fn(&V) -> usize) {
        let mut state = lock(&self.state);
        let mut total: usize = state.values.values().map(|held| weigh(&held.value)).sum();
        while total > budget {
            let Some(oldest) = state
                .values
                .iter()
                .min_by_key(|(_, held)| held.used)
                .map(|(key, _)| key.clone())
            else {
                return;
            };
            if let Some(held) = state.values.remove(&oldest) {
                total -= weigh(&held.value);
            }
        }
    }

    fn fresh(&self, key: &K) -> Option<V> {
        lock(&self.state)
            .values
            .get(key)
            .filter(|held| held.expires > Instant::now())
            .map(|held| held.value.clone())
    }

    /// The held value while it is fresh, otherwise what `load` reads, kept for `ttl` of it.
    pub async fn get<E>(
        &self,
        key: &K,
        ttl: impl FnOnce(&V) -> Duration,
        load: impl Future<Output = Result<V, E>>,
    ) -> Result<V, E> {
        if let Some(value) = self.fresh(key) {
            return Ok(value);
        }
        let flight = Arc::clone(lock(&self.state).flights.entry(key.clone()).or_default());
        let _turn = flight.lock().await;
        if let Some(value) = self.fresh(key) {
            return Ok(value);
        }
        let loaded = load.await;
        let mut state = lock(&self.state);
        // Forgotten while the read ran: what it saw may predate the change, so it is not kept.
        let current = state
            .flights
            .get(key)
            .is_some_and(|held| Arc::ptr_eq(held, &flight));
        if current && Arc::strong_count(&flight) <= 2 {
            state.flights.remove(key);
        }
        if let Ok(value) = &loaded
            && current
        {
            let ttl = ttl(value);
            self.insert(&mut state, key.clone(), value.clone(), ttl);
        }
        loaded
    }

    pub fn put(&self, key: K, value: V, ttl: Duration) {
        self.insert(&mut lock(&self.state), key, value, ttl);
    }

    fn insert(&self, state: &mut State<K, V>, key: K, value: V, ttl: Duration) {
        if state.values.len() >= self.capacity
            && !state.values.contains_key(&key)
            && let Some(oldest) = state
                .values
                .iter()
                .min_by_key(|(_, held)| held.used)
                .map(|(key, _)| key.clone())
        {
            state.values.remove(&oldest);
        }
        state.clock += 1;
        let used = state.clock;
        state.values.insert(
            key,
            Held {
                fetched: Instant::now(),
                expires: Instant::now() + ttl,
                used,
                value,
            },
        );
    }

    /// Drops every key `matches` accepts, including reads that are still running.
    pub fn forget(&self, matches: impl Fn(&K) -> bool) {
        let mut state = lock(&self.state);
        state.values.retain(|key, _| !matches(key));
        state.flights.retain(|key, _| !matches(key));
    }
}
