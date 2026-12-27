//! What TSX sees of usage. Times are epoch milliseconds, money is in US dollars.

use nsh_core::prelude::*;
use vanish_client::contracts::UsageProviderKind;
use vanish_client::usage as told;

/// The same words as an enum of `vanish-client`, for TSX.
macro_rules! words {
    ($(#[$doc:meta])* $name:ident of $from:path { $($(#[$about:meta])* $word:ident,)+ }) => {
        $(#[$doc])*
        #[derive(Debug, Clone, Copy, PartialEq, PropEnum)]
        pub enum $name { $($(#[$about])* $word,)+ }

        impl From<$from> for $name {
            fn from(word: $from) -> Self {
                type From = $from;
                match word { $(From::$word => Self::$word,)+ }
            }
        }
    };
}

words! {
    /// A provider whose history a server reads.
    UsageProvider of UsageProviderKind { Codex, Claude, Antigravity, }
}

impl From<UsageProvider> for UsageProviderKind {
    fn from(provider: UsageProvider) -> Self {
        match provider {
            UsageProvider::Codex => Self::Codex,
            UsageProvider::Claude => Self::Claude,
            UsageProvider::Antigravity => Self::Antigravity,
        }
    }
}

words! {
    /// What the page can show.
    #[derive(Default)]
    UsageStanding of told::Standing {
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
}

words! {
    /// How a server is doing.
    UsageServerTone of told::ServerTone { Ready, Busy, Trouble, }
}

words! {
    /// How sure it is what the cache saved.
    #[derive(Default)]
    UsageSavings of told::Savings {
        #[default]
        Unavailable,
        Partial,
        Complete,
    }
}

/// What the page is about.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct UsageFilter {
    /// The days up to today; one means the last 24 hours, by the hour.
    pub days: u32,
    /// The servers; all of them when it is missing.
    pub servers: Option<Vec<String>>,
    /// Providers to leave out.
    pub hidden: Vec<UsageProvider>,
    /// Hours read "2 PM", not "14:00".
    pub hour12: bool,
    /// The limits are on screen, so no server has to count.
    pub limits: bool,
}

/// A server and how far it is.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct UsageServer {
    /// Its key.
    pub key: String,
    /// Its name.
    pub name: String,
    /// How far it is, in words.
    pub status: String,
    /// What that means.
    pub tone: UsageServerTone,
}

impl From<told::ServerRow> for UsageServer {
    fn from(row: told::ServerRow) -> Self {
        Self {
            key: row.key,
            name: row.name,
            status: row.status,
            tone: row.tone.into(),
        }
    }
}

/// Tokens by what they were.
#[derive(Debug, Clone, Copy, Default, PartialEq, JsObject)]
pub struct UsageTokens {
    /// Input no cache had.
    pub input: f64,
    /// Input from the cache.
    pub cache_read: f64,
    /// Input put into the cache.
    pub cache_write: f64,
    /// Output, thinking included.
    pub output: f64,
    /// The part of the output that was thinking.
    pub thinking: f64,
}

impl From<told::Tokens> for UsageTokens {
    fn from(tokens: told::Tokens) -> Self {
        Self {
            input: tokens.input as f64,
            cache_read: tokens.cache_read as f64,
            cache_write: tokens.cache_write as f64,
            output: tokens.output as f64,
            thinking: tokens.thinking as f64,
        }
    }
}

/// Everything added up.
#[derive(Debug, Clone, Copy, Default, PartialEq, JsObject)]
pub struct UsageTotals {
    /// What it would cost at the vendors' API prices.
    pub cost: f64,
    /// The tokens.
    pub tokens: UsageTokens,
    /// How many chats.
    pub sessions: f64,
    /// How many answers of a model.
    pub records: f64,
    /// Those of a model without a known price.
    pub unpriced_records: f64,
    /// What reading from the cache saved.
    pub saved: f64,
    /// How sure that is.
    pub savings: UsageSavings,
    /// Cost of input.
    pub cost_input: f64,
    /// Cost of reading from the cache.
    pub cost_cache_read: f64,
    /// Cost of writing to the cache.
    pub cost_cache_write: f64,
    /// Cost of output.
    pub cost_output: f64,
    /// Cost nobody split.
    pub cost_other: f64,
    /// Cost at the usual speed.
    pub cost_standard: f64,
    /// Cost in fast mode.
    pub cost_fast: f64,
    /// Cost in the fastest mode.
    pub cost_ultrafast: f64,
    /// What speed cost on top.
    pub premium: f64,
}

impl From<told::Totals> for UsageTotals {
    fn from(totals: told::Totals) -> Self {
        Self {
            cost: totals.cost,
            tokens: totals.tokens.into(),
            sessions: totals.sessions as f64,
            records: totals.records as f64,
            unpriced_records: totals.unpriced_records as f64,
            saved: totals.saved,
            savings: totals.savings.into(),
            cost_input: totals.cost_input,
            cost_cache_read: totals.cost_cache_read,
            cost_cache_write: totals.cost_cache_write,
            cost_output: totals.cost_output,
            cost_other: totals.cost_other,
            cost_standard: totals.cost_standard,
            cost_fast: totals.cost_fast,
            cost_ultrafast: totals.cost_ultrafast,
            premium: totals.premium,
        }
    }
}

/// What one provider used.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct UsageByProvider {
    /// The provider.
    pub provider: UsageProvider,
    /// Its cost.
    pub cost: f64,
    /// Its tokens.
    pub tokens: f64,
    /// Its chats.
    pub sessions: f64,
    /// Its history is still being read.
    pub growing: bool,
}

impl From<told::ProviderRow> for UsageByProvider {
    fn from(row: told::ProviderRow) -> Self {
        Self {
            provider: row.provider.into(),
            cost: row.cost,
            tokens: row.tokens as f64,
            sessions: row.sessions as f64,
            growing: row.growing,
        }
    }
}

/// What one model used.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct UsageByModel {
    /// Names it for `UsageView.model`.
    pub key: String,
    /// Its provider.
    pub provider: UsageProvider,
    /// Its id.
    pub model: String,
    /// Its cost; missing when no price is known.
    pub cost: Option<f64>,
    /// Its tokens.
    pub tokens: UsageTokens,
    /// Those without a known price.
    pub unpriced_tokens: f64,
}

impl From<told::ModelRow> for UsageByModel {
    fn from(row: told::ModelRow) -> Self {
        Self {
            key: row.key,
            provider: row.provider.into(),
            model: row.model,
            cost: row.cost,
            tokens: row.tokens.into(),
            unpriced_tokens: row.unpriced_tokens,
        }
    }
}

/// What one account used: one folder of a provider's program on one computer.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct UsageByAccount {
    /// Tells it from the others.
    pub key: String,
    /// Its provider.
    pub provider: UsageProvider,
    /// Its name.
    pub name: String,
    /// The folder its history is in.
    pub folder: String,
    /// Its server, when several are shown.
    pub server: Option<String>,
    /// Its cost.
    pub cost: f64,
    /// Its tokens.
    pub tokens: f64,
}

impl From<told::AccountRow> for UsageByAccount {
    fn from(row: told::AccountRow) -> Self {
        Self {
            key: row.key,
            provider: row.provider.into(),
            name: row.name,
            folder: row.folder,
            server: row.server,
            cost: row.cost,
            tokens: row.tokens as f64,
        }
    }
}

/// What one chat used in this time, with its subagents.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct UsageByChat {
    /// Tells it from the others.
    pub key: String,
    /// Its server.
    pub server: String,
    /// The server's name, when several are shown.
    pub server_name: Option<String>,
    /// Its id there.
    pub thread: String,
    /// Its title.
    pub title: String,
    /// The provider that did most of the work.
    pub provider: UsageProvider,
    /// Its cost; missing when no price is known.
    pub cost: Option<f64>,
    /// Its tokens.
    pub tokens: f64,
}

impl From<told::ChatRow> for UsageByChat {
    fn from(row: told::ChatRow) -> Self {
        Self {
            key: row.key,
            server: row.server,
            server_name: row.server_name,
            thread: row.thread,
            title: row.title,
            provider: row.provider.into(),
            cost: row.cost,
            tokens: row.tokens as f64,
        }
    }
}

/// An hour or a day.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct UsagePeriod {
    /// Tells it from the others.
    pub key: String,
    /// Its short name.
    pub label: String,
    /// Its name where nothing around it says which day it is.
    pub long: String,
    /// Cost for each of the report's providers.
    pub cost: Vec<f64>,
    /// Tokens for each of the report's providers.
    pub tokens: Vec<f64>,
}

impl From<told::PeriodRow> for UsagePeriod {
    fn from(row: told::PeriodRow) -> Self {
        Self {
            key: row.key,
            label: row.label,
            long: row.long,
            cost: row.cost,
            tokens: row.tokens,
        }
    }
}

/// An account whose files a server may only read once its owner agrees.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct UsageAccess {
    /// The server.
    pub server: String,
    /// The server's name.
    pub server_name: String,
    /// The account's id there.
    pub instance: String,
    /// Its provider.
    pub provider: UsageProvider,
    /// Its name.
    pub name: String,
    /// What would be read.
    pub paths: Vec<String>,
}

impl From<told::Access> for UsageAccess {
    fn from(access: told::Access) -> Self {
        Self {
            server: access.server,
            server_name: access.server_name,
            instance: access.instance,
            provider: access.provider.into(),
            name: access.name,
            paths: access.paths,
        }
    }
}

/// What was used in a stretch of time.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct UsageReport {
    /// Whether there is something to show.
    pub standing: UsageStanding,
    /// Every server.
    pub servers: Vec<UsageServer>,
    /// A picked server is still reading, so the numbers may grow.
    pub partial: bool,
    /// The time it is about, in words.
    pub window: String,
    /// Its periods are hours, not days.
    pub hourly: bool,
    /// Everything added up.
    pub totals: UsageTotals,
    /// The providers that were used, in a fixed order.
    pub providers: Vec<UsageByProvider>,
    /// The models, the dearest first.
    pub models: Vec<UsageByModel>,
    /// The accounts, the dearest first.
    pub accounts: Vec<UsageByAccount>,
    /// The chats, the dearest first; missing when no server says which chat used what.
    pub chats: Option<Vec<UsageByChat>>,
    /// Cost of what no chat used, such as work in a terminal.
    pub outside_cost: f64,
    /// Its tokens.
    pub outside_tokens: f64,
    /// The hours or days, the oldest first.
    pub periods: Vec<UsagePeriod>,
    /// What the owner should know about these numbers.
    pub notes: Vec<String>,
    /// Accounts that wait for the owner's word.
    pub access: Vec<UsageAccess>,
}

fn each<A, B: From<A>>(rows: Vec<A>) -> Vec<B> {
    rows.into_iter().map(B::from).collect()
}

impl From<told::Report> for UsageReport {
    fn from(report: told::Report) -> Self {
        let (chats, outside) = report
            .by_chat
            .map(|found| (each(found.chats), found.outside))
            .unzip();
        let (outside_cost, outside_tokens) = outside.unwrap_or_default();
        Self {
            standing: report.standing.into(),
            servers: each(report.servers),
            partial: report.partial,
            window: report.window,
            hourly: report.hourly,
            totals: report.totals.into(),
            providers: each(report.providers),
            models: each(report.models),
            accounts: each(report.accounts),
            chats,
            outside_cost,
            outside_tokens: outside_tokens as f64,
            periods: each(report.periods),
            notes: report.notes,
            access: each(report.access),
        }
    }
}

/// A limit: how much of it is used, and when it starts over.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct UsageLimitWindow {
    /// Tells it from the account's others.
    pub id: String,
    /// Its name.
    pub label: String,
    /// How much of it is used.
    pub used_percent: f64,
    /// When it starts over.
    pub resets_at: Option<f64>,
    /// How long it runs.
    pub minutes: Option<f64>,
}

/// An account and its limits. One that is signed in on several servers is there once.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct UsageLimitAccount {
    /// Tells it from the others.
    pub key: String,
    /// The driver's name.
    pub driver: String,
    /// Its name.
    pub name: String,
    /// Its plan.
    pub plan: Option<String>,
    /// The color its owner chose.
    pub color: Option<String>,
    /// The names of the servers that report it.
    pub servers: Vec<String>,
    /// The server it is asked about on.
    pub server: String,
    /// Its id there.
    pub instance: String,
    /// When its program was asked.
    pub checked_at: f64,
    /// Its limits.
    pub windows: Vec<UsageLimitWindow>,
    /// Why there are none.
    pub problem: Option<String>,
    /// Its server may not read its files yet.
    pub needs_access: bool,
    /// Resets the vendor has granted and that are not used yet.
    pub resets: f64,
    /// When the next of them ends.
    pub resets_expire_at: Option<f64>,
}

impl From<told::LimitAccount> for UsageLimitAccount {
    fn from(account: told::LimitAccount) -> Self {
        let windows = account.windows.into_iter().map(|window| UsageLimitWindow {
            id: window.id,
            label: window.label,
            used_percent: window.used_percent,
            resets_at: window.resets_at.map(|at| at as f64),
            minutes: window.minutes.map(|minutes| minutes as f64),
        });
        let (server, instance) = account.at;
        Self {
            key: account.key,
            driver: account.driver,
            name: account.name,
            plan: account.plan,
            color: account.color,
            servers: account.servers,
            server,
            instance,
            checked_at: account.checked_at as f64,
            windows: windows.collect(),
            problem: account.problem,
            needs_access: account.needs_access,
            resets: account.resets as f64,
            resets_expire_at: account.resets_expire_at.map(|at| at as f64),
        }
    }
}

/// The limits of the accounts.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct UsageLimits {
    /// Whether there is something to show.
    pub standing: UsageStanding,
    /// Every server.
    pub servers: Vec<UsageServer>,
    /// New numbers are on their way.
    pub busy: bool,
    /// The accounts, by provider.
    pub accounts: Vec<UsageLimitAccount>,
    /// What could not be read, and why.
    pub notes: Vec<String>,
}

impl From<told::Limits> for UsageLimits {
    fn from(limits: told::Limits) -> Self {
        Self {
            standing: limits.standing.into(),
            servers: each(limits.servers),
            busy: limits.busy,
            accounts: each(limits.accounts),
            notes: limits.notes,
        }
    }
}

/// A model with prices of its owner, as they are typed: US dollars for a million tokens.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct UsagePrice {
    /// The model's id.
    pub model: String,
    /// The model whose prices it takes; its own are left out then.
    pub counts_as: String,
    /// Price of input.
    pub input: String,
    /// Price of output.
    pub output: String,
    /// Price of reading from the cache; that of input when it is empty.
    pub cache_read: String,
    /// Price of writing to the cache; that of input when it is empty.
    pub cache_write: String,
}

impl From<told::PriceRow> for UsagePrice {
    fn from(row: told::PriceRow) -> Self {
        Self {
            model: row.model,
            counts_as: row.counts_as,
            input: row.input,
            output: row.output,
            cache_read: row.cache_read,
            cache_write: row.cache_write,
        }
    }
}

impl From<UsagePrice> for told::PriceRow {
    fn from(row: UsagePrice) -> Self {
        Self {
            model: row.model,
            counts_as: row.counts_as,
            input: row.input,
            output: row.output,
            cache_read: row.cache_read,
            cache_write: row.cache_write,
        }
    }
}

/// Why a row of the price table cannot be saved.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct UsagePriceProblem {
    /// Which row, from 0.
    pub row: u32,
    /// What is wrong.
    pub text: String,
    /// Something is only missing, as while the row is still being filled in.
    pub unfinished: bool,
}

impl From<told::PriceProblem> for UsagePriceProblem {
    fn from(problem: told::PriceProblem) -> Self {
        Self {
            row: u32::try_from(problem.row).unwrap_or(u32::MAX),
            text: problem.text,
            unfinished: problem.unfinished,
        }
    }
}
