//! When an idle Claude thread should compact (`IdleCompaction.ts`). Package C; the service that
//! sends the `/compact` asks here too.

use vanish_contracts::{
    DateTimeUtc, OrchestrationV2AppThread, OrchestrationV2AppThreadSettledOverride as Settled,
    OrchestrationV2ContextTransferStatus as TransferStatus,
    OrchestrationV2ContextTransferType as TransferType, OrchestrationV2PendingBackgroundTask,
    OrchestrationV2ProviderTurn,
    OrchestrationV2ProviderTurnTokenUsage as TokenUsage, OrchestrationV2RunStatus as RunStatus,
    OrchestrationV2RuntimeRequest, OrchestrationV2RuntimeRequestStatus as RequestStatus,
    OrchestrationV2SubagentOrigin, OrchestrationV2TurnItem, OrchestrationV2TurnItemStatus, RunId,
};

use super::{View, thread_state};
use crate::model::Error;

/// Below this a cold re-read is cheap, so compacting mostly loses context for little saving.
const MIN_CONTEXT_TOKENS: u64 = 200_000;
/// Start this long before the cache expires, while it is still warm.
const LEAD_MS: i64 = 2 * 60_000;

/// The time in which a compaction of `run_id`'s context still reads the prompt cache.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Window {
    pub run_id: RunId,
    pub start_ms: i64,
    pub end_ms: i64,
}

/// `None` when the thread should not compact.
pub fn window(
    view: &View<'_>,
    thread: &OrchestrationV2AppThread,
    now: DateTimeUtc,
) -> Result<Option<Window>, Error> {
    if thread.deleted_at.is_some()
        || thread.archived_at.is_some()
        || thread.settled_at.is_some()
        || thread.settled_override == Some(Settled::Settled)
        || thread.snoozed_until.flatten().is_some_and(|until| until > now)
        || !thread_state::is_listed_lineage(&thread.lineage)
    {
        return Ok(None);
    }
    let Some(run) = view
        .latest_counted_run(&thread.id)?
        .filter(|run| run.status == RunStatus::Completed && run.completed_at.is_some())
    else {
        return Ok(None);
    };
    // Never compact a compaction, so one idle spell compacts at most once.
    let Some(_) = view
        .message(&run.user_message_id)?
        .filter(|message| !message.text.trim().eq_ignore_ascii_case("/compact"))
    else {
        return Ok(None);
    };
    let pending_request = view
        .open_records::<OrchestrationV2RuntimeRequest>(&thread.id, "request")?
        .iter()
        .any(|request| request.status == RequestStatus::Pending);
    // A pending merge-back belongs to the user's next message.
    let pending_merge = view.context_transfers(&thread.id)?.iter().any(|transfer| {
        transfer.r#type == TransferType::MergeBack
            && transfer.target_thread_id == thread.id
            && transfer.status == TransferStatus::Pending
    });
    if pending_request || pending_merge || has_background_work(view, thread)? {
        return Ok(None);
    }
    let threads = view.provider_threads(&thread.id)?;
    let Some(provider_thread) = threads
        .iter()
        .find(|candidate| Some(&candidate.id) == thread.active_provider_thread_id.as_ref())
    else {
        return Ok(None);
    };
    // The thread's current selection receives the /compact, so it must still be this Claude
    // session. The prompt cache is per model.
    if provider_thread.driver.as_str() != "claudeAgent"
        || Some(&provider_thread.id) != run.provider_thread_id.as_ref()
        || provider_thread.provider_instance_id != thread.provider_instance_id
        || run.provider_instance_id != thread.provider_instance_id
        || run.model_selection.model != thread.model_selection.model
    {
        return Ok(None);
    }
    let latest_usage = |turns: &[OrchestrationV2ProviderTurn]| -> Option<TokenUsage> {
        turns
            .iter()
            .filter(|turn| turn.provider_thread_id == provider_thread.id)
            .filter_map(|turn| turn.token_usage.as_ref())
            .max_by_key(|usage| DateTimeUtc::parse(&usage.updated_at))
            .cloned()
    };
    // The newest usage is almost always the latest run's; only without one is history read.
    let usage = match latest_usage(&view.run_records(&thread.id, "provider_turn", &run.id)?) {
        Some(usage) => Some(usage),
        None => latest_usage(&view.provider_turns(&thread.id)?),
    };
    let Some(usage) = usage.filter(|usage| usage.used_tokens >= MIN_CONTEXT_TOKENS) else {
        return Ok(None);
    };
    // A request served fully from cache reports no expiry: unknown, so skip.
    let Some(end) = usage
        .prompt_cache_expires_at
        .as_deref()
        .and_then(DateTimeUtc::parse)
        .filter(|end| now < *end)
    else {
        return Ok(None);
    };
    Ok(Some(Window {
        run_id: run.id,
        start_ms: end.epoch_millis() - LEAD_MS,
        end_ms: end.epoch_millis(),
    }))
}

/// Work that would report into the next turn, which a compaction would swallow. A delegated
/// child's result arrives later as its own message, so it does not count.
fn has_background_work(view: &View<'_>, thread: &OrchestrationV2AppThread) -> Result<bool, Error> {
    let threads = view.provider_threads(&thread.id)?;
    let listed = threads.iter().any(|candidate| {
        thread
            .active_provider_thread_id
            .as_ref()
            .is_none_or(|active| *active == candidate.id)
            && candidate
                .pending_background_tasks
                .iter()
                .any(|task| !task_id(task).is_empty())
    });
    if listed {
        return Ok(true);
    }
    for item in view.open_turn_items(&thread.id)? {
        let run_id = match &item {
            OrchestrationV2TurnItem::CommandExecution(item)
                if is_open(item.status) =>
            {
                &item.run_id
            }
            OrchestrationV2TurnItem::DynamicTool(item)
                if is_open(item.status) && item.input.get("persistent") != Some(&true.into()) =>
            {
                &item.run_id
            }
            OrchestrationV2TurnItem::Subagent(item)
                if is_open(item.status)
                    && item.origin != OrchestrationV2SubagentOrigin::AppOwned =>
            {
                &item.run_id
            }
            _ => continue,
        };
        let rolled_back = match run_id {
            Some(run_id) => view
                .run(&thread.id, run_id)?
                .is_some_and(|run| run.status == RunStatus::RolledBack),
            None => false,
        };
        if !rolled_back {
            return Ok(true);
        }
    }
    Ok(false)
}

fn task_id(task: &OrchestrationV2PendingBackgroundTask) -> &str {
    match task {
        OrchestrationV2PendingBackgroundTask::Subagent(task) => &task.task_id,
        OrchestrationV2PendingBackgroundTask::Command(task) => &task.task_id,
        OrchestrationV2PendingBackgroundTask::Monitor(task) => &task.task_id,
        OrchestrationV2PendingBackgroundTask::BackgroundTask(task) => &task.task_id,
        _ => "",
    }
}

fn is_open(status: OrchestrationV2TurnItemStatus) -> bool {
    matches!(
        status,
        OrchestrationV2TurnItemStatus::Pending
            | OrchestrationV2TurnItemStatus::Running
            | OrchestrationV2TurnItemStatus::Waiting
    )
}
