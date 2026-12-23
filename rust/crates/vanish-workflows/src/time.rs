//! Instants as the wire and the database write them, and the durations of workflow files.

use std::time::Duration;

use jiff::{Timestamp, ZonedDateTime, tz::TimeZone};

/// Where "now" and the server's time zone come from.
pub trait Clock: Send + Sync + 'static {
    fn now(&self) -> ZonedDateTime;
}

pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> ZonedDateTime {
        // Asked every time, so a changed Windows time zone is followed.
        Timestamp::now().to_zoned_datetime(TimeZone::system())
    }
}

/// `2026-01-02T03:04:05.678Z`, which also sorts as text.
pub fn iso(at: Timestamp) -> String {
    at.strftime("%Y-%m-%dT%H:%M:%S.%3fZ").to_string()
}

pub fn parse(text: &str) -> Option<Timestamp> {
    text.parse().ok()
}

pub fn millis(at: Timestamp) -> i64 {
    at.as_millisecond()
}

pub fn from_millis(millis: i64) -> Timestamp {
    Timestamp::from_millisecond(millis).unwrap_or(Timestamp::MAX)
}

/// `at` moved on by `by`, stopping at the last instant there is.
pub fn after(at: Timestamp, by: Duration) -> Timestamp {
    from_millis(millis(at).saturating_add(i64::try_from(by.as_millis()).unwrap_or(i64::MAX)))
}

const UNITS: [(&str, u64); 5] = [
    ("d", 86_400_000),
    ("h", 3_600_000),
    ("m", 60_000),
    ("s", 1_000),
    ("ms", 1),
];

/// `500ms`, `90s`, `5m`, `1h30m`, `2d`.
pub fn parse_duration(text: &str) -> Option<Duration> {
    let mut rest = text.trim();
    let mut total = 0u64;
    if rest.is_empty() {
        return None;
    }
    while !rest.is_empty() {
        let digits = rest.find(|c: char| !c.is_ascii_digit())?;
        let number: u64 = rest.get(..digits)?.parse().ok()?;
        rest = rest.get(digits..)?;
        let end = rest
            .find(|c: char| c.is_ascii_digit())
            .unwrap_or(rest.len());
        let unit = rest.get(..end)?.trim();
        let scale = UNITS.iter().find(|(name, _)| *name == unit)?.1;
        total = total.checked_add(number.checked_mul(scale)?)?;
        rest = rest.get(end..)?;
    }
    Some(Duration::from_millis(total))
}

/// `1h 30m`, as lists show an interval.
pub fn format_duration(duration: Duration) -> String {
    let mut left = u64::try_from(duration.as_millis()).unwrap_or(u64::MAX);
    let mut parts = Vec::new();
    for (name, scale) in UNITS {
        if left >= scale {
            parts.push(format!("{}{name}", left / scale));
            left %= scale;
        }
    }
    if parts.is_empty() {
        return "0".to_owned();
    }
    parts.join(" ")
}
