//! Which pairs and triples of letters each file holds, so a content search opens only the
//! files that can match. Filled from the files searches read and, after the first search,
//! by a background reader. A changed file is forgotten until it is read again.

use std::collections::HashMap;

use regex_syntax::ParserBuilder;
use regex_syntax::hir::{Hir, HirKind};

/// Printable ASCII with upper case folded onto lower; a tab counts as a space.
const LETTERS: u32 = 95;
const TRIGRAM_BUCKETS: usize = 8192;
const BIGRAM_BUCKETS: usize = 2048;
const BUCKETS: usize = TRIGRAM_BUCKETS + BIGRAM_BUCKETS;
pub(crate) const WORDS: usize = BUCKETS.div_ceil(64);
/// Files past this many are not remembered and are always read.
const MAX_FILES: usize = 200_000;
/// A query is judged by at most this many alternatives.
const MAX_ALTERNATIVES: usize = 16;
const NO_LETTER: u8 = u8::MAX;

const fn letter_table() -> [u8; 256] {
    let mut table = [NO_LETTER; 256];
    table[b'\t' as usize] = 0;
    let mut byte = 0x20_u8;
    while byte <= 0x7e {
        let folded = if byte >= b'A' && byte <= b'Z' {
            byte + 32
        } else {
            byte
        };
        table[byte as usize] = folded - 0x20;
        byte += 1;
    }
    table
}

const LETTER: [u8; 256] = letter_table();

/// What one file's bytes say about it.
#[cfg(test)]
pub(crate) enum Signature {
    /// Binary: it can never match.
    Never,
    /// The letters cannot be trusted: read it every time.
    Always,
    Listed(Box<[u64; WORDS]>),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum SigKind {
    Never,
    Always,
    Listed,
}

#[inline]
fn pair_bucket(a: u8, b: u8) -> usize {
    let hash = u32::from(a) * LETTERS + u32::from(b);
    let mixed = hash.wrapping_mul(0x9E37_79B1);
    TRIGRAM_BUCKETS + (mixed >> 21) as usize
}

#[inline]
fn triple_bucket(a: u8, b: u8, c: u8) -> usize {
    let hash = (u32::from(a) * LETTERS + u32::from(b)) * LETTERS + u32::from(c);
    let mixed = hash.wrapping_mul(0x9E37_79B1);
    (mixed >> 19) as usize
}

/// Fills `out` with hashed trigram and bigram bits in one pass over `bytes`.
pub(crate) fn signature_into(bytes: &[u8], out: &mut [u64; WORDS]) -> SigKind {
    // The searcher reads UTF-16 with a byte order mark as text.
    if bytes.starts_with(&[0xff, 0xfe]) || bytes.starts_with(&[0xfe, 0xff]) {
        return SigKind::Always;
    }
    if memchr::memchr(0, bytes).is_some() {
        return SigKind::Never;
    }
    out.fill(0);
    let mut prev2 = NO_LETTER;
    let mut prev1 = NO_LETTER;
    let mut at = 0;
    while at < bytes.len() {
        let byte = bytes[at];
        if byte >= 0x80 {
            // Ignoring case, the Kelvin sign matches `k` and the long s matches `s`.
            if (byte == 0xe2 && bytes.get(at + 1..at + 3) == Some(&[0x84, 0xaa]))
                || (byte == 0xc5 && bytes.get(at + 1) == Some(&0xbf))
            {
                return SigKind::Always;
            }
            prev2 = NO_LETTER;
            prev1 = NO_LETTER;
            at += 1;
            continue;
        }
        let current = LETTER[usize::from(byte)];
        if current != NO_LETTER && prev1 != NO_LETTER {
            let pair = pair_bucket(prev1, current);
            out[pair / 64] |= 1_u64 << (pair % 64);
            if prev2 != NO_LETTER {
                let triple = triple_bucket(prev2, prev1, current);
                out[triple / 64] |= 1_u64 << (triple % 64);
            }
        }
        prev2 = prev1;
        prev1 = current;
        at += 1;
    }
    SigKind::Listed
}

#[cfg(test)]
pub(crate) fn signature(bytes: &[u8]) -> Signature {
    let mut out = Box::new([0_u64; WORDS]);
    match signature_into(bytes, &mut out) {
        SigKind::Never => Signature::Never,
        SigKind::Always => Signature::Always,
        SigKind::Listed => Signature::Listed(out),
    }
}

/// Emits trigrams for runs of 3+ ASCII letters, and a bigram for any exact 2-letter run.
fn literal_buckets(bytes: &[u8]) -> Vec<usize> {
    let mut buckets = Vec::new();
    let mut prev2 = NO_LETTER;
    let mut prev1 = NO_LETTER;
    let mut run = 0_usize;
    for &byte in bytes {
        let current = LETTER[usize::from(byte)];
        if current == NO_LETTER {
            if run == 2 {
                buckets.push(pair_bucket(prev2, prev1));
            }
            prev2 = NO_LETTER;
            prev1 = NO_LETTER;
            run = 0;
            continue;
        }
        if run >= 2 {
            buckets.push(triple_bucket(prev2, prev1, current));
        }
        prev2 = prev1;
        prev1 = current;
        run += 1;
    }
    if run == 2 {
        buckets.push(pair_bucket(prev2, prev1));
    }
    buckets.sort_unstable();
    buckets.dedup();
    buckets
}

/// Buckets a match must hold: one of the alternatives, each in full. An empty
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
        .flat_map(|left| {
            b.iter().map(|right| {
                let mut combined = [left.as_slice(), right].concat();
                combined.sort_unstable();
                combined.dedup();
                combined
            })
        })
        .collect()
}

fn needed(hir: &Hir) -> Required {
    match hir.kind() {
        HirKind::Literal(literal) => vec![literal_buckets(&literal.0)],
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
        return vec![literal_buckets(pattern.as_bytes())];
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
    pub slot: u32,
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

    #[inline]
    pub(crate) fn place_at(&self, slot: u32) -> Option<Place> {
        let file = self.files.get(slot as usize)?;
        Some(Place {
            slot,
            generation: file.generation,
            unread: file.state == State::Unknown,
        })
    }

    #[cfg(test)]
    pub(crate) fn store(&mut self, place: Place, signature: Signature) {
        match signature {
            Signature::Never => self.store_bits(place, SigKind::Never, None),
            Signature::Always => self.store_bits(place, SigKind::Always, None),
            Signature::Listed(set) => self.store_bits(place, SigKind::Listed, Some(&set)),
        }
    }

    pub(crate) fn store_bits(&mut self, place: Place, kind: SigKind, bits: Option<&[u64; WORDS]>) {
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
                if let Some(entry) = column.get_mut(word) {
                    *entry &= !bit;
                }
            }
            file.used = false;
        }
        file.state = match (kind, bits) {
            (SigKind::Never, _) => State::Never,
            (SigKind::Always, _) => State::Always,
            (SigKind::Listed, Some(set)) => {
                file.used = true;
                self.columns.resize_with(BUCKETS, Vec::new);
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
            (SigKind::Listed, None) => State::Always,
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
        let mut all = Vec::with_capacity(words);
        for alternative in required {
            let shortest = alternative
                .iter()
                .copied()
                .min_by_key(|&bucket| self.columns.get(bucket).map_or(0, Vec::len))?;
            let first_col = self.columns.get(shortest).map_or(&[][..], Vec::as_slice);
            if first_col.is_empty() {
                continue;
            }
            all.clear();
            all.extend_from_slice(first_col);
            for &bucket in alternative {
                if bucket == shortest {
                    continue;
                }
                let column = self.columns.get(bucket).map_or(&[][..], Vec::as_slice);
                if column.len() < all.len() {
                    all.truncate(column.len());
                }
                if all.is_empty() {
                    break;
                }
                for (bits, &held) in all.iter_mut().zip(column) {
                    *bits &= held;
                }
            }
            for (bits, &held) in any.iter_mut().zip(&all) {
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

    fn holds_bytes(bytes: &[u8], pattern: &str, literal: bool) -> bool {
        let mut grams = Grams::default();
        let Some(place) = grams.place("a") else {
            return false;
        };
        grams.store(place, signature(bytes));
        let candidates = grams.candidates(&required(pattern, literal));
        grams.may_match(place, candidates.as_deref())
    }

    fn holds(text: &str, pattern: &str, literal: bool) -> bool {
        holds_bytes(text.as_bytes(), pattern, literal)
    }

    #[test]
    fn only_files_that_can_match_are_read() {
        assert!(holds(
            "const WorkspaceEntries = 1",
            "workspaceentries",
            true
        ));
        assert!(!holds("const workspace = 1", "entries", true));
        assert!(holds("fn main() {}", "fn", true));
        assert!(!holds("let x = 1;", "fn", true));
        assert!(holds("ab\u{e9}cde", "ab\u{e9}cde", true));
        assert!(!holds("ab\u{e9}xyz", "ab\u{e9}cde", true));
        assert!(holds("TODO: fix", "TODO", true));
        assert!(!holds("to do list", "TODO", true));
        assert!(holds("useEffect(() => {})", r"use(Effect|Memo)\(", false));
        assert!(!holds("useState(1)", r"use(Effect|Memo)\(", false));
        assert!(holds("abbbc", "ab+c", false));
        assert!(holds("anything", r"\d{4}|x?", false));
        assert!(holds("\u{212a}elvin", "kelvin", true));
        assert!(holds("\u{17f}ample", "sample", true));
        assert!(holds_bytes(b"\xff\xfea\0b\0", "ab", true));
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
