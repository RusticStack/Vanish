//! The rows an event changes, after the rewrites a write makes to events before it stores them.

use std::collections::{HashMap, HashSet};

use vanish_contracts::{
    DateTimeUtc, OrchestrationV2AppThread, OrchestrationV2AppThreadForkedFrom,
    OrchestrationV2DomainEventProviderSessionAttachedType,
    OrchestrationV2DomainEventThreadArchivedType as ThreadEvent,
    OrchestrationV2ExecutionNodeStatus, OrchestrationV2PendingBackgroundTask,
    OrchestrationV2PendingRuntimeRequestSummaryKind, OrchestrationV2ProviderThread,
    OrchestrationV2ProviderThreadStatus, OrchestrationV2RuntimeRequestResponseCapability,
    OrchestrationV2RuntimeRequestStatus, OrchestrationV2TurnItem, OrchestrationV2TurnItemStatus,
    RunId, ThreadId, ThreadLinkedPullRequest, ThreadPullRequestLink, TurnItemId,
};
use vanish_db::rusqlite::{Connection, OptionalExtension as _, params};

use super::positions::{self, ItemPlacement, Place};
use super::{growing, reads, rows};
use crate::model::{DomainEvent, Error, EventExt as _, StoredEvent};
use crate::read::ItemCounts;

// Before an event is stored.

/// Leaves out the cancellation of a request that was answered after the writer read it.
pub(super) fn guard_request_cancellations(
    conn: &Connection,
    events: &mut Vec<DomainEvent>,
) -> Result<(), Error> {
    let mut stale_requests = HashSet::new();
    let mut stale_nodes = HashSet::new();
    for event in events.iter() {
        let DomainEvent::RuntimeRequestUpdated(event) = event else {
            continue;
        };
        let request = &event.payload;
        if request.status != OrchestrationV2RuntimeRequestStatus::Cancelled {
            continue;
        }
        let stored = reads::runtime_request(conn, &request.id)?;
        let pending = stored.is_some_and(|stored| {
            stored.status == OrchestrationV2RuntimeRequestStatus::Pending
                && stored.kind == request.kind
                && stored.provider_turn_id == request.provider_turn_id
                && !matches!(
                    stored.response_capability,
                    OrchestrationV2RuntimeRequestResponseCapability::Message(_)
                )
        });
        if !pending {
            stale_requests.insert(request.id.clone());
            stale_nodes.insert(request.node_id.clone());
        }
    }
    if stale_requests.is_empty() {
        return Ok(());
    }
    events.retain(|event| match event {
        DomainEvent::RuntimeRequestUpdated(event) => {
            event.payload.status != OrchestrationV2RuntimeRequestStatus::Cancelled
                || !stale_requests.contains(&event.payload.id)
        }
        DomainEvent::NodeUpdated(event) => {
            event.payload.status != OrchestrationV2ExecutionNodeStatus::Cancelled
                || !stale_nodes.contains(&event.payload.id)
        }
        DomainEvent::TurnItemUpdated(event) => match &event.payload {
            OrchestrationV2TurnItem::UserInputRequest(item) => {
                item.status != OrchestrationV2TurnItemStatus::Cancelled
                    || !stale_requests.contains(&item.request_id)
            }
            OrchestrationV2TurnItem::ApprovalRequest(item) => {
                item.status != OrchestrationV2TurnItemStatus::Cancelled
                    || !stale_requests.contains(&item.request_id)
            }
            _ => true,
        },
        _ => true,
    });
    Ok(())
}

/// An update of the run changes only the stored `delegatedCompletion`: a checkpoint may have
/// completed the run after the writer read it.
pub(super) fn delegated_completion_only(
    conn: &Connection,
    events: &mut [DomainEvent],
    run_id: &RunId,
) -> Result<(), Error> {
    for event in events {
        let DomainEvent::RunUpdated(event) = event else {
            continue;
        };
        if *run_id != event.payload.id {
            continue;
        }
        let stored = reads::run(conn, &event.payload.id)?;
        if let Some(mut stored) = stored.filter(|stored| stored.thread_id == event.thread_id) {
            stored.delegated_completion = event.payload.delegated_completion.take();
            event.payload = stored;
        }
    }
    Ok(())
}

/// Keeps what an adapter's own copy does not carry, and gives turn items their positions.
pub(super) fn normalize(
    conn: &Connection,
    events: &mut [DomainEvent],
    move_to_end: Option<&TurnItemId>,
    run_start: Option<&TurnItemId>,
    keep_stored_context_usage: bool,
) -> Result<(), Error> {
    let run_ordinals: HashMap<RunId, u64> = events
        .iter()
        .filter_map(|event| match event {
            DomainEvent::RunCreated(event) => {
                Some((event.payload.id.clone(), event.payload.ordinal))
            }
            DomainEvent::RunUpdated(event) => {
                Some((event.payload.id.clone(), event.payload.ordinal))
            }
            _ => None,
        })
        .collect();
    for event in events {
        keep_recorded_answer(conn, event)?;
        keep_newer_context_usage(conn, event, keep_stored_context_usage)?;
        if let DomainEvent::TurnItemUpdated(event) = event {
            let columns = rows::item_columns(&event.payload);
            let newest = columns.run_id.is_none()
                && columns.node_id.is_some()
                && matches!(
                    columns.kind,
                    "approval_request" | "user_input_request" | "user_message" | "error"
                );
            let run_ordinal = columns
                .run_id
                .and_then(|id| run_ordinals.iter().find(|(run, _)| run.as_str() == id))
                .map(|(_, ordinal)| *ordinal);
            let ordinal = positions::place(
                conn,
                &Place {
                    thread_id: columns.thread_id,
                    item_id: columns.id,
                    run_id: columns.run_id,
                    run_ordinal,
                    placement: if run_start.is_some_and(|id| id.as_str() == columns.id) {
                        ItemPlacement::RunStart
                    } else if newest {
                        ItemPlacement::NewestRun
                    } else {
                        ItemPlacement::Append
                    },
                    keep_existing: columns.status == "pending",
                    move_to_end: move_to_end.is_some_and(|id| id.as_str() == columns.id),
                },
            )?;
            rows::set_item_ordinal(&mut event.payload, ordinal);
        }
    }
    Ok(())
}

/// A live adapter reports a resolved question from its pending copy, which never has the
/// user's answer.
fn keep_recorded_answer(conn: &Connection, event: &mut DomainEvent) -> Result<(), Error> {
    match event {
        DomainEvent::RuntimeRequestUpdated(event)
            if event.payload.kind == OrchestrationV2PendingRuntimeRequestSummaryKind::UserInput
                && event.payload.answers.is_none() =>
        {
            if let Some(stored) = reads::runtime_request(conn, &event.payload.id)? {
                event.payload.answers = stored.answers;
            }
        }
        DomainEvent::TurnItemUpdated(event) => {
            let OrchestrationV2TurnItem::UserInputRequest(item) = &mut event.payload else {
                return Ok(());
            };
            if item.question_answer.is_some() {
                return Ok(());
            }
            if let Some(OrchestrationV2TurnItem::UserInputRequest(stored)) =
                reads::turn_item(conn, &item.id)?
            {
                item.question_answer = stored
                    .question_answer
                    .filter(|answer| answer.request_id == item.request_id.as_str());
            }
        }
        _ => {}
    }
    Ok(())
}

/// Some agents report usage after their turn settles, while the run's own older snapshots are
/// still queued: a run's snapshot never replaces usage from a newer report.
fn keep_newer_context_usage(
    conn: &Connection,
    event: &mut DomainEvent,
    keep_stored: bool,
) -> Result<(), Error> {
    let DomainEvent::ProviderThreadUpdated(event) = event else {
        return Ok(());
    };
    if !keep_stored && event.run_id.is_none() {
        return Ok(());
    }
    let Some(stored) = reads::provider_thread(conn, &event.payload.id)? else {
        return Ok(());
    };
    let older = stored.updated_at > event.payload.updated_at;
    if !keep_stored && !older {
        return Ok(());
    }
    event.payload.context_usage = stored.context_usage;
    if older {
        // Or the next older snapshot would look newer.
        event.payload.updated_at = stored.updated_at;
    }
    Ok(())
}

// The rows.

/// The threads this transaction changes, read once and written once.
#[derive(Default)]
struct Threads {
    changed: Vec<OrchestrationV2AppThread>,
}

impl Threads {
    fn get(
        &mut self,
        conn: &Connection,
        thread_id: &ThreadId,
    ) -> Result<Option<&mut OrchestrationV2AppThread>, Error> {
        if let Some(index) = self
            .changed
            .iter()
            .position(|thread| thread.id == *thread_id)
        {
            return Ok(self.changed.get_mut(index));
        }
        let Some(thread) = reads::thread(conn, thread_id)? else {
            return Ok(None);
        };
        self.changed.push(thread);
        Ok(self.changed.last_mut())
    }

    /// Whether an event that only lets a text grow can leave the thread's row alone.
    fn keeps_time(
        &self,
        conn: &Connection,
        thread_id: &ThreadId,
        event: &DomainEvent,
    ) -> Result<bool, Error> {
        let written = self.changed.iter().any(|thread| thread.id == *thread_id);
        Ok(!written && growing::keeps_time(conn, thread_id, event)?)
    }

    fn set(&mut self, thread: &OrchestrationV2AppThread) {
        match self.changed.iter_mut().find(|held| held.id == thread.id) {
            Some(held) => held.clone_from(thread),
            None => self.changed.push(thread.clone()),
        }
    }
}

/// Queues the settle script of a new settlement in a worktree. A thread that is reopened, deleted
/// or moved to another worktree loses it: the script tears down the one it was settled in.
fn settle_script(
    conn: &Connection,
    kind: ThreadEvent,
    thread: &OrchestrationV2AppThread,
) -> Result<(), Error> {
    match (kind, thread.settled_at) {
        (ThreadEvent::ThreadSettled, Some(settled_at)) if thread.worktree_path.is_some() => {
            rows::execute(
                conn,
                "INSERT INTO settle_scripts (thread_id, settled_at) SELECT ?1, ?2
                 WHERE NOT EXISTS (SELECT 1 FROM threads WHERE id = ?1 AND settled_at = ?2)
                 ON CONFLICT (thread_id) DO UPDATE SET settled_at = ?2",
                params![thread.id.as_str(), settled_at.epoch_millis()],
            )?;
        }
        (ThreadEvent::ThreadUnsettled | ThreadEvent::ThreadDeleted, _) => {
            rows::execute(
                conn,
                "DELETE FROM settle_scripts WHERE thread_id = ?1",
                [thread.id.as_str()],
            )?;
        }
        (ThreadEvent::ThreadMetadataUpdated, _) => {
            rows::execute(
                conn,
                "DELETE FROM settle_scripts WHERE thread_id = ?1
                   AND EXISTS (SELECT 1 FROM threads WHERE id = ?1 AND worktree IS NOT ?2)",
                params![thread.id.as_str(), thread.worktree_path],
            )?;
        }
        _ => {}
    }
    Ok(())
}

/// Writes the rows of stored events, in order. Gives what they did to the threads' item counts.
pub(super) fn apply(conn: &Connection, events: &[StoredEvent]) -> Result<ItemCounts, Error> {
    let mut threads = Threads::default();
    let mut forks = Vec::new();
    let mut counts = ItemCounts::default();
    for stored in events {
        note_count(conn, &stored.event, &mut counts)?;
        apply_one(conn, &stored.event, &mut threads, &mut forks)?;
    }
    // Before the rows change: both compare with the thread as it was.
    for stored in events {
        if let DomainEvent::ThreadArchived(event) = &stored.event {
            settle_script(conn, event.r#type, &event.payload)?;
        }
    }
    for thread in &threads.changed {
        rows::thread(conn, thread)?;
    }
    for (fork_id, source_id, run_id) in forks {
        rows::execute(
            conn,
            "UPDATE threads SET fork_runs = (
               SELECT json_group_array(id) FROM runs
               WHERE thread_id = ?2 AND status <> 'rolled_back' AND ordinal <=
                 (SELECT ordinal FROM runs WHERE id = ?3 AND thread_id = ?2))
             WHERE id = ?1 AND fork_runs IS NULL",
            params![fork_id.as_str(), source_id.as_str(), run_id.as_str()],
        )?;
    }
    Ok(counts)
}

/// Before the event is applied. An answer grows by many events that add no item; only what can
/// change a count is worth counting a long chat again for.
fn note_count(
    conn: &Connection,
    event: &DomainEvent,
    counts: &mut ItemCounts,
) -> Result<(), Error> {
    let status_of = |run_id: &RunId| -> Result<Option<String>, Error> {
        Ok(conn
            .prepare_cached("SELECT status FROM runs WHERE id = ?1")?
            .query_row([run_id.as_str()], |row| row.get(0))
            .optional()?)
    };
    // Rewound items do not count, nor does the input of a run that has not started.
    let counts_apart = |status: &str| matches!(status, "queued" | "cancelled" | "rolled_back");
    match event {
        DomainEvent::ThreadCreated(event) => counts.count_again(&event.payload.id),
        DomainEvent::ThreadArchived(event) => counts.count_again(&event.payload.id),
        DomainEvent::RunCreated(event) => counts.count_again(&event.payload.thread_id),
        DomainEvent::RunUpdated(event) => {
            let run = &event.payload;
            let next = run.status.as_str();
            if status_of(&run.id)?.is_none_or(|old| counts_apart(&old) || counts_apart(next)) {
                counts.count_again(&run.thread_id);
            }
        }
        DomainEvent::TurnItemUpdated(event) => {
            let item = rows::item_columns(&event.payload);
            let thread_id = crate::read::items::thread_id(&event.payload);
            let stored: Option<(String, Option<String>)> = conn
                .prepare_cached("SELECT thread_id, run_id FROM items WHERE id = ?1")?
                .query_row([item.id], |row| Ok((row.get(0)?, row.get(1)?)))
                .optional()?;
            let same = stored.as_ref().is_some_and(|(thread, run)| {
                thread == item.thread_id && run.as_deref() == item.run_id
            });
            if item.kind == "user_message" || (stored.is_some() && !same) {
                counts.count_again(thread_id);
            } else if stored.is_none() {
                let started = match item.run_id {
                    Some(run_id) => conn
                        .prepare_cached("SELECT status FROM runs WHERE id = ?1")?
                        .query_row([run_id], |row| row.get::<_, String>(0))
                        .optional()?
                        .is_some_and(|status| !counts_apart(&status)),
                    None => true,
                };
                if started {
                    counts.add_one(thread_id);
                } else {
                    counts.count_again(thread_id);
                }
            }
        }
        _ => {}
    }
    Ok(())
}

fn apply_one(
    conn: &Connection,
    event: &DomainEvent,
    threads: &mut Threads,
    forks: &mut Vec<(ThreadId, ThreadId, RunId)>,
) -> Result<(), Error> {
    let thread_id = event.event_thread_id();
    // Thread and session events carry the thread's time themselves, or none.
    let mut touches = true;
    match event {
        DomainEvent::ThreadCreated(event) => {
            touches = false;
            threads.set(&event.payload);
            if let Some(OrchestrationV2AppThreadForkedFrom::Run(from)) = &event.payload.forked_from
            {
                forks.push((
                    event.payload.id.clone(),
                    from.thread_id.clone(),
                    from.run_id.clone(),
                ));
            }
        }
        DomainEvent::ThreadArchived(event) => {
            touches = false;
            threads.set(&event.payload);
        }
        DomainEvent::ThreadPullRequestLinkUpdated(event) => {
            touches = false;
            if let Some(thread) = threads.get(conn, thread_id)? {
                update_pull_request(thread, &event.payload);
            }
        }
        DomainEvent::ThreadVisitRecorded(event) => {
            touches = false;
            if let Some(thread) = threads.get(conn, thread_id)? {
                thread.last_visited_at = event.payload.last_visited_at;
                if event.payload.opens.is_some() {
                    thread.opens.clone_from(&event.payload.opens);
                }
            }
        }
        DomainEvent::RunCreated(event) => {
            upsert_run(conn, &event.payload)?;
            rows::execute(
                conn,
                "UPDATE threads SET ran_here = 1
                 WHERE id = ?1 AND origin IS NOT NULL AND ran_here = 0",
                [thread_id.as_str()],
            )?;
        }
        DomainEvent::RunUpdated(event) => upsert_run(conn, &event.payload)?,
        DomainEvent::RunBackgroundWorkCancelled(event) => {
            let stored = reads::run(conn, &event.payload.run_id)?;
            if let Some(mut run) = stored.filter(|run| run.thread_id == *thread_id) {
                run.restart_cancelled_background_work =
                    Some(event.payload.restart_cancelled_background_work.clone());
                rows::run(conn, &run)?;
            }
        }
        DomainEvent::RunOutputSubmitted(event) => {
            let stored = reads::run(conn, &event.payload.run_id)?;
            if let Some(mut run) = stored.filter(|run| run.thread_id == *thread_id) {
                run.output = Some(event.payload.output.clone());
                rows::run(conn, &run)?;
            }
        }
        DomainEvent::RunAttemptCreated(event) => {
            rows::attempt(conn, thread_id.as_str(), &event.payload)?;
        }
        DomainEvent::RunAttemptUpdated(event) => {
            rows::attempt(conn, thread_id.as_str(), &event.payload)?;
        }
        DomainEvent::NodeUpdated(event) => rows::node(conn, &event.payload)?,
        DomainEvent::SubagentUpdated(event) => {
            let task = &event.payload;
            let kept = match task.completion_delivery {
                Some(_) => None,
                None => {
                    reads::subagent(conn, &task.id)?.and_then(|stored| stored.completion_delivery)
                }
            };
            match kept {
                Some(delivery) => {
                    let mut task = task.clone();
                    task.completion_delivery = Some(delivery);
                    rows::subagent(conn, &task)?;
                }
                None => rows::subagent(conn, task)?,
            }
        }
        DomainEvent::ProviderSessionAttached(event) => {
            touches = false;
            rows::provider_session(conn, Some(thread_id.as_str()), &event.payload)?;
            if event.r#type
                == OrchestrationV2DomainEventProviderSessionAttachedType::ProviderSessionAttached
            {
                rows::bind_session(conn, event.payload.id.as_str(), thread_id.as_str())?;
            }
        }
        DomainEvent::ProviderSessionDetached(event) => {
            touches = false;
            rows::execute(
                conn,
                "DELETE FROM session_threads WHERE session_id = ?1 AND thread_id = ?2",
                [
                    event.payload.provider_session_id.as_str(),
                    thread_id.as_str(),
                ],
            )?;
        }
        DomainEvent::ProviderThreadUpdated(event) => {
            let provider_thread = attribute_background_tasks(
                conn,
                &event.payload,
                event.run_id.as_ref(),
                event.occurred_at,
            )?;
            rows::provider_thread(conn, provider_thread.as_ref().unwrap_or(&event.payload))?;
            let next = &event.payload;
            if let Some(app_thread_id) = next
                .app_thread_id
                .as_ref()
                .filter(|_| !is_placeholder(next))
                && let Some(thread) = threads.get(conn, app_thread_id)?
            {
                thread.active_provider_thread_id = Some(next.id.clone());
                if event.cleanup.is_none() {
                    thread.updated_at = next.updated_at;
                }
            }
        }
        DomainEvent::ProviderTurnUpdated(event) => {
            let turn = &event.payload;
            let kept = match turn.token_usage {
                Some(_) => None,
                None => reads::provider_turn(conn, &turn.id)?.and_then(|stored| stored.token_usage),
            };
            match kept {
                Some(usage) => {
                    let mut turn = turn.clone();
                    turn.token_usage = Some(usage);
                    rows::provider_turn(conn, thread_id.as_str(), &turn)?;
                }
                None => rows::provider_turn(conn, thread_id.as_str(), turn)?,
            }
        }
        DomainEvent::RuntimeRequestUpdated(event) => {
            rows::runtime_request(conn, thread_id.as_str(), &event.payload)?;
        }
        DomainEvent::MessageUpdated(event) => rows::message(conn, &event.payload)?,
        DomainEvent::TurnItemUpdated(event) => rows::turn_item(conn, &event.payload)?,
        DomainEvent::PlanUpdated(event) => rows::plan(conn, &event.payload)?,
        DomainEvent::CheckpointScopeCreated(event) => {
            rows::checkpoint_scope(conn, &event.payload)?;
        }
        DomainEvent::CheckpointCaptured(event) => rows::checkpoint(conn, &event.payload)?,
        DomainEvent::CheckpointRollbackRequested(_) => {}
        DomainEvent::ContextHandoffUpdated(event) => {
            let handoff = &event.payload;
            if handoff.body_omitted.is_none() {
                rows::context_handoff(conn, handoff)?;
            } else if let Some(stored) = reads::context_handoff(conn, &handoff.id)? {
                // The writer did not load the body: keep the stored one.
                let mut handoff = handoff.clone();
                handoff.body_omitted = None;
                handoff.summary_text = stored.summary_text;
                handoff.history = stored.history;
                rows::context_handoff(conn, &handoff)?;
            }
        }
        DomainEvent::ContextTransferCreated(event) => {
            rows::context_transfer(conn, &event.payload)?;
        }
        DomainEvent::ContextTransferUpdated(event) => {
            rows::context_transfer(conn, &event.payload)?;
        }
    }
    if touches
        && !cleanup(event)
        && !threads.keeps_time(conn, thread_id, event)?
        && let Some(thread) = threads.get(conn, thread_id)?
    {
        thread.updated_at = event.occurred_at();
    }
    Ok(())
}

/// The thread as an event of it leaves it, for the later steps of the decision that planned it.
/// Events that hold the whole thread are not for this.
pub(crate) fn touch_thread(thread: &mut OrchestrationV2AppThread, event: &DomainEvent) {
    match event {
        DomainEvent::ThreadPullRequestLinkUpdated(event) => {
            update_pull_request(thread, &event.payload);
        }
        DomainEvent::ProviderThreadUpdated(event)
            if event.payload.app_thread_id.as_ref() == Some(&thread.id)
                && !is_placeholder(&event.payload) =>
        {
            thread.active_provider_thread_id = Some(event.payload.id.clone());
        }
        _ => {}
    }
    if !cleanup(event) {
        thread.updated_at = event.occurred_at();
    }
}

/// A placeholder of a queued message does not take over from the running provider thread.
fn is_placeholder(thread: &OrchestrationV2ProviderThread) -> bool {
    thread.status == OrchestrationV2ProviderThreadStatus::NotLoaded
        && thread.first_run_ordinal.is_none()
        && thread.native_thread_ref.is_none()
        && thread.provider_session_id.is_none()
}

/// Recovery and purges write without moving the thread in the lists.
fn cleanup(event: &DomainEvent) -> bool {
    match event {
        DomainEvent::RunCreated(e) => e.cleanup.is_some(),
        DomainEvent::RunUpdated(e) => e.cleanup.is_some(),
        DomainEvent::RunBackgroundWorkCancelled(e) => e.cleanup.is_some(),
        DomainEvent::RunOutputSubmitted(e) => e.cleanup.is_some(),
        DomainEvent::RunAttemptCreated(e) => e.cleanup.is_some(),
        DomainEvent::RunAttemptUpdated(e) => e.cleanup.is_some(),
        DomainEvent::NodeUpdated(e) => e.cleanup.is_some(),
        DomainEvent::SubagentUpdated(e) => e.cleanup.is_some(),
        DomainEvent::ProviderThreadUpdated(e) => e.cleanup.is_some(),
        DomainEvent::ProviderTurnUpdated(e) => e.cleanup.is_some(),
        DomainEvent::RuntimeRequestUpdated(e) => e.cleanup.is_some(),
        DomainEvent::MessageUpdated(e) => e.cleanup.is_some(),
        DomainEvent::TurnItemUpdated(e) => e.cleanup.is_some(),
        DomainEvent::PlanUpdated(e) => e.cleanup.is_some(),
        DomainEvent::CheckpointScopeCreated(e) => e.cleanup.is_some(),
        DomainEvent::CheckpointCaptured(e) => e.cleanup.is_some(),
        DomainEvent::CheckpointRollbackRequested(e) => e.cleanup.is_some(),
        DomainEvent::ContextHandoffUpdated(e) => e.cleanup.is_some(),
        DomainEvent::ContextTransferCreated(e) => e.cleanup.is_some(),
        DomainEvent::ContextTransferUpdated(e) => e.cleanup.is_some(),
        DomainEvent::ThreadCreated(_)
        | DomainEvent::ThreadArchived(_)
        | DomainEvent::ThreadPullRequestLinkUpdated(_)
        | DomainEvent::ThreadVisitRecorded(_)
        | DomainEvent::ProviderSessionAttached(_)
        | DomainEvent::ProviderSessionDetached(_) => true,
    }
}

/// A lifecycle write carries these as they were when the run was read, so the stored row wins
/// where the event has none. The output is set by submission only.
fn upsert_run(conn: &Connection, run: &vanish_contracts::OrchestrationV2Run) -> Result<(), Error> {
    let Some(stored) = reads::run(conn, &run.id)? else {
        return rows::run(conn, run);
    };
    let mut run = run.clone();
    if run.delegated_completion.is_none() {
        run.delegated_completion = stored.delegated_completion;
    }
    if run.restart_cancelled_background_work.is_none() {
        run.restart_cancelled_background_work = stored.restart_cancelled_background_work;
    }
    if run.explicit_queue.is_none() {
        run.explicit_queue = stored.explicit_queue;
    }
    if stored.output.is_some() {
        run.output = stored.output;
    }
    rows::run(conn, &run)
}

macro_rules! any_task {
    ($task:expr, $inner:ident => $body:expr) => {
        match $task {
            OrchestrationV2PendingBackgroundTask::Subagent($inner) => $body,
            OrchestrationV2PendingBackgroundTask::Command($inner) => $body,
            OrchestrationV2PendingBackgroundTask::Monitor($inner) => $body,
            OrchestrationV2PendingBackgroundTask::BackgroundTask($inner) => $body,
        }
    };
}

/// Adapters resend whole rosters without runs, so a task keeps the run it first appeared under,
/// and a wait for the user keeps the time it was marked. `None` when there is nothing to add.
fn attribute_background_tasks(
    conn: &Connection,
    next: &OrchestrationV2ProviderThread,
    run_id: Option<&RunId>,
    occurred_at: DateTimeUtc,
) -> Result<Option<OrchestrationV2ProviderThread>, Error> {
    let needs_stamps = next.pending_background_tasks.iter().any(|task| {
        any_task!(task, task => task.run_id.is_none()
            || (task.needs_user_action.is_some() && task.needs_user_action_at.is_none()))
    });
    if !needs_stamps {
        return Ok(None);
    }
    let previous = reads::provider_thread(conn, &next.id)?;
    let mut next = next.clone();
    for task in &mut next.pending_background_tasks {
        let task_id = any_task!(&*task, task => task.task_id.clone());
        let prior = previous.as_ref().and_then(|previous| {
            previous
                .pending_background_tasks
                .iter()
                .find(|prior| any_task!(*prior, prior => prior.task_id == task_id))
        });
        let prior_run = match prior {
            Some(prior) => any_task!(prior, prior => prior.run_id.clone()),
            None => run_id.cloned(),
        };
        let prior_mark = prior.and_then(|prior| {
            any_task!(prior, prior => prior
                .needs_user_action
                .and_then(|_| prior.needs_user_action_at.clone()))
        });
        any_task!(task, task => {
            if task.run_id.is_none() {
                task.run_id = prior_run;
            }
            if task.needs_user_action.is_some() && task.needs_user_action_at.is_none() {
                task.needs_user_action_at =
                    Some(prior_mark.unwrap_or_else(|| occurred_at.to_string()));
            }
        });
    }
    Ok(Some(next))
}

fn link_key(host: &str, repository: &str, number: u64) -> (String, String, u64) {
    (
        host.trim().to_lowercase(),
        repository.trim().to_lowercase(),
        number,
    )
}

/// Whether the one link older events stored names the same pull request.
fn linked_matches(linked: &ThreadLinkedPullRequest, updated: &ThreadPullRequestLink) -> bool {
    let host = linked.url.split_once("://").map_or("unknown", |(_, rest)| {
        rest.split(['/', '?', '#']).next().unwrap_or("unknown")
    });
    link_key(host, &linked.repository, linked.number)
        == link_key(&updated.host, &updated.repository, updated.number)
}

/// Replaces the link of the same pull request; a link that is not there is not added.
fn update_pull_request(thread: &mut OrchestrationV2AppThread, updated: &ThreadPullRequestLink) {
    let key = link_key(&updated.host, &updated.repository, updated.number);
    if let Some(links) = &mut thread.pull_requests {
        let mut replaced = false;
        links.retain_mut(|link| {
            if link_key(&link.host, &link.repository, link.number) != key {
                return true;
            }
            if replaced {
                return false;
            }
            replaced = true;
            link.clone_from(updated);
            true
        });
    } else {
        match &thread.linked_pull_request {
            Some(Some(linked)) if linked_matches(linked, updated) => {
                thread.pull_requests = Some(vec![updated.clone()]);
            }
            Some(Some(_)) => {}
            _ => thread.pull_requests = Some(Vec::new()),
        }
    }
}
