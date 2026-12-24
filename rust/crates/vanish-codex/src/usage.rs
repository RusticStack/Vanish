//! Usage allowance windows, as Codex reports them.

use std::sync::LazyLock;

use jiff::civil::date;
use jiff::tz::{AmbiguousOffset, TimeZone};
use jiff::{SignedDuration, Timestamp};
use regex_lite::Regex;
use serde_json::{Map, Value};

use crate::event::{UsageWindow, UsageWindowKind};

const SESSION_MINS: i64 = 5 * 60;
const WEEK_MINS: i64 = 7 * 24 * 60;
const MONTH_MINS: i64 = 30 * 24 * 60;
/// The limit that covers the plan; others are per model.
const MAIN_LIMIT: &str = "codex";

/// The fields of a rate limit snapshot that updates may replace one by one.
const SNAPSHOT_FIELDS: [&str; 6] = [
    "limitId",
    "planType",
    "rateLimitReachedType",
    "primary",
    "secondary",
    "individualLimit",
];

/// The account's allowance from `account/rateLimits/read`.
#[derive(Debug, Clone, PartialEq)]
pub struct AccountUsage {
    pub windows: Vec<UsageWindow>,
    pub reset_credits: Option<ResetCredits>,
    /// The plan as the backend names it now.
    pub plan_type: Option<String>,
    /// The workspace the allowance belongs to.
    pub account_id: Option<String>,
}

/// Credits that reset a usage limit early.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResetCredits {
    pub available_count: i64,
    pub next_expires_at: Option<String>,
}

pub(crate) fn rfc3339(timestamp: Timestamp) -> String {
    timestamp.strftime("%Y-%m-%dT%H:%M:%S%.3fZ").to_string()
}

fn from_epoch_seconds(value: &Value) -> Option<String> {
    let seconds = value.as_i64().filter(|&seconds| seconds > 0)?;
    Timestamp::from_second(seconds).ok().map(rfc3339)
}

fn is_main(snapshot: &Value) -> bool {
    snapshot["limitId"]
        .as_str()
        .is_none_or(|limit| limit.is_empty() || limit == MAIN_LIMIT)
}

/// `primary` and `secondary` are positions. Without a duration, paid plans use 5-hour and
/// weekly windows and Free and Go use monthly ones.
pub(crate) fn windows(snapshot: &Value) -> Vec<UsageWindow> {
    if !is_main(snapshot) {
        return Vec::new();
    }
    let monthly_plan = matches!(snapshot["planType"].as_str(), Some("free" | "go"));
    let positions = [
        (
            "primary",
            if monthly_plan {
                MONTH_MINS
            } else {
                SESSION_MINS
            },
        ),
        ("secondary", WEEK_MINS),
    ];
    let mut windows: Vec<UsageWindow> = positions
        .into_iter()
        .filter_map(|(id, fallback)| {
            let window = &snapshot[id];
            let used = window["usedPercent"].as_f64()?;
            let mins = window["windowDurationMins"].as_i64().unwrap_or(fallback);
            let (kind, label) = if mins >= MONTH_MINS {
                (UsageWindowKind::Monthly, "Monthly")
            } else if mins >= WEEK_MINS {
                (UsageWindowKind::Weekly, "Weekly")
            } else {
                (UsageWindowKind::Session, "Session")
            };
            Some(UsageWindow {
                id: id.to_owned(),
                kind,
                label: label.to_owned(),
                used_percent: used.clamp(0.0, 100.0),
                window_duration_mins: Some(mins),
                resets_at: from_epoch_seconds(&window["resetsAt"]),
            })
        })
        .collect();
    let individual = &snapshot["individualLimit"];
    if let Some(remaining) = individual["remainingPercent"].as_f64() {
        windows.push(UsageWindow {
            id: "individual".to_owned(),
            kind: UsageWindowKind::Monthly,
            label: "Monthly credit limit".to_owned(),
            used_percent: (100.0 - remaining).clamp(0.0, 100.0),
            window_duration_mins: None,
            resets_at: from_epoch_seconds(&individual["resetsAt"]),
        });
    }
    windows
}

fn kind_order(kind: UsageWindowKind) -> u8 {
    match kind {
        UsageWindowKind::Session => 0,
        UsageWindowKind::Weekly => 1,
        UsageWindowKind::Monthly => 2,
    }
}

/// The full reading of an `account/rateLimits/read` response.
pub(crate) fn account_usage(response: &Value) -> AccountUsage {
    let by_id = &response["rateLimitsByLimitId"][MAIN_LIMIT];
    let snapshot = if by_id.is_object() {
        by_id
    } else {
        &response["rateLimits"]
    };
    let mut windows = windows(snapshot);
    windows.sort_by(|a, b| {
        kind_order(a.kind)
            .cmp(&kind_order(b.kind))
            .then_with(|| a.id.cmp(&b.id))
    });
    let summary = &response["rateLimitResetCredits"];
    let reset_credits = summary["availableCount"]
        .as_i64()
        .map(|count| ResetCredits {
            available_count: count.max(0),
            next_expires_at: summary["credits"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|credit| credit["status"] == "available")
                .filter_map(|credit| credit["expiresAt"].as_i64())
                .min()
                .and_then(|seconds| from_epoch_seconds(&seconds.into())),
        });
    AccountUsage {
        windows,
        reset_credits,
        plan_type: response["rateLimits"]["planType"]
            .as_str()
            .map(str::to_owned),
        account_id: response["accountId"].as_str().map(str::to_owned),
    }
}

/// Applies a partial update; omitted fields keep their earlier values.
pub fn merge(previous: &mut Value, update: &Value) {
    // Model-specific snapshots must not overwrite the main allowance.
    if !is_main(update) {
        return;
    }
    let Some(update) = update.as_object() else {
        return;
    };
    if !previous.is_object() {
        *previous = Map::new().into();
    }
    for field in SNAPSHOT_FIELDS {
        if let Some(value) = update.get(field) {
            previous[field] = value.clone();
        }
    }
}

/// The windows of `update` that differ from what `previous` said.
pub fn changed_windows(update: &Value, previous: &Value) -> Vec<UsageWindow> {
    let before = windows(previous);
    windows(update)
        .into_iter()
        .filter(|window| !before.contains(window))
        .collect()
}

/// The plan limit the snapshot says is used up, and when all of it has reset (`None` when
/// Codex gives no time). Windows already reset at `now_millis` do not count.
#[must_use]
pub fn active_limit(snapshot: &Value, now_millis: Option<i64>) -> Option<Option<String>> {
    let now = now_millis.and_then(|millis| Timestamp::from_millisecond(millis).ok());
    let windows = windows(snapshot);
    let plan = windows
        .iter()
        .any(|window| window.id == "primary" || window.id == "secondary");
    let mut latest: Option<Timestamp> = None;
    for window in windows
        .iter()
        .filter(|window| !(plan && window.id == "individual"))
        .filter(|window| window.used_percent >= 100.0)
    {
        let Some(resets_at) = window.resets_at.as_deref().and_then(|at| at.parse().ok()) else {
            return Some(None);
        };
        if now.is_none_or(|now| resets_at > now) {
            latest = latest.max(Some(resets_at));
        }
    }
    latest.map(|at| Some(rfc3339(at)))
}

/// The reset Codex wrote into a limit's error text, read at `failed_at_millis` in the zone
/// Codex runs in (its `TZ`, else the machine's).
#[must_use]
pub fn reset_from_message(
    message: &str,
    failed_at_millis: i64,
    tz: Option<&str>,
) -> Option<String> {
    let failed_at = Timestamp::from_millisecond(failed_at_millis).ok()?;
    message_reset_at(message, failed_at, &codex_time_zone(tz))
}

/// When every exhausted window of the snapshot has reset. `None` when unknown.
pub(crate) fn exhausted_until(snapshot: &Value, now: Timestamp) -> Option<String> {
    let windows = windows(snapshot);
    let plan = windows
        .iter()
        .any(|window| window.id == "primary" || window.id == "secondary");
    let mut latest: Option<Timestamp> = None;
    for window in windows
        .iter()
        .filter(|window| !(plan && window.id == "individual"))
        .filter(|window| window.used_percent >= 100.0)
    {
        let resets_at: Timestamp = window.resets_at.as_deref()?.parse().ok()?;
        if resets_at > now {
            latest = latest.max(Some(resets_at));
        }
    }
    latest.map(rfc3339)
}

#[expect(clippy::unwrap_used, reason = "the pattern is a constant")]
static RESET_TEXT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"[Tt]ry again at (?:([A-Z][a-z]{2}) (\d{1,2})(?:st|nd|rd|th), (\d{4}) )?(\d{1,2}):(\d{2}) ([AP]M)\.",
    )
    .unwrap()
});
const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// The zone Codex prints reset times in: its own `TZ`, else the machine's.
pub(crate) fn codex_time_zone(tz: Option<&str>) -> TimeZone {
    tz.map(|name| name.strip_prefix(':').unwrap_or(name))
        .filter(|name| !name.is_empty())
        .and_then(|name| TimeZone::get(name).ok())
        .unwrap_or_else(TimeZone::system)
}

/// Codex writes a limit's reset into its error text in its local time: "Try again at
/// 3:37 PM." for today, else "try again at Nov 11th, 2026 3:37 PM.".
pub(crate) fn message_reset_at(
    message: &str,
    failed_at: Timestamp,
    zone: &TimeZone,
) -> Option<String> {
    let captures = RESET_TEXT.captures(message)?;
    let number = |index: usize| captures.get(index)?.as_str().parse::<i16>().ok();
    let today = zone.to_datetime(failed_at).date();
    let day = match captures.get(1) {
        Some(month) => {
            let month = MONTHS.iter().position(|name| *name == month.as_str())?;
            jiff::civil::Date::new(
                number(3)?,
                i8::try_from(month + 1).ok()?,
                i8::try_from(number(2)?).ok()?,
            )
            .ok()?
        }
        None => date(today.year(), today.month(), today.day()),
    };
    let hour = number(4)? % 12 + if &captures[6] == "PM" { 12 } else { 0 };
    let time = jiff::civil::Time::new(
        i8::try_from(hour).ok()?,
        i8::try_from(number(5)?).ok()?,
        0,
        0,
    )
    .ok()?;
    let ambiguous = zone.to_ambiguous_timestamp(day.to_datetime(time));
    // The repeated hour at a DST fall-back takes its later instant so a resume never fires early.
    let reset = match ambiguous.offset() {
        AmbiguousOffset::Fold { .. } => ambiguous.later().ok()?,
        _ => ambiguous.compatible().ok()?,
    };
    // Codex drops the seconds, so the next minute is the first one past the reset.
    let reset = reset.checked_add(SignedDuration::from_mins(1)).ok()?;
    (reset > failed_at).then(|| rfc3339(reset))
}
