//! `thread.delete` (`ThreadDeletion.ts`), for a thread and what works for it.

use vanish_contracts::{
    OrchestrationV2CommandThreadDelete, OrchestrationV2Command,
    OrchestrationV2DelegatedCompletionCohortDisposition as Disposition,
    OrchestrationV2DomainEventThreadArchivedType as ThreadEvent, OrchestrationV2ProviderSessionStatus,
    OrchestrationV2ProviderTurn, OrchestrationV2ProviderTurnStatus as TurnStatus,
    OrchestrationV2RunStatus as RunStatus, OrchestrationV2SubagentOrigin,
};

use super::archive::{cancel_attempts_and_nodes, cancel_runs, cascaded};
use crate::decide::delegation::{self, Disposal};
use crate::decide::thread_change::{Change, missing_thread};
use crate::decide::{PlanBuilder, requests};
use crate::model::{
    Command, EffectCancellation, EffectRequest, EffectType, Error, EventBody,
};
use crate::store::{attachments, reads};

const REASON: &str = "Thread deleted.";

pub(super) fn delete(
    plan: &mut PlanBuilder<'_>,
    command: &OrchestrationV2CommandThreadDelete,
) -> Result<(), Error> {
    let view = plan.decision().view;
    let thread_id = &command.thread_id;
    let thread = plan
        .thread(thread_id)?
        .ok_or_else(|| missing_thread(thread_id))?;
    // A message sent since the client looked keeps the thread.
    if command.only_if_unused == Some(true)
        && (view.has_message(thread_id)? || view.newest_run(thread_id, true)?.is_some())
    {
        return Ok(());
    }
    let change = Change {
        command_id: command.command_id.clone(),
        command_type: command.r#type.to_string(),
        thread_id: thread_id.clone(),
        thread,
    };
    delete_one(plan, &change)?;
    let command = Command::from(OrchestrationV2Command::ThreadDelete(command.clone()));
    let mut thread_ids = vec![thread_id.clone()];
    for id in &plan.decision().context.cascade {
        if let Some(change) = cascaded(plan, &command, "cascade", id)? {
            delete_one(plan, &change)?;
            thread_ids.push(id.clone());
        }
    }
    // A continuation would hold off the purge, a late title would bring text back, and a start
    // still opening its session would attach it after the detach above ran.
    plan.cancel_effects(EffectCancellation {
        thread_ids: Some(thread_ids),
        effect_types: vec![
            EffectType::ProviderRuntimeContinue,
            EffectType::ThreadTitleGenerate,
            EffectType::ProviderTurnStart,
            EffectType::ProviderTurnRestart,
            EffectType::ProviderThreadRollback,
        ],
        reason: REASON.to_owned(),
    });
    Ok(())
}

fn delete_one(plan: &mut PlanBuilder<'_>, change: &Change) -> Result<(), Error> {
    let view = plan.decision().view;
    let now = plan.decision().now;
    let thread_id = &change.thread_id;
    // The purge removes the finished runs; only live work needs an end first.
    let window = view.run_window(thread_id, &[])?;
    let runs: Vec<_> = window
        .iter()
        .filter(|run| {
            matches!(
                run.status,
                RunStatus::Preparing
                    | RunStatus::Queued
                    | RunStatus::Starting
                    | RunStatus::Running
                    | RunStatus::Waiting
            )
        })
        .cloned()
        .collect();
    let mut sessions = view.provider_sessions(thread_id)?.to_vec();
    // A session that failed can still own a process that runs.
    sessions.retain(|session| session.status != OrchestrationV2ProviderSessionStatus::Stopped);
    let attachment_ids = attachments::thread_attachment_ids(view.conn(), thread_id, false)?;

    let mut thread = (*change.thread).clone();
    thread.deleted_at = thread.deleted_at.or(Some(now));
    thread.title_regeneration = Some(None);
    thread.updated_at = now;
    change.commit(plan, ThreadEvent::ThreadDeleted, thread)?;

    cancel_runs(plan, thread_id, &runs)?;
    cancel_attempts_and_nodes(plan, thread_id, &runs)?;
    for run in &runs {
        for mut turn in
            view.run_records::<OrchestrationV2ProviderTurn>(thread_id, "provider_turn", &run.id)?
        {
            if !matches!(turn.status, TurnStatus::Pending | TurnStatus::Running) {
                continue;
            }
            turn.status = TurnStatus::Cancelled;
            turn.completed_at = Some(now);
            let meta = plan
                .meta(thread_id)?
                .run(&run.id)
                .node(&turn.node_id)
                .instance(&run.provider_instance_id);
            plan.push(meta, EventBody::ProviderTurnUpdated(Box::new(turn)));
        }
    }
    for request in reads::pending_runtime_requests(view.conn(), thread_id)? {
        requests::cancel_request(plan, thread_id, request, "The thread was deleted.")?;
    }
    for run in &window {
        let owes = run.delegated_completion.is_some()
            || view
                .run_subagents(thread_id, &run.id)?
                .iter()
                .any(|task| task.origin == OrchestrationV2SubagentOrigin::AppOwned);
        if owes {
            delegation::dispose_completion_cohort(
                plan,
                &Disposal {
                    thread_id,
                    parent_run_id: &run.id,
                    disposition: Disposition::Disposed,
                    cancel_queued_delivery: false,
                    interrupted_wake_task_ids: None,
                    interrupted_run_id: None,
                },
            )?;
        }
    }
    change.detach(plan, &sessions, REASON, true)?;
    change.effect(plan, "scheduled-tasks.cleanup", EffectRequest::ScheduledTasksCleanup);
    change.effect(plan, "terminal.cleanup", EffectRequest::TerminalCleanup);
    change.effect(plan, "preview.cleanup", EffectRequest::PreviewCleanup);
    if !attachment_ids.is_empty() {
        change.effect(
            plan,
            "attachment.cleanup",
            EffectRequest::AttachmentCleanup {
                attachment_ids,
                skip_referenced: None,
            },
        );
    }
    change.effect(plan, "thread-content.purge", EffectRequest::ThreadContentPurge);
    Ok(())
}
