//! Per-token prices from LiteLLM's table and the user's own, and what one request costs.

use std::collections::HashSet;
use std::sync::Arc;

use indexmap::IndexMap;
use serde_json::{Map, Value};
use vanish_contracts::{UsageCategoryCost, UsageCostSource, UsageModelPriceOverride};

use crate::records::{Speed, Totals};

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct TokenRates {
    pub input: f64,
    pub output: f64,
    /// Unknown when unpublished: cost uses the input price, savings stay unknown.
    pub cache_read: Option<f64>,
    pub cache_write: f64,
    /// Cache writes with a 1-hour lifetime.
    pub cache_write_1h: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct SpeedRates {
    pub standard: TokenRates,
    pub fast: Option<TokenRates>,
    pub ultrafast: Option<TokenRates>,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ModelRate {
    pub rates: SpeedRates,
    /// A request whose prompt is over the threshold bills every token at that tier.
    /// Highest threshold first.
    pub tiers: Vec<(u64, SpeedRates)>,
}

pub(crate) type RateTable = IndexMap<String, Arc<ModelRate>>;

// LiteLLM prefixes of the model makers' own APIs; their price beats a reseller's for a bare name.
const FIRST_PARTY: [&str; 10] = [
    "anthropic",
    "deepseek",
    "gemini",
    "meta",
    "minimax",
    "mistral",
    "moonshot",
    "openai",
    "xai",
    "zai",
];

// Placeholders are unbilled; a bare family name does not say which generation it is.
const UNPRICEABLE: [&str; 6] = [
    "<synthetic>",
    "synthetic",
    "opus",
    "sonnet",
    "haiku",
    "fable",
];

pub(crate) fn override_rates(overrides: &IndexMap<String, UsageModelPriceOverride>) -> RateTable {
    overrides
        .iter()
        .map(|(model, prices)| {
            let input = prices.input_cost_per_million_tokens;
            let per_token = |price: f64| price / 1_000_000.0;
            let write = per_token(prices.cache_write_cost_per_million_tokens.unwrap_or(input));
            let standard = TokenRates {
                input: per_token(input),
                output: per_token(prices.output_cost_per_million_tokens),
                cache_read: Some(per_token(
                    prices.cache_read_cost_per_million_tokens.unwrap_or(input),
                )),
                cache_write: write,
                cache_write_1h: write,
            };
            let rate = ModelRate {
                rates: SpeedRates {
                    standard,
                    fast: None,
                    ultrafast: None,
                },
                tiers: Vec::new(),
            };
            (model.trim().to_owned(), Arc::new(rate))
        })
        .collect()
}

// Missing cache write rates fall back to input pricing (1-hour to 5-minute).
fn token_rates(
    entry: &Map<String, Value>,
    suffix: &str,
    standard: Option<TokenRates>,
    output_fallback: Option<f64>,
) -> Option<TokenRates> {
    let field = |name: &str| {
        entry
            .get(&format!("{name}{suffix}"))
            .and_then(Value::as_f64)
    };
    let input = field("input_cost_per_token")?;
    let output = field("output_cost_per_token").or(output_fallback)?;
    let scaled = standard.filter(|standard| standard.input > 0.0);
    let cache_read = field("cache_read_input_token_cost")
        .or_else(|| scaled.and_then(|s| Some(s.cache_read? / s.input * input)));
    let cache_write = field("cache_creation_input_token_cost")
        .or_else(|| scaled.map(|s| s.cache_write / s.input * input))
        .unwrap_or(input);
    let cache_write_1h = field("cache_creation_input_token_cost_above_1hr")
        .or_else(|| scaled.map(|s| s.cache_write_1h / s.input * input))
        .unwrap_or(cache_write);
    Some(TokenRates {
        input,
        output,
        cache_read,
        cache_write,
        cache_write_1h,
    })
}

fn speed_rates(entry: &Map<String, Value>, standard: TokenRates, suffix: &str) -> SpeedRates {
    let multiple = entry
        .get("provider_specific_entry")
        .and_then(|specific| specific.get("fast"))
        .and_then(Value::as_f64)
        .filter(|multiple| *multiple > 0.0);
    let fast = match multiple {
        Some(multiple) => Some(TokenRates {
            input: standard.input * multiple,
            output: standard.output * multiple,
            cache_read: standard.cache_read.map(|rate| rate * multiple),
            cache_write: standard.cache_write * multiple,
            cache_write_1h: standard.cache_write_1h * multiple,
        }),
        None => token_rates(entry, &format!("{suffix}_priority"), Some(standard), None),
    };
    SpeedRates {
        standard,
        fast,
        ultrafast: token_rates(entry, &format!("{suffix}_ultrafast"), Some(standard), None),
    }
}

/// The `N` of `input_cost_per_token_above_Nk_tokens`, with or without a speed suffix.
fn tier_threshold(key: &str) -> Option<&str> {
    let rest = key.strip_prefix("input_cost_per_token_above_")?;
    let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
    let (number, tail) = rest.split_at(digits);
    let tail = tail.strip_prefix("k_tokens")?;
    ((1..=7).contains(&digits) && matches!(tail, "" | "_priority" | "_ultrafast")).then_some(number)
}

// What a tier leaves out falls back to the base rates.
fn context_tiers(entry: &Map<String, Value>, base: TokenRates) -> Vec<(u64, SpeedRates)> {
    let mut seen = HashSet::new();
    let mut tiers: Vec<(u64, SpeedRates)> = entry
        .keys()
        .filter_map(|key| tier_threshold(key))
        .filter(|threshold| seen.insert(*threshold))
        .filter_map(|threshold| {
            let suffix = format!("_above_{threshold}k_tokens");
            let standard =
                token_rates(entry, &suffix, Some(base), Some(base.output)).unwrap_or(base);
            Some((
                threshold.parse::<u64>().ok()? * 1000,
                speed_rates(entry, standard, &suffix),
            ))
        })
        .collect();
    tiers.sort_by_key(|tier| std::cmp::Reverse(tier.0));
    tiers
}

fn normalize(model: &str) -> String {
    model.trim().to_lowercase()
}

fn bare_name(key: &str) -> &str {
    key.rsplit_once('/').map_or(key, |(_, name)| name)
}

fn is_first_party(key: &str) -> bool {
    key.split_once('/')
        .is_some_and(|(provider, _)| FIRST_PARTY.contains(&provider))
}

/// The table of a LiteLLM price document. A model without input or output price is left
/// out, so costs are not understated.
pub(crate) fn parse_table(document: &Value) -> RateTable {
    let mut table = RateTable::new();
    let Some(document) = document.as_object() else {
        return table;
    };
    let mut aliases: IndexMap<String, String> = IndexMap::new();
    for (name, raw) in document {
        let Some(entry) = raw.as_object() else {
            continue;
        };
        let key = normalize(name);
        if key.is_empty() {
            continue;
        }
        let Some(standard) = token_rates(entry, "", None, None) else {
            if let Some(target) = entry.get("alias_of").and_then(Value::as_str) {
                aliases.insert(key, normalize(target));
            }
            continue;
        };
        let rate = ModelRate {
            rates: speed_rates(entry, standard, ""),
            tiers: context_tiers(entry, standard),
        };
        table.insert(key, Arc::new(rate));
    }
    let resellers = add_bare_names(&mut table);
    for (name, rate) in corrections(&table, &aliases, &resellers) {
        table.insert(name, rate);
    }

    // Aliases come after priced entries so they cannot replace a name one already supplies.
    let resolved: Vec<(String, Arc<ModelRate>)> = aliases
        .keys()
        .filter(|key| !table.contains_key(*key))
        .filter_map(|key| {
            let end = alias_end(&table, &aliases, key)?;
            Some((key.clone(), table.get(end)?.clone()))
        })
        .collect();
    table.extend(resolved);
    add_bare_names(&mut table);
    table
}

fn alias_end<'a>(
    table: &RateTable,
    aliases: &'a IndexMap<String, String>,
    key: &str,
) -> Option<&'a str> {
    let mut next = aliases.get(key);
    // Bounded so a cycle cannot loop.
    for _ in 0..=aliases.len() {
        let target = next?;
        if table.contains_key(target) {
            return Some(target);
        }
        next = aliases.get(target);
    }
    None
}

/// A maker's own `alias_of` beats the bare name a reseller's price supplied. Names whose
/// corrections form a circle, or on which the makers disagree, keep the reseller's price.
fn corrections(
    table: &RateTable,
    aliases: &IndexMap<String, String>,
    resellers: &HashSet<String>,
) -> IndexMap<String, Arc<ModelRate>> {
    let mut targets: IndexMap<&str, Vec<&str>> = IndexMap::new();
    for key in aliases.keys() {
        let name = bare_name(key);
        if table.contains_key(key) || !is_first_party(key) || !resellers.contains(name) {
            continue;
        }
        let Some(end) = alias_end(table, aliases, key) else {
            continue;
        };
        let held = targets.entry(name).or_default();
        if !held.contains(&end) {
            held.push(end);
        }
    }

    fn reaches<'a>(
        targets: &IndexMap<&'a str, Vec<&'a str>>,
        from: &str,
        to: &str,
        seen: &mut HashSet<&'a str>,
    ) -> bool {
        targets.get(from).into_iter().flatten().any(|&target| {
            target == to || (seen.insert(target) && reaches(targets, target, to, seen))
        })
    }

    fn correct(
        table: &RateTable,
        targets: &IndexMap<&str, Vec<&str>>,
        done: &mut IndexMap<String, Arc<ModelRate>>,
        name: &str,
    ) -> Option<Arc<ModelRate>> {
        if let Some(rate) = done.get(name) {
            return Some(rate.clone());
        }
        let Some(ends) = targets.get(name) else {
            return table.get(name).cloned();
        };
        let mut merged: Option<Option<Arc<ModelRate>>> = None;
        for end in ends {
            let rate = correct(table, targets, done, end)?;
            merged = Some(match merged {
                None => Some(rate),
                Some(held) => held.and_then(|held| merge_rate(&held, &rate).map(Arc::new)),
            });
        }
        let rate = match merged.flatten() {
            Some(rate) => rate,
            None => table.get(name)?.clone(),
        };
        done.insert(name.to_owned(), rate.clone());
        Some(rate)
    }

    let mut done = IndexMap::new();
    for &name in targets.keys() {
        if reaches(&targets, name, name, &mut HashSet::new())
            && let Some(rate) = table.get(name)
        {
            done.insert(name.to_owned(), rate.clone());
        }
    }
    for name in targets.keys() {
        correct(table, &targets, &mut done, name);
    }
    done
}

/// Adds the names without provider prefix; returns those taken from a reseller's price.
fn add_bare_names(table: &mut RateTable) -> HashSet<String> {
    let mut candidates: IndexMap<String, (Option<Arc<ModelRate>>, bool)> = IndexMap::new();
    for (key, rate) in table.iter() {
        // Only Bedrock's base id gives a bare name; regional ids carry markups.
        let name = if key.contains('/') {
            bare_name(key)
        } else {
            key.strip_prefix("anthropic.").unwrap_or(key)
        };
        if name.is_empty() || name == key || table.contains_key(name) {
            continue;
        }
        let first_party = is_first_party(key);
        match candidates.get_mut(name) {
            None => {
                candidates.insert(name.to_owned(), (Some(rate.clone()), first_party));
            }
            Some(held) if first_party && !held.1 => *held = (Some(rate.clone()), true),
            Some(held) if first_party == held.1 => {
                held.0 = held
                    .0
                    .as_ref()
                    .and_then(|old| merge_rate(old, rate).map(Arc::new));
            }
            Some(_) => {}
        }
    }
    let mut resellers = HashSet::new();
    for (name, (rate, first_party)) in candidates {
        let Some(rate) = rate else { continue };
        if !first_party {
            resellers.insert(name.clone());
        }
        table.insert(name, rate);
    }
    resellers
}

// An unpublished cache read price matches an explicit one equal to input, but stays unknown.
fn merge_tokens(a: TokenRates, b: TokenRates) -> Option<TokenRates> {
    let same = a.input == b.input
        && a.output == b.output
        && a.cache_read.unwrap_or(a.input) == b.cache_read.unwrap_or(b.input)
        && a.cache_write == b.cache_write
        && a.cache_write_1h == b.cache_write_1h;
    same.then(|| TokenRates {
        cache_read: a.cache_read.filter(|_| b.cache_read.is_some()),
        ..a
    })
}

// Resellers often omit speeds and tiers, so a missing one is filled from the other entry.
fn merge_speeds(a: SpeedRates, b: SpeedRates) -> Option<SpeedRates> {
    let one = |a: Option<TokenRates>, b: Option<TokenRates>| match (a, b) {
        (Some(a), Some(b)) => merge_tokens(a, b).map(Some),
        (a, b) => Some(a.or(b)),
    };
    Some(SpeedRates {
        standard: merge_tokens(a.standard, b.standard)?,
        fast: one(a.fast, b.fast)?,
        ultrafast: one(a.ultrafast, b.ultrafast)?,
    })
}

fn merge_rate(a: &ModelRate, b: &ModelRate) -> Option<ModelRate> {
    let tiers = if a.tiers.is_empty() {
        b.tiers.clone()
    } else if b.tiers.is_empty() {
        a.tiers.clone()
    } else if a.tiers.len() != b.tiers.len() {
        return None;
    } else {
        a.tiers
            .iter()
            .zip(&b.tiers)
            .map(|(a, b)| {
                (a.0 == b.0)
                    .then_some(())
                    .and_then(|()| merge_speeds(a.1, b.1))
                    .map(|rates| (a.0, rates))
            })
            .collect::<Option<_>>()?
    };
    Some(ModelRate {
        rates: merge_speeds(a.rates, b.rates)?,
        tiers,
    })
}

/// The name a rate table knows: lower case, without Claude's bracketed context variant.
fn lookup_key(model: &str) -> String {
    let mut key = normalize(model);
    if let Some(bracket) = key.find('[') {
        key.truncate(bracket);
    }
    key
}

fn unpriceable(key: &str) -> bool {
    let name = bare_name(key);
    name.is_empty() || UNPRICEABLE.contains(&name)
}

pub(crate) fn lookup<'a>(table: &'a RateTable, model: &str) -> Option<&'a Arc<ModelRate>> {
    let key = lookup_key(model);
    if unpriceable(&key) {
        return None;
    }
    table.get(&key)
}

/// A priceable model the table has no rate for; a newer table may list it.
pub(crate) fn is_unlisted(table: &RateTable, model: &str) -> bool {
    !unpriceable(&lookup_key(model)) && lookup(table, model).is_none()
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Priced {
    pub cost: f64,
    pub source: Source,
    pub categories: Option<[f64; 4]>,
    pub speed_premium: f64,
    pub cache_savings: Option<f64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Source {
    Reported,
    Model,
    Unpriced,
}

impl Source {
    pub fn wire(self) -> UsageCostSource {
        match self {
            Source::Reported => UsageCostSource::ProviderReported,
            Source::Model => UsageCostSource::ModelPriced,
            Source::Unpriced => UsageCostSource::Unpriced,
        }
    }
}

pub(crate) fn category_cost(values: [f64; 4]) -> UsageCategoryCost {
    let [input, cache_read, cache_write, output] = values;
    UsageCategoryCost {
        input,
        cache_read,
        cache_write,
        output,
    }
}

/// A tier without the requested speed keeps the base rate for that speed.
fn rates_at(rate: &ModelRate, speed: Speed, totals: Totals) -> TokenRates {
    let prompt =
        u64::from(totals.uncached) + u64::from(totals.cached) + u64::from(totals.cache_creation);
    let tier = rate
        .tiers
        .iter()
        .find(|tier| prompt > tier.0)
        .map(|tier| tier.1);
    let pick = |rates: SpeedRates| match speed {
        Speed::Standard => Some(rates.standard),
        Speed::Fast => rates.fast,
        Speed::Ultrafast => rates.ultrafast,
    };
    tier.and_then(pick)
        .or_else(|| pick(rate.rates))
        .or_else(|| tier.map(|tier| tier.standard))
        .unwrap_or(rate.rates.standard)
}

fn costs(totals: Totals, cache_creation_1h: u32, rates: TokenRates) -> [f64; 4] {
    let one_hour = cache_creation_1h.min(totals.cache_creation);
    [
        f64::from(totals.uncached) * rates.input,
        f64::from(totals.cached) * rates.cache_read.unwrap_or(rates.input),
        f64::from(totals.cache_creation - one_hour) * rates.cache_write
            + f64::from(one_hour) * rates.cache_write_1h,
        f64::from(totals.output) * rates.output,
    ]
}

/// Cost and cache savings of one request. `rate` is the user's override when there is one.
pub(crate) fn price(
    rate: Option<&ModelRate>,
    is_override: bool,
    speed: Speed,
    totals: Totals,
    cache_creation_1h: u32,
    reported: Option<f64>,
) -> Priced {
    let reported = reported.filter(|cost| !is_override && *cost >= 0.0 && cost.is_finite());
    let unsplit = |cost, source, cache_savings| Priced {
        cost,
        source,
        categories: None,
        speed_premium: 0.0,
        cache_savings,
    };
    let Some(rate) = rate else {
        return match reported {
            Some(cost) => unsplit(cost, Source::Reported, None),
            None => unsplit(0.0, Source::Unpriced, None),
        };
    };
    let rates = rates_at(rate, speed, totals);
    let savings = rates
        .cache_read
        .map(|read| f64::from(totals.cached) * (rates.input - read));
    let list = costs(totals, cache_creation_1h, rates);
    let list_total: f64 = list.iter().sum();
    if let Some(cost) = reported
        && list_total <= 0.0
    {
        return unsplit(cost, Source::Reported, savings);
    }
    let premium = if speed == Speed::Standard {
        0.0
    } else {
        let standard = costs(
            totals,
            cache_creation_1h,
            rates_at(rate, Speed::Standard, totals),
        );
        list_total - standard.iter().sum::<f64>()
    };
    let scale = reported.map_or(1.0, |cost| cost / list_total);
    Priced {
        cost: reported.unwrap_or(list_total),
        source: if reported.is_some() {
            Source::Reported
        } else {
            Source::Model
        },
        categories: Some(list.map(|cost| cost * scale)),
        speed_premium: premium * scale,
        cache_savings: savings,
    }
}
