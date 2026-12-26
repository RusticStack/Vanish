//! The value rules of the schemas: trimming, lengths, patterns and ranges.

use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};

use indexmap::IndexMap;
use regex::Regex;

/// Why a value was rejected. The message is shown to people and agents.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Invalid(pub Cow<'static, str>);

impl Invalid {
    pub(crate) fn unknown_value(value: &str, expected: &[&str]) -> Self {
        let expected = expected.join(", ");
        Self(format!("expected one of {expected}, got {value:?}").into())
    }
}

impl std::fmt::Display for Invalid {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Invalid {}

/// The result of one rule or a list of rules.
pub type Checked = Result<(), Invalid>;

pub(crate) fn require(ok: bool, message: impl Into<Cow<'static, str>>) -> Checked {
    if ok {
        Ok(())
    } else {
        Err(Invalid(message.into()))
    }
}

/// One rule of a schema. Rules apply in order; the first ones rewrite the value.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Rule {
    /// JavaScript `trim()`.
    Trim,
    /// Trims ASCII white space only, as git does for ref names.
    TrimAscii,
    /// `trim()` that keeps a final space escaped with a backslash.
    TrimCliArgs,
    /// Replaces an empty value.
    OrElse(&'static str),
    NonBlank,
    Min(usize),
    Max(usize),
    Pattern(&'static str),
    Trimmed,
    SafeInt,
    Ge(f64),
    Gt(f64),
    Le(f64),
    Lt(f64),
    OneOf(&'static [f64]),
    Custom(fn(&str) -> Checked),
}

/// The characters JavaScript counts as white space, which differ from Rust's.
#[must_use]
pub const fn is_js_space(c: char) -> bool {
    matches!(
        c,
        '\t'..='\r'
            | ' '
            | '\u{a0}'
            | '\u{1680}'
            | '\u{2000}'..='\u{200a}'
            | '\u{2028}'
            | '\u{2029}'
            | '\u{202f}'
            | '\u{205f}'
            | '\u{3000}'
            | '\u{feff}'
    )
}

/// JavaScript `String.prototype.trim`.
#[must_use]
pub fn js_trim(value: &str) -> &str {
    value.trim_matches(is_js_space)
}

/// The length JavaScript reports, in UTF-16 code units.
#[must_use]
pub fn utf16_len(value: &str) -> usize {
    value.chars().map(char::len_utf16).sum()
}

fn trim_cli_args(value: &str) -> &str {
    let value = value.trim_start_matches(is_js_space);
    let trimmed = value.trim_end_matches(is_js_space);
    let backslashes = trimmed.len() - trimmed.trim_end_matches('\\').len();
    match value[trimmed.len()..].chars().next() {
        Some(space) if backslashes % 2 == 1 => &value[..trimmed.len() + space.len_utf8()],
        _ => trimmed,
    }
}

fn keep_slice(value: &mut String, trim: fn(&str) -> &str) {
    let kept = trim(value);
    if kept.len() != value.len() {
        *value = kept.to_owned();
    }
}

/// Patterns are compiled once; the set is fixed by the schemas.
fn matches(pattern: &'static str, value: &str) -> bool {
    match pattern {
        "^[a-zA-Z][a-zA-Z0-9_-]*$" => {
            let mut bytes = value.bytes();
            return bytes.next().is_some_and(|b| b.is_ascii_alphabetic())
                && bytes.all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'));
        }
        "^[a-zA-Z0-9_-]+$" | "(?i)^[a-z0-9_-]+$" => {
            return !value.is_empty()
                && value
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'));
        }
        "^[^\\p{Cc}]+$" => {
            return !value.is_empty() && !value.chars().any(char::is_control);
        }
        "^[a-z][a-z0-9-]{0,39}$" => {
            let bytes = value.as_bytes();
            return (1..=40).contains(&bytes.len())
                && bytes[0].is_ascii_lowercase()
                && bytes[1..]
                    .iter()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'-');
        }
        _ => {}
    }
    static PATTERNS: LazyLock<Mutex<HashMap<&'static str, Option<Regex>>>> =
        LazyLock::new(Mutex::default);
    let regex = PATTERNS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .entry(pattern)
        .or_insert_with(|| Regex::new(pattern).ok())
        .clone();
    // A pattern that does not compile rejects everything; the tests compile them all.
    regex.is_some_and(|regex| regex.is_match(value))
}

/// Applies the rules that only read.
pub(crate) fn str_rules(value: &str, rules: &[Rule]) -> Checked {
    for rule in rules {
        match *rule {
            Rule::Trim | Rule::TrimAscii | Rule::TrimCliArgs | Rule::OrElse(_) => {}
            Rule::NonBlank => require(!js_trim(value).is_empty(), "expected a non-blank string")?,
            Rule::Min(min) => require(
                utf16_len(value) >= min,
                format!("expected at least {min} characters"),
            )?,
            Rule::Max(max) => require(
                // A string never has more UTF-16 units than bytes.
                value.len() <= max || utf16_len(value) <= max,
                format!("expected at most {max} characters"),
            )?,
            Rule::Pattern(pattern) => require(
                matches(pattern, value),
                format!("expected a string matching {pattern}"),
            )?,
            Rule::Trimmed => require(
                js_trim(value).len() == value.len(),
                "expected a trimmed string",
            )?,
            Rule::Custom(check) => check(value)?,
            Rule::SafeInt
            | Rule::Ge(_)
            | Rule::Gt(_)
            | Rule::Le(_)
            | Rule::Lt(_)
            | Rule::OneOf(_) => {}
        }
    }
    Ok(())
}

/// RFC 9562 text form of versions 1 to 8, plus the nil and max ids.
/// Normalises and validates a string.
pub(crate) fn text(value: &mut String, rules: &[Rule]) -> Checked {
    for rule in rules {
        match *rule {
            Rule::Trim => keep_slice(value, js_trim),
            Rule::TrimAscii => keep_slice(value, |v| {
                v.trim_matches(|c| matches!(c, '\t'..='\r' | ' '))
            }),
            Rule::TrimCliArgs => keep_slice(value, trim_cli_args),
            Rule::OrElse(fallback) if value.is_empty() => fallback.clone_into(value),
            _ => {}
        }
    }
    str_rules(value, rules)
}

const MAX_SAFE_INTEGER: i128 = (1 << 53) - 1;

/// Validates an integer.
pub(crate) fn int(value: impl Into<i128>, rules: &[Rule]) -> Checked {
    let value: i128 = value.into();
    if rules.iter().any(|rule| matches!(rule, Rule::SafeInt)) {
        require(
            (-MAX_SAFE_INTEGER..=MAX_SAFE_INTEGER).contains(&value),
            "expected a safe integer",
        )?;
    }
    // Exact for every safe integer, which is the range that reaches the bounds.
    num(value as f64, rules)
}

/// Validates a number against its bounds.
pub(crate) fn num(value: f64, rules: &[Rule]) -> Checked {
    for rule in rules {
        match *rule {
            Rule::Ge(min) => require(value >= min, format!("expected a value of at least {min}"))?,
            Rule::Gt(min) => require(value > min, format!("expected a value greater than {min}"))?,
            Rule::Le(max) => require(value <= max, format!("expected a value of at most {max}"))?,
            Rule::Lt(max) => require(value < max, format!("expected a value less than {max}"))?,
            Rule::OneOf(values) => require(
                values.contains(&value),
                format!("expected one of {values:?}"),
            )?,
            _ => {}
        }
    }
    Ok(())
}

pub(crate) fn max_items(len: usize, max: usize) -> Checked {
    require(len <= max, format!("expected at most {max} items"))
}

pub(crate) fn min_items(len: usize, min: usize) -> Checked {
    require(len >= min, format!("expected at least {min} items"))
}

/// Drops the entries whose key breaks the rules.
pub(crate) fn retain_keys<V>(map: &mut IndexMap<String, V>, rules: &[Rule]) {
    map.retain(|key, _| str_rules(key, rules).is_ok());
}

/// Normalises and validates keys. Of two keys that become equal, the later value wins.
pub(crate) fn map_keys<V>(map: &mut IndexMap<String, V>, rules: &[Rule]) -> Checked {
    let unchanged = map.keys().all(|key| {
        let mut normalised = key.clone();
        text(&mut normalised, rules).is_ok() && normalised == *key
    });
    if unchanged {
        return Ok(());
    }
    for (mut key, value) in std::mem::take(map) {
        text(&mut key, rules)?;
        map.insert(key, value);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use regex::Regex;

    #[test]
    fn fast_patterns_match_regex() {
        let patterns = [
            "^[a-zA-Z][a-zA-Z0-9_-]*$",
            "^[a-zA-Z0-9_-]+$",
            "(?i)^[a-z0-9_-]+$",
            "^[^\\p{Cc}]+$",
            "^[a-z][a-z0-9-]{0,39}$",
        ];
        let samples = [
            "",
            "a",
            "A",
            "0",
            "_",
            "-",
            "devReplay",
            "claude-3_5",
            "a\n",
            "a\r",
            "a\t",
            "a b",
            "\u{007f}",
            "\u{0080}",
            "\u{0085}",
            "\u{009f}",
            "\u{00a0}",
            "café",
            "日本語",
            "😀",
            &"a".repeat(40),
            &"a".repeat(41),
        ];
        for pattern in patterns {
            let re = Regex::new(pattern).expect("valid regex");
            for sample in samples {
                assert_eq!(
                    super::matches(pattern, sample),
                    re.is_match(sample),
                    "{pattern} on {sample:?}"
                );
            }
        }
    }

    /// A pattern that does not compile would reject every value.
    #[test]
    fn every_schema_pattern_compiles() {
        let source = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut found = 0;
        for directory in [source.clone(), source.join("generated")] {
            for entry in std::fs::read_dir(directory).expect("the sources exist") {
                let path = entry.expect("readable").path();
                let Ok(text) = std::fs::read_to_string(&path) else {
                    continue;
                };
                // Split so that this file does not match itself.
                for literal in text.split(concat!("Rule::", "Pattern(")).skip(1) {
                    if !literal.starts_with('"') {
                        continue;
                    }
                    let mut stream =
                        serde_json::Deserializer::from_str(literal).into_iter::<String>();
                    let pattern = stream
                        .next()
                        .and_then(Result::ok)
                        .expect("a pattern literal");
                    assert!(
                        Regex::new(&pattern).is_ok(),
                        "{pattern} in {}",
                        path.display()
                    );
                    found += 1;
                }
            }
        }
        assert!(found > 0);
    }
}
