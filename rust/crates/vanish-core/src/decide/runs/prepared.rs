//! A run that waits for its workspace: `prepared-run.progress`, `release`, `fail` and `retry`.

use vanish_contracts::{
    OrchestrationV2CommandPreparedRunFail, OrchestrationV2CommandPreparedRunProgress,
    OrchestrationV2CommandPreparedRunProgressPhase as Phase,
    OrchestrationV2CommandPreparedRunRelease, OrchestrationV2CommandPreparedRunRetry,
    OrchestrationV2ExecutionNode, OrchestrationV2ExecutionNodeStatus as NodeStatus,
    OrchestrationV2ProviderThread, OrchestrationV2Run, OrchestrationV2RunAttempt,
    OrchestrationV2RunAttemptStatus as AttemptStatus, OrchestrationV2RunStatus as RunStatus,
    OrchestrationV2ThreadHandoff, OrchestrationV2ThreadLaunchWorkspaceStrategy as Workspace,
    OrchestrationV2TurnItem, OrchestrationV2TurnItemCommandExecution,
    OrchestrationV2TurnItemError, OrchestrationV2TurnItemStatus as ItemStatus, CommandId, RunId,
    ThreadId, lit,
};

use super::root_run_scope;
use crate::decide::items::TurnItemExt as _;
use crate::decide::messages::{WORKSPACE_PREPARATION_INPUT, is_active};
use crate::decide::{PlanBuilder, limit_recovery, policy};
use crate::ids::turn_item_from_provider_item;
use crate::model::{EffectRequest, Error, EventBody, EventMeta};

const FAILURE_CODE: &str = "workspace_preparation_failed";

/// The records of a run whose workspace is being prepared (`preparedRunState`).
struct Prepared {
    run: OrchestrationV2Run,
    attempt: OrchestrationV2RunAttempt,
    root: OrchestrationV2ExecutionNode,
    provider_thread: OrchestrationV2ProviderThread,
    item: OrchestrationV2TurnItemCommandExecution,
}

impl Prepared {
    fn meta(&self, plan: &mut PlanBuilder<'_>) -> Result<EventMeta, Error> {
        Ok(plan
            .meta(&self.run.thread_id)?
            .run(&self.run.id)
            .node(&self.root.id)
            .instance(&self.run.provider_instance_id))
    }

    fn push_item(
        &self,
        plan: &mut PlanBuilder<'_>,
        item: OrchestrationV2TurnItem,
    ) -> Result<(), Error> {
        let meta = self.meta(plan)?;
        plan.push(meta, EventBody::TurnItemUpdated(Box::new(item)));
        Ok(())
    }

    fn command_item(
        item: OrchestrationV2TurnItemCommandExecution,
    ) -> OrchestrationV2TurnItem {
        OrchestrationV2TurnItem::CommandExecution(Box::new(item))
    }
}

/// `None` unless the run still waits for its workspace: `preparing`, or for a retry failed or
/// stopped.
fn state(
    plan: &PlanBuilder<'_>,
    thread_id: &ThreadId,
    run_id: &RunId,
    retry: bool,
) -> Result<Option<Prepared>, Error> {
    let view = plan.decision().view;
    if plan.thread(thread_id)?.is_none() {
        return Err(policy::thread_not_found(thread_id));
    }
    let Some(run) = view.run(thread_id, run_id)? else {
        return Ok(None);
    };
    let waiting = if retry {
        matches!(run.status, RunStatus::Failed | RunStatus::Interrupted)
    } else {
        run.status == RunStatus::Preparing
    };
    if !waiting {
        return Ok(None);
    }
    let (Some(attempt), Some(root), Some(provider_thread)) = (
        &run.active_attempt_id,
        &run.root_node_id,
        &run.provider_thread_id,
    ) else {
        return Ok(None);
    };
    let attempt = view.record("attempt", attempt.as_str())?;
    let root = view.record("node", root.as_str())?;
    let provider_thread = view.record("provider_thread", provider_thread.as_str())?;
    let item = view
        .run_items_of_type(thread_id, run_id, "command_execution")?
        .into_iter()
        .find_map(|item| match item {
            OrchestrationV2TurnItem::CommandExecution(item)
                if item.input == WORKSPACE_PREPARATION_INPUT =>
            {
                Some(*item)
            }
            _ => None,
        });
    Ok(match (attempt, root, provider_thread, item) {
        (Some(attempt), Some(root), Some(provider_thread), Some(item)) => Some(Prepared {
            run,
            attempt,
            root,
            provider_thread,
            item,
        }),
        _ => None,
    })
}

fn awaiting(
    plan: &PlanBuilder<'_>,
    command_id: &CommandId,
    command_type: &str,
    thread_id: &ThreadId,
    run_id: &RunId,
) -> Result<Prepared, Error> {
    state(plan, thread_id, run_id, false)?.ok_or_else(|| {
        policy::refused(
            command_id,
            command_type,
            format!("Run {run_id} is not awaiting workspace preparation."),
        )
    })
}

pub(super) fn progress(
    plan: &mut PlanBuilder<'_>,
    command: &OrchestrationV2CommandPreparedRunProgress,
) -> Result<(), Error> {
    let now = plan.decision().now;
    let prepared = awaiting(
        plan,
        &command.command_id,
        "prepared-run.progress",
        &command.thread_id,
        &command.run_id,
    )?;
    let mut item = prepared.item.clone();
    let title = if command.phase == Phase::Worktree {
        "Preparing worktree"
    } else {
        "Starting setup script"
    };
    item.title = Some(title.to_owned());
    item.updated_at = now;
    prepared.push_item(plan, Prepared::command_item(item))
}

/// The workspace is ready: the turn starts.
pub(super) fn release(
    plan: &mut PlanBuilder<'_>,
    command: &OrchestrationV2CommandPreparedRunRelease,
) -> Result<(), Error> {
    let now = plan.decision().now;
    let thread_id = &command.thread_id;
    let prepared = awaiting(
        plan,
        &command.command_id,
        "prepared-run.release",
        thread_id,
        &command.run_id,
    )?;
    let Some(thread) = plan.thread(thread_id)? else {
        return Err(policy::thread_not_found(thread_id));
    };
    let cwd = policy::checkpoint_cwd(plan.decision(), &thread, &prepared.run.model_selection)?
        .or_else(|| thread.worktree_path.clone())
        .ok_or_else(|| Error::Projection {
            thread_id: thread_id.clone(),
            cause: Some("the run has no directory".to_owned()),
        })?;
    let scope = root_run_scope(
        plan,
        thread_id,
        &prepared.run.id,
        &prepared.root.id,
        &prepared.provider_thread.id,
        cwd,
    );
    let scope_id = scope.id.clone();
    let meta = prepared.meta(plan)?;
    plan.push(meta, EventBody::CheckpointScopeCreated(Box::new(scope)));
    let mut root = prepared.root.clone();
    root.checkpoint_scope_id = Some(scope_id);
    let meta = prepared.meta(plan)?;
    plan.push(meta, EventBody::NodeUpdated(Box::new(root)));
    let mut item = prepared.item.clone();
    item.status = ItemStatus::Completed;
    item.title = Some("Workspace ready".to_owned());
    item.output = Some("Workspace preparation completed.".to_owned());
    item.exit_code = Some(0);
    item.completed_at = Some(now);
    item.updated_at = now;
    prepared.push_item(plan, Prepared::command_item(item))?;
    let mut run = prepared.run.clone();
    run.status = RunStatus::Starting;
    let meta = prepared.meta(plan)?;
    plan.push(meta, EventBody::RunUpdated(Box::new(run)));
    plan.effect(
        format!(
            "effect:{}:provider-turn.start:{}",
            command.command_id, prepared.run.id
        ),
        thread_id,
        EffectRequest::ProviderTurnStart {
            run_id: prepared.run.id.clone(),
        },
    );
    Ok(())
}

pub(super) fn fail(
    plan: &mut PlanBuilder<'_>,
    command: &OrchestrationV2CommandPreparedRunFail,
) -> Result<(), Error> {
    let now = plan.decision().now;
    let thread_id = &command.thread_id;
    let prepared = awaiting(
        plan,
        &command.command_id,
        "prepared-run.fail",
        thread_id,
        &command.run_id,
    )?;
    let mut attempt = prepared.attempt.clone();
    attempt.status = AttemptStatus::Failed;
    attempt.completed_at = Some(now);
    let meta = prepared.meta(plan)?;
    plan.push(meta, EventBody::RunAttemptUpdated(Box::new(attempt)));
    let mut root = prepared.root.clone();
    root.status = NodeStatus::Failed;
    root.completed_at = Some(now);
    let meta = prepared.meta(plan)?;
    plan.push(meta, EventBody::NodeUpdated(Box::new(root)));
    let mut item = prepared.item.clone();
    item.status = ItemStatus::Failed;
    item.title = Some("Workspace preparation failed".to_owned());
    item.output = Some(command.failure.message.clone());
    item.exit_code = Some(1);
    item.completed_at = Some(now);
    item.updated_at = now;
    prepared.push_item(plan, Prepared::command_item(item))?;
    let mut failure = command.failure.clone();
    failure.code = Some(FAILURE_CODE.to_owned());
    let error = OrchestrationV2TurnItem::Error(Box::new(OrchestrationV2TurnItemError {
        deferred_work: None,
        tool_non_execution_kind: None,
        tool_surface: None,
        tool_icon: None,
        tool_source: None,
        id: turn_item_from_provider_item(
            &prepared.provider_thread.driver,
            &format!("workspace-preparation-failure:{}", prepared.run.id),
        ),
        thread_id: thread_id.clone(),
        run_id: Some(prepared.run.id.clone()),
        node_id: Some(prepared.root.id.clone()),
        provider_thread_id: Some(prepared.provider_thread.id.clone()),
        provider_turn_id: None,
        native_item_ref: None,
        parent_item_id: None,
        ordinal: plan.next_turn_item_ordinal(thread_id)?,
        status: ItemStatus::Failed,
        title: Some("Workspace preparation failed".to_owned()),
        started_at: Some(now),
        completed_at: Some(now),
        updated_at: now,
        r#type: lit::Error,
        failure,
        retry: None,
    }));
    prepared.push_item(plan, error)?;
    let mut run = prepared.run.clone();
    run.status = RunStatus::Failed;
    run.completed_at = Some(now);
    let meta = prepared.meta(plan)?;
    plan.push(meta, EventBody::RunUpdated(Box::new(run)));
    Ok(())
}

/// Prepares the workspace of the same run again.
pub(super) fn retry(
    plan: &mut PlanBuilder<'_>,
    command: &OrchestrationV2CommandPreparedRunRetry,
) -> Result<(), Error> {
    let view = plan.decision().view;
    let now = plan.decision().now;
    let thread_id = &command.thread_id;
    let refused =
        |cause: String| policy::refused(&command.command_id, "prepared-run.retry", cause);
    if plan.decision().context.workspace_retry_stopped {
        return Err(refused("Workspace preparation retry was stopped.".to_owned()));
    }
    let Some(thread) = plan.thread(thread_id)? else {
        return Err(policy::thread_not_found(thread_id));
    };
    let moved = match &thread.handoff {
        Some(OrchestrationV2ThreadHandoff::Departing(handoff)) => Some((&handoff.label, false)),
        Some(OrchestrationV2ThreadHandoff::Departed(handoff)) => Some((&handoff.label, true)),
        _ => None,
    };
    if let Some((label, departed)) = moved {
        return Err(Error::ThreadMoved {
            command_id: command.command_id.clone(),
            thread_id: thread_id.clone(),
            label: label.clone(),
            departed,
        });
    }
    let nothing = || {
        refused(format!(
            "Run {} has no workspace preparation to retry.",
            command.run_id
        ))
    };
    let Some(prepared) = state(plan, thread_id, &command.run_id, true)? else {
        return Err(nothing());
    };
    let stopped = prepared.run.status == RunStatus::Interrupted;
    let failure_item = view
        .run_items_of_type(thread_id, &command.run_id, "error")?
        .into_iter()
        .find(|item| {
            matches!(item, OrchestrationV2TurnItem::Error(error)
                if error.status == ItemStatus::Failed
                    && error.failure.code.as_deref() == Some(FAILURE_CODE))
        });
    let retryable = match &prepared.run.workspace_preparation {
        None => false,
        Some(workspace) if stopped => {
            matches!(workspace, Workspace::Worktree(_))
                && prepared.run.started_at.is_none()
                && prepared.item.status == ItemStatus::Interrupted
        }
        Some(_) => failure_item.is_some(),
    };
    if !retryable || thread.archived_at.is_some() || thread.deleted_at.is_some() {
        return Err(nothing());
    }
    if view
        .live_runs(thread_id)?
        .iter()
        .any(|run| run.id != prepared.run.id && is_active(run))
    {
        return Err(refused("Another run is active on this thread.".to_owned()));
    }
    // Retry reuses the run, so an earlier Stop must stop applying to it.
    let mut cleared = Vec::new();
    if stopped {
        for kind in ["run_interrupt_request", "run_interrupt_result"] {
            cleared.extend(view.run_items_of_type(thread_id, &command.run_id, kind)?);
        }
    }
    cleared.extend(failure_item);
    cleared.sort_by_key(|item| item.item_ordinal());
    for mut item in cleared {
        item.set_status(ItemStatus::Cancelled, now);
        prepared.push_item(plan, item)?;
    }
    let mut item = prepared.item.clone();
    item.output = None;
    item.exit_code = None;
    item.output_indicates_failure = None;
    item.status = ItemStatus::Running;
    item.title = Some(WORKSPACE_PREPARATION_INPUT.to_owned());
    item.completed_at = None;
    item.updated_at = now;
    prepared.push_item(plan, Prepared::command_item(item))?;
    let mut attempt = prepared.attempt.clone();
    attempt.status = AttemptStatus::Pending;
    attempt.completed_at = None;
    let meta = prepared.meta(plan)?;
    plan.push(meta, EventBody::RunAttemptUpdated(Box::new(attempt)));
    let mut root = prepared.root.clone();
    root.status = NodeStatus::Pending;
    root.completed_at = None;
    let meta = prepared.meta(plan)?;
    plan.push(meta, EventBody::NodeUpdated(Box::new(root)));
    let mut run = prepared.run.clone();
    run.status = RunStatus::Preparing;
    run.completed_at = None;
    let meta = prepared.meta(plan)?;
    plan.push(meta, EventBody::RunUpdated(Box::new(run)));
    // Messages held by this preparation follow the run again. A later run's hold stays in place.
    let latest = limit_recovery::latest_executed_run(view.conn(), thread_id)?;
    if latest.is_none_or(|latest| latest.id != prepared.run.id) {
        return Ok(());
    }
    for mut run in view.live_runs(thread_id)? {
        if run.status != RunStatus::Queued || run.queue_held != Some(true) {
            continue;
        }
        let meta = plan
            .meta(thread_id)?
            .run(&run.id)
            .instance(&run.provider_instance_id);
        run.queue_held = Some(false);
        plan.push(meta, EventBody::RunUpdated(Box::new(run)));
    }
    Ok(())
}
