//! Quota reserves and rate-limit pauses, per host and account.
//!
//! Balances come from the headers of real answers only: a local debit would drift, since a 304
//! and a request that never reaches GitHub spend nothing.

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard, PoisonError};

const RESERVE_RATIO: f64 = 0.1;
const FALLBACK_COOLDOWN_MS: i64 = 30_000;
const MAX_FALLBACK_COOLDOWN_MS: i64 = 15 * 60_000;

#[derive(Debug, Clone, Copy)]
struct Window {
    remaining: u64,
    reset_at: i64,
}

#[derive(Debug, Clone, Copy)]
struct Pause {
    attempt: u32,
    generation: u64,
    retry_at: i64,
}

#[derive(Debug, Default)]
pub struct Limits {
    /// Low balances by `(scope, resource)`. GitHub can alternate between live reset windows.
    low: Mutex<HashMap<(String, String), Vec<Window>>>,
    pauses: Mutex<HashMap<String, Pause>>,
}

pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Limits {
    /// When the reserve of `resource` may be spent again, if it must not be spent now.
    pub fn reserved_until(
        &self,
        scope: &str,
        resource: &str,
        allow_reserve: bool,
        now: i64,
    ) -> Option<i64> {
        let low = lock(&self.low);
        let windows = low.get(&(scope.to_owned(), resource.to_owned()))?;
        windows
            .iter()
            .filter(|window| !(allow_reserve && window.remaining > 0))
            .map(|window| window.reset_at)
            .filter(|reset_at| *reset_at > now)
            .max()
    }

    /// Records a balance; returns the resource when a live window reports zero.
    pub fn observe(
        &self,
        scope: &str,
        headers: &HashMap<String, String>,
        now: i64,
    ) -> Option<String> {
        let number = |name: &str| headers.get(name)?.trim().parse::<u64>().ok();
        let resource = headers.get("x-ratelimit-resource")?.trim().to_owned();
        let limit = number("x-ratelimit-limit").filter(|limit| *limit > 0)?;
        let remaining = number("x-ratelimit-remaining")?;
        let reset_at = i64::try_from(number("x-ratelimit-reset")?)
            .ok()?
            .checked_mul(1_000)?;
        if resource.is_empty() || reset_at <= now {
            return None;
        }
        let is_low = (remaining as f64) < (limit as f64) * RESERVE_RATIO;
        let key = (scope.to_owned(), resource.clone());
        let mut low = lock(&self.low);
        if is_low || low.contains_key(&key) {
            let windows = low.entry(key.clone()).or_default();
            let same = windows.iter().find(|window| window.reset_at == reset_at);
            // A higher balance can be a delayed response. Only reset can lift a pause.
            if !same.is_some_and(|window| !is_low || window.remaining == 0) {
                windows.retain(|window| window.reset_at > now && window.reset_at != reset_at);
                if is_low {
                    windows.push(Window {
                        remaining,
                        reset_at,
                    });
                }
                if windows.is_empty() {
                    low.remove(&key);
                }
            }
        }
        (remaining == 0).then_some(resource)
    }

    /// A lease to report the outcome with, or when the pause ends.
    pub fn check(&self, scope: &str, allow_paused: bool, now: i64) -> Result<u64, i64> {
        match lock(&self.pauses).get(scope) {
            Some(pause) if pause.retry_at > now && !allow_paused => Err(pause.retry_at),
            pause => Ok(pause.map_or(0, |pause| pause.generation)),
        }
    }

    pub fn record_rate_limit(&self, scope: &str, lease: u64, retry_at: Option<i64>, now: i64) {
        let mut pauses = lock(&self.pauses);
        let previous = pauses.get(scope).copied();
        if let Some(previous) = previous
            && previous.generation > lease
        {
            // An answer to a request sent before the pause can only lengthen it.
            let later = retry_at.filter(|retry_at| *retry_at > previous.retry_at);
            if let Some(retry_at) = later
                && (previous.retry_at > now || retry_at > now)
            {
                pauses.insert(
                    scope.to_owned(),
                    Pause {
                        retry_at,
                        ..previous
                    },
                );
            }
            return;
        }
        let attempt = previous.map_or(0, |pause| pause.attempt) + 1;
        let proposed = retry_at.filter(|at| *at > now).unwrap_or_else(|| {
            let doubled = FALLBACK_COOLDOWN_MS << (attempt - 1).min(8);
            now + doubled.min(MAX_FALLBACK_COOLDOWN_MS)
        });
        let retry_at = previous
            .filter(|pause| pause.retry_at > now)
            .map_or(proposed, |pause| pause.retry_at.max(proposed));
        let generation = previous.map_or(0, |pause| pause.generation).max(lease) + 1;
        pauses.insert(
            scope.to_owned(),
            Pause {
                attempt,
                generation,
                retry_at,
            },
        );
    }

    pub fn record_success(&self, scope: &str, lease: u64, now: i64) {
        let mut pauses = lock(&self.pauses);
        if let Some(pause) = pauses.get_mut(scope)
            && pause.generation == lease
            && pause.retry_at <= now
        {
            pause.attempt = 0;
            pause.retry_at = 0;
        }
    }
}
