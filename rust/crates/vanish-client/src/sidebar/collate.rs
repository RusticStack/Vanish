//! The order of names and ids, as the original's `localeCompare` gives it.
//!
//! Punctuation sorts before digits, digits before letters, and case only breaks ties (lower case
//! first). Accents break ties of the plain letters. Other scripts sort by code point after Latin.

use std::cmp::Ordering;

use unicode_normalization::UnicodeNormalization;
use unicode_normalization::char::is_combining_mark;

/// The printable characters in order; letters follow the digits.
const ORDER: &[u8] = b"\t\n\x0b\x0c\r _-,;:!?.'\"()[]{}@*/\\&#%`^+<=>|~$0123456789";

/// The rank of each ASCII character. Letters share one rank per pair, and 0 is ignored.
const RANK: [u8; 128] = {
    let mut rank = [0u8; 128];
    let mut index = 0;
    while index < ORDER.len() {
        rank[ORDER[index] as usize] = index as u8 + 1;
        index += 1;
    }
    let mut letter = 0u8;
    while letter < 26 {
        rank[(b'a' + letter) as usize] = ORDER.len() as u8 + 1 + letter;
        rank[(b'A' + letter) as usize] = ORDER.len() as u8 + 1 + letter;
        letter += 1;
    }
    rank
};

/// Compares two names for a list a person reads.
pub(crate) fn compare(left: &str, right: &str) -> Ordering {
    if left == right {
        return Ordering::Equal;
    }
    if left.is_ascii() && right.is_ascii() {
        compare_ascii(left.as_bytes(), right.as_bytes())
    } else {
        compare_any(left, right)
    }
}

fn compare_ascii(left: &[u8], right: &[u8]) -> Ordering {
    let ranked = |text: &'_ [u8], at: &mut usize| {
        while let Some(&byte) = text.get(*at) {
            *at += 1;
            let rank = RANK[usize::from(byte)];
            if rank != 0 {
                return Some((rank, byte.is_ascii_uppercase()));
            }
        }
        None
    };
    let (mut left_at, mut right_at) = (0, 0);
    let mut case = Ordering::Equal;
    loop {
        match (ranked(left, &mut left_at), ranked(right, &mut right_at)) {
            (None, None) => return case,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(a), Some(b)) => match a.0.cmp(&b.0) {
                Ordering::Equal => case = case.then(a.1.cmp(&b.1)),
                other => return other,
            },
        }
    }
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct Unit {
    letter: u32,
    accent: u32,
    upper: bool,
}

fn units(text: &str) -> Vec<Unit> {
    let mut units: Vec<Unit> = Vec::with_capacity(text.len());
    for char in text.nfkd() {
        if is_combining_mark(char) {
            if let Some(last) = units.last_mut() {
                last.accent = last.accent.wrapping_mul(0x400).wrapping_add(char as u32);
            }
            continue;
        }
        let mut push = |letter: u32, accent: u32, upper: bool| {
            units.push(Unit {
                letter,
                accent,
                upper,
            });
        };
        if char.is_ascii() {
            let rank = RANK[char as usize];
            if rank != 0 {
                push(u32::from(rank), 0, char.is_ascii_uppercase());
            }
        } else if let Some((plain, upper)) = unmarked(char) {
            for letter in plain.bytes() {
                push(u32::from(RANK[usize::from(letter)]), char as u32, upper);
            }
        } else if !char.is_control() {
            for lower in char.to_lowercase() {
                push(0x1000 + lower as u32, 0, char.is_uppercase());
            }
        }
    }
    units
}

/// Latin letters that do not decompose into a plain letter and a mark.
fn unmarked(char: char) -> Option<(&'static str, bool)> {
    Some(match char {
        'ß' => ("ss", false),
        'ẞ' => ("ss", true),
        'æ' => ("ae", false),
        'Æ' => ("ae", true),
        'œ' => ("oe", false),
        'Œ' => ("oe", true),
        'ø' => ("o", false),
        'Ø' => ("o", true),
        'đ' | 'ð' => ("d", false),
        'Đ' | 'Ð' => ("d", true),
        'ł' => ("l", false),
        'Ł' => ("l", true),
        'ħ' => ("h", false),
        'Ħ' => ("h", true),
        'ı' => ("i", false),
        _ => return None,
    })
}

fn compare_any(left: &str, right: &str) -> Ordering {
    let (left, right) = (units(left), units(right));
    let by = |key: fn(&Unit) -> u32| left.iter().map(key).cmp(right.iter().map(key));
    by(|unit| unit.letter)
        .then_with(|| by(|unit| unit.accent))
        .then_with(|| by(|unit| u32::from(unit.upper)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn orders_names_as_the_original() {
        let sorted = [
            "", "_a", "-a", "1", "10", "2", "a", "A", "ä", "a b", "a_b", "a-b", "ab", "aB", "Ab",
            "AB", "ab c", "ae", "e", "é", "f", "ss", "ß", "z", "ж", "Ж", "日本",
        ];
        for pair in sorted.windows(2) {
            assert_eq!(compare(pair[0], pair[1]), Ordering::Less, "{pair:?}");
            assert_eq!(compare(pair[1], pair[0]), Ordering::Greater, "{pair:?}");
        }
    }
}
