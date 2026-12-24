//! How long to wait before the next connection attempt, as the original does.

use std::time::Duration;

const BASE_MILLIS: u64 = 1_000;
const MAX_MILLIS: u64 = 300_000;
const FIRST_LOSS_MILLIS: f64 = 250.0;

/// A number in [0, 1) that only spreads retries apart.
pub(crate) fn jitter() -> f64 {
    let mut bytes = [0_u8; 4];
    // Without randomness the middle of the range is as good a wait as any.
    if getrandom::fill(&mut bytes).is_err() {
        return 0.5;
    }
    f64::from(u32::from_le_bytes(bytes)) / (f64::from(u32::MAX) + 1.0)
}

/// Between half the doubled ceiling and the ceiling, for the `failures`th failure after the first.
pub(crate) fn retry_delay(failures: u32, random: f64) -> Duration {
    let ceiling = BASE_MILLIS
        .saturating_mul(1_u64 << failures.saturating_add(1).min(20))
        .min(MAX_MILLIS);
    let half = ceiling as f64 / 2.0;
    Duration::from_millis((half + half * random) as u64)
}

/// The first loss of a session that worked is retried almost at once.
pub(crate) fn first_loss_delay(random: f64) -> Duration {
    Duration::from_millis((FIRST_LOSS_MILLIS * (0.5 + random / 2.0)) as u64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_ladder_doubles_up_to_five_minutes() {
        assert_eq!(retry_delay(0, 0.0), Duration::from_secs(1));
        assert_eq!(retry_delay(0, 1.0), Duration::from_secs(2));
        assert_eq!(retry_delay(1, 1.0), Duration::from_secs(4));
        assert_eq!(retry_delay(7, 1.0), Duration::from_secs(256));
        assert_eq!(retry_delay(8, 1.0), Duration::from_secs(300));
        assert_eq!(retry_delay(1_000, 0.0), Duration::from_secs(150));
        assert_eq!(first_loss_delay(0.0), Duration::from_millis(125));
        assert_eq!(first_loss_delay(1.0), Duration::from_millis(250));
    }
}
