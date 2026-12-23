//! Account limits as the official programs report them: Claude Code's rate-limit messages and
//! `get_usage`, and Codex app-server's rate-limit call and notifications. Nothing here reads a
//! sign-in file or calls a vendor.

use std::collections::HashMap;

use serde_json::Value;
use vanish_codex::{AccountUsage, UsageWindow, UsageWindowKind};
use vanish_contracts::{
    HttpQuotaAccountWindowsItemKind as Kind, ProviderUsageLimitsUpdate, ServerProvider,
    ServerProviderAvailability, ServerProviderResetCredits, ServerProviderSlashCommand,
    ServerProviderUsageLimits, ServerProviderUsageLimitsUnavailable,
    ServerProviderUsageLimitsUnavailableReason as Unavailable, ServerProviderUsageWindow, lit,
};

use crate::time;

const SESSION_MINS: u64 = 5 * 60;
const WEEK_MINS: u64 = 7 * 24 * 60;
/// The streamed name of the scoped window that usage past the plan is counted in.
const OVERAGE_INCLUDED: &str = "seven_day_overage_included";

fn clamp(percent: f64) -> f64 {
    if percent.is_finite() {
        percent.clamp(0.0, 100.0)
    } else {
        0.0
    }
}

fn order(kind: Kind) -> u8 {
    match kind {
        Kind::Session => 0,
        Kind::Weekly => 1,
        Kind::Monthly => 2,
        Kind::Other => 3,
    }
}

fn sort(windows: &mut [ServerProviderUsageWindow]) {
    windows.sort_by(|a, b| {
        order(a.kind)
            .cmp(&order(b.kind))
            .then_with(|| a.id.cmp(&b.id))
    });
}

fn snapshot(
    checked_at: &str,
    mut windows: Vec<ServerProviderUsageWindow>,
) -> ServerProviderUsageLimits {
    sort(&mut windows);
    ServerProviderUsageLimits {
        checked_at: checked_at.to_owned(),
        windows,
        zero_spend_cap: None,
        credential_fingerprint: None,
        reset_credits: None,
        external_usage: None,
        needs_usage_access: None,
        unavailable: None,
    }
}

/// Limits that could not be read, or that the account's program does not report.
#[must_use]
pub fn unavailable(
    checked_at: &str,
    reason: Unavailable,
    message: Option<&str>,
) -> ServerProviderUsageLimits {
    ServerProviderUsageLimits {
        unavailable: Some(ServerProviderUsageLimitsUnavailable {
            reason,
            message: message.filter(|m| !m.is_empty()).map(str::to_owned),
        }),
        ..snapshot(checked_at, Vec::new())
    }
}

/// What an account reports before the user allowed usage access.
#[must_use]
pub fn needs_usage_access(checked_at: &str) -> ServerProviderUsageLimits {
    ServerProviderUsageLimits {
        needs_usage_access: Some(lit::True),
        ..snapshot(checked_at, Vec::new())
    }
}

/// `agy acp` reports no allowance.
#[must_use]
pub fn antigravity_limits(checked_at: &str) -> ServerProviderUsageLimits {
    unavailable(checked_at, Unavailable::Unsupported, None)
}

fn window(
    id: &str,
    kind: Kind,
    label: &str,
    mins: Option<u64>,
    used: f64,
    resets_at: Option<String>,
) -> ServerProviderUsageWindow {
    ServerProviderUsageWindow {
        id: id.to_owned(),
        kind,
        label: label.to_owned(),
        used_percent: clamp(used),
        resets_at,
        window_duration_mins: mins,
    }
}

/// The window id of a model-scoped allowance.
#[must_use]
pub fn claude_scoped_window_id(display_name: &str) -> String {
    let mut id = String::from("seven_day_");
    let mut run = false;
    for c in display_name.to_lowercase().chars() {
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            id.push(c);
            run = false;
        } else if !run {
            id.push('_');
            run = true;
        }
    }
    id
}

fn claude_window(
    id: &str,
    used: f64,
    resets_at: Option<String>,
) -> Option<ServerProviderUsageWindow> {
    let (kind, label, mins) = match id {
        "five_hour" => (Kind::Session, "Session", SESSION_MINS),
        "seven_day" => (Kind::Weekly, "Weekly", WEEK_MINS),
        _ => return None,
    };
    Some(window(id, kind, label, Some(mins), used, resets_at))
}

/// A streamed rate-limit message of the Claude worker: `utilization` is 0 to 1 and
/// `resets_at` seconds since 1970. `overage_name` is the one [`claude_limits`] returned.
#[must_use]
pub fn claude_limit_update(
    window_type: Option<&str>,
    utilization: Option<f64>,
    resets_at: Option<i64>,
    overage_name: Option<&str>,
) -> Option<ProviderUsageLimitsUpdate> {
    let window_type = window_type?;
    let used = utilization? * 100.0;
    let resets_at = resets_at
        .filter(|&seconds| seconds > 0)
        .and_then(|seconds| seconds.checked_mul(1000))
        .map(time::iso);
    let found = claude_window(window_type, used, resets_at.clone()).or_else(|| {
        let name = overage_name.filter(|_| window_type == OVERAGE_INCLUDED)?;
        Some(window(
            &claude_scoped_window_id(name),
            Kind::Weekly,
            name,
            Some(WEEK_MINS),
            used,
            resets_at,
        ))
    })?;
    Some(ProviderUsageLimitsUpdate {
        windows: vec![found],
    })
}

fn percent_of(used: Option<f64>, limit: Option<f64>) -> Option<f64> {
    let (used, limit) = (used?, limit?);
    let percent = used / limit * 100.0;
    (used >= 0.0 && limit > 0.0 && percent.is_finite()).then(|| clamp(percent))
}

fn spend_percent(limits: &Value) -> Option<f64> {
    let spend = &limits["spend"];
    // Minor units compare only with the same currency and scale; `spend.percent` is rounded.
    let money = |name: &str| {
        let money = &spend[name];
        Some((
            money["amount_minor"].as_u64()?,
            money["currency"].as_str()?.trim(),
            money["exponent"].as_u64()?,
        ))
    };
    if spend["enabled"] == true
        && let (Some(used), Some(limit)) = (money("used"), money("limit"))
        && !used.1.is_empty()
        && (used.1, used.2) == (limit.1, limit.2)
        && let Some(percent) = percent_of(Some(used.0 as f64), Some(limit.0 as f64))
    {
        return Some(percent);
    }
    let extra = &limits["extra_usage"];
    if extra["is_enabled"] != true {
        return None;
    }
    percent_of(
        extra["used_credits"].as_f64(),
        extra["monthly_limit"].as_f64(),
    )
    .or_else(|| {
        extra["utilization"]
            .as_f64()
            .filter(|p| *p >= 0.0)
            .map(clamp)
    })
}

/// The answer of the Claude worker's usage control, and the name of the model-scoped
/// allowance that streamed overage messages refer to.
#[must_use]
pub fn claude_limits(
    response: &Value,
    checked_at: &str,
) -> (ServerProviderUsageLimits, Option<String>) {
    let limits = &response["rate_limits"];
    let available = response["rate_limits_available"] == true;
    if !available || !limits.is_object() {
        let reason = if available {
            Unavailable::ProbeFailed
        } else {
            Unavailable::Unsupported
        };
        return (unavailable(checked_at, reason, None), None);
    }
    let resets = |value: &Value| value.as_str().and_then(time::parse_ms).map(time::iso);
    let mut windows: Vec<ServerProviderUsageWindow> = ["five_hour", "seven_day"]
        .into_iter()
        .filter_map(|id| {
            let found = &limits[id];
            claude_window(
                id,
                found["utilization"].as_f64()?,
                resets(&found["resets_at"]),
            )
        })
        .collect();
    let mut overage = None;
    for entry in limits["model_scoped"].as_array().into_iter().flatten() {
        let (Some(name), Some(used)) = (
            entry["display_name"].as_str(),
            entry["utilization"].as_f64(),
        ) else {
            continue;
        };
        windows.push(window(
            &claude_scoped_window_id(name),
            Kind::Weekly,
            name,
            Some(WEEK_MINS),
            used,
            resets(&entry["resets_at"]),
        ));
        overage.get_or_insert_with(|| name.to_owned());
    }
    if let Some(used) = spend_percent(limits) {
        windows.push(window(
            "monthly_spend",
            Kind::Monthly,
            "Monthly spend",
            None,
            used,
            None,
        ));
    }
    let extra = &limits["extra_usage"];
    let zero_cap = extra["is_enabled"] == true && extra["monthly_limit"].as_f64() == Some(0.0);
    let result = ServerProviderUsageLimits {
        zero_spend_cap: zero_cap.then_some(true),
        ..snapshot(checked_at, windows)
    };
    (result, overage)
}

fn codex_window(found: &UsageWindow) -> ServerProviderUsageWindow {
    let kind = match found.kind {
        UsageWindowKind::Session => Kind::Session,
        UsageWindowKind::Weekly => Kind::Weekly,
        UsageWindowKind::Monthly => Kind::Monthly,
    };
    window(
        &found.id,
        kind,
        &found.label,
        found
            .window_duration_mins
            .and_then(|m| u64::try_from(m).ok()),
        found.used_percent,
        found.resets_at.clone(),
    )
}

/// The answer of `account/rateLimits/read`.
#[must_use]
pub fn codex_limits(usage: &AccountUsage, checked_at: &str) -> ServerProviderUsageLimits {
    let reset_credits = usage
        .reset_credits
        .as_ref()
        .map(|credits| ServerProviderResetCredits {
            available_count: u64::try_from(credits.available_count).unwrap_or(0),
            next_expires_at: credits.next_expires_at.clone(),
        });
    ServerProviderUsageLimits {
        reset_credits,
        ..snapshot(checked_at, usage.windows.iter().map(codex_window).collect())
    }
}

/// An `account/rateLimits/updated` notification.
#[must_use]
pub fn codex_limits_update(windows: &[UsageWindow]) -> ProviderUsageLimitsUpdate {
    ProviderUsageLimitsUpdate {
        windows: windows.iter().map(codex_window).collect(),
    }
}

/// How the published limits came to be.
#[derive(Debug, Default)]
enum Probe {
    /// They are a probe's answer as it was.
    #[default]
    Published,
    /// Streamed updates built them before any probe.
    None,
    /// Streamed updates changed this probe's answer.
    Older(Box<ServerProviderUsageLimits>),
}

/// The published limits of one account, fed by probes and by streamed updates. Make a new one
/// when the folder signs in to another account.
#[derive(Debug, Default)]
pub struct AccountLimits {
    current: Option<ServerProviderUsageLimits>,
    probe: Probe,
    /// When a streamed update last changed each window.
    updated: HashMap<String, String>,
}

impl AccountLimits {
    #[must_use]
    pub fn current(&self) -> Option<&ServerProviderUsageLimits> {
        self.current.as_ref()
    }

    /// When the limits were last read in full; a streamed update does not move it.
    #[must_use]
    pub fn probed_at(&self) -> Option<&str> {
        match &self.probe {
            Probe::Published => self.current.as_ref().map(|c| c.checked_at.as_str()),
            Probe::None => None,
            Probe::Older(probe) => Some(&probe.checked_at),
        }
    }

    fn publish(&mut self, limits: ServerProviderUsageLimits) {
        self.probe = Probe::Published;
        self.updated.clear();
        self.current = Some(limits);
    }

    /// Takes the answer of a probe; `None` forgets the limits. A probe that failed keeps a
    /// good reading, and windows streamed while it ran stay.
    pub fn apply_probe(&mut self, probed: Option<ServerProviderUsageLimits>) -> bool {
        let before = self.current.clone();
        let Some(probed) = probed else {
            *self = Self::default();
            return before.is_some();
        };
        let reason =
            |limits: &ServerProviderUsageLimits| limits.unavailable.as_ref().map(|u| u.reason);
        let Some(published) = &before else {
            self.publish(probed);
            return true;
        };
        let replace = reason(published).is_some_and(|reason| {
            reason != Unavailable::ProbeFailed || matches!(self.probe, Probe::Published)
        });
        if !replace && reason(&probed) == Some(Unavailable::ProbeFailed) {
            return false;
        }
        let newer = !replace
            && probed.unavailable.is_none()
            && probed.needs_usage_access.is_none()
            && time::parse_ms(&published.checked_at) > time::parse_ms(&probed.checked_at);
        if !newer {
            self.publish(probed);
            return self.current != before;
        }
        // A tick during a probe only supersedes the windows it updated.
        let rebuild = match &self.probe {
            Probe::Published => false,
            Probe::None => true,
            Probe::Older(previous) => {
                previous.unavailable.is_some() || previous.checked_at < probed.checked_at
            }
        };
        let mut merged = probed.clone();
        merged.checked_at.clone_from(&published.checked_at);
        if rebuild {
            for window in &published.windows {
                let streamed_after = self
                    .updated
                    .get(&window.id)
                    .is_some_and(|at| *at > probed.checked_at);
                if streamed_after {
                    merged.windows.retain(|w| w.id != window.id);
                    merged.windows.push(window.clone());
                }
            }
            sort(&mut merged.windows);
            self.probe = Probe::Older(Box::new(probed));
        } else {
            merged.windows.clone_from(&published.windows);
        }
        self.current = Some(merged);
        self.current != before
    }

    /// Merges a streamed update. Returns whether the published limits changed.
    pub fn apply_update(&mut self, update: &ProviderUsageLimitsUpdate, checked_at: &str) -> bool {
        let unsupported = self
            .current
            .as_ref()
            .and_then(|c| c.unavailable.as_ref())
            .is_some_and(|u| u.reason == Unavailable::Unsupported);
        if update.windows.is_empty() || unsupported {
            return false;
        }
        let mut windows = self
            .current
            .as_ref()
            .map(|c| c.windows.clone())
            .unwrap_or_default();
        let mut changed = false;
        for window in &update.windows {
            let mut next = window.clone();
            next.used_percent = clamp(next.used_percent);
            let existing = windows.iter().position(|w| w.id == next.id);
            if let Some(index) = existing {
                let held = &windows[index];
                next.resets_at = next.resets_at.or_else(|| held.resets_at.clone());
                next.window_duration_mins = next.window_duration_mins.or(held.window_duration_mins);
                if *held == next {
                    continue;
                }
            }
            self.updated.insert(next.id.clone(), checked_at.to_owned());
            match existing {
                Some(index) => windows[index] = next,
                None => windows.push(next),
            }
            changed = true;
        }
        if !changed && self.current.is_some() {
            return false;
        }
        let previous = self.current.take();
        let mut limits = snapshot(checked_at, windows);
        match &previous {
            None => {
                limits.unavailable =
                    unavailable(checked_at, Unavailable::ProbeFailed, None).unavailable;
                self.probe = Probe::None;
            }
            Some(previous) => {
                limits.reset_credits.clone_from(&previous.reset_credits);
                limits.zero_spend_cap = previous.zero_spend_cap.filter(|cap| *cap);
                limits.unavailable.clone_from(&previous.unavailable);
                if matches!(self.probe, Probe::Published) {
                    self.probe = Probe::Older(Box::new(previous.clone()));
                }
            }
        }
        self.current = Some(limits);
        true
    }
}

/// The composer command that shows the limits, on the providers of a driver that has some.
pub fn add_limit_commands(providers: &mut [ServerProvider]) {
    const NAME: &str = "usage-limits";
    let drivers: Vec<_> = providers
        .iter()
        .filter(|p| {
            p.enabled
                && p.installed
                && p.availability != Some(ServerProviderAvailability::Unavailable)
                && p.usage_limits.is_some()
        })
        .map(|p| p.driver.clone())
        .collect();
    let add = |commands: &mut Vec<ServerProviderSlashCommand>| {
        commands.retain(|command| command.name != NAME);
        commands.push(ServerProviderSlashCommand {
            name: NAME.to_owned(),
            description: Some("Show this provider's usage limits".to_owned()),
            input: None,
        });
    };
    for provider in providers.iter_mut().filter(|p| drivers.contains(&p.driver)) {
        add(&mut provider.slash_commands);
        for snapshot in provider.workspace_snapshots.iter_mut().flatten() {
            add(&mut snapshot.slash_commands);
        }
    }
}
