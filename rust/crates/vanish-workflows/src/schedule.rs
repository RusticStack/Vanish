//! When a schedule is next due, by the rules of `scheduledTasks/Schedule.ts`. Times of day are
//! on the server's clock: a time that does not exist on the day clocks jump forward runs that much
//! later, and a time that happens twice runs once, the first time.

use jiff::{Span, Timestamp, ZonedDateTime, civil};
use vanish_contracts as wire;

use crate::time;

const MIN_INTERVAL_MS: u64 = 60_000;
const MISSED_GRACE_MS: i64 = 10 * 60_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum When {
    Interval {
        every_ms: u64,
    },
    FixedTime {
        time_of_day: String,
        /// 0 is Sunday; empty is every day.
        weekdays: Vec<u64>,
    },
    Once {
        run_at: String,
    },
    Webhook,
}

impl From<&wire::ScheduledTaskSchedule> for When {
    fn from(schedule: &wire::ScheduledTaskSchedule) -> Self {
        use wire::ScheduledTaskSchedule as S;
        match schedule {
            S::Interval(s) => Self::Interval {
                every_ms: s.every_ms,
            },
            S::FixedTime(s) => Self::FixedTime {
                time_of_day: s.time_of_day.clone(),
                weekdays: s.weekdays.clone().unwrap_or_default(),
            },
            S::Once(s) => Self::Once {
                run_at: s.run_at.clone(),
            },
            S::Webhook(_) => Self::Webhook,
        }
    }
}

/// `H:MM` or `HH:MM` on a 24-hour clock.
pub fn parse_time_of_day(value: &str) -> Option<(i8, i8)> {
    let (hour, minute) = value.trim().split_once(':')?;
    let digits = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
    if !(1..=2).contains(&hour.len()) || minute.len() != 2 || !digits(hour) || !digits(minute) {
        return None;
    }
    let (hour, minute) = (hour.parse().ok()?, minute.parse().ok()?);
    (hour < 24 && minute < 60).then_some((hour, minute))
}

/// The next time after `from`. `interval_due` is the slot an interval was due at, which keeps
/// its cadence however late the server got to it.
pub fn next_run(
    when: &When,
    from: &ZonedDateTime,
    interval_due: Option<Timestamp>,
) -> Option<Timestamp> {
    let from_at = from.timestamp();
    match when {
        When::Webhook => None,
        When::Once { run_at } => time::parse(run_at).filter(|at| *at > from_at),
        When::Interval { every_ms } => {
            let interval = i64::try_from((*every_ms).max(MIN_INTERVAL_MS)).ok()?;
            let step = match interval_due {
                None => interval,
                Some(due) => {
                    let elapsed = time::millis(from_at) - time::millis(due);
                    if elapsed < 0 {
                        return Some(due);
                    }
                    interval - elapsed % interval
                }
            };
            Timestamp::from_millisecond(time::millis(from_at).checked_add(step)?).ok()
        }
        When::FixedTime {
            time_of_day,
            weekdays,
        } => {
            let (hour, minute) = parse_time_of_day(time_of_day)?;
            for offset in -1i64..=7 {
                let date = from.date().checked_add(Span::new().days(offset)).ok()?;
                let day = u64::try_from(date.weekday().to_sunday_zero_offset()).ok()?;
                if !weekdays.is_empty() && !weekdays.contains(&day) {
                    continue;
                }
                let wall = civil::DateTime::from_parts(date, civil::time(hour, minute, 0, 0));
                // "Compatible": forward over a gap, the first of a repeated hour.
                let candidate = wall
                    .to_zoned_datetime(from.time_zone().clone())
                    .ok()?
                    .timestamp();
                if candidate > from_at {
                    return Some(candidate);
                }
            }
            None
        }
    }
}

/// Whether a time of day was missed by too much to still run it.
pub fn is_missed(when: &When, due: Timestamp, now: Timestamp) -> bool {
    matches!(when, When::FixedTime { .. })
        && time::millis(now) - time::millis(due) > MISSED_GRACE_MS
}

/// The time of day that `now` is no more than the grace period past, if any. A server back after
/// missing one time can still be on time for a later one.
pub fn current_slot(when: &When, now: &ZonedDateTime) -> Option<Timestamp> {
    if !matches!(when, When::FixedTime { .. }) {
        return None;
    }
    let before = time::from_millis(time::millis(now.timestamp()) - MISSED_GRACE_MS - 1)
        .to_zoned_datetime(now.time_zone().clone());
    next_run(when, &before, None).filter(|slot| *slot <= now.timestamp())
}

fn days(weekdays: &[u64]) -> Vec<u64> {
    let mut unique = weekdays.to_vec();
    unique.sort_unstable();
    unique.dedup();
    if unique.len() == 7 {
        unique.clear();
    }
    unique
}

/// Whether two schedules fire at the same moments, however they were written.
pub fn same(a: &When, b: &When) -> bool {
    match (a, b) {
        (When::Interval { every_ms: a }, When::Interval { every_ms: b }) => {
            (*a).max(MIN_INTERVAL_MS) == (*b).max(MIN_INTERVAL_MS)
        }
        (When::Webhook, When::Webhook) => true,
        (When::Once { run_at: a }, When::Once { run_at: b }) => {
            time::parse(a).is_some() && time::parse(a) == time::parse(b)
        }
        (
            When::FixedTime {
                time_of_day: a,
                weekdays: a_days,
            },
            When::FixedTime {
                time_of_day: b,
                weekdays: b_days,
            },
        ) => {
            parse_time_of_day(a).is_some()
                && parse_time_of_day(a) == parse_time_of_day(b)
                && days(a_days) == days(b_days)
        }
        _ => false,
    }
}
