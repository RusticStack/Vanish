//! `thread.metadata.update`: title, branch, worktree, limit recovery and the linked pull request.

use vanish_contracts::{
    DateTimeUtc, MonitorNotificationSourcePullRequestSectionOutcome as Outcome,
    OrchestrationV2AppThread, OrchestrationV2AppThreadTitleRegeneration,
    OrchestrationV2CommandMessageDispatch as MessageDispatch,
    OrchestrationV2CommandThreadMetadataUpdate as Update,
    OrchestrationV2CommandThreadMetadataUpdateContinuation as Continuation,
    OrchestrationV2CreationSource, OrchestrationV2DomainEventThreadArchivedType as ThreadEvent,
    OrchestrationV2LimitRecovery, OrchestrationV2LimitRecoveryUpdate, OrchestrationV2Notification,
    OrchestrationV2NotificationSource, OrchestrationV2ProviderSession,
    OrchestrationV2RunStatus as RunStatus, SystemNotificationSource, lit,
};

use super::apply_title;
use super::pull_requests::replace_legacy;
use crate::decide::thread_change::{Change, queued_message};
use crate::decide::{PlanBuilder, delegation, limit_recovery, messages, thread_state};
use crate::model::{EffectRequest, Error, TitleKind};
use crate::store::reads;

pub(super) fn update(
    plan: &mut PlanBuilder<'_>,
    change: &Change,
    command: &Update,
) -> Result<(), Error> {
    // A workspace change ends the session, which can end the calling run at once. Its follow-up
    // goes with the change: sent later, a task could report its result before it exists.
    let continuation = continuation(plan, change, command)?;
    if continuation.is_some() {
        if thread_state::is_native_subagent_thread(&change.thread) {
            return Err(Error::SubagentThreadReadOnly {
                command_id: change.command_id.clone(),
                thread_id: change.thread_id.clone(),
            });
        }
        change.ensure_not_moved()?;
    }
    ensure_expected(plan, change, command)?;
    let sessions = replaced_sessions(plan, change, command)?;
    if let Some(Some(recovery)) = &command.limit_recovery {
        ensure_limited(plan, change, recovery)?;
    }

    let thread = updated(change, command, plan.decision().now);
    let title = thread.title.clone();
    change.commit(plan, ThreadEvent::ThreadMetadataUpdated, thread)?;
    apply_title(plan, change, title);
    if command.regenerate_title == Some(true) {
        change.effect(
            plan,
            "thread-title.generate",
            EffectRequest::ThreadTitleGenerate {
                kind: TitleKind::Regenerate,
            },
        );
    }
    change.detach(plan, &sessions, "Workspace changed.", false)?;
    if let Some(message) = continuation {
        messages::send(plan, &message, false)?;
        delegation::record_followup(plan, &message)?;
    }
    Ok(())
}

/// The message that lets the calling agent go on in its new worktree.
fn continuation(
    plan: &PlanBuilder<'_>,
    change: &Change,
    command: &Update,
) -> Result<Option<MessageDispatch>, Error> {
    let message = |id: &vanish_contracts::MessageId, text: &str| {
        queued_message(
            &change.command_id,
            &change.thread_id,
            id.clone(),
            text.to_owned(),
        )
    };
    let resume = match &command.continuation {
        None => return Ok(None),
        Some(Continuation::Text(text)) => {
            let mut message = message(&text.message_id, &text.text);
            message.creation_source = OrchestrationV2CreationSource::Mcp;
            return Ok(Some(message));
        }
        Some(Continuation::ResumeRunId(resume)) => resume,
    };
    let view = plan.decision().view;
    let active = view
        .live_runs(&change.thread_id)?
        .into_iter()
        .find(|run| run.status != RunStatus::Queued);
    let Some(run) = active else {
        return Ok(None);
    };
    // A late workspace change would end the session of the run that came after.
    if run.id != resume.resume_run_id {
        return Err(change.refuse("Another run took over the thread during the worktree handoff."));
    }
    if run.status != RunStatus::Running
        || run.provider_thread_id.is_none()
        || view.stop_reached(&change.thread_id, &run.id)?
    {
        return Ok(None);
    }
    let mut message = message(
        &resume.message_id,
        "Handoff succeeded. You're in the new worktree. If work remains, continue here. Otherwise, confirm the move and stop.",
    );
    message.sender_thread_id = Some(change.thread_id.clone());
    message.notification = Some(OrchestrationV2Notification {
        source: OrchestrationV2NotificationSource::System(SystemNotificationSource {
            kind: lit::System,
            launched_thread_id: None,
        }),
        source_run_id: Some(resume.resume_run_id.clone()),
        outcome: Outcome::Updated,
        summary: "Resumed thread".to_owned(),
        detail: None,
        threads: None,
    });
    message.model_selection = Some(run.model_selection);
    message.output_schema = run.output_schema;
    Ok(Some(message))
}

/// The thread must still be as the caller saw it.
fn ensure_expected(plan: &PlanBuilder<'_>, change: &Change, command: &Update) -> Result<(), Error> {
    let changed = |expected: &Option<Option<String>>, stored: &Option<String>| {
        expected.as_ref().is_some_and(|expected| expected != stored)
    };
    if changed(
        &command.expected_worktree_path,
        &change.thread.worktree_path,
    ) {
        return Err(
            change.refuse_thread("worktree changed before the metadata update could be applied.")
        );
    }
    if changed(&command.expected_branch, &change.thread.branch) {
        return Err(
            change.refuse_thread("branch changed before the metadata update could be applied.")
        );
    }
    let view = plan.decision().view;
    if command.expected_empty == Some(true)
        && (view.has_message(&change.thread_id)? || view.newest_run(&change.thread_id)?.is_some())
    {
        return Err(change.refuse_thread("is no longer empty."));
    }
    Ok(())
}

/// The sessions that run in the worktree the thread leaves.
fn replaced_sessions(
    plan: &PlanBuilder<'_>,
    change: &Change,
    command: &Update,
) -> Result<Vec<OrchestrationV2ProviderSession>, Error> {
    let moves = command
        .worktree_path
        .as_ref()
        .is_some_and(|path| *path != change.thread.worktree_path);
    if !moves {
        return Ok(Vec::new());
    }
    let sessions = change.live_sessions(plan)?;
    if sessions.is_empty() {
        return Ok(sessions);
    }
    // Only a handoff of the workspace ends its own caller's turn on purpose.
    let by_caller = command.expected_worktree_path.is_some() || command.continuation.is_some();
    if !by_caller
        && plan
            .decision()
            .view
            .live_runs(&change.thread_id)?
            .iter()
            .any(|run| matches!(run.status, RunStatus::Starting | RunStatus::Running))
    {
        return Err(
            change.refuse_thread("has an active turn. Stop the current turn to switch worktrees.")
        );
    }
    change.ensure_no_background_work(plan, &sessions)?;
    Ok(sessions)
}

/// Recovery can only be set for the usage limit that stopped the thread's last run.
fn ensure_limited(
    plan: &PlanBuilder<'_>,
    change: &Change,
    recovery: &OrchestrationV2LimitRecoveryUpdate,
) -> Result<(), Error> {
    let view = plan.decision().view;
    let reset = DateTimeUtc::parse(&recovery.reset_at);
    if recovery.snooze == Some(true) && reset.is_some_and(|reset| reset <= plan.decision().now) {
        return Err(change.refuse("The reset time has passed. Retry the thread manually."));
    }
    if change.is_settled() {
        return Err(change.refuse("The thread is settled. Un-settle it to resume at the reset."));
    }
    let mut current = false;
    if reset.is_some()
        && change.thread.archived_at.is_none()
        && let Some(run) = limit_recovery::latest_executed_run(view.conn(), &change.thread_id)?
        && run.id == recovery.run_id
    {
        // The backoff of a refused continuation counts the runs it continued.
        let mut items = view.run_items_of_type(&change.thread_id, &run.id, "error")?;
        let mut runs = vec![run];
        while runs.len() < 5
            && let Some(source) = runs
                .last()
                .and_then(|run| run.usage_limit_continuation_of_run_id.as_ref())
            && let Some(source) = view.run(&change.thread_id, source)?
        {
            items.extend(view.run_items_of_type(&change.thread_id, &source.id, "error")?);
            runs.push(source);
        }
        current = thread_state::usage_limit_blocked_run(&runs[..1], &items, None).is_some()
            && thread_state::usage_limit_recovery_reset_at(&runs[0], &runs, &items).as_ref()
                == Some(&recovery.reset_at)
            && reads::pending_runtime_requests(view.conn(), &change.thread_id)?.is_empty();
    }
    if current {
        return Ok(());
    }
    Err(change.refuse("The provider limit changed before recovery could be configured."))
}

fn updated(change: &Change, command: &Update, now: DateTimeUtc) -> OrchestrationV2AppThread {
    let mut thread = (*change.thread).clone();
    if let Some(title) = &command.title {
        thread.title.clone_from(title);
        thread.title_renamed = Some(true);
    }
    if let Some(recovery) = &command.limit_recovery {
        set_recovery(&mut thread, change, recovery.as_ref(), now);
    }
    if let Some(branch) = &command.branch {
        thread.branch.clone_from(branch);
    }
    if let Some(path) = &command.worktree_path {
        thread.worktree_path.clone_from(path);
    }
    if let Some(linked) = &command.linked_pull_request {
        replace_legacy(&mut thread, linked.as_ref(), now);
    }
    if command.regenerate_title == Some(true) {
        thread.title_regeneration = Some(Some(OrchestrationV2AppThreadTitleRegeneration {
            request_id: change.command_id.clone(),
            started_at: now,
        }));
    } else if command.regenerate_title == Some(false) || command.title.is_some() {
        thread.title_regeneration = Some(None);
    }
    thread.updated_at = now;
    thread
}

/// Sets what happens at the reset. With `snooze` the thread sleeps until then; taking it back
/// wakes the thread when it slept for that reset.
fn set_recovery(
    thread: &mut OrchestrationV2AppThread,
    change: &Change,
    update: Option<&OrchestrationV2LimitRecoveryUpdate>,
    now: DateTimeUtc,
) {
    let stored = thread.limit_recovery.take().flatten();
    let recovery = update.map(|update| {
        let same = stored
            .as_ref()
            .filter(|stored| stored.run_id == update.run_id && stored.reset_at == update.reset_at);
        OrchestrationV2LimitRecovery {
            request_id: Some(change.command_id.clone()),
            run_id: update.run_id.clone(),
            reset_at: update.reset_at.clone(),
            auto_resume: update
                .auto_resume
                .or(same.map(|same| same.auto_resume))
                .unwrap_or(false),
            snooze: Some(
                update
                    .snooze
                    .or(same.and_then(|same| same.snooze))
                    .unwrap_or(false),
            ),
        }
    });
    let sleeps_until = recovery
        .as_ref()
        .filter(|recovery| recovery.snooze == Some(true))
        .and_then(|recovery| DateTimeUtc::parse(&recovery.reset_at))
        .filter(|reset| *reset > now);
    let slept_for_reset = stored
        .filter(|stored| stored.snooze == Some(true))
        .and_then(|stored| DateTimeUtc::parse(&stored.reset_at))
        .is_some_and(|reset| thread.snoozed_until.flatten() == Some(reset));
    if sleeps_until.is_some() {
        thread.snoozed_until = Some(sleeps_until);
        // The update answers for the stopped run, whose failure must not wake the thread again.
        thread.snoozed_at = Some(Some(now));
    } else if slept_for_reset {
        thread.snoozed_until = Some(None);
        thread.snoozed_at = Some(None);
        thread.last_snooze_wake_at = Some(Some(now));
    }
    thread.limit_recovery = Some(recovery);
}
