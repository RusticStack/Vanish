//! Settle, auto settle and snooze.

use std::time::Duration;

use vanish_contracts::{
    DateTimeUtc, OrchestrationV2Actor, OrchestrationV2AppThread,
    OrchestrationV2AppThreadSettledOverride as Settled, OrchestrationV2Command,
    OrchestrationV2CommandThreadAutoSettle, OrchestrationV2ConversationMessage,
    OrchestrationV2DelegatedCompletionCohortDisposition as Disposition,
    OrchestrationV2DomainEventThreadArchivedType as ThreadEvent,
    OrchestrationV2LatestVisibleMessageSummaryRole as Role,
    OrchestrationV2PendingRuntimeRequestSummaryKind as RequestKind,
    OrchestrationV2ProviderFailureClass as FailureClass, OrchestrationV2ProviderTurn,
    OrchestrationV2Run, OrchestrationV2RunStatus as RunStatus, OrchestrationV2SubagentOrigin,
    OrchestrationV2TurnItem, OrchestrationV2TurnItemStatus as ItemStatus, RunId, ThreadId,
    ThreadSnoozeNews,
};

use super::background::Background;
use super::delegation::Disposal;
use super::limit_recovery::{self, Step};
use super::metadata::{put_away_watches, resume_watches};
use super::pull_requests::{asleep_until_change, has_unfinished};
use super::thread_change::Change;
use super::{PlanBuilder, delegation, queue, requests, thread_state};
use crate::model::{Command, EffectStatus, Error, ServerCommand};
use crate::recovery::notes;
use crate::store::reads;

/// The end of a run starts or holds the queue just after it. Settling within this time could
/// cancel a wake that was about to start.
const QUEUED_TURN_START_GRACE: Duration = Duration::from_secs(2 * 60);

pub(super) fn decide(plan: &mut PlanBuilder<'_>, command: &Command) -> Result<(), Error> {
    let client = match command {
        Command::Client(client) => client,
        Command::Server(server) => {
            return match server.as_ref() {
                ServerCommand::ThreadPullRequestSnoozeEnd { news, .. } => {
                    end_pull_request_snooze(plan, &Change::of(plan, command)?, news)
                }
                _ => Ok(()),
            };
        }
    };
    let now = plan.decision().now;
    let change = Change::of(plan, command)?;
    if let OrchestrationV2Command::ThreadAutoSettle(command) = client.as_ref() {
        return auto_settle(plan, change, command);
    }
    change.ensure_not_archived()?;
    let mut thread = (*change.thread).clone();
    let kind = match client.as_ref() {
        OrchestrationV2Command::ThreadSettle(command) => {
            check_run(
                plan,
                &change,
                command.expected_latest_run_id.as_ref(),
                command.expected_no_runs,
                "settlement",
            )?;
            return settle(plan, &change, command.settled_at, false);
        }
        OrchestrationV2Command::ThreadUnsettle(command) => {
            let restored = match &command.restore_unsettled_at {
                None => Some(now),
                Some(None) => None,
                Some(Some(at)) => Some(DateTimeUtc::parse(at).ok_or_else(|| {
                    change.refuse_thread(&format!("unsettle anchor {at} is not a valid time."))
                })?),
            };
            if thread.settled_override == Some(Settled::Active) {
                thread.unsettled_at = Some(thread.unsettled_at.flatten());
            } else {
                thread.settled_override = Some(Settled::Active);
                thread.unsettled_at = Some(restored);
                thread.updated_at = now;
            }
            thread.settled_at = None;
            resume_watches(&mut thread);
            ThreadEvent::ThreadUnsettled
        }
        OrchestrationV2Command::ThreadSnooze(command) => {
            check_run(
                plan,
                &change,
                command.expected_latest_run_id.as_ref(),
                command.expected_no_runs,
                "snoozing",
            )?;
            let until = DateTimeUtc::parse(&command.snoozed_until)
                .filter(|until| *until > now)
                .ok_or_else(|| {
                    change.refuse_thread(&format!(
                        "snooze wake time {} is not in the future.",
                        command.snoozed_until
                    ))
                })?;
            if let Some(blocker) = snooze_blocker(plan, &change.thread_id)? {
                return Err(change.refuse_thread(&format!("{blocker} and cannot be snoozed.")));
            }
            thread.snoozed_until = Some(Some(until));
            thread.snoozed_at = Some(Some(now));
            if asleep_until_change(&thread).is_some() && !has_unfinished(&thread) {
                return Err(change.refuse_thread("has no open pull request to wait for."));
            }
            thread.limit_recovery = Some(thread.limit_recovery.flatten().map(|mut recovery| {
                recovery.snooze = Some(false);
                recovery
            }));
            thread.updated_at = now;
            ThreadEvent::ThreadSnoozed
        }
        OrchestrationV2Command::ThreadUnsnooze(_) => {
            if thread.snoozed_until.flatten().is_some() {
                thread.last_snooze_wake_at = Some(Some(now));
                thread.updated_at = now;
            }
            thread.snoozed_until = Some(None);
            thread.snoozed_at = Some(None);
            ThreadEvent::ThreadUnsnoozed
        }
        OrchestrationV2Command::ThreadAutoSettleSet(command) => {
            let disabled_at = thread.auto_settle_disabled_at.flatten();
            if command.enabled != disabled_at.is_none() {
                thread.updated_at = now;
            }
            thread.auto_settle_disabled_at =
                Some((!command.enabled).then(|| disabled_at.unwrap_or(now)));
            ThreadEvent::ThreadAutoSettleSet
        }
        _ => return Ok(()),
    };
    change.commit(plan, kind, thread)
}

/// The snooze ends now, as one whose time has come. No event when the thread is awake already.
fn end_pull_request_snooze(
    plan: &mut PlanBuilder<'_>,
    change: &Change,
    news: &str,
) -> Result<(), Error> {
    if asleep_until_change(&change.thread).is_none() {
        return Ok(());
    }
    let now = plan.decision().now;
    let mut thread = (*change.thread).clone();
    thread.snoozed_until = Some(Some(now));
    thread.snooze_news = Some(Some(ThreadSnoozeNews {
        at: now,
        text: news.to_owned(),
    }));
    thread.updated_at = now;
    change.commit(plan, ThreadEvent::ThreadUnsnoozed, thread)
}

fn queued_message_of(
    plan: &PlanBuilder<'_>,
    run: &OrchestrationV2Run,
) -> Result<Option<OrchestrationV2ConversationMessage>, Error> {
    plan.decision().view.message(&run.user_message_id)
}

/// Whether an app event, a task or a schedule sent the message.
fn is_wake(message: &OrchestrationV2ConversationMessage) -> bool {
    message.notification.is_some()
        || message.delegated_completion.is_some()
        || message.scheduled_task_id.is_some()
}

/// Why a thread cannot sleep: something in it needs the user or is about to run.
pub(super) fn snooze_blocker(
    plan: &PlanBuilder<'_>,
    thread_id: &ThreadId,
) -> Result<Option<&'static str>, Error> {
    let view = plan.decision().view;
    if reads::pending_runtime_requests(view.conn(), thread_id)?
        .iter()
        .any(|request| request.kind != RequestKind::UserInput)
    {
        return Ok(Some("has a pending approval"));
    }
    let mut waiting = Vec::new();
    for run in view.live_runs(thread_id)? {
        if run.status == RunStatus::Queued
            && !queued_message_of(plan, &run)?.as_ref().is_some_and(is_wake)
        {
            waiting.push(run);
        }
    }
    if waiting.is_empty() {
        return Ok(None);
    }
    // Work behind a usage limit cannot start before the reset or until the user acts.
    let latest = limit_recovery::latest_executed_run(view.conn(), thread_id)?;
    if let Some(latest) = latest.filter(|run| run.status == RunStatus::Failed)
        && waiting
            .iter()
            .all(|run| run.provider_instance_id == latest.provider_instance_id)
    {
        let sessions = view.provider_sessions(thread_id)?;
        let mut session_error = None;
        let mut updated_at = None;
        for session in sessions.iter() {
            if session.provider_instance_id == latest.provider_instance_id
                && updated_at.is_none_or(|at| session.updated_at > at)
            {
                updated_at = Some(session.updated_at);
                session_error = session.last_error.as_deref();
            }
        }
        let errors = view.run_items_of_type(thread_id, &latest.id, "error")?;
        let latest = std::slice::from_ref(&latest);
        if thread_state::usage_limit_blocked_run(latest, &errors, session_error).is_some() {
            return Ok(None);
        }
    }
    Ok(Some("has a queued run"))
}

/// An offline choice can reach the server after another device has already finished a turn.
fn check_run(
    plan: &PlanBuilder<'_>,
    change: &Change,
    expected: Option<&RunId>,
    empty: Option<bool>,
    action: &str,
) -> Result<(), Error> {
    if expected.is_some() || empty == Some(true) {
        let latest = plan.decision().view.newest_run(&change.thread_id)?;
        if latest.as_ref().map(|run| &run.id) != expected
            || (empty == Some(true) && latest.is_some())
        {
            return Err(change.refuse(format!("The thread received another run before {action}.")));
        }
    }
    Ok(())
}

/// Settles a thread that has nothing left to do. Its message questions are closed, its queued
/// wakes are cancelled and its sessions end.
fn settle(
    plan: &mut PlanBuilder<'_>,
    change: &Change,
    settled_at: Option<DateTimeUtc>,
    automatic: bool,
) -> Result<(), Error> {
    let view = plan.decision().view;
    let now = plan.decision().now;
    let thread_id = &change.thread_id;
    let mut wakes = Vec::new();
    let mut user_queued = false;
    let mut running = false;
    for run in view.live_runs(thread_id)? {
        if run.status != RunStatus::Queued {
            running = true;
            continue;
        }
        let message = queued_message_of(plan, &run)?;
        match message.filter(|message| {
            message.role == Role::User
                && (message.created_by != OrchestrationV2Actor::User || is_wake(message))
        }) {
            Some(message) => wakes.push((run, message)),
            None => user_queued = true,
        }
    }
    let pending = reads::pending_runtime_requests(view.conn(), thread_id)?;
    let blocker = if !pending.iter().all(requests::is_message_question) {
        Some("is waiting on an approval or question. Answer it before settling.")
    } else if running {
        Some("is still running. Stop it before settling.")
    } else if user_queued {
        Some("has a queued message. Send it or remove it from the queue before settling.")
    } else if session_work_holds(plan, change)? {
        Some(
            "is still running background agents or commands, and settling would end them. Wait for them to finish, or press Stop, then settle.",
        )
    } else {
        None
    };
    if let Some(blocker) = blocker {
        return Err(change.refuse_thread(blocker));
    }
    if automatic && delegate_command_holds(plan, &change.thread)? {
        return Err(change.refuse("The delegate still has a running background command."));
    }
    let sessions = change.live_sessions(plan)?;

    for request in &pending {
        requests::cancel(plan, &change.command_id, thread_id, &request.id)?;
    }
    for (run, message) in &wakes {
        // The whole cohort of a wake ends, so that a late result of another task cannot bring
        // the thread back.
        if let Some(completion) = &message.delegated_completion {
            delegation::dispose_completion_cohort(
                plan,
                &Disposal {
                    thread_id,
                    parent_run_id: &completion.parent_run_id,
                    disposition: Disposition::Disposed,
                    cancel_queued_delivery: false,
                    interrupted_wake_task_ids: None,
                    interrupted_run_id: None,
                },
            )?;
        }
        queue::cancel_queued_run(plan, thread_id, &run.id)?;
    }
    change.commit(
        plan,
        ThreadEvent::ThreadSettled,
        settled(&change.thread, settled_at, now),
    )?;
    change.detach(plan, &sessions, "Thread settled.", false)
}

fn settled(
    thread: &OrchestrationV2AppThread,
    settled_at: Option<DateTimeUtc>,
    now: DateTimeUtc,
) -> OrchestrationV2AppThread {
    let mut thread = thread.clone();
    let already = thread.settled_override == Some(Settled::Settled)
        && thread.settled_at.is_some()
        && thread.pinned_at.flatten().is_none();
    if !already {
        thread.settled_at = Some(settled_at.unwrap_or(now));
    }
    if !already || thread.snoozed_until.flatten().is_some() || thread.snoozed_at.flatten().is_some()
    {
        thread.updated_at = now;
    }
    thread.settled_override = Some(Settled::Settled);
    // A settled thread refuses recovery, so an armed resume would stay hidden.
    if let Some(Some(recovery)) = &mut thread.limit_recovery {
        recovery.auto_resume = false;
        recovery.snooze = Some(false);
    }
    put_away_watches(&mut thread, now);
    // The time a thread was reopened still places its group, unless a later drag placed it.
    thread.unsettled_at = Some(
        thread
            .unsettled_at
            .flatten()
            .filter(|_| thread.active_order_key.as_ref().is_none_or(Option::is_none)),
    );
    thread.pinned_at = Some(None);
    thread.pin_order_key = Some(None);
    thread.active_order_key = Some(None);
    thread.active_order_at = Some(None);
    thread.snoozed_until = Some(None);
    thread.snoozed_at = Some(None);
    thread
}

/// Whether work runs inside the thread's session that ends with it. Delegated tasks run in their
/// own threads.
fn session_work_holds(plan: &PlanBuilder<'_>, change: &Change) -> Result<bool, Error> {
    let view = plan.decision().view;
    let thread_id = &change.thread_id;
    let latest = view.latest_unqueued_run(thread_id)?;
    let items = delegation::open_background_items(plan, thread_id)?;
    let items: Vec<&OrchestrationV2TurnItem> = items
        .iter()
        .filter(|item| {
            !matches!(item, OrchestrationV2TurnItem::Subagent(item)
                if item.origin == OrchestrationV2SubagentOrigin::AppOwned)
        })
        .collect();
    // The runs only tell which items were rewound.
    let mut runs: Vec<OrchestrationV2Run> = Vec::new();
    for item in &items {
        use super::items::TurnItemExt as _;
        if let Some(run_id) = item.item_run_id()
            && runs.iter().all(|run| run.id != *run_id)
            && let Some(run) = view.run(thread_id, run_id)?
        {
            runs.push(run);
        }
    }
    Ok(Background {
        latest_run: latest.as_ref(),
        has_active_run: false,
        runs: &runs,
        provider_threads: &view.provider_threads(thread_id)?,
        active_provider_thread_id: change.thread.active_provider_thread_id.as_ref(),
        items: &items,
        pull_requests: &[],
    }
    .holds_completion())
}

fn is_delegate(thread: &OrchestrationV2AppThread) -> bool {
    thread_state::is_delegated_app_thread(thread)
        && !thread_state::is_native_subagent_thread(thread)
}

/// Whether a command a delegate left behind still runs in a session that idles out soon.
fn delegate_command_holds(
    plan: &PlanBuilder<'_>,
    thread: &OrchestrationV2AppThread,
) -> Result<bool, Error> {
    let decision = plan.decision();
    if !is_delegate(thread) {
        return Ok(false);
    }
    let owner = match &thread.active_provider_thread_id {
        Some(id) => reads::provider_thread(decision.view.conn(), id)?,
        None => None,
    };
    let Some(owner) = owner else {
        return Ok(false);
    };
    let runs_command = delegation::open_background_items(plan, &thread.id)?
        .iter()
        .any(|item| {
            matches!(item, OrchestrationV2TurnItem::CommandExecution(item)
                if item.status == ItemStatus::Running
                    && item.provider_thread_id.as_ref() == Some(&owner.id))
        });
    let session = owner
        .provider_session_id
        .as_ref()
        .and_then(|id| decision.facts.sessions.get(id))
        .filter(|session| {
            runs_command
                && session.background_tasks_end_with_process
                && !session
                    .provider_session
                    .capabilities
                    .sessions
                    .supports_multiple_provider_threads_per_session
        });
    let Some((idle, command)) =
        session.and_then(|session| session.idle_timeout.zip(session.running_detached_command))
    else {
        return Ok(false);
    };
    let idle = i64::try_from(idle.as_millis()).unwrap_or(i64::MAX);
    let deadline = owner.updated_at.epoch_millis().saturating_add(idle);
    Ok(command && decision.now.epoch_millis() < deadline)
}

/// `thread.auto-settle`: what its sender saw may have changed, so everything is checked again.
fn auto_settle(
    plan: &mut PlanBuilder<'_>,
    mut change: Change,
    command: &OrchestrationV2CommandThreadAutoSettle,
) -> Result<(), Error> {
    let view = plan.decision().view;
    let now = plan.decision().now;
    let thread_id = change.thread_id.clone();
    let thread = &change.thread;
    let sleeps = thread
        .snoozed_until
        .flatten()
        .is_some_and(|until| until > now);
    let kept_active = thread.settled_override == Some(Settled::Active)
        && (command.settled_at.is_none() || !sleeps);
    if change.is_settled() || kept_active || thread.updated_at > command.snapshot_at {
        return Err(change.refuse_thread("changed before automatic settlement."));
    }
    if !reads::pending_runtime_requests(view.conn(), &thread_id)?.is_empty() {
        return Err(change.refuse("The thread is waiting for a runtime request."));
    }
    if let Some(latest) = limit_recovery::latest_executed_run(view.conn(), &thread_id)? {
        if restart_holds(plan, &thread_id, &latest)? {
            return Err(change.refuse("The thread is waiting for a restart continuation."));
        }
        if thread_state::is_delegated_app_thread(thread)
            && awaits_limit_reset(plan, thread, &latest)?
        {
            return Err(change.refuse("The delegated thread is waiting for usage-limit recovery."));
        }
        if latest.completed_at.is_some_and(|at| is_recent(at, now))
            && view
                .live_runs(&thread_id)?
                .iter()
                .any(|run| run.status == RunStatus::Queued)
        {
            return Err(change.refuse_thread("has a queued run that may still start."));
        }
    }
    change.command_type = "thread.settle".to_owned();
    change.ensure_not_archived()?;
    settle(plan, &change, command.settled_at, true)
}

fn is_recent(at: DateTimeUtc, now: DateTimeUtc) -> bool {
    u128::from(now.epoch_millis().abs_diff(at.epoch_millis())) < QUEUED_TURN_START_GRACE.as_millis()
}

/// Whether the server still owes the run a continuation after a restart, or just failed to start
/// one and will try again.
fn restart_holds(
    plan: &PlanBuilder<'_>,
    thread_id: &ThreadId,
    latest: &OrchestrationV2Run,
) -> Result<bool, Error> {
    let view = plan.decision().view;
    // A continuation another restart cancelled before it started is not the latest that ran.
    let mut runs: Vec<OrchestrationV2Run> = view.bodies(
        "runs",
        "SELECT body FROM runs WHERE thread_id = ?1
           AND json_extract(body, '$.restartContinuationOfRunId') IS NOT NULL ORDER BY ordinal",
        [thread_id.as_str()],
    )?;
    if runs.iter().all(|run| run.id != latest.id) {
        runs.push(latest.clone());
    }
    let run = notes::latest_restart_continuation(&runs, latest);
    if let Some(effect) = view.effect(&format!("effect:restart-continuation:{}", run.id))? {
        return Ok(matches!(
            effect.status,
            EffectStatus::Pending | EffectStatus::Running
        ));
    }
    if run.status != RunStatus::Failed
        || run.restart_continuation_of_run_id.is_none()
        || !run
            .completed_at
            .is_some_and(|at| is_recent(at, plan.decision().now))
        || view.stop_reached(thread_id, &run.id)?
    {
        return Ok(false);
    }
    let mut turns: Vec<OrchestrationV2ProviderTurn> = Vec::new();
    for run in &runs {
        turns.extend(view.run_records::<OrchestrationV2ProviderTurn>(
            thread_id,
            "provider_turn",
            &run.id,
        )?);
    }
    let errors = view.run_items_of_type(thread_id, &run.id, "error")?;
    Ok(notes::continuation_start_retry_delay_ms(run, &runs, &turns, &errors).is_some())
}

/// Whether the reset of the usage limit that stopped the delegate will start it again.
fn awaits_limit_reset(
    plan: &PlanBuilder<'_>,
    thread: &OrchestrationV2AppThread,
    latest: &OrchestrationV2Run,
) -> Result<bool, Error> {
    let decision = plan.decision();
    let view = decision.view;
    if latest.status != RunStatus::Failed
        || latest.provider_instance_id != thread.provider_instance_id
    {
        return Ok(false);
    }
    let errors = view.run_items_of_type(&thread.id, &latest.id, "error")?;
    if thread_state::latest_root_provider_failure(latest, &errors)
        .is_none_or(|failure| failure.class != FailureClass::UsageLimit)
    {
        return Ok(false);
    }
    let settings = &decision.facts.settings;
    let options = limit_recovery::Options {
        auto_resume: settings.auto_resume_limited_threads,
        snooze: settings.snooze_limited_threads,
        include_pending_resumes: true,
    };
    let Some(candidate) =
        limit_recovery::candidate(view.conn(), &thread.id, options, decision.now)?
    else {
        return Ok(false);
    };
    let armed = candidate
        .thread
        .limit_recovery
        .iter()
        .flatten()
        .any(|recovery| {
            recovery.auto_resume
                && recovery.run_id == candidate.run.id
                && Some(&recovery.reset_at) == candidate.reset_at.as_ref()
        });
    if armed {
        return Ok(true);
    }
    match limit_recovery::step(
        &candidate,
        settings.auto_resume_limited_threads,
        settings.snooze_limited_threads,
        decision.now,
    ) {
        Some(Step::Arm { recovery, .. }) if recovery.auto_resume => {
            Ok(!view.stop_reached(&thread.id, &recovery.run_id)?)
        }
        _ => Ok(false),
    }
}
