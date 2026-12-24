//! How much of a plan is used, as far as a provider's own program reports it. Replaces
//! `usageLimits.ts`, `claudeUsageLimits.ts` and `codexUsageLimits.ts`.

use std::collections::HashMap;
use std::sync::{Arc, OnceLock};

use serde::Deserialize;
use serde_json::Value;
use tokio::sync::watch;
use vanish_contracts::{
    DateTimeUtc, HttpQuotaAccountWindowsItemKind as Kind, ServerProvider, ServerProviderAuth,
    ServerProviderResetCredits, ServerProviderUsageLimits, ServerProviderUsageLimitsUnavailable,
    ServerProviderUsageLimitsUnavailableReason, ServerProviderUsageWindow,
};

use crate::version::alphabetical;

pub(crate) use vanish_contracts::ServerProviderUsageLimitsUnavailableReason::{
    ProbeFailed, Unsupported,
};

const SESSION_MINS: u64 = 5 * 60;
const WEEK_MINS: u64 = 7 * 24 * 60;

fn clamp(percent: f64) -> f64 {
    if percent.is_finite() {
        percent.clamp(0.0, 100.0)
    } else {
        0.0
    }
}

fn sort(windows: &mut [ServerProviderUsageWindow]) {
    let rank = |kind: Kind| match kind {
        Kind::Session => 0,
        Kind::Weekly => 1,
        Kind::Monthly => 2,
        Kind::Other => 3,
    };
    windows.sort_by(|left, right| {
        rank(left.kind)
            .cmp(&rank(right.kind))
            .then_with(|| alphabetical(&left.id, &right.id))
    });
}

pub(crate) fn limits(
    checked_at: String,
    mut windows: Vec<ServerProviderUsageWindow>,
) -> ServerProviderUsageLimits {
    sort(&mut windows);
    ServerProviderUsageLimits {
        checked_at,
        windows,
        zero_spend_cap: None,
        credential_fingerprint: None,
        reset_credits: None,
        external_usage: None,
        needs_usage_access: None,
        unavailable: None,
    }
}

pub(crate) fn unavailable(
    checked_at: String,
    reason: ServerProviderUsageLimitsUnavailableReason,
    message: Option<String>,
) -> ServerProviderUsageLimits {
    ServerProviderUsageLimits {
        unavailable: Some(ServerProviderUsageLimitsUnavailable { reason, message }),
        ..limits(checked_at, Vec::new())
    }
}

pub(crate) fn codex_window(window: &vanish_codex::UsageWindow) -> ServerProviderUsageWindow {
    ServerProviderUsageWindow {
        id: window.id.clone(),
        kind: match window.kind {
            vanish_codex::UsageWindowKind::Session => Kind::Session,
            vanish_codex::UsageWindowKind::Weekly => Kind::Weekly,
            vanish_codex::UsageWindowKind::Monthly => Kind::Monthly,
        },
        label: window.label.clone(),
        used_percent: clamp(window.used_percent),
        resets_at: window.resets_at.clone(),
        window_duration_mins: window
            .window_duration_mins
            .and_then(|mins| u64::try_from(mins).ok()),
    }
}

pub(crate) fn codex(
    checked_at: String,
    usage: &vanish_codex::AccountUsage,
) -> ServerProviderUsageLimits {
    ServerProviderUsageLimits {
        reset_credits: usage
            .reset_credits
            .as_ref()
            .map(|credits| ServerProviderResetCredits {
                available_count: u64::try_from(credits.available_count).unwrap_or(0),
                next_expires_at: credits.next_expires_at.clone(),
            }),
        ..limits(checked_at, usage.windows.iter().map(codex_window).collect())
    }
}

#[derive(Deserialize)]
struct Money {
    amount_minor: u64,
    currency: String,
    exponent: u64,
}

#[derive(Deserialize)]
struct Budget {
    enabled: bool,
    used: Money,
    limit: Money,
}

#[expect(
    clippy::cast_precision_loss,
    reason = "amounts of money are far below 2^53"
)]
fn spent(rate_limits: &Value) -> Option<f64> {
    let share = |used: Option<f64>, limit: Option<f64>| {
        let (used, limit) = (used?, limit?);
        (used >= 0.0 && limit > 0.0).then(|| clamp(used / limit * 100.0))
    };
    // The reported percentage is rounded; amounts say more when they are in the same unit.
    if let Ok(budget) = Budget::deserialize(&rate_limits["spend"])
        && budget.enabled
        && !budget.used.currency.trim().is_empty()
        && budget.used.currency.trim() == budget.limit.currency.trim()
        && budget.used.exponent == budget.limit.exponent
        && let Some(percent) = share(
            Some(budget.used.amount_minor as f64),
            Some(budget.limit.amount_minor as f64),
        )
    {
        return Some(percent);
    }
    let extra = &rate_limits["extra_usage"];
    if extra["is_enabled"] != true {
        return None;
    }
    share(
        extra["used_credits"].as_f64(),
        extra["monthly_limit"].as_f64(),
    )
    .or_else(|| {
        extra["utilization"]
            .as_f64()
            .filter(|percent| *percent >= 0.0)
            .map(clamp)
    })
}

fn iso(value: &Value) -> Option<String> {
    let time = DateTimeUtc::parse(value.as_str()?)?;
    Some(time.to_string())
}

/// Reads what Claude Code answers to a usage request.
pub(crate) fn claude(checked_at: String, answer: &Value) -> ServerProviderUsageLimits {
    let rate_limits = &answer["rate_limits"];
    let available = answer["rate_limits_available"] == true;
    if !available || !rate_limits.is_object() {
        return unavailable(
            checked_at,
            if available { ProbeFailed } else { Unsupported },
            None,
        );
    }
    let mut windows = Vec::new();
    for (id, kind, label, mins) in [
        ("five_hour", Kind::Session, "Session", SESSION_MINS),
        ("seven_day", Kind::Weekly, "Weekly", WEEK_MINS),
    ] {
        let window = &rate_limits[id];
        if let Some(percent) = window["utilization"].as_f64() {
            windows.push(ServerProviderUsageWindow {
                id: id.to_owned(),
                kind,
                label: label.to_owned(),
                used_percent: clamp(percent),
                resets_at: iso(&window["resets_at"]),
                window_duration_mins: Some(mins),
            });
        }
    }
    for entry in rate_limits["model_scoped"].as_array().into_iter().flatten() {
        let (Some(name), Some(percent)) = (
            entry["display_name"].as_str(),
            entry["utilization"].as_f64(),
        ) else {
            continue;
        };
        windows.push(scoped(name, percent, iso(&entry["resets_at"])));
    }
    if let Some(percent) = spent(rate_limits) {
        windows.push(ServerProviderUsageWindow {
            id: "monthly_spend".to_owned(),
            kind: Kind::Monthly,
            label: "Monthly spend".to_owned(),
            used_percent: percent,
            resets_at: None,
            window_duration_mins: None,
        });
    }
    let extra = &rate_limits["extra_usage"];
    let nothing_to_spend =
        extra["is_enabled"] == true && extra["monthly_limit"].as_f64() == Some(0.0);
    ServerProviderUsageLimits {
        zero_spend_cap: nothing_to_spend.then_some(true),
        ..limits(checked_at, windows)
    }
}

/// The window a session of Claude Code reported. A limit of one model has no name of its own there:
/// it is the one the last full reading listed.
pub(crate) fn claude_event(
    limit: &vanish_claude::event::RateLimit,
    shown: Option<&ServerProviderUsageLimits>,
) -> Option<ServerProviderUsageWindow> {
    let percent = limit.utilization? * 100.0;
    let resets_at = limit
        .resets_at
        .and_then(|seconds| DateTimeUtc::from_epoch_millis(seconds.checked_mul(1000)?).ok())
        .map(|at| at.to_string());
    let window = |kind, label: &str, mins| ServerProviderUsageWindow {
        id: limit.window.clone().unwrap_or_default(),
        kind,
        label: label.to_owned(),
        used_percent: clamp(percent),
        resets_at: resets_at.clone(),
        window_duration_mins: Some(mins),
    };
    match limit.window.as_deref()? {
        "five_hour" => Some(window(Kind::Session, "Session", SESSION_MINS)),
        "seven_day" => Some(window(Kind::Weekly, "Weekly", WEEK_MINS)),
        "seven_day_overage_included" => {
            let model = shown?
                .windows
                .iter()
                .find(|window| window.id.starts_with("seven_day_"))?;
            Some(scoped(&model.label, percent, resets_at))
        }
        _ => None,
    }
}

fn scoped_id(name: &str) -> String {
    let mut id = "seven_day_".to_owned();
    let mut gap = false;
    for c in name.chars().flat_map(char::to_lowercase) {
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            id.push(c);
            gap = false;
        } else if !gap {
            id.push('_');
            gap = true;
        }
    }
    id
}

/// The weekly allowance of one model.
fn scoped(name: &str, percent: f64, resets_at: Option<String>) -> ServerProviderUsageWindow {
    ServerProviderUsageWindow {
        id: scoped_id(name),
        kind: Kind::Weekly,
        label: name.to_owned(),
        used_percent: clamp(percent),
        resets_at,
        window_duration_mins: Some(WEEK_MINS),
    }
}

/// The usage shown for one account: the last full reading and what sessions reported since.
#[derive(Debug, Default)]
pub(crate) struct Live {
    /// When a session last changed a window.
    changed: HashMap<String, String>,
    /// What the program last answered when it was asked.
    full: Option<ServerProviderUsageLimits>,
    /// What sessions said later, the last word on each window.
    streamed: Vec<ServerProviderUsageLimits>,
    /// When it was last read who is signed in.
    pub(crate) login_checked_at: Option<String>,
    pub(crate) login: Arc<Login>,
}

/// One sign-in of an account, from when it is first seen until another takes its place.
#[derive(Debug, Default)]
pub(crate) struct Login {
    /// Who it is, once the vendor's program said so.
    who: OnceLock<String>,
    replaced: watch::Sender<bool>,
}

fn who(auth: &ServerProviderAuth) -> Option<String> {
    let known = |text: &Option<String>| text.clone().filter(|text| !text.is_empty());
    let (email, workspace) = known(&auth.email).zip(known(&auth.workspace_id))?;
    Some(format!("{email}\0{workspace}").to_lowercase())
}

impl Login {
    pub(crate) fn seen(&self, auth: &ServerProviderAuth) {
        if let Some(who) = who(auth) {
            let _ = self.who.set(who);
        }
    }

    /// Whether a session that was opened with `self` still uses what the account has now.
    /// `retry_login` can be newer than `now`: another entry of the same account may have been
    /// asked first.
    pub(crate) fn is_current(
        self: &Arc<Self>,
        now: &Arc<Self>,
        retry_login: Option<&ServerProviderAuth>,
    ) -> bool {
        let confirmed = retry_login.and_then(who);
        let own = self.who.get();
        if let (Some(own), Some(confirmed)) = (own, &confirmed)
            && own != confirmed
        {
            return false;
        }
        if Arc::ptr_eq(self, now) {
            return true;
        }
        let Some(own) = own else { return false };
        now.who.get().or(confirmed.as_ref()) == Some(own)
    }

    pub(crate) async fn replaced(&self) {
        // Never fails: `self` holds the sender.
        let _ = self
            .replaced
            .subscribe()
            .wait_for(|replaced| *replaced)
            .await;
    }
}

/// What is known about an account goes with its sign-in.
impl Drop for Live {
    fn drop(&mut self) {
        self.login.replaced.send_replace(true);
    }
}

impl Live {
    /// When the sign-in was read, and each reading of the limits with whether it is only a part.
    pub(crate) fn facts(
        &self,
        shown: &ServerProvider,
    ) -> (Option<String>, Vec<(ServerProviderUsageLimits, bool)>) {
        let full = match &self.full {
            Some(full) => Some((full.clone(), false)),
            // Kept from an earlier run, which mixed what was asked with what was streamed.
            None => shown.usage_limits.clone().map(|limits| (limits, true)),
        };
        let streamed = self.streamed.iter().map(|limits| (limits.clone(), true));
        (
            self.login_checked_at.clone(),
            full.into_iter().chain(streamed).collect(),
        )
    }

    /// Takes over what a session reports. `None` when that changes nothing.
    pub(crate) fn report(
        &mut self,
        shown: Option<&ServerProviderUsageLimits>,
        windows: Vec<ServerProviderUsageWindow>,
        now: &str,
    ) -> Option<ServerProviderUsageLimits> {
        if shown
            .and_then(|shown| shown.unavailable.as_ref())
            .is_some_and(|u| u.reason == Unsupported)
        {
            return None;
        }
        let mut merged = shown.map(|shown| shown.windows.clone()).unwrap_or_default();
        let mut changed = false;
        for mut window in windows {
            window.used_percent = clamp(window.used_percent);
            let known = merged.iter_mut().find(|known| known.id == window.id);
            if let Some(known) = &known {
                window.resets_at = window.resets_at.or_else(|| known.resets_at.clone());
                window.window_duration_mins =
                    window.window_duration_mins.or(known.window_duration_mins);
            }
            // The same limits come again with every token count.
            if known.as_deref() == Some(&window) {
                continue;
            }
            self.changed.insert(window.id.clone(), now.to_owned());
            self.streamed
                .retain(|earlier| earlier.windows.iter().all(|known| known.id != window.id));
            self.streamed
                .push(limits(now.to_owned(), vec![window.clone()]));
            changed = true;
            match known {
                Some(known) => *known = window,
                None => merged.push(window),
            }
        }
        if !changed {
            return None;
        }
        Some(ServerProviderUsageLimits {
            zero_spend_cap: shown.and_then(|shown| shown.zero_spend_cap),
            reset_credits: shown.and_then(|shown| shown.reset_credits.clone()),
            unavailable: match shown {
                Some(shown) => shown.unavailable.clone(),
                None => Some(ServerProviderUsageLimitsUnavailable {
                    reason: ProbeFailed,
                    message: None,
                }),
            },
            ..limits(now.to_owned(), merged)
        })
    }

    /// What to show after a check: a failed reading keeps the known one, and windows a session
    /// reported while the check ran are newer than its answer.
    pub(crate) fn settle(
        &mut self,
        shown: Option<ServerProviderUsageLimits>,
        checked: Option<ServerProviderUsageLimits>,
    ) -> Option<ServerProviderUsageLimits> {
        if let Some(checked) = &checked
            && checked
                .unavailable
                .as_ref()
                .is_none_or(|unavailable| unavailable.reason != ProbeFailed)
        {
            self.streamed
                .retain(|later| later.checked_at > checked.checked_at);
            self.full = Some(checked.clone());
        }
        let (Some(shown), Some(mut checked)) = (shown, checked.clone()) else {
            return checked;
        };
        if shown.unavailable.is_some() && self.changed.is_empty() {
            return Some(checked);
        }
        match &checked.unavailable {
            Some(unavailable) if unavailable.reason == ProbeFailed => return Some(shown),
            Some(_) => return Some(checked),
            None => {}
        }
        let newer = |id: &str| {
            self.changed
                .get(id)
                .is_some_and(|at| *at > checked.checked_at)
        };
        let newer: Vec<_> = shown
            .windows
            .into_iter()
            .filter(|window| newer(&window.id))
            .collect();
        if !newer.is_empty() {
            checked
                .windows
                .retain(|window| !newer.iter().any(|newer| newer.id == window.id));
            checked.windows.extend(newer);
            sort(&mut checked.windows);
            checked.checked_at = checked.checked_at.max(shown.checked_at);
        }
        Some(checked)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn window(id: &str, percent: f64) -> ServerProviderUsageWindow {
        ServerProviderUsageWindow {
            id: id.to_owned(),
            kind: Kind::Session,
            label: id.to_owned(),
            used_percent: percent,
            resets_at: None,
            window_duration_mins: None,
        }
    }

    #[test]
    fn a_report_during_a_check_outlives_its_answer() {
        let mut live = Live::default();
        let shown = limits(
            "2026-01-01T00:00:00.000Z".to_owned(),
            vec![window("a", 1.0), window("b", 1.0)],
        );
        assert!(
            live.report(
                Some(&shown),
                vec![window("a", 1.0)],
                "2026-01-01T00:00:05.000Z"
            )
            .is_none()
        );
        let shown = live
            .report(
                Some(&shown),
                vec![window("a", 9.0)],
                "2026-01-01T00:00:05.000Z",
            )
            .unwrap();
        let checked = limits(
            "2026-01-01T00:00:04.000Z".to_owned(),
            vec![window("a", 5.0), window("b", 5.0)],
        );
        let settled = live.settle(Some(shown.clone()), Some(checked)).unwrap();
        assert_eq!(settled.windows, [window("a", 9.0), window("b", 5.0)]);
        let failed = unavailable("2026-01-01T00:00:06.000Z".to_owned(), ProbeFailed, None);
        assert_eq!(
            live.settle(Some(shown.clone()), Some(failed)),
            Some(shown.clone())
        );

        // A delegated turn may start again after a full answer, not after what a session streamed.
        let provider = ServerProvider {
            usage_limits: Some(settled),
            ..crate::snapshot::blank(
                &vanish_contracts::ProviderInstanceId::new("codex").unwrap(),
                &vanish_contracts::ProviderDriverKind::new("codex").unwrap(),
                "Codex",
                String::new(),
            )
        };
        let read = |live: &Live| {
            let (_, readings) = live.facts(&provider);
            readings
                .into_iter()
                .map(|(limits, partial)| (limits.windows, partial))
                .collect::<Vec<_>>()
        };
        let full = (vec![window("a", 5.0), window("b", 5.0)], false);
        assert_eq!(read(&live), [full, (vec![window("a", 9.0)], true)]);
        assert_eq!(
            read(&Live::default()),
            [(vec![window("a", 9.0), window("b", 5.0)], true)]
        );
    }

    fn signed_in(email: &str, workspace: &str) -> ServerProviderAuth {
        serde_json::from_value(json!({
            "status": "authenticated", "email": email, "workspaceId": workspace,
        }))
        .unwrap()
    }

    fn login(auth: Option<&ServerProviderAuth>) -> Arc<Login> {
        let login = Arc::new(Login::default());
        if let Some(auth) = auth {
            login.seen(auth);
        }
        login
    }

    /// A limit is reported for the account that reached it, never for the one signed in since.
    #[test]
    fn a_session_speaks_only_for_the_sign_in_it_was_opened_with() {
        let (own, other) = (signed_in("A@x.dev", "team"), signed_in("b@x.dev", "team"));
        let opened = login(Some(&own));
        assert!(opened.is_current(&opened, None));
        assert!(
            !opened.is_current(&opened, Some(&other)),
            "the account answered as somebody else"
        );
        assert!(
            opened.is_current(&login(Some(&signed_in("a@x.dev", "team"))), None),
            "signed in again"
        );
        assert!(!opened.is_current(&login(Some(&other)), None));
        assert!(
            !opened.is_current(&login(Some(&signed_in("a@x.dev", "own"))), None),
            "another plan"
        );
        // Nobody has said yet who is signed in now.
        assert!(!opened.is_current(&login(None), None));
        assert!(opened.is_current(&login(None), Some(&own)));
        assert!(!login(None).is_current(&login(Some(&own)), None));
    }

    #[tokio::test]
    async fn a_session_learns_that_its_sign_in_was_replaced() {
        let live = Live::default();
        let opened = Arc::clone(&live.login);
        let waiting = tokio::spawn(async move { opened.replaced().await });
        tokio::task::yield_now().await;
        assert!(!waiting.is_finished());
        drop(live);
        waiting.await.unwrap();
    }

    #[test]
    fn a_budget_in_one_currency_is_exact() {
        let answer = json!({ "rate_limits_available": true, "rate_limits": {
            "extra_usage": { "is_enabled": true, "monthly_limit": 100, "used_credits": 50, "utilization": 51 },
            "spend": {
                "enabled": true,
                "used": { "amount_minor": 1, "currency": "USD", "exponent": 2 },
                "limit": { "amount_minor": 8, "currency": "USD", "exponent": 2 }
            }
        }});
        assert_eq!(claude(String::new(), &answer).windows[0].used_percent, 12.5);
    }
}
