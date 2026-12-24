use std::time::{SystemTime, UNIX_EPOCH};

use vanish_contracts::DateTimeUtc;

/// Milliseconds since 1970.
pub(crate) fn now_ms() -> u64 {
    let since = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
}

pub(crate) fn date(ms: u64) -> DateTimeUtc {
    let ms = i64::try_from(ms).unwrap_or(i64::MAX);
    DateTimeUtc::from_epoch_millis(ms).unwrap_or_default()
}
