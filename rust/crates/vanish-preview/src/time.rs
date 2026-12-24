//! Times as JavaScript writes them.

use std::time::{SystemTime, UNIX_EPOCH};

use vanish_contracts::DateTimeUtc;

pub(crate) fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| {
            i64::try_from(since.as_millis()).unwrap_or(i64::MAX)
        })
}

pub(crate) fn iso(ms: i64) -> String {
    let time = DateTimeUtc::from_epoch_millis(ms).unwrap_or_default();
    match serde_json::to_value(time) {
        Ok(serde_json::Value::String(text)) => text,
        _ => String::new(),
    }
}

pub(crate) fn iso_now() -> String {
    iso(now_ms())
}
