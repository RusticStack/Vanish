//! What a watch of a pull request tells the agent, as pure functions.
//!
//! The reactor in the core sweeps every watched and linked pull request with
//! [`GitHub::pull_requests`](crate::GitHub::pull_requests), reads what [`plan_read`] asks for,
//! calls [`evaluate`] and sends the text.

use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::model::{Check, CheckStatus, Comment, CommentKind, MergeQueueRemoval, Mergeability};
use crate::time;

pub const WAKE_LIMIT: u32 = 10;
/// How long comments go unread while nothing says that there are new ones.
const REMARKS_REREAD_MS: i64 = 30 * 60_000;
pub const NO_CHECKS_MS: i64 = 15 * 60_000;
const LISTED_ITEMS: usize = 10;
const SNIPPET_LENGTH: usize = 200;

/// `ThreadPullRequestWatch`: what the watch has already told.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct WatchState {
    pub started_at: String,
    pub head_sha: Option<String>,
    pub failed_checks: Vec<String>,
    pub passed: bool,
    pub passed_checks: Vec<String>,
    pub owed_checks: Vec<String>,
    pub awaiting_approval: Vec<String>,
    pub approval_announced: bool,
    pub remarks_through: String,
    pub remark_ids: Vec<String>,
    pub conflicting: bool,
    /// Absent before the first reading, `null` once read with no removal.
    #[serde(skip_serializing_if = "Option::is_none", deserialize_with = "present")]
    pub merge_queue_removal_id: Option<Option<String>>,
    pub wakes: u32,
    /// `checks` or `all`: the first reading only records what is already true.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub awaiting_baseline: Option<String>,
    pub checks_awaited_since: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub checks_pending: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub until: Option<String>,
}

/// The counters of a pull request that change when there is something new to read.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Fingerprint {
    /// State, conflict, head, check counts and merge queue removals.
    pub status: String,
    /// Comment, review and thread counts and their newest edits.
    pub remarks: String,
}

/// What the last full read of a watched pull request saw. It lives in memory: after a restart,
/// or when a watch joins, everything is read again and [`WatchState`] keeps that quiet.
#[derive(Debug, Clone, Default)]
pub struct Seen {
    pub at: i64,
    pub fingerprint: Fingerprint,
    /// `false` when the comments could not be read.
    pub remarks_read: bool,
}

/// What a sweep has to read of one watched pull request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Plan {
    /// Read [`GitHub::detail`](crate::GitHub::detail) and call [`evaluate`].
    pub detail: bool,
    /// Read [`GitHub::remarks`](crate::GitHub::remarks) as well.
    pub remarks: bool,
}

/// Decides from the batched fingerprint what else a sweep reads; `watches` are those of this
/// pull request.
#[must_use]
pub fn plan_read(
    last: Option<&Seen>,
    fingerprint: &Fingerprint,
    watches: &[&WatchState],
    now: i64,
) -> Plan {
    let Some(last) = last else {
        return Plan {
            detail: true,
            remarks: true,
        };
    };
    // Nothing on GitHub changes when the no-checks deadline passes, or when a push clears a
    // watch's answer, so either alone prompts a read.
    let checks_due = watches.iter().any(|watch| {
        watch.checks_pending.is_none()
            || watch
                .checks_awaited_since
                .as_deref()
                .and_then(time::parse_ms)
                .is_some_and(|since| now - since >= NO_CHECKS_MS)
    });
    let remarks = last.fingerprint.remarks != fingerprint.remarks
        || !last.remarks_read
        || now - last.at >= REMARKS_REREAD_MS;
    Plan {
        detail: remarks || checks_due || last.fingerprint.status != fingerprint.status,
        remarks,
    }
}

fn present<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<Option<String>>, D::Error> {
    Option::deserialize(deserializer).map(Some)
}

/// The parts of a pull request a watch looks at.
#[derive(Debug, Clone, Default)]
pub struct WatchReading<'a> {
    pub head_sha: Option<&'a str>,
    pub checks: &'a [Check],
    pub mergeability: Mergeability,
    pub viewer: Option<&'a str>,
    pub author: Option<&'a str>,
    pub merge_queue_removal: Option<&'a MergeQueueRemoval>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Change {
    ChecksFailed(Vec<Check>),
    ChecksPassed { count: usize, required: bool },
    ChecksFinished { passed: usize, failing: Vec<Check> },
    AwaitingApproval(Vec<Check>),
    Remarks(Vec<Comment>),
    NoChecks { minutes: i64 },
    Conflicting,
    MergeQueueRemoved { reason: Option<String> },
}

#[derive(Debug, Clone, PartialEq)]
pub struct Report {
    pub changes: Vec<Change>,
    pub next: WatchState,
    /// Too many updates in a row were only comments, so the watch ends.
    pub exhausted: bool,
}

fn is_failed(check: &Check) -> bool {
    matches!(check.status, CheckStatus::Failure | CheckStatus::Cancelled)
}

/// `.../actions/runs/123`, from a check or job URL.
fn workflow_run_of(url: Option<&str>) -> Option<&str> {
    let url = url?;
    let marker = "/actions/runs/";
    url.rmatch_indices(marker).find_map(|(at, _)| {
        let digits = url[at + marker.len()..]
            .bytes()
            .take_while(u8::is_ascii_digit)
            .count();
        (digits > 0).then(|| &url[..at + marker.len() + digits])
    })
}

fn names(checks: &[&Check]) -> Vec<String> {
    checks.iter().map(|check| check.name.clone()).collect()
}

fn owned(checks: &[&Check]) -> Vec<Check> {
    checks.iter().map(|&check| check.clone()).collect()
}

fn unique(items: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut seen = HashSet::new();
    items
        .into_iter()
        .filter(|item| seen.insert(item.clone()))
        .collect()
}

static CODEX_STATE: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(
        r"^<!-- codex-pull-request-review-summary -->\s*<!-- codex-review-state:v1 ([^\r\n]+) -->",
    )
    .ok()
});
static CODERABBIT: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(r"<!-- This is an auto-generated reply by CodeRabbit -->[\s\S]*?<summary>[^\p{L}<]*Actions? performed</summary>\s*(?:<dl>\s*<dd>\s*<br>\s*)?(?:Full review|Review) triggered\.")
        .ok()
});

fn codex_running(state: &str) -> bool {
    let Ok(state) = serde_json::from_str::<Value>(state) else {
        return false;
    };
    let is = |review: &Value, key: &str, allowed: &[Value]| {
        review.get(key).is_some_and(|value| allowed.contains(value))
    };
    let running = |review: &Value| {
        let none = [Value::Null, Value::Bool(false)];
        is(review, "status", &[Value::from("running")])
            && is(review, "has_any_findings", &none)
            && is(review, "has_unresolved_findings", &none)
    };
    let inactive = |review: &Value| {
        [
            "commit_sha",
            "status",
            "has_any_findings",
            "has_unresolved_findings",
        ]
        .iter()
        .all(|key| is(review, key, &[Value::Null]))
    };
    state.get("code_review").is_some_and(running)
        && state
            .get("security_review")
            .is_none_or(|review| review.is_null() || inactive(review) || running(review))
}

fn head_of(text: &str, chars: usize) -> &str {
    text.char_indices()
        .nth(chars)
        .map_or(text, |(at, _)| &text[..at])
}

/// A bot saying it started a review is not something to act on.
fn is_acknowledgement(remark: &Comment) -> bool {
    let Some(author) = &remark.author else {
        return false;
    };
    let login = author.login.to_lowercase();
    let login = login.strip_suffix("[bot]").unwrap_or(&login);
    if login == "chatgpt-codex-connector" && remark.kind == CommentKind::IssueComment {
        let header = head_of(&remark.body, 2000);
        return CODEX_STATE
            .as_ref()
            .and_then(|pattern| pattern.captures(header))
            .is_some_and(|found| {
                header.contains(
                    "<summary><strong>Codex Review Summary</strong>: 🔄 Running</summary>",
                ) && codex_running(&found[1])
            });
    }
    login == "coderabbitai"
        && CODERABBIT
            .as_ref()
            .is_some_and(|pattern| pattern.is_match(head_of(&remark.body, 1000)))
}

fn active_at(remark: &Comment) -> &str {
    remark.edited_at.as_deref().unwrap_or(&remark.created_at)
}

/// Whether somebody else than `own` wrote it, and it says something.
pub(crate) fn is_from_others(remark: &Comment, own: Option<&str>) -> bool {
    let author = remark.author.as_ref().map(|author| author.login.as_str());
    let is_own = match (author, own) {
        (Some(author), Some(own)) => author.to_lowercase() == own.to_lowercase(),
        (author, own) => author == own,
    };
    !is_own && !is_acknowledgement(remark)
}

/// What the remarks written after `since` amount to, in a few words.
#[must_use]
pub fn said_since(remarks: &[Comment], since: i64) -> Option<&'static str> {
    // GitHub's times are whole seconds.
    let since = since.div_euclid(1000) * 1000;
    let fresh: Vec<&Comment> = remarks
        .iter()
        .filter(|remark| time::parse_ms(active_at(remark)).is_some_and(|at| at >= since))
        .collect();
    let is_there = |verdict| {
        let mut verdicts = fresh.iter().map(|remark| remark.review_state.as_deref());
        verdicts.any(|state| state == Some(verdict))
    };
    Some(if is_there("CHANGES_REQUESTED") {
        "changes requested"
    } else if is_there("APPROVED") {
        "approved"
    } else if is_there("COMMENTED") {
        "new review"
    } else {
        match fresh.len() {
            0 => return None,
            1 => "new comment",
            _ => "new comments",
        }
    })
}

/// Compares a reading with what was last told. `remarks` is `None` when comments could not be
/// read.
#[must_use]
pub fn evaluate(
    watch: &WatchState,
    reading: &WatchReading<'_>,
    remarks: Option<&[Comment]>,
    now: i64,
) -> Report {
    let mut changes = Vec::new();
    let head_sha = reading
        .head_sha
        .map(str::to_owned)
        .or_else(|| watch.head_sha.clone());
    let head_moved = watch.head_sha.is_some() && head_sha != watch.head_sha;
    let checks_baseline = watch.awaiting_baseline.is_some() && !head_moved;
    let baseline_all = watch.awaiting_baseline.as_deref() == Some("all");
    let carried = |list: &[String]| {
        if head_moved {
            Vec::new()
        } else {
            list.to_vec()
        }
    };
    let mut failed_checks = carried(&watch.failed_checks);
    let mut passed = !head_moved && watch.passed;
    let mut passed_checks = carried(&watch.passed_checks);
    let mut owed_checks = carried(&watch.owed_checks);
    let owed_before = owed_checks.clone();
    let mut awaiting_approval = carried(&watch.awaiting_approval);
    let mut approval_announced = !head_moved && watch.approval_announced;
    let mut checks_pending = !head_moved
        && watch
            .checks_pending
            .unwrap_or(watch.checks_awaited_since.is_some());

    let unread = reading.checks.iter().any(|c| c.placeholder == Some(true));
    let checks: Vec<&Check> = reading
        .checks
        .iter()
        .filter(|c| c.placeholder != Some(true))
        .collect();
    let failed: Vec<&Check> = checks.iter().copied().filter(|c| is_failed(c)).collect();
    let awaiting: Vec<&Check> = checks
        .iter()
        .copied()
        .filter(|c| c.status == CheckStatus::ActionRequired)
        .collect();
    let failed_before = failed_checks.clone();
    let newly_failed: Vec<&Check> = failed
        .iter()
        .copied()
        .filter(|c| !failed_before.contains(&c.name))
        .collect();
    let mut told_failed = false;
    if !checks.is_empty() {
        checks_pending = checks.iter().any(|c| c.status == CheckStatus::Pending)
            || (checks_baseline && unread && watch.checks_pending == Some(true));
        told_failed =
            !newly_failed.is_empty() && (!checks_baseline || watch.checks_pending == Some(true));
        if told_failed {
            changes.push(Change::ChecksFailed(owned(&newly_failed)));
        }
        if !approval_announced && !awaiting.is_empty() {
            if !checks_baseline {
                changes.push(Change::AwaitingApproval(owned(&awaiting)));
            }
            approval_announced = true;
        }
        failed_checks = names(&failed);
        let awaiting_now = unique(awaiting.iter().map(|c| {
            workflow_run_of(c.url.as_deref())
                .unwrap_or(&c.name)
                .to_owned()
        }));
        let unfinished = |status: CheckStatus| {
            matches!(status, CheckStatus::Pending | CheckStatus::ActionRequired)
        };
        let name_unfinished = |name: &str| {
            let mut matching = checks.iter().filter(|c| c.name == name).peekable();
            matching.peek().is_none() || matching.any(|c| unfinished(c.status))
        };
        let jobs_pending = checks.iter().any(|c| {
            c.status == CheckStatus::Pending
                && (c.url.is_none() || workflow_run_of(c.url.as_deref()).is_some())
        });
        let finished: HashSet<Option<&str>> = if jobs_pending {
            HashSet::new()
        } else {
            checks
                .iter()
                .filter(|c| !unfinished(c.status))
                .map(|c| workflow_run_of(c.url.as_deref()))
                .collect()
        };
        let still: Vec<String> = awaiting_approval
            .into_iter()
            .filter(|key| {
                !awaiting_now.contains(key)
                    && if workflow_run_of(Some(key)) == Some(key.as_str()) {
                        !finished.contains(&Some(key.as_str()))
                    } else {
                        name_unfinished(key)
                    }
            })
            .collect();
        awaiting_approval = awaiting_now.into_iter().chain(still).collect();
    }

    let required: Vec<&Check> = checks
        .iter()
        .copied()
        .filter(|c| c.required == Some(true))
        .collect();
    let gate = if required.is_empty() {
        &checks
    } else {
        &required
    };
    let passed_now = awaiting_approval.is_empty()
        && gate
            .iter()
            .all(|c| c.status != CheckStatus::Pending && !is_failed(c));
    if !checks.is_empty() && !(unread && passed_now) {
        let gate_names = names(gate);
        let told = if passed && passed_checks.is_empty() {
            gate_names.clone()
        } else {
            passed_checks.clone()
        };
        let gate_failed = gate.iter().any(|c| is_failed(c));
        let gate_grew = gate_names.iter().any(|name| !told.contains(name));
        let owed: Vec<String> = if !gate_failed && !told.is_empty() {
            checks
                .iter()
                .filter(|c| c.required != Some(true) && owed_checks.contains(&c.name))
                .map(|c| c.name.clone())
                .collect()
        } else {
            Vec::new()
        };
        let settled = failed.is_empty()
            && awaiting_approval.is_empty()
            && checks.iter().all(|c| c.status != CheckStatus::Pending);
        owed_checks = owed.clone();
        if passed_now && (told.is_empty() || gate_grew) {
            if !checks_baseline || (watch.checks_pending == Some(true) && settled) {
                changes.push(Change::ChecksPassed {
                    count: gate.len(),
                    required: !required.is_empty(),
                });
            }
            owed_checks = if required.is_empty() {
                Vec::new()
            } else {
                checks
                    .iter()
                    .filter(|c| c.required != Some(true) && c.status == CheckStatus::Pending)
                    .map(|c| c.name.clone())
                    .collect()
            };
        } else if settled && !owed.is_empty() {
            changes.push(Change::ChecksPassed {
                count: checks.len(),
                required: false,
            });
            owed_checks.clear();
        } else if gate_failed {
            let rerun = failed_before.iter().any(|n| !failed_checks.contains(n));
            let running = unread
                || !awaiting_approval.is_empty()
                || checks.iter().any(|c| {
                    matches!(c.status, CheckStatus::Pending | CheckStatus::ActionRequired)
                });
            if running {
                if !owed_before.is_empty() || rerun || !newly_failed.is_empty() {
                    owed_checks = failed_checks.clone();
                }
            } else if !owed_before.is_empty()
                || rerun
                || (told_failed && failed.len() < checks.len())
            {
                changes.push(Change::ChecksFinished {
                    passed: checks
                        .iter()
                        .filter(|c| c.status == CheckStatus::Success)
                        .count(),
                    failing: owned(&failed),
                });
            }
        }
        passed = passed_now;
        passed_checks = if gate_failed {
            Vec::new()
        } else if !passed_now {
            told
        } else if required.is_empty() {
            unique(told.into_iter().chain(gate_names))
        } else {
            gate_names
        };
    }

    let awaited_before = if head_moved || baseline_all {
        Some(time::iso(now))
    } else {
        watch.checks_awaited_since.clone()
    };
    let mut checks_awaited_since = awaited_before.filter(|_| checks.is_empty());
    let awaited_ms = checks_awaited_since
        .as_deref()
        .and_then(time::parse_ms)
        .map_or(0, |since| now - since);
    if !unread && awaited_ms >= NO_CHECKS_MS {
        changes.push(Change::NoChecks {
            minutes: (awaited_ms + 30_000) / 60_000,
        });
        checks_awaited_since = None;
        checks_pending = false;
    } else if checks_awaited_since.is_some() {
        checks_pending = true;
    }

    let own = reading.viewer.or(reading.author).map(str::to_lowercase);
    let through = time::parse_ms(&watch.remarks_through).unwrap_or(0);
    let at = |remark: &Comment| time::parse_ms(active_at(remark)).unwrap_or(0);
    let fresh: Vec<&Comment> = remarks
        .unwrap_or_default()
        .iter()
        .filter(|remark| {
            let when = at(remark);
            (when > through || (when == through && !watch.remark_ids.contains(&remark.id)))
                && remark.author.as_ref().map(|a| a.login.to_lowercase()) != own
        })
        .collect();
    let actionable: Vec<Comment> = fresh
        .iter()
        .filter(|remark| !is_acknowledgement(remark))
        .map(|&remark| remark.clone())
        .collect();
    if !actionable.is_empty() {
        changes.push(Change::Remarks(actionable));
    }
    let latest = fresh.iter().map(|r| at(r)).fold(through, i64::max);
    let at_latest: Vec<&&Comment> = fresh.iter().filter(|r| at(r) == latest).collect();
    let remarks_through = match at_latest.first() {
        Some(first) if latest != through => active_at(first).to_owned(),
        _ => watch.remarks_through.clone(),
    };
    let mut remark_ids = if latest == through {
        watch.remark_ids.clone()
    } else {
        Vec::new()
    };
    remark_ids.extend(at_latest.iter().map(|r| r.id.clone()));

    let told_conflict = !head_moved && watch.conflicting;
    if !baseline_all && reading.mergeability == Mergeability::Conflicting && !told_conflict {
        changes.push(Change::Conflicting);
    }
    let conflicting = if reading.mergeability == Mergeability::Unknown {
        told_conflict
    } else {
        reading.mergeability == Mergeability::Conflicting
    };
    if let Some(removal) = reading.merge_queue_removal
        && removal.reason.as_deref() != Some("merged")
        && watch
            .merge_queue_removal_id
            .as_ref()
            .and_then(Option::as_deref)
            != Some(&removal.id)
        && (watch.merge_queue_removal_id.is_some()
            || time::parse_ms(&removal.removed_at)
                .zip(time::parse_ms(&watch.started_at))
                .is_some_and(|(removed, started)| removed >= started / 1000 * 1000))
    {
        changes.push(Change::MergeQueueRemoved {
            reason: removal.reason.clone(),
        });
    }
    let merge_queue_removal_id = Some(
        reading
            .merge_queue_removal
            .map(|removal| removal.id.clone())
            .or_else(|| watch.merge_queue_removal_id.clone().flatten()),
    );

    let comments_only =
        !changes.is_empty() && changes.iter().all(|c| matches!(c, Change::Remarks(_)));
    let progress = head_moved || (!changes.is_empty() && !comments_only);
    let wakes = if progress { 0 } else { watch.wakes } + u32::from(comments_only);
    let awaiting_baseline = (checks_baseline
        && (unread || (reading.head_sha.is_none() && checks.is_empty())))
    .then(|| "checks".to_owned());
    Report {
        changes,
        next: WatchState {
            started_at: watch.started_at.clone(),
            head_sha,
            failed_checks,
            passed,
            passed_checks,
            owed_checks,
            awaiting_approval,
            approval_announced,
            remarks_through,
            remark_ids,
            conflicting,
            merge_queue_removal_id,
            wakes,
            awaiting_baseline,
            checks_awaited_since,
            checks_pending: Some(checks_pending),
            until: watch.until.clone(),
        },
        exhausted: comments_only && wakes >= WAKE_LIMIT,
    }
}

const TAGS: &str = "a|abbr|b|blockquote|br|caption|cite|code|dd|del|details|div|dl|dt|em|h1|h2|h3|h4|h5|h6|hr|i|img|ins|kbd|li|mark|ol|p|picture|pre|q|s|samp|small|source|span|strike|strong|sub|summary|sup|table|tbody|td|tfoot|th|thead|tr|tt|ul|var";

/// An HTML tag of a known name starting at `text`: (closing, name, length).
fn tag_at(text: &str) -> Option<(bool, &str, usize)> {
    let rest = text.strip_prefix('<')?;
    let (closing, rest) = match rest.strip_prefix('/') {
        Some(rest) => (true, rest),
        None => (false, rest),
    };
    let length = rest.bytes().take_while(u8::is_ascii_alphanumeric).count();
    let name = &rest[..length];
    let after = &rest[length..];
    if !TAGS.split('|').any(|tag| tag == name)
        || !after.starts_with(|c: char| c.is_whitespace() || c == '/' || c == '>')
    {
        return None;
    }
    let mut quote = None;
    for (at, c) in after.char_indices() {
        match (quote, c) {
            (Some(open), c) if c == open => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(c),
            (None, '<') => return None,
            (None, '>') => {
                let used = text.len() - after.len() + at + 1;
                return Some((closing, name, used));
            }
            _ => {}
        }
    }
    None
}

/// The length of a code span starting with the backticks at `text`, if it closes within the
/// paragraph.
fn code_span(text: &str) -> Option<usize> {
    let ticks = text.bytes().take_while(|b| *b == b'`').count();
    let bytes = text.as_bytes();
    let mut at = ticks;
    while at < bytes.len() {
        match bytes[at] {
            b'`' => {
                let run = bytes[at..].iter().take_while(|b| **b == b'`').count();
                if run == ticks {
                    return Some(at + run);
                }
                at += run;
            }
            b'\n' => {
                let blank = bytes[at + 1..]
                    .iter()
                    .find(|b| !matches!(b, b' ' | b'\t' | b'\r'));
                if blank == Some(&b'\n') {
                    return None;
                }
                at += 1;
            }
            _ => at += 1,
        }
    }
    None
}

/// Drops HTML tags from prose but keeps code spans and generics such as `Vec<p>`.
fn without_tags(prose: &str) -> String {
    let mut kept: HashMap<&str, usize> = HashMap::new();
    let mut out = String::new();
    let (mut from, mut at) = (0, 0);
    while let Some(found) = prose[at..].find(['`', '<']) {
        at += found;
        if prose[at..].starts_with('`') {
            let ticks = prose[at..].bytes().take_while(|b| *b == b'`').count();
            at += code_span(&prose[at..]).unwrap_or(ticks);
            continue;
        }
        let Some((closing, name, length)) = tag_at(&prose[at..]) else {
            at += 1;
            continue;
        };
        let held = kept.get(name).copied().unwrap_or(0);
        let after_word = prose[..at]
            .chars()
            .next_back()
            .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_');
        if closing && held > 0 {
            kept.insert(name, held - 1);
        } else if !closing && after_word {
            kept.insert(name, held + 1);
        } else {
            out.push_str(&prose[from..at]);
            out.push(' ');
            from = at + length;
        }
        at += length;
    }
    out.push_str(&prose[from..]);
    out
}

/// The fence a line opens or closes, and what follows it.
fn fence_of(line: &str) -> Option<(&str, &str)> {
    let indented = line.trim_start_matches(' ');
    if line.len() - indented.len() > 3 {
        return None;
    }
    let mark = indented.chars().next().filter(|c| matches!(c, '`' | '~'))?;
    let run = indented.len() - indented.trim_start_matches(mark).len();
    (run >= 3).then(|| indented.split_at(run))
}

fn is_indented_code(line: &str) -> bool {
    let rest = line.trim_start_matches(' ');
    let spaces = line.len() - rest.len();
    (spaces >= 4 || rest.starts_with('\t')) && !line.trim().is_empty()
}

fn without_markup(body: &str) -> String {
    let mut parts: Vec<String> = Vec::new();
    let mut prose: Vec<&str> = Vec::new();
    let mut fence: Option<&str> = None;
    let mut after_text = false;
    for line in body.split('\n') {
        let mut is_code = true;
        if let Some(open) = fence {
            if let Some((closer, rest)) = fence_of(line)
                && rest.trim().is_empty()
                && closer.starts_with(&open[..1])
                && closer.len() >= open.len()
            {
                fence = None;
            }
        } else if let Some((opener, rest)) = fence_of(line)
            && !(opener.starts_with('`') && rest.contains('`'))
        {
            fence = Some(opener);
        } else {
            is_code = !after_text && is_indented_code(line);
        }
        if is_code {
            if !prose.is_empty() {
                parts.push(without_tags(&prose.join("\n")));
                prose.clear();
            }
            parts.push(line.to_owned());
            after_text = false;
        } else {
            prose.push(line);
            after_text = !line.trim().is_empty();
        }
    }
    if !prose.is_empty() {
        parts.push(without_tags(&prose.join("\n")));
    }
    parts.join("\n")
}

fn without_comments(body: &str) -> String {
    let mut out = String::new();
    let mut rest = body;
    while let Some(start) = rest.find("<!--") {
        let Some(end) = rest[start + 4..].find("-->") else {
            break;
        };
        out.push_str(&rest[..start]);
        out.push(' ');
        rest = &rest[start + 4 + end + 3..];
    }
    out.push_str(rest);
    out
}

fn snippet(body: &str) -> String {
    let text = without_markup(&without_comments(body));
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if text.encode_utf16().count() <= SNIPPET_LENGTH {
        return text;
    }
    let mut length = 0;
    let head: String = text
        .chars()
        .take_while(|c| {
            length += c.len_utf16();
            length <= SNIPPET_LENGTH - 3
        })
        .collect();
    format!("{head}...")
}

fn listed<T>(items: &[T], line: impl Fn(&T) -> String) -> Vec<String> {
    let mut lines: Vec<String> = items.iter().take(LISTED_ITEMS).map(line).collect();
    if items.len() > LISTED_ITEMS {
        lines.push(format!("  - and {} more", items.len() - LISTED_ITEMS));
    }
    lines
}

fn failed_line(check: &Check) -> String {
    let status = match check.status {
        CheckStatus::Failure => String::new(),
        status => format!(" ({})", status.name()),
    };
    let url = check
        .url
        .as_ref()
        .map(|u| format!(" {u}"))
        .unwrap_or_default();
    format!("  - {}{status}{url}", check.name)
}

fn plural(count: usize, one: &'static str, many: &'static str) -> &'static str {
    if count == 1 { one } else { many }
}

fn change_lines(change: &Change, base: &str, commit: &str) -> Vec<String> {
    let headed = |head: String, mut rest: Vec<String>| {
        rest.insert(0, head);
        rest
    };
    match change {
        Change::ChecksFailed(failed) => headed(
            format!("- Checks failed{commit}:"),
            listed(failed, failed_line),
        ),
        Change::ChecksFinished { passed, failing } => headed(
            format!(
                "- Every check has finished{commit}: {passed} passed, {} still failing:",
                failing.len()
            ),
            listed(failing, failed_line),
        ),
        Change::AwaitingApproval(checks) => headed(
            format!("- Checks are waiting for approval or action from a maintainer{commit}:"),
            listed(checks, |c| {
                let url = c.url.as_ref().map(|u| format!(" {u}")).unwrap_or_default();
                format!("  - {}{url}", c.name)
            }),
        ),
        Change::ChecksPassed { count, required } => vec![format!(
            "- All {count} {}{} passed{commit}.",
            if *required { "required " } else { "" },
            plural(*count, "check", "checks")
        )],
        Change::Remarks(remarks) => headed(
            format!(
                "- {} new {}:",
                remarks.len(),
                plural(remarks.len(), "comment", "comments")
            ),
            listed(remarks, |remark| {
                let wrote = remark.author.as_ref().map_or("someone", |a| &a.login);
                let on = remark
                    .path
                    .as_ref()
                    .map(|p| format!(" on {p}"))
                    .unwrap_or_default();
                let body = snippet(&remark.body);
                let said = if body.is_empty() {
                    remark
                        .review_state
                        .clone()
                        .unwrap_or_else(|| "reviewed".to_owned())
                } else {
                    format!("\"{body}\"")
                };
                let url = remark
                    .url
                    .as_ref()
                    .map(|u| format!(" {u}"))
                    .unwrap_or_default();
                format!("  - {wrote}{on}: {said}{url}")
            }),
        ),
        Change::NoChecks { minutes } => vec![format!(
            "- No checks have reported{commit} after {minutes} minutes. None may be configured to run on this change."
        )],
        Change::Conflicting => vec![format!("- The branch now conflicts with {base}.")],
        Change::MergeQueueRemoved { reason } => {
            let reason = reason
                .as_ref()
                .map(|r| format!(": {r}"))
                .unwrap_or_default();
            vec![format!(
                "- It was removed from the merge queue without merging{reason}."
            )]
        }
    }
}

const CLOSING: &str = "Look into each item and act on it as your task requires. This PR stays linked and watched, so do not link, watch, or list it again. End your turn when you are done, and Vanish wakes you on the next change. When you hand the work back to the user, call unwatch_pull_request first so the thread returns to their inbox.";
const CLOSING_PLURAL: &str = "Look into each item and act on it as your task requires. Each PR Vanish still watches stays linked and watched, so do not link, watch, or list them again. End your turn when you are done, and Vanish wakes you on the next change. When you hand the work back to the user, call unwatch_pull_request for each first so the thread returns to their inbox.";

/// The message that wakes the agent and its notification.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Wake {
    pub text: String,
    /// `completed`, `failed` or `updated`.
    pub outcome: &'static str,
    pub summary: String,
}

#[must_use]
pub fn message(
    number: u64,
    url: &str,
    base: &str,
    head_sha: Option<&str>,
    report: &Report,
) -> Wake {
    let commit = head_sha
        .map(|sha| format!(" on {}", head_of(sha, 7)))
        .unwrap_or_default();
    let mut lines = vec![format!(
        "Update on pull request #{number} ({url}), which Vanish is watching for you:"
    )];
    for change in &report.changes {
        lines.extend(change_lines(change, base, &commit));
    }
    lines.push(String::new());
    lines.push(if report.exhausted {
        format!(
            "Vanish stopped watching after {WAKE_LIMIT} comment-only updates in a row. Call watch_pull_request to watch it again."
        )
    } else {
        CLOSING.to_owned()
    });
    let failed = report.changes.iter().any(|change| {
        matches!(
            change,
            Change::ChecksFailed(_)
                | Change::ChecksFinished { .. }
                | Change::Conflicting
                | Change::MergeQueueRemoved { .. }
        )
    });
    let passed = report
        .changes
        .iter()
        .all(|change| matches!(change, Change::ChecksPassed { .. }));
    let mut summary: Vec<&str> = report
        .changes
        .iter()
        .map(|change| match change {
            Change::ChecksFailed(_) => "checks failed",
            Change::ChecksPassed { .. } => "checks passed",
            Change::ChecksFinished { .. } => "checks finished",
            Change::AwaitingApproval(_) => "checks await approval",
            Change::Remarks(_) => "new comments",
            Change::NoChecks { .. } => "no checks reported",
            Change::Conflicting => "merge conflict",
            Change::MergeQueueRemoved { .. } => "removed from merge queue",
        })
        .collect();
    if report.exhausted {
        summary.push("stopped watching");
    }
    Wake {
        text: lines.join("\n"),
        outcome: if failed {
            "failed"
        } else if passed {
            "completed"
        } else {
            "updated"
        },
        summary: format!("#{number}: {}", summary.join(", ")),
    }
}

/// The last message of a watch, sent when the pull request is merged or closed.
#[must_use]
pub fn end_message(
    number: u64,
    url: &str,
    merged: bool,
    base: &str,
    merged_by: Option<&str>,
    merge_commit: Option<&str>,
) -> Wake {
    let how = if merged {
        format!(
            "was merged into {base}{}{}",
            merged_by.map(|by| format!(" by {by}")).unwrap_or_default(),
            merge_commit
                .map(|sha| format!(" as {}", head_of(sha, 7)))
                .unwrap_or_default()
        )
    } else {
        "was closed without merging".to_owned()
    };
    let mut text = format!("Pull request #{number} ({url}) {how}, so Vanish stopped watching it.");
    if !merged {
        text.push_str(" If it is reopened, call watch_pull_request to watch it again.");
    }
    Wake {
        text,
        outcome: if merged { "completed" } else { "updated" },
        summary: format!(
            "#{number}: {}, stopped watching",
            if merged { "merged" } else { "closed" }
        ),
    }
}

/// Joins the wakes of several watched pull requests into one message.
#[must_use]
pub fn combine(mut wakes: Vec<Wake>) -> Option<Wake> {
    if wakes.len() < 2 {
        return wakes.pop();
    }
    let closing = format!("\n\n{CLOSING}");
    let watching = wakes.iter().any(|w| w.text.ends_with(&closing));
    let outcome = if wakes.iter().any(|w| w.outcome == "failed") {
        "failed"
    } else if wakes.iter().all(|w| w.outcome == "completed") {
        "completed"
    } else {
        "updated"
    };
    let summary: Vec<&str> = wakes.iter().map(|w| w.summary.as_str()).collect();
    let summary = summary.join("; ");
    let mut texts: Vec<&str> = wakes
        .iter()
        .map(|w| w.text.strip_suffix(&closing).unwrap_or(&w.text))
        .collect();
    if watching {
        texts.push(CLOSING_PLURAL);
    }
    Some(Wake {
        text: texts.join("\n\n"),
        outcome,
        summary,
    })
}
