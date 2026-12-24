//! Waiting for a time of day.

use std::time::Duration;

use crate::model::Clock;

/// Timers stand still while the computer sleeps and do not notice when its clock is set.
const LONGEST: Duration = Duration::from_secs(5 * 60);

/// Waits for a time in epoch milliseconds, but not longer than [`LONGEST`], so the caller looks at
/// the clock again and waits once more if it is too early. Without a time it waits for ever.
pub(crate) async fn until(clock: &dyn Clock, at: Option<i64>) {
    let Some(at) = at else {
        return std::future::pending().await;
    };
    let left = at.saturating_sub(clock.now().epoch_millis()).max(1);
    tokio::time::sleep(Duration::from_millis(left.unsigned_abs()).min(LONGEST)).await;
}
