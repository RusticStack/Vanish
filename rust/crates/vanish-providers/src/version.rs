//! Version numbers as the providers print them.

use std::cmp::Ordering;

use crate::regex;

regex!(FIRST_VERSION, r"\bv?(\d+\.\d+\.\d+)\b");

#[derive(Debug, PartialEq, Eq)]
struct Version<'a> {
    numbers: [u64; 3],
    prerelease: Vec<&'a str>,
}

fn number(text: &str) -> Option<u64> {
    (!text.is_empty() && text.bytes().all(|b| b.is_ascii_digit()))
        .then(|| text.parse().ok())
        .flatten()
}

fn parse(text: &str) -> Option<Version<'_>> {
    let text = text.trim();
    let text = text.split('+').next().unwrap_or_default();
    let text = text.strip_prefix('v').unwrap_or(text);
    let (main, prerelease) = text.split_once('-').unwrap_or((text, ""));
    let mut numbers = [0; 3];
    for (index, segment) in main.split('.').enumerate() {
        *numbers.get_mut(index)? = number(segment.trim())?;
    }
    Some(Version {
        numbers,
        prerelease: prerelease
            .split('.')
            .map(str::trim)
            .filter(|segment| !segment.is_empty())
            .collect(),
    })
}

fn compare_identifiers(left: &str, right: &str) -> Ordering {
    match (number(left), number(right)) {
        (Some(left), Some(right)) => left.cmp(&right),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => left.cmp(right),
    }
}

/// Whether the text is a version this module can order.
#[must_use]
pub fn is_version(text: &str) -> bool {
    parse(text).is_some()
}

/// Orders two versions; a prerelease comes before its release.
#[must_use]
pub fn compare(left: &str, right: &str) -> Ordering {
    let (Some(a), Some(b)) = (parse(left), parse(right)) else {
        return left.cmp(right);
    };
    a.numbers.cmp(&b.numbers).then_with(|| {
        match (a.prerelease.is_empty(), b.prerelease.is_empty()) {
            (true, true) => Ordering::Equal,
            (true, false) => Ordering::Greater,
            (false, true) => Ordering::Less,
            (false, false) => a
                .prerelease
                .iter()
                .zip(&b.prerelease)
                .map(|(left, right)| compare_identifiers(left, right))
                .find(|order| order.is_ne())
                .unwrap_or_else(|| a.prerelease.len().cmp(&b.prerelease.len())),
        }
    })
}

/// Whether a version lies in a range such as `>=1.5.1 <2`. Prerelease labels are ignored.
#[must_use]
pub fn in_range(version: &str, range: &str) -> bool {
    let Some(version) = parse(version) else {
        return false;
    };
    range.split_whitespace().all(|comparator| {
        let digits = comparator.trim_start_matches(['<', '>', '=']);
        let Some(target) = parse(digits) else {
            return false;
        };
        let order = version.numbers.cmp(&target.numbers);
        match &comparator[..comparator.len() - digits.len()] {
            ">=" => order.is_ge(),
            ">" => order.is_gt(),
            "<=" => order.is_le(),
            "<" => order.is_lt(),
            "" | "=" => order.is_eq(),
            _ => false,
        }
    })
}

/// The first `X.Y.Z` in what a program printed for `--version`.
#[must_use]
pub fn first_in(output: &str) -> Option<String> {
    FIRST_VERSION
        .captures(output)
        .map(|captures| captures[1].to_owned())
}

/// Unicode's order of the signs, which come before digits and letters.
const SIGNS: &str = " _-,;:!?.'\"()[]{}@*/\\&#%`^+<=>|~$";

/// Alphabetical order as people expect it: case only decides between equal words.
pub(crate) fn alphabetical(left: &str, right: &str) -> Ordering {
    let folded = |text: &str| -> Vec<(u8, usize, char)> {
        text.chars()
            .flat_map(char::to_lowercase)
            .map(|c| {
                let class = u8::from(c.is_numeric()) + 2 * u8::from(c.is_alphabetic());
                (class, SIGNS.find(c).unwrap_or(SIGNS.len()), c)
            })
            .collect()
    };
    folded(left)
        .cmp(&folded(right))
        // Lower case first.
        .then_with(|| right.cmp(left))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_are_ordered_like_semver() {
        for (left, right) in [
            ("1.2.3", "1.2.4"),
            ("1.9.0", "1.10.0"),
            ("0.177.0-alpha.3", "0.177.0"),
            ("0.177.0-alpha.3", "0.177.0-alpha.12"),
            ("0.177.0-alpha", "0.177.0-alpha.1"),
            ("v2.1.280", "2.1.301"),
        ] {
            assert_eq!(compare(left, right), Ordering::Less, "{left} < {right}");
            assert_eq!(compare(right, left), Ordering::Greater);
        }
        assert_eq!(compare("1.2", "v1.2.0+build"), Ordering::Equal);
    }

    #[test]
    fn ranges() {
        assert!(in_range("1.5.22", ">=1.5.1 <2"));
        assert!(!in_range("2.0.0", ">=1.5.1 <2"));
        assert!(!in_range("nonsense", ">=1"));
        assert!(!in_range("1.0.0", "~1"));
    }

    #[test]
    fn versions_in_program_output() {
        assert_eq!(
            first_in("2.1.301 (Claude Code)").as_deref(),
            Some("2.1.301")
        );
        assert_eq!(first_in("codex-cli v0.177.3").as_deref(), Some("0.177.3"));
        assert_eq!(first_in("no version"), None);
    }

    #[test]
    fn alphabetical_ignores_case_first() {
        let mut names = ["b", "B", "a", "-z", "_z", "9"];
        names.sort_by(|a, b| alphabetical(a, b));
        assert_eq!(names, ["_z", "-z", "9", "a", "b", "B"]);
    }
}
