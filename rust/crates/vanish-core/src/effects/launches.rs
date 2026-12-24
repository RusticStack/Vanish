//! When a delegated turn may start (`DelegateLaunches.ts`). Agents start children in batches; sent all
//! at once they run an account into its limit together. So starts of one account queue here: a
//! limit holds them until it resets, a refused request slows them down, and parents take turns.
//! A turn the user starts never waits here.
//!
//! Nothing runs in the background. Time that passed is made up for by the next call, and only
//! starts that wait have a timer.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use indexmap::IndexMap;
use regex::Regex;
use serde_json::Value;
use tokio::sync::{Notify, watch};
use vanish_contracts::{
    DateTimeUtc, OrchestrationV2ProviderFailureClass as FailureClass, OrchestrationV2TurnItemError,
    OrchestrationV2TurnItemStatus as ItemStatus, ProviderInstanceId, RunAttemptId, ServerProvider,
    ServerProviderAuth, ServerProviderAuthStatus as AuthStatus, ServerProviderUsageLimits,
    ServerProviderUsageLimitsUnavailableReason as Unavailable, ServerProviderUsageWindow, ThreadId,
};

use super::worker::LaunchSlot;
use crate::model::{Clock, Error};
use crate::recovery::ActiveLimit;

/// A provider accepts a turn before it sends the first retry, so a start counts as recent for
/// this long after it was accepted.
const OBSERVATION_MS: i64 = 30_000;
const MAX_RECOVERY_WINDOW: i64 = 24;
const BACKOFF_MS: i64 = 2_000;
const IDLE_MS: i64 = 5 * 60_000;
const LONGEST_SLEEP_MS: i64 = 86_400_000;

/// A configured provider instance and what is known about its account.
#[derive(Debug, Clone)]
pub struct AccountFacts {
    pub provider: ServerProvider,
    /// The sign-in the instance uses, such as the folder of the vendor's program. Instances of a
    /// driver with the same value share an account.
    pub sign_in: Option<String>,
    /// The first check of the account has ended, also when it failed. Until then no delegated
    /// turn starts on it.
    pub checked: bool,
    /// When `provider.auth` was last read.
    pub login_checked_at: DateTimeUtc,
    /// The last full reading of the usage limits, then what was streamed since. Empty: unknown.
    pub usage: Vec<UsageReport>,
}

#[derive(Debug, Clone)]
pub struct UsageReport {
    pub limits: ServerProviderUsageLimits,
    /// Holds only the windows an update named: it can extend a wait, not end one.
    pub partial: bool,
}

/// The accounts, as the server's provider list knows them. Called under a lock of [`Launches`]:
/// an implementation must not call back into it.
pub trait Accounts: Send + Sync {
    fn list(&self) -> Vec<AccountFacts>;

    /// Marked changed after every change of [`Accounts::list`].
    fn changes(&self) -> watch::Receiver<()>;
}

/// Retries a turn announced with their delay, by failure. Kept by the turn.
pub type TimedRetries = HashMap<String, u64>;

/// Answers whether a session uses the given sign-in.
pub type LoginCheck<'a> = dyn Fn(Option<&ServerProviderAuth>) -> Option<bool> + Sync + 'a;

/// An error a turn reported. Not every error is a limit.
pub struct Observation<'a> {
    pub item: &'a OrchestrationV2TurnItemError,
    pub model: &'a str,
    /// The provider said that it is a rate limit.
    pub rate_limited: bool,
    /// `modelCooldown` of the provider's event.
    pub model_cooldown: Option<Value>,
    /// Whether the session still uses the sign-in the account has now; absent when it cannot tell.
    pub login_is_current: Option<&'a LoginCheck<'a>>,
}

// --- pressure -------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq)]
enum Pressure {
    Healthy,
    /// A stored limit may still hold: one start finds out.
    Probing(Throttle),
    Recovering(Throttle),
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Throttle {
    /// Recent starts allowed at once.
    limit: i64,
    next_at: i64,
    blocked_until: i64,
    reduced_at: i64,
}

impl Pressure {
    const fn throttle(self) -> Option<Throttle> {
        match self {
            Self::Healthy => None,
            Self::Probing(throttle) | Self::Recovering(throttle) => Some(throttle),
        }
    }

    const fn with(self, throttle: Throttle) -> Self {
        match self {
            Self::Healthy | Self::Recovering(_) => Self::Recovering(throttle),
            Self::Probing(_) => Self::Probing(throttle),
        }
    }

    const fn probe(self, now: i64) -> Self {
        match self {
            Self::Healthy => Self::Probing(Throttle {
                limit: 1,
                next_at: now,
                blocked_until: now,
                reduced_at: now,
            }),
            other => other,
        }
    }

    fn limited(self, now: i64, until: i64, recent: i64) -> Self {
        let held = self.throttle();
        let limit = held.map_or(MAX_RECOVERY_WINDOW, |held| held.limit);
        let until = held.map_or(0, |held| held.blocked_until).max(until);
        // Reports of the same burst only extend the wait.
        let reduce = held.is_none_or(|held| now - held.reduced_at >= OBSERVATION_MS);
        Self::Recovering(Throttle {
            // Discount the refused start and leave room for a turn of the user.
            limit: if reduce {
                (limit - 1).min(recent - 2).max(1)
            } else {
                limit
            },
            reduced_at: held.filter(|_| !reduce).map_or(now, |held| held.reduced_at),
            blocked_until: until,
            next_at: until.max(held.map_or(0, |held| held.next_at)),
        })
    }

    fn quota_opened(self, now: i64) -> Self {
        match self {
            Self::Healthy | Self::Probing(_) => Self::Healthy,
            Self::Recovering(held) => Self::Recovering(Throttle {
                blocked_until: held.blocked_until.max(now),
                ..held
            }),
        }
    }

    fn launched(self, now: i64) -> Self {
        let Some(held) = self.throttle() else {
            return self;
        };
        self.with(Throttle {
            next_at: now + spacing(held.limit),
            ..held
        })
    }

    fn succeeded(self, launched_at: i64) -> Self {
        match self.throttle() {
            Some(held) if launched_at >= held.blocked_until => {
                if held.limit >= MAX_RECOVERY_WINDOW - 1 {
                    return Self::Healthy;
                }
                self.with(Throttle {
                    limit: held.limit + 1,
                    ..held
                })
            }
            _ => self,
        }
    }
}

/// The time between two starts of a slowed account.
fn spacing(limit: i64) -> i64 {
    (BACKOFF_MS + limit - 1) / limit
}

// --- usage limits -----------------------------------------------------------------------------

const SCOPED_WINDOW_PREFIX: &str = "seven_day_";

/// A weekly allowance of one model family blocks only that family.
fn window_limits_model(window_id: &str, model: Option<&str>) -> bool {
    let Some(scope) = window_id.strip_prefix(SCOPED_WINDOW_PREFIX) else {
        return true;
    };
    model.is_some_and(|model| scope_token(model).contains(scope))
}

/// Lower case, with one `_` for everything between letters and digits.
fn scope_token(name: &str) -> String {
    let mut token = String::with_capacity(name.len());
    for character in name.to_lowercase().chars() {
        if character.is_ascii_alphanumeric() {
            token.push(character);
        } else if !token.ends_with('_') {
            token.push('_');
        }
    }
    token
}

fn millis(iso: &str) -> Option<i64> {
    DateTimeUtc::parse(iso).map(DateTimeUtc::epoch_millis)
}

fn reset_of(window: &ServerProviderUsageWindow) -> Option<i64> {
    window.resets_at.as_deref().and_then(millis)
}

/// The used up window that opens last (`exhaustedUsageWindow` for a whole account).
fn exhausted_window<'a>(
    driver: &str,
    windows: &'a [ServerProviderUsageWindow],
    now: i64,
) -> Option<&'a ServerProviderUsageWindow> {
    let has = |names: [&str; 2]| windows.iter().any(|w| names.contains(&w.id.as_str()));
    // Codex credits and Claude's monthly spend come after the windows of a plan, so they are a
    // limit only for an account without them.
    let ignored = match driver {
        "codex" if has(["primary", "secondary"]) => "individual",
        "claudeAgent" if has(["five_hour", "seven_day"]) => "monthly_spend",
        _ => "",
    };
    windows
        .iter()
        .filter(|window| {
            window.id != ignored
                && window.used_percent >= 100.0
                && reset_of(window).is_none_or(|reset| reset > now)
                && !(driver == "claudeAgent" && window.id.starts_with(SCOPED_WINDOW_PREFIX))
        })
        // The first of equals.
        .rev()
        .max_by_key(|window| reset_of(window).unwrap_or(0))
}

/// What a limit counts for.
#[derive(Debug, Clone, PartialEq)]
enum Scope {
    Account,
    Model(String),
    Window(String),
}

#[derive(Debug, Clone, PartialEq)]
struct QuotaHold {
    scope: Scope,
    probe_until: Option<i64>,
    /// Set for a limit read from the database: it names the instance, not the sign-in it had.
    /// Only the account's own readings can turn it into a wait.
    candidate_until: Option<i64>,
    auth: Option<ServerProviderAuth>,
    at: i64,
    /// Zero when no reset is known.
    reset: i64,
}

impl QuotaHold {
    fn deadline(&self) -> i64 {
        self.probe_until.unwrap_or(0).max(self.reset)
    }

    /// The hold after newer readings; none when they show that it ended.
    fn reconcile(&self, reports: &[Report], now: i64) -> Option<Self> {
        let mut next = Some(self.clone());
        let mut confirmed_at = self.at;
        for report in reports {
            let changed = self
                .auth
                .as_ref()
                .is_some_and(|auth| login_changed(auth, &report.auth));
            if changed && report.login_at > self.at {
                return None;
            }
            let Some(limits) = &report.limits else {
                continue;
            };
            let Some(checked_at) = millis(&limits.checked_at).filter(|at| *at > self.at) else {
                continue;
            };
            let unavailable = limits.unavailable.as_ref().map(|gone| gone.reason);
            // A subscription's limit says nothing about an API key.
            if self.candidate_until.is_some()
                && report.auth.r#type.as_deref() == Some("apiKey")
                && report.auth.status == AuthStatus::Authenticated
                && unavailable == Some(Unavailable::Unsupported)
            {
                return None;
            }
            if limits.windows.is_empty() {
                continue;
            }
            let confirmed = !report.partial && unavailable.is_none();
            let find = |matches: &dyn Fn(&str) -> bool| {
                limits.windows.iter().find(|window| matches(&window.id))
            };
            let window = match &self.scope {
                Scope::Account => exhausted_window(&report.driver, &limits.windows, now),
                Scope::Model(model) => find(&|id| {
                    !window_limits_model(id, None) && window_limits_model(id, Some(model))
                }),
                Scope::Window(window) => find(&|id| id == window),
            };
            // A model without a window needs its reset to pass.
            if self.scope != Scope::Account && window.is_none() {
                continue;
            }
            if confirmed {
                confirmed_at = checked_at;
            }
            let reset = window.and_then(reset_of);
            let Some(window) = window.filter(|window| {
                window.used_percent >= 100.0 && reset.is_none_or(|reset| reset > now)
            }) else {
                if confirmed {
                    next = None;
                }
                continue;
            };
            let Some(reset) = reset else {
                continue;
            };
            if !confirmed && reset <= next.as_ref().map_or(0, |next| next.reset) {
                continue;
            }
            next = Some(Self {
                scope: match &self.scope {
                    Scope::Window(_) => Scope::Window(window.id.clone()),
                    scope => scope.clone(),
                },
                probe_until: None,
                candidate_until: None,
                auth: Some(report.auth.clone()),
                at: confirmed_at,
                reset,
            });
        }
        next
    }
}

/// One reading of an instance's account.
#[derive(Debug, Clone)]
struct Report {
    driver: String,
    auth: ServerProviderAuth,
    login_at: i64,
    limits: Option<ServerProviderUsageLimits>,
    partial: bool,
}

impl Report {
    fn checked_at(&self) -> &str {
        self.limits.as_ref().map_or("", |limits| &limits.checked_at)
    }

    fn is_full(&self) -> bool {
        !self.partial
            && self
                .limits
                .as_ref()
                .is_some_and(|limits| !limits.windows.is_empty() && limits.unavailable.is_none())
    }
}

fn reports_of(facts: &AccountFacts) -> Vec<Report> {
    let report = |limits, partial| Report {
        driver: facts.provider.driver.to_string(),
        auth: facts.provider.auth.clone(),
        login_at: facts.login_checked_at.epoch_millis(),
        limits,
        partial,
    };
    if facts.usage.is_empty() {
        return vec![report(None, false)];
    }
    let of_usage = |usage: &UsageReport| report(Some(usage.limits.clone()), usage.partial);
    facts.usage.iter().map(of_usage).collect()
}

/// The readings of one account by all its instances, from the last full one on: later updates
/// can extend a wait but not prove that another allowance refilled.
fn current_reports(mut reports: Vec<Report>) -> Vec<Report> {
    if reports.len() == 1 {
        return reports;
    }
    let login = reports
        .iter()
        .filter(|report| report.auth.status == AuthStatus::Authenticated)
        .rev()
        .max_by_key(|report| report.login_at)
        .map(|report| report.auth.clone());
    if let Some(login) = login {
        reports.retain(|report| !login_changed(&report.auth, &login));
    }
    reports.sort_by(|a, b| a.checked_at().cmp(b.checked_at()));
    let full = reports.iter().rposition(Report::is_full).unwrap_or(0);
    reports.split_off(full)
}

/// Whether `auth` is certainly another account than `previous`.
fn login_changed(previous: &ServerProviderAuth, auth: &ServerProviderAuth) -> bool {
    let differ = |a: &Option<String>, b: &Option<String>| match (a, b) {
        (Some(a), Some(b)) => !a.is_empty() && !b.is_empty() && a != b,
        _ => false,
    };
    auth.status == AuthStatus::Authenticated
        && (differ(&auth.r#type, &previous.r#type)
            || auth.endpoint != previous.endpoint
            || differ(&auth.email, &previous.email)
            || differ(&auth.profile_id, &previous.profile_id)
            || differ(&auth.workspace_id, &previous.workspace_id))
}

/// `auth`, with what it leaves out taken from an earlier reading of the same account.
fn merged_login(previous: &ServerProviderAuth, auth: &ServerProviderAuth) -> ServerProviderAuth {
    let either = |new: &Option<String>, old: &Option<String>| new.clone().or_else(|| old.clone());
    ServerProviderAuth {
        r#type: either(&auth.r#type, &previous.r#type),
        email: either(&auth.email, &previous.email),
        profile_id: either(&auth.profile_id, &previous.profile_id),
        workspace_id: either(&auth.workspace_id, &previous.workspace_id),
        endpoint: either(&auth.endpoint, &previous.endpoint),
        ..auth.clone()
    }
}

// --- one account ------------------------------------------------------------------------------

#[derive(Debug, Clone)]
struct Job {
    instance_id: ProviderInstanceId,
    parent: ThreadId,
    attempt_id: RunAttemptId,
    model: String,
    checkout: Option<String>,
    capacity: usize,
    arrival: u64,
    /// When the parent had its last turn.
    parent_turn: u64,
    /// Set once granted: a start that must wait again goes before the others.
    grant_order: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    /// May start, and waits for its checkout.
    Granted,
    Starting,
    /// Granted for a sign-in that is gone.
    Stale,
}

#[derive(Debug, Clone)]
struct Launch {
    job: Job,
    launched_at: i64,
    accepted_at: Option<i64>,
    phase: Phase,
    checkout: Option<String>,
}

#[derive(Debug)]
struct Account {
    login: Option<(ServerProviderAuth, i64)>,
    quota: Option<QuotaHold>,
    pressure: Pressure,
    model_resets: IndexMap<String, QuotaHold>,
    pending: Vec<Job>,
    launches: IndexMap<RunAttemptId, Launch>,
}

impl Default for Account {
    fn default() -> Self {
        Self {
            login: None,
            quota: None,
            pressure: Pressure::Healthy,
            model_resets: IndexMap::new(),
            pending: Vec::new(),
            launches: IndexMap::new(),
        }
    }
}

impl Account {
    fn update_login(&mut self, auth: &ServerProviderAuth, at: i64) {
        if auth.status != AuthStatus::Authenticated {
            return;
        }
        let login = match &self.login {
            Some((_, previous_at)) if at <= *previous_at => return,
            Some((previous, _)) if !login_changed(previous, auth) => merged_login(previous, auth),
            Some(_) => {
                // An accepted turn says something about the previous account only.
                self.launches.retain(|_, launch| {
                    launch.phase = Phase::Stale;
                    launch.accepted_at.is_none()
                });
                if self
                    .quota
                    .as_ref()
                    .is_some_and(|hold| hold.candidate_until.is_none())
                {
                    self.quota = None;
                }
                self.model_resets.clear();
                if !matches!(self.pressure, Pressure::Probing(_)) {
                    self.pressure = Pressure::Healthy;
                }
                auth.clone()
            }
            None => auth.clone(),
        };
        self.login = Some((login, at));
    }

    fn recent_launches(&self) -> i64 {
        let starting = |launch: &&Launch| launch.phase == Phase::Starting;
        i64::try_from(self.launches.values().filter(starting).count()).unwrap_or(i64::MAX)
    }

    fn limit(&mut self, now: i64, until: i64) {
        self.pressure = self.pressure.limited(now, until, self.recent_launches());
    }

    fn model_blocked(&self, model: &str) -> bool {
        !model.is_empty()
            && (self.model_resets.contains_key(model)
                || self.model_resets.values().any(|hold| {
                    matches!(&hold.scope, Scope::Window(id) if window_limits_model(id, Some(model)))
                }))
    }

    fn is_held(&self, now: i64) -> bool {
        self.quota
            .as_ref()
            .is_some_and(|hold| hold.deadline() > now)
    }

    /// The next start: a granted one that waits again, else the first of the parent whose turn
    /// is longest ago.
    fn next_job(&self, busy_checkouts: &HashSet<String>) -> Option<usize> {
        let ready = |job: &Job| {
            job.checkout
                .as_ref()
                .is_none_or(|checkout| !busy_checkouts.contains(checkout))
                && !self.model_blocked(&job.model)
        };
        let ready: Vec<(usize, &Job)> = self
            .pending
            .iter()
            .enumerate()
            .filter(|(_, job)| ready(job))
            .collect();
        let again = ready
            .iter()
            .filter_map(|(index, job)| job.grant_order.map(|order| (order, *index)))
            .min();
        if let Some((_, index)) = again {
            return Some(index);
        }
        let mut heads: IndexMap<&ThreadId, (usize, &Job)> = IndexMap::new();
        for (index, job) in ready {
            let head = heads.entry(&job.parent).or_insert((index, job));
            if job.arrival < head.1.arrival {
                *head = (index, job);
            }
        }
        heads
            .into_values()
            .min_by_key(|(_, job)| job.parent_turn)
            .map(|(index, _)| index)
    }

    /// Applies newer readings to the limits of single models, and finds such limits in them.
    fn reconcile_models(&mut self, reports: &[Report], now: i64, mut since: i64) {
        for key in self.model_resets.keys().cloned().collect::<Vec<_>>() {
            let Some(hold) = self.model_resets.get(&key) else {
                continue;
            };
            since = since.min(hold.at);
            if let Some(next) = hold.reconcile(reports, now) {
                self.model_resets.insert(key, next);
            } else {
                self.model_resets.shift_remove(&key);
                if !self.pending.is_empty() {
                    self.limit(now, now);
                }
            }
        }
        for limits in reports.iter().filter_map(|report| report.limits.as_ref()) {
            for window in &limits.windows {
                if window.used_percent < 100.0
                    || self.model_resets.contains_key(&window.id)
                    || window_limits_model(&window.id, None)
                {
                    continue;
                }
                // Claude can publish a used up window before the turn's end names the model.
                if millis(&limits.checked_at).is_some_and(|at| at <= since) {
                    let hold = self.model_resets.values().find(|hold| {
                        matches!(&hold.scope, Scope::Model(model)
                            if window_limits_model(&window.id, Some(model)))
                            && Some(hold.reset) == reset_of(window)
                    });
                    if let Some(mut hold) = hold.cloned() {
                        hold.scope = Scope::Window(window.id.clone());
                        self.model_resets.insert(window.id.clone(), hold);
                    }
                    continue;
                }
                let unknown = QuotaHold {
                    scope: Scope::Window(window.id.clone()),
                    probe_until: None,
                    candidate_until: None,
                    auth: None,
                    at: since,
                    reset: 0,
                };
                if let Some(hold) = unknown
                    .reconcile(reports, now)
                    .filter(|hold| hold.reset > 0)
                {
                    self.model_resets.insert(window.id.clone(), hold);
                }
            }
        }
    }

    /// Applies newer readings: a new sign-in or a refill ends a wait early.
    fn reconcile(&mut self, reports: &[Report], now: i64) {
        for report in reports {
            self.update_login(&report.auth, report.login_at);
        }
        let since = self.quota.as_ref().map_or(i64::MAX, |hold| hold.at);
        self.reconcile_models(reports, now, since);
        let Some(hold) = self.quota.take() else {
            return;
        };
        let next = hold.reconcile(reports, now);
        match &next {
            None => self.pressure = self.pressure.quota_opened(now),
            Some(next) => {
                if *next != hold
                    && next.reset > 0
                    && !matches!(self.pressure, Pressure::Recovering(_))
                {
                    self.limit(now, now);
                }
            }
        }
        self.quota = next;
    }

    /// Takes over what was found out before the instance's account was known.
    fn take_over(&mut self, previous: (Option<QuotaHold>, Pressure)) {
        let (quota, pressure) = previous;
        if let Some(quota) = quota
            && self
                .quota
                .as_ref()
                .is_none_or(|own| quota.reset > own.reset)
        {
            self.quota = Some(quota);
        }
        let blocked = |pressure: Pressure| pressure.throttle().map_or(0, |held| held.blocked_until);
        if self.pressure == Pressure::Healthy
            || (matches!(pressure, Pressure::Recovering(_))
                && blocked(pressure) > blocked(self.pressure))
        {
            self.pressure = pressure;
        }
    }
}

// --- all accounts -----------------------------------------------------------------------------

struct State {
    /// The account that granted last is last.
    accounts: IndexMap<String, Account>,
    /// The account each instance had when its sign-in was last known.
    known: HashMap<ProviderInstanceId, (Option<String>, String)>,
    sequence: u64,
    /// When time alone changes something next.
    deadline: Option<i64>,
    changes: watch::Receiver<()>,
    /// What the worker was told last.
    reported: Vec<(String, Option<String>)>,
}

impl State {
    fn account_key(&mut self, id: &ProviderInstanceId, facts: Option<&AccountFacts>) -> String {
        let individual = format!("instance:{id}");
        let Some((facts, sign_in)) = facts.and_then(|f| f.sign_in.as_ref().map(|s| (f, s))) else {
            return individual;
        };
        let auth = &facts.provider.auth;
        let unknown = auth.status == AuthStatus::Unknown;
        let known = self
            .known
            .get(id)
            .filter(|(of, _)| of.as_ref() == Some(sign_in))
            .map(|(_, key)| key.clone());
        // A failed check says nothing about the account, so it stays the one it was.
        if unknown
            && auth.r#type.is_none()
            && auth.endpoint.is_none()
            && let Some(known) = known
        {
            return known;
        }
        let own_key = matches!(
            auth.r#type.as_deref(),
            Some("apiKey" | "customEndpoint" | "bedrock" | "vertex")
        );
        let named =
            auth.email.is_some() || auth.workspace_id.is_some() || auth.profile_id.is_some();
        let key = if auth.endpoint.is_none() && !own_key && (unknown || named) {
            format!("sign-in:{}\0{sign_in}", facts.provider.driver)
        } else {
            individual
        };
        let previous = known
            .filter(|known| *known != key)
            .and_then(|known| self.accounts.get(&known))
            .filter(|account| account.login.is_none())
            .map(|account| (account.quota.clone(), account.pressure));
        if let Some(previous) = previous {
            self.accounts
                .entry(key.clone())
                .or_default()
                .take_over(previous);
        }
        self.known
            .insert(id.clone(), (Some(sign_in.clone()), key.clone()));
        key
    }

    /// Every account's readings.
    fn readings(&mut self, list: &[AccountFacts]) -> IndexMap<String, Vec<Report>> {
        let mut readings: IndexMap<String, Vec<Report>> = IndexMap::new();
        for facts in list {
            let key = self.account_key(&facts.provider.instance_id, Some(facts));
            readings.entry(key).or_default().extend(reports_of(facts));
        }
        for reports in readings.values_mut() {
            *reports = current_reports(std::mem::take(reports));
        }
        readings
    }

    /// Moves waiting starts of an instance whose sign-in changed to its new account.
    fn move_pending(&mut self, id: &ProviderInstanceId, key: &str) {
        let mut moved = Vec::new();
        for (other, account) in &mut self.accounts {
            if other != key {
                moved.extend(account.pending.extract_if(.., |job| job.instance_id == *id));
            }
        }
        if !moved.is_empty() {
            self.accounts
                .entry(key.to_owned())
                .or_default()
                .pending
                .extend(moved);
        }
    }

    fn refresh(&mut self, accounts: &dyn Accounts, now: i64) {
        if !self.changes.has_changed().unwrap_or(false) {
            return;
        }
        self.changes.mark_unchanged();
        if self.accounts.is_empty() {
            return;
        }
        let list = accounts.list();
        let readings = self.readings(&list);
        for facts in &list {
            let id = &facts.provider.instance_id;
            let key = self.account_key(id, Some(facts));
            self.move_pending(id, &key);
        }
        for (key, reports) in readings {
            if let Some(account) = self.accounts.get_mut(&key) {
                account.reconcile(&reports, now);
            }
        }
    }

    fn next_sequence(&mut self) -> u64 {
        self.sequence += 1;
        self.sequence
    }

    fn enqueue(&mut self, job: &Job, facts: Option<&AccountFacts>) {
        let key = self.account_key(&job.instance_id, facts);
        self.move_pending(&job.instance_id, &key);
        let account = self.accounts.entry(key).or_default();
        if let Some(facts) = facts {
            let at = facts.login_checked_at.epoch_millis();
            account.update_login(&facts.provider.auth, at);
        }
        account.pending.push(job.clone());
    }

    fn is_pending(&self, attempt_id: &RunAttemptId) -> bool {
        let mut jobs = self.accounts.values().flat_map(|account| &account.pending);
        jobs.any(|job| job.attempt_id == *attempt_id)
    }

    fn take_launch(&mut self, attempt_id: &RunAttemptId) -> Option<Launch> {
        let mut accounts = self.accounts.values_mut();
        accounts.find_map(|account| account.launches.shift_remove(attempt_id))
    }

    /// Lets every start go that may go now. Returns whether one did.
    fn dispatch(&mut self, now: i64) -> bool {
        let mut deadline = i64::MAX;
        // A slow start gives its place in the lane back after a while, but counts for its
        // account until it is accepted.
        let mut occupied = 0;
        let mut starting: HashMap<String, usize> = HashMap::new();
        let mut busy_checkouts = HashSet::new();
        for (key, account) in &mut self.accounts {
            let pressure = &mut account.pressure;
            account.launches.retain(|_, launch| {
                busy_checkouts.extend(launch.checkout.clone());
                let until = launch.accepted_at.unwrap_or(launch.launched_at) + OBSERVATION_MS;
                if until > now {
                    deadline = deadline.min(until);
                }
                if launch.accepted_at.is_some() {
                    if until <= now {
                        *pressure = pressure.succeeded(launch.launched_at);
                    }
                    return until > now;
                }
                if until > now {
                    occupied += 1;
                } else if launch.phase == Phase::Granted {
                    return true;
                }
                if launch.phase != Phase::Stale {
                    *starting.entry(key.clone()).or_default() += 1;
                }
                true
            });
        }
        let mut granted = false;
        let mut queue: VecDeque<String> = self.accounts.keys().cloned().collect();
        while let Some(key) = queue.pop_front() {
            let Some(account) = self.accounts.get_mut(&key) else {
                continue;
            };
            let resets = account.model_resets.len();
            account.model_resets.retain(|_, hold| {
                if hold.reset > now {
                    deadline = deadline.min(hold.reset);
                }
                hold.reset > now
            });
            for _ in account.model_resets.len()..resets {
                account.limit(now, now);
            }
            if let Some(hold) = &account.quota {
                let until = hold.deadline();
                if until > now {
                    deadline = deadline.min(until);
                    continue;
                }
                if hold.reset > 0 {
                    account.quota = None;
                    account.pressure = account.pressure.quota_opened(now);
                }
            }
            let throttle = account.pressure.throttle();
            if account.pending.is_empty() {
                if account.recent_launches() > 0 || !account.model_resets.is_empty() {
                    continue;
                }
                let idle_at = throttle.map_or(now, |held| held.blocked_until + IDLE_MS);
                if idle_at > now {
                    deadline = deadline.min(idle_at);
                    continue;
                }
                account.pressure = Pressure::Healthy;
                let candidate = account.quota.as_ref().and_then(|hold| hold.candidate_until);
                if let Some(until) = candidate.filter(|until| *until > now) {
                    deadline = deadline.min(until);
                } else if account.launches.is_empty() {
                    self.accounts.shift_remove(&key);
                }
                continue;
            }
            if let Some(held) = throttle {
                if account.recent_launches() >= held.limit {
                    continue;
                }
                // Grants are spaced too, so that one opening does not send a whole batch.
                let next_at = account
                    .launches
                    .values()
                    .filter(|launch| launch.phase == Phase::Granted)
                    .map(|launch| launch.launched_at + spacing(held.limit))
                    .fold(held.next_at, i64::max);
                if next_at > now {
                    deadline = deadline.min(next_at);
                    continue;
                }
            }
            let Some(index) = account.next_job(&busy_checkouts) else {
                continue;
            };
            let local = starting.entry(key.clone()).or_default();
            let capacity = account.pending[index].capacity;
            if occupied >= capacity || *local >= capacity {
                continue;
            }
            let mut job = account.pending.remove(index);
            if job.grant_order.is_none() {
                self.sequence += 1;
                job.grant_order = Some(self.sequence);
                // The parent's other children go behind the other parents.
                for sibling in &mut account.pending {
                    if sibling.parent == job.parent {
                        sibling.parent_turn = self.sequence;
                    }
                }
            }
            occupied += 1;
            *local += 1;
            busy_checkouts.extend(job.checkout.clone());
            account.launches.insert(
                job.attempt_id.clone(),
                Launch {
                    launched_at: now,
                    accepted_at: None,
                    phase: Phase::Granted,
                    checkout: job.checkout.clone(),
                    job,
                },
            );
            deadline = deadline.min(now + OBSERVATION_MS);
            granted = true;
            if let Some(account) = self.accounts.shift_remove(&key) {
                self.accounts.insert(key.clone(), account);
            }
            queue.push_back(key);
        }
        self.deadline = Some(deadline).filter(|deadline| *deadline < i64::MAX);
        granted
    }
}

/// The starts of delegated turns, by account.
pub struct Launches {
    accounts: Arc<dyn Accounts>,
    clock: Arc<dyn Clock>,
    state: Mutex<State>,
    wake: Notify,
}

impl Launches {
    #[must_use]
    pub fn new(accounts: Arc<dyn Accounts>, clock: Arc<dyn Clock>) -> Arc<Self> {
        let changes = accounts.changes();
        Arc::new(Self {
            accounts,
            clock,
            state: Mutex::new(State {
                accounts: IndexMap::new(),
                known: HashMap::new(),
                sequence: 0,
                deadline: None,
                changes,
                reported: Vec::new(),
            }),
            wake: Notify::new(),
        })
    }

    fn now(&self) -> i64 {
        self.clock.now().epoch_millis()
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Does `act` after all that time and the accounts changed since the last call.
    fn update<T>(&self, act: impl FnOnce(&mut State, i64) -> T) -> T {
        let mut state = self.lock();
        let now = self.now();
        let mut granted = false;
        while let Some(at) = state.deadline.filter(|at| *at <= now) {
            granted |= state.dispatch(at);
        }
        state.refresh(&*self.accounts, now);
        granted |= state.dispatch(now);
        let result = act(&mut state, now);
        granted |= state.dispatch(now);
        drop(state);
        if granted {
            self.wake.notify_waiters();
        }
        result
    }

    /// [`Launches::update` for something that may let another start go or change when.
    fn change<T>(&self, act: impl FnOnce(&mut State, i64) -> T) -> T {
        let result = self.update(act);
        self.wake.notify_waiters();
        result
    }

    fn facts(&self, id: &ProviderInstanceId) -> Option<AccountFacts> {
        let mut list = self.accounts.list().into_iter();
        list.find(|facts| facts.provider.instance_id == *id)
    }

    /// Waits until the delegated turn may start. The slot is given back before the wait. An
    /// instance that is not configured does not wait: its start fails by itself.
    ///
    /// Dropping the future gives the place in the queue up; dropping the admission before
    /// [`Launches::accepted`] makes room for another start.
    #[allow(clippy::too_many_arguments)]
    pub async fn acquire(
        self: &Arc<Self>,
        instance_id: &ProviderInstanceId,
        parent: &ThreadId,
        attempt_id: &RunAttemptId,
        slot: &LaunchSlot,
        model: &str,
        checkout: Option<&str>,
    ) -> Result<Admission, Error> {
        let arrival = self.lock().next_sequence();
        let mut admission = Admission {
            launches: Arc::clone(self),
            slot: slot.clone(),
            job: Job {
                instance_id: instance_id.clone(),
                parent: parent.clone(),
                attempt_id: attempt_id.clone(),
                model: model.to_owned(),
                checkout: checkout.map(str::to_owned),
                capacity: slot.capacity,
                arrival,
                parent_turn: arrival,
                grant_order: None,
            },
        };
        admission.wait().await?;
        Ok(admission)
    }

    /// Queues the job, in its old place if it was granted before, and waits for the grant.
    async fn granted(&self, job: &mut Job) {
        let mut changes = self.accounts.changes();
        let mut queued = false;
        loop {
            let woken = self.wake.notified();
            tokio::pin!(woken);
            woken.as_mut().enable();
            let unchecked = self.update(|state, _| {
                if queued {
                    return false;
                }
                if let Some(launch) = state.take_launch(&job.attempt_id) {
                    *job = launch.job;
                }
                let facts = self.facts(&job.instance_id);
                // Nothing is known about this account yet, so nothing starts on it.
                if facts.as_ref().is_some_and(|facts| !facts.checked) {
                    return true;
                }
                state.enqueue(job, facts.as_ref());
                queued = true;
                false
            });
            let deadline = {
                let state = self.lock();
                if !unchecked && !state.is_pending(&job.attempt_id) {
                    return;
                }
                state.deadline
            };
            tokio::select! {
                () = woken => {}
                () = changed(&mut changes) => {}
                () = self.reached(deadline) => {}
            }
        }
    }

    async fn reached(&self, deadline: Option<i64>) {
        let Some(deadline) = deadline else {
            return std::future::pending().await;
        };
        let wait = (deadline - self.now()).clamp(1, LONGEST_SLEEP_MS);
        tokio::time::sleep(Duration::from_millis(wait.unsigned_abs())).await;
    }

    /// The provider took the prompt of the attempt.
    pub fn accepted(&self, attempt_id: &RunAttemptId) {
        self.change(|state, now| {
            for account in state.accounts.values_mut() {
                let Some(launch) = account.launches.get_mut(attempt_id) else {
                    continue;
                };
                if launch.phase == Phase::Stale {
                    account.launches.shift_remove(attempt_id);
                } else if launch.accepted_at.is_none() {
                    launch.accepted_at = Some(now);
                }
            }
        });
    }

    /// The attempt ended, or never started.
    pub fn finish(&self, attempt_id: &RunAttemptId, succeeded: bool) {
        self.change(|state, _| {
            for account in state.accounts.values_mut() {
                if let Some(launch) = account.launches.shift_remove(attempt_id)
                    && succeeded
                    && launch.phase != Phase::Stale
                {
                    account.pressure = account.pressure.succeeded(launch.launched_at);
                }
            }
        });
    }

    /// Takes note of an error that a turn of the instance reported, also of a turn the user
    /// started.
    pub fn observe(
        &self,
        instance_id: &ProviderInstanceId,
        observation: Observation<'_>,
        timed_retries: &mut TimedRetries,
    ) {
        let item = observation.item;
        let Some(timing) = retry_at(item, observation.rate_limited, timed_retries) else {
            return;
        };
        let cooldown = observation.model_cooldown.as_ref();
        let account_reset = cooldown.and_then(|cooldown| cooldown.get("accountResetAt"));
        let reset = if cooldown.is_some() {
            account_reset
                .and_then(Value::as_str)
                .and_then(millis)
                .unwrap_or(0)
        } else {
            timing.reset
        };
        self.change(|state, now| {
            let (facts, reports, key) = self.readings_of(state, instance_id);
            let account = state.accounts.entry(key).or_default();
            for report in reports.iter().flatten() {
                account.update_login(&report.auth, report.login_at);
            }
            let reported = facts.as_ref().map(|facts| &facts.provider.auth);
            let auth = account
                .login
                .as_ref()
                .map(|(auth, _)| auth)
                .or(reported)
                .cloned();
            let retry_login = auth.as_ref().filter(|_| item.status == ItemStatus::Running);
            let current = observation
                .login_is_current
                .and_then(|is_current| is_current(retry_login));
            // The turn runs on the account the user signed out of.
            if current == Some(false) {
                return;
            }
            // A retry of a new session can come before its own instance's sign-in is read.
            let is_new_session = current == Some(true)
                && retry_login
                    .is_some_and(|auth| auth.email.is_some() && auth.workspace_id.is_some());
            if !is_new_session
                && let (Some(reported), Some(auth)) = (reported, &auth)
                && login_changed(reported, auth)
            {
                return;
            }
            let holds_account = reset > now
                || account_reset.is_some_and(Value::is_null)
                || (cooldown.is_none() && item.failure.class == FailureClass::UsageLimit);
            if !holds_account && cooldown.is_none() {
                account.limit(now, timing.until);
                return;
            }
            if let Some(cooldown) = cooldown
                && let Some(end) = cooldown
                    .get("resetAt")
                    .and_then(Value::as_str)
                    .and_then(millis)
            {
                let window = cooldown.get("windowId").and_then(Value::as_str);
                let id = window.unwrap_or(observation.model).to_owned();
                let known = account.model_resets.get(&id).map_or(0, |hold| hold.reset);
                if end > now.max(known) {
                    let scope = match window {
                        Some(window) => Scope::Window(window.to_owned()),
                        None => Scope::Model(observation.model.to_owned()),
                    };
                    let hold = QuotaHold {
                        scope,
                        probe_until: None,
                        candidate_until: None,
                        auth: auth.clone(),
                        at: timing.at,
                        reset: end,
                    };
                    account.model_resets.insert(id, hold);
                }
            }
            if let Some(reports) = &reports {
                account.reconcile_models(reports, now, timing.at);
            }
            if !holds_account {
                return;
            }
            let hold = QuotaHold {
                scope: Scope::Account,
                probe_until: None,
                candidate_until: None,
                auth,
                at: timing.at,
                reset,
            };
            account.hold(hold, reports.as_deref(), now);
            account.limit(now, timing.until);
        });
    }

    /// Takes note of a limit an earlier process ran into, before the first effect starts. The
    /// account may have another sign-in since, so it only holds starts for as long as the
    /// account's own readings say, and else lets one start find out.
    pub fn observe_persisted(&self, limit: &ActiveLimit) {
        let id = &limit.provider_instance_id;
        let at = limit.updated_at.epoch_millis();
        let reset = limit.reset_at.as_deref().and_then(millis).unwrap_or(0);
        self.change(|state, now| {
            let (facts, reports, key) = self.readings_of(state, id);
            let is_claude = facts
                .as_ref()
                .is_some_and(|facts| facts.provider.driver.as_str() == "claudeAgent");
            // Claude can report a known account limit next to an undated limit of a model.
            if limit.reset_at.is_none() && !is_claude {
                return;
            }
            let account = state.accounts.entry(key).or_default();
            for report in reports.iter().flatten() {
                account.update_login(&report.auth, report.login_at);
            }
            if let Some(reports) = &reports {
                account.reconcile_models(reports, now, at);
            }
            let first_check = facts.is_some_and(|facts| !facts.checked);
            let longest = Some(reset).filter(|reset| *reset > 0).unwrap_or(i64::MAX);
            let hold = QuotaHold {
                scope: Scope::Account,
                probe_until: first_check.then(|| longest.min(now + OBSERVATION_MS)),
                candidate_until: Some(reset),
                auth: None,
                at,
                reset: 0,
            };
            match account.hold(hold, reports.as_deref(), now) {
                Some(reset) if reset > 0 => account.limit(now, at),
                Some(_) => account.pressure = account.pressure.probe(now),
                None => {}
            }
        });
    }

    fn readings_of(
        &self,
        state: &mut State,
        id: &ProviderInstanceId,
    ) -> (Option<AccountFacts>, Option<Vec<Report>>, String) {
        let list = self.accounts.list();
        let mut readings = state.readings(&list);
        let facts = list
            .into_iter()
            .find(|facts| facts.provider.instance_id == *id);
        let key = state.account_key(id, facts.as_ref());
        (facts, readings.shift_remove(&key), key)
    }

    /// Instances, or models of them, whose delegated turns would only wait: the worker leaves
    /// them in the outbox.
    #[must_use]
    pub fn quota_blocks(&self) -> Vec<(String, Option<String>)> {
        self.update(|state, now| {
            let blocks = self.blocks(state, now);
            state.reported.clone_from(&blocks);
            blocks
        })
    }

    fn blocks(&self, state: &mut State, now: i64) -> Vec<(String, Option<String>)> {
        let mut blocked = Vec::new();
        for facts in self.accounts.list() {
            let id = &facts.provider.instance_id;
            let key = state.account_key(id, Some(&facts));
            let Some(account) = state.accounts.get(&key) else {
                continue;
            };
            if account.is_held(now) {
                blocked.push((id.to_string(), None));
                continue;
            }
            // A child keeps the model name its parent wrote, which can be an alias.
            for model in &facts.provider.models {
                let aliases = model.aliases.iter().flatten();
                for name in std::iter::once(&model.slug).chain(aliases) {
                    if account.model_blocked(name) {
                        blocked.push((id.to_string(), Some(name.clone())));
                    }
                }
            }
        }
        blocked
    }

    /// Resolves when something [`Launches::quota_blocks`] last returned is not blocked any more.
    pub async fn quota_changed(&self) {
        let mut changes = self.accounts.changes();
        loop {
            let woken = self.wake.notified();
            tokio::pin!(woken);
            woken.as_mut().enable();
            let (opened, deadline) = self.update(|state, now| {
                let blocks = self.blocks(state, now);
                let opened = state.reported.iter().any(|block| !blocks.contains(block));
                (opened, state.deadline)
            });
            if opened {
                return;
            }
            tokio::select! {
                () = woken => {}
                () = changed(&mut changes) => {}
                () = self.reached(deadline) => {}
            }
        }
    }
}

impl Account {
    /// Adds a limit of the whole account, as far as the readings do not show that it is over.
    /// Returns its reset, zero when none is known.
    fn hold(&mut self, hold: QuotaHold, reports: Option<&[Report]>, now: i64) -> Option<i64> {
        let candidate = hold.candidate_until;
        let quota = match reports {
            Some(reports) => hold.reconcile(reports, now)?,
            None => hold,
        };
        let reset = quota.reset;
        match &self.quota {
            Some(previous) if reset <= previous.reset => {
                if previous.reset == 0 {
                    let newer = if previous.at > quota.at {
                        previous
                    } else {
                        &quota
                    };
                    self.quota = Some(QuotaHold {
                        candidate_until: match (previous.candidate_until, candidate) {
                            (Some(a), Some(b)) => Some(a.max(b)),
                            _ => newer.candidate_until,
                        },
                        probe_until: previous.probe_until.max(quota.probe_until),
                        ..newer.clone()
                    });
                }
            }
            _ => self.quota = Some(quota),
        }
        Some(reset)
    }
}

/// Completes when the accounts change; never once the server let go of them.
async fn changed(changes: &mut watch::Receiver<()>) {
    if changes.changed().await.is_err() {
        std::future::pending::<()>().await;
    }
}

/// A delegated turn may start. Dropped before the provider accepted it, its place is free again.
pub struct Admission {
    launches: Arc<Launches>,
    slot: LaunchSlot,
    job: Job,
}

impl Admission {
    async fn wait(&mut self) -> Result<(), Error> {
        self.slot.set_resend_waiting(true).await?;
        self.slot.release();
        self.launches.granted(&mut self.job).await;
        self.slot.set_resend_waiting(false).await
    }

    /// Whether the turn may still start, asked right before the prompt goes out. If not, call
    /// [`Admission::retry`].
    #[must_use]
    pub fn valid(&self) -> bool {
        let launches = &self.launches;
        let valid = launches.update(|state, now| {
            let facts = launches.facts(&self.job.instance_id);
            if facts.as_ref().is_some_and(|facts| !facts.checked) {
                return false;
            }
            let key = state.account_key(&self.job.instance_id, facts.as_ref());
            let Some(account) = state.accounts.get_mut(&key) else {
                return false;
            };
            if let Some(facts) = &facts {
                let at = facts.login_checked_at.epoch_millis();
                account.update_login(&facts.provider.auth, at);
            }
            let held = account.quota.as_ref().is_some_and(|hold| hold.reset > 0)
                || account.model_blocked(&self.job.model);
            let phase = account
                .launches
                .get(&self.job.attempt_id)
                .map(|launch| launch.phase);
            match phase {
                None | Some(Phase::Stale) => return false,
                Some(_) if held => return false,
                Some(Phase::Starting) => return true,
                Some(Phase::Granted) => {}
            }
            let recent = account.recent_launches();
            if let Some(throttle) = account.pressure.throttle()
                && (throttle.next_at > now || recent >= throttle.limit)
            {
                return false;
            }
            // Waiting for a checkout can outlast the place in the lane, and several can come free
            // at once, so the room is counted again here.
            let capacity = self.job.capacity;
            let occupied = state
                .accounts
                .values()
                .flat_map(|account| account.launches.values())
                .filter(|launch| {
                    launch.accepted_at.is_none()
                        && launch.phase != Phase::Granted
                        && launch.launched_at + OBSERVATION_MS > now
                })
                .count();
            let Some(account) = state.accounts.get_mut(&key) else {
                return false;
            };
            let starting =
                |launch: &&Launch| launch.accepted_at.is_none() && launch.phase == Phase::Starting;
            let local = account.launches.values().filter(starting).count();
            if occupied >= capacity || local >= capacity {
                return false;
            }
            if let Some(launch) = account.launches.get_mut(&self.job.attempt_id) {
                launch.launched_at = now;
                launch.phase = Phase::Starting;
                launch.checkout = None;
            }
            account.pressure = account.pressure.launched(now);
            true
        });
        launches.wake.notify_waiters();
        valid
    }

    /// Waits again, before the starts that were never let go.
    pub async fn retry(&mut self) -> Result<(), Error> {
        self.wait().await
    }
}

impl Drop for Admission {
    fn drop(&mut self) {
        let attempt_id = &self.job.attempt_id;
        self.launches.change(|state, _| {
            for account in state.accounts.values_mut() {
                let pending = account.pending.len();
                account.pending.retain(|job| job.attempt_id != *attempt_id);
                let unaccepted = |launch: &Launch| launch.accepted_at.is_none();
                if account.pending.len() == pending
                    && account.launches.get(attempt_id).is_some_and(unaccepted)
                {
                    account.launches.shift_remove(attempt_id);
                }
            }
        });
    }
}

struct Timing {
    at: i64,
    /// Zero when the provider named none.
    reset: i64,
    /// Until when no other start should go.
    until: i64,
}

const PRESSURE_CODES: [&str; 5] = [
    "serverOverloaded",
    "429",
    "api_error_529",
    "overloaded",
    "rate_limit",
];

static PRESSURE_MESSAGE: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(?:HTTP(?: status)?[: ]+429|429 Too Many Requests|rate limit exceeded)\b")
        .ok()
});

/// What an error says about the next start; nothing when it is no limit.
fn retry_at(
    item: &OrchestrationV2TurnItemError,
    rate_limited: bool,
    timed_retries: &mut TimedRetries,
) -> Option<Timing> {
    // The failed retry and the end of a Codex continuation can name different turns. The
    // provider thread and the start of the retry are the same in both.
    let key = match (&item.provider_thread_id, item.started_at) {
        (Some(thread), Some(started)) => format!("{thread}\0{}", started.epoch_millis()),
        _ => item.id.to_string(),
    };
    let failed = item.status == ItemStatus::Failed;
    if !failed {
        timed_retries.remove(&key);
        if item.status != ItemStatus::Running || item.retry.is_none() {
            return None;
        }
    }
    let failure = &item.failure;
    let is_pressure = rate_limited
        || failure.class == FailureClass::UsageLimit
        || failure
            .code
            .as_deref()
            .is_some_and(|code| PRESSURE_CODES.contains(&code))
        || PRESSURE_MESSAGE
            .as_ref()
            .is_some_and(|message| message.is_match(&failure.message));
    if !is_pressure {
        return None;
    }
    let at = item.updated_at.epoch_millis();
    let reset = failure
        .reset_at
        .iter()
        .flatten()
        .find_map(|reset| millis(reset))
        .unwrap_or(0);
    let timing = |until| Some(Timing { at, reset, until });
    if let Some(retry) = &item.retry
        && let Some(delay) = retry.retry_delay_ms
    {
        if !failed {
            timed_retries.insert(key, retry.attempt);
            return timing(at.saturating_add_unsigned(delay));
        }
        // The turn ended with a retry whose delay was counted already.
        if timed_retries.get(&key) == Some(&retry.attempt) {
            return timing(at);
        }
    }
    timing(if reset > at { at } else { at + BACKOFF_MS })
}

#[cfg(test)]
mod tests;
