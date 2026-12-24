//! How well one word of a query fits a text (`matchToken` in `paletteSearch.ts`).

use super::text::{Field, has_letter, is_alnum, is_punctuation, units};

pub(super) const WHOLE_WORD: f64 = 1.0;
/// The start of a word, and more the more of it is typed.
pub(super) const WORD_START: f64 = 0.7;
const JOINED_WORDS: f64 = 0.6;
const TYPO: f64 = 0.45;
const MID_WORD: f64 = 0.3;

/// Words a query may hold that nothing has to match.
const FILLERS: [&str; 10] = [
    "a", "an", "and", "for", "in", "of", "on", "the", "to", "with",
];

/// One word of a query.
#[derive(Debug)]
pub(super) struct Token {
    pub text: Vec<u16>,
    pub filler: bool,
    has_letter: bool,
    /// It starts with punctuation, so it may stand anywhere.
    own_boundary: bool,
}

impl Token {
    pub fn new(word: &str) -> Self {
        let text = units(word);
        Self {
            filler: FILLERS.contains(&word),
            has_letter: has_letter(&text),
            own_boundary: text.first().is_some_and(|unit| is_punctuation(*unit)),
            text,
        }
    }

    pub fn len(&self) -> usize {
        self.text.len()
    }
}

/// What counts as a match beside the start of a word.
#[derive(Debug, Clone, Copy)]
pub(super) struct Leniency {
    pub typos: bool,
    /// "nightwatch" finds "night watch".
    pub joined: bool,
    pub mid_word: bool,
}

/// From 0 for no match to 1 for a whole word.
pub(super) fn score(field: &Field, token: &Token, allow: Leniency) -> f64 {
    let length = token.len();
    let mut best: f64 = 0.0;
    for (start, end) in field.find(&token.text) {
        if field.starts[start] || token.own_boundary {
            if field.ends_word(end) {
                return WHOLE_WORD;
            }
            let word = length + field.letters_from(end);
            best = best.max(WORD_START + (0.2 * length as f64) / word as f64);
        } else if allow.mid_word && length >= 4 && best == 0.0 {
            best = MID_WORD;
        }
    }
    if best > MID_WORD {
        return best;
    }
    if allow.joined && length >= 2 && joins_words(field, token) {
        return JOINED_WORDS;
    }
    if allow.typos && length >= 3 && token.has_letter && has_typo(field, token) {
        return TYPO;
    }
    best
}

/// Whether a word of the text is one slip away. The first letter has to be right, or swapped with
/// the second, and a short word may only have two letters swapped or miss one.
fn has_typo(field: &Field, token: &Token) -> bool {
    let wanted = token.text.as_slice();
    let length = wanted.len();
    let is_short = length <= 4;
    let (first, second) = (wanted[0], wanted[1]);
    let plain = field.accented.then(|| field.letters());
    let letters = plain.as_ref().map_or(&field.text, |(letters, _)| letters);
    let starts = field.starts.iter().enumerate();
    starts.filter(|(_, starts)| **starts).any(|(place, _)| {
        let start = plain.as_ref().map_or(place, |(_, places)| places[place]);
        let text = &letters[start..];
        let is_first_kept =
            text[0] == first || (length > 3 && text[0] == second && text.get(1) == Some(&first));
        if !is_first_kept {
            return false;
        }
        let rest = text[1..].iter().take_while(|unit| is_alnum(**unit)).count();
        let word = &text[..=rest];
        let is_near = |length: usize, swap_only: bool| {
            word.get(..length)
                .is_some_and(|word| is_one_edit_away(wanted, word, swap_only))
        };
        is_near(length, is_short)
            || (!is_short && is_near(length - 1, false))
            || is_near(length + 1, false)
    })
}

/// Whether at most one letter differs, is missing or is too many, or two neighbors are swapped.
/// With `swap_only` nothing but the swap counts, not even an equal word.
fn is_one_edit_away(left: &[u16], right: &[u16], swap_only: bool) -> bool {
    let same = left.iter().zip(right).take_while(|(l, r)| l == r).count();
    let (left, right) = (&left[same..], &right[same..]);
    let is_swap = left.len() == right.len()
        && left.len() > 1
        && left[0] == right[1]
        && left[1] == right[0]
        && left[2..] == right[2..];
    if is_swap || swap_only {
        return is_swap;
    }
    match left.len().cmp(&right.len()) {
        std::cmp::Ordering::Equal => left.is_empty() || left[1..] == right[1..],
        std::cmp::Ordering::Greater => left[1..] == *right,
        std::cmp::Ordering::Less => *left == right[1..],
    }
}

/// Whether the word is several words of the text written as one, the last of them perhaps cut.
fn joins_words(field: &Field, token: &Token) -> bool {
    let wanted = token.text.as_slice();
    let first_start = field.starts.iter().position(|starts| *starts);
    let starts = field.starts.iter().zip(&field.text).enumerate();
    starts
        .filter(|(_, (starts, unit))| **starts && **unit == wanted[0])
        .any(|(start, _)| {
            let Some(runs) = joined_runs(field, wanted, start) else {
                return false;
            };
            let length = |(start, end): (usize, usize)| field.plain(start, end).len();
            let Some((&last, earlier)) = runs.split_last() else {
                return false;
            };
            !earlier.is_empty()
                && (last.1 == field.word_end(last.0)
                    || length(last) >= 3
                    || Some(start) == first_start
                    || earlier.iter().all(|run| length(*run) >= 3))
        })
}

/// The words from `start` on that spell `wanted`; None when they do not.
fn joined_runs(field: &Field, wanted: &[u16], start: usize) -> Option<Vec<(usize, usize)>> {
    let prefix_end = |at: usize, rest: &[u16]| {
        let end = field.word_end(at);
        field
            .match_at(rest, at)
            .filter(|matched| rest.len() <= end - at && *matched <= end)
    };
    let mut runs = Vec::new();
    let mut at = start;
    let mut rest = wanted;
    while !rest.is_empty() {
        if field.text.get(at) != rest.first() {
            return None;
        }
        if let Some(end) = prefix_end(at, rest) {
            runs.push((at, end));
            break;
        }
        let end = field.word_end(at);
        rest = rest.strip_prefix(field.plain(at, end).as_slice())?;
        runs.push((at, end));
        at = end;
        // "dont" finds "don't": what follows the apostrophe does not start a word.
        let goes_on = field.text.get(at) == Some(&u16::from(b'\''))
            && at + 1 < field.len()
            && prefix_end(at + 1, rest).is_some();
        if goes_on {
            at += 1;
        } else {
            while at < field.len() && !field.starts[at] {
                at += 1;
            }
        }
    }
    Some(runs)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grade(text: &str, word: &str) -> f64 {
        let allow = Leniency {
            typos: true,
            joined: true,
            mid_word: true,
        };
        score(&Field::new(text), &Token::new(word), allow)
    }

    #[test]
    fn a_word_counts_by_how_much_of_it_is_typed() {
        assert_eq!(grade("Fix the login flow", "login"), WHOLE_WORD);
        assert!((grade("Fix the login flow", "log") - 0.82).abs() < 1e-9);
        assert_eq!(grade("Fix the relogin", "login"), MID_WORD);
        assert_eq!(grade("Fix the relogin", "log"), 0.0);
        assert_eq!(grade("Night watch", "nightwatch"), JOINED_WORDS);
        assert_eq!(grade("don't panic", "dont"), JOINED_WORDS);
        assert_eq!(grade("Cafe\u{301} menu", "cafe"), WHOLE_WORD);
    }

    #[test]
    fn one_slip_still_finds_the_word() {
        for (text, word) in [
            ("sidebar", "sidbear"),
            ("sidebar", "sidbar"),
            ("sidebar", "sidebaar"),
            ("sidebar", "isdebar"),
            ("login", "lgoi"),
            ("test", "tst"),
        ] {
            assert_eq!(grade(text, word), TYPO, "{word}");
        }
        for (text, word) in [("sidebar", "xidebar"), ("test", "text"), ("12345", "12346")] {
            assert_eq!(grade(text, word), 0.0, "{word}");
        }
    }
}
