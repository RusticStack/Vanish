//! Stop leaves the thread held: its queue, its delegated work, its watches and its pending link
//! cards (`holdStoppedThread`), and `thread.stop`.

use std::collections::{HashMap, HashSet};

use vanish_contracts::{
    CommandId, DateTimeUtc, OrchestrationV2CommandThreadStop,
    OrchestrationV2DelegatedCompletionCohortDisposition as Disposition,
    OrchestrationV2DomainEventThreadArchivedType as ThreadEvent, OrchestrationV2LimitRecovery,
    OrchestrationV2LinkRequestStatus as LinkStatus, OrchestrationV2ProviderFailureClass,
    OrchestrationV2Run, OrchestrationV2RunStatus as RunStatus, OrchestrationV2Subagent,
    OrchestrationV2SubagentOrigin, OrchestrationV2TurnItem,
    OrchestrationV2TurnItemRunInterruptRequest, OrchestrationV2TurnItemStatus as ItemStatus, RunId,
    lit,
};

use super::{Stop, background, cancel, delegated_tasks_stop, interrupt, push_item, tasks};
use crate::decide::items::TurnItemExt as _;
use crate::decide::messages::{is_buffered_provider_notification, is_live, update_thread};
use crate::decide::{PlanBuilder, delegation, limit_recovery, policy, queue, thread_state};
use crate::ids::run_signal_turn_item;
use crate::model::{Error, EventBody};

pub(super) const STOPPED: Disposition = Disposition::Stopped;

/// Records that Stop reached a run it did not interrupt, so a late tool call of its agent starts
/// nothing. `cleanup`: the run had nothing left to lose, so the thread's activity time stays.
pub(super) fn mark_stopped_run(
    plan: &mut PlanBuilder<'_>,
    stop: &Stop<'_>,
    run: &OrchestrationV2Run,
    cleanup: bool,
) -> Result<(), Error> {
    let (Some(root_node_id), Some(provider_thread_id)) =
        (&run.root_node_id, &run.provider_thread_id)
    else {
        return Ok(());
    };
    let id = run_signal_turn_item(&run.id, "interrupt-request");
    let planned = plan.events().iter().any(|event| {
        matches!(event, crate::model::DomainEvent::TurnItemUpdated(event)
            if *event.payload.item_id() == id)
    });
    if planned || plan.decision().view.stop_reached(&run.thread_id, &run.id)? {
        return Ok(());
    }
    let now = plan.decision().now;
    let item = OrchestrationV2TurnItem::RunInterruptRequest(Box::new(
        OrchestrationV2TurnItemRunInterruptRequest {
            deferred_work: None,
            tool_non_execution_kind: None,
            tool_surface: None,
            tool_icon: None,
            tool_source: None,
            id,
            thread_id: run.thread_id.clone(),
            run_id: Some(run.id.clone()),
            node_id: Some(root_node_id.clone()),
            provider_thread_id: Some(provider_thread_id.clone()),
            provider_turn_id: None,
            native_item_ref: None,
            parent_item_id: None,
            ordinal: plan.next_turn_item_ordinal(&run.thread_id)?,
            status: ItemStatus::Completed,
            title: Some("Interrupt requested".to_owned()),
            started_at: Some(now),
            completed_at: Some(now),
            updated_at: now,
            r#type: lit::RunInterruptRequest,
            message: stop.reason.unwrap_or("Stopped by user").to_owned(),
            stopped_by: stop.stopped_by.cloned(),
            unresponsive_at: None,
        },
    ));
    if !cleanup {
        return push_item(plan, run, root_node_id, item);
    }
    let mut meta = plan
        .meta(&run.thread_id)?
        .run(&run.id)
        .node(root_node_id)
        .instance(&run.provider_instance_id);
    meta.cleanup = true;
    plan.push(meta, EventBody::TurnItemUpdated(Box::new(item)));
    Ok(())
}

/// `thread.stop`: interrupts what runs, then holds the thread.
pub(super) fn thread_stop(
    plan: &mut PlanBuilder<'_>,
    command: &OrchestrationV2CommandThreadStop,
) -> Result<(), Error> {
    let view = plan.decision().view;
    let thread_id = &command.thread_id;
    let Some(thread) = plan.thread(thread_id)? else {
        return Err(policy::thread_not_found(thread_id));
    };
    if thread.deleted_at.is_some() {
        return Ok(());
    }
    let stop = Stop {
        command_id: &command.command_id,
        thread_id,
        reason: command.reason.as_deref(),
        stopped_by: command.stopped_by.as_ref(),
    };
    let items = interrupt::open_items(
        plan,
        thread_id,
        &["command_execution", "dynamic_tool", "subagent"],
    )?;
    let executed = limit_recovery::latest_executed_run(view.conn(), thread_id)?;
    let pending = view.pending_restart_continuations(thread_id)?;
    let mut named: Vec<RunId> = items
        .iter()
        .filter_map(|item| item.item_run_id().cloned())
        .collect();
    named.extend(executed.iter().map(|run| run.id.clone()));
    for id in &pending {
        named.extend(RunId::new(id.as_str()).ok());
    }
    named.extend(view.owing_runs(thread_id)?.into_iter().map(|run| run.id));
    let runs = interrupt::stop_runs(plan, thread_id, named)?;
    // Queued after the interrupt, since a thread's effects run in order.
    let stop_children =
        command.stop_delegated_tasks != Some(false) && view.has_delegated_child(thread_id)?;
    let latest = runs.iter().rfind(|run| run.status != RunStatus::Queued);
    let target = runs.iter().rfind(|run| is_live(run)).or_else(|| {
        let provider_threads = view.provider_threads(thread_id).ok()?;
        latest.filter(|latest| {
            background::has_pending(
                latest,
                &runs,
                &provider_threads,
                thread.active_provider_thread_id.as_ref(),
                &items,
            )
        })
    });
    if let Some(target) = target {
        let mark = plan.mark();
        let interrupted = interrupt::run_interrupt(
            plan,
            &interrupt::Interrupt {
                stop,
                run_id: &target.id,
                hold_queue: true,
                allow_already_settled: false,
            },
        );
        match interrupted {
            Ok(cancellation) => {
                tasks::cancel_idle_orphans(plan, thread_id)?;
                if stop_children {
                    delegated_tasks_stop(plan, thread_id, command.reason.clone())?;
                }
                cancel(plan, cancellation);
                return Ok(());
            }
            Err(error) => {
                tracing::warn!(
                    thread_id = thread_id.as_str(),
                    run_id = target.id.as_str(),
                    ?error,
                    "thread.stop could not interrupt the running turn"
                );
                plan.rewind(mark);
            }
        }
    }
    // Record that Stop reached the turn it could not interrupt and the thread's last executed
    // run.
    let mut reached: Vec<&OrchestrationV2Run> = target.into_iter().collect();
    if let Some(executed) = &executed
        && !is_live(executed)
        && target.is_none_or(|target| target.id != executed.id)
    {
        reached.extend(runs.iter().find(|run| run.id == executed.id));
    }
    for run in reached {
        // A run that ended with nothing left to continue loses no work to Stop.
        let ended = target.is_none_or(|target| target.id != run.id)
            && !pending.iter().any(|id| id == run.id.as_str());
        mark_stopped_run(plan, &stop, run, ended)?;
    }
    // Record and item are written together, so an active record without a live item lost its
    // end.
    if target.is_none() {
        let shown: HashSet<_> = items
            .iter()
            .filter_map(|item| match item {
                OrchestrationV2TurnItem::Subagent(item) => Some(&item.subagent_id),
                _ => None,
            })
            .collect();
        let stale: Vec<background::Dying> = view
            .active_subagents(thread_id)?
            .iter()
            .filter(|task| {
                task.origin == OrchestrationV2SubagentOrigin::ProviderNative
                    && task.run_id.is_some()
                    && !shown.contains(&task.id)
            })
            .map(background::Dying::of_task)
            .collect();
        background::end_native_trees(plan, stale)?;
    }
    hold_thread(plan, &stop, &runs, &[], None)?;
    tasks::cancel_idle_orphans(plan, thread_id)?;
    if stop_children {
        delegated_tasks_stop(plan, thread_id, command.reason.clone())?;
    }
    Ok(())
}

/// `holdStoppedThread`. `runs` are the runs of [`interrupt::stop_runs`]; `interrupted` is the run
/// a `run.interrupt` stops.
pub(super) fn hold_thread(
    plan: &mut PlanBuilder<'_>,
    stop: &Stop<'_>,
    runs: &[OrchestrationV2Run],
    cohort_runs: &[RunId],
    interrupted: Option<&RunId>,
) -> Result<(), Error> {
    let now = plan.decision().now;
    let view = plan.decision().view;
    let thread_id = stop.thread_id;
    let Some(thread) = plan.thread(thread_id)? else {
        return Err(policy::thread_not_found(thread_id));
    };
    let mut thread = (*thread).clone();
    hold_limit_recovery(plan, stop.command_id, &mut thread, now)?;
    let queued: Vec<&OrchestrationV2Run> = runs
        .iter()
        .filter(|run| run.status == RunStatus::Queued)
        .collect();
    let mut buffered = HashSet::new();
    for run in &queued {
        if plan.message(&run.user_message_id)?.is_some_and(|message| {
            is_buffered_provider_notification(
                message.created_by,
                message.creation_source,
                message.notification.as_ref(),
                message.delegated_completion.is_some(),
            )
        }) {
            buffered.insert(run.user_message_id.clone());
        }
    }
    let continuing = view.pending_restart_continuations(thread_id)?;
    for run in runs {
        // A resumed queue can have a lower ordinal than a pending continuation source. Stop must
        // reach those sources even when interrupting the resumed run succeeds.
        if (run.status == RunStatus::Cancelled
            || (run.status == RunStatus::Failed && run.restart_continuation_of_run_id.is_some()))
            && continuing.iter().any(|id| id == run.id.as_str())
        {
            mark_stopped_run(plan, stop, run, false)?;
        }
        if run.status != RunStatus::Queued {
            continue;
        }
        if buffered.contains(&run.user_message_id) {
            queue::cancel_queued_run(plan, thread_id, &run.id)?;
            continue;
        }
        if run.queue_held == Some(true) {
            continue;
        }
        let meta = plan
            .meta(thread_id)?
            .run(&run.id)
            .instance(&run.provider_instance_id);
        let mut held = run.clone();
        held.queue_held = Some(true);
        plan.push(meta, EventBody::RunUpdated(Box::new(held)));
    }
    stop_watches(plan, &thread, now)?;
    let mut cohorts: Vec<RunId> = cohort_runs.to_vec();
    let owing = view.owing_runs(thread_id)?;
    let tasks: Vec<OrchestrationV2Subagent> = view.bodies(
        "subagents",
        "SELECT body FROM subagents WHERE thread_id = ?1 AND run_id IS NOT NULL
           AND (delivery IS NULL OR delivery NOT IN ('acknowledged', 'delivered', 'disposed'))
         ORDER BY rowid",
        [thread_id.as_str()],
    )?;
    let tasks = tasks
        .into_iter()
        .filter(|task| task.origin == OrchestrationV2SubagentOrigin::AppOwned)
        .filter_map(|task| task.run_id);
    for id in owing.into_iter().map(|run| run.id).chain(tasks) {
        if !cohorts.contains(&id) {
            cohorts.push(id);
        }
    }
    // Each disposal reads the events the ones before it wrote.
    for parent_run_id in &cohorts {
        delegation::dispose_completion_cohort(
            plan,
            &delegation::Disposal {
                thread_id,
                parent_run_id,
                disposition: STOPPED,
                cancel_queued_delivery: true,
                interrupted_wake_task_ids: None,
                interrupted_run_id: interrupted,
            },
        )?;
    }
    cancel_link_requests(plan, thread_id, now)
}

/// A usage limit the thread waits out no longer resumes it.
fn hold_limit_recovery(
    plan: &mut PlanBuilder<'_>,
    command_id: &CommandId,
    thread: &mut vanish_contracts::OrchestrationV2AppThread,
    now: DateTimeUtc,
) -> Result<(), Error> {
    let view = plan.decision().view;
    let stored = thread.limit_recovery.clone().flatten();
    let mut recovery = stored.clone();
    if let Some(latest) = limit_recovery::latest_executed_run(view.conn(), &thread.id)?
        && latest.status == RunStatus::Failed
    {
        // A refused continuation's retry reads the failures of the runs it continued.
        let mut runs: HashMap<RunId, OrchestrationV2Run> = HashMap::new();
        let mut next = latest.usage_limit_continuation_of_run_id.clone();
        while let Some(id) = next.take() {
            if runs.len() < 8
                && let Some(run) = view.run(&thread.id, &id)?
            {
                next = run.usage_limit_continuation_of_run_id.clone();
                runs.insert(id, run);
            }
        }
        let mut chain: Vec<OrchestrationV2Run> = runs.into_values().collect();
        chain.push(latest.clone());
        chain.sort_by_key(|run| run.ordinal);
        let mut items = Vec::new();
        for run in &chain {
            items.extend(view.run_items_of_type(&thread.id, &run.id, "error")?);
        }
        let reset =
            thread_state::usage_limit_recovery_reset_at(&latest, &chain, &items).or_else(|| {
                thread_state::latest_root_provider_failure(&latest, &items)
                    .filter(|failure| {
                        failure.class == OrchestrationV2ProviderFailureClass::UsageLimit
                    })
                    .and_then(|failure| failure.reset_at.clone().flatten())
            });
        if let Some(reset) = reset
            && DateTimeUtc::parse(&reset).is_some()
            && recovery
                .as_ref()
                .is_none_or(|recovery| recovery.run_id != latest.id || recovery.reset_at != reset)
        {
            recovery = Some(OrchestrationV2LimitRecovery {
                request_id: None,
                run_id: latest.id.clone(),
                reset_at: reset,
                auto_resume: false,
                snooze: Some(false),
            });
        }
    }
    let Some(mut recovery) =
        recovery.filter(|next| Some(next) != stored.as_ref() || next.auto_resume)
    else {
        return Ok(());
    };
    recovery.auto_resume = false;
    recovery.request_id = Some(command_id.clone());
    thread.limit_recovery = Some(Some(recovery));
    thread.updated_at = now;
    update_thread(plan, ThreadEvent::ThreadMetadataUpdated, thread, None)
}

/// Stop ends the pull request watches, which would wake the agent again.
fn stop_watches(
    plan: &mut PlanBuilder<'_>,
    thread: &vanish_contracts::OrchestrationV2AppThread,
    now: DateTimeUtc,
) -> Result<(), Error> {
    let watched = thread
        .pull_requests
        .iter()
        .flatten()
        .any(|link| link.watch.is_some());
    if !watched {
        return Ok(());
    }
    let mut updated = thread.clone();
    for link in updated.pull_requests.iter_mut().flatten() {
        if let Some(mut watch) = link.watch.take() {
            watch.stopped_at = Some(now.to_string());
            link.ended_watch = Some(watch);
        }
    }
    let instance = thread.provider_instance_id.clone();
    update_thread(
        plan,
        ThreadEvent::ThreadPullRequestSynced,
        &updated,
        Some(&instance),
    )
}

fn cancel_link_requests(
    plan: &mut PlanBuilder<'_>,
    thread_id: &vanish_contracts::ThreadId,
    now: DateTimeUtc,
) -> Result<(), Error> {
    for item in interrupt::open_items(plan, thread_id, &["link_request"])? {
        let OrchestrationV2TurnItem::LinkRequest(mut card) = item else {
            continue;
        };
        if card.status != ItemStatus::Waiting || card.link_status != LinkStatus::Pending {
            continue;
        }
        card.status = ItemStatus::Cancelled;
        card.link_status = LinkStatus::Cancelled;
        card.completed_at = Some(now);
        card.updated_at = now;
        let mut meta = plan.meta(thread_id)?;
        if let Some(run_id) = &card.run_id {
            meta = meta.run(run_id);
        }
        if let Some(node_id) = &card.node_id {
            meta = meta.node(node_id);
        }
        plan.push(
            meta,
            EventBody::TurnItemUpdated(Box::new(OrchestrationV2TurnItem::LinkRequest(card))),
        );
    }
    Ok(())
}
