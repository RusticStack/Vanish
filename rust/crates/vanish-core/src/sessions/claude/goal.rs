//! The thread's `/goal`, as the program's own replies and `Stop` hook tell it
//! (`nextClaudeGoal`).

use std::sync::LazyLock;

use regex::Regex;
use vanish_contracts::{OrchestrationV2ProviderGoal, OrchestrationV2ProviderGoalStatus};

const SET: &str = "Goal set: ";
const CLEARED_BY_ERROR: &str = "Goal cleared after an unrecoverable error (";

#[allow(
    clippy::expect_used,
    reason = "the pattern is a constant; a test compiles it"
)]
static ACTIVE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^Goal active: ([\s\S]+?) \((?:not yet evaluated|(\d+) turns?)\)")
        .expect("constant pattern")
});

#[derive(Default)]
pub(super) struct Goal {
    current: Option<OrchestrationV2ProviderGoal>,
    /// The model answered while the goal was active, so it was evaluated.
    checked: bool,
}

fn goal(objective: &str, checks: u64) -> OrchestrationV2ProviderGoal {
    OrchestrationV2ProviderGoal {
        objective: objective.to_owned(),
        status: OrchestrationV2ProviderGoalStatus::Active,
        resume_on_wake: None,
        tokens_used: None,
        token_budget: None,
        time_used_seconds: None,
        checks: Some(checks),
        last_check: None,
    }
}

impl Goal {
    /// Starts from what the thread's record holds.
    pub(super) fn restore(recorded: Option<OrchestrationV2ProviderGoal>) -> Self {
        Self {
            current: recorded,
            checked: false,
        }
    }

    fn set(&mut self, next: Option<OrchestrationV2ProviderGoal>) -> bool {
        let changed = self.current != next;
        self.current = next;
        changed
    }

    pub(super) fn current(&self) -> Option<&OrchestrationV2ProviderGoal> {
        self.current.as_ref()
    }

    pub(super) fn is_active(&self) -> bool {
        self.current
            .as_ref()
            .is_some_and(|g| g.status == OrchestrationV2ProviderGoalStatus::Active)
    }

    /// A reply the program wrote itself. `Some` when it confirms a goal change, which the goal
    /// shows instead of the text; the value says whether it changed.
    pub(super) fn reply(&mut self, text: &str) -> Option<bool> {
        let text = text.trim();
        if let Some(objective) = text.strip_prefix(SET) {
            let objective = objective.trim();
            return (!objective.is_empty()).then(|| self.set(Some(goal(objective, 0))));
        }
        if text.starts_with("Goal cleared: ") || text.starts_with("No goal set") {
            return Some(self.set(None));
        }
        let found = ACTIVE.captures(text)?;
        let objective = found.get(1)?.as_str();
        let checks = found
            .get(2)
            .and_then(|n| n.as_str().parse().ok())
            .unwrap_or_default();
        let mut next = goal(objective, checks);
        if let Some(current) = self.current.as_ref().filter(|g| g.objective == objective) {
            next = OrchestrationV2ProviderGoal {
                checks: Some(checks),
                status: OrchestrationV2ProviderGoalStatus::Active,
                ..current.clone()
            };
        }
        Some(self.set(Some(next)))
    }

    /// What a blocking `Stop` hook told the model: one more check of the goal it names.
    pub(super) fn stop_feedback(&mut self, feedback: &str) -> bool {
        let Some(current) = &self.current else {
            return false;
        };
        let Some(check) = feedback.strip_prefix(&format!("[{}]: ", current.objective)) else {
            return false;
        };
        let next = OrchestrationV2ProviderGoal {
            status: OrchestrationV2ProviderGoalStatus::Active,
            checks: Some(current.checks.unwrap_or_default() + 1),
            last_check: Some(check.trim().to_owned()),
            ..current.clone()
        };
        self.set(Some(next))
    }

    /// The program drops a goal on some failures and says so only in a notice.
    pub(super) fn notice(&mut self, message: &str) -> bool {
        message.starts_with(CLEARED_BY_ERROR) && self.set(None)
    }

    pub(super) fn turn_started(&mut self) {
        self.checked = false;
    }

    pub(super) fn answered(&mut self) {
        self.checked |= self.is_active();
    }

    /// The hook gave up on the goal for this turn.
    pub(super) fn unchecked(&mut self) {
        self.checked = false;
    }

    /// A turn that completed with nothing left running has met a checked goal.
    pub(super) fn turn_ended(&mut self, completed: bool, background: bool) {
        if !(std::mem::take(&mut self.checked) && completed && !background) {
            return;
        }
        if let Some(current) = &mut self.current
            && current.status == OrchestrationV2ProviderGoalStatus::Active
        {
            current.status = OrchestrationV2ProviderGoalStatus::Complete;
            current.resume_on_wake = None;
            current.last_check = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replies_and_hooks_move_the_goal() {
        let mut state = Goal::default();
        assert_eq!(state.reply("Hello"), None);
        assert_eq!(state.reply("Goal set: ship it"), Some(true));
        assert!(state.stop_feedback("[ship it]: tests fail"));
        assert_eq!(state.reply("Goal active: ship it (1 turn)"), Some(false));
        state.answered();
        state.turn_ended(true, false);
        let done = state.current().expect("a goal");
        assert_eq!(done.status, OrchestrationV2ProviderGoalStatus::Complete);
        assert_eq!(done.checks, Some(1));
    }
}
