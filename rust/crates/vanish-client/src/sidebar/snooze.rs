//! The snooze menu, own wake times and the labels of both.
//!
//! Wall-clock times are worked out with one UTC offset, the present one. A wake on the far side of
//! a clock change is off by that change.

use crate::contracts::{DateTimeUtc, SnoozePresetDay as Day, SnoozePresetSetting as Setting};

use super::model::Millis;

const MINUTE: Millis = 60_000;
const DAY: Millis = 24 * 60 * MINUTE;

/// 9999-12-31T23:59:59Z: a wake that never comes. The thread sleeps until someone wakes it.
pub const INDEFINITE: Millis = 253_402_300_799_000;

/// How the person's system writes times.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Clock {
    #[default]
    TwelveHours,
    TwentyFourHours,
}

/// The person's wall clock.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Zone {
    /// Minutes to add to UTC.
    pub utc_offset: i32,
    pub clock: Clock,
}

/// One choice of the snooze menu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Preset {
    pub id: String,
    pub label: String,
    /// The wake time beside the label; empty for "Indefinitely".
    pub when: String,
    pub until: Millis,
}

impl Zone {
    fn offset(self) -> Millis {
        Millis::from(self.utc_offset) * MINUTE
    }

    /// The day on the wall clock, counted from 1970-01-01.
    fn day(self, at: Millis) -> i64 {
        (at + self.offset()).div_euclid(DAY)
    }

    fn at(self, day: i64, minutes: i64) -> Millis {
        day * DAY + minutes * MINUTE - self.offset()
    }

    /// The time of day as the person's system writes it.
    #[must_use]
    pub fn time_label(self, at: Millis) -> String {
        let minutes = (at + self.offset()).rem_euclid(DAY) / MINUTE;
        let (hour, minute) = (minutes / 60, minutes % 60);
        match self.clock {
            Clock::TwentyFourHours => format!("{hour:02}:{minute:02}"),
            Clock::TwelveHours => {
                let half = if hour < 12 { "AM" } else { "PM" };
                format!("{}:{minute:02} {half}", (hour + 11) % 12 + 1)
            }
        }
    }
}

const WEEKDAYS: [&str; 7] = [
    "Sunday",
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
];
const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// 0 is Sunday.
fn weekday(day: i64) -> i64 {
    (day + 4).rem_euclid(7)
}

fn weekday_name(day: i64) -> &'static str {
    usize::try_from(weekday(day)).map_or("", |index| WEEKDAYS[index])
}

/// Year, month from 1, and day of the month.
fn date(day: i64) -> Option<(i64, usize, u32)> {
    let text = DateTimeUtc::from_epoch_millis(day * DAY).ok()?.to_string();
    let mut parts = text.split('T').next()?.rsplitn(3, '-');
    let day = parts.next()?.parse().ok()?;
    let month = parts.next()?.parse().ok()?;
    Some((parts.next()?.parse().ok()?, month, day))
}

fn days_ahead(day: Day, today: i64) -> i64 {
    let wanted = match day {
        Day::Today => return 0,
        Day::Tomorrow => return 1,
        Day::Sunday => 0,
        Day::Monday => 1,
        Day::Tuesday => 2,
        Day::Wednesday => 3,
        Day::Thursday => 4,
        Day::Friday => 5,
        Day::Saturday => 6,
    };
    match (wanted - weekday(today)).rem_euclid(7) {
        0 => 7,
        ahead => ahead,
    }
}

/// "In 3 hours", "In 90 minutes": the largest unit that divides evenly.
fn duration_label(minutes: u64) -> String {
    let (count, unit) = if minutes.is_multiple_of(24 * 60) {
        (minutes / (24 * 60), "day")
    } else if minutes.is_multiple_of(60) {
        (minutes / 60, "hour")
    } else {
        (minutes, "minute")
    };
    let plural = if count == 1 { "" } else { "s" };
    format!("In {count} {unit}{plural}")
}

fn preset_id(setting: &Setting) -> String {
    match setting {
        Setting::After(after) => format!("after:{}", after.minutes),
        Setting::At(at) => format!("at:{}:{}", at.day, at.time),
    }
}

/// None for a time of today that has passed.
fn preset(setting: &Setting, now: Millis, zone: Zone) -> Option<Preset> {
    let today = zone.day(now);
    let (until, label, names_day) = match setting {
        Setting::After(after) => (
            now.saturating_add(Millis::try_from(after.minutes).ok()?.saturating_mul(MINUTE)),
            duration_label(after.minutes),
            false,
        ),
        Setting::At(at) => {
            let (hour, minute) = at.time.split_once(':')?;
            let (hour, minute): (i64, i64) = (hour.parse().ok()?, minute.parse().ok()?);
            let ahead = days_ahead(at.day, today);
            let until = zone.at(today + ahead, hour * 60 + minute);
            if until <= now {
                return None;
            }
            // Labels follow the real gap: a Monday choice on a Sunday reads "Tomorrow".
            let label = match (ahead, at.day) {
                (0, _) if hour < 12 => "This morning".to_owned(),
                (0, _) if hour < 17 => "This afternoon".to_owned(),
                (0, _) => "This evening".to_owned(),
                (1, _) => "Tomorrow".to_owned(),
                (_, Day::Monday) => "Next week".to_owned(),
                (7, _) => format!("Next {}", weekday_name(today)),
                _ => weekday_name(today + ahead).to_owned(),
            };
            (until, label, ahead <= 1 || at.day != Day::Monday)
        }
    };
    let time = zone.time_label(until);
    let day = zone.day(until);
    // Durations and "Next week" do not name the day. A week out the weekday alone would be
    // ambiguous.
    let when = if names_day || day == today {
        time
    } else if day < today + 7 {
        format!("{} {time}", weekday_name(day).get(..3)?)
    } else {
        let (year, month, date_of_month) = date(day)?;
        let month = MONTHS.get(month.checked_sub(1)?)?;
        if date(today).is_some_and(|(this_year, ..)| this_year == year) {
            format!("{month} {date_of_month} {time}")
        } else {
            format!("{month} {date_of_month}, {year} {time}")
        }
    };
    Some(Preset {
        id: preset_id(setting),
        label,
        when,
        until,
    })
}

/// The snooze menu from the server's `snooze_presets` setting: soonest first, one row per wake
/// minute, "Indefinitely" last.
#[must_use]
pub fn presets(now: Millis, zone: Zone, settings: &[Setting]) -> Vec<Preset> {
    let mut presets: Vec<Preset> = settings
        .iter()
        .filter_map(|setting| preset(setting, now, zone))
        .collect();
    let minute = |preset: &Preset| preset.until.div_euclid(MINUTE);
    presets.sort_by_key(minute);
    presets.dedup_by_key(|preset| minute(preset));
    presets.push(Preset {
        id: "indefinite".to_owned(),
        label: "Indefinitely".to_owned(),
        when: String::new(),
        until: INDEFINITE,
    });
    presets
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contracts::ServerSettingsFullWire;

    fn at(text: &str) -> Millis {
        DateTimeUtc::parse(text).unwrap().epoch_millis()
    }

    fn defaults() -> Vec<Setting> {
        ServerSettingsFullWire::default().snooze_presets
    }

    #[test]
    fn the_menu_names_what_is_ahead() {
        // A Wednesday, 14:20 two hours east of UTC.
        let now = at("2026-12-23T12:20:30Z");
        let zone = Zone {
            utc_offset: 120,
            clock: Clock::TwentyFourHours,
        };
        let menu: Vec<_> = presets(now, zone, &defaults())
            .into_iter()
            .map(|preset| format!("{} | {}", preset.label, preset.when))
            .collect();
        assert_eq!(
            menu,
            [
                "In 1 hour | 15:20",
                "In 3 hours | 17:20",
                "This evening | 18:00",
                "Tomorrow | 09:00",
                "Next week | Mon 09:00",
                "Indefinitely | ",
            ]
        );
        let evening = presets(at("2026-12-23T17:00:00Z"), zone, &defaults());
        assert!(evening.iter().all(|preset| preset.label != "This evening"));
    }
}
