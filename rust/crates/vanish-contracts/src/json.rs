//! Reading and writing JSON as JavaScript does, whose numbers and strings the wire has.

use std::borrow::Cow;
use std::cell::Cell;

use serde::de::DeserializeOwned;
use serde::{Serialize, Serializer};

use crate::types::EffectOption;

thread_local! {
    /// True only while decoding directly from a `&str` via [`from_str`], so `&RawValue` is valid.
    static ALLOW_RAW: Cell<bool> = const { Cell::new(false) };
}

pub(crate) struct RawGuard(bool);

impl RawGuard {
    pub(crate) fn set(allow: bool) -> Self {
        Self(ALLOW_RAW.with(|flag| flag.replace(allow)))
    }

    #[must_use]
    pub(crate) fn allowed() -> bool {
        ALLOW_RAW.with(Cell::get)
    }
}

impl Drop for RawGuard {
    fn drop(&mut self) {
        ALLOW_RAW.with(|flag| flag.set(self.0));
    }
}

/// Parses JSON that JavaScript may have written.
///
/// JavaScript strings may hold half of a surrogate pair, which Rust strings cannot.
/// Such a half becomes U+FFFD instead of failing the whole message.
///
/// # Errors
/// Returns the parse or decode error of `serde_json`.
pub fn from_str<T: DeserializeOwned>(text: &str) -> Result<T, serde_json::Error> {
    let first = {
        let _raw = RawGuard::set(true);
        serde_json::from_str(text)
    };
    match first {
        Ok(value) => Ok(value),
        Err(error) => match replace_lone_surrogates(text) {
            Cow::Borrowed(_) => Err(error),
            Cow::Owned(repaired) => {
                let _raw = RawGuard::set(true);
                serde_json::from_str(&repaired)
            }
        },
    }
}

/// Like [`from_str`], for records that borrow fields from a line of JSON.
/// Only a line with a lone surrogate needs the caller's scratch buffer.
///
/// # Errors
/// Returns the parse or decode error of `serde_json`.
pub fn from_line<'a, T: serde::Deserialize<'a>>(
    line: &'a [u8],
    scratch: &'a mut String,
) -> Result<T, serde_json::Error> {
    let _raw = RawGuard::set(true);
    serde_json::from_slice(line).or_else(|error| {
        if let Ok(text) = std::str::from_utf8(line)
            && let Cow::Owned(repaired) = replace_lone_surrogates(text)
        {
            *scratch = repaired;
            return serde_json::from_str(scratch);
        }
        Err(error)
    })
}

pub(crate) struct TopScan<'a> {
    pub(crate) tag: Option<&'a str>,
    pub(crate) has_wire: bool,
}

fn skip_ws(bytes: &[u8], mut i: usize) -> usize {
    while i < bytes.len() && matches!(bytes[i], b' ' | b'\t' | b'\r' | b'\n') {
        i += 1;
    }
    i
}

/// Fast conservative check before scanning for wire-expansion keys (`compactShell`, `ids`).
#[must_use]
pub(crate) fn might_have_wire_keys(raw: &str) -> bool {
    raw.contains("\"compactShell\"") || raw.contains("\"ids\"")
}

/// Skips a JSON string starting at the opening `"`. Returns `(end, had_escape)`.
fn skip_string(bytes: &[u8], start: usize) -> Option<(usize, bool)> {
    if bytes.get(start) != Some(&b'"') {
        return None;
    }
    let mut i = start + 1;
    let mut escaped = false;
    while i < bytes.len() {
        let rel = bytes[i..].iter().position(|&b| b == b'"' || b == b'\\')?;
        i += rel;
        if bytes[i] == b'"' {
            return Some((i + 1, escaped));
        }
        escaped = true;
        i += 2;
    }
    None
}

/// Skips any JSON value starting at `start`. Returns the index just past it.
fn skip_value(bytes: &[u8], start: usize) -> Option<usize> {
    match *bytes.get(start)? {
        b'"' => skip_string(bytes, start).map(|(end, _)| end),
        b'{' | b'[' => {
            let mut i = start + 1;
            let mut depth = 1_usize;
            while i < bytes.len() {
                match bytes[i] {
                    b'"' => i = skip_string(bytes, i)?.0,
                    b'{' | b'[' => {
                        depth += 1;
                        i += 1;
                    }
                    b'}' | b']' => {
                        depth -= 1;
                        i += 1;
                        if depth == 0 {
                            return Some(i);
                        }
                    }
                    _ => i += 1,
                }
            }
            None
        }
        b't' | b'f' | b'n' | b'-' | b'0'..=b'9' => {
            let mut i = start + 1;
            while i < bytes.len()
                && matches!(
                    bytes[i],
                    b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'.' | b'+' | b'-'
                )
            {
                i += 1;
            }
            Some(i)
        }
        _ => None,
    }
}

/// Scans top-level keys of a JSON object without allocating.
/// Returns `None` if input is not a clean object or has escaped/duplicate keys or non-string tag.
pub(crate) fn scan_top_level<'a>(
    raw: &'a str,
    tag_key: Option<&str>,
    check_wire: bool,
) -> Option<TopScan<'a>> {
    let bytes = raw.as_bytes();
    let mut i = skip_ws(bytes, 0);
    if bytes.get(i) != Some(&b'{') {
        return None;
    }
    i = skip_ws(bytes, i + 1);
    let mut tag = None;
    let mut saw_tag = false;
    let mut has_wire = false;
    if bytes.get(i) == Some(&b'}') {
        return (skip_ws(bytes, i + 1) == bytes.len()).then_some(TopScan { tag, has_wire });
    }
    let check_wire = check_wire && might_have_wire_keys(raw);
    loop {
        let (key_end, key_escaped) = skip_string(bytes, i)?;
        if key_escaped {
            return None;
        }
        let key = raw.get(i + 1..key_end - 1)?;
        i = skip_ws(bytes, key_end);
        if bytes.get(i) != Some(&b':') {
            return None;
        }
        i = skip_ws(bytes, i + 1);
        if check_wire && matches!(key, "compactShell" | "ids") {
            has_wire = true;
            return Some(TopScan { tag, has_wire });
        }
        if tag_key == Some(key) {
            if saw_tag {
                return None;
            }
            saw_tag = true;
            match bytes.get(i)? {
                b'"' => {
                    let (end, escaped) = skip_string(bytes, i)?;
                    if escaped {
                        return None;
                    }
                    tag = Some(raw.get(i + 1..end - 1)?);
                    i = end;
                }
                b'n' if bytes.get(i..i + 4) == Some(b"null") => {
                    tag = None;
                    i += 4;
                }
                _ => return None,
            }
        } else {
            i = skip_value(bytes, i)?;
        }
        i = skip_ws(bytes, i);
        match bytes.get(i)? {
            b',' => i = skip_ws(bytes, i + 1),
            b'}' => {
                return (skip_ws(bytes, i + 1) == bytes.len()).then_some(TopScan { tag, has_wire });
            }
            _ => return None,
        }
    }
}

/// Returns the raw JSON slice of a single top-level field value, if present.
pub(crate) fn top_field_raw<'a>(raw: &'a str, wanted: &str) -> Option<Option<&'a str>> {
    let bytes = raw.as_bytes();
    let mut i = skip_ws(bytes, 0);
    if bytes.get(i) != Some(&b'{') {
        return None;
    }
    i = skip_ws(bytes, i + 1);
    if bytes.get(i) == Some(&b'}') {
        return (skip_ws(bytes, i + 1) == bytes.len()).then_some(None);
    }
    let mut found = None;
    loop {
        let (key_end, key_escaped) = skip_string(bytes, i)?;
        if key_escaped {
            return None;
        }
        let key = raw.get(i + 1..key_end - 1)?;
        i = skip_ws(bytes, key_end);
        if bytes.get(i) != Some(&b':') {
            return None;
        }
        let val_start = skip_ws(bytes, i + 1);
        let val_end = skip_value(bytes, val_start)?;
        if key == wanted {
            if found.is_some() {
                return None;
            }
            found = Some(raw.get(val_start..val_end)?);
        }
        i = skip_ws(bytes, val_end);
        match bytes.get(i)? {
            b',' => i = skip_ws(bytes, i + 1),
            b'}' => {
                return (skip_ws(bytes, i + 1) == bytes.len()).then_some(found);
            }
            _ => return None,
        }
    }
}

/// Calls `visit(key, value_raw)` for each top-level field of a clean JSON object.
pub(crate) fn for_each_field<'a>(
    raw: &'a str,
    mut visit: impl FnMut(&'a str, &'a str) -> Option<()>,
) -> Option<()> {
    let bytes = raw.as_bytes();
    let mut i = skip_ws(bytes, 0);
    if bytes.get(i) != Some(&b'{') {
        return None;
    }
    i = skip_ws(bytes, i + 1);
    if bytes.get(i) == Some(&b'}') {
        return (skip_ws(bytes, i + 1) == bytes.len()).then_some(());
    }
    loop {
        let (key_end, key_escaped) = skip_string(bytes, i)?;
        if key_escaped {
            return None;
        }
        let key = raw.get(i + 1..key_end - 1)?;
        i = skip_ws(bytes, key_end);
        if bytes.get(i) != Some(&b':') {
            return None;
        }
        let val_start = skip_ws(bytes, i + 1);
        let val_end = skip_value(bytes, val_start)?;
        visit(key, raw.get(val_start..val_end)?)?;
        i = skip_ws(bytes, val_end);
        match bytes.get(i)? {
            b',' => i = skip_ws(bytes, i + 1),
            b'}' => return (skip_ws(bytes, i + 1) == bytes.len()).then_some(()),
            _ => return None,
        }
    }
}

/// Calls `visit(element_raw)` for each element of a clean JSON array.
pub(crate) fn for_each_element<'a>(
    raw: &'a str,
    mut visit: impl FnMut(&'a str) -> Option<()>,
) -> Option<()> {
    let bytes = raw.as_bytes();
    let mut i = skip_ws(bytes, 0);
    if bytes.get(i) != Some(&b'[') {
        return None;
    }
    i = skip_ws(bytes, i + 1);
    if bytes.get(i) == Some(&b']') {
        return (skip_ws(bytes, i + 1) == bytes.len()).then_some(());
    }
    loop {
        let elem_end = skip_value(bytes, i)?;
        visit(raw.get(i..elem_end)?)?;
        i = skip_ws(bytes, elem_end);
        match bytes.get(i)? {
            b',' => i = skip_ws(bytes, i + 1),
            b']' => return (skip_ws(bytes, i + 1) == bytes.len()).then_some(()),
            _ => return None,
        }
    }
}

/// Parses a canonical non-negative JSON integer (`0` or `[1-9][0-9]*`).
pub(crate) fn parse_canonical_u64(raw: &str) -> Option<u64> {
    let bytes = raw.as_bytes();
    if bytes.is_empty() || (bytes.len() > 1 && bytes[0] == b'0') {
        return None;
    }
    let mut value = 0_u64;
    for &byte in bytes {
        if !byte.is_ascii_digit() {
            return None;
        }
        value = value.checked_mul(10)?.checked_add(u64::from(byte - b'0'))?;
    }
    Some(value)
}

pub(crate) fn is_json_number(raw: &str) -> bool {
    raw.as_bytes()
        .first()
        .is_some_and(|b| *b == b'-' || b.is_ascii_digit())
}

fn escaped_unit(bytes: &[u8], at: usize) -> Option<u16> {
    let escape = bytes.get(at..at + 6)?;
    let hex = escape.strip_prefix(br"\u")?;
    u16::from_str_radix(std::str::from_utf8(hex).ok()?, 16).ok()
}

/// Rewrites `\uD800` style escapes that have no partner.
fn replace_lone_surrogates(text: &str) -> Cow<'_, str> {
    let bytes = text.as_bytes();
    let mut repaired = String::new();
    let mut copied = 0;
    let mut at = 0;
    while at + 1 < bytes.len() {
        if bytes[at] != b'\\' {
            at += 1;
            continue;
        }
        let Some(unit) = escaped_unit(bytes, at) else {
            at += 2;
            continue;
        };
        let paired = (0xd800..0xdc00).contains(&unit)
            && escaped_unit(bytes, at + 6).is_some_and(|low| (0xdc00..0xe000).contains(&low));
        if paired {
            at += 12;
            continue;
        }
        if (0xd800..0xe000).contains(&unit) {
            repaired.push_str(&text[copied..at]);
            repaired.push_str(r"\ufffd");
            copied = at + 6;
        }
        at += 6;
    }
    if copied == 0 {
        return Cow::Borrowed(text);
    }
    repaired.push_str(&text[copied..]);
    Cow::Owned(repaired)
}

/// Writes a number as JavaScript does: whole numbers without a fraction, and the
/// values JSON lacks as strings.
pub(crate) fn serialize_number<S: Serializer>(
    value: f64,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    // JavaScript writes a whole number without a fraction; this is the range of `i64`.
    const WHOLE: f64 = 9.2e18;
    if value.is_nan() {
        serializer.serialize_str("NaN")
    } else if value.is_infinite() {
        serializer.serialize_str(if value > 0.0 { "Infinity" } else { "-Infinity" })
    } else if value.fract() == 0.0 && value.abs() < WHOLE {
        serializer.serialize_i64(value as i64)
    } else {
        serializer.serialize_f64(value)
    }
}

struct Number(f64);

impl Serialize for Number {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serialize_number(self.0, serializer)
    }
}

/// A field type built around a number.
pub(crate) trait Numbers {
    fn serialize_numbers<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error>;
}

impl Numbers for f64 {
    fn serialize_numbers<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serialize_number(*self, serializer)
    }
}

impl Numbers for Option<f64> {
    fn serialize_numbers<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.map(Number).serialize(serializer)
    }
}

impl Numbers for Option<Option<f64>> {
    fn serialize_numbers<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.map(|inner| inner.map(Number)).serialize(serializer)
    }
}

impl Numbers for EffectOption<f64> {
    fn serialize_numbers<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        EffectOption(self.0.map(Number)).serialize(serializer)
    }
}

/// For `serialize_with` on number fields.
pub(crate) fn numbers<T: Numbers, S: Serializer>(
    value: &T,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    value.serialize_numbers(serializer)
}
