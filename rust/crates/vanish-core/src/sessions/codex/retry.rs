//! Retries: the ones Codex reports while a turn runs, and the continuation of a turn that
//! failed for a reason that passes (capacity, a late interrupt).

use std::sync::{Arc, LazyLock};
use std::time::Duration;

use regex::Regex;
use serde_json::Value;
use tokio::sync::oneshot;
use tokio::time::Instant;
use vanish_contracts::{
    DateTimeUtc, OrchestrationV2ProviderFailure, OrchestrationV2ProviderFailureClass as Class,
    OrchestrationV2ProviderRetry, OrchestrationV2ProviderTurnStatus as TurnStatus,
    OrchestrationV2TurnItemStatus as Status, TurnItemId,
};

use super::errors;
use super::items::str_of;
use super::state::{Job, State};
use super::turns::{Finish, Orphan, Turn};
use crate::ids;
use crate::model::{TurnInput, Update};
use crate::sessions::bridge::{ErrorItem, TurnScope};

const CAPACITY_MAX_RETRIES: u32 = 5;
const LATE_INTERRUPT_MAX_RETRIES: u32 = 2;
/// How long a turn may keep retrying before it fails.
const RETRY_BUDGET_MILLIS: i64 = 10 * 60 * 1000;

#[allow(clippy::expect_used, reason = "a constant pattern")]
static QUOTA_MESSAGE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\byou['’]ve hit your usage limit\b").expect("constant pattern")
});

/// How many continuations of each kind a run has had.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Attempts {
    pub capacity: u32,
    pub late_interrupt: u32,
}

/// The failure an `error` notification reported for good.
#[derive(Debug, Clone)]
pub(super) struct NativeFailure {
    pub message: String,
    pub code: Option<String>,
    pub info: Option<Value>,
    pub failure: OrchestrationV2ProviderFailure,
    /// A stalled 429 says nothing by itself; the account's limits decide.
    pub needs_quota_check: bool,
}

/// A retry under way, shown as one row.
#[derive(Debug, Clone)]
pub(super) struct Retry {
    /// The turn that failed, when the row moved to a continuation.
    pub scope: Option<TurnScope>,
    pub native_message: String,
    pub native_code: Option<String>,
    pub native_details: Option<String>,
    pub info: Option<Value>,
    pub failure: OrchestrationV2ProviderFailure,
    pub retry: OrchestrationV2ProviderRetry,
    pub started_at: DateTimeUtc,
    pub ordinal: u64,
    pub id: Option<TurnItemId>,
}

impl Retry {
    pub(super) fn row(&self, current: &TurnScope, status: Status, at: DateTimeUtc) -> Update {
        let scope = self.scope.as_ref().unwrap_or(current);
        scope.item_update(scope.error_item(
            ErrorItem {
                id: self.id.clone(),
                ordinal: self.ordinal,
                failure: self.failure.clone(),
                retry: Some(self.retry.clone()),
                status,
                started_at: self.started_at,
            },
            at,
        ))
    }

    pub(super) fn remaining(&self, now: DateTimeUtc) -> Duration {
        let millis = self.started_at.epoch_millis() + RETRY_BUDGET_MILLIS - now.epoch_millis();
        Duration::from_millis(u64::try_from(millis).unwrap_or(0))
    }
}

/// The failed turn the next native turn of the thread goes on from.
pub(super) struct Continuation {
    pub turn_id: String,
    pub run_turns: Vec<String>,
    pub attempts: Attempts,
    pub output_after_late_interrupt: bool,
    pub prompt_recorded: bool,
    pub retry: Retry,
    pub input: Arc<TurnInput>,
    /// Stop asked for the run to end instead.
    pub stopped: bool,
    /// Gives up the next turn's preparation when Stop comes before it was sent.
    pub cancel: Option<oneshot::Sender<()>>,
    /// A Stop that timed out: interrupt the next turn as soon as it exists.
    pub interrupt_next: bool,
    /// Calls that wait for the next turn; dropped with the continuation.
    pub waiters: Vec<oneshot::Sender<()>>,
}

impl Continuation {
    pub(super) fn apply(self, turn: &mut Turn, now: DateTimeUtc) {
        turn.attempts = self.attempts;
        if self.retry.native_code.as_deref() == Some("serverOverloaded") {
            if self.prompt_recorded {
                turn.prompt_pending = false;
            }
            turn.output_after_late_interrupt = self.output_after_late_interrupt;
        }
        turn.run_turns = self.run_turns;
        turn.run_turns.push(self.turn_id);
        turn.watchdog = Some(Instant::now() + self.retry.remaining(now));
        turn.retry = Some(self.retry);
    }
}

pub(super) struct TerminalFailure {
    pub failure: OrchestrationV2ProviderFailure,
    pub http_status: Option<u16>,
}

/// The failure of a failed turn: what the notifications said, checked against what the
/// completion says.
pub(super) fn terminal_failure(
    turn: &Turn,
    finish: &Finish,
    retry: Option<&Retry>,
) -> TerminalFailure {
    let previous = turn
        .failure
        .as_ref()
        .map(|f| {
            (
                f.message.as_str(),
                f.code.as_deref(),
                f.info.as_ref(),
                &f.failure,
            )
        })
        .or_else(|| {
            retry.map(|r| {
                (
                    r.native_message.as_str(),
                    r.native_code.as_deref(),
                    r.info.as_ref(),
                    &r.failure,
                )
            })
        });
    let message = finish.failure_message.as_deref();
    let info = finish.failure_info.as_ref();
    let code = info.and_then(errors::code_of);
    let class = errors::class_of(info, code);
    // Retry exhaustion without a status cannot replace the notification's evidence.
    let completion_has_class = code.is_some() && !errors::needs_more_evidence(info, code);
    let reused = previous.filter(|(native_message, native_code, _, failure)| {
        message.is_none_or(|message| message == *native_message)
            && (code.is_none() || code == *native_code)
            && (!completion_has_class || failure.class == class)
    });
    let mut failure = match reused {
        Some((_, _, _, failure)) => failure.clone(),
        None => errors::turn_failure(
            message,
            code,
            class,
            None,
            &message.map(Value::from).unwrap_or_default(),
        ),
    };
    let notification = turn.failure.as_ref();
    // Codex 0.164 reports an exhausted stream error as `other` with the same details.
    if errors::needs_more_evidence(info, failure.code.as_deref())
        && failure.class == Class::ProviderError
        && notification.is_none_or(|n| {
            n.failure.class == Class::TransportError
                || errors::needs_more_evidence(n.info.as_ref(), n.code.as_deref())
        })
    {
        let from_retry = retry.is_some_and(|retry| {
            message.is_some()
                && message == retry.native_details.as_deref()
                && errors::class_of(retry.info.as_ref(), retry.native_code.as_deref())
                    == Class::TransportError
        });
        let from_notification = notification.is_some_and(|n| {
            n.failure.class == Class::TransportError && message == Some(n.message.as_str())
        });
        if from_retry || from_notification {
            failure.class = Class::TransportError;
        }
    }
    let matches = previous.filter(|(native_message, _, _, previous)| {
        failure == **previous
            || (!completion_has_class
                && (message == Some(*native_message) || message == Some(previous.message.as_str())))
    });
    let http_status = info
        .and_then(vanish_codex::http_status)
        .or_else(|| matches.and_then(|(_, _, info, _)| info.and_then(vanish_codex::http_status)));
    TerminalFailure {
        failure,
        http_status,
    }
}

fn late_interrupt(message: &str) -> bool {
    serde_json::from_str::<Value>(message).is_ok_and(|value| {
        value["type"] == "error"
            && value["status"] == 400
            && value["error"]["type"] == "invalid_request_error"
            && value["error"]["message"] == "no active upstream websocket for response.interrupt"
    })
}

fn jitter_millis() -> u64 {
    let mut bytes = [0_u8; 2];
    match getrandom::fill(&mut bytes) {
        Ok(()) => u64::from(u16::from_le_bytes(bytes)) % 1000,
        Err(_) => 0,
    }
}

impl State {
    /// The `error` notification: a failure for good, or a retry Codex is doing.
    pub(super) fn error_notification(&mut self, params: &Value) {
        let Some(turn_id) = str_of(params, "turnId") else {
            return;
        };
        let now = self.now();
        let Some(turn) = self.turns.get_mut(turn_id).filter(|turn| turn.is_active()) else {
            return;
        };
        let error = &params["error"];
        let info = error.get("codexErrorInfo").filter(|info| !info.is_null());
        let code = info.and_then(errors::code_of);
        let message = str_of(error, "message").unwrap_or_default();
        let details = str_of(error, "additionalDetails")
            .map(str::trim)
            .filter(|details| !details.is_empty());
        let shown = details.unwrap_or(message);
        if params.get("willRetry") != Some(&Value::Bool(true)) {
            turn.failure = Some(NativeFailure {
                message: message.to_owned(),
                code: code.map(str::to_owned),
                info: info.cloned(),
                failure: errors::turn_failure(
                    Some(shown),
                    code,
                    errors::class_of(info, code),
                    None,
                    error,
                ),
                needs_quota_check: false,
            });
            return;
        }
        let previous = turn.retry.take();
        let progress = vanish_codex::retry_progress(message);
        let retry = OrchestrationV2ProviderRetry {
            attempt: progress.map_or_else(
                || previous.as_ref().map_or(0, |p| p.retry.attempt) + 1,
                |(attempt, _)| u64::from(attempt),
            ),
            // Codex drops the count once it waits for the network, which has no limit.
            max_attempts: progress.map(|(_, max)| u64::from(max)),
            retry_delay_ms: None,
        };
        let usage_limit = info.is_some_and(vanish_codex::usage_limit)
            || matches!(code, Some("usageLimitExceeded" | "rateLimitExceeded"));
        let class = if usage_limit {
            Class::UsageLimit
        } else if code
            .is_some_and(|code| code.starts_with("http") || code.starts_with("responseStream"))
        {
            Class::TransportError
        } else {
            Class::ProviderError
        };
        let failure = errors::turn_failure(Some(shown), code, class, Some(true), error);
        let ordinal = match &previous {
            Some(previous) => previous.ordinal,
            None => {
                let key = turn.failure_key();
                turn.positions.get(&key, now).ordinal
            }
        };
        let state = Retry {
            id: previous.as_ref().map_or_else(
                || {
                    turn.recovered.map(|_| {
                        ids::turn_item_from_provider_item(&turn.scope.driver, &turn.failure_key())
                    })
                },
                |previous| previous.id.clone(),
            ),
            scope: previous
                .as_ref()
                .and_then(|previous| previous.scope.clone()),
            native_message: message.to_owned(),
            native_code: code.map(str::to_owned),
            native_details: Some(
                details
                    .and_then(|_| str_of(error, "additionalDetails"))
                    .unwrap_or(message)
                    .to_owned(),
            ),
            info: info.cloned(),
            failure,
            retry,
            started_at: previous
                .as_ref()
                .map_or(now, |previous| previous.started_at),
            ordinal,
        };
        turn.watchdog = Some(Instant::now() + state.remaining(now));
        let mut update = state.row(&turn.scope, Status::Running, now);
        if info.and_then(vanish_codex::http_status) == Some(429)
            && let Update::TurnItemUpdated { rate_limited, .. } = &mut update
        {
            *rate_limited = Some(true);
        }
        turn.retry = Some(state);
        let session = turn.session;
        self.emit(session, update);
    }

    /// Model output shows that a retry worked.
    pub(super) fn complete_retry(&mut self, turn_id: &str) {
        let now = self.now();
        let Some(turn) = self.turns.get_mut(turn_id) else {
            return;
        };
        if turn.attempts.late_interrupt > 0 {
            turn.output_after_late_interrupt = true;
        }
        // While the continuation waits to start, the failed turn says nothing more.
        if turn.backoff.is_some() {
            return;
        }
        let Some(retry) = turn.retry.take() else {
            return;
        };
        turn.watchdog = None;
        turn.recovered = Some(turn.recovered.map_or(1, |recovered| recovered + 1));
        let update = retry.row(&turn.scope, Status::Completed, now);
        let session = turn.session;
        self.emit(session, update);
    }

    /// Codex kept retrying past the budget: the turn fails and Codex is told to stop it.
    pub(super) fn stalled_retry(&mut self, turn_id: &str) {
        let now = self.now();
        let Some(turn) = self.turns.get_mut(turn_id).filter(|turn| turn.is_active()) else {
            return;
        };
        turn.watchdog = None;
        if turn.interrupting {
            return;
        }
        let Some(retry) = &turn.retry else {
            return;
        };
        let generic_429 = retry.failure.class == Class::TransportError
            && retry.failure.code == retry.native_code
            && retry.info.as_ref().and_then(vanish_codex::http_status) == Some(429);
        let quota = generic_429 && QUOTA_MESSAGE.is_match(&retry.failure.message);
        let mut failure = retry.failure.clone();
        failure.retryable = Some(false);
        if quota {
            failure.class = Class::UsageLimit;
        }
        turn.failure.get_or_insert(NativeFailure {
            message: retry.native_message.clone(),
            code: retry.native_code.clone(),
            info: retry.info.clone(),
            failure,
            needs_quota_check: generic_429 && !quota,
        });
        let token = turn.session;
        let started = turn.started;
        let native_thread_id = turn.native_thread_id.clone();
        if let Some(session) = self.sessions.get_mut(&token) {
            // The next prompt waits for `turn/completed`, even when Codex can stop now.
            session.turns.orphan = Some(Orphan {
                turn_id: turn_id.to_owned(),
                waiters: Vec::new(),
                interrupt_on_start: !started,
            });
        }
        self.finalize_turn(turn_id, Finish::new(TurnStatus::Failed, now));
        if started {
            self.interrupt_orphan(&native_thread_id, turn_id);
        }
    }

    /// Asks Codex to stop a turn no run owns. A failure is only logged.
    pub(super) fn interrupt_orphan(&mut self, native_thread_id: &str, turn_id: &str) {
        let codex = self.codex.clone();
        let (thread_id, turn_id) = (native_thread_id.to_owned(), turn_id.to_owned());
        self.spawn(async move {
            let params = serde_json::json!({ "threadId": thread_id, "turnId": turn_id });
            match tokio::time::timeout(
                Duration::from_secs(10),
                codex.request("turn/interrupt", params),
            )
            .await
            {
                Ok(Ok(_)) => {}
                Ok(Err(error)) => tracing::warn!(%error, "stopping a Codex turn failed"),
                Err(_) => tracing::warn!("stopping a Codex turn timed out"),
            }
            Box::new(|_: &mut State| {}) as Job
        });
    }

    /// Whether a failed turn of the run's own is to be continued after a wait. If so the
    /// wait has started and the turn stays open.
    pub(super) fn retry_failed_turn(&mut self, turn_id: &str, finish: &Finish) -> bool {
        let now = self.now();
        let stops = self
            .turns
            .get(turn_id)
            .and_then(|turn| self.sessions.get(&turn.session))
            .is_some_and(|session| session.turns.goals.is_stopping());
        let Some(turn) = self.turns.get_mut(turn_id).filter(|turn| turn.is_active()) else {
            return false;
        };
        let code = match &finish.failure_info {
            Some(info) => errors::code_of(info).map(str::to_owned),
            None => turn.failure.as_ref().and_then(|f| f.code.clone()),
        };
        let compacting = turn.input.message.attachments.is_empty()
            && turn
                .input
                .message
                .text
                .trim()
                .eq_ignore_ascii_case("/compact");
        if finish.status != TurnStatus::Failed || turn.subagent.is_some() || compacting {
            return false;
        }
        let message = finish
            .failure_message
            .clone()
            .or_else(|| turn.failure.as_ref().map(|f| f.message.clone()));
        // Empty continuations have no prompt to confirm: only the first retry can rely on a
        // recorded prompt alone.
        let late = code.as_deref() == Some("other")
            && !turn.prompt_pending
            && (turn.output_after_late_interrupt || turn.attempts.late_interrupt == 0)
            && message.as_deref().is_some_and(late_interrupt);
        if code.as_deref() != Some("serverOverloaded") && !late {
            return false;
        }
        if turn.backoff.is_some() {
            return true;
        }
        let (attempt, max) = if late {
            (turn.attempts.late_interrupt + 1, LATE_INTERRUPT_MAX_RETRIES)
        } else {
            (turn.attempts.capacity + 1, CAPACITY_MAX_RETRIES)
        };
        let base = 2000_u64
            .saturating_mul(1 << attempt.saturating_sub(1).min(8))
            .min(30_000);
        let delegated = !late
            && turn.input.message.origin.created_by
                == vanish_contracts::OrchestrationV2Actor::Agent
            && super::records::is_delegated(&turn.app_thread);
        let delay = if delegated {
            (base + jitter_millis()).min(30_000)
        } else {
            base
        };
        let previous = turn.retry.as_ref();
        if attempt > max
            || previous.is_some_and(|p| p.remaining(now) <= Duration::from_millis(delay))
            || turn.interrupting
            || stops
        {
            return false;
        }
        if late {
            turn.attempts.late_interrupt = attempt;
        } else {
            turn.attempts.capacity = attempt;
        }
        let previous = turn.retry.take();
        let ordinal = match &previous {
            Some(previous) => previous.ordinal,
            None => {
                let key = turn.failure_key();
                turn.positions.get(&key, now).ordinal
            }
        };
        let state = Retry {
            scope: previous
                .as_ref()
                .and_then(|p| p.scope.clone())
                .or_else(|| previous.is_some().then(|| turn.scope.clone())),
            native_message: message
                .clone()
                .unwrap_or_else(|| "Selected model is at capacity.".to_owned()),
            native_code: code.clone(),
            native_details: None,
            info: None,
            failure: crate::sessions::bridge::provider_failure(&crate::sessions::bridge::Failure {
                class: Some(Class::ProviderError),
                message: turn
                    .failure
                    .as_ref()
                    .map(|f| f.failure.message.as_str())
                    .or(finish.failure_message.as_deref()),
                code: code.as_deref(),
                retryable: Some(true),
                reset_at: None,
            }),
            retry: OrchestrationV2ProviderRetry {
                attempt: u64::from(attempt),
                max_attempts: Some(u64::from(max)),
                retry_delay_ms: Some(delay),
            },
            started_at: previous.as_ref().map_or(now, |p| p.started_at),
            ordinal,
            id: previous.as_ref().map_or_else(
                || {
                    turn.recovered.map(|_| {
                        ids::turn_item_from_provider_item(&turn.scope.driver, &turn.failure_key())
                    })
                },
                |p| p.id.clone(),
            ),
        };
        let update = state.row(&turn.scope, Status::Running, now);
        turn.retry = Some(state);
        turn.watchdog = None;
        turn.backoff = Some(Instant::now() + Duration::from_millis(delay));
        turn.failed_at = Some(finish.completed_at);
        let session = turn.session;
        self.emit(session, update);
        true
    }

    /// The wait is over: ends the failed turn and starts an empty one that goes on.
    pub(super) fn continue_run(&mut self, turn_id: &str) {
        let now = self.now();
        let Some(turn) = self.turns.get_mut(turn_id).filter(|turn| turn.is_active()) else {
            return;
        };
        turn.backoff = None;
        let token = turn.session;
        let Some(retry) = turn.retry.clone() else {
            return;
        };
        let Some(session) = self.sessions.get_mut(&token) else {
            return;
        };
        if turn.interrupting || session.turns.goals.is_stopping() {
            return;
        }
        // A speed changed during the failed attempt outlives the retry.
        let mut input = (*turn.input).clone();
        input.provider_turn_ordinal = turn.ordinal + 1;
        if let Some(tier) = &turn.service_tier {
            super::records::set_service_tier(&mut input.model_selection, tier);
        }
        let input = Arc::new(input);
        let mut retry = retry;
        retry.scope.get_or_insert_with(|| turn.scope.clone());
        session.turns.continuation = Some(Continuation {
            turn_id: turn.native_id.clone(),
            run_turns: turn.run_turns.clone(),
            attempts: turn.attempts,
            output_after_late_interrupt: turn.output_after_late_interrupt,
            prompt_recorded: !turn.prompt_pending,
            retry: retry.clone(),
            input: Arc::clone(&input),
            stopped: false,
            cancel: None,
            interrupt_next: false,
            waiters: Vec::new(),
        });
        let mut finish = Finish::new(TurnStatus::Failed, turn.failed_at.unwrap_or(now));
        finish.continue_run = true;
        self.finalize_turn(turn_id, finish);
        self.start_continuation(token, turn_id.to_owned(), input, retry);
    }

    /// The continuation could not start: the run ends with the failed turn.
    /// Ends a retry that has no native turn yet.
    pub(super) fn drop_continuation(&mut self, token: u64, cause: &str) {
        let Some(continuation) = self
            .sessions
            .get_mut(&token)
            .and_then(|session| session.turns.continuation.as_mut())
        else {
            return;
        };
        continuation.stopped = true;
        if let Some(cancel) = continuation.cancel.take() {
            // Nobody listens once the preparation ended by itself.
            let _ = cancel.send(());
        }
        let (turn_id, retry) = (continuation.turn_id.clone(), continuation.retry.clone());
        self.continuation_failed(token, &turn_id, &retry, cause);
    }

    /// Stop gave up waiting for a retry that was sent: its turn is interrupted once it exists.
    pub(super) fn stop_next_turn(&mut self, token: u64) {
        if let Some(continuation) = self
            .sessions
            .get_mut(&token)
            .and_then(|session| session.turns.continuation.as_mut())
        {
            continuation.interrupt_next = true;
        }
    }

    pub(super) fn continuation_failed(
        &mut self,
        token: u64,
        turn_id: &str,
        retry: &Retry,
        error: &str,
    ) {
        let now = self.now();
        let Some(session) = self.sessions.get_mut(&token) else {
            return;
        };
        let ours = session
            .turns
            .continuation
            .as_ref()
            .is_some_and(|continuation| continuation.turn_id == turn_id);
        // It registered already, or a newer run took its place.
        if !ours {
            return;
        }
        let stopped = session
            .turns
            .continuation
            .take()
            .is_some_and(|continuation| continuation.stopped);
        session.turns.pending = None;
        let status = if stopped {
            TurnStatus::Interrupted
        } else {
            tracing::warn!(error, "the Codex turn retry did not start");
            TurnStatus::Failed
        };
        let Some(mut turn) = self.turns.remove(turn_id) else {
            return;
        };
        let item_status = super::turns::item_status(status);
        let row = retry.row(&turn.scope, item_status, now);
        self.emit(token, row);
        let mut finish = Finish::new(status, now);
        finish.failure_message = Some(retry.native_message.clone());
        let terminal = self.make_terminal(&mut turn, &finish, Some(retry));
        if self.subagents.is_parent(turn_id) {
            self.turns.insert(turn_id.to_owned(), turn);
        }
        self.emit_root_terminal(token, terminal);
    }
}
