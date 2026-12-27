//! What single chats used, each with its subagents.

use std::cmp::Ordering;

use vanish_contracts::{ProviderInstanceId, ProviderUsageAccess, ServerConfig};
use vanish_contracts::{UsageProviderKind, UsageThread, UsageThreadModel};

use super::merge::Tokens;
use super::report::{ModelRow, Reading, Shown};

/// A chat of the page.
#[derive(Debug, Clone, PartialEq)]
pub struct ChatRow {
    pub key: String,
    pub server: String,
    /// Its server's name, when several are shown.
    pub server_name: Option<String>,
    pub thread: String,
    pub title: String,
    /// The one that did most of the work.
    pub provider: UsageProviderKind,
    /// None when no record of it has a known price.
    pub cost: Option<f64>,
    pub tokens: u64,
}

/// What a chat has used since it began.
#[derive(Debug, Clone, PartialEq)]
pub struct ChatUse {
    /// None when no record of it has a known price.
    pub cost: Option<f64>,
    pub tokens: Tokens,
    /// Some of it has no known price.
    pub partly_priced: bool,
    /// The dearest first.
    pub models: Vec<ModelRow>,
}

fn cost_of(model: &UsageThreadModel) -> Option<f64> {
    (model.unpriced_records < model.records).then_some(model.cost_usd)
}

fn dearest(a: (Option<f64>, u64), b: (Option<f64>, u64)) -> Ordering {
    let cost = |cost: Option<f64>| cost.unwrap_or(0.0);
    cost(b.0).total_cmp(&cost(a.0)).then(b.1.cmp(&a.1))
}

fn add<'a>(models: impl Iterator<Item = &'a UsageThreadModel>) -> Option<ChatUse> {
    let mut sum = ChatUse {
        cost: None,
        tokens: Tokens::default(),
        partly_priced: false,
        models: Vec::new(),
    };
    for model in models {
        let mut tokens = Tokens::default();
        tokens.add(&model.totals);
        sum.tokens.add(&model.totals);
        let cost = cost_of(model);
        if let Some(cost) = cost {
            *sum.cost.get_or_insert(0.0) += cost;
        }
        sum.partly_priced |= model.unpriced_records > 0;
        sum.models.push(ModelRow {
            key: format!("{} {}", model.provider, model.model),
            provider: model.provider,
            model: model.model.clone(),
            cost,
            tokens,
            unpriced_tokens: if cost.is_none() {
                tokens.all() as f64
            } else {
                0.0
            },
        });
    }
    sum.models
        .sort_by(|a, b| dearest((a.cost, a.tokens.all()), (b.cost, b.tokens.all())));
    sum.partly_priced &= sum.cost.is_some();
    (!sum.models.is_empty()).then_some(sum)
}

/// What a chat has used; none when nothing of it is known.
#[must_use]
pub fn chat_use(thread: &UsageThread) -> Option<ChatUse> {
    add(thread.models.iter())
}

/// Whether the owner lets a server count what this account uses.
#[must_use]
pub fn may_count(config: &ServerConfig, account: &ProviderInstanceId) -> bool {
    let account = config.settings.provider_instances.get(account);
    account.is_some_and(|account| account.usage_access == Some(ProviderUsageAccess::Allowed))
}

/// What was used by chat.
#[derive(Debug, Clone, PartialEq)]
pub struct ByChat {
    /// The dearest first.
    pub chats: Vec<ChatRow>,
    /// Cost and tokens of no chat, such as work in a terminal. Nothing while a server does not
    /// say which chat used what.
    pub outside: (f64, u64),
}

/// The chats of the picked servers; none when no answer says what they used.
pub(crate) fn by_chat(picked: &[&Reading], shown: &Shown<'_>, all: (f64, u64)) -> Option<ByChat> {
    let several = picked.len() > 1;
    let mut known = false;
    let mut all_known = true;
    let mut rows = Vec::new();
    for reading in picked {
        let threads = reading
            .counted()
            .and_then(|summary| summary.threads.as_ref());
        known |= threads.is_some();
        all_known &= threads.is_some() || reading.counted().is_none();
        for thread in threads.into_iter().flatten() {
            let models = thread.models.iter().filter(|model| {
                !shown.hidden.contains(&model.provider)
                    && shown.model.is_none_or(|(provider, name)| {
                        provider == model.provider && name == model.model
                    })
            });
            let Some(sum) = add(models) else { continue };
            let most = sum.models.iter().max_by_key(|model| model.tokens.all());
            let Some(provider) = most.map(|model| model.provider) else {
                continue;
            };
            rows.push(ChatRow {
                key: format!("{} {}", reading.server, thread.thread_id),
                server: reading.server.to_string(),
                server_name: several.then(|| reading.label.clone()),
                thread: thread.thread_id.to_string(),
                title: thread.title.clone(),
                provider,
                cost: sum.cost,
                tokens: sum.tokens.all(),
            });
        }
    }
    rows.sort_by(|a, b| dearest((a.cost, a.tokens), (b.cost, b.tokens)));
    let cost: f64 = rows.iter().filter_map(|row| row.cost).sum();
    let tokens: u64 = rows.iter().map(|row| row.tokens).sum();
    let outside = match all.1.saturating_sub(tokens) {
        tokens if tokens > 0 && all_known => ((all.0 - cost).max(0.0), tokens),
        _ => (0.0, 0),
    };
    known.then_some(ByChat {
        chats: rows,
        outside,
    })
}
