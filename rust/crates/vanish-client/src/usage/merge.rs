//! Adds up what several servers counted, each folder of transcripts once.

use std::collections::{HashMap, HashSet};

use indexmap::IndexMap;
use vanish_contracts::{
    UsageBucket, UsageCostSource, UsageProviderKind, UsageSource, UsageSourceFingerprint,
    UsageSourceStatus, UsageSummary, UsageTokenTotals,
};

use super::PROVIDERS;
use super::window::millis;
use crate::ServerKey;

/// Tokens by what they were. Thinking is part of the output.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Tokens {
    pub input: u64,
    pub cache_read: u64,
    pub cache_write: u64,
    pub output: u64,
    pub thinking: u64,
}

impl Tokens {
    #[must_use]
    pub fn all(self) -> u64 {
        self.input + self.cache_read + self.cache_write + self.output
    }

    fn add(&mut self, totals: &UsageTokenTotals) {
        self.input += totals.uncached_input_tokens;
        self.cache_read += totals.cached_input_tokens;
        self.cache_write += totals.cache_creation_tokens;
        self.output += totals.output_tokens;
        self.thinking += totals.reasoning_tokens;
    }
}

/// How sure it is what the cache saved.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Savings {
    #[default]
    Unavailable,
    Partial,
    Complete,
}

#[derive(Debug, Clone, Default)]
struct Saved {
    amount: f64,
    any: bool,
    priced: bool,
    unknown: bool,
}

impl Saved {
    fn add(&mut self, bucket: &UsageBucket) {
        self.any |= bucket.records > 0;
        let cached = bucket.totals.cached_input_tokens;
        if cached == 0 {
            return;
        }
        self.amount += bucket.cache_savings_usd;
        if let Some(priced) = bucket.priced_cached_input_tokens {
            self.priced |= priced > 0;
            self.unknown |= priced < cached;
            return;
        }
        // Older servers price only what they split by category.
        let known = bucket.unpriced_records == 0
            && match &bucket.category_cost_usd {
                None => bucket.cost_source == UsageCostSource::ModelPriced,
                Some(cost) => {
                    let split = cost.input + cost.cache_read + cost.cache_write + cost.output;
                    bucket.cost_usd - split < 1e-5
                }
            };
        self.priced |= known || bucket.cache_savings_usd != 0.0;
        self.unknown |= !known;
    }

    fn sureness(&self) -> Savings {
        match (self.any, self.unknown, self.priced) {
            (true, false, _) => Savings::Complete,
            (true, true, true) => Savings::Partial,
            _ => Savings::Unavailable,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub(crate) struct ProviderSum {
    pub cost: f64,
    pub tokens: u64,
    pub sessions: u64,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct ModelSum {
    pub cost: f64,
    pub tokens: Tokens,
    pub records: u64,
    pub unpriced_records: u64,
    pub unpriced_tokens: f64,
}

/// What one folder of transcripts holds, which is what one account left on one computer.
#[derive(Debug, Clone)]
pub(crate) struct FolderSum {
    pub provider: UsageProviderKind,
    pub server: ServerKey,
    pub path: String,
    pub cost: f64,
    pub tokens: u64,
    pub sessions: u64,
}

/// An hour or a day, by provider in the order of [`PROVIDERS`].
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct PeriodSum {
    pub cost: [f64; PROVIDERS.len()],
    pub tokens: [u64; PROVIDERS.len()],
}

#[derive(Debug, Clone, Default)]
pub(crate) struct Merged {
    pub cost: f64,
    pub tokens: Tokens,
    pub sessions: u64,
    pub records: u64,
    pub unpriced_records: u64,
    pub saved: f64,
    pub savings: Savings,
    /// By category: input, cache read, cache write, output.
    pub categories: [f64; 4],
    pub fast: f64,
    pub ultrafast: f64,
    pub premium: f64,
    pub providers: [ProviderSum; PROVIDERS.len()],
    pub models: IndexMap<(UsageProviderKind, String), ModelSum>,
    pub folders: IndexMap<String, FolderSum>,
    pub periods: Vec<PeriodSum>,
    /// Folders that another server read as well, as "server: folder".
    pub duplicates: Vec<String>,
}

/// One server's answer.
#[derive(Clone, Copy)]
pub(crate) struct Answer<'a> {
    pub server: &'a ServerKey,
    pub label: &'a str,
    pub summary: &'a UsageSummary,
}

/// What of the answers is wanted.
pub(crate) struct Wanted<'a> {
    pub hidden: &'a [UsageProviderKind],
    pub model: Option<(UsageProviderKind, &'a str)>,
    pub periods: usize,
}

pub(crate) fn place(provider: UsageProviderKind) -> usize {
    PROVIDERS
        .iter()
        .position(|one| *one == provider)
        .unwrap_or(0)
}

/// Tells which fingerprints name one folder.
///
/// Either the host, path and volume are the same, or the physical id is: a folder that Windows
/// reads itself and WSL reads through a mount has another path and volume there.
#[derive(Default)]
struct Identity {
    parents: HashMap<String, String>,
}

fn name_of(print: &UsageSourceFingerprint) -> String {
    let provider = print.provider.as_str();
    [
        &print.host_id,
        provider,
        &print.resolved_home_path,
        &print.volume_id,
    ]
    .join("\0")
}

impl Identity {
    fn learn(&mut self, print: &UsageSourceFingerprint) {
        let Some(id) = &print.physical_source_id else {
            return;
        };
        let named = self.root(name_of(print));
        let physical = self.root(format!("\0{}\0{id}", print.provider));
        if named != physical {
            self.parents.insert(named, physical);
        }
    }

    fn root(&self, mut name: String) -> String {
        while let Some(parent) = self.parents.get(&name) {
            name.clone_from(parent);
        }
        name
    }

    fn of(&self, print: &UsageSourceFingerprint) -> String {
        self.root(name_of(print))
    }
}

/// The reading of a folder that counts.
struct Owner {
    answer: usize,
    source: usize,
    sessions: u64,
}

/// The cell of a bucket: its time, provider and model.
type Cell<'a> = (&'a str, Option<&'a str>, UsageProviderKind, &'a str);

fn cell(bucket: &UsageBucket) -> Cell<'_> {
    let hour = bucket.hour_start.as_deref();
    (bucket.day.as_str(), hour, bucket.provider, &bucket.model)
}

fn buckets_of<'a>(
    summary: &'a UsageSummary,
    source: &'a UsageSource,
) -> impl Iterator<Item = (usize, &'a UsageBucket)> {
    let print = &source.fingerprint;
    let all = summary.sources.iter();
    let only = all
        .filter(|one| one.fingerprint.provider == print.provider)
        .count()
        == 1;
    let buckets = summary.buckets.iter().enumerate();
    buckets.filter(move |(_, bucket)| {
        bucket.provider == print.provider
            && match &bucket.source_path {
                Some(path) => *path == print.resolved_home_path,
                None => only,
            }
    })
}

/// Who counts for which folder, and which buckets of others count besides.
#[derive(Default)]
struct Claims {
    owners: HashMap<String, Owner>,
    extra: HashSet<(usize, usize)>,
    duplicates: Vec<String>,
}

fn read_at(answer: &Answer<'_>) -> i64 {
    millis(&answer.summary.read_at).unwrap_or(0)
}

impl Claims {
    fn new(answers: &[Answer<'_>], wanted: &Wanted<'_>, identity: &Identity) -> Self {
        let mut claims = Self::default();
        let mut order: Vec<usize> = (0..answers.len()).collect();
        order.sort_by(|a, b| {
            let (a, b) = (&answers[*a], &answers[*b]);
            read_at(b)
                .cmp(&read_at(a))
                .then_with(|| a.server.cmp(b.server))
        });
        let sources = |status| {
            order.iter().flat_map(move |at| {
                let sources = answers[*at].summary.sources.iter().enumerate();
                let sources = sources.filter(move |(_, source)| {
                    source.status == status && !wanted.hidden.contains(&source.fingerprint.provider)
                });
                sources.map(move |(index, source)| (*at, index, source))
            })
        };
        for status in [
            UsageSourceStatus::Ok,
            UsageSourceStatus::Partial,
            UsageSourceStatus::Failed,
        ] {
            for (answer, index, source) in sources(status) {
                let folder = identity.of(&source.fingerprint);
                if claims.owners.contains_key(&folder) {
                    let path = &source.fingerprint.resolved_home_path;
                    claims
                        .duplicates
                        .push(format!("{}: {path}", answers[answer].label));
                    continue;
                }
                let sessions = source.distinct_sessions;
                claims.owners.insert(
                    folder,
                    Owner {
                        answer,
                        source: index,
                        sessions,
                    },
                );
            }
        }
        let mut seen: HashMap<String, HashSet<Cell<'_>>> = HashMap::new();
        for (at, _, source) in sources(UsageSourceStatus::Partial) {
            claims.supplement(
                answers,
                at,
                source,
                identity.of(&source.fingerprint),
                &mut seen,
            );
        }
        claims
    }

    /// A newer reading that did not get to its end adds the cells the counted one lacks. Cells
    /// both have may overlap, so those are left alone.
    fn supplement<'a>(
        &mut self,
        answers: &[Answer<'a>],
        at: usize,
        source: &'a UsageSource,
        folder: String,
        seen: &mut HashMap<String, HashSet<Cell<'a>>>,
    ) {
        let Some(owner) = self.owners.get_mut(&folder) else {
            return;
        };
        let (own, counted) = (&answers[at], &answers[owner.answer]);
        let counted_source = &counted.summary.sources[owner.source];
        if counted_source.status != UsageSourceStatus::Ok
            || read_at(own) <= read_at(counted)
            // Another filter counts other records, so its cells are not missing ones.
            || own.summary.model_filter != counted.summary.model_filter
        {
            return;
        }
        let seen = seen.entry(folder).or_insert_with(|| {
            let buckets = buckets_of(counted.summary, counted_source);
            buckets.map(|(_, bucket)| cell(bucket)).collect()
        });
        let before = self.extra.len();
        for (index, bucket) in buckets_of(own.summary, source) {
            if seen.insert(cell(bucket)) {
                self.extra.insert((at, index));
            }
        }
        if self.extra.len() > before {
            owner.sessions = owner.sessions.max(source.distinct_sessions);
        }
    }
}

pub(crate) fn merge(
    answers: &[Answer<'_>],
    wanted: &Wanted<'_>,
    period_of: impl Fn(&UsageBucket) -> Option<usize>,
) -> Merged {
    let shown = |provider| !wanted.hidden.contains(&provider);
    let mut identity = Identity::default();
    for source in answers.iter().flat_map(|answer| &answer.summary.sources) {
        identity.learn(&source.fingerprint);
    }
    let claims = Claims::new(answers, wanted, &identity);
    let mut merged = Merged {
        periods: vec![PeriodSum::default(); wanted.periods],
        ..Merged::default()
    };
    let mut saved = Saved::default();
    for (at, answer) in answers.iter().enumerate() {
        // The folders of this answer by path, and whether this is the reading of them that counts.
        let mut folders: HashMap<(UsageProviderKind, &str), (String, bool)> = HashMap::new();
        for (index, source) in answer.summary.sources.iter().enumerate() {
            let print = &source.fingerprint;
            if source.status == UsageSourceStatus::Missing || !shown(print.provider) {
                continue;
            }
            let folder = identity.of(print);
            let owner = claims.owners.get(&folder);
            let owner = owner.filter(|owner| (owner.answer, owner.source) == (at, index));
            if let Some(owner) = owner {
                merged.sessions += owner.sessions;
                merged.providers[place(print.provider)].sessions += owner.sessions;
                let sum = merged.folders.entry(folder.clone());
                let sum = sum.or_insert_with(|| FolderSum::new(answer.server, print));
                sum.sessions += owner.sessions;
                // It may have been met first through a reading that only adds to it.
                sum.server.clone_from(answer.server);
                sum.path.clone_from(&print.resolved_home_path);
            }
            let known = folders.entry((print.provider, &print.resolved_home_path));
            let known = known.or_insert_with(|| (folder, false));
            known.1 |= owner.is_some();
        }
        for (index, bucket) in answer.summary.buckets.iter().enumerate() {
            let folder = match &bucket.source_path {
                Some(path) => folders.get(&(bucket.provider, path.as_str())),
                None => {
                    let mut own = folders.iter().filter(|(key, _)| key.0 == bucket.provider);
                    own.clone()
                        .find(|(_, folder)| folder.1)
                        .or_else(|| own.next())
                        .map(|(_, folder)| folder)
                }
            };
            let Some((folder, counts)) = folder else {
                continue;
            };
            if !counts && !claims.extra.contains(&(at, index)) {
                continue;
            }
            if wanted.model.is_some_and(|(provider, model)| {
                provider != bucket.provider || model != bucket.model
            }) {
                continue;
            }
            saved.add(bucket);
            merged.add(bucket, period_of(bucket));
            let print = || {
                let mut sources = answer.summary.sources.iter();
                sources.find(|source| identity.of(&source.fingerprint) == *folder)
            };
            if !merged.folders.contains_key(folder)
                && let Some(source) = print()
            {
                let sum = FolderSum::new(answer.server, &source.fingerprint);
                merged.folders.insert(folder.clone(), sum);
            }
            if let Some(sum) = merged.folders.get_mut(folder) {
                sum.cost += bucket.cost_usd;
                sum.tokens += tokens_of(bucket);
            }
        }
    }
    merged.saved = saved.amount;
    merged.savings = saved.sureness();
    merged.duplicates = claims.duplicates;
    merged
}

impl FolderSum {
    fn new(server: &ServerKey, print: &UsageSourceFingerprint) -> Self {
        Self {
            provider: print.provider,
            server: server.clone(),
            path: print.resolved_home_path.clone(),
            cost: 0.0,
            tokens: 0,
            sessions: 0,
        }
    }
}

fn tokens_of(bucket: &UsageBucket) -> u64 {
    let mut tokens = Tokens::default();
    tokens.add(&bucket.totals);
    tokens.all()
}

impl Merged {
    fn add(&mut self, bucket: &UsageBucket, period: Option<usize>) {
        let tokens = tokens_of(bucket);
        let provider = place(bucket.provider);
        self.cost += bucket.cost_usd;
        self.tokens.add(&bucket.totals);
        self.records += bucket.records;
        self.unpriced_records += bucket.unpriced_records;
        if let Some(cost) = &bucket.category_cost_usd {
            let parts = [cost.input, cost.cache_read, cost.cache_write, cost.output];
            for (sum, part) in self.categories.iter_mut().zip(parts) {
                *sum += part;
            }
        }
        self.fast += bucket.fast_cost_usd.unwrap_or(0.0);
        self.ultrafast += bucket.ultrafast_cost_usd.unwrap_or(0.0);
        self.premium += bucket.speed_premium_usd.unwrap_or(0.0);

        self.providers[provider].cost += bucket.cost_usd;
        self.providers[provider].tokens += tokens;

        let model = self
            .models
            .entry((bucket.provider, bucket.model.clone()))
            .or_default();
        model.cost += bucket.cost_usd;
        model.tokens.add(&bucket.totals);
        model.records += bucket.records;
        model.unpriced_records += bucket.unpriced_records;
        model.unpriced_tokens += match bucket.unpriced_tokens {
            Some(tokens) => tokens as f64,
            // Older servers do not say, so by the share of records.
            None if bucket.records > 0 => {
                tokens as f64 * bucket.unpriced_records as f64 / bucket.records as f64
            }
            None => 0.0,
        };

        if let Some(period) = period.and_then(|period| self.periods.get_mut(period)) {
            period.cost[provider] += bucket.cost_usd;
            period.tokens[provider] += tokens;
        }
    }
}
