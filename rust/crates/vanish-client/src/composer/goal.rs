//! The goal a provider works toward over many turns.

use vanish_contracts::OrchestrationV2ProviderGoalStatus as Status;

use super::turn::active_run;
use crate::chat::ChatData;

/// A goal and how far it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Goal {
    pub title: &'static str,
    pub objective: String,
    /// `12k / 200k tokens · 5m · 3 checks`.
    pub progress: String,
    pub active: bool,
    pub can_resume: bool,
    pub can_clear: bool,
}

/// `950`, `12k`, `1.2M`.
#[must_use]
pub fn token_text(tokens: u64) -> String {
    match tokens {
        0..1_000 => tokens.to_string(),
        1_000..999_500 => format!("{}k", (tokens + 500) / 1_000),
        _ => {
            let tenths = (tokens + 50_000) / 100_000;
            if tenths.is_multiple_of(10) {
                format!("{}M", tenths / 10)
            } else {
                format!("{}.{}M", tenths / 10, tenths % 10)
            }
        }
    }
}

fn duration_text(seconds: u64) -> String {
    let minutes = seconds / 60;
    match (minutes / 60, minutes % 60) {
        (0, minutes) => format!("{minutes}m"),
        (hours, 0) => format!("{hours}h"),
        (hours, minutes) => format!("{hours}h {minutes}m"),
    }
}

/// The goal of the chat's current conversation with its provider.
#[must_use]
pub fn goal(data: &ChatData) -> Option<Goal> {
    let id = data.thread.active_provider_thread_id.as_ref()?;
    let thread = data.provider_threads.get(id.as_str())?;
    let goal = thread.goal.as_ref()?;
    let working = active_run(data).is_some();
    let title = match goal.status {
        Status::Active if working => "Pursuing goal",
        Status::Active => "Goal set",
        Status::Paused => "Goal paused",
        Status::Blocked => "Goal blocked",
        Status::UsageLimited => "Goal hit a usage limit",
        Status::BudgetLimited => "Goal reached its token budget",
        Status::Complete => "Goal complete",
    };
    let mut progress = Vec::new();
    if let Some(used) = goal.tokens_used {
        progress.push(match goal.token_budget.flatten() {
            Some(budget) => format!("{} / {} tokens", token_text(used), token_text(budget)),
            None => format!("{} tokens", token_text(used)),
        });
    }
    if let Some(seconds) = goal.time_used_seconds.filter(|seconds| *seconds >= 60) {
        progress.push(duration_text(seconds));
    }
    if let Some(checks) = goal.checks.filter(|checks| *checks > 0) {
        progress.push(format!(
            "{checks} check{}",
            if checks == 1 { "" } else { "s" }
        ));
    }
    let driver = thread.driver.as_str();
    let can_clear = driver != "antigravity";
    Some(Goal {
        title,
        objective: goal.objective.clone(),
        progress: progress.join(" · "),
        active: goal.status == Status::Active,
        // Claude Code goes on with a goal by itself.
        can_resume: can_clear
            && driver != "claudeAgent"
            && !working
            && !matches!(goal.status, Status::Active | Status::Complete),
        can_clear,
    })
}
