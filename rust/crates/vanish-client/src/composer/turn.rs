//! The turn of a chat: whether the agent works, whether a message can reach it, and whether work
//! that was cut off can go on.

use vanish_contracts::{
    OrchestrationV2ProviderFailureClass as FailureClass,
    OrchestrationV2ProviderSessionStatus as SessionStatus, OrchestrationV2RunModes as RunModes,
    OrchestrationV2RunStatus as RunStatus, OrchestrationV2RuntimeRequestStatus as RequestStatus,
    OrchestrationV2TurnItemRunInterruptRequest as InterruptItem,
    OrchestrationV2TurnItemStatus as ItemStatus,
};

use super::queue;
use crate::chat::{ChatData, ProviderSession, Run, TurnItem, TurnItemExt};
use crate::{ChatSnapshot, Id};

/// After this long a stop can be asked for again.
const STOP_WAIT_MILLIS: i64 = 10_000;
/// The server's mark on a run whose folder is gone; the agent never saw its message.
const WORKSPACE_MISSING: &str = "vanish_workspace_missing";

/// How far the agent is with its turn.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TurnPhase {
    #[default]
    Idle,
    Starting,
    Running,
    Stopping,
}

/// The turn in progress, or what is left of the last one.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Turn {
    pub phase: TurnPhase,
    pub run: Option<Id>,
    /// A message can reach the running turn.
    pub can_steer: bool,
    /// Stop did not work for a while.
    pub stop_timed_out: bool,
    /// The last turn was cut off, or the queue is held.
    pub can_resume: bool,
}

/// The user's press on Stop, known before the server's answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StopPress {
    pub run: Option<Id>,
    /// Epoch milliseconds.
    pub at: i64,
}

/// Whether what the provider expects next still fits: `run` is the last turn, and it is done.
#[must_use]
pub fn is_last_answer(data: &ChatData, run: &str) -> bool {
    let last = data.runs.values().rev().find(|run| match run.status {
        RunStatus::Queued | RunStatus::RolledBack => false,
        RunStatus::Cancelled => run.started_at.is_some(),
        _ => true,
    });
    last.is_some_and(|last| last.id.as_str() == run && last.status == RunStatus::Completed)
}

/// The last run the agent works on.
pub(crate) fn active_run(data: &ChatData) -> Option<&Run> {
    let active = |run: &&Run| {
        matches!(
            run.status,
            RunStatus::Preparing | RunStatus::Starting | RunStatus::Running | RunStatus::Waiting
        )
    };
    data.runs.values().rev().map(AsRef::as_ref).find(active)
}

/// The provider's session behind the active run, or behind the chat.
pub(crate) fn session(data: &ChatData) -> Option<&ProviderSession> {
    let named = active_run(data)
        .and_then(|run| run.provider_thread_id.as_ref())
        .or(data.thread.active_provider_thread_id.as_ref())
        .and_then(|id| data.provider_threads.get(id.as_str()));
    let attached = named.or_else(|| {
        data.provider_threads.values().find(|thread| {
            thread.app_thread_id.as_ref() == Some(&data.thread.id)
                && thread.provider_session_id.is_some()
        })
    });
    if let Some(id) = attached.and_then(|thread| thread.provider_session_id.as_ref()) {
        return data.provider_sessions.get(id.as_str()).map(AsRef::as_ref);
    }
    data.provider_sessions
        .values()
        .rev()
        .map(AsRef::as_ref)
        .find(|session| {
            !matches!(
                session.status,
                SessionStatus::Stopped | SessionStatus::Error
            )
        })
}

/// Whether the provider takes a message in the middle of a turn.
pub(crate) fn steers(session: &ProviderSession) -> bool {
    let turns = &session.capabilities.turns;
    turns.supports_active_steering
        || (turns.supports_interrupt && turns.supports_steering_by_interrupt_restart)
}

/// The stop asked for in a run, unless it was taken back.
pub(crate) fn stop_request<'a>(data: &'a ChatData, run: &str) -> Option<&'a InterruptItem> {
    data.turn_items
        .values()
        .rev()
        .find_map(|item| match &**item {
            TurnItem::RunInterruptRequest(item)
                if item.status != ItemStatus::Cancelled
                    && item.run_id.as_ref().is_some_and(|id| id.as_str() == run) =>
            {
                Some(&**item)
            }
            _ => None,
        })
}

/// Whether the run only summarizes the conversation: its message is a bare `/compact`.
pub(crate) fn compacts(data: &ChatData, run: &Run) -> bool {
    data.messages
        .get(run.user_message_id.as_str())
        .is_some_and(|message| {
            message.attachments.is_empty() && message.text.trim().eq_ignore_ascii_case("/compact")
        })
}

fn compaction_runs(data: &ChatData, run: &Run) -> bool {
    data.turn_items.values().rev().any(|item| {
        matches!(&**item, TurnItem::Compaction(_))
            && item.run_id() == Some(run.id.as_str())
            && matches!(
                item.status(),
                ItemStatus::Pending | ItemStatus::Running | ItemStatus::Waiting
            )
    })
}

fn can_steer(data: &ChatData, run: &Run) -> bool {
    let session = session(data);
    // Before the session is there, the server keeps the message for the turn.
    if session.is_some_and(|session| !steers(session))
        || stop_request(data, run.id.as_str()).is_some()
    {
        return false;
    }
    let during =
        session.and_then(|session| session.capabilities.turns.active_steering_during_compaction);
    !compacts(data, run) && (during == Some(true) || !compaction_runs(data, run))
}

/// The run that ended last. One that waits, or was taken back before it began, is not meant.
pub(crate) fn latest_executed(data: &ChatData) -> Option<&Run> {
    data.runs
        .values()
        .map(AsRef::as_ref)
        .filter(|run| {
            run.status != RunStatus::Queued
                && (run.status != RunStatus::Cancelled || run.started_at.is_some())
        })
        .max_by_key(|run| {
            let ended = run.completed_at.map_or(i64::MAX, |at| at.epoch_millis());
            (ended, run.ordinal)
        })
}

/// The cut off run that a resume goes on with.
pub(crate) fn resumable_run(data: &ChatData) -> Option<Id> {
    let run = latest_executed(data)?;
    let resumable = match run.status {
        RunStatus::Interrupted => true,
        RunStatus::Failed => {
            run.import_destination.is_some()
                || root_failure(data, run).is_some_and(|failure| {
                    failure.class == FailureClass::UsageLimit
                        || failure.code.as_deref() == Some(WORKSPACE_MISSING)
                })
        }
        _ => false,
    };
    if !resumable {
        return None;
    }
    let of_run = run
        .provider_thread_id
        .as_ref()
        .and_then(|id| data.provider_threads.get(id.as_str()))
        .and_then(|thread| thread.provider_session_id.as_ref())
        .and_then(|id| data.provider_sessions.get(id.as_str()));
    let session = of_run.or_else(|| {
        let mut sessions = data.provider_sessions.values().rev();
        sessions.find(|session| session.provider_instance_id == run.provider_instance_id)
    });
    // Without native resume only a message that the agent never got can be sent again.
    let resumes = session
        .is_none_or(|session| session.capabilities.turns.supports_native_resume != Some(false));
    let delivered = data
        .attempts
        .values()
        .any(|attempt| attempt.run_id == run.id && attempt.provider_turn_id.is_some());
    (resumes || !delivered).then(|| run.id.as_str().into())
}

/// The error that ended a run itself, not one of a part of it.
pub(crate) fn root_failure<'a>(
    data: &'a ChatData,
    run: &Run,
) -> Option<&'a vanish_contracts::OrchestrationV2ProviderFailure> {
    let root = run.root_node_id.as_ref()?;
    data.turn_items
        .values()
        .filter_map(|item| match &**item {
            TurnItem::Error(error)
                if error.status == ItemStatus::Failed
                    && error.run_id.as_ref() == Some(&run.id)
                    && error.node_id.as_ref() == Some(root) =>
            {
                Some(&**error)
            }
            _ => None,
        })
        .max_by_key(|error| (error.updated_at.epoch_millis(), error.ordinal))
        .map(|error| &error.failure)
}

/// How the turn stands at `now` for a message with `modes`, and when it reads differently although
/// nothing happened.
#[must_use]
pub fn turn(
    snapshot: &ChatSnapshot,
    modes: Option<RunModes>,
    press: Option<&StopPress>,
    now: i64,
) -> (Turn, Option<i64>) {
    let Some(data) = snapshot.data.as_deref() else {
        return (Turn::default(), None);
    };
    let Some(run) = active_run(data) else {
        // A message on its way starts a turn as soon as the server has it.
        let phase = if snapshot.pending.is_empty() {
            TurnPhase::Idle
        } else {
            TurnPhase::Starting
        };
        let pending = data
            .runtime_requests
            .values()
            .any(|request| request.status == RequestStatus::Pending);
        let can_resume = phase == TurnPhase::Idle
            && if resumable_run(data).is_some() {
                !pending
            } else {
                queue::held(data)
            };
        let turn = Turn {
            phase,
            can_resume,
            ..Turn::default()
        };
        return (turn, None);
    };
    let id: Id = run.id.as_str().into();
    let request = stop_request(data, &id);
    let pressed = press
        .filter(|press| press.run.as_ref().is_none_or(|run| *run == id))
        .map(|press| press.at);
    let asked = pressed
        .or_else(|| request.map(|item| item.started_at.unwrap_or(item.updated_at).epoch_millis()));
    let ends = asked.map(|asked| asked.saturating_add(STOP_WAIT_MILLIS));
    let unresponsive = request.is_some_and(|item| item.unresponsive_at.is_some());
    let stop_timed_out = unresponsive || ends.is_some_and(|ends| ends <= now);
    let phase = if asked.is_some() {
        TurnPhase::Stopping
    } else if matches!(run.status, RunStatus::Preparing | RunStatus::Starting) {
        TurnPhase::Starting
    } else {
        TurnPhase::Running
    };
    let turn = Turn {
        phase,
        can_steer: pressed.is_none()
            && can_steer(data, run)
            && modes.is_none_or(|modes| queue::suits(data, run, modes)),
        run: Some(id),
        stop_timed_out,
        can_resume: false,
    };
    (turn, ends.filter(|_| !stop_timed_out))
}
