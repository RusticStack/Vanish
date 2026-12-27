//! Which pairs and triples of letters each file holds, so a content search opens only the
//! files that can match. Filled from the files searches read and, after the first search,
//! by a background reader. A changed file is forgotten until it is read again.

use std::collections::HashMap;

use regex_syntax::ParserBuilder;
use regex_syntax::hir::{Hir, HirKind};

/// Printable ASCII with upper case folded onto lower; a tab counts as a space.
const LETTERS: u32 = 95;
const TRIGRAM_BUCKETS: usize = 61_440;
const BIGRAM_BUCKETS: usize = 4_096;
const BUCKETS: usize = TRIGRAM_BUCKETS + BIGRAM_BUCKETS;
const WORDS: usize = BUCKETS / 64;
/// Files past this many are not remembered and are always read.
const MAX_FILES: usize = 200_000;
/// Fewer unused posting ids than this are not worth a pass over the index.
const MIN_UNUSED: usize = 1024;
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
    Listed(Box<[u16]>),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum SigKind {
    Never,
    Always,
    Listed,
}

/// Reusable per-thread dedup bitset for [`signature_into`].
pub(crate) struct Scratch {
    bits: Box<[u64; WORDS]>,
    touched: Vec<u16>,
}

impl Default for Scratch {
    fn default() -> Self {
        Self {
            bits: Box::new([0_u64; WORDS]),
            touched: Vec::new(),
        }
    }
}

impl Scratch {
    #[inline]
    fn set(&mut self, bucket: u16) {
        let word = usize::from(bucket) / 64;
        let bit = 1_u64 << (usize::from(bucket) % 64);
        if self.bits[word] == 0 {
            self.touched.push(word as u16);
        }
        self.bits[word] |= bit;
    }

    #[inline]
    fn reset(&mut self) {
        for word in self.touched.drain(..) {
            self.bits[usize::from(word)] = 0;
        }
    }

    #[inline]
    fn drain_buckets(&mut self, out: &mut Vec<u16>) {
        out.clear();
        for word in self.touched.drain(..) {
            let word_idx = usize::from(word);
            let mut held = std::mem::replace(&mut self.bits[word_idx], 0);
            let base = word * 64;
            while held != 0 {
                out.push(base + held.trailing_zeros() as u16);
                held &= held - 1;
            }
        }
    }
}

#[inline]
fn pair_bucket(a: u8, b: u8) -> u16 {
    let hash = u32::from(a) * LETTERS + u32::from(b);
    let mixed = hash.wrapping_mul(0x9E37_79B1);
    (TRIGRAM_BUCKETS + (mixed >> 20) as usize) as u16
}

#[inline]
fn triple_bucket(a: u8, b: u8, c: u8) -> u16 {
    let hash = (u32::from(a) * LETTERS + u32::from(b)) * LETTERS + u32::from(c);
    let mixed = hash.wrapping_mul(0x9E37_79B1);
    ((u64::from(mixed) * TRIGRAM_BUCKETS as u64) >> 32) as u16
}

/// Collects the unique hashed trigram and bigram buckets of `bytes` in one pass.
pub(crate) fn signature_into(bytes: &[u8], scratch: &mut Scratch, out: &mut Vec<u16>) -> SigKind {
    // The searcher reads UTF-16 with a byte order mark as text.
    if bytes.starts_with(&[0xff, 0xfe]) || bytes.starts_with(&[0xfe, 0xff]) {
        return SigKind::Always;
    }
    if memchr::memchr(0, bytes).is_some() {
        return SigKind::Never;
    }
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
                scratch.reset();
                return SigKind::Always;
            }
            prev2 = NO_LETTER;
            prev1 = NO_LETTER;
            at += 1;
            continue;
        }
        let current = LETTER[usize::from(byte)];
        if current != NO_LETTER && prev1 != NO_LETTER {
            scratch.set(pair_bucket(prev1, current));
            if prev2 != NO_LETTER {
                scratch.set(triple_bucket(prev2, prev1, current));
            }
        }
        prev2 = prev1;
        prev1 = current;
        at += 1;
    }
    scratch.drain_buckets(out);
    SigKind::Listed
}

#[cfg(test)]
pub(crate) fn signature(bytes: &[u8]) -> Signature {
    let mut scratch = Scratch::default();
    let mut out = Vec::new();
    match signature_into(bytes, &mut scratch, &mut out) {
        SigKind::Never => Signature::Never,
        SigKind::Always => Signature::Always,
        SigKind::Listed => Signature::Listed(out.into_boxed_slice()),
    }
}

/// Emits trigrams for runs of 3+ ASCII letters, and a bigram for any exact 2-letter run.
fn literal_buckets(bytes: &[u8]) -> Vec<u16> {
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
pub(crate) type Required = Vec<Vec<u16>>;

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

#[derive(Default)]
struct Posting {
    last: u32,
    data: Vec<u8>,
}

impl Posting {
    #[inline]
    fn push(&mut self, id: u32) {
        push_varint(&mut self.data, id - self.last);
        self.last = id;
    }
}

#[inline]
fn push_varint(data: &mut Vec<u8>, mut value: u32) {
    while value >= 0x80 {
        data.push((value as u8) | 0x80);
        value >>= 7;
    }
    data.push(value as u8);
}

#[inline]
fn decode_posting(data: &[u8], out: &mut Vec<u32>) {
    out.clear();
    let mut id = 0_u32;
    let mut at = 0;
    while at < data.len() {
        let mut shift = 0;
        let mut delta = 0_u32;
        loop {
            let byte = data[at];
            at += 1;
            delta |= u32::from(byte & 0x7f) << shift;
            if byte & 0x80 == 0 {
                break;
            }
            shift += 7;
        }
        id = id.wrapping_add(delta);
        out.push(id);
    }
}

#[inline]
fn intersect_posting(data: &[u8], current: &[u32], out: &mut Vec<u32>) {
    out.clear();
    let Some(&max_id) = current.last() else {
        return;
    };
    let mut id = 0_u32;
    let mut at = 0;
    let mut cur_i = 0;
    while at < data.len() && cur_i < current.len() {
        let mut shift = 0;
        let mut delta = 0_u32;
        loop {
            let byte = data[at];
            at += 1;
            delta |= u32::from(byte & 0x7f) << shift;
            if byte & 0x80 == 0 {
                break;
            }
            shift += 7;
        }
        id = id.wrapping_add(delta);
        if id > max_id {
            break;
        }
        while cur_i < current.len() && current[cur_i] < id {
            cur_i += 1;
        }
        if cur_i < current.len() && current[cur_i] == id {
            out.push(id);
            cur_i += 1;
        }
    }
}

struct Slot {
    /// Goes up when the file changes, so that an older read is not kept.
    generation: u32,
    state: State,
    /// Monotonic posting id of the latest `Listed` snapshot (`0` when none).
    post_id: u32,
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
    /// Maps `post_id - 1` back to `slot`.
    id_to_slot: Vec<u32>,
    /// Sparse delta-varint posting lists indexed by bucket (`0..BUCKETS`).
    columns: Vec<Posting>,
    /// With this many posting ids it is time to look for ones no file uses any more.
    compact_at: usize,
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
                    post_id: 0,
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
            Signature::Never => self.store_buckets(place, SigKind::Never, None),
            Signature::Always => self.store_buckets(place, SigKind::Always, None),
            Signature::Listed(buckets) => {
                self.store_buckets(place, SigKind::Listed, Some(&buckets));
            }
        }
    }

    pub(crate) fn store_buckets(&mut self, place: Place, kind: SigKind, buckets: Option<&[u16]>) {
        let at = place.slot as usize;
        let Some(file) = self.files.get_mut(at) else {
            return;
        };
        if file.generation != place.generation {
            return;
        }
        match (kind, buckets) {
            (SigKind::Never, _) => {
                file.post_id = 0;
                file.state = State::Never;
            }
            (SigKind::Always, _) => {
                file.post_id = 0;
                file.state = State::Always;
            }
            (SigKind::Listed, Some(buckets)) => {
                if self.id_to_slot.len() >= self.compact_at {
                    self.compact();
                }
                let id = (self.id_to_slot.len() + 1) as u32;
                self.id_to_slot.push(place.slot);
                let file = &mut self.files[at];
                file.post_id = id;
                file.state = State::Listed;
                if self.columns.is_empty() {
                    self.columns.resize_with(BUCKETS, Posting::default);
                }
                for &bucket in buckets {
                    self.columns[usize::from(bucket)].push(id);
                }
            }
            (SigKind::Listed, None) => {
                file.post_id = 0;
                file.state = State::Always;
            }
        }
    }

    /// Every read of a changed file adds a posting id and leaves its old one behind. Once those
    /// outnumber the used ones they are dropped, so the index stays as large as its files.
    fn compact(&mut self) {
        let used = |file: &&Slot| file.state == State::Listed && file.post_id != 0;
        let used = self.files.iter().filter(used).count();
        self.compact_at = 2 * used + MIN_UNUSED;
        if self.id_to_slot.len() < self.compact_at {
            return;
        }
        let mut id_to_slot = Vec::with_capacity(used + 1);
        // The new id of each old one, 0 for those that go.
        let mut renumbered = vec![0_u32; self.id_to_slot.len()];
        for (index, &slot) in self.id_to_slot.iter().enumerate() {
            let file = &mut self.files[slot as usize];
            if file.state == State::Listed && file.post_id as usize == index + 1 {
                id_to_slot.push(slot);
                file.post_id = id_to_slot.len() as u32;
                renumbered[index] = file.post_id;
            }
        }
        self.id_to_slot = id_to_slot;
        let mut ids = Vec::new();
        for column in &mut self.columns {
            decode_posting(&column.data, &mut ids);
            *column = Posting::default();
            for &id in &ids {
                let id = renumbered[id as usize - 1];
                if id != 0 {
                    column.push(id);
                }
            }
        }
    }

    pub(crate) fn forget(&mut self, path: &str) {
        if let Some(&slot) = self.slots.get(path) {
            let file = &mut self.files[slot as usize];
            file.generation = file.generation.wrapping_add(1);
            file.state = State::Unknown;
            file.post_id = 0;
        }
    }

    pub(crate) fn clear(&mut self) {
        for file in &mut self.files {
            file.generation = file.generation.wrapping_add(1);
            file.state = State::Unknown;
            file.post_id = 0;
        }
        self.id_to_slot.clear();
        self.columns.clear();
        self.compact_at = 0;
    }

    /// The listed slots that hold what `required` asks; `None` when it asks nothing.
    pub(crate) fn candidates(&self, required: &Required) -> Option<Vec<u64>> {
        if required.iter().any(Vec::is_empty) {
            return None;
        }
        let words = self.files.len().div_ceil(64);
        let mut any = vec![0_u64; words];
        let mut current = Vec::new();
        let mut next = Vec::new();
        for alternative in required {
            let shortest = alternative.iter().copied().min_by_key(|&bucket| {
                self.columns
                    .get(usize::from(bucket))
                    .map_or(0, |col| col.data.len())
            })?;
            let Some(first_col) = self.columns.get(usize::from(shortest)) else {
                continue;
            };
            if first_col.data.is_empty() {
                continue;
            }
            decode_posting(&first_col.data, &mut current);
            for &bucket in alternative {
                if bucket == shortest {
                    continue;
                }
                let Some(col) = self.columns.get(usize::from(bucket)) else {
                    current.clear();
                    break;
                };
                if col.data.is_empty() {
                    current.clear();
                    break;
                }
                intersect_posting(&col.data, &current, &mut next);
                std::mem::swap(&mut current, &mut next);
                if current.is_empty() {
                    break;
                }
            }
            for &id in &current {
                if let Some(&slot) = self.id_to_slot.get(id.wrapping_sub(1) as usize)
                    && self
                        .files
                        .get(slot as usize)
                        .is_some_and(|file| file.state == State::Listed && file.post_id == id)
                {
                    let index = slot as usize;
                    any[index / 64] |= 1_u64 << (index % 64);
                }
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

    #[test]
    fn files_that_change_all_the_time_do_not_grow_the_index() {
        let mut grams = Grams::default();
        let store = |grams: &mut Grams, path: &str, text: &str| {
            grams.forget(path);
            let place = grams.place(path).unwrap();
            grams.store(place, signature(text.as_bytes()));
        };
        store(&mut grams, "still", "harbor");
        store(&mut grams, "gone", "lantern");
        grams.forget("gone");
        for round in 0..20 * MIN_UNUSED {
            let word = if round % 2 == 0 { "orchard" } else { "meadow" };
            store(&mut grams, "busy", word);
        }
        assert!(grams.id_to_slot.len() <= 2 * MIN_UNUSED);
        let bytes: usize = grams.columns.iter().map(|column| column.data.len()).sum();
        assert!(bytes <= 32 * MIN_UNUSED, "{bytes}");
        let mut finds = |path: &str, word: &str| {
            let place = grams.place(path).unwrap();
            let candidates = grams.candidates(&required(word, true));
            grams.may_match(place, candidates.as_deref())
        };
        assert!(finds("still", "harbor") && !finds("still", "meadow"));
        assert!(finds("busy", "meadow") && !finds("busy", "orchard"));
        // Not read again yet, so it may hold anything.
        assert!(finds("gone", "meadow"));
    }
}
