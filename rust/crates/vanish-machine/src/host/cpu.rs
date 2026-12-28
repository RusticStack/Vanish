//! How busy the processors are that this server may use. Blocking.

use std::time::{Duration, Instant};

/// Readings further apart than this say nothing about now.
const MAX_AGE: Duration = Duration::from_secs(30);

/// A control group that may use only part of the processors.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Limit {
    pub(super) group: String,
    pub(super) cores: f64,
    pub(super) used_micros: Option<u64>,
}

/// Processor time since the start of the system, in any unit.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Reading {
    pub(super) idle: u64,
    pub(super) total: u64,
    pub(super) count: u64,
    /// Processor ids on Linux or the ordered group sizes on Windows.
    pub(super) ids: Vec<u32>,
    pub(super) limits: Vec<Limit>,
    pub(super) at: Instant,
}

impl Reading {
    /// The processors that this server can keep busy at once.
    fn capacity(&self) -> f64 {
        self.limits
            .iter()
            .map(|limit| limit.cores)
            .fold(self.count as f64, f64::min)
    }

    pub(super) fn usable_count(&self) -> u64 {
        (self.capacity().floor() as u64).max(1)
    }
}

struct Idle {
    /// Of the whole computer, 0 to 1.
    host: f64,
    /// What each limit has left, in processors, with the limit.
    limits: Vec<(f64, f64)>,
}

fn idle(before: &Reading, after: &Reading) -> Option<Idle> {
    let elapsed = after.at.checked_duration_since(before.at)?;
    let total = after
        .total
        .checked_sub(before.total)
        .filter(|total| *total > 0)?;
    let idle = after.idle.checked_sub(before.idle)?;
    if elapsed > MAX_AGE
        || before.count != after.count
        || before.ids != after.ids
        || before.limits.len() != after.limits.len()
    {
        return None;
    }
    let left = |limit: &Limit| {
        let earlier = before
            .limits
            .iter()
            .find(|earlier| earlier.group == limit.group && earlier.cores == limit.cores)?;
        let used = limit.used_micros?.checked_sub(earlier.used_micros?)?;
        let cores = limit.cores.min(after.count as f64);
        let micros = elapsed.as_micros() as f64;
        (micros > 0.0).then(|| ((cores - used as f64 / micros).max(0.0), cores))
    };
    Some(Idle {
        host: (idle as f64 / total as f64).min(1.0),
        limits: after.limits.iter().map(left).collect::<Option<_>>()?,
    })
}

/// The smallest idle share among the computer and the groups that hold this server: a group at
/// its limit has nothing left however idle the computer is.
pub(super) fn idle_share(before: &Reading, after: &Reading) -> Option<f64> {
    let idle = idle(before, after)?;
    let shares = idle.limits.iter().map(|(left, cores)| left / cores);
    Some(shares.fold(idle.host, f64::min))
}

/// The used share of what this server could use, 0 to 1.
pub(super) fn utilization(before: &Reading, after: &Reading) -> Option<f64> {
    let idle = idle(before, after)?;
    let capacity = after.capacity();
    let host = after.count as f64 * idle.host;
    let left = idle
        .limits
        .iter()
        .map(|(left, _)| *left)
        .fold(host, f64::min);
    Some((1.0 - left / capacity).clamp(0.0, 1.0))
}

#[cfg(windows)]
pub(super) fn read() -> Option<Reading> {
    let (idle, total, ids) = crate::sys::cpu_times()?;
    Some(Reading {
        idle,
        total,
        count: ids.iter().copied().map(u64::from).sum(),
        ids,
        limits: Vec::new(),
        at: Instant::now(),
    })
}

#[cfg(unix)]
pub(super) use super::linux::cpu as read;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn different_sized_processor_groups_count_by_time_and_must_match() {
        let start = Instant::now();
        let before = Reading {
            idle: 0,
            total: 0,
            count: 96,
            ids: vec![64, 32],
            limits: Vec::new(),
            at: start,
        };
        // One fully busy group of 64, one idle group of 32.
        let mut after = Reading {
            idle: 32,
            total: 96,
            at: start + Duration::from_secs(1),
            ..before.clone()
        };
        assert_eq!(idle_share(&before, &after), Some(1.0 / 3.0));
        after.ids = vec![48, 48];
        assert_eq!(utilization(&before, &after), None);
    }

    #[test]
    fn a_group_at_its_limit_is_busy_on_an_idle_computer() {
        let start = Instant::now();
        let reading = |idle, total, used, seconds| Reading {
            idle,
            total,
            count: 16,
            ids: Vec::new(),
            limits: vec![Limit {
                group: "/vanish".to_owned(),
                cores: 2.0,
                used_micros: Some(used),
            }],
            at: start + Duration::from_secs(seconds),
        };
        let before = reading(0, 0, 0, 0);
        let after = reading(800, 1_000, 1_500_000, 1);
        assert_eq!(idle_share(&before, &after), Some(0.25));
        assert_eq!(utilization(&before, &after), Some(0.75));
        assert_eq!(after.usable_count(), 2);
        let mut missing = after.clone();
        missing.limits[0].used_micros = None;
        assert_eq!(idle_share(&before, &missing), None);
        assert_eq!(idle_share(&before, &reading(800, 1_000, 0, 31)), None);
        assert_eq!(idle_share(&after, &before), None);
    }
}
