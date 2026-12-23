//! One request's usage as the logs report it, in the compact form the cache keeps.

use indexmap::IndexSet;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use vanish_contracts::UsageProviderKind;

/// The names a file's records share. Index 0 is the empty string.
pub(crate) type Strings = IndexSet<Box<str>>;

pub(crate) fn strings() -> Strings {
    Strings::from([Box::from("")])
}

pub(crate) fn intern(strings: &mut Strings, value: &str) -> u32 {
    let index = match strings.get_index_of(value) {
        Some(index) => index,
        None => strings.insert_full(value.into()).0,
    };
    u32::try_from(index).unwrap_or(0)
}

pub(crate) fn name(strings: &Strings, index: u32) -> &str {
    strings.get_index(index as usize).map_or("", |value| value)
}

/// Token counts of one request. No request reaches 2^32 tokens.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Totals {
    pub uncached: u32,
    pub cached: u32,
    pub cache_creation: u32,
    pub output: u32,
    pub reasoning: u32,
}

impl Totals {
    pub fn max(self, other: Self) -> Self {
        Self {
            uncached: self.uncached.max(other.uncached),
            cached: self.cached.max(other.cached),
            cache_creation: self.cache_creation.max(other.cache_creation),
            output: self.output.max(other.output),
            reasoning: self.reasoning.max(other.reasoning),
        }
    }
}

pub(crate) fn clamp_u32(value: u64) -> u32 {
    u32::try_from(value).unwrap_or(u32::MAX)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum Speed {
    #[default]
    Standard,
    Fast,
    Ultrafast,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Record {
    pub at_ms: i64,
    pub totals: Totals,
    /// The part of the cache writes with a 1-hour lifetime.
    pub cache_creation_1h: u32,
    pub cost: Option<f64>,
    /// Equal keys are copies of one request. 0 means the record has none.
    pub key: u64,
    pub model: u32,
    pub session: u32,
    /// The Codex turn whose service tier the log did not record; 0 when known.
    pub turn: u32,
    pub speed: Speed,
}

impl Record {
    /// A later copy of the same request: each channel keeps its maximum, the rest stays.
    pub fn merge(&mut self, copy: &Record) {
        merge_usage(
            (
                &mut self.totals,
                &mut self.cache_creation_1h,
                &mut self.cost,
            ),
            (copy.totals, copy.cache_creation_1h, copy.cost),
        );
    }
}

pub(crate) fn merge_usage(
    held: (&mut Totals, &mut u32, &mut Option<f64>),
    copy: (Totals, u32, Option<f64>),
) {
    *held.0 = held.0.max(copy.0);
    *held.1 = (*held.1).max(copy.1);
    *held.2 = match (*held.2, copy.2) {
        (Some(a), Some(b)) => Some(a.max(b)),
        (a, b) => a.or(b),
    };
}

/// A stable 64-bit identity of a request, never 0.
pub(crate) fn key(parts: &[&str]) -> u64 {
    let mut hash = Sha256::new();
    for part in parts {
        hash.update((part.len() as u64).to_le_bytes());
        hash.update(part.as_bytes());
    }
    let digest = hash.finalize();
    let mut bytes = [0; 8];
    bytes.copy_from_slice(&digest[..8]);
    u64::from_le_bytes(bytes).max(1)
}

pub(crate) fn provider_name(provider: UsageProviderKind) -> &'static str {
    match provider {
        UsageProviderKind::Claude => "claude",
        UsageProviderKind::Codex => "codex",
        UsageProviderKind::Antigravity => "antigravity",
    }
}
