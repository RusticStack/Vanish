//! Which pairs of letters each file holds, so a content search opens only the files
//! that can match. Filled from the files searches read and, after the first search,
//! by a background reader. A changed file is forgotten until it is read again.

use std::collections::HashMap;

use regex_syntax::ParserBuilder;
use regex_syntax::hir::{Hir, HirKind};

/// Printable ASCII with upper case folded onto lower; a tab counts as a space.
const LETTERS: usize = 95;
const PAIRS: usize = LETTERS * LETTERS;
const WORDS: usize = PAIRS.div_ceil(64);
/// Files past this many are not remembered and are always read.
const MAX_FILES: usize = 200_000;
/// A query is judged by at most this many alternatives.
const MAX_ALTERNATIVES: usize = 16;

/// What one file's bytes say about it.
pub(crate) enum Signature {
    /// Binary: it can never match.
    Never,
    /// The letters cannot be trusted: read it every time.
    Always,
    Pairs(Box<[u64; WORDS]>),
}

fn letter(byte: u8) -> Option<usize> {
    match byte {
        b'\t' => Some(0),
        0x20..=0x7e => Some(usize::from(byte.to_ascii_lowercase() - 0x20)),
        _ => None,
    }
}

fn pairs(bytes: &[u8]) -> impl Iterator<Item = usize> {
    bytes
        .array_windows::<2>()
        .filter_map(|&[a, b]| Some(letter(a)? * LETTERS + letter(b)?))
}

pub(crate) fn signature(bytes: &[u8]) -> Signature {
    // The searcher reads UTF-16 with a byte order mark as text.
    if bytes.starts_with(&[0xff, 0xfe]) || bytes.starts_with(&[0xfe, 0xff]) {
        return Signature::Always;
    }
    if memchr::memchr(0, bytes).is_some() {
        return Signature::Never;
    }
    // Ignoring case, the Kelvin sign matches `k` and the long s matches `s`.
    if memchr::memmem::find(bytes, "\u{212a}".as_bytes()).is_some()
        || memchr::memmem::find(bytes, "\u{17f}".as_bytes()).is_some()
    {
        return Signature::Always;
    }
    let mut set = Box::new([0_u64; WORDS]);
    for pair in pairs(bytes) {
        set[pair / 64] |= 1 << (pair % 64);
    }
    Signature::Pairs(set)
}

/// Pairs a match must hold: one of the alternatives, each in full. An empty
/// alternative asks for nothing.
pub(crate) type Required = Vec<Vec<usize>>;

fn anything() -> Required {
    vec![Vec::new()]
}

fn both(a: Required, b: Required) -> Required {
    if a.len() * b.len() > MAX_ALTERNATIVES {
        return a;
    }
    a.iter()
        .flat_map(|left| b.iter().map(|right| [left.as_slice(), right].concat()))
        .collect()
}

fn needed(hir: &Hir) -> Required {
    match hir.kind() {
        HirKind::Literal(literal) => vec![pairs(&literal.0).collect()],
        HirKind::Capture(capture) => needed(&capture.sub),
        HirKind::Repetition(repeat) if repeat.min > 0 => needed(&repeat.sub),
        HirKind::Concat(parts) => parts.iter().map(needed).fold(anything(), both),
        HirKind::Alternation(branches) => {
            let all: Required = branches.iter().flat_map(needed).collect();
            if all.len() > MAX_ALTERNATIVES || all.iter().any(Vec::is_empty) {
                anything()
            } else {
                all
            }
        }
        _ => anything(),
    }
}

pub(crate) fn required(pattern: &str, literal: bool) -> Required {
    if literal {
        return vec![pairs(pattern.as_bytes()).collect()];
    }
    // Parsed with case as written, so that letters stay letters; they are folded here.
    ParserBuilder::new()
        .utf8(false)
        .build()
        .parse(pattern)
        .map_or_else(|_| anything(), |hir| needed(&hir))
}

#[derive(Clone, Copy, PartialEq)]
enum State {
    Unknown,
    Never,
    Always,
    Listed,
}

struct Slot {
    /// Goes up when the file changes, so that an older read is not kept.
    generation: u32,
    state: State,
    /// Whether any column may hold a bit for this slot.
    used: bool,
}

/// A file's place, and whether it has to be read.
#[derive(Clone, Copy)]
pub(crate) struct Place {
    slot: u32,
    generation: u32,
    pub unread: bool,
}

#[derive(Default)]
pub(crate) struct Grams {
    slots: HashMap<Box<str>, u32>,
    files: Vec<Slot>,
    /// By pair: a bit for each slot. Empty until a file holds the pair.
    columns: Vec<Vec<u64>>,
    /// A background reader is at work.
    pub reading: bool,
}

impl Grams {
    /// The place of `path`, or `None` when there is no room to remember it.
    pub(crate) fn place(&mut self, path: &str) -> Option<Place> {
        let slot = match self.slots.get(path) {
            Some(&slot) => slot,
            None if self.files.len() < MAX_FILES => {
                let slot = u32::try_from(self.files.len()).unwrap_or(u32::MAX);
                self.files.push(Slot {
                    generation: 0,
                    state: State::Unknown,
                    used: false,
                });
                self.slots.insert(path.into(), slot);
                slot
            }
            None => return None,
        };
        let file = &self.files[slot as usize];
        Some(Place {
            slot,
            generation: file.generation,
            unread: file.state == State::Unknown,
        })
    }

    pub(crate) fn store(&mut self, place: Place, signature: Signature) {
        let at = place.slot as usize;
        let Some(file) = self.files.get_mut(at) else {
            return;
        };
        if file.generation != place.generation {
            return;
        }
        let (word, bit) = (at / 64, 1_u64 << (at % 64));
        if file.used {
            for column in &mut self.columns {
                if let Some(bits) = column.get_mut(word) {
                    *bits &= !bit;
                }
            }
            file.used = false;
        }
        file.state = match signature {
            Signature::Never => State::Never,
            Signature::Always => State::Always,
            Signature::Pairs(set) => {
                file.used = true;
                self.columns.resize_with(PAIRS, Vec::new);
                for (index, mut held) in set.iter().copied().enumerate() {
                    while held != 0 {
                        let column = &mut self.columns[index * 64 + held.trailing_zeros() as usize];
                        if column.len() <= word {
                            column.resize(word + 1, 0);
                        }
                        column[word] |= bit;
                        held &= held - 1;
                    }
                }
                State::Listed
            }
        };
    }

    pub(crate) fn forget(&mut self, path: &str) {
        if let Some(&slot) = self.slots.get(path) {
            let file = &mut self.files[slot as usize];
            file.generation = file.generation.wrapping_add(1);
            file.state = State::Unknown;
        }
    }

    pub(crate) fn clear(&mut self) {
        for file in &mut self.files {
            file.generation = file.generation.wrapping_add(1);
            file.state = State::Unknown;
        }
    }

    /// The listed slots that hold what `required` asks; `None` when it asks nothing.
    pub(crate) fn candidates(&self, required: &Required) -> Option<Vec<u64>> {
        if required.iter().any(Vec::is_empty) {
            return None;
        }
        let words = self.files.len().div_ceil(64);
        let mut any = vec![0; words];
        for alternative in required {
            let mut all = vec![u64::MAX; words];
            for &pair in alternative {
                let column = self.columns.get(pair).map_or(&[][..], Vec::as_slice);
                for (at, bits) in all.iter_mut().enumerate() {
                    *bits &= column.get(at).copied().unwrap_or(0);
                }
            }
            for (bits, held) in any.iter_mut().zip(all) {
                *bits |= held;
            }
        }
        Some(any)
    }

    pub(crate) fn may_match(&self, place: Place, candidates: Option<&[u64]>) -> bool {
        let at = place.slot as usize;
        match self.files.get(at).map(|file| file.state) {
            Some(State::Never) => false,
            Some(State::Listed) => candidates.is_none_or(|bits| {
                bits.get(at / 64)
                    .is_some_and(|word| word & (1 << (at % 64)) != 0)
            }),
            _ => true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn holds(text: &str, pattern: &str, literal: bool) -> bool {
        let mut grams = Grams::default();
        let Some(place) = grams.place("a") else {
            return false;
        };
        grams.store(place, signature(text.as_bytes()));
        let candidates = grams.candidates(&required(pattern, literal));
        grams.may_match(place, candidates.as_deref())
    }

    #[test]
    fn only_files_that_can_match_are_read() {
        assert!(holds(
            "const WorkspaceEntries = 1",
            "workspaceentries",
            true
        ));
        assert!(!holds("const workspace = 1", "entries", true));
        assert!(holds("useEffect(() => {})", r"use(Effect|Memo)\(", false));
        assert!(!holds("useState(1)", r"use(Effect|Memo)\(", false));
        assert!(holds("abbbc", "ab+c", false));
        assert!(holds("anything", r"\d{4}|x?", false));
        assert!(holds("\u{212a}elvin", "kelvin", true));
        assert!(!holds("nul\0byte", "byte", true));
    }

    #[test]
    fn a_changed_file_is_read_again() {
        let mut grams = Grams::default();
        let Some(place) = grams.place("a") else {
            return;
        };
        grams.forget("a");
        grams.store(place, signature(b"old"));
        let candidates = grams.candidates(&required("new", true));
        assert!(grams.may_match(place, candidates.as_deref()));
    }
}
