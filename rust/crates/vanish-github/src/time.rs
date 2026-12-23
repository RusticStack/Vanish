//! The few date formats GitHub and the wire use.

use jiff::Timestamp;

#[must_use]
pub fn now_ms() -> i64 {
    Timestamp::now().as_millisecond()
}

/// `2026-01-02T03:04:05.000Z`, as `Date.toISOString` writes it.
#[must_use]
pub fn iso(ms: i64) -> String {
    Timestamp::from_millisecond(ms)
        .map(|time| time.strftime("%Y-%m-%dT%H:%M:%S.%3fZ").to_string())
        .unwrap_or_default()
}

#[must_use]
pub fn parse_ms(text: &str) -> Option<i64> {
    text.trim()
        .parse::<Timestamp>()
        .ok()
        .map(Timestamp::as_millisecond)
}

/// An HTTP date (`Date`, `Retry-After`).
#[must_use]
pub fn parse_http_date(text: &str) -> Option<i64> {
    jiff::fmt::rfc2822::parse(text.trim())
        .ok()
        .map(|time| time.timestamp().as_millisecond())
        .or_else(|| parse_ms(text))
}

#[must_use]
pub fn retry_hint(retry_at: i64) -> String {
    let time = iso(retry_at);
    if time.is_empty() {
        "Retry later.".to_owned()
    } else {
        format!("Retry at {time}.")
    }
}
