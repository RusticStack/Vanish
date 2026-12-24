//! English durations and clock times.

use jiff::Timestamp;
use jiff::tz::TimeZone;

use crate::TimestampFormat;

/// `850ms`, `4.2s`, `2m 5s`, `1h 3m`.
#[must_use]
pub fn format_duration(millis: i64) -> String {
    if millis < 0 {
        return "0ms".to_owned();
    }
    if millis < 1_000 {
        return format!("{}ms", millis.max(1));
    }
    if millis < 10_000 {
        let tenths = (millis + 50) / 100;
        return if tenths % 10 == 0 {
            format!("{}s", tenths / 10)
        } else {
            format!("{}.{}s", tenths / 10, tenths % 10)
        };
    }
    let total = (millis + 500) / 1_000;
    if total < 60 {
        return format!("{total}s");
    }
    let (hours, minutes, seconds) = (total / 3600, total % 3600 / 60, total % 60);
    match (hours, minutes, seconds) {
        (0, m, s) => format!("{m}m {s}s"),
        (h, 0, 0) => format!("{h}h"),
        (h, 0, s) => format!("{h}h {s}s"),
        (h, m, s) => format!("{h}h {m}m {s}s"),
    }
}

pub(crate) fn clock(millis: i64, zone: &TimeZone, format: TimestampFormat) -> String {
    let Ok(timestamp) = Timestamp::from_millisecond(millis) else {
        return String::new();
    };
    let time = timestamp.to_zoned_datetime(zone.clone());
    let (hour, minute) = (time.hour(), time.minute());
    if format == TimestampFormat::TwentyFourHour {
        return format!("{hour:02}:{minute:02}");
    }
    let half = if hour < 12 { "AM" } else { "PM" };
    let hour = match hour % 12 {
        0 => 12,
        other => other,
    };
    // Intl separates the day period with a narrow no-break space.
    // The space is what the app's ICU (CLDR 48) puts there.
    format!("{hour}:{minute:02} {half}")
}

/// The time for today, `yesterday at` it, or the date before it.
pub(crate) fn day_aware(
    millis: i64,
    now_millis: i64,
    zone: &TimeZone,
    format: TimestampFormat,
) -> String {
    let (Ok(then), Ok(now)) = (
        Timestamp::from_millisecond(millis),
        Timestamp::from_millisecond(now_millis),
    ) else {
        return String::new();
    };
    let then = then.to_zoned_datetime(zone.clone()).date();
    let today = now.to_zoned_datetime(zone.clone()).date();
    let time = clock(millis, zone, format);
    if then >= today {
        return time;
    }
    if today.yesterday().is_ok_and(|yesterday| yesterday == then) {
        return format!("yesterday at {time}");
    }
    if then.year() == today.year() {
        format!("{}/{} {time}", then.month(), then.day())
    } else {
        format!("{}/{}/{} {time}", then.month(), then.day(), then.year())
    }
}

/// `3:42 PM, 23rd December 2026`.
pub(crate) fn clock_with_date(millis: i64, zone: &TimeZone, format: TimestampFormat) -> String {
    let Ok(timestamp) = Timestamp::from_millisecond(millis) else {
        return String::new();
    };
    let date = timestamp.to_zoned_datetime(zone.clone());
    let day = date.day();
    let suffix = match (day % 100, day % 10) {
        (11..=13, _) => "th",
        (_, 1) => "st",
        (_, 2) => "nd",
        (_, 3) => "rd",
        _ => "th",
    };
    let month = [
        "January",
        "February",
        "March",
        "April",
        "May",
        "June",
        "July",
        "August",
        "September",
        "October",
        "November",
        "December",
    ]
    .get(usize::try_from(date.month() - 1).unwrap_or_default())
    .copied()
    .unwrap_or_default();
    format!(
        "{}, {day}{suffix} {month} {}",
        clock(millis, zone, format),
        date.year()
    )
}
