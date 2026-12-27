//! `thread.group.set`. A thread that joins a sleeping group sleeps with it.

use vanish_contracts::{
    DateTimeUtc, OrchestrationV2CommandThreadGroupSet,
    OrchestrationV2DomainEventThreadArchivedType as ThreadEvent,
    OrchestrationV2PendingBackgroundTask as Task,
    OrchestrationV2PendingRuntimeRequestSummaryKind as RequestKind,
    OrchestrationV2ShellThreadStatus as ShellStatus, OrchestrationV2ThreadShell,
    ProjectIconOverride, ThreadGroup, UNTIL_PULL_REQUEST_CHANGES,
};

use crate::decide::pull_requests::has_unfinished;
use crate::decide::text::is_monogram;
use crate::decide::thread_change::Change;
use crate::decide::{PlanBuilder, settlement, thread_state};
use crate::model::Error;
use crate::read;

pub(super) fn set(
    plan: &mut PlanBuilder<'_>,
    change: &Change,
    command: &OrchestrationV2CommandThreadGroupSet,
) -> Result<(), Error> {
    // Clients hide groups while the setting is off. This refuses one that still writes.
    if !plan.decision().facts.settings.thread_groups_enabled {
        return Err(change.refuse(
            "Thread groups is off on this machine. Turn it on in its Settings → Threads.",
        ));
    }
    let stored = change.thread.group.clone().flatten();
    if let Some(expected) = &command.expected_group
        && !same_group(expected.as_ref(), stored.as_ref())
    {
        return Err(change.refuse("The thread group changed. Review its membership and try again."));
    }
    if let Some(ThreadGroup {
        icon: Some(ProjectIconOverride::Monogram(icon)),
        ..
    }) = &command.group
        && !is_monogram(&icon.text)
    {
        return Err(change.refuse("Group monograms must contain at most two characters."));
    }
    if command.group == stored {
        return Ok(());
    }
    let now = plan.decision().now;
    let joins = command
        .group
        .as_ref()
        .filter(|group| stored.as_ref().is_none_or(|stored| stored.id != group.id));
    let sleeps_until = match joins {
        Some(group) => joined_sleep(plan, change, group)?,
        None => None,
    };
    let mut thread = (*change.thread).clone();
    thread.group = Some(command.group.clone());
    if sleeps_until.is_some() {
        thread.snoozed_until = Some(sleeps_until);
        thread.snoozed_at = Some(Some(now));
        thread.limit_recovery = Some(thread.limit_recovery.flatten().map(|mut recovery| {
            recovery.snooze = Some(false);
            recovery
        }));
        thread.updated_at = now;
    }
    // A group is order and not activity.
    change.commit(plan, ThreadEvent::ThreadTagsUpdated, thread)
}

/// A client that knows no icons leaves them out, so only id and name are compared.
fn same_group(left: Option<&ThreadGroup>, right: Option<&ThreadGroup>) -> bool {
    left.map(|group| (&group.id, &group.name)) == right.map(|group| (&group.id, &group.name))
}

/// Until when the thread sleeps with the group it joins: when every listed thread of the group
/// sleeps, and nothing in this one needs the user.
fn joined_sleep(
    plan: &PlanBuilder<'_>,
    change: &Change,
    group: &ThreadGroup,
) -> Result<Option<DateTimeUtc>, Error> {
    let now = plan.decision().now;
    let thread = &change.thread;
    if thread.archived_at.is_some()
        || thread.pinned_at.flatten().is_some()
        || change.is_settled()
        || thread.settled_at.is_some()
        || thread
            .snoozed_until
            .flatten()
            .is_some_and(|until| until > now)
    {
        return Ok(None);
    }
    let view = plan.decision().view;
    let members: Vec<OrchestrationV2ThreadShell> = view.bodies(
        "shell",
        "SELECT s.body FROM threads t JOIN shell s ON s.thread_id = t.id
         WHERE t.deleted_at IS NULL AND t.archived_at IS NULL
           AND json_extract(t.body, '$.group.id') = ?1
           AND json_extract(t.body, '$.settledAt') IS NULL
           AND json_extract(t.body, '$.settledOverride') IS NOT 'settled'",
        [group.id.as_str()],
    )?;
    let mut latest = None;
    for member in members
        .iter()
        .filter(|member| thread_state::is_listed_lineage(&member.lineage))
    {
        if !sleeps(member, now) {
            return Ok(None);
        }
        latest = latest.max(member.snoozed_until.flatten());
    }
    if latest.is_none() {
        return Ok(None);
    }
    // Unlike a snooze the user picks, a join never hides a question or a failure.
    let quiet = read::thread_shell(view.conn(), &change.thread_id)?.is_some_and(|shell| {
        shell.pending_runtime_request.is_none()
            && shell.status != ShellStatus::Failed
            && !shell
                .pending_background_tasks
                .iter()
                .any(|task| needs_user(task).is_some())
    });
    let waits_for_nothing = latest
        .is_some_and(|until| until.epoch_millis() == UNTIL_PULL_REQUEST_CHANGES)
        && !has_unfinished(thread);
    if !quiet || waits_for_nothing || settlement::snooze_blocker(plan, &change.thread_id)?.is_some()
    {
        return Ok(None);
    }
    Ok(latest)
}

/// Whether the clients show the thread asleep: a new approval or question, a failure or a wait for
/// the user after the snooze wakes it.
fn sleeps(thread: &OrchestrationV2ThreadShell, now: DateTimeUtc) -> bool {
    if thread
        .snoozed_until
        .flatten()
        .is_none_or(|until| until <= now)
    {
        return false;
    }
    let since = thread.snoozed_at.flatten();
    let after = |at: DateTimeUtc| since.is_none_or(|since| at > since);
    let asks = thread
        .pending_runtime_request
        .as_ref()
        .is_some_and(|request| request.kind != RequestKind::UserInput || after(request.created_at));
    let failed = thread.status == ShellStatus::Failed
        && (since.is_none() || thread.latest_run_completed_at.flatten().is_some_and(after));
    let waits = thread
        .pending_background_tasks
        .iter()
        .filter_map(needs_user)
        .any(|at| at.and_then(DateTimeUtc::parse).is_none_or(after));
    !asks && !failed && !waits
}

/// For a task that waits for the user: since when, if it is known.
fn needs_user(task: &Task) -> Option<Option<&str>> {
    let (needs, at) = match task {
        Task::Command(task) => (task.needs_user_action, &task.needs_user_action_at),
        Task::Monitor(task) => (task.needs_user_action, &task.needs_user_action_at),
        Task::Subagent(task) => (task.needs_user_action, &task.needs_user_action_at),
        Task::BackgroundTask(task) => (task.needs_user_action, &task.needs_user_action_at),
    };
    needs.is_some().then_some(at.as_deref())
}
