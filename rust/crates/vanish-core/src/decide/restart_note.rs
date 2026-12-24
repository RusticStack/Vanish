//! Which runs a restart may continue from, and which lost work its note reports (the pure parts
//! of `RestartBackgroundNote.ts`). Package C.

use vanish_contracts::{
    DateTimeUtc, OrchestrationV2AppThread, OrchestrationV2AppThreadSettledOverride as Settled,
    OrchestrationV2ProviderTurn, OrchestrationV2ProviderTurnStatus as TurnStatus,
    OrchestrationV2RestartCancelledBackgroundWork as Work,
    OrchestrationV2RestartCancelledBackgroundWorkKind as WorkKind, OrchestrationV2Run,
    OrchestrationV2RunStatus as RunStatus, OrchestrationV2RuntimeRequest,
    OrchestrationV2RuntimeRequestResponseCapability as Capability,
    OrchestrationV2RuntimeRequestStatus as RequestStatus,
    OrchestrationV2SecretRequestStatus as SecretStatus, OrchestrationV2TurnItem,
};

use super::thread_state;

/// Work whose result the agent was waiting for.
#[must_use]
pub fn is_awaited(work: &Work) -> bool {
    work.awaited.is_some() || !matches!(work.kind, WorkKind::Shell | WorkKind::Monitor)
}

/// A run the restart cut background work from. Failed and interrupted turns never continue.
#[must_use]
pub fn is_note_source(run: &OrchestrationV2Run, turns: &[OrchestrationV2ProviderTurn]) -> bool {
    matches!(
        run.status,
        RunStatus::Completed | RunStatus::Waiting | RunStatus::Cancelled
    ) && run
        .restart_cancelled_background_work
        .as_ref()
        .is_some_and(|work| !work.is_empty())
        && !turns.iter().any(|turn| {
            turn.run_attempt_id == run.active_attempt_id && turn.status == TurnStatus::Cancelled
        })
}

#[must_use]
pub fn is_continuation_source(
    run: &OrchestrationV2Run,
    turns: &[OrchestrationV2ProviderTurn],
) -> bool {
    if is_note_source(run, turns) {
        run.restart_cancelled_background_work
            .iter()
            .flatten()
            .any(is_awaited)
    } else {
        run.status == RunStatus::Cancelled
    }
}

/// The provider never accepted this continuation's prompt, so starting it again repeats nothing.
#[must_use]
pub fn continuation_failed_before_prompt(
    run: &OrchestrationV2Run,
    turns: &[OrchestrationV2ProviderTurn],
) -> bool {
    run.status == RunStatus::Failed
        && run.restart_continuation_of_run_id.is_some()
        && !turns.iter().any(|turn| {
            turn.run_attempt_id == run.active_attempt_id && turn.prompt_dropped.is_none()
        })
}

/// Why a continuation of `source` must not be sent. `settled`: its turn may have ended.
#[must_use]
pub fn continuation_block_reason(
    thread: &OrchestrationV2AppThread,
    requests: &[OrchestrationV2RuntimeRequest],
    turns: &[OrchestrationV2ProviderTurn],
    items: &[OrchestrationV2TurnItem],
    source: &OrchestrationV2Run,
    now: DateTimeUtc,
    settled: bool,
) -> Option<&'static str> {
    if thread.archived_at.is_some() {
        return Some("archived");
    }
    if thread.deleted_at.is_some() {
        return Some("deleted");
    }
    if thread.settled_override == Some(Settled::Settled) {
        return Some("settled");
    }
    if thread
        .snoozed_until
        .flatten()
        .is_some_and(|until| until > now)
    {
        return Some("snoozed");
    }
    let turn =
        thread_state::latest_provider_turn_for_attempt(turns, source.active_attempt_id.as_ref());
    if !settled
        && turn.is_some_and(|turn| {
            turn.prompt_dropped.is_none()
                && matches!(
                    turn.status,
                    TurnStatus::Completed | TurnStatus::Failed | TurnStatus::Interrupted
                )
        })
    {
        return Some("provider-turn-ended");
    }
    let waiting = requests.iter().any(|request| {
        let not_resumable = matches!(request.response_capability, Capability::NotResumable(_));
        !matches!(request.kind.as_str(), "dynamic_tool_call" | "auth_refresh")
            && !matches!(request.response_capability, Capability::Message(_))
            && (request.status == RequestStatus::Pending
                || (matches!(
                    request.status,
                    RequestStatus::Expired | RequestStatus::Cancelled
                ) && not_resumable
                    && turn
                        .is_some_and(|turn| Some(&turn.id) == request.provider_turn_id.as_ref())))
    });
    if waiting {
        return Some("runtime-request");
    }
    let secret = items.iter().any(|item| {
        let OrchestrationV2TurnItem::SecretRequest(item) = item else {
            return false;
        };
        item.run_id.as_ref() == Some(&source.id)
            && (item.secret_status == SecretStatus::Pending
                || (item.secret_status == SecretStatus::Cancelled
                    && item.completed_at.is_some()
                    && item.completed_at == source.completed_at))
    });
    secret.then_some("secret-request")
}
