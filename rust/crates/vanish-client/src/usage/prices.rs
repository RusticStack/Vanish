//! The prices a server reckons with instead of the public ones, as a table to edit.

use std::collections::{HashMap, HashSet};

use indexmap::IndexMap;
use vanish_contracts::{ClientServerSettingsPatch, ServerConfig, UsageModelPriceOverride};

/// A model with its own prices, or one that is reckoned as another. Prices are in US dollars
/// for a million tokens, as they are typed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PriceRow {
    pub model: String,
    /// The model whose prices it takes; the row's own are left out then.
    pub counts_as: String,
    pub input: String,
    pub output: String,
    /// The input price when it is empty.
    pub cache_read: String,
    /// The input price when it is empty.
    pub cache_write: String,
}

/// Why a row cannot be saved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PriceProblem {
    pub row: usize,
    pub text: String,
    /// Something is only missing, as while the row is still being filled in.
    pub unfinished: bool,
}

/// The table as a server has it.
#[must_use]
pub fn price_rows(config: &ServerConfig) -> Vec<PriceRow> {
    let settings = &config.settings;
    let optional = |price: Option<f64>| price.map(|price| price.to_string()).unwrap_or_default();
    let mut rows: Vec<_> = settings
        .usage_price_overrides
        .iter()
        .filter(|(model, _)| !settings.usage_model_aliases.contains_key(*model))
        .map(|(model, price)| PriceRow {
            model: model.clone(),
            counts_as: String::new(),
            input: price.input_cost_per_million_tokens.to_string(),
            output: price.output_cost_per_million_tokens.to_string(),
            cache_read: optional(price.cache_read_cost_per_million_tokens),
            cache_write: optional(price.cache_write_cost_per_million_tokens),
        })
        .collect();
    rows.extend(
        settings
            .usage_model_aliases
            .iter()
            .map(|(model, other)| PriceRow {
                model: model.clone(),
                counts_as: other.clone(),
                ..PriceRow::default()
            }),
    );
    rows.sort_by(|a, b| a.model.cmp(&b.model));
    rows
}

/// None for text that is no price, `Some(None)` for none at all.
fn price(text: &str) -> Option<Option<f64>> {
    let text = text.trim().replace(',', ".");
    if text.is_empty() {
        return Some(None);
    }
    let plain = text.starts_with(|first: char| first.is_ascii_digit() || first == '.')
        && text
            .chars()
            .all(|one| one.is_ascii_digit() || matches!(one, '.' | 'e' | 'E' | '+' | '-'));
    let value = text
        .parse::<f64>()
        .ok()
        .filter(|value| plain && value.is_finite())?;
    let digits = text.split(['e', 'E']).next().unwrap_or_default();
    let vanished = value == 0.0 && digits.contains(|digit: char| ('1'..='9').contains(&digit));
    (!vanished).then_some(Some(value))
}

#[derive(Default)]
struct Table {
    prices: IndexMap<String, UsageModelPriceOverride>,
    counts_as: IndexMap<String, String>,
}

impl PriceRow {
    fn is_empty(&self) -> bool {
        let Self {
            model,
            counts_as,
            input,
            output,
            cache_read,
            cache_write,
        } = self;
        [model, counts_as, input, output, cache_read, cache_write]
            .iter()
            .all(|text| text.trim().is_empty())
    }

    fn price(&self) -> Result<UsageModelPriceOverride, (&'static str, bool)> {
        let read = |text: &str| price(text).ok_or(("Use non-negative numbers for prices.", false));
        let (input, output) = (read(&self.input)?, read(&self.output)?);
        let (cache_read, cache_write) = (read(&self.cache_read)?, read(&self.cache_write)?);
        Ok(UsageModelPriceOverride {
            input_cost_per_million_tokens: input.ok_or(("Input is required.", true))?,
            output_cost_per_million_tokens: output.ok_or(("Output is required.", true))?,
            cache_read_cost_per_million_tokens: cache_read,
            cache_write_cost_per_million_tokens: cache_write,
        })
    }
}

impl Table {
    fn read(rows: &[PriceRow]) -> (Self, Vec<PriceProblem>) {
        let mut table = Self::default();
        let mut problems = Vec::new();
        for (row, entry) in rows
            .iter()
            .enumerate()
            .filter(|(_, entry)| !entry.is_empty())
        {
            if let Err((text, unfinished)) = table.take(entry) {
                problems.push(PriceProblem {
                    row,
                    text: text.to_owned(),
                    unfinished,
                });
            }
        }
        for (row, entry) in rows.iter().enumerate() {
            if table.turns_in_circles(entry.model.trim()) {
                let text = "Models cannot count as each other in a circle.".to_owned();
                problems.push(PriceProblem {
                    row,
                    text,
                    unfinished: false,
                });
            }
        }
        (table, problems)
    }

    fn take(&mut self, row: &PriceRow) -> Result<(), (&'static str, bool)> {
        let (model, other) = (row.model.trim(), row.counts_as.trim());
        if model.is_empty() {
            return Err(("Enter a model ID.", true));
        }
        if self.prices.contains_key(model) || self.counts_as.contains_key(model) {
            return Err(("This model is in the table twice.", false));
        }
        if other.is_empty() {
            self.prices.insert(model.to_owned(), row.price()?);
        } else if other == model {
            return Err(("Choose a different model.", false));
        } else {
            self.counts_as.insert(model.to_owned(), other.to_owned());
        }
        Ok(())
    }

    fn turns_in_circles(&self, model: &str) -> bool {
        let mut seen = HashSet::new();
        let mut at = model;
        while let Some(next) = self.counts_as.get(at) {
            if !seen.insert(at) {
                return true;
            }
            at = next;
        }
        false
    }
}

/// What keeps a table from being saved.
#[must_use]
pub fn price_problems(rows: &[PriceRow]) -> Vec<PriceProblem> {
    Table::read(rows).1
}

/// What was changed: a value for what is new or different, none for what is gone.
fn changed<T: PartialEq + Clone>(
    before: &IndexMap<String, T>,
    after: IndexMap<String, T>,
) -> Option<IndexMap<String, Option<T>>> {
    let gone = before.keys().filter(|model| !after.contains_key(*model));
    let gone: HashMap<_, _> = gone.map(|model| (model.clone(), None)).collect();
    let new = after
        .into_iter()
        .filter(|(model, value)| before.get(model) != Some(value));
    let all: IndexMap<_, _> = gone
        .into_iter()
        .chain(new.map(|(model, value)| (model, Some(value))))
        .collect();
    (!all.is_empty()).then_some(all)
}

/// The changes between the table as it was opened and as it is now; none when there are none.
///
/// # Errors
///
/// What keeps the table from being saved.
pub fn price_patch(
    before: &[PriceRow],
    after: &[PriceRow],
) -> Result<Option<ClientServerSettingsPatch>, Vec<PriceProblem>> {
    let (table, problems) = Table::read(after);
    if !problems.is_empty() {
        return Err(problems);
    }
    let (old, _) = Table::read(before);
    let usage_price_overrides = changed(&old.prices, table.prices);
    let usage_model_aliases = changed(&old.counts_as, table.counts_as);
    if usage_price_overrides.is_none() && usage_model_aliases.is_none() {
        return Ok(None);
    }
    Ok(Some(ClientServerSettingsPatch {
        usage_price_overrides,
        usage_model_aliases,
        ..ClientServerSettingsPatch::default()
    }))
}
