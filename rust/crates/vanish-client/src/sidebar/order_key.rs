//! The keys that hold hand-made places in Pinned and Active (`pinOrderKey.ts`).
//!
//! A key is letters a to z, compared as text. A leading `0` puts it in a tier before every key a
//! person arranged: the Active section gives threads nobody moved such a key from their time.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

use super::model::Millis;

const TIER: &str = "0";
const BASE: i64 = 26;
/// 26^10 - 1: the last moment an implied key can hold.
const IMPLIED_MAX: i64 = 141_167_095_653_375;

fn is_valid(key: &str) -> bool {
    let digits = key.strip_prefix(TIER).unwrap_or(key);
    !digits.is_empty()
        && digits.bytes().all(|digit| digit.is_ascii_lowercase())
        && !digits.ends_with('a')
}

/// A key between two others; an open end is None. None when there is no room or a key is broken.
#[must_use]
pub(crate) fn between(before: Option<&str>, after: Option<&str>) -> Option<String> {
    if before.is_some_and(|key| !is_valid(key)) || after.is_some_and(|key| !is_valid(key)) {
        return None;
    }
    let (low, high) = (before.unwrap_or(""), after.unwrap_or(""));
    if !high.is_empty() && low >= high {
        return None;
    }
    let mut key = String::with_capacity(low.len().max(high.len()) + 1);
    if high.starts_with(TIER) || low.starts_with(TIER) {
        key.push_str(TIER);
        midpoint(
            low.get(1..).unwrap_or(""),
            high.strip_prefix(TIER).unwrap_or(""),
            &mut key,
        );
    } else {
        midpoint(low, high, &mut key);
    }
    Some(key)
}

fn midpoint(low: &str, high: &str, key: &mut String) {
    let (mut low, mut high) = (low.as_bytes(), high.as_bytes());
    loop {
        if !high.is_empty() {
            let shared = high
                .iter()
                .enumerate()
                .take_while(|(at, digit)| low.get(*at).unwrap_or(&b'a') == *digit)
                .count();
            if shared > 0 {
                key.extend(high[..shared].iter().map(|digit| *digit as char));
                low = low.get(shared..).unwrap_or(&[]);
                high = &high[shared..];
                continue;
            }
        }
        let digit = |digit: u8| i64::from(digit - b'a');
        let from = low.first().map_or(0, |first| digit(*first));
        let to = high.first().map_or(BASE, |first| digit(*first));
        if to - from > 1 {
            // Rounds a half up, as `Math.round` does.
            key.push(letter((from + to + 1) / 2));
            return;
        }
        if high.len() > 1 {
            key.push(high[0] as char);
            return;
        }
        key.push(letter(from));
        low = low.get(1..).unwrap_or(&[]);
        high = &[];
    }
}

fn letter(digit: i64) -> char {
    char::from(b'a' + u8::try_from(digit.rem_euclid(BASE)).unwrap_or(0))
}

/// `count` keys spread evenly, in order.
#[must_use]
pub(crate) fn spread(count: usize) -> Vec<String> {
    let count = i64::try_from(count).unwrap_or(i64::MAX / 8);
    let (mut width, mut space) = (2, BASE * BASE);
    while space <= (count + 1) * 2 {
        width += 1;
        space *= BASE;
    }
    (1..=count)
        .map(|index| {
            // In floats as the original computes it; the space stays far below 2^53.
            let mut value = (space as f64 / (count + 1) as f64 * index as f64 + 0.5).floor() as i64;
            if value % BASE == 0 {
                value += 1;
            }
            let mut digits = vec!['a'; width];
            for digit in digits.iter_mut().rev() {
                *digit = letter(value % BASE);
                value /= BASE;
            }
            digits.into_iter().collect()
        })
        .collect()
}

/// The place of a thread nobody moved: newest first, before every arranged key.
#[must_use]
pub(crate) fn implied(at: Millis) -> [u8; 12] {
    let mut value = IMPLIED_MAX - at.clamp(0, IMPLIED_MAX);
    let mut key = [b'0'; 12];
    // Ends in "n": a trailing "a" would leave no room directly above this one.
    key[11] = b'n';
    for digit in key[1..11].iter_mut().rev() {
        *digit = b'a' + u8::try_from(value % BASE).unwrap_or(0);
        value /= BASE;
    }
    key
}

/// `implied` as text.
#[must_use]
pub(crate) fn implied_text(at: Millis) -> String {
    implied(at).iter().map(|digit| *digit as char).collect()
}

/// What a move writes: the moved row alone when its neighbours leave room.
pub(crate) struct Reorder<'a, K> {
    /// The rows in their new order.
    pub ordered: &'a [K],
    /// Every known key, also of rows that are not listed: none of them is given out twice.
    pub keys: &'a HashMap<K, Option<Cow<'a, str>>>,
    pub moved: &'a K,
    /// Rows on servers that take a write now.
    pub writable: Option<&'a HashSet<K>>,
    /// The highest place a row may take.
    pub top: Option<&'a str>,
}

impl<K: Eq + std::hash::Hash + Clone> Reorder<'_, K> {
    fn key(&self, row: &K) -> Option<&str> {
        self.keys.get(row).and_then(|key| key.as_deref())
    }

    /// The rows to write and their new keys.
    #[must_use]
    pub fn plan(&self) -> Vec<(K, String)> {
        let ordered = self.ordered;
        let listed: HashSet<&K> = ordered.iter().collect();
        let reserved: HashSet<&str> = self
            .keys
            .iter()
            .filter(|(row, _)| !listed.contains(row))
            .filter_map(|(_, key)| key.as_deref())
            .collect();
        let Some(moved) = ordered.iter().position(|row| row == self.moved) else {
            return Vec::new();
        };
        let before = moved.checked_sub(1).map(|at| self.key(&ordered[at]));
        let after = ordered.get(moved + 1).map(|row| self.key(row));
        let place = |before: Option<&str>, after: Option<&str>| {
            let lower = match self.top {
                Some(top) if before.is_none() && after.is_none_or(|after| top < after) => Some(top),
                _ => before,
            };
            let mut key = between(lower, after);
            while let Some(taken) = key.as_deref().filter(|key| reserved.contains(key)) {
                key = between(Some(taken), after);
            }
            key
        };
        if before != Some(None)
            && after != Some(None)
            && let Some(key) = place(before.flatten(), after.flatten())
        {
            return vec![(self.moved.clone(), key)];
        }
        if let Some(writable) = self.writable
            && let (Some(Some(tie)), Some(Some(after))) = (before, after)
            && tie == after
            && let Some(split) = self.split_tie(moved, tie, writable, place)
        {
            return split;
        }
        let keys = spread(ordered.len() + reserved.len());
        ordered
            .iter()
            .zip(
                keys.into_iter()
                    .filter(|key| !reserved.contains(key.as_str())),
            )
            .filter(|(row, key)| self.key(row) != Some(key))
            .map(|(row, key)| (row.clone(), key))
            .collect()
    }

    /// Two servers can give their pins the same key. Only the smaller side of such a tie is
    /// written, so a row on a server that is away does not block the move.
    fn split_tie(
        &self,
        moved: usize,
        tie: &str,
        writable: &HashSet<K>,
        place: impl Fn(Option<&str>, Option<&str>) -> Option<String>,
    ) -> Option<Vec<(K, String)>> {
        let ordered = self.ordered;
        let (mut left, mut right) = (moved - 1, moved + 1);
        while left > 0 && self.key(&ordered[left - 1]) == Some(tie) {
            left -= 1;
        }
        while right + 1 < ordered.len() && self.key(&ordered[right + 1]) == Some(tie) {
            right += 1;
        }
        let mut sides = [(left, moved), (moved, right)];
        if right - moved < moved - left {
            sides.reverse();
        }
        sides.into_iter().find_map(|(start, end)| {
            let mut lower = start
                .checked_sub(1)
                .and_then(|at| self.key(&ordered[at]))
                .map(str::to_owned);
            let upper = ordered.get(end + 1).and_then(|row| self.key(row));
            ordered[start..=end]
                .iter()
                .map(|row| {
                    let key = writable
                        .contains(row)
                        .then(|| place(lower.as_deref(), upper))??;
                    lower = Some(key.clone());
                    Some((row.clone(), key))
                })
                .collect()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_fit_between_their_neighbours() {
        assert_eq!(between(None, None).as_deref(), Some("n"));
        assert_eq!(between(Some("n"), None).as_deref(), Some("u"));
        assert_eq!(between(None, Some("b")).as_deref(), Some("an"));
        assert_eq!(between(Some("b"), Some("c")).as_deref(), Some("bn"));
        assert_eq!(between(Some("c"), Some("b")), None);
        assert_eq!(between(Some("ba"), None), None);
        let implied = implied_text(1_790_000_000_000);
        let above = between(None, Some(&implied)).unwrap();
        assert!(above < implied && above.starts_with('0'));
    }

    #[test]
    fn a_move_writes_one_row_when_there_is_room() {
        let keys = HashMap::from([
            ("a", Some("d".into())),
            ("b", Some("h".into())),
            ("c", Some("m".into())),
        ]);
        let plan = Reorder {
            ordered: &["a", "c", "b"],
            keys: &keys,
            moved: &"c",
            writable: None,
            top: None,
        }
        .plan();
        assert_eq!(plan, vec![("c", "f".to_owned())]);
    }
}
