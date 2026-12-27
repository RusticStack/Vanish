//! How much of an account's limits is left, and whether it lasts until they start over.

use vanish_contracts::{
    DateTimeUtc, ServerProvider, ServerProviderUsageLimits as Reported,
    ServerProviderUsageLimitsUnavailableReason as Reason, ServerProviderUsageWindow as Window,
    UsageLimitWindowKind as Kind,
};

/// Points the used share may differ from the passed time and still be on pace.
const SLACK: f64 = 5.0;
/// This many limits fit in the folded line.
const FIT: usize = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pace {
    Ahead,
    On,
    Under,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Plain,
    Warning,
    Error,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Limit {
    pub id: String,
    pub label: String,
    /// Percent of the limit that is left.
    pub left: u8,
    /// Percent of the time that is left until it starts over.
    pub time_left: Option<u8>,
    pub pace: Option<Pace>,
    pub tone: Tone,
    /// Epoch milliseconds.
    pub resets_at: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Limits {
    pub limits: Vec<Limit>,
    /// Which of them the folded line shows.
    pub summary: Vec<usize>,
    /// How many it leaves out.
    pub more: usize,
    /// The line shows the weekly limit, which says enough to stay folded.
    pub weekly: bool,
    /// Why there are none.
    pub notice: Option<String>,
}

/// None for an account whose limits nobody asked for yet.
#[must_use]
pub fn limits(account: &ServerProvider, now: i64) -> Option<Limits> {
    let reported = account.usage_limits.as_ref()?;
    if let Some(notice) = notice(reported) {
        return Some(Limits {
            notice: Some(notice),
            ..Limits::default()
        });
    }
    let driver = account.driver.as_str();
    let mut windows: Vec<&Window> = reported.windows.iter().collect();
    if driver == "antigravity" {
        windows.sort_by_cached_key(|window| {
            let (rank, family) = family(window);
            (rank, family, order(window.kind), window.id.clone())
        });
    }
    let weekly: Vec<usize> = windows
        .iter()
        .enumerate()
        // Claude has weekly limits of single models too; only this one counts for all.
        .filter(|(_, window)| {
            window.kind == Kind::Weekly && (driver != "claudeAgent" || window.id == "seven_day")
        })
        .map(|(index, _)| index)
        .collect();
    let all = if weekly.is_empty() {
        windows.len()
    } else {
        weekly.len()
    };
    let summary: Vec<usize> = match weekly.first() {
        Some(first) => vec![*first],
        None if all > FIT => vec![0, 1],
        None => (0..all).collect(),
    };
    Some(Limits {
        limits: windows.iter().map(|window| limit(window, now)).collect(),
        more: all - summary.len(),
        weekly: !weekly.is_empty(),
        summary,
        notice: None,
    })
}

fn notice(reported: &Reported) -> Option<String> {
    if reported.needs_usage_access.is_some() {
        return Some("Allow usage access to show this agent's limits.".to_owned());
    }
    if let Some(unavailable) = &reported.unavailable {
        let otherwise = match unavailable.reason {
            Reason::Unsupported => "This account has no subscription limits.",
            _ => "Could not read limits.",
        };
        return Some(
            unavailable
                .message
                .clone()
                .unwrap_or_else(|| otherwise.to_owned()),
        );
    }
    reported
        .windows
        .is_empty()
        .then(|| "No limits reported.".to_owned())
}

/// Rounds halves up.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
pub(crate) fn percent(value: f64) -> u8 {
    (value.clamp(0.0, 100.0) + 0.5).floor() as u8
}

/// How close to its end a limit is, by what is left of it.
pub(crate) const fn tone(left: u8) -> Tone {
    match left {
        0..=10 => Tone::Error,
        11..=20 => Tone::Warning,
        _ => Tone::Plain,
    }
}

#[allow(clippy::cast_precision_loss)]
fn limit(window: &Window, now: i64) -> Limit {
    let left = percent(100.0 - window.used_percent.clamp(0.0, 100.0));
    let resets_at = window
        .resets_at
        .as_deref()
        .and_then(DateTimeUtc::parse)
        .map(|at| at.epoch_millis());
    let length = window.window_duration_mins.unwrap_or(0) as f64 * 60_000.0;
    let passed = resets_at
        .filter(|_| length > 0.0)
        .map(|at| ((length - (at - now) as f64) / length).clamp(0.0, 1.0));
    let pace = passed.map(|passed| {
        let gap = window.used_percent - passed * 100.0;
        if gap > SLACK {
            Pace::Ahead
        } else if gap < -SLACK {
            Pace::Under
        } else {
            Pace::On
        }
    });
    let time_left = passed.map(|passed| percent((1.0 - passed) * 100.0));
    let runs_out = pace == Some(Pace::Ahead)
        && left > 0
        && time_left.is_some_and(|time| left < time && time < 100);
    Limit {
        id: window.id.clone(),
        label: window.label.clone(),
        left,
        time_left,
        pace,
        tone: match tone(left) {
            Tone::Plain if runs_out => Tone::Warning,
            tone => tone,
        },
        resets_at,
    }
}

const fn order(kind: Kind) -> u8 {
    match kind {
        Kind::Session => 0,
        Kind::Weekly => 1,
        Kind::Monthly => 2,
        Kind::Other => 3,
    }
}

/// Antigravity has limits per family of models: Google's own first, then Claude and GPT.
fn family(window: &Window) -> (u8, String) {
    let label = window.label.trim().to_lowercase();
    let named = label
        .split_once(" · ")
        .map(|(name, _)| name)
        .or_else(|| label.strip_suffix(" session"))
        .or_else(|| label.strip_suffix(" weekly"))
        .map(str::trim)
        .filter(|name| !name.is_empty());
    let prefix = window
        .id
        .rsplit_once('-')
        .filter(|(name, rest)| !name.is_empty() && !rest.is_empty())
        .map(|(name, _)| name.to_lowercase());
    let is = |name: &str| {
        prefix
            .as_deref()
            .and_then(|prefix| prefix.strip_prefix(name))
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('-'))
    };
    if is("gemini")
        || matches!(label.as_str(), "session" | "weekly")
        || label.starts_with("gemini ")
        || named.is_some_and(|name| name.starts_with("gemini"))
    {
        return (0, prefix.unwrap_or_else(|| "gemini".to_owned()));
    }
    if is("3p")
        || label.starts_with("claude and gpt ")
        || named.is_some_and(|name| name.contains("claude") || name.contains("gpt"))
    {
        return (1, prefix.unwrap_or_else(|| "3p".to_owned()));
    }
    let own = named.filter(|name| *name != "antigravity");
    let key = prefix
        .or_else(|| own.map(ToOwned::to_owned))
        .unwrap_or_else(|| window.id.to_lowercase());
    (2, key)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use serde_json::{Value, json};

    use super::*;

    const NOW: i64 = 1_800_000_000_000;
    const HOUR: i64 = 3_600_000;

    fn window(id: &str, kind: &str, label: &str, used: f64) -> Value {
        json!({ "id": id, "kind": kind, "label": label, "usedPercent": used })
    }

    fn read(driver: &str, limits: Value) -> Limits {
        let account: ServerProvider = serde_json::from_value(json!({
            "instanceId": "one",
            "driver": driver,
            "enabled": true,
            "installed": true,
            "version": null,
            "status": "ready",
            "auth": { "status": "authenticated" },
            "checkedAt": "2027-01-15T08:00:00.000Z",
            "models": [],
            "slashCommands": [],
            "skills": [],
            "usageLimits": limits,
        }))
        .unwrap();
        super::limits(&account, NOW).unwrap()
    }

    fn windows(windows: &[Value]) -> Value {
        json!({ "checkedAt": "2027-01-15T08:00:00.000Z", "windows": windows })
    }

    fn timed(used: f64, hours_left: i64) -> Limit {
        let mut window = window("five_hour", "session", "5h", used);
        window["windowDurationMins"] = json!(300);
        window["resetsAt"] =
            json!(DateTimeUtc::from_epoch_millis(NOW + hours_left * HOUR).unwrap());
        read("codex", windows(&[window])).limits.remove(0)
    }

    #[test]
    fn a_limit_warns_when_it_runs_out_before_it_starts_over() {
        let calm = timed(40.0, 3);
        assert_eq!((calm.left, calm.time_left), (60, Some(60)));
        assert_eq!((calm.pace, calm.tone), (Some(Pace::On), Tone::Plain));
        let hasty = timed(60.0, 3);
        assert_eq!((hasty.pace, hasty.tone), (Some(Pace::Ahead), Tone::Warning));
        assert_eq!(timed(10.0, 1).pace, Some(Pace::Under));
        assert_eq!(timed(92.0, 1).tone, Tone::Error);
        let used_up = timed(100.0, 3);
        assert_eq!((used_up.left, used_up.tone), (0, Tone::Error));
    }

    #[test]
    fn the_folded_line_shows_the_weekly_limit_that_counts_for_all_models() {
        let claude = read(
            "claudeAgent",
            windows(&[
                window("five_hour", "session", "5h", 10.0),
                window("seven_day_opus", "weekly", "Opus", 90.0),
                window("seven_day", "weekly", "Weekly", 30.0),
            ]),
        );
        assert_eq!((claude.weekly, claude.more), (true, 0));
        assert_eq!(claude.summary, [2]);
        let many: Vec<Value> = (0..5)
            .map(|n| window(&n.to_string(), "other", "Limit", 0.0))
            .collect();
        let many = read("codex", windows(&many));
        assert_eq!((many.weekly, many.summary.len(), many.more), (false, 2, 3));
    }

    #[test]
    fn antigravity_lists_googles_models_before_the_others() {
        let shown = read(
            "antigravity",
            windows(&[
                window("3p-weekly", "weekly", "Claude and GPT weekly", 0.0),
                window("gemini-weekly", "weekly", "Weekly", 0.0),
                window("gemini-session", "session", "Session", 0.0),
            ]),
        );
        let ids: Vec<&str> = shown.limits.iter().map(|limit| limit.id.as_str()).collect();
        assert_eq!(ids, ["gemini-session", "gemini-weekly", "3p-weekly"]);
    }

    #[test]
    fn an_account_without_limits_says_why() {
        assert_eq!(
            read("codex", windows(&[])).notice.as_deref(),
            Some("No limits reported.")
        );
        let mut failed = windows(&[]);
        failed["unavailable"] = json!({ "reason": "probeFailed", "message": "Sign in again." });
        assert_eq!(
            read("codex", failed).notice.as_deref(),
            Some("Sign in again.")
        );
    }
}
