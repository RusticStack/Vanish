//! Timestamps and calendar days.

use jiff::Timestamp;
use jiff::civil::{Date, DateTime};
use jiff::tz::TimeZone;

/// The instant a log or client wrote, in milliseconds. A date alone is UTC midnight and a
/// date with a time but no offset is local, as JavaScript reads them.
pub(crate) fn parse_ms(value: &str) -> Option<i64> {
    if let Ok(at) = value.parse::<Timestamp>() {
        return Some(at.as_millisecond());
    }
    let zone = if value.len() <= 10 {
        TimeZone::UTC
    } else {
        TimeZone::system()
    };
    let civil = if value.len() <= 10 {
        value
            .parse::<Date>()
            .ok()?
            .to_datetime(jiff::civil::Time::midnight())
    } else {
        value.parse::<DateTime>().ok()?
    };
    Some(zone.to_timestamp(civil).ok()?.as_millisecond())
}

pub(crate) fn now_ms() -> i64 {
    Timestamp::now().as_millisecond()
}

/// `2026-08-01T09:00:00.000Z`.
pub(crate) fn iso(ms: i64) -> String {
    let at = Timestamp::from_millisecond(ms).unwrap_or(Timestamp::UNIX_EPOCH);
    format!("{at:.3}")
}

pub(crate) fn zone(name: &str) -> TimeZone {
    TimeZone::get(name).unwrap_or(TimeZone::UTC)
}

/// A calendar day as `yyyymmdd`, which orders as `yyyy-mm-dd` does.
pub(crate) fn day_of(zone: &TimeZone, ms: i64) -> Option<i32> {
    let date = zone
        .to_datetime(Timestamp::from_millisecond(ms).ok()?)
        .date();
    Some(i32::from(date.year()) * 10_000 + i32::from(date.month()) * 100 + i32::from(date.day()))
}

/// The number of a `YYYY-MM-DD` text whose shape the contract already checked.
pub(crate) fn day_number(day: &str) -> i32 {
    day.bytes()
        .filter(u8::is_ascii_digit)
        .fold(0, |number, digit| number * 10 + i32::from(digit - b'0'))
}

pub(crate) fn day_text(day: i32) -> String {
    format!(
        "{:04}-{:02}-{:02}",
        day / 10_000,
        day / 100 % 100,
        day % 100
    )
}
