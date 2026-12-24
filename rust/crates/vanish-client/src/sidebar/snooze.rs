//! The snooze menu, own wake times and the labels of both (`threadSettled.ts`).
//!
//! Wall-clock times are worked out with one UTC offset, the present one. A wake on the far side
//! of a clock change is off by that change.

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

/// A wake time someone typed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Custom<'a> {
    /// `2026-12-24` and `09:30` on the wall clock.
    At { date: &'a str, time: &'a str },
    /// An amount such as `1.5` or `1,5`.
    For { amount: &'a str, unit: Unit },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unit {
    Minutes,
    Hours,
    Days,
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

/// The wake time of a choice when it is picked. A duration counts from now; a set time keeps what
/// the menu showed. None when that time has passed meanwhile.
#[must_use]
pub fn pick(shown: &[Preset], id: &str, now: Millis, settings: &[Setting]) -> Option<Millis> {
    settings
        .iter()
        .find_map(|setting| match setting {
            Setting::After(after) if preset_id(setting) == id => {
                Some(now + Millis::try_from(after.minutes).ok()? * MINUTE)
            }
            _ => None,
        })
        .or_else(|| {
            let shown = shown.iter().find(|preset| preset.id == id)?;
            (shown.until > now).then_some(shown.until)
        })
}

/// The wake time for what someone typed. None when it is no time, or not ahead.
#[must_use]
pub fn custom(input: &Custom<'_>, now: Millis, utc_offset: i32) -> Option<Millis> {
    let until = match input {
        Custom::For { amount, unit } => {
            let amount: f64 = amount.trim().replacen(',', ".", 1).parse().ok()?;
            if !amount.is_finite() || amount <= 0.0 {
                return None;
            }
            let unit = match unit {
                Unit::Minutes => MINUTE,
                Unit::Hours => 60 * MINUTE,
                Unit::Days => DAY,
            };
            (now as f64 + amount * unit as f64) as Millis
        }
        Custom::At { date, time } => {
            let is = |text: &str, form: &str| {
                text.len() == form.len()
                    && text
                        .bytes()
                        .zip(form.bytes())
                        .all(|(byte, form)| match form {
                            b'0' => byte.is_ascii_digit(),
                            mark => byte == mark,
                        })
            };
            if !is(date, "0000-00-00") || !is(time, "00:00") {
                return None;
            }
            let wall = DateTimeUtc::parse(&format!("{date}T{time}:00Z"))?;
            // A date such as February 30 rolls over instead of failing.
            if !wall.to_string().starts_with(&format!("{date}T{time}")) {
                return None;
            }
            wall.epoch_millis() - Millis::from(utc_offset) * MINUTE
        }
    };
    (until > now && DateTimeUtc::from_epoch_millis(until).is_ok()).then_some(until)
}

/// How long a thread still sleeps, for its row: `5m`, `3h`, `2d`.
#[must_use]
pub fn wake_label(until: Millis, now: Millis) -> String {
    if until >= INDEFINITE {
        return "∞".to_owned();
    }
    if until <= now {
        return "now".to_owned();
    }
    // Clock minutes: `now` may stand still for a minute, and durations keep their seconds.
    let minutes = (until.div_euclid(MINUTE) - now.div_euclid(MINUTE)).max(1);
    let up = |unit: i64| (minutes + unit - 1) / unit;
    if minutes < 60 {
        format!("{minutes}m")
    } else if minutes < 24 * 60 {
        format!("{}h", up(60))
    } else {
        format!("{}d", up(24 * 60))
    }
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

    #[test]
    fn typed_times_must_exist_and_lie_ahead() {
        let now = at("2026-02-01T08:00:00Z");
        let day = |date, time| custom(&Custom::At { date, time }, now, 60);
        assert_eq!(day("2026-02-01", "09:01"), Some(at("2026-02-01T08:01:00Z")));
        assert_eq!(day("2026-02-01", "09:00"), None);
        assert_eq!(day("2026-02-30", "09:00"), None);
        assert_eq!(day("2026-02-10", "24:00"), None);
        let span = |amount, unit| custom(&Custom::For { amount, unit }, now, 60);
        assert_eq!(span("1,5", Unit::Hours), Some(now + 90 * MINUTE));
        assert_eq!(span("0", Unit::Days), None);
        assert_eq!(span("soon", Unit::Days), None);
    }

    #[test]
    fn a_duration_counts_from_the_click() {
        let zone = Zone::default();
        let shown = presets(at("2026-12-23T08:00:00Z"), zone, &defaults());
        let later = at("2026-12-23T08:05:00Z");
        assert_eq!(
            pick(&shown, "after:60", later, &defaults()),
            Some(later + 60 * MINUTE)
        );
        assert_eq!(
            pick(
                &shown,
                "at:today:18:00",
                at("2026-12-23T18:00:01Z"),
                &defaults()
            ),
            None
        );
        assert_eq!(wake_label(later + 90 * MINUTE, later), "2h");
        assert_eq!(wake_label(INDEFINITE, later), "∞");
    }
}
