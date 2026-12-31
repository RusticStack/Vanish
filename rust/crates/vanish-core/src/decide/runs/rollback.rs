//! `checkpoint.rollback` and `checkpoint.rollback.fail`.

use vanish_contracts::{
    CommandId, OrchestrationV2Checkpoint, OrchestrationV2CheckpointRollbackRequest,
    OrchestrationV2CheckpointScope, OrchestrationV2CheckpointScopeKind as ScopeKind,
    OrchestrationV2CheckpointStatus as Status, OrchestrationV2CommandCheckpointRollback,
    OrchestrationV2ContextHandoff, OrchestrationV2ContextHandoffDeliveryStatus as Delivery,
    OrchestrationV2ContextHandoffStatus as HandoffStatus,
    OrchestrationV2ContextHandoffStrategy as Strategy,
    OrchestrationV2DomainEventThreadArchivedType as ThreadEvent, OrchestrationV2ProviderThread,
    OrchestrationV2ProviderTurn, OrchestrationV2Run, OrchestrationV2RunAttempt,
    OrchestrationV2RunStatus as RunStatus, ThreadId,
};

use crate::decide::messages::update_thread;
use crate::decide::{PlanBuilder, policy, thread_state};
use crate::model::{EffectRequest, Error, EventBody};

const SHARED_WORKSPACE: &str = "File restore requires an isolated worktree. This workspace may contain changes from another thread or a side chat. Rewind the conversation without restoring files instead, or delete side chats you no longer need.";

/// A baseline a later run materialized has no snapshot that belongs to the kept run.
#[must_use]
pub fn is_intermediate_checkpoint_baseline(checkpoint: &OrchestrationV2Checkpoint) -> bool {
    checkpoint.app_run_ordinal.is_none()
        && checkpoint.run_id.is_none()
        && checkpoint.ordinal_within_scope > 0
}

/// The checkpoint a file rewind to run `target` restores a tracked repository to, given that
/// repository scope's checkpoints.
#[must_use]
pub fn repository_rewind_checkpoint<'a>(
    checkpoints: &[&'a OrchestrationV2Checkpoint],
    target: u64,
) -> Option<&'a OrchestrationV2Checkpoint> {
    // Its records are sparse: the first snapshot at or after the target is the target's own, or
    // the baseline taken before the first later run that changed the repository.
    let first = checkpoints
        .iter()
        .filter(|checkpoint| {
            checkpoint.status == Status::Ready && checkpoint.ordinal_within_scope >= target
        })
        .min_by_key(|checkpoint| checkpoint.ordinal_within_scope)
        .copied()?;
    // A later run's own checkpoint holds that run's changes, not the state before them.
    if first.ordinal_within_scope != target && first.run_id.is_some() {
        return None;
    }
    // A run whose snapshot failed in between may have changed the repository unrecorded.
    let unrecorded = checkpoints.iter().any(|checkpoint| {
        checkpoint.run_id.is_some()
            && matches!(checkpoint.status, Status::Error | Status::Missing)
            && checkpoint.ordinal_within_scope > target
            && checkpoint.ordinal_within_scope < first.ordinal_within_scope
    });
    (!unrecorded).then_some(first)
}

fn run_at(
    plan: &PlanBuilder<'_>,
    thread_id: &ThreadId,
    ordinal: u64,
) -> Result<Option<OrchestrationV2Run>, Error> {
    Ok(plan
        .decision()
        .view
        .bodies(
            "runs",
            "SELECT body FROM runs WHERE thread_id = ?1 AND ordinal = ?2",
            [thread_id.as_str(), ordinal.to_string().as_str()],
        )?
        .pop())
}

/// Whether the handoff that opened the run after `ordinal` can be taken back: the run failed
/// without a checkpoint on another provider thread, and its summary went in with the message.
fn rewinds_over_handoff(
    plan: &PlanBuilder<'_>,
    thread_id: &ThreadId,
    provider_thread: &OrchestrationV2ProviderThread,
    checkpoint: &OrchestrationV2Checkpoint,
    ordinal: u64,
) -> Result<bool, Error> {
    let view = plan.decision().view;
    let (Some(source), Some(destination)) = (
        run_at(plan, thread_id, ordinal)?,
        run_at(plan, thread_id, ordinal + 1)?,
    ) else {
        return Ok(false);
    };
    let Some(handoff_id) = destination
        .context_handoff_id
        .as_ref()
        .filter(|_| destination.root_node_id.as_ref() == Some(&checkpoint.node_id))
    else {
        return Ok(false);
    };
    let Some(handoff) =
        view.record::<OrchestrationV2ContextHandoff>("handoff", handoff_id.as_str())?
    else {
        return Ok(false);
    };
    let Some(source_thread) = &source.provider_thread_id else {
        return Ok(false);
    };
    Ok(source.status == RunStatus::Failed
        && source.checkpoint_id.is_none()
        && *source_thread != provider_thread.id
        && provider_thread.first_run_ordinal == Some(source.ordinal + 1)
        && handoff.to_provider_thread_id == provider_thread.id
        && handoff.from_provider_thread_ids.contains(source_thread)
        && handoff.covered_run_ordinals.to == source.ordinal
        && handoff.strategy == Strategy::FullThreadSummary
        && handoff.status == HandoffStatus::Ready
        && handoff
            .delivery
            .as_ref()
            .is_some_and(|delivery| delivery.status == Delivery::Inline))
}

pub(super) fn request(
    plan: &mut PlanBuilder<'_>,
    command: &OrchestrationV2CommandCheckpointRollback,
) -> Result<(), Error> {
    let view = plan.decision().view;
    let now = plan.decision().now;
    let thread_id = &command.thread_id;
    let command_id = &command.command_id;
    let refused = |cause: String| policy::refused(command_id, "checkpoint.rollback", cause);
    let Some(thread) = plan.thread(thread_id)? else {
        return Err(policy::thread_not_found(thread_id));
    };
    thread_state::ensure_not_moved(&thread, command_id)?;
    if thread.deleted_at.is_some() {
        return Err(refused(format!("Thread {thread_id} is deleted.")));
    }
    if thread.archived_at.is_some() {
        return Err(refused(format!("Thread {thread_id} is archived.")));
    }
    let provider_thread: Option<OrchestrationV2ProviderThread> =
        match &thread.active_provider_thread_id {
            Some(id) => view.record("provider_thread", id.as_str())?,
            None => None,
        };
    let Some(provider_thread) = provider_thread else {
        return Err(refused(
            "No active provider thread exists for rollback.".to_owned(),
        ));
    };
    if provider_thread.provider_session_id.is_none() {
        return Err(refused(format!(
            "Provider thread {} has no provider session.",
            provider_thread.id
        )));
    }
    let selection = &thread.model_selection;
    let capabilities = plan
        .decision()
        .facts
        .providers
        .get(&selection.instance_id)
        .and_then(|provider| provider.capabilities.as_deref())
        .ok_or_else(|| Error::ProviderAdapter {
            command_id: command_id.clone(),
            provider_instance_id: selection.instance_id.clone(),
            cause: None,
        })?;
    policy::ensure_rollback(&policy::Check {
        command_id,
        command_type: "checkpoint.rollback",
        provider_instance_id: &selection.instance_id,
        capabilities,
    })?;
    let target: Option<OrchestrationV2Checkpoint> =
        view.record("checkpoint", command.checkpoint_id.as_str())?;
    let Some(target) = target.filter(|target| target.thread_id == *thread_id) else {
        return Err(refused(format!(
            "Checkpoint {} was not found.",
            command.checkpoint_id
        )));
    };
    let intermediate = is_intermediate_checkpoint_baseline(&target);
    let ordinal = target
        .app_run_ordinal
        .unwrap_or(target.ordinal_within_scope);
    let restores_files = command.restore_files != Some(false);
    let scope: Option<OrchestrationV2CheckpointScope> =
        view.record("scope", target.scope_id.as_str())?;
    let scope = scope.filter(|scope| scope.thread_id == *thread_id);
    if intermediate {
        if restores_files {
            return Err(refused(
                "The preceding run has no file checkpoint. Rewind the conversation and keep file changes."
                    .to_owned(),
            ));
        }
        let handed = target.scope_id == command.scope_id
            && target.status != Status::Stale
            && provider_thread.provider_instance_id == selection.instance_id
            && scope
                .as_ref()
                .is_some_and(|scope| scope.kind == ScopeKind::RootRun)
            && rewinds_over_handoff(plan, thread_id, &provider_thread, &target, ordinal)?;
        if !handed {
            return Err(refused(
                "The provider conversation cannot be restored to the start of this handoff."
                    .to_owned(),
            ));
        }
    }
    // A task folder's linked project folder has no snapshot; its repositories can still restore.
    let mut restores_repositories = false;
    if restores_files
        && target.status == Status::Missing
        && thread.worktree_path.is_some()
        && plan.decision().context.restores_task_repositories
    {
        let checkpoints: Vec<OrchestrationV2Checkpoint> = view.bodies(
            "records",
            "SELECT body FROM records WHERE thread_id = ?1 AND kind = 'checkpoint'",
            [thread_id.as_str()],
        )?;
        let scopes: Vec<OrchestrationV2CheckpointScope> = view.bodies(
            "records",
            "SELECT body FROM records WHERE thread_id = ?1 AND kind = 'scope'",
            [thread_id.as_str()],
        )?;
        restores_repositories = scopes
            .iter()
            .filter(|scope| scope.repository_path.is_some())
            .any(|scope| {
                let own: Vec<_> = checkpoints
                    .iter()
                    .filter(|checkpoint| checkpoint.scope_id == scope.id)
                    .collect();
                repository_rewind_checkpoint(&own, ordinal).is_some()
            });
    }
    // Missing or failed snapshots otherwise support conversation rewind only.
    let usable = match target.status {
        Status::Ready => true,
        Status::Error => !restores_files,
        Status::Missing => !restores_files || restores_repositories,
        _ => false,
    };
    if !usable {
        return Err(refused(format!(
            "Checkpoint {} is {} and cannot be restored.",
            target.id,
            target.status.as_str()
        )));
    }
    let Some(scope) = scope else {
        return Err(refused(format!(
            "Checkpoint scope {} was not found.",
            target.scope_id
        )));
    };
    if scope.id != command.scope_id {
        return Err(refused(format!(
            "Checkpoint {} belongs to scope {}, not {}.",
            command.checkpoint_id, scope.id, command.scope_id
        )));
    }
    // A repository's checkpoints follow the thread's; they are not a place to rewind to.
    if scope.repository_path.is_some() {
        return Err(refused(format!(
            "Checkpoint {} belongs to a tracked repository; roll back to the thread's own checkpoint instead.",
            command.checkpoint_id
        )));
    }
    if restores_files && plan.decision().context.restore_shares_workspace {
        return Err(refused(SHARED_WORKSPACE.to_owned()));
    }
    if !intermediate && ordinal > 0 {
        let run = run_at(plan, thread_id, ordinal)?;
        let turn = match &run {
            Some(run) => {
                let turns: Vec<OrchestrationV2ProviderTurn> =
                    view.run_records(thread_id, "provider_turn", &run.id)?;
                let attempts: Vec<OrchestrationV2RunAttempt> =
                    view.run_records(thread_id, "attempt", &run.id)?;
                thread_state::provider_turn_for_run(&turns, &attempts, run).cloned()
            }
            None => None,
        };
        let turn = turn.filter(|_| run.is_some_and(|run| run.status != RunStatus::RolledBack));
        let Some(turn) = turn else {
            return Err(refused(format!(
                "Cannot roll back to checkpoint {}: its provider turn is unavailable.",
                target.id
            )));
        };
        if turn.provider_thread_id != provider_thread.id {
            return Err(refused(format!(
                "Cannot roll back provider thread {} to checkpoint {}: target provider turn {} belongs to provider thread {}.",
                provider_thread.id, target.id, turn.id, turn.provider_thread_id
            )));
        }
    }
    let mut updated = (*thread).clone();
    updated.rollback_request_id = Some(command_id.clone());
    updated.rollback_failure = Some(None);
    updated.rollback_unrestored = Some(None);
    updated.updated_at = now;
    let instance = thread.provider_instance_id.clone();
    update_thread(
        plan,
        ThreadEvent::ThreadMetadataUpdated,
        &updated,
        Some(&instance),
    )?;
    let meta = plan.meta(thread_id)?.instance(&selection.instance_id);
    plan.push(
        meta,
        EventBody::CheckpointRollbackRequested(Box::new(
            OrchestrationV2CheckpointRollbackRequest {
                scope_id: scope.id.clone(),
                checkpoint_id: target.id.clone(),
                requested_at: now,
            },
        )),
    );
    plan.effect(
        format!(
            "effect:{command_id}:provider-thread.rollback:{}:{}",
            provider_thread.id, target.id
        ),
        thread_id,
        EffectRequest::ProviderThreadRollback {
            restore_files: command.restore_files,
            provider_thread_id: provider_thread.id.clone(),
            checkpoint_id: target.id.clone(),
            scope_id: scope.id.clone(),
        },
    );
    Ok(())
}

pub(super) fn fail(
    plan: &mut PlanBuilder<'_>,
    command_id: &CommandId,
    thread_id: &ThreadId,
    request_id: &CommandId,
    message: &str,
) -> Result<(), Error> {
    let now = plan.decision().now;
    let Some(thread) = plan.thread(thread_id)? else {
        return Err(policy::thread_not_found(thread_id));
    };
    if thread.deleted_at.is_some() {
        return Ok(());
    }
    if thread.rollback_request_id.as_ref() != Some(request_id) {
        return Err(policy::refused(
            command_id,
            "checkpoint.rollback.fail",
            format!("Rollback {request_id} is no longer the thread's current rollback."),
        ));
    }
    let mut updated = (*thread).clone();
    updated.rollback_failure = Some(Some(
        vanish_contracts::OrchestrationV2AppThreadRollbackFailure {
            request_id: request_id.clone(),
            message: message.to_owned(),
        },
    ));
    updated.updated_at = now;
    let instance = thread.provider_instance_id.clone();
    update_thread(
        plan,
        ThreadEvent::ThreadMetadataUpdated,
        &updated,
        Some(&instance),
    )
}
