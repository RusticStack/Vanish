//! Fork and merge back (`dispatchThreadFork`, `dispatchThreadMergeBack`, `ThreadForkService.ts`).
//! Package D.

use vanish_contracts::{
    DateTimeUtc, OrchestrationV2AppThread, OrchestrationV2AppThreadForkedFrom as ForkedFrom,
    OrchestrationV2AppThreadForkedFromRun, OrchestrationV2AppThreadLineage,
    OrchestrationV2AppThreadLineageRelationshipToParent as Relationship, OrchestrationV2Checkpoint,
    OrchestrationV2Command as ClientCommand, OrchestrationV2CommandThreadFork,
    OrchestrationV2CommandThreadMergeBack, OrchestrationV2ContextSourcePoint,
    OrchestrationV2ContextTransfer as Transfer, OrchestrationV2ContextTransferStatus as Status,
    OrchestrationV2ContextTransferType as TransferType,
    OrchestrationV2DomainEventThreadArchivedType as ThreadEvent, OrchestrationV2NativeRefStrength,
    OrchestrationV2ProviderThread, OrchestrationV2ProviderTurn, OrchestrationV2Run,
    OrchestrationV2RunAttempt, OrchestrationV2RunStatus as RunStatus,
    OrchestrationV2ThreadForkSourcePoint as SourcePoint, ThreadGroup, ThreadId,
};

use super::thread_state;
use super::{PlanBuilder, policy, text};
use crate::model::{Command, Error, EventBody, IdRequest};
use crate::store::reads;

/// Longest name of a group made for a fork, in UTF-16 code units (`NAME_MAX_LENGTH`).
const GROUP_NAME_MAX: usize = 80;

/// Plans the commands [`super::decide`] sends here.
pub(super) fn decide(plan: &mut PlanBuilder<'_>, command: &Command) -> Result<(), Error> {
    match command {
        Command::Client(client) => match client.as_ref() {
            ClientCommand::ThreadFork(fork) => thread_fork(plan, fork),
            ClientCommand::ThreadMergeBack(merge) => merge_back(plan, merge),
            _ => Ok(()),
        },
        _ => Ok(()),
    }
}

fn projection_error(thread_id: &ThreadId, cause: impl ToString) -> Error {
    Error::Projection {
        thread_id: thread_id.clone(),
        cause: Some(cause.to_string()),
    }
}

fn read_thread(
    plan: &PlanBuilder<'_>,
    thread_id: &ThreadId,
) -> Result<std::rc::Rc<OrchestrationV2AppThread>, Error> {
    plan.thread(thread_id)?.ok_or_else(|| {
        projection_error(
            thread_id,
            format!("Thread {} was not found.", thread_id.as_str()),
        )
    })
}

/// The run a fork or merge back starts from (`runForSourcePoint`).
fn source_run(
    plan: &PlanBuilder<'_>,
    thread_id: &ThreadId,
    point: &SourcePoint,
) -> Result<Option<OrchestrationV2Run>, Error> {
    let view = plan.decision().view;
    let by_id = |run_id: &str| -> Result<Option<OrchestrationV2Run>, Error> {
        Ok(view
            .bodies(
                "runs",
                "SELECT body FROM runs WHERE id = ?1 AND thread_id = ?2",
                [run_id, thread_id.as_str()],
            )?
            .pop())
    };
    match point {
        SourcePoint::LatestStable(_) => Ok(view
            .bodies(
                "runs",
                "SELECT body FROM runs WHERE thread_id = ?1 AND status = 'completed'
                   AND json_extract(body, '$.checkpointId') IS NOT NULL
                 ORDER BY ordinal DESC LIMIT 1",
                [thread_id.as_str()],
            )?
            .pop()),
        SourcePoint::Run(point) => by_id(point.run_id.as_str()),
        SourcePoint::Checkpoint(point) => {
            let checkpoint = view
                .record::<OrchestrationV2Checkpoint>("checkpoint", point.checkpoint_id.as_str())?
                .filter(|checkpoint| checkpoint.thread_id == *thread_id);
            match checkpoint.and_then(|checkpoint| checkpoint.run_id) {
                Some(run_id) => by_id(run_id.as_str()),
                None => Ok(None),
            }
        }
    }
}

fn point_type(point: &SourcePoint) -> &'static str {
    match point {
        SourcePoint::LatestStable(_) => "latest_stable",
        SourcePoint::Run(_) => "run",
        SourcePoint::Checkpoint(_) => "checkpoint",
    }
}

/// The provider side of a source run.
struct SourceProvider {
    threads: std::rc::Rc<[OrchestrationV2ProviderThread]>,
    turns: Vec<OrchestrationV2ProviderTurn>,
    attempts: Vec<OrchestrationV2RunAttempt>,
}

impl SourceProvider {
    fn read(
        plan: &PlanBuilder<'_>,
        thread_id: &ThreadId,
        run: &OrchestrationV2Run,
    ) -> Result<Self, Error> {
        let view = plan.decision().view;
        Ok(Self {
            threads: view.provider_threads(thread_id)?,
            turns: view.run_records(thread_id, "provider_turn", &run.id)?,
            attempts: view.run_records(thread_id, "attempt", &run.id)?,
        })
    }

    fn thread(&self, run: &OrchestrationV2Run) -> Option<&OrchestrationV2ProviderThread> {
        thread_state::provider_thread_for_run(&self.threads, run)
    }

    fn source_point(
        &self,
        thread_id: &ThreadId,
        run: &OrchestrationV2Run,
    ) -> OrchestrationV2ContextSourcePoint {
        thread_state::context_source_point_for_run(
            thread_id,
            &self.threads,
            &self.turns,
            &self.attempts,
            run,
        )
    }
}

/// The name of a group made for a thread and its fork (`groupName`).
fn group_name(title: &str) -> String {
    let spaced: String = title
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let collapsed = text::collapse_whitespace(&spaced);
    let name = text::grapheme_prefix(&collapsed, GROUP_NAME_MAX).trim();
    if name.is_empty() {
        "Thread group".to_owned()
    } else {
        name.to_owned()
    }
}

/// Whether a thread is listed on its own, so it can share a group (`canShareGroup`).
fn can_share_group(thread: &OrchestrationV2AppThread) -> bool {
    thread_state::is_listed_lineage(&thread.lineage)
        && thread.delegated_from.is_none()
        && thread.workflow_run.is_none()
}

fn new_group(plan: &PlanBuilder<'_>, source: &OrchestrationV2AppThread) -> ThreadGroup {
    ThreadGroup {
        id: plan.allocate(IdRequest::ThreadGroup),
        name: group_name(&source.title),
        icon: None,
    }
}

/// The new thread of a fork (`ThreadForkService.plan`).
fn forked_thread(
    source: &OrchestrationV2AppThread,
    command: &OrchestrationV2CommandThreadFork,
    run: Option<&OrchestrationV2Run>,
    group: Option<ThreadGroup>,
    now: DateTimeUtc,
) -> OrchestrationV2AppThread {
    let side_chat = command.side_chat == Some(true);
    let mut thread = source.clone();
    // The remote parent delegated the source thread and an agent launched it, not its forks. Nor
    // is a fork a step of the run its source was one of, or part of its move or rewind.
    thread.delegated_from = None;
    thread.launched_from = None;
    thread.workflow_run = None;
    thread.handoff = None;
    thread.moved_subagent_branches = None;
    thread.rollback_request_id = None;
    thread.group = group.map(Some);
    // Pull request context follows the conversation; watches and review ownership stay.
    if let Some(links) = &mut thread.pull_requests {
        for link in links {
            link.watch = None;
            link.ended_watch = None;
            link.review_target = None;
        }
    }
    thread.created_by = command.created_by;
    thread.creation_source = command.creation_source;
    thread.id = command.target_thread_id.clone();
    thread.title = command
        .title
        .clone()
        .unwrap_or_else(|| format!("{} fork", source.title));
    // The source's title job and rename stay with the source thread.
    thread.title_regeneration = Some(None);
    thread.last_title_regeneration = Some(None);
    thread.title_renamed = Some(false);
    thread.active_provider_thread_id = None;
    thread.lineage = OrchestrationV2AppThreadLineage {
        parent_thread_id: Some(source.id.clone()),
        relationship_to_parent: Some(Relationship::Fork),
        root_thread_id: source.lineage.root_thread_id.clone(),
        side_chat: side_chat.then_some(true),
        side_chat_context_thread_id: if side_chat {
            None
        } else {
            thread_state::side_chat_context_thread_id(&source.lineage).cloned()
        },
        workflow_step: None,
    };
    thread.forked_from = run.map(|run| {
        ForkedFrom::Run(OrchestrationV2AppThreadForkedFromRun {
            r#type: Default::default(),
            thread_id: source.id.clone(),
            run_id: run.id.clone(),
        })
    });
    thread.created_at = now;
    thread.updated_at = now;
    thread.archived_at = None;
    thread.settled_override = None;
    thread.settled_at = None;
    thread.unsettled_at = Some(None);
    thread.snoozed_until = Some(None);
    thread.snoozed_at = Some(None);
    thread.last_snooze_wake_at = Some(None);
    thread.limit_recovery = Some(None);
    thread.rollback_failure = Some(None);
    thread.rollback_unrestored = Some(None);
    thread.pinned_at = Some(None);
    thread.pin_order_key = Some(None);
    thread.active_order_key = Some(None);
    thread.active_order_at = Some(None);
    thread.auto_settle_disabled_at = Some(None);
    thread.last_visited_at = None;
    // A fork is a new thread; it does not inherit how often the source was opened.
    thread.opens = Some(None);
    thread.deleted_at = None;
    thread
}

fn thread_fork(
    plan: &mut PlanBuilder<'_>,
    command: &OrchestrationV2CommandThreadFork,
) -> Result<(), Error> {
    let decision = plan.decision();
    let command_id = &command.command_id;
    let source_id = &command.source_thread_id;
    let target_id = &command.target_thread_id;
    let side_chat = command.side_chat == Some(true);
    let refuse = |cause: String| policy::refused(command_id, "thread.fork", cause);

    let source = read_thread(plan, source_id)?;
    // Read under the source's lock: the modes copied here are the ones checked.
    policy::ensure_within_mode_limit(
        decision,
        command_id,
        source_id,
        &source.runtime_mode,
        &source.interaction_mode,
    )?;
    let run = source_run(plan, source_id, &command.source_point)?;
    let deleted = source.deleted_at.is_some();
    // A live fork still shows its deleted source's responses, so they can be forked from there.
    if deleted {
        let shown = match &run {
            Some(run) if !side_chat => {
                reads::run_shown_by_live_fork(decision.view.conn(), source_id, &run.id)?
            }
            _ => false,
        };
        if !shown {
            return Err(refuse(format!(
                "Thread {} was deleted.",
                source_id.as_str()
            )));
        }
    }
    if side_chat
        && (thread_state::worktree_pending(
            source.worktree_path.as_deref(),
            &plan.run_window(source_id, &[])?,
        ) || decision.context.worktree_setup_held)
    {
        let status = if source.worktree_path.is_none() {
            "has no worktree yet"
        } else {
            "is still preparing its worktree"
        };
        return Err(refuse(format!(
            "Thread {} {status}. Start the side chat once its worktree is set up.",
            source_id.as_str()
        )));
    }
    if decision.view.thread(target_id)?.is_some() {
        return Err(Error::ThreadAlreadyExists {
            command_id: command_id.clone(),
            thread_id: target_id.clone(),
        });
    }
    // A side chat may open during the parent's first turn; it starts from a digest instead.
    if run.is_none() && !(side_chat && matches!(command.source_point, SourcePoint::LatestStable(_)))
    {
        return Err(refuse(format!(
            "No stable source run was found for fork source {}.",
            point_type(&command.source_point)
        )));
    }
    if let Some(run) = &run
        && !matches!(
            run.status,
            RunStatus::Completed
                | RunStatus::Waiting
                | RunStatus::Failed
                | RunStatus::Interrupted
                | RunStatus::Cancelled
        )
    {
        return Err(refuse(format!(
            "Fork source run {} is {}; in-progress and rolled-back runs cannot be forked.",
            run.id.as_str(),
            run.status.as_str()
        )));
    }
    if side_chat {
        if source.lineage.side_chat == Some(true) {
            return Err(refuse(
                "A side chat cannot start another side chat.".to_owned(),
            ));
        }
        if source.lineage.relationship_to_parent == Some(Relationship::Subagent)
            || source.delegated_from.is_some()
        {
            return Err(refuse("A subagent cannot start a side chat.".to_owned()));
        }
    }

    let provider = match &run {
        Some(run) => Some(SourceProvider::read(plan, source_id, run)?),
        None => None,
    };
    let now = command.created_at.unwrap_or(decision.now);
    let transfer_id = plan.allocate(IdRequest::ContextTransfer {
        source_thread_id: &source.id,
        target_thread_id: target_id,
        transfer_type: "fork",
    });
    let transfer_id = vanish_contracts::ContextTransferId::new(transfer_id)
        .map_err(|error| projection_error(target_id, error))?;
    // A fork the user sees as its own thread stays with its source's group, and an ungrouped
    // source joins a new one with it. A side chat does not, nor does a fork of a thread that is
    // deleted or listed under another, whose group may be stale.
    let groups = !side_chat
        && !deleted
        && can_share_group(&source)
        && decision.facts.settings.thread_groups_enabled;
    let existing = source.group.clone().flatten();
    let made = (groups && existing.is_none()).then(|| new_group(plan, &source));
    let group = if groups {
        existing.or_else(|| made.clone())
    } else {
        None
    };
    let thread = forked_thread(&source, command, run.as_ref(), group, now);

    let provider_thread = match (&run, &provider) {
        (Some(run), Some(provider)) => provider.thread(run),
        _ => None,
    };
    let strong = provider_thread
        .and_then(|thread| thread.native_thread_ref.as_ref())
        .is_some_and(|native| native.strength == OrchestrationV2NativeRefStrength::Strong);
    let finished = run
        .as_ref()
        .is_some_and(|run| matches!(run.status, RunStatus::Completed | RunStatus::Waiting));
    let source_point = match (&run, &provider) {
        (Some(run), Some(provider)) => provider.source_point(&source.id, run),
        _ => OrchestrationV2ContextSourcePoint {
            thread_id: source.id.clone(),
            run_id: None,
            checkpoint_id: None,
            turn_item_id: None,
            provider_thread_ref: None,
            provider_turn_ref: None,
        },
    };
    // Only native forks retain this context; portable handoffs rebuild it.
    let token_usage = match (&run, &provider) {
        (Some(run), Some(provider)) if finished && strong => {
            thread_state::provider_turn_for_run(&provider.turns, &provider.attempts, run)
                .and_then(|turn| turn.token_usage.clone())
        }
        _ => None,
    };
    let transfer = Transfer {
        id: transfer_id,
        r#type: TransferType::Fork,
        source_thread_id: source.id.clone(),
        target_thread_id: target_id.clone(),
        source_point,
        base_point: None,
        source_provider_instance_id: Some(
            run.as_ref()
                .map_or(&source.provider_instance_id, |run| {
                    &run.provider_instance_id
                })
                .clone(),
        ),
        source_token_usage: token_usage,
        target_provider_instance_id: None,
        target_run_id: None,
        status: Status::Pending,
        resolution: None,
        created_by: command.created_by,
        error: (!strong).then(|| {
            "Source provider thread does not expose a strong native thread ref.".to_owned()
        }),
        created_at: now,
        updated_at: now,
        consumed_at: None,
    };

    let instance = thread.provider_instance_id.clone();
    let mut meta = plan.meta(target_id)?.instance(&instance);
    meta.occurred_at = now;
    plan.push(meta, EventBody::ThreadCreated(Box::new(thread)));
    if let Some(group) = made {
        let mut grouped = (*source).clone();
        grouped.group = Some(Some(group));
        let mut meta = plan.meta(source_id)?.instance(&source.provider_instance_id);
        meta.occurred_at = now;
        plan.push(
            meta,
            EventBody::Thread(ThreadEvent::ThreadTagsUpdated, Box::new(grouped)),
        );
    }
    let instance = transfer
        .source_provider_instance_id
        .clone()
        .unwrap_or(instance);
    let mut meta = plan.meta(target_id)?.instance(&instance);
    meta.occurred_at = now;
    plan.push(meta, EventBody::ContextTransferCreated(Box::new(transfer)));
    Ok(())
}

fn merge_back(
    plan: &mut PlanBuilder<'_>,
    command: &OrchestrationV2CommandThreadMergeBack,
) -> Result<(), Error> {
    let decision = plan.decision();
    let command_id = &command.command_id;
    let source_id = &command.source_thread_id;
    let target_id = &command.target_thread_id;
    let refuse = |cause: String| policy::refused(command_id, "thread.merge_back", cause);

    let source = read_thread(plan, source_id)?;
    // The source is unlocked: the modes copied here are the ones checked.
    policy::ensure_within_mode_limit(
        decision,
        command_id,
        source_id,
        &source.runtime_mode,
        &source.interaction_mode,
    )?;
    let target = read_thread(plan, target_id)?;
    if source.lineage.relationship_to_parent != Some(Relationship::Fork)
        || source.lineage.parent_thread_id.as_ref() != Some(target_id)
    {
        return Err(refuse(format!(
            "Thread {} is not a fork of {}.",
            source_id.as_str(),
            target_id.as_str()
        )));
    }
    if source.deleted_at.is_some() {
        return Err(refuse(format!(
            "Thread {} was deleted.",
            source_id.as_str()
        )));
    }
    if target.deleted_at.is_some() || target.archived_at.is_some() {
        return Err(refuse(format!(
            "Thread {} is archived or deleted.",
            target_id.as_str()
        )));
    }
    // Queued runs cannot consume merge-back context. Refused under the target's lock before a
    // pending transfer can block its ordinary messages.
    if plan
        .run_window(target_id, &[])?
        .iter()
        .any(|run| thread_state::is_active_run(run) || run.status == RunStatus::Queued)
    {
        return Err(refuse(
            "Finish or stop the target thread's active work and clear its queue before merging back."
                .to_owned(),
        ));
    }
    let target_transfers = plan.context_transfers(target_id)?;
    let pending_merge = |transfer: &&Transfer| {
        transfer.r#type == TransferType::MergeBack
            && transfer.status == Status::Pending
            && transfer.target_thread_id == *target_id
    };
    if target_transfers
        .iter()
        .filter(pending_merge)
        .any(|transfer| transfer.source_thread_id != *source_id)
    {
        return Err(refuse(format!(
            "Thread {} already has pending context from another side chat or fork. Send a message there first.",
            target_id.as_str()
        )));
    }
    let Some(run) = source_run(plan, source_id, &command.source_point)? else {
        return Err(refuse(format!(
            "No stable source run was found for merge-back source {}.",
            point_type(&command.source_point)
        )));
    };
    if !matches!(run.status, RunStatus::Completed | RunStatus::Waiting) {
        return Err(refuse(format!(
            "Merge-back source run {} is {}; only provider-finished runs are supported.",
            run.id.as_str(),
            run.status.as_str()
        )));
    }
    let source_transfers = plan.context_transfers(source_id)?;
    let Some(fork) = source_transfers.iter().rev().find(|transfer| {
        transfer.r#type == TransferType::Fork
            && transfer.source_thread_id == *target_id
            && transfer.target_thread_id == *source_id
    }) else {
        return Err(refuse(format!(
            "No fork transfer exists between {} and {}.",
            target_id.as_str(),
            source_id.as_str()
        )));
    };

    let provider = SourceProvider::read(plan, source_id, &run)?;
    let now = command.created_at.unwrap_or(decision.now);
    let id = plan.allocate(IdRequest::ContextTransfer {
        source_thread_id: source_id,
        target_thread_id: target_id,
        transfer_type: "merge_back",
    });
    let id = vanish_contracts::ContextTransferId::new(id)
        .map_err(|error| projection_error(target_id, error))?;
    let transfer = Transfer {
        id,
        r#type: TransferType::MergeBack,
        source_thread_id: source_id.clone(),
        target_thread_id: target_id.clone(),
        source_point: provider.source_point(source_id, &run),
        base_point: Some(fork.source_point.clone()),
        source_provider_instance_id: Some(run.provider_instance_id.clone()),
        source_token_usage: None,
        target_provider_instance_id: Some(target.model_selection.instance_id.clone()),
        target_run_id: None,
        status: Status::Pending,
        resolution: None,
        created_by: command.created_by,
        error: provider
            .thread(&run)
            .is_none()
            .then(|| "Source merge-back run has no provider thread.".to_owned()),
        created_at: now,
        updated_at: now,
        consumed_at: None,
    };
    for pending in target_transfers
        .iter()
        .filter(pending_merge)
        .filter(|pending| pending.source_thread_id == *source_id)
    {
        let mut superseded = pending.clone();
        superseded.status = Status::Superseded;
        superseded.error = Some(format!(
            "Superseded by merge-back transfer {}.",
            transfer.id.as_str()
        ));
        superseded.updated_at = now;
        let mut meta = plan.meta(target_id)?.instance(&run.provider_instance_id);
        meta.occurred_at = now;
        plan.push(
            meta,
            EventBody::ContextTransferUpdated(Box::new(superseded)),
        );
    }
    let mut meta = plan.meta(target_id)?.instance(&run.provider_instance_id);
    meta.occurred_at = now;
    plan.push(meta, EventBody::ContextTransferCreated(Box::new(transfer)));
    Ok(())
}
