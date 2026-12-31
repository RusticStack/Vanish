//! Codex goals: what `/goal` set, the turns Codex starts by itself to work on one, and when
//! such a run ends.

use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};
use tokio::sync::oneshot;
use tokio::time::Instant;
use vanish_contracts::{
    OrchestrationV2ProviderGoal, OrchestrationV2ProviderGoalStatus as GoalStatus,
    OrchestrationV2ProviderTurn, RunId,
};

use super::retry::Attempts;
use super::state::{Job, State};
use super::turns::{Orphan, PendingRoot, Terminal};
use crate::model::{TerminalStatus, TurnInput, Update};

/// Codex starts the next goal turn milliseconds after the last one completes.
const CONTINUATION_GRACE: Duration = Duration::from_secs(5);

#[derive(Default)]
pub(super) struct Goals {
    /// `None` while Codex has not said; `Some(None)` when there is no goal.
    pub goal: Option<Option<OrchestrationV2ProviderGoal>>,
    /// Stop calls under way: a held run must not complete while one looks for its target.
    pub stops: u32,
    /// The goal was paused to wait for a pending wake; the next turn resumes it.
    pub paused_for_wake: bool,
    /// Setting a goal passes through other states; only the result is published.
    pub updates_held: bool,
    /// A `/goal` command is starting the first turn of a goal.
    pub activation: Option<Activation>,
    /// A completed turn whose run waits for the next goal turn.
    pub hold: Option<Hold>,
    /// The thread was loaded to continue a run a server restart cut off: a goal turn Codex
    /// starts by itself is stopped, but the goal stays active for that run's turn.
    pub restart_load: Option<RestartLoad>,
}

/// The load of a thread for the run that continues it after a restart.
pub(super) struct RestartLoad {
    pub run_id: RunId,
    /// The run ended and the goal could not be paused.
    pub ended: bool,
}

pub(super) struct Activation {
    pub stopped: bool,
    pub wake_objective: Option<String>,
}

pub(super) struct Hold {
    pub terminal: Terminal,
    pub completed: OrchestrationV2ProviderTurn,
    pub input: Arc<TurnInput>,
    pub run_turns: Vec<String>,
    pub attempts: Attempts,
    pub output_after_late_interrupt: bool,
    pub deadline: Option<Instant>,
    /// Calls that wait for the next goal turn; dropped with the hold.
    pub waiters: Vec<oneshot::Sender<()>>,
}

impl Goals {
    pub(super) fn is_active(&self) -> bool {
        matches!(&self.goal, Some(Some(goal)) if goal.status == GoalStatus::Active)
    }

    /// Whether a completed turn of the run waits for another.
    pub(super) fn holds_runs(&self) -> bool {
        self.is_active() || self.activation.as_ref().is_some_and(|a| !a.stopped)
    }

    pub(super) fn is_stopping(&self) -> bool {
        self.stops > 0
    }
}

/// The goal of a `thread/goal/*` answer or notification.
pub(super) fn goal_from_codex(goal: &Value) -> Option<OrchestrationV2ProviderGoal> {
    let objective = goal["objective"].as_str()?.trim();
    if objective.is_empty() {
        return None;
    }
    let status = match goal["status"].as_str()? {
        "active" => GoalStatus::Active,
        "paused" => GoalStatus::Paused,
        "blocked" => GoalStatus::Blocked,
        "usageLimited" => GoalStatus::UsageLimited,
        "budgetLimited" => GoalStatus::BudgetLimited,
        "complete" => GoalStatus::Complete,
        _ => return None,
    };
    let number = |key: &str| goal[key].as_i64().map(|n| u64::try_from(n).unwrap_or(0));
    serde_json::from_value(json!({
        "objective": objective,
        "status": status,
        "tokensUsed": number("tokensUsed").unwrap_or(0),
        "tokenBudget": goal["tokenBudget"],
        "timeUsedSeconds": number("timeUsedSeconds").unwrap_or(0),
    }))
    .inspect_err(|error| tracing::warn!(%error, "unreadable Codex goal"))
    .ok()
}

/// What `/goal` shows.
pub(super) fn describe(goal: &OrchestrationV2ProviderGoal) -> String {
    let status = serde_json::to_value(goal.status)
        .ok()
        .and_then(|value| value.as_str().map(|status| status.replacen('_', " ", 1)))
        .unwrap_or_default();
    format!("Goal {status}: {}", goal.objective)
}

impl State {
    /// Keeps what Codex said about the goal. `previous` is the stored record's goal.
    pub(super) fn record_goal(&mut self, token: u64, goal: Option<OrchestrationV2ProviderGoal>) {
        let Some(session) = self.sessions.get_mut(&token) else {
            return;
        };
        let previous = session.provider_thread.goal.clone();
        let goals = &mut session.turns.goals;
        if let Some(activation) = &mut goals.activation
            && goal.as_ref().is_none_or(|goal| {
                Some(&goal.objective) != activation.wake_objective.as_ref()
                    || matches!(goal.status, GoalStatus::Active | GoalStatus::Complete)
            })
        {
            activation.wake_objective = None;
        }
        match &goal {
            Some(paused) if paused.status == GoalStatus::Paused => {
                // The stored goal records this pause across restarts of the app-server.
                if goals.goal.is_none()
                    && previous.is_some_and(|previous| {
                        previous.status == GoalStatus::Paused
                            && previous.resume_on_wake.is_some()
                            && previous.objective == paused.objective
                    })
                {
                    goals.paused_for_wake = true;
                }
            }
            _ => goals.paused_for_wake = false,
        }
        goals.goal = Some(goal);
    }

    /// Writes the goal onto the provider thread when it changed.
    pub(super) fn emit_goal_update(&mut self, token: u64, session_scoped: bool) {
        let now = self.now();
        let driver = self.shared.driver.clone();
        let Some(session) = self.sessions.get_mut(&token) else {
            return;
        };
        let goals = &session.turns.goals;
        if goals.updates_held {
            return;
        }
        let Some(goal) = &goals.goal else {
            return;
        };
        let mut goal = goal.clone();
        if goals.paused_for_wake
            && let Some(goal) = &mut goal
            && goal.status == GoalStatus::Paused
        {
            goal.resume_on_wake = Some(Default::default());
        }
        if session.provider_thread.goal == goal {
            return;
        }
        session.provider_thread.goal = goal;
        session.provider_thread.updated_at = now;
        let update = Update::ProviderThreadUpdated {
            driver,
            provider_thread: Box::new(session.provider_thread.clone()),
            pending_background_work: None,
            session_scoped: session_scoped.then_some(true),
            retained_native_turn_ids: None,
        };
        self.emit(token, update);
    }

    pub(super) fn goal_notification(&mut self, token: u64, goal: Option<&Value>) {
        let goal = goal.and_then(goal_from_codex);
        let active = goal
            .as_ref()
            .is_some_and(|goal| goal.status == GoalStatus::Active);
        self.record_goal(token, goal);
        self.emit_goal_update(token, false);
        if !active {
            self.release_goal_hold(token);
        }
    }

    /// Holds the run of a completed turn until Codex starts the next goal turn.
    pub(super) fn hold_for_goal(
        &mut self,
        token: u64,
        turn_id: &str,
        terminal: Terminal,
        completed: OrchestrationV2ProviderTurn,
    ) {
        let Some(turn) = self.turns.get(turn_id) else {
            return;
        };
        let Some(input) = &turn.input else {
            return;
        };
        let thread_id = turn.scope.thread_id.clone();
        let hold = Hold {
            terminal,
            completed,
            input: Arc::clone(input),
            run_turns: {
                let mut run_turns = turn.run_turns.clone();
                run_turns.push(turn.native_id.clone());
                run_turns
            },
            attempts: turn.attempts,
            output_after_late_interrupt: turn.output_after_late_interrupt,
            deadline: Some(Instant::now() + CONTINUATION_GRACE),
            waiters: Vec::new(),
        };
        let held = hold.completed.id.clone();
        let Some(session) = self.sessions.get_mut(&token) else {
            return;
        };
        session.turns.goals.hold = Some(hold);
        // A continuation turn would only report that a delegated task is still running.
        let host = Arc::clone(&self.shared.host);
        self.spawn(async move {
            let waits = host.has_pending_wake(&thread_id).await;
            Box::new(move |state: &mut State| {
                if waits && state.goal_hold_is(token, &held) {
                    state.pause_held_goal(token, true);
                }
            }) as Job
        });
    }

    fn goal_hold_is(&self, token: u64, turn: &vanish_contracts::ProviderTurnId) -> bool {
        self.sessions
            .get(&token)
            .and_then(|session| session.turns.goals.hold.as_ref())
            .is_some_and(|hold| hold.completed.id == *turn && hold.deadline.is_some())
    }

    /// A goal must not read as active once its run ends: pauses it and then settles the run.
    pub(super) fn pause_held_goal(&mut self, token: u64, waits_for_wake: bool) {
        let Some(session) = self.sessions.get_mut(&token) else {
            return;
        };
        let native_id = session.native_id.clone();
        let goals = &mut session.turns.goals;
        if goals.stops > 0 || !goals.is_active() {
            if let Some(hold) = &mut goals.hold {
                hold.deadline = None;
            }
            return;
        }
        let Some(hold) = goals.hold.take() else {
            return;
        };
        // A turn Codex starts before the run settles is an orphan once the goal reads paused.
        goals.stops += 1;
        if !waits_for_wake {
            tracing::warn!(thread = %native_id, "no next goal turn; pausing the goal");
        }
        let codex = self.codex.clone();
        self.spawn(async move {
            let params = json!({ "threadId": native_id, "status": "paused" });
            let paused = tokio::time::timeout(
                Duration::from_secs(10),
                codex.request("thread/goal/set", params),
            )
            .await;
            Box::new(move |state: &mut State| {
                match paused {
                    Ok(Ok(answer)) => {
                        let goal = goal_from_codex(&answer["goal"]);
                        let is_paused = goal
                            .as_ref()
                            .is_some_and(|goal| goal.status == GoalStatus::Paused);
                        state.record_goal(token, goal);
                        if let Some(session) = state.sessions.get_mut(&token)
                            && waits_for_wake
                            && is_paused
                        {
                            session.turns.goals.paused_for_wake = true;
                        }
                        state.emit_goal_update(token, false);
                    }
                    Ok(Err(error)) => tracing::warn!(%error, "pausing the Codex goal failed"),
                    Err(_) => tracing::warn!("pausing the Codex goal timed out"),
                }
                state.settle_goal_hold(token, hold, TerminalStatus::Completed);
                if let Some(session) = state.sessions.get_mut(&token) {
                    session.turns.goals.stops = session.turns.goals.stops.saturating_sub(1);
                }
            }) as Job
        });
    }

    pub(super) fn settle_goal_hold(&mut self, token: u64, hold: Hold, status: TerminalStatus) {
        let mut terminal = hold.terminal;
        let thread_id = terminal.scope.thread_id.clone();
        let driver = terminal.scope.driver.clone();
        terminal.terminal.status = status;
        self.emit(
            token,
            Update::ProviderTurnUpdated {
                driver,
                thread_id: Some(thread_id),
                provider_turn: Box::new(hold.completed.clone()),
                retained_runtime_request_ids: None,
            },
        );
        self.emit_root_terminal(token, terminal);
        if status == TerminalStatus::Completed
            && let Some(native_id) = hold
                .completed
                .native_turn_ref
                .as_ref()
                .and_then(|r| r.native_id.clone())
            && let Some(thread) = self.sessions.get(&token).map(|s| s.native_id.clone())
        {
            let tier = super::records::service_tier(&hold.input.model_selection);
            self.sample_suggestion(token, &thread, &native_id, hold.input, tier);
        }
    }

    /// Ends a held run whose goal is no longer active.
    pub(super) fn release_goal_hold(&mut self, token: u64) {
        let Some(session) = self.sessions.get_mut(&token) else {
            return;
        };
        let goals = &mut session.turns.goals;
        if goals.stops > 0 {
            return;
        }
        if let Some(hold) = goals.hold.take() {
            self.settle_goal_hold(token, hold, TerminalStatus::Completed);
        }
    }

    /// Takes the turn Codex started for the held goal as the run's next turn. False when no
    /// run is held.
    pub(super) fn adopt_goal_turn(
        &mut self,
        token: u64,
        turn_id: &str,
        started_at: vanish_contracts::DateTimeUtc,
    ) -> bool {
        let Some(session) = self.sessions.get_mut(&token) else {
            return false;
        };
        let Some(hold) = session.turns.goals.hold.take() else {
            return false;
        };
        let mut input = (*hold.input).clone();
        input.provider_turn_ordinal = hold.completed.ordinal + 1;
        session.turns.pending = Some(PendingRoot {
            input: Arc::new(input),
            has_prompt: false,
            start_sent: true,
        });
        let thread_id = hold.terminal.scope.thread_id.clone();
        self.emit(
            token,
            Update::ProviderTurnUpdated {
                driver: hold.terminal.scope.driver.clone(),
                thread_id: Some(thread_id),
                provider_turn: Box::new(hold.completed),
                retained_runtime_request_ids: None,
            },
        );
        self.register_root_turn(token, turn_id, started_at, true);
        if let Some(turn) = self.turns.get_mut(turn_id) {
            turn.run_turns = hold.run_turns;
            turn.attempts.late_interrupt = hold.attempts.late_interrupt;
            turn.output_after_late_interrupt = hold.output_after_late_interrupt;
        }
        true
    }

    /// Stops a goal turn that started without a run, so that it cannot work unowned.
    pub(super) fn stop_orphan_goal_turn(&mut self, token: u64, turn_id: &str) -> bool {
        let Some(session) = self.sessions.get_mut(&token) else {
            return false;
        };
        let goals = &session.turns.goals;
        if !goals.is_active() && !goals.is_stopping() {
            return false;
        }
        // After a restart the cut-off run's turn continues the goal; only a Stop pauses it.
        let keeps_goal = goals.restart_load.is_some() && !goals.is_stopping();
        let native_id = session.native_id.clone();
        if let Some(earlier) = session.turns.orphan.take() {
            for waiter in earlier.waiters {
                let _ = waiter.send(());
            }
        }
        session.turns.orphan = Some(Orphan {
            turn_id: turn_id.to_owned(),
            waiters: Vec::new(),
            interrupt_on_start: false,
        });
        tracing::warn!(thread = %native_id, turn = turn_id, "a Codex goal turn without a run");
        if keeps_goal {
            self.interrupt_orphan(&native_id, turn_id);
            return true;
        }
        let codex = self.codex.clone();
        let turn_id = turn_id.to_owned();
        self.spawn(async move {
            let params = json!({ "threadId": native_id, "status": "paused" });
            if let Err(error) = codex.request("thread/goal/set", params).await {
                tracing::warn!(%error, "pausing the Codex goal failed");
            }
            Box::new(move |state: &mut State| state.interrupt_orphan(&native_id, &turn_id)) as Job
        });
        true
    }

    /// The next goal turn's deadline passed.
    pub(super) fn goal_timers(&mut self, now: Instant) {
        let due: Vec<u64> = self
            .sessions
            .iter()
            .filter(|(_, session)| session.goal_deadline().is_some_and(|at| at <= now))
            .map(|(token, _)| *token)
            .collect();
        for token in due {
            self.pause_held_goal(token, false);
        }
    }
}
