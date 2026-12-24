//! Which parts of a message's excerpt a query found (`findSearchTokenRanges` in
//! `paletteSearch.ts`).

use unicode_normalization::UnicodeNormalization as _;
use unicode_segmentation::UnicodeSegmentation as _;

use super::subject::{is_exact, unquoted};
use super::text::{Field, fold_words, has_cjk, is_alnum, is_punctuation, is_space, units};

/// A stretch of an excerpt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Part {
    pub text: String,
    /// The query found this.
    pub hit: bool,
}

type Range = std::ops::Range<usize>;

/// An excerpt in parts. An accent or a joined emoji is never cut from its letter.
pub(super) fn parts(excerpt: &str, query: &str) -> Vec<Part> {
    let ranges = ranges(excerpt, query);
    let mut parts: Vec<Part> = Vec::new();
    let mut at = 0;
    for letter in excerpt.graphemes(true) {
        let end = at + letter.encode_utf16().count();
        let hit = ranges
            .iter()
            .any(|range| range.start < end && at < range.end);
        match parts.last_mut() {
            Some(last) if last.hit == hit => last.text.push_str(letter),
            _ => parts.push(Part {
                text: letter.to_owned(),
                hit,
            }),
        }
        at = end;
    }
    parts
}

fn ranges(excerpt: &str, query: &str) -> Vec<Range> {
    let typed: String = unquoted(query)
        .chars()
        .map(|c| if matches!(c, '‘' | '’') { '\'' } else { c })
        .nfc()
        .collect();
    let typed = typed.to_lowercase();
    let words: Vec<&str> = typed
        .split(is_space)
        .filter(|word| !word.is_empty())
        .collect();
    let exact = is_exact(query);
    let field = Field::new(excerpt);
    if exact && words.len() > 1 {
        return phrases(&field, &words);
    }
    words
        .into_iter()
        .filter(|word| {
            let letters = word.chars().count();
            letters >= 3 || (letters == 2 && has_cjk(word))
        })
        .flat_map(|word| word_ranges(&field, word, exact))
        .collect()
}

/// A folded word, and the same without accents that have no letter of their own.
fn spellings(word: &str) -> Vec<Vec<u16>> {
    let folded = units(&fold_words(word));
    let accents = 0x300..=0x36f;
    let bare: Vec<u16> = folded
        .iter()
        .copied()
        .filter(|unit| !accents.contains(unit))
        .collect();
    let mut spellings = vec![folded];
    if bare != spellings[0] {
        spellings.push(bare);
    }
    spellings.retain(|word| !word.is_empty());
    spellings
}

fn word_ranges(field: &Field, word: &str, exact: bool) -> Vec<Range> {
    /// A shorter word lights up only at the start of others.
    const FREE: usize = 4;
    let needs_start = word.chars().count() < FREE;
    let mut ranges = Vec::new();
    for word in spellings(word) {
        let is_free = is_punctuation(word[0]);
        let mut lit = 0;
        for (start, end) in field.find(&word) {
            let is_shown = if exact {
                starts_word(field, start) && ends_word(field, end)
            } else {
                !needs_start || is_free || field.starts[start]
            };
            if start >= lit && is_shown && !is_inside_id(field, start, end) {
                ranges.push(start..end);
                lit = end;
            }
        }
    }
    ranges
}

/// Every place where the words stand side by side.
fn phrases(field: &Field, words: &[&str]) -> Vec<Range> {
    let words: Vec<Vec<Vec<u16>>> = words.iter().map(|word| spellings(word)).collect();
    let mut ranges: Vec<Range> = Vec::new();
    let mut start = 0;
    while start < field.len() {
        let end = words
            .iter()
            .enumerate()
            .try_fold(start, |at, (index, word)| {
                let space = usize::from(index > 0);
                let is_apart = space == 0 || field.text.get(at) == Some(&u16::from(b' '));
                is_apart
                    .then(|| {
                        word.iter()
                            .find_map(|word| field.match_at(word, at + space))
                    })
                    .flatten()
            });
        match end.filter(|end| starts_word(field, start) && ends_word(field, *end)) {
            Some(end) => {
                ranges.push(start..end);
                start = end.max(start + 1);
            }
            None => start += 1,
        }
    }
    ranges
}

fn starts_word(field: &Field, at: usize) -> bool {
    field.starts[at] || is_punctuation(field.text[at])
}

fn ends_word(field: &Field, end: usize) -> bool {
    field.ends_word(field.skip_accents(end))
}

/// Whether a hit lies inside a commit hash or a similar id, where it means nothing.
fn is_inside_id(field: &Field, start: usize, end: usize) -> bool {
    const SHORTEST: usize = 7;
    let text = &field.text;
    let before = text[..start].iter().rev();
    let before = before.take_while(|unit| is_alnum(**unit)).count();
    if before == 0 {
        return false;
    }
    let after = text[end..]
        .iter()
        .take_while(|unit| is_alnum(**unit))
        .count();
    let word = &text[start - before..end + after];
    let digit = |unit: &u16| char::from_u32(u32::from(*unit)).filter(char::is_ascii_hexdigit);
    word.len() >= SHORTEST
        && word.iter().all(|unit| digit(unit).is_some())
        && word
            .iter()
            .filter_map(digit)
            .any(|digit| digit.is_ascii_digit())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn marked(excerpt: &str, query: &str) -> String {
        parts(excerpt, query)
            .into_iter()
            .map(|part| {
                if part.hit {
                    format!("[{}]", part.text)
                } else {
                    part.text
                }
            })
            .collect()
    }

    #[test]
    fn an_excerpt_shows_what_was_found() {
        for (excerpt, query, shown) in [
            (
                "The login page and relogin",
                "login",
                "The [login] page and re[login]",
            ),
            (
                "Fix the fixture prefix",
                "fix",
                "[Fix] the [fix]ture prefix",
            ),
            ("a login of", "a login", "a [login] of"),
            (
                "fix login, login fix",
                "\"login fix\"",
                "fix login, [login fix]",
            ),
            ("Café au lait", "cafe", "[Café] au lait"),
            ("Cafe\u{301} au lait", "cafe", "[Cafe\u{301}] au lait"),
            ("at 9fab12cd now", "fab1", "at 9fab12cd now"),
            ("nothing here", "else", "nothing here"),
        ] {
            assert_eq!(marked(excerpt, query), shown, "{query}");
        }
    }
}
