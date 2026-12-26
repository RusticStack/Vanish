//! Wire forms that are not plain structs, enums or strings.

use crate::Read;
use std::time::Duration;

use serde::de::{DeserializeOwned, Error};
use serde::ser::SerializeStruct;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;

use crate::check::{Invalid, js_trim};

/// A point in time with millisecond precision, written as JavaScript's `toISOString`.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct DateTimeUtc(i64);

/// The range of a JavaScript `Date`.
const MAX_EPOCH_MILLIS: i64 = 8_640_000_000_000_000;
const MILLIS_PER_DAY: i64 = 86_400_000;

impl DateTimeUtc {
    /// # Errors
    /// Returns [`Invalid`] outside the range a JavaScript `Date` can hold.
    pub fn from_epoch_millis(millis: i64) -> Result<Self, Invalid> {
        crate::check::require(
            (-MAX_EPOCH_MILLIS..=MAX_EPOCH_MILLIS).contains(&millis),
            "date out of range",
        )?;
        Ok(Self(millis))
    }

    #[must_use]
    pub const fn epoch_millis(self) -> i64 {
        self.0
    }

    /// Reads an ISO 8601 date or date and time. Without an offset the time is UTC.
    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        let bytes = value.as_bytes();
        if let &[
            y0,
            y1,
            y2,
            y3,
            b'-',
            m0,
            m1,
            b'-',
            d0,
            d1,
            b'T',
            h0,
            h1,
            b':',
            n0,
            n1,
            b':',
            s0,
            s1,
            b'.',
            f0,
            f1,
            f2,
            b'Z',
        ] = bytes
        {
            let year = parse_d4(y0, y1, y2, y3)?;
            let month = parse_d2(m0, m1)?;
            let day = parse_d2(d0, d1)?;
            let hour = parse_d2(h0, h1)?;
            let minute = parse_d2(n0, n1)?;
            let second = parse_d2(s0, s1)?;
            let fraction = parse_d3(f0, f1, f2)?;
            if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
                return None;
            }
            let end_of_day = hour == 24 && minute == 0 && second == 0 && fraction == 0;
            if (hour > 23 && !end_of_day) || minute > 59 || second > 59 {
                return None;
            }
            let millis = days_from_civil(year, month, day) * MILLIS_PER_DAY
                + ((hour * 60 + minute) * 60 + second) * 1000
                + fraction;
            return Self::from_epoch_millis(millis).ok();
        }
        let mut input = Cursor(bytes);
        let negative = input.0.first() == Some(&b'-');
        let year = if input.take(b'+') || input.take(b'-') {
            input.digits(6)?
        } else {
            input.digits(4)?
        };
        let year = if negative { -year } else { year };
        input.expect(b'-')?;
        let month = input.digits(2)?;
        input.expect(b'-')?;
        let day = input.digits(2)?;
        if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
            return None;
        }
        let mut millis = days_from_civil(year, month, day) * MILLIS_PER_DAY;
        if input.take(b'T') || input.take(b' ') {
            let hour = input.digits(2)?;
            input.expect(b':')?;
            let minute = input.digits(2)?;
            let mut second = 0;
            let mut fraction = 0;
            if input.take(b':') {
                second = input.digits(2)?;
                if input.take(b'.') {
                    fraction = input.fraction_millis()?;
                }
            }
            let end_of_day = hour == 24 && minute == 0 && second == 0 && fraction == 0;
            if (hour > 23 && !end_of_day) || minute > 59 || second > 59 {
                return None;
            }
            millis += ((hour * 60 + minute) * 60 + second) * 1000 + fraction;
            if !input.take(b'Z') && !input.0.is_empty() {
                let sign = if input.take(b'+') {
                    1
                } else {
                    input.expect(b'-')?;
                    -1
                };
                let hours = input.digits(2)?;
                input.take(b':');
                let minutes = input.digits(2)?;
                if hours > 23 || minutes > 59 {
                    return None;
                }
                millis -= sign * (hours * 60 + minutes) * 60_000;
            }
        }
        if input.0.is_empty() {
            Self::from_epoch_millis(millis).ok()
        } else {
            None
        }
    }
}

struct Cursor<'a>(&'a [u8]);

impl Cursor<'_> {
    fn take(&mut self, byte: u8) -> bool {
        match self.0.split_first() {
            Some((first, rest)) if *first == byte => {
                self.0 = rest;
                true
            }
            _ => false,
        }
    }

    fn expect(&mut self, byte: u8) -> Option<()> {
        self.take(byte).then_some(())
    }

    fn digit(&mut self) -> Option<i64> {
        let (first, rest) = self.0.split_first()?;
        first.is_ascii_digit().then(|| {
            self.0 = rest;
            i64::from(first - b'0')
        })
    }

    fn digits(&mut self, count: usize) -> Option<i64> {
        (0..count).try_fold(0, |value, _| Some(value * 10 + self.digit()?))
    }

    /// Any number of fraction digits, cut after milliseconds.
    fn fraction_millis(&mut self) -> Option<i64> {
        let mut millis = self.digit()? * 100;
        let mut scale = 10;
        while let Some(digit) = self.digit() {
            millis += digit * scale;
            scale /= 10;
        }
        Some(millis)
    }
}

/// Days since 1970-01-01 in the proleptic Gregorian calendar. A day past the end of
/// its month rolls over, as `Date.UTC` does.
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let year_of_era = year - era * 400;
    let day_of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

/// The inverse of [`days_from_civil`].
fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let days = days + 719_468;
    let era = days.div_euclid(146_097);
    let day_of_era = days - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_index = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_index + 2) / 5 + 1;
    let month = if month_index < 10 {
        month_index + 3
    } else {
        month_index - 9
    };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

fn parse_digit(byte: u8) -> Option<i64> {
    let digit = byte.wrapping_sub(b'0');
    (digit < 10).then(|| i64::from(digit))
}

fn parse_d2(a: u8, b: u8) -> Option<i64> {
    Some(parse_digit(a)? * 10 + parse_digit(b)?)
}

fn parse_d3(a: u8, b: u8, c: u8) -> Option<i64> {
    Some(parse_digit(a)? * 100 + parse_digit(b)? * 10 + parse_digit(c)?)
}

fn parse_d4(a: u8, b: u8, c: u8, d: u8) -> Option<i64> {
    Some(parse_digit(a)? * 1000 + parse_digit(b)? * 100 + parse_digit(c)? * 10 + parse_digit(d)?)
}

fn write_d2(dst: &mut [u8], value: u32) {
    dst[0] = b'0' + (value / 10) as u8;
    dst[1] = b'0' + (value % 10) as u8;
}

impl DateTimeUtc {
    fn format_into(self, buf: &mut [u8; 27]) -> usize {
        let (year, month, day) = civil_from_days(self.0.div_euclid(MILLIS_PER_DAY));
        let millis = self.0.rem_euclid(MILLIS_PER_DAY) as u32;
        let at = if (0..=9999).contains(&year) {
            let y = year as u32;
            write_d2(&mut buf[0..2], y / 100);
            write_d2(&mut buf[2..4], y % 100);
            4
        } else {
            buf[0] = if year < 0 { b'-' } else { b'+' };
            let mut y = year.unsigned_abs();
            for index in (1..=6).rev() {
                buf[index] = b'0' + (y % 10) as u8;
                y /= 10;
            }
            7
        };
        buf[at] = b'-';
        write_d2(&mut buf[at + 1..at + 3], month as u32);
        buf[at + 3] = b'-';
        write_d2(&mut buf[at + 4..at + 6], day as u32);
        buf[at + 6] = b'T';
        write_d2(&mut buf[at + 7..at + 9], millis / 3_600_000);
        buf[at + 9] = b':';
        write_d2(&mut buf[at + 10..at + 12], millis / 60_000 % 60);
        buf[at + 12] = b':';
        write_d2(&mut buf[at + 13..at + 15], millis / 1000 % 60);
        buf[at + 15] = b'.';
        let frac = millis % 1000;
        buf[at + 16] = b'0' + (frac / 100) as u8;
        write_d2(&mut buf[at + 17..at + 19], frac % 100);
        buf[at + 19] = b'Z';
        at + 20
    }
}

impl std::fmt::Display for DateTimeUtc {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut buf = [0_u8; 27];
        let len = self.format_into(&mut buf);
        f.write_str(std::str::from_utf8(&buf[..len]).unwrap_or_default())
    }
}

impl std::str::FromStr for DateTimeUtc {
    type Err = Invalid;

    fn from_str(value: &str) -> Result<Self, Invalid> {
        Self::parse(value).ok_or(Invalid("expected an ISO date and time".into()))
    }
}

impl Serialize for DateTimeUtc {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut buf = [0_u8; 27];
        let len = self.format_into(&mut buf);
        serializer.serialize_str(std::str::from_utf8(&buf[..len]).unwrap_or_default())
    }
}

impl<'de> Deserialize<'de> for DateTimeUtc {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        crate::de::parsed(deserializer)
    }
}

/// A span of time, written as a number of milliseconds.
#[derive(Debug, Default, Clone, Copy, PartialEq, PartialOrd)]
pub struct DurationMillis(f64);

impl DurationMillis {
    #[must_use]
    pub const fn from_millis(millis: f64) -> Self {
        Self(millis)
    }

    #[must_use]
    pub const fn as_millis(self) -> f64 {
        self.0
    }

    /// Negative spans count as zero.
    #[must_use]
    pub fn as_duration(self) -> Duration {
        Duration::try_from_secs_f64(self.0.max(0.0) / 1000.0).unwrap_or(Duration::MAX)
    }
}

impl Serialize for DurationMillis {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        crate::json::serialize_number(self.0, serializer)
    }
}

impl<'de> Deserialize<'de> for DurationMillis {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        f64::deserialize(deserializer).map(Self)
    }
}

/// A secret value. It is written on the wire but never shown by `Debug`.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct Redacted<T>(T);

impl<T> Redacted<T> {
    pub const fn new(value: T) -> Self {
        Self(value)
    }

    pub const fn expose(&self) -> &T {
        &self.0
    }
}

impl<T> std::fmt::Debug for Redacted<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("<redacted>")
    }
}

impl<T: Serialize> Serialize for Redacted<T> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.0.serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for Redacted<String> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        String::deserialize(deserializer).map(Self)
    }
}

/// A value that agents sometimes send as a string holding its JSON.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct JsonText<T>(pub T);

impl<T: Serialize> Serialize for JsonText<T> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.0.serialize(serializer)
    }
}

impl<'de, T: DeserializeOwned> Deserialize<'de> for JsonText<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = Value::deserialize(deserializer)?;
        match value {
            Value::String(text) => serde_json::from_str(js_trim(&text)),
            value => {
                let _raw = crate::json::RawGuard::set(false);
                T::deserialize(value)
            }
        }
        .map(Self)
        .map_err(D::Error::custom)
    }
}

/// An Effect `Option`: `{"_tag":"None"}` or `{"_tag":"Some","value":..}`.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct EffectOption<T>(pub Option<T>);

impl<T: Serialize> Serialize for EffectOption<T> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut state = serializer.serialize_struct("Option", 2)?;
        if let Some(value) = &self.0 {
            state.serialize_field("_tag", "Some")?;
            state.serialize_field("value", value)?;
        } else {
            state.serialize_field("_tag", "None")?;
        }
        state.end()
    }
}

impl<'de, T: Deserialize<'de>> Deserialize<'de> for EffectOption<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(tag = "_tag")]
        enum Wire<T> {
            None,
            Some { value: T },
        }

        Ok(match Wire::deserialize(deserializer)? {
            Wire::None => Self(Option::None),
            Wire::Some { value } => Self(Option::Some(value)),
        })
    }
}

/// An object with no fields, such as the input of a method that takes none.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash, Serialize, Read)]
pub struct Empty {}

/// The type of a value that cannot exist, such as the error of a method that cannot fail.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Never {}

impl std::fmt::Display for Never {
    fn fmt(&self, _: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match *self {}
    }
}

impl std::error::Error for Never {}

impl Serialize for Never {
    fn serialize<S: Serializer>(&self, _: S) -> Result<S::Ok, S::Error> {
        match *self {}
    }
}

impl<'de> Deserialize<'de> for Never {
    fn deserialize<D: Deserializer<'de>>(_: D) -> Result<Self, D::Error> {
        Err(D::Error::custom("no value is valid here"))
    }
}
