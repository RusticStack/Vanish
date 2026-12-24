//! How much of every account's limits is used, as far as the vendors' own programs say it.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use indexmap::IndexMap;
use vanish_contracts::{
    HttpQuotaAccountWindowsItemKind as Kind, ServerProvider, ServerProviderAuthStatus,
    ServerProviderAvailability, ServerProviderUsageLimits,
    ServerProviderUsageLimitsUnavailableReason as Reason, ServerProviderUsageWindow,
    UsageLimitSourceSnapshot,
};

use super::report::{ServerRow, ServerTone, Standing};
use super::window::millis;
use crate::{Phase, ServerKey, ServerSnapshot};

/// A limit: how much of it is used, and when it starts over.
#[derive(Debug, Clone, PartialEq)]
pub struct LimitWindow {
    pub id: String,
    pub kind: Kind,
    pub label: String,
    pub used_percent: f64,
    pub resets_at: Option<i64>,
    /// How long it runs, when the program says so.
    pub minutes: Option<u64>,
}

/// An account and its limits. One that is signed in on several servers is there once.
#[derive(Debug, Clone, PartialEq)]
pub struct LimitAccount {
    pub key: String,
    /// The driver's name; none for a number read from an address of the owner.
    pub driver: Option<String>,
    pub name: String,
    pub plan: Option<String>,
    pub color: Option<String>,
    pub servers: Vec<String>,
    /// Where it is asked about: the server and the account's id there.
    pub at: Option<(String, String)>,
    pub checked_at: i64,
    pub windows: Vec<LimitWindow>,
    /// Why there is nothing to show.
    pub problem: Option<String>,
    /// Its server may not read its files yet.
    pub needs_access: bool,
    /// Resets the vendor has granted and that are not used yet.
    pub resets: u64,
    pub resets_expire_at: Option<i64>,
    /// The vendor's own page with its usage: label and address.
    pub page: Option<(String, String)>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Limits {
    pub standing: Standing,
    pub servers: Vec<ServerRow>,
    /// Numbers are on their way.
    pub busy: bool,
    pub accounts: Vec<LimitAccount>,
    pub notes: Vec<String>,
}

fn window(window: &ServerProviderUsageWindow) -> LimitWindow {
    LimitWindow {
        id: window.id.clone(),
        kind: window.kind,
        label: window.label.clone(),
        used_percent: window.used_percent.clamp(0.0, 100.0),
        resets_at: window.resets_at.as_deref().and_then(millis),
        minutes: window.window_duration_mins,
    }
}

/// A plan with seats spends credits only after its windows. An empty credit balance is a limit
/// only on plans without those.
fn windows(driver: &str, limits: &ServerProviderUsageLimits) -> Vec<LimitWindow> {
    let by_plan = driver == "codex"
        && limits
            .windows
            .iter()
            .any(|window| matches!(window.id.as_str(), "primary" | "secondary"));
    let counted = limits
        .windows
        .iter()
        .filter(|window| !by_plan || window.id != "individual");
    counted.map(self::window).collect()
}

fn problem(limits: &ServerProviderUsageLimits) -> Option<String> {
    if limits.needs_usage_access.is_some() {
        return Some("Allow usage access to show this account's limits.".to_owned());
    }
    match &limits.unavailable {
        Some(unavailable) => Some(unavailable.message.clone().unwrap_or_else(|| {
            match unavailable.reason {
                Reason::Unsupported => "This account has no subscription limits.",
                Reason::ProbeFailed => "Could not read limits.",
            }
            .to_owned()
        })),
        None => limits
            .windows
            .is_empty()
            .then(|| "No limits reported.".to_owned()),
    }
}

/// Names the vendor's account behind an account here, so that it is shown once.
#[derive(Default)]
struct Identities {
    workspaces: HashMap<String, HashSet<String>>,
}

fn sign_in(provider: &ServerProvider) -> Option<String> {
    let driver = provider.driver.as_str();
    let email = provider
        .auth
        .email
        .as_deref()
        .map(str::trim)
        .filter(|email| !email.is_empty());
    if let Some(email) = email {
        return Some(format!("{driver}:{}", email.to_lowercase()));
    }
    let print = provider
        .usage_limits
        .as_ref()?
        .credential_fingerprint
        .as_ref()?;
    Some(format!("{driver}:credential:{print}"))
}

impl Identities {
    fn learn(&mut self, provider: &ServerProvider) {
        if let (Some(key), Some(workspace)) = (sign_in(provider), &provider.auth.workspace_id) {
            self.workspaces
                .entry(key)
                .or_default()
                .insert(workspace.clone());
        }
    }

    fn of(&self, provider: &ServerProvider) -> Option<String> {
        let key = sign_in(provider)?;
        if let Some(workspace) = &provider.auth.workspace_id {
            return Some(format!("{key}:{workspace}"));
        }
        let Some(known) = self.workspaces.get(&key) else {
            return Some(key);
        };
        // One of several workspaces, and nobody says which.
        let mut known = known.iter();
        let only = known.next().filter(|_| known.next().is_none())?;
        Some(format!("{key}:{only}"))
    }
}

/// Vanish names an account it was not given a name for after its program.
fn driver_name(driver: &str) -> &str {
    match driver {
        "codex" => "Codex",
        "claudeAgent" => "Claude Code",
        "antigravity" => "Antigravity",
        other => other,
    }
}

fn has_limits(provider: &ServerProvider) -> Option<&ServerProviderUsageLimits> {
    let usable = provider.enabled
        && provider.installed
        && provider.availability != Some(ServerProviderAvailability::Unavailable);
    provider.usage_limits.as_ref().filter(|_| usable)
}

fn account(
    server: &ServerSnapshot,
    key: String,
    provider: &ServerProvider,
    limits: &ServerProviderUsageLimits,
) -> LimitAccount {
    let driver = provider.driver.as_str();
    let name = provider
        .display_name
        .as_deref()
        .map(str::trim)
        .filter(|name| !name.is_empty());
    let page = limits.external_usage.as_ref();
    let page = page.filter(|_| provider.auth.status == ServerProviderAuthStatus::Authenticated);
    let resets = limits.reset_credits.as_ref();
    LimitAccount {
        key,
        driver: Some(driver.to_owned()),
        name: name.unwrap_or_else(|| driver_name(driver)).to_owned(),
        plan: provider.auth.label.clone(),
        color: provider.accent_color.clone(),
        servers: vec![server.label.clone()],
        at: Some((server.key.to_string(), provider.instance_id.to_string())),
        checked_at: millis(&limits.checked_at).unwrap_or(0),
        windows: windows(driver, limits),
        problem: problem(limits),
        needs_access: limits.needs_usage_access.is_some(),
        resets: resets.map_or(0, |resets| resets.available_count),
        resets_expire_at: resets.and_then(|resets| millis(resets.next_expires_at.as_deref()?)),
        page: page.map(|page| (page.label.clone(), page.url.clone())),
    }
}

/// Keeps the better of two reports about one account: one that says something, then the newer.
fn merge(accounts: &mut IndexMap<String, LimitAccount>, next: LimitAccount) {
    let Some(known) = accounts.get_mut(&next.key) else {
        accounts.insert(next.key.clone(), next);
        return;
    };
    let mut servers = known.servers.clone();
    servers.extend(
        next.servers
            .iter()
            .filter(|name| !known.servers.contains(name))
            .cloned(),
    );
    let worth = |account: &LimitAccount| (account.problem.is_none(), account.checked_at);
    let default = |name: &str, driver: &Option<String>| {
        driver
            .as_deref()
            .is_some_and(|driver| driver_name(driver) == name)
    };
    let (better, other) = if worth(&next) > worth(known) {
        (next, known.clone())
    } else {
        (known.clone(), next)
    };
    let chosen = default(&better.name, &better.driver) && !default(&other.name, &other.driver);
    *known = LimitAccount {
        servers,
        name: if chosen {
            other.name
        } else {
            better.name.clone()
        },
        plan: better.plan.clone().or(other.plan),
        color: better.color.clone().or(other.color),
        ..better
    };
}

fn quotas(
    server: &ServerSnapshot,
    several: bool,
    source: &UsageLimitSourceSnapshot,
    limits: &mut Limits,
    seen: &mut HashSet<String>,
) {
    let label = if several {
        format!("{} · {}", server.label, source.label)
    } else {
        source.label.clone()
    };
    if let Some(error) = &source.error {
        limits.notes.push(format!("{label}: {error}"));
        return;
    }
    let accounts = source.quota_accounts.as_deref().unwrap_or_default();
    if accounts.is_empty() {
        limits.notes.push(format!("{label}: No accounts reported."));
    }
    for account in accounts {
        let key = format!("{}:{}:{}", server.key, source.id.as_str(), account.id);
        if !seen.insert(key.clone()) {
            continue;
        }
        let windows = account.windows.iter().map(|window| LimitWindow {
            id: window.id.clone(),
            kind: window.kind,
            label: window.label.clone(),
            used_percent: window.used_percent.clamp(0.0, 100.0),
            resets_at: window.resets_at.as_deref().and_then(millis),
            minutes: None,
        });
        limits.accounts.push(LimitAccount {
            key,
            driver: None,
            name: account.label.clone(),
            plan: Some(label.clone()),
            color: None,
            servers: vec![server.label.clone()],
            at: None,
            checked_at: millis(&source.checked_at).unwrap_or(0),
            windows: windows.collect(),
            problem: account
                .windows
                .is_empty()
                .then(|| "No limits reported.".to_owned()),
            needs_access: false,
            resets: 0,
            resets_expire_at: None,
            page: None,
        });
    }
}

/// Asking the providers for their numbers, server by server.
#[derive(Debug, Clone, Default)]
pub struct Asked {
    pub busy: HashSet<ServerKey>,
    pub errors: HashMap<ServerKey, String>,
}

fn row(server: &ServerSnapshot, asked: &Asked) -> ServerRow {
    let (status, tone) = match server.connection.phase {
        Phase::Connected if asked.busy.contains(&server.key) => ("Refreshing…", ServerTone::Busy),
        Phase::Connected if asked.errors.contains_key(&server.key) => {
            ("Unavailable", ServerTone::Trouble)
        }
        Phase::Connected => ("Ready", ServerTone::Ready),
        Phase::Connecting | Phase::Reconnecting => ("Connecting…", ServerTone::Busy),
        _ => ("Unavailable", ServerTone::Trouble),
    };
    ServerRow {
        key: server.key.to_string(),
        name: server.label.clone(),
        status: status.to_owned(),
        tone,
    }
}

/// In the order of the providers; numbers from an address of the owner come last.
fn rank(account: &LimitAccount) -> u8 {
    match account.driver.as_deref() {
        Some("codex") => 0,
        Some("claudeAgent") => 1,
        Some(_) => 2,
        None => 3,
    }
}

/// An account without limits and without a word about it is no row.
fn says_nothing(limits: &ServerProviderUsageLimits) -> bool {
    let unavailable = limits.unavailable.as_ref();
    limits.external_usage.is_none()
        && unavailable.is_some_and(|unavailable| {
            unavailable.reason == Reason::Unsupported && unavailable.message.is_none()
        })
}

/// The accounts of the picked servers, of all for none.
#[must_use]
pub fn limits(
    servers: &[Arc<ServerSnapshot>],
    picked: Option<&[ServerKey]>,
    asked: &Asked,
) -> Limits {
    let shown = servers.iter();
    let shown: Vec<_> = shown
        .filter(|server| picked.is_none_or(|picked| picked.contains(&server.key)))
        .collect();
    let mut identities = Identities::default();
    let configs = shown.iter().filter_map(|server| server.config.as_ref());
    let providers = configs.flat_map(|config| &config.providers);
    for provider in providers.filter(|provider| provider.enabled) {
        identities.learn(provider);
    }
    let mut limits = Limits {
        servers: servers.iter().map(|server| row(server, asked)).collect(),
        busy: shown.iter().any(|server| asked.busy.contains(&server.key)),
        ..Limits::default()
    };
    let several = shown.len() > 1;
    let mut accounts = IndexMap::new();
    let mut seen = HashSet::new();
    for server in &shown {
        if let Some(error) = asked.errors.get(&server.key) {
            let name = several.then(|| format!("{}: ", server.label));
            limits
                .notes
                .push(format!("{}{error}", name.unwrap_or_default()));
        }
        let Some(config) = &server.config else {
            continue;
        };
        for provider in &config.providers {
            let reported = has_limits(provider).filter(|limits| !says_nothing(limits));
            let Some(reported) = reported else { continue };
            let key = identities.of(provider);
            let key = key.unwrap_or_else(|| format!("{}:{}", server.key, provider.instance_id));
            merge(&mut accounts, account(server, key, provider, reported));
        }
        for source in config.usage_limit_sources.iter().flatten() {
            quotas(server, several, source, &mut limits, &mut seen);
        }
    }
    limits.accounts.splice(0..0, accounts.into_values());
    limits.accounts.sort_by_key(rank);
    let unknown = |server: &&Arc<ServerSnapshot>| server.config.is_none();
    limits.standing = if servers.is_empty() {
        Standing::None
    } else if shown.is_empty() {
        Standing::Unpicked
    } else if !limits.accounts.is_empty() || !shown.iter().any(|server| unknown(server)) {
        Standing::Shown
    } else if shown
        .iter()
        .any(|server| unknown(server) && coming(server.connection.phase))
    {
        Standing::Loading
    } else {
        Standing::Failed
    };
    limits
}

fn coming(phase: Phase) -> bool {
    matches!(
        phase,
        Phase::Connecting | Phase::Reconnecting | Phase::Connected
    )
}
