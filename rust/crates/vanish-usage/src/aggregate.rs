//! Turns records into the buckets of one summary, counting each request once.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use indexmap::IndexMap;
use jiff::tz::TimeZone;
use vanish_contracts::{
    UsageBucket, UsageDay, UsageModelFilter, UsageModelSelector, UsageProviderKind, UsageThread,
    UsageThreadModel, UsageTokenTotals,
};

use crate::antigravity;
use crate::pricing::{self, ModelRate, Priced, RateTable, Source};
use crate::records::{Speed, Totals, merge_usage, provider_name};
use crate::service::Chat;
use crate::time;

const HOUR_MS: i64 = 60 * 60 * 1000;

/// A record with its names, borrowed from whatever holds it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct View<'a> {
    pub provider: UsageProviderKind,
    pub at_ms: i64,
    pub model: &'a str,
    pub session: &'a str,
    pub totals: Totals,
    pub cache_creation_1h: u32,
    pub cost: Option<f64>,
    pub speed: Speed,
    /// 0 means the record has no copies.
    pub key: u64,
}

/// The wall clock of the summary's window.
#[derive(Debug)]
pub(crate) struct Window {
    pub zone: TimeZone,
    pub since_day: i32,
    pub until_day: i32,
    /// The exact bounds of an hourly window.
    pub hours: Option<(i64, i64)>,
}

impl Window {
    /// All of the time.
    pub fn all() -> Self {
        Self {
            zone: TimeZone::UTC,
            since_day: i32::MIN,
            until_day: i32::MAX,
            hours: None,
        }
    }

    pub fn contains(&self, at_ms: i64) -> bool {
        match self.hours {
            Some((since, until)) => at_ms >= since && at_ms < until,
            None => time::day_of(&self.zone, at_ms)
                .is_some_and(|day| day >= self.since_day && day <= self.until_day),
        }
    }
}

/// Cycles are dropped and chains are followed to their end.
pub(crate) fn resolve_aliases(aliases: &IndexMap<String, String>) -> IndexMap<String, String> {
    aliases
        .keys()
        .filter_map(|model| {
            let mut target = model;
            let mut steps = 0;
            while let Some(next) = aliases.get(target) {
                target = next;
                steps += 1;
                if steps > aliases.len() {
                    return None;
                }
            }
            Some((model.clone(), target.clone()))
        })
        .collect()
}

/// Matches original ids, so an alias cannot pull excluded usage into a kept model.
fn keeps(filter: Option<&UsageModelFilter>, provider: UsageProviderKind, model: &str) -> bool {
    let Some(filter) = filter else { return true };
    let model = model.trim();
    let matches = |selector: &UsageModelSelector| {
        selector.model == model
            && selector
                .provider
                .as_deref()
                .is_none_or(|wanted| wanted == provider_name(provider))
    };
    filter
        .include
        .as_ref()
        .is_none_or(|include| include.iter().any(matches))
        && !filter
            .exclude
            .as_ref()
            .is_some_and(|exclude| exclude.iter().any(matches))
}

fn canonical_selectors(selectors: &[UsageModelSelector]) -> Vec<UsageModelSelector> {
    let mut keyed: Vec<(Vec<u16>, &UsageModelSelector)> = selectors
        .iter()
        .map(|selector| {
            let key = serde_json::json!([selector.provider, selector.model]).to_string();
            (key.encode_utf16().collect(), selector)
        })
        .collect();
    keyed.sort_by(|a, b| a.0.cmp(&b.0));
    keyed.dedup_by(|a, b| a.0 == b.0);
    keyed
        .into_iter()
        .map(|(_, selector)| selector.clone())
        .collect()
}

/// Equal filters get one form, so clients can compare the echoed one.
pub(crate) fn canonical_filter(filter: Option<&UsageModelFilter>) -> Option<UsageModelFilter> {
    let filter = filter?;
    let include = filter.include.as_deref().map(canonical_selectors);
    let exclude = filter
        .exclude
        .as_deref()
        .filter(|exclude| !exclude.is_empty())
        .map(canonical_selectors);
    (include.is_some() || exclude.is_some()).then_some(UsageModelFilter { include, exclude })
}

/// Which chat a session belongs to.
pub(crate) struct Chats<'a> {
    chats: &'a [Chat],
    by_session: HashMap<&'a str, usize>,
    /// What none of the chats used does not count.
    alone: bool,
}

impl<'a> Chats<'a> {
    pub fn new(chats: &'a [Chat], alone: bool) -> Self {
        let by_session = chats.iter().enumerate().flat_map(|(at, chat)| {
            let sessions = chat.sessions.iter();
            sessions.map(move |session| (session.as_str(), at))
        });
        Self {
            by_session: by_session.collect(),
            chats,
            alone,
        }
    }

    pub fn holds(&self, session: &str) -> bool {
        self.by_session.contains_key(session)
    }

    fn of(&self, record: &View<'_>) -> Option<usize> {
        let at = *self.by_session.get(record.session)?;
        let since = self.chats.get(at)?.since_ms;
        since
            .is_none_or(|since| record.at_ms >= since)
            .then_some(at)
    }
}

pub(crate) struct Prices<'a> {
    pub rates: &'a RateTable,
    pub overrides: &'a RateTable,
    pub aliases: &'a IndexMap<String, String>,
}

impl<'a> Prices<'a> {
    /// The model a record is shown as.
    pub fn shown(&self, model: &'a str) -> &'a str {
        self.aliases.get(model).map_or(model, String::as_str)
    }

    /// The price of a model, and whether the user set it.
    fn resolve(&self, provider: UsageProviderKind, model: &str) -> (Option<Arc<ModelRate>>, bool) {
        let alias = self.aliases.get(model);
        let shown = alias.map_or(model, String::as_str);
        if let Some(rate) = self.overrides.get(shown.trim()) {
            return (Some(rate.clone()), true);
        }
        let listed = pricing::lookup(self.rates, shown);
        // Antigravity records its own model ids; the table knows them by another name.
        let renamed = (provider == UsageProviderKind::Antigravity)
            .then(|| antigravity::rate_model(shown))
            .and_then(|name| pricing::lookup(self.rates, &name));
        let rate = if alias.is_some() {
            listed.or(renamed)
        } else {
            renamed.or(listed)
        };
        (rate.cloned(), false)
    }

    /// The name this record is priced by when the user has not set its price.
    pub fn rate_name(&self, provider: UsageProviderKind, model: &str) -> Option<String> {
        let alias = self.aliases.get(model);
        let shown = alias.map_or(model, String::as_str);
        if self.overrides.contains_key(shown.trim()) {
            return None;
        }
        Some(match (alias, provider) {
            (None, UsageProviderKind::Antigravity) => antigravity::rate_model(shown),
            _ => shown.to_owned(),
        })
    }
}

#[derive(Default)]
struct Bucket<'a> {
    totals: [u64; 5],
    cost: f64,
    cache_savings: f64,
    priced_cached: u64,
    categories: Option<[f64; 4]>,
    fast_cost: f64,
    ultrafast_cost: f64,
    speed_premium: f64,
    records: u64,
    unpriced_records: u64,
    unpriced_tokens: u64,
    reported_records: u64,
    sessions: HashSet<&'a str>,
}

impl Bucket<'_> {
    fn totals(&self) -> UsageTokenTotals {
        let [uncached, cached, cache_creation, output, reasoning] = self.totals;
        UsageTokenTotals {
            uncached_input_tokens: uncached,
            cached_input_tokens: cached,
            cache_creation_tokens: cache_creation,
            output_tokens: output,
            reasoning_tokens: reasoning,
        }
    }

    fn add(&mut self, record: &View<'_>, priced: Priced) {
        let totals = record.totals;
        let counts = [
            totals.uncached,
            totals.cached,
            totals.cache_creation,
            totals.output,
            totals.reasoning,
        ];
        for (sum, count) in self.totals.iter_mut().zip(counts) {
            *sum += u64::from(count);
        }
        self.cost += priced.cost;
        if let Some(add) = priced.categories {
            let sum = self.categories.get_or_insert([0.0; 4]);
            for (sum, add) in sum.iter_mut().zip(add) {
                *sum += add;
            }
        }
        match record.speed {
            Speed::Fast => self.fast_cost += priced.cost,
            Speed::Ultrafast => self.ultrafast_cost += priced.cost,
            Speed::Standard => {}
        }
        self.speed_premium += priced.speed_premium;
        if let Some(savings) = priced.cache_savings {
            self.cache_savings += savings;
            self.priced_cached += u64::from(totals.cached);
        }
        self.records += 1;
        match priced.source {
            Source::Unpriced => {
                self.unpriced_records += 1;
                // Reasoning is part of output.
                self.unpriced_tokens += counts[..4].iter().map(|c| u64::from(*c)).sum::<u64>();
            }
            Source::Reported => self.reported_records += 1,
            Source::Model => {}
        }
    }
}

/// day, hour start (`i64::MIN` for days), provider, model, source.
type BucketKey<'a> = (i32, i64, &'static str, &'a str, usize);

struct Held<'a> {
    record: View<'a>,
    /// The model as the log wrote it, before aliases.
    model: &'a str,
    /// `None` when the first copy fell outside the window.
    bucket: Option<usize>,
}

pub(crate) struct Aggregator<'a> {
    window: &'a Window,
    prices: &'a Prices<'a>,
    filter: Option<&'a UsageModelFilter>,
    chats: &'a Chats<'a>,
    buckets: IndexMap<BucketKey<'a>, (UsageProviderKind, Bucket<'a>)>,
    /// By chat, provider and model.
    by_chat: ByChat<'a>,
    keyed: IndexMap<u64, Held<'a>>,
    rates: HashMap<(&'static str, &'a str), Found>,
}

/// A model's rate, and whether the user set it.
type Found = (Option<Arc<ModelRate>>, bool);

impl<'a> Aggregator<'a> {
    pub fn new(
        window: &'a Window,
        prices: &'a Prices<'a>,
        filter: Option<&'a UsageModelFilter>,
        chats: &'a Chats<'a>,
    ) -> Self {
        Self {
            window,
            prices,
            filter,
            chats,
            buckets: IndexMap::new(),
            by_chat: IndexMap::new(),
            keyed: IndexMap::new(),
            rates: HashMap::new(),
        }
    }

    /// Whether the record counts here. `source` indexes the paths given to [`Self::finish`].
    pub fn add(&mut self, mut record: View<'a>, source: usize) -> bool {
        let original = record.model;
        if !keeps(self.filter, record.provider, original)
            || (self.chats.alone && self.chats.of(&record).is_none())
        {
            return false;
        }
        record.model = self.prices.shown(original);
        if record.key != 0
            && let Some(held) = self.keyed.get_mut(&record.key)
        {
            if held.bucket.is_some() {
                // A fork's transcript starts with a copy of another chat's, and may come first.
                if self.chats.of(&held.record).is_none() && self.chats.of(&record).is_some() {
                    held.record.session = record.session;
                }
                merge_usage(
                    (
                        &mut held.record.totals,
                        &mut held.record.cache_creation_1h,
                        &mut held.record.cost,
                    ),
                    (record.totals, record.cache_creation_1h, record.cost),
                );
            }
            return false;
        }
        let bucket = self.place(&record, source);
        if record.key != 0 {
            self.keyed.insert(
                record.key,
                Held {
                    record,
                    model: original,
                    bucket,
                },
            );
        }
        let Some(bucket) = bucket else {
            return false;
        };
        // Keyed usage is counted in `finish`, once all its copies are merged.
        if record.key == 0 {
            self.accumulate(bucket, &record, original);
        }
        if !record.session.is_empty()
            && let Some((_, (_, held))) = self.buckets.get_index_mut(bucket)
        {
            held.sessions.insert(record.session);
        }
        true
    }

    fn place(&mut self, record: &View<'a>, source: usize) -> Option<usize> {
        if let Some((since, until)) = self.window.hours
            && (record.at_ms < since || record.at_ms >= until)
        {
            return None;
        }
        let day = time::day_of(&self.window.zone, record.at_ms)?;
        let hour = match self.window.hours {
            Some((since, _)) => since + (record.at_ms - since) / HOUR_MS * HOUR_MS,
            None => {
                if day < self.window.since_day || day > self.window.until_day {
                    return None;
                }
                i64::MIN
            }
        };
        let key = (
            day,
            hour,
            provider_name(record.provider),
            record.model,
            source,
        );
        let entry = self.buckets.entry(key);
        let index = entry.index();
        entry.or_insert_with(|| (record.provider, Bucket::default()));
        Some(index)
    }

    fn accumulate(&mut self, bucket: usize, record: &View<'a>, original: &'a str) {
        let (rate, is_override) = self
            .rates
            .entry((provider_name(record.provider), original))
            .or_insert_with(|| self.prices.resolve(record.provider, original));
        let priced = pricing::price(
            rate.as_deref(),
            *is_override,
            record.speed,
            record.totals,
            record.cache_creation_1h,
            record.cost,
        );
        if let Some((_, (_, held))) = self.buckets.get_index_mut(bucket) {
            held.add(record, priced);
        }
        if let Some(chat) = self.chats.of(record) {
            let key = (chat, provider_name(record.provider), record.model);
            let held = self.by_chat.entry(key);
            let held = held.or_insert_with(|| (record.provider, Bucket::default()));
            held.1.add(record, priced);
        }
    }

    /// `sources` are the folders the records came from.
    pub fn finish(mut self, sources: &[String]) -> (Vec<UsageBucket>, Vec<UsageThread>) {
        for (_, held) in std::mem::take(&mut self.keyed) {
            if let Some(bucket) = held.bucket {
                self.accumulate(bucket, &held.record, held.model);
            }
        }
        let threads = threads(self.chats.chats, self.by_chat);
        let mut buckets: Vec<_> = self.buckets.into_iter().collect();
        buckets.sort_by(|a, b| (a.0.0, a.0.1, a.0.2, a.0.3).cmp(&(b.0.0, b.0.1, b.0.2, b.0.3)));
        let some = |value: f64| (value != 0.0).then_some(value);
        let buckets = buckets
            .into_iter()
            .filter_map(|((day, hour, _, model, source), (provider, bucket))| {
                let totals = bucket.totals();
                let cached = totals.cached_input_tokens;
                let source_path = sources.get(source).filter(|path| !path.is_empty());
                let cost_source = if bucket.unpriced_records == bucket.records {
                    Source::Unpriced
                } else if bucket.reported_records == bucket.records {
                    Source::Reported
                } else {
                    Source::Model
                };
                Some(UsageBucket {
                    day: UsageDay::new(time::day_text(day)).ok()?,
                    hour_start: (hour != i64::MIN).then(|| time::iso(hour)),
                    provider,
                    model: model.to_owned(),
                    source_path: source_path.cloned(),
                    totals,
                    cost_usd: bucket.cost,
                    cache_savings_usd: bucket.cache_savings,
                    priced_cached_input_tokens: (cached > 0).then_some(bucket.priced_cached),
                    category_cost_usd: bucket
                        .categories
                        .map(|values| pricing::category_cost(values.map(round))),
                    fast_cost_usd: some(round(bucket.fast_cost)),
                    ultrafast_cost_usd: some(round(bucket.ultrafast_cost)),
                    speed_premium_usd: some(round(bucket.speed_premium)),
                    cost_source: cost_source.wire(),
                    records: bucket.records,
                    unpriced_records: bucket.unpriced_records,
                    unpriced_tokens: Some(bucket.unpriced_tokens),
                    sessions: bucket.sessions.len() as u64,
                })
            })
            .collect();
        (buckets, threads)
    }
}

fn round(value: f64) -> f64 {
    (value * 1e6 + 0.5).floor() / 1e6
}

type ByChat<'a> = IndexMap<(usize, &'static str, &'a str), (UsageProviderKind, Bucket<'a>)>;

/// The chats that used something, in the order they came in.
fn threads(chats: &[Chat], used: ByChat<'_>) -> Vec<UsageThread> {
    let mut models: Vec<Vec<UsageThreadModel>> = vec![Vec::new(); chats.len()];
    for ((chat, _, model), (provider, bucket)) in used {
        if let Some(models) = models.get_mut(chat) {
            models.push(UsageThreadModel {
                provider,
                model: model.to_owned(),
                totals: bucket.totals(),
                cost_usd: round(bucket.cost),
                records: bucket.records,
                unpriced_records: bucket.unpriced_records,
            });
        }
    }
    let chats = chats.iter().zip(models);
    chats
        .filter(|(_, models)| !models.is_empty())
        .map(|(chat, models)| UsageThread {
            thread_id: chat.thread_id.clone(),
            title: chat.title.clone(),
            models,
        })
        .collect()
}
