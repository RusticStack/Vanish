//! Turns the servers' answers into what the page shows.

use std::collections::BTreeSet;
use std::sync::Arc;

use vanish_contracts::{ServerConfig, UsageProviderKind, UsageSourceStatus, UsageSummary};

use super::merge::{Answer, FolderSum, Merged, Savings, Tokens, Wanted, merge, place};
use super::window::{Clock, Window};
use super::{PROVIDERS, is_settled};
use crate::{Phase, ServerKey};

/// The version of the summaries this app knows, and the oldest it can still add up.
const VERSION: f64 = 6.0;
const OLDEST: f64 = 4.0;

/// How far a server is with its answer.
#[derive(Debug, Clone)]
pub struct Reading {
    pub server: ServerKey,
    pub label: String,
    pub phase: Phase,
    pub config: Option<Arc<ServerConfig>>,
    pub summary: Option<Arc<UsageSummary>>,
    /// An answer is on its way.
    pub asking: bool,
    pub error: Option<String>,
}

/// What the page can show.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Standing {
    /// There is no server.
    #[default]
    None,
    /// No server is picked.
    Unpicked,
    Loading,
    /// No server gave an answer; the notes say why.
    Failed,
    Shown,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ServerTone {
    #[default]
    Ready,
    Busy,
    Trouble,
}

/// A server and how far it is.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ServerRow {
    pub key: String,
    pub name: String,
    pub status: String,
    pub tone: ServerTone,
}

/// Everything added up. Money is in US dollars.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Totals {
    pub cost: f64,
    pub tokens: Tokens,
    pub sessions: u64,
    pub records: u64,
    pub unpriced_records: u64,
    pub saved: f64,
    pub savings: Savings,
    pub cost_input: f64,
    pub cost_cache_read: f64,
    pub cost_cache_write: f64,
    pub cost_output: f64,
    /// Cost nobody split by category.
    pub cost_other: f64,
    pub cost_standard: f64,
    pub cost_fast: f64,
    pub cost_ultrafast: f64,
    /// What speed cost on top.
    pub premium: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ProviderRow {
    pub provider: UsageProviderKind,
    pub cost: f64,
    pub tokens: u64,
    pub sessions: u64,
    /// Its history is still being read.
    pub growing: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ModelRow {
    pub key: String,
    pub provider: UsageProviderKind,
    pub model: String,
    /// None when no record of it has a known price.
    pub cost: Option<f64>,
    pub tokens: Tokens,
    pub unpriced_tokens: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AccountRow {
    pub key: String,
    pub provider: UsageProviderKind,
    pub name: String,
    pub folder: String,
    /// Its server, when several are shown.
    pub server: Option<String>,
    pub cost: f64,
    pub tokens: u64,
    pub sessions: u64,
}

/// An hour or a day, with a number for every provider in the order of `providers`.
#[derive(Debug, Clone, PartialEq)]
pub struct PeriodRow {
    pub key: String,
    pub label: String,
    pub long: String,
    pub cost: Vec<f64>,
    pub tokens: Vec<f64>,
}

/// An account whose files a server may only read once its owner agrees.
#[derive(Debug, Clone, PartialEq)]
pub struct Access {
    pub server: String,
    pub server_name: String,
    pub instance: String,
    pub provider: UsageProviderKind,
    pub name: String,
    pub paths: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Report {
    pub standing: Standing,
    pub servers: Vec<ServerRow>,
    /// Some picked server is still reading, so the numbers may grow.
    pub partial: bool,
    pub window: String,
    pub hourly: bool,
    pub totals: Totals,
    /// Those that were used, in a fixed order.
    pub providers: Vec<ProviderRow>,
    /// By cost.
    pub models: Vec<ModelRow>,
    /// By cost.
    pub accounts: Vec<AccountRow>,
    /// Oldest first.
    pub periods: Vec<PeriodRow>,
    pub notes: Vec<String>,
    pub access: Vec<Access>,
}

/// Which servers, providers and model a report is about.
#[derive(Debug, Clone, Default)]
pub struct Shown<'a> {
    /// All of them for none.
    pub servers: Option<&'a [ServerKey]>,
    pub hidden: &'a [UsageProviderKind],
    pub model: Option<(UsageProviderKind, &'a str)>,
    pub clock: Clock,
}

fn driver(provider: UsageProviderKind) -> &'static str {
    match provider {
        UsageProviderKind::Codex => "codex",
        UsageProviderKind::Claude => "claudeAgent",
        UsageProviderKind::Antigravity => "antigravity",
    }
}

fn provider_name(provider: UsageProviderKind) -> &'static str {
    match provider {
        UsageProviderKind::Codex => "Codex",
        UsageProviderKind::Claude => "Claude Code",
        UsageProviderKind::Antigravity => "Antigravity",
    }
}

fn is_compatible(summary: &UsageSummary) -> bool {
    (OLDEST..=VERSION).contains(&summary.contract_version)
}

impl Reading {
    fn growing(&self) -> bool {
        self.asking && self.phase == Phase::Connected
    }

    fn row(&self) -> ServerRow {
        let (status, tone) = match (&self.summary, self.phase) {
            (Some(summary), _) if !is_compatible(summary) => {
                ("Update required".to_owned(), ServerTone::Trouble)
            }
            (_, Phase::Connecting | Phase::Reconnecting) => {
                ("Connecting…".to_owned(), ServerTone::Busy)
            }
            (_, Phase::Connected) if self.asking => (self.progress(), ServerTone::Busy),
            (Some(_), Phase::Connected) if self.error.is_none() => {
                ("Ready".to_owned(), ServerTone::Ready)
            }
            _ => ("Unavailable".to_owned(), ServerTone::Trouble),
        };
        ServerRow {
            key: self.server.to_string(),
            name: self.label.clone(),
            status,
            tone,
        }
    }

    fn progress(&self) -> String {
        let Some(summary) = &self.summary else {
            return "Scanning…".to_owned();
        };
        let waiting = summary
            .sources
            .iter()
            .filter(|source| source.refreshing.is_some());
        let waiting: BTreeSet<_> = waiting
            .map(|source| place(source.fingerprint.provider))
            .collect();
        let names: Vec<_> = waiting
            .iter()
            .map(|at| provider_name(PROVIDERS[*at]))
            .collect();
        match names.as_slice() {
            [] => "Refreshing…".to_owned(),
            names => format!("Updating {}…", names.join(", ")),
        }
    }

    /// What the owner should know about this answer.
    fn notes(&self, several: bool, notes: &mut Vec<String>) {
        let mut say = |text: String| {
            let text = if several {
                format!("{}: {text}", self.label)
            } else {
                text
            };
            if !notes.contains(&text) {
                notes.push(text);
            }
        };
        if let Some(error) = &self.error {
            say(error.clone());
        }
        let Some(summary) = &self.summary else { return };
        if !is_compatible(summary) {
            let text = if summary.contract_version < VERSION {
                "This server runs an older version of Vanish. Update it to include its usage."
            } else {
                "This server runs a newer version of Vanish. Update this app to include its usage."
            };
            return say(text.to_owned());
        }
        for source in &summary.sources {
            if matches!(
                source.status,
                UsageSourceStatus::Partial | UsageSourceStatus::Failed
            ) && let Some(message) = &source.message
            {
                say(message.clone());
            }
        }
    }

    /// The accounts that keep their files in a folder.
    fn account_names(&self, provider: UsageProviderKind, folder: &str) -> Vec<String> {
        let Some(config) = &self.config else {
            return Vec::new();
        };
        let accounts = config
            .providers
            .iter()
            .filter(|account| account.driver.as_str() == driver(provider));
        let accounts: Vec<_> = accounts
            .map(|account| {
                let settings = config.settings.provider_instances.get(&account.instance_id);
                let home = settings
                    .and_then(|settings| settings.config.as_ref()?.get("homePath")?.as_str());
                let home = home.map(str::trim).filter(|home| !home.is_empty());
                let paths = account
                    .runtime_paths
                    .as_ref()
                    .map(|paths| paths.home_path.as_str());
                let name = account
                    .display_name
                    .clone()
                    .unwrap_or_else(|| provider_name(provider).to_owned());
                (name, paths.or(home))
            })
            .collect();
        let by_path = accounts
            .iter()
            .filter(|(_, home)| home.is_some_and(|home| lies_in(folder, home)));
        let named: Vec<_> = by_path.map(|(name, _)| name.clone()).collect();
        if !named.is_empty() {
            return named;
        }
        // Without a folder of its own an account uses the program's usual one.
        let usual = accounts.into_iter().filter(|(_, home)| home.is_none());
        usual.map(|(name, _)| name).collect()
    }
}

/// Whether a folder of transcripts belongs to a program's home folder, which may start with `~`.
fn lies_in(folder: &str, home: &str) -> bool {
    let plain = |path: &str| path.replace('\\', "/").trim_end_matches('/').to_lowercase();
    let (folder, home) = (plain(folder), plain(home));
    let folder = folder.rsplit_once('/').map_or("", |(parent, _)| parent);
    match home.strip_prefix('~') {
        Some(rest) => folder.ends_with(rest),
        None => folder == home,
    }
}

/// What the page shows of the servers' answers for a window.
#[must_use]
pub fn report(readings: &[Reading], window: &Window, shown: &Shown<'_>) -> Report {
    let picked = |reading: &&Reading| {
        shown
            .servers
            .is_none_or(|servers| servers.contains(&reading.server))
    };
    let picked: Vec<_> = readings.iter().filter(picked).collect();
    let several = picked.len() > 1;
    let answers: Vec<_> = picked
        .iter()
        .filter_map(|reading| {
            let summary = reading
                .summary
                .as_deref()
                .filter(|summary| is_compatible(summary))?;
            Some(Answer {
                server: &reading.server,
                label: &reading.label,
                summary,
            })
        })
        .collect();
    let periods = window.periods(shown.clock);
    let wanted = Wanted {
        hidden: shown.hidden,
        model: shown.model,
        periods: periods.len(),
    };
    let merged = merge(&answers, &wanted, |bucket| window.period_of(bucket));

    let mut notes = Vec::new();
    for reading in &picked {
        reading.notes(several, &mut notes);
    }
    if !merged.duplicates.is_empty() {
        let folders = merged.duplicates.join(", ");
        notes.push(format!(
            "Counted once across servers sharing a transcript folder: {folders}"
        ));
    }

    let growing = |provider| picked.iter().any(|reading| reading.is_reading(provider));
    let providers: Vec<_> = PROVIDERS
        .into_iter()
        .zip(&merged.providers)
        .filter(|(_, sum)| sum.tokens > 0 || sum.cost > 0.0)
        .map(|(provider, sum)| ProviderRow {
            provider,
            cost: sum.cost,
            tokens: sum.tokens,
            sessions: sum.sessions,
            growing: growing(provider),
        })
        .collect();
    let used: Vec<_> = providers.iter().map(|row| place(row.provider)).collect();
    let periods = periods
        .into_iter()
        .zip(&merged.periods)
        .map(|(period, sum)| PeriodRow {
            key: period.key,
            label: period.label,
            long: period.long,
            cost: used.iter().map(|at| sum.cost[*at]).collect(),
            tokens: used.iter().map(|at| sum.tokens[*at] as f64).collect(),
        })
        .collect();

    Report {
        standing: standing(readings, &picked, &answers),
        servers: readings.iter().map(Reading::row).collect(),
        partial: picked.iter().any(|reading| reading.growing()),
        window: window.label(shown.clock),
        hourly: window.is_hourly(),
        totals: totals(&merged),
        models: models(&merged),
        accounts: accounts(&merged, &picked, several),
        providers,
        periods,
        notes,
        access: access(&picked),
    }
}

impl Reading {
    /// Whether the numbers of a provider may still grow.
    fn is_reading(&self, provider: UsageProviderKind) -> bool {
        self.growing()
            && self.summary.as_ref().is_none_or(|summary| {
                let mut sources = summary.sources.iter();
                sources.any(|source| {
                    source.fingerprint.provider == provider && source.refreshing.is_some()
                })
            })
    }
}

fn standing(all: &[Reading], picked: &[&Reading], answers: &[Answer<'_>]) -> Standing {
    if all.is_empty() {
        return Standing::None;
    }
    if picked.is_empty() {
        return Standing::Unpicked;
    }
    // An empty answer that is not settled says nothing yet.
    let says =
        |answer: &Answer<'_>| !answer.summary.buckets.is_empty() || is_settled(answer.summary);
    let coming = picked.iter().any(|reading| {
        reading.growing() || matches!(reading.phase, Phase::Connecting | Phase::Reconnecting)
    });
    if answers.iter().any(says) {
        Standing::Shown
    } else if coming {
        Standing::Loading
    } else if answers.is_empty() {
        Standing::Failed
    } else {
        Standing::Shown
    }
}

fn totals(merged: &Merged) -> Totals {
    let [input, cache_read, cache_write, output] = merged.categories;
    Totals {
        cost: merged.cost,
        tokens: merged.tokens,
        sessions: merged.sessions,
        records: merged.records,
        unpriced_records: merged.unpriced_records,
        saved: merged.saved,
        savings: merged.savings,
        cost_input: input,
        cost_cache_read: cache_read,
        cost_cache_write: cache_write,
        cost_output: output,
        cost_other: (merged.cost - input - cache_read - cache_write - output).max(0.0),
        cost_standard: (merged.cost - merged.fast - merged.ultrafast).max(0.0),
        cost_fast: merged.fast,
        cost_ultrafast: merged.ultrafast,
        premium: merged.premium,
    }
}

fn models(merged: &Merged) -> Vec<ModelRow> {
    let mut models: Vec<_> = merged.models.iter().collect();
    models.sort_by(|(_, a), (_, b)| {
        b.cost
            .total_cmp(&a.cost)
            .then(b.tokens.all().cmp(&a.tokens.all()))
    });
    let row =
        |((provider, model), sum): (&(UsageProviderKind, String), &super::merge::ModelSum)| {
            ModelRow {
                key: format!("{provider} {model}"),
                provider: *provider,
                model: model.clone(),
                cost: (sum.records == 0 || sum.unpriced_records < sum.records).then_some(sum.cost),
                tokens: sum.tokens,
                unpriced_tokens: sum.unpriced_tokens,
            }
        };
    models.into_iter().map(row).collect()
}

fn accounts(merged: &Merged, picked: &[&Reading], several: bool) -> Vec<AccountRow> {
    let used = merged
        .folders
        .iter()
        .filter(|(_, sum)| sum.tokens > 0 || sum.cost > 0.0);
    let mut folders: Vec<_> = used.collect();
    folders.sort_by(|(_, a), (_, b)| b.cost.total_cmp(&a.cost).then(b.tokens.cmp(&a.tokens)));
    let row = |(key, sum): (&String, &FolderSum)| {
        let reading = picked.iter().find(|reading| reading.server == sum.server);
        let names = reading.map(|reading| reading.account_names(sum.provider, &sum.path));
        let names = names.unwrap_or_default();
        AccountRow {
            key: key.clone(),
            provider: sum.provider,
            name: if names.is_empty() {
                provider_name(sum.provider).to_owned()
            } else {
                names.join(", ")
            },
            folder: sum.path.clone(),
            server: reading
                .filter(|_| several)
                .map(|reading| reading.label.clone()),
            cost: sum.cost,
            tokens: sum.tokens,
            sessions: sum.sessions,
        }
    };
    folders.into_iter().map(row).collect()
}

fn access(picked: &[&Reading]) -> Vec<Access> {
    let requests = picked.iter().flat_map(|reading| {
        let requests = reading
            .summary
            .iter()
            .filter_map(|summary| summary.access_requests.as_ref());
        requests.flatten().map(move |request| {
            let providers = reading.config.iter().flat_map(|config| &config.providers);
            let mut own = providers.filter(|provider| provider.instance_id == request.instance_id);
            let name = own
                .next()
                .and_then(|provider| provider.display_name.clone());
            Access {
                server: reading.server.to_string(),
                server_name: reading.label.clone(),
                instance: request.instance_id.to_string(),
                provider: request.provider,
                name: name.unwrap_or_else(|| provider_name(request.provider).to_owned()),
                paths: request.paths.clone(),
            }
        })
    });
    requests.collect()
}
