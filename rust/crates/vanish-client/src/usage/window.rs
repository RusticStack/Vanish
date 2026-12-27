//! The stretch of time the page covers, and what its hours and days are called.

use jiff::civil::Date;
use jiff::tz::TimeZone;
use jiff::{Timestamp, ToSpan as _};
use vanish_contracts::check::Invalid;
use vanish_contracts::{UsageBucket, UsageDay, UsageResolution, UsageSummaryInput};

const MINUTE: i64 = 60_000;
const HOUR: i64 = 60 * MINUTE;
const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// How hours are written.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Clock {
    #[default]
    Twelve,
    TwentyFour,
}

/// Whole days up to today, or the last 24 hours by the hour.
#[derive(Debug, Clone, PartialEq)]
pub struct Window {
    zone: TimeZone,
    since: Date,
    until: Date,
    /// Where the 24 hours begin and end, in epoch milliseconds.
    hours: Option<(i64, i64)>,
}

/// An hour or a day of a window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Period {
    pub key: String,
    pub label: String,
    /// The name where nothing around it says which day it is.
    pub long: String,
}

/// An instant of a contract; none for text that is no time.
pub(crate) fn millis(at: &str) -> Option<i64> {
    Some(at.parse::<Timestamp>().ok()?.as_millisecond())
}

fn stamp(at: i64) -> Timestamp {
    Timestamp::from_millisecond(at).unwrap_or(Timestamp::UNIX_EPOCH)
}

fn iso(at: i64) -> String {
    format!("{:.3}", stamp(at))
}

fn day_name(day: Date) -> String {
    let month = usize::try_from(day.month() - 1).ok();
    let month = month.and_then(|month| MONTHS.get(month)).unwrap_or(&"");
    format!("{month} {}", day.day())
}

impl Window {
    /// The last `days` days with today; one day means the last 24 hours.
    #[must_use]
    pub fn last(days: u32, now: i64, zone: TimeZone) -> Self {
        let day = |at: i64| zone.to_datetime(stamp(at)).date();
        let (since, until, hours) = if days <= 1 {
            let until = now.div_euclid(MINUTE) * MINUTE;
            let since = until - 24 * HOUR;
            (day(since), day(until), Some((since, until)))
        } else {
            let until = day(now);
            let since = until.saturating_sub((i64::from(days) - 1).days());
            (since, until, None)
        };
        Self {
            zone,
            since,
            until,
            hours,
        }
    }

    /// The window as it is now, on this computer's clock.
    #[must_use]
    pub fn now(days: u32) -> Self {
        Self::last(days, Timestamp::now().as_millisecond(), TimeZone::system())
    }

    #[must_use]
    pub fn is_hourly(&self) -> bool {
        self.hours.is_some()
    }

    /// What asks a server for this window.
    ///
    /// # Errors
    ///
    /// When a day is no day of the contract, which takes a clock beyond the year 9999.
    pub fn input(&self) -> Result<UsageSummaryInput, Invalid> {
        Ok(UsageSummaryInput {
            since_day: UsageDay::new(self.since.to_string())?,
            until_day: UsageDay::new(self.until.to_string())?,
            time_zone: self.zone.iana_name().unwrap_or("UTC").to_owned(),
            resolution: Some(if self.is_hourly() {
                UsageResolution::Hour
            } else {
                UsageResolution::Day
            }),
            since_time: self.hours.map(|(since, _)| iso(since)),
            until_time: self.hours.map(|(_, until)| iso(until)),
            provisional: None,
            max_stale_ms: None,
            model_filter: None,
            if_revision: None,
            by_thread: Some(true),
        })
    }

    /// "Nov 25 to Dec 24", "Dec 23, 2 PM to Dec 24, 2 PM".
    #[must_use]
    pub fn label(&self, clock: Clock) -> String {
        match self.hours {
            Some((since, until)) => format!(
                "{} to {}",
                self.dated_hour(since, clock),
                self.dated_hour(until, clock)
            ),
            None => format!("{} to {}", day_name(self.since), day_name(self.until)),
        }
    }

    /// Every hour or day, oldest first.
    pub(crate) fn periods(&self, clock: Clock) -> Vec<Period> {
        if let Some((since, until)) = self.hours {
            let starts = (0..24).map(|hour| since + hour * HOUR);
            return starts
                .map(|at| Period {
                    key: iso(at),
                    label: self.hour(at, clock),
                    long: self.near_hour(at, until, clock),
                })
                .collect();
        }
        let days = self
            .since
            .series(1.day())
            .take_while(|day| *day <= self.until);
        days.map(|day| Period {
            key: day.to_string(),
            label: day_name(day),
            long: day_name(day),
        })
        .collect()
    }

    /// Which of the periods a bucket belongs to.
    pub(crate) fn period_of(&self, bucket: &UsageBucket) -> Option<usize> {
        let index = if let Some((since, _)) = self.hours {
            (millis(bucket.hour_start.as_deref()?)? - since).div_euclid(HOUR)
        } else {
            let day = bucket.day.as_str().parse::<Date>().ok()?;
            day.duration_since(self.since).as_hours() / 24
        };
        usize::try_from(index).ok()
    }

    fn day(&self, at: i64) -> Date {
        self.zone.to_datetime(stamp(at)).date()
    }

    fn plain_hour(&self, at: i64, clock: Clock) -> String {
        let hour = self.zone.to_datetime(stamp(at)).hour();
        match clock {
            Clock::Twelve => {
                let half = if hour < 12 { "AM" } else { "PM" };
                format!("{} {half}", (hour + 11) % 12 + 1)
            }
            Clock::TwentyFour => format!("{hour:02}:00"),
        }
    }

    /// The hour that comes twice when the clocks go back says which of the two it is.
    fn hour(&self, at: i64, clock: Clock) -> String {
        let wall = |at: i64| {
            let time = self.zone.to_datetime(stamp(at));
            (time.date(), time.hour())
        };
        let name = self.plain_hour(at, clock);
        if [at - HOUR, at + HOUR]
            .iter()
            .all(|other| wall(*other) != wall(at))
        {
            return name;
        }
        let offset = self.zone.to_offset_info(stamp(at));
        format!("{name} {}", offset.abbreviation())
    }

    fn dated_hour(&self, at: i64, clock: Clock) -> String {
        format!("{}, {}", day_name(self.day(at)), self.plain_hour(at, clock))
    }

    fn near_hour(&self, at: i64, now: i64, clock: Clock) -> String {
        match self.day(now).duration_since(self.day(at)).as_hours() / 24 {
            0 => format!("{} today", self.hour(at, clock)),
            1 => format!("{} yesterday", self.hour(at, clock)),
            _ => self.dated_hour(at, clock),
        }
    }
}
