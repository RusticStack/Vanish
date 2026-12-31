//! Carrying a conversation to another provider or thread: what `message.dispatch` adds when the new
//! run starts with context, and `thread.handoff.update`, the move of a thread to another machine.

pub(crate) mod history;
mod prepare;
pub(crate) mod reads;

use std::collections::BTreeSet;
use std::rc::Rc;

use vanish_contracts::{
    ContextTransferId, DateTimeUtc, NodeId, OrchestrationV2AppThread,
    OrchestrationV2AppThreadForkedFrom as ForkedFrom, OrchestrationV2ContextHandoff as Handoff,
    OrchestrationV2ContextHandoffStrategy as Strategy, OrchestrationV2ContextSourcePoint,
    OrchestrationV2ContextTransfer as Transfer,
    OrchestrationV2ContextTransferResolution as Resolution,
    OrchestrationV2ContextTransferResolutionMember1 as PortableResolution,
    OrchestrationV2ContextTransferResolutionMember2 as DeltaResolution,
    OrchestrationV2ContextTransferResolutionMember3 as ForkDeltaResolution,
    OrchestrationV2ContextTransferResolutionProviderThreadRef as NativeResolution,
    OrchestrationV2ContextTransferStatus as TransferStatus,
    OrchestrationV2ContextTransferType as TransferType, OrchestrationV2ConversationMessage,
    OrchestrationV2DomainEventThreadArchivedType as ThreadEvent, OrchestrationV2ExecutionNode,
    OrchestrationV2ExecutionNodeKind, OrchestrationV2ExecutionNodeStatus,
    OrchestrationV2HandoffRequestStatus, OrchestrationV2LatestVisibleMessageSummaryRole,
    OrchestrationV2PlanArtifact, OrchestrationV2PlanArtifactProposedPlanStatus,
    OrchestrationV2ProviderSessionDetached, OrchestrationV2ProviderThread,
    OrchestrationV2ProviderThreadForkedFrom, OrchestrationV2ProviderThreadStatus,
    OrchestrationV2Run, OrchestrationV2RunAttempt, OrchestrationV2RunAttemptReason,
    OrchestrationV2RunAttemptStatus, OrchestrationV2RunSourcePlanRef, OrchestrationV2RunStatus,
    OrchestrationV2ThreadHandoff, OrchestrationV2ThreadHistoryOrigin, OrchestrationV2TurnItem,
    OrchestrationV2TurnItemHandoff, OrchestrationV2TurnItemStatus,
    OrchestrationV2TurnItemUserMessage, OrchestrationV2UserMessageInputIntent, ProviderInstanceId,
    ProviderSessionId, ProviderThreadId, RunId, ThreadId,
};

use self::prepare::{DigestLine, SIDE_CHAT_DIGEST_TYPES};
pub(crate) use self::prepare::{Prepare, provider_handoff};
use self::reads::{HistoryItem, ReadMode};
use super::items::TurnItemExt;
use super::messages::ContextStart;
use super::thread_state::{self, Visibility};
use super::{PlanBuilder, View, messages, notification, policy, runs};
use crate::ids;
use crate::model::{
    Command, EffectRequest, Error, EventBody, IdRequest, ProviderFacts, ServerCommand,
};

fn projection_error(thread_id: &ThreadId, cause: impl ToString) -> Error {
    Error::Projection {
        thread_id: thread_id.clone(),
        cause: Some(cause.to_string()),
    }
}

/// The ordinal the thread's conversation starts at since its latest `/clear`, or 0.
fn context_boundary(view: &View<'_>, runs: &[OrchestrationV2Run]) -> Result<u64, Error> {
    let items = view.context_prompts(runs.iter().filter(|run| run.fresh_context == Some(true)))?;
    Ok(thread_state::context_boundary_ordinal(runs, &items))
}

/// A thread whose history another one takes over.
struct Source {
    thread: Rc<OrchestrationV2AppThread>,
    runs: Rc<[OrchestrationV2Run]>,
    attempts: Rc<[OrchestrationV2RunAttempt]>,
}

fn source(view: &View<'_>, thread_id: &ThreadId) -> Result<Option<Source>, Error> {
    let Some(thread) = view.thread(thread_id)? else {
        return Ok(None);
    };
    Ok(Some(Source {
        thread,
        runs: view.runs(thread_id)?,
        attempts: view.run_attempts(thread_id)?,
    }))
}

/// The runs a fork saw: those of its source up to the run it starts from, without the ones that
/// were already rolled back then.
fn fork_source_run_ids(
    view: &View<'_>,
    fork: &OrchestrationV2AppThread,
) -> Result<BTreeSet<RunId>, Error> {
    let Some(ForkedFrom::Run(from)) = &fork.forked_from else {
        return Ok(BTreeSet::new());
    };
    let runs = view.runs(&from.thread_id)?;
    let Some(through) = runs.iter().find(|run| run.id == from.run_id) else {
        return Ok(BTreeSet::new());
    };
    Ok(runs
        .iter()
        .filter(|run| {
            run.ordinal <= through.ordinal
                // Rolling back sets the completion time, so this is when it happened.
                && !(run.status == OrchestrationV2RunStatus::RolledBack
                    && run.completed_at.is_some_and(|at| at < fork.created_at))
        })
        .map(|run| run.id.clone())
        .collect())
}

/// The visible rows of `source`'s own runs through `through_ordinal` since its latest `/clear`,
/// as `fork` saw them, and whether a `/clear` cut off what came before.
fn own_history(
    view: &View<'_>,
    source: &Source,
    through_ordinal: u64,
    fork: &OrchestrationV2AppThread,
    mode: ReadMode,
) -> Result<(Vec<HistoryItem>, bool), Error> {
    let inherited = fork_source_run_ids(view, fork)?;
    let through: Vec<OrchestrationV2Run> = source
        .runs
        .iter()
        .filter(|run| run.ordinal <= through_ordinal && inherited.contains(&run.id))
        .map(|run| {
            let mut run = run.clone();
            if run.status == OrchestrationV2RunStatus::RolledBack {
                run.status = if run.started_at.is_none() {
                    OrchestrationV2RunStatus::Cancelled
                } else {
                    OrchestrationV2RunStatus::Completed
                };
            }
            run
        })
        .collect();
    let mut run_ids: Vec<Option<RunId>> = through.iter().map(|run| Some(run.id.clone())).collect();
    if source.thread.history_origin == Some(OrchestrationV2ThreadHistoryOrigin::V1Import) {
        run_ids.push(None);
    }
    let items = reads::history_items(view.conn(), &source.thread.id, Some(&run_ids), mode)?;
    let loaded: Vec<&OrchestrationV2TurnItem> =
        items.iter().filter_map(HistoryItem::item).collect();
    let (boundary, since) = thread_state::turn_items_since_context_boundary(&through, &loaded);
    let visibility = Visibility::new(&through, &source.attempts, since.iter().copied());
    let visible: BTreeSet<String> = since
        .iter()
        .filter(|item| visibility.shows(item))
        .map(|item| item.item_id().as_str().to_owned())
        .collect();
    let cleared: BTreeSet<&RunId> = through
        .iter()
        .filter(|run| run.ordinal < boundary)
        .map(|run| &run.id)
        .collect();
    let items = items
        .into_iter()
        .filter(|item| match item {
            // Tool rows are hidden only with their run, and no run here is rolled back.
            HistoryItem::Unread { run_id, .. } => run_id
                .as_ref()
                .map_or(boundary == 0, |id| !cleared.contains(id)),
            _ => visible.contains(item.id().as_str()),
        })
        .collect();
    Ok((items, boundary > 0))
}

/// The history `thread` got from the threads it was forked from, oldest first.
fn inherited_history(
    view: &View<'_>,
    thread: &OrchestrationV2AppThread,
    mode: ReadMode,
) -> Result<Vec<HistoryItem>, Error> {
    let mut segments = Vec::new();
    let mut seen = BTreeSet::from([thread.id.clone()]);
    let mut current = thread.clone();
    while let Some(ForkedFrom::Run(from)) = &current.forked_from
        && !seen.contains(&from.thread_id)
    {
        seen.insert(from.thread_id.clone());
        let Some(parent) = source(view, &from.thread_id)? else {
            break;
        };
        let Some(fork_run) = parent.runs.iter().find(|run| run.id == from.run_id) else {
            break;
        };
        let (items, cleared) = own_history(view, &parent, fork_run.ordinal, &current, mode)?;
        segments.push(items);
        if cleared {
            break;
        }
        current = (*parent.thread).clone();
    }
    Ok(segments.into_iter().rev().flatten().collect())
}

/// What a portable fork from the run at `through_ordinal` carries: inherited rows, then own.
fn fork_history(
    view: &View<'_>,
    source: &Source,
    through_ordinal: u64,
    fork: &OrchestrationV2AppThread,
) -> Result<Vec<HistoryItem>, Error> {
    let (own, cleared) = own_history(view, source, through_ordinal, fork, ReadMode::Bounded)?;
    if cleared {
        return Ok(own);
    }
    let mut items = inherited_history(view, &source.thread, ReadMode::Bounded)?;
    items.extend(own);
    Ok(items)
}

/// The rows of the runs another provider has not seen.
pub(super) fn switch_history(
    view: &View<'_>,
    thread_id: &ThreadId,
    covered: &[&OrchestrationV2Run],
) -> Result<Vec<HistoryItem>, Error> {
    let ids: Vec<Option<RunId>> = covered.iter().map(|run| Some(run.id.clone())).collect();
    reads::history_items(view.conn(), thread_id, Some(&ids), ReadMode::Switch)
}

/// The history a portable fork from `source_run` carries, for the turn start that hands it over.
/// Empty when the source thread is gone.
pub(crate) fn fork_history_items(
    view: &View<'_>,
    source_thread_id: &ThreadId,
    source_run: &OrchestrationV2Run,
    fork: &OrchestrationV2AppThread,
) -> Result<Vec<HistoryItem>, Error> {
    match source(view, source_thread_id)? {
        Some(source) => fork_history(view, &source, source_run.ordinal, fork),
        None => Ok(Vec::new()),
    }
}

/// The history a thread got from the threads it was forked from.
pub(crate) fn inherited_history_items(
    view: &View<'_>,
    thread: &OrchestrationV2AppThread,
) -> Result<Vec<HistoryItem>, Error> {
    inherited_history(view, thread, ReadMode::Bounded)
}

fn digest_of(
    plan: &PlanBuilder<'_>,
    source: &Source,
    run_ids: &[Option<RunId>],
) -> Result<Vec<DigestLine>, Error> {
    let conn = plan.decision().view.conn();
    prepare::side_chat_digest(
        |limit, before| {
            reads::item_tail(
                conn,
                &source.thread.id,
                run_ids,
                &SIDE_CHAT_DIGEST_TYPES,
                limit,
                before.map(|item| (item.item_ordinal(), item.item_id())),
            )
        },
        |items| {
            let visibility = Visibility::new(&source.runs, &source.attempts, items);
            items
                .iter()
                .filter(|item| visibility.shows(item))
                .map(|item| item.item_id().as_str().to_owned())
                .collect()
        },
    )
}

/// The ordinals of the runs the items are from.
pub(crate) fn covered_ordinals<'a>(
    runs: &[OrchestrationV2Run],
    run_ids: impl Iterator<Item = Option<&'a RunId>>,
) -> (u64, u64) {
    let ordinals = run_ids.filter_map(|id| {
        let id = id?;
        runs.iter().find(|run| &run.id == id).map(|run| run.ordinal)
    });
    ordinals
        .fold(None, |range: Option<(u64, u64)>, ordinal| {
            Some(range.map_or((ordinal, ordinal), |(from, to)| {
                (from.min(ordinal), to.max(ordinal))
            }))
        })
        .unwrap_or((1, 1))
}

fn history_run_id(item: &HistoryItem) -> Option<&RunId> {
    match item {
        HistoryItem::Item(item) => item.item_run_id(),
        HistoryItem::Unread { run_id, .. } => run_id.as_ref(),
        HistoryItem::Skipped { .. } => None,
    }
}

/// The history a thread brought with it when it was imported.
fn imported_items(
    plan: &PlanBuilder<'_>,
    thread: &OrchestrationV2AppThread,
    boundary: u64,
) -> Result<Vec<HistoryItem>, Error> {
    if thread.history_origin != Some(OrchestrationV2ThreadHistoryOrigin::V1Import) || boundary != 0
    {
        return Ok(Vec::new());
    }
    reads::history_items(
        plan.decision().view.conn(),
        &thread.id,
        Some(&[None]),
        ReadMode::All,
    )
}

/// The handoff of an imported conversation into the first turn that runs here. The caller skips
/// it for a run that starts with a fresh context.
pub(super) fn import_history_handoff(
    plan: &PlanBuilder<'_>,
    thread_id: &ThreadId,
    run_id: &RunId,
    to_provider_thread_id: &ProviderThreadId,
    to_instance: &ProviderInstanceId,
    has_native_history: bool,
) -> Result<Option<Handoff>, Error> {
    let thread = plan
        .thread(thread_id)?
        .ok_or_else(|| Error::ThreadNotFound {
            thread_id: thread_id.clone(),
        })?;
    if thread.history_origin != Some(OrchestrationV2ThreadHistoryOrigin::V1Import)
        || has_native_history
    {
        return Ok(None);
    }
    let runs = plan.decision().view.runs(thread_id)?;
    if runs
        .iter()
        .any(|run| run.status == OrchestrationV2RunStatus::Completed)
    {
        return Ok(None);
    }
    let boundary = context_boundary(plan.decision().view, &runs)?;
    let items = imported_items(plan, &thread, boundary)?;
    if items.is_empty() {
        return Ok(None);
    }
    let prepare = Prepare {
        thread_id,
        run_id,
        to_provider_thread_id,
        to_instance,
        now: plan.decision().now,
    };
    prepare::imported_history(plan, &prepare, &items).map(Some)
}

/// A steer that restarts its run on another provider.
pub(super) struct RestartHandoff<'a> {
    pub thread_id: &'a ThreadId,
    pub target_run: &'a OrchestrationV2Run,
    pub from_provider_thread_id: &'a ProviderThreadId,
    pub to_provider_thread_id: &'a ProviderThreadId,
    pub to_instance: &'a ProviderInstanceId,
    pub transfer_id: ContextTransferId,
    pub now: DateTimeUtc,
}

/// The history the restarted run's new provider gets.
pub(super) fn restart_handoff(
    plan: &PlanBuilder<'_>,
    restart: &RestartHandoff<'_>,
) -> Result<Handoff, Error> {
    let runs = plan.runs(restart.thread_id)?;
    let boundary = context_boundary(plan.decision().view, &runs)?;
    let run_ids: Option<Vec<Option<RunId>>> = (boundary != 0).then(|| {
        runs.iter()
            .filter(|run| run.ordinal >= boundary)
            .map(|run| Some(run.id.clone()))
            .collect()
    });
    let items = reads::history_items(
        plan.decision().view.conn(),
        restart.thread_id,
        run_ids.as_deref(),
        ReadMode::Bounded,
    )?;
    let prepare = Prepare {
        thread_id: restart.thread_id,
        run_id: &restart.target_run.id,
        to_provider_thread_id: restart.to_provider_thread_id,
        to_instance: restart.to_instance,
        now: restart.now,
    };
    prepare::provider_handoff(
        plan.decision().ids,
        &prepare,
        None,
        Some(restart.transfer_id.clone()),
        vec![restart.from_provider_thread_id.clone()],
        &restart.target_run.provider_instance_id,
        (boundary.max(1), restart.target_run.ordinal),
        Strategy::FullThreadSummary,
        &items,
        &runs,
    )
}

pub(super) fn transfer_id(
    plan: &PlanBuilder<'_>,
    thread_id: &ThreadId,
) -> Result<ContextTransferId, Error> {
    let id = plan.allocate(IdRequest::ContextTransfer {
        source_thread_id: thread_id,
        target_thread_id: thread_id,
        transfer_type: "provider_handoff",
    });
    ContextTransferId::new(id).map_err(|error| projection_error(thread_id, error))
}

/// What the context path knows about the source of a pending fork.
struct ForkTransfer<'a> {
    transfer: &'a Transfer,
    source: Source,
    run: Option<OrchestrationV2Run>,
    provider_thread: Option<OrchestrationV2ProviderThread>,
    provider_turn_id: Option<vanish_contracts::ProviderTurnId>,
    from_instance: ProviderInstanceId,
}

/// The run of `message.dispatch` that starts with context: a pending fork or merge-back, or a
/// switch of provider. Plans the run, its handoffs and transfers, and the start of its turn.
pub(super) fn start_run_with_context(
    plan: &mut PlanBuilder<'_>,
    start: &ContextStart<'_>,
) -> Result<(), Error> {
    let command = start.command;
    let thread_id = &command.thread_id;
    let command_id = &command.command_id;
    let decision = plan.decision();
    let view = decision.view;
    let now = decision.now;
    let selection = &start.model_selection;
    let instance = &selection.instance_id;
    let ordinal = start.ordinal;
    let run_id = &start.run_id;
    let refuse = |cause: String| policy::refused(command_id, "message.dispatch", cause);

    let thread = view
        .thread(thread_id)?
        .ok_or_else(|| Error::ThreadNotFound {
            thread_id: thread_id.clone(),
        })?;
    let runs = plan.runs(thread_id)?;
    let provider_threads = plan.provider_threads(thread_id)?;
    let transfers = plan.context_transfers(thread_id)?;
    let fresh = command.fresh_context == Some(true);
    // A scheduled fresh run is a side conversation, so it must not drop the fork's context.
    let pending_fork = thread_state::pending_fork_transfer(&transfers, thread_id)
        .filter(|_| !(fresh && command.scheduled_task_id.is_none()));
    let merge_backs = thread_state::pending_merge_back_transfers(&transfers, thread_id);
    let merge_back = thread_state::latest_context_transfer(&merge_backs);
    let side_chat_fork = pending_fork.is_some() && thread.lineage.side_chat == Some(true);
    // Opened during the parent's first turn: the digest is the whole context.
    let side_chat_without_source =
        side_chat_fork && pending_fork.is_some_and(|fork| fork.source_point.run_id.is_none());

    let fork = match pending_fork {
        None => None,
        Some(transfer) => {
            let source =
                source(plan.decision().view, &transfer.source_thread_id)?.ok_or_else(|| {
                    projection_error(&transfer.source_thread_id, "the fork's source is gone")
                })?;
            let run = transfer
                .source_point
                .run_id
                .as_ref()
                .and_then(|id| source.runs.iter().find(|run| &run.id == id))
                .cloned();
            let source_threads = view.provider_threads(&source.thread.id)?;
            let provider_thread = run
                .as_ref()
                .and_then(|run| thread_state::provider_thread_for_run(&source_threads, run))
                .cloned();
            let attempt_id = run.as_ref().and_then(|run| run.active_attempt_id.as_ref());
            let turns = view.provider_turns(&source.thread.id)?;
            let provider_turn_id =
                thread_state::latest_provider_turn_for_attempt(&turns, attempt_id)
                    .map(|turn| turn.id.clone())
                    .or_else(|| {
                        source
                            .attempts
                            .iter()
                            .find(|attempt| Some(&attempt.id) == attempt_id)
                            .and_then(|attempt| attempt.provider_turn_id.clone())
                    });
            if !side_chat_without_source && (run.is_none() || provider_thread.is_none()) {
                return Err(refuse(format!(
                    "Pending fork transfer {} has no resolvable source provider thread.",
                    transfer.id.as_str()
                )));
            }
            let Some(from_instance) = transfer.source_provider_instance_id.clone() else {
                return Err(refuse(format!(
                    "Pending fork transfer {} has no source provider.",
                    transfer.id.as_str()
                )));
            };
            Some(ForkTransfer {
                transfer,
                source,
                run,
                provider_thread,
                provider_turn_id,
                from_instance,
            })
        }
    };

    let adapter_error = || Error::ProviderAdapter {
        command_id: command_id.clone(),
        provider_instance_id: instance.clone(),
        cause: None,
    };
    let facts: &ProviderFacts = decision
        .facts
        .providers
        .get(instance)
        .ok_or_else(adapter_error)?;
    let driver = facts.driver.clone().ok_or_else(adapter_error)?;
    let capabilities = facts.capabilities.as_deref().ok_or_else(adapter_error)?;

    let active = start.active_provider_thread.as_ref();
    let is_switch = active.is_some_and(|active| active.provider_instance_id != *instance);
    let can_resume = start.can_resume_across_instances;
    let prompts = if runs.iter().any(|run| run.fresh_context == Some(true)) {
        view.context_prompts(
            runs.iter()
                .filter(|run| run.fresh_context == Some(true) || run.ordinal == 1),
        )?
    } else {
        Vec::new()
    };
    let boundary = if fresh {
        ordinal
    } else {
        thread_state::context_boundary_ordinal(&runs, &prompts)
    };
    let latest_completed = runs
        .iter()
        .rfind(|run| run.status == OrchestrationV2RunStatus::Completed);
    let latest_handoff = runs
        .iter()
        .rfind(|run| thread_state::is_handoff_source_run(run));
    let target = if is_switch && !can_resume {
        resumable_thread(
            plan,
            thread_id,
            &provider_threads,
            &runs,
            &prompts,
            instance,
        )?
    } else {
        active.cloned()
    };
    let kept_session = target
        .as_ref()
        .filter(|_| !can_resume)
        .and_then(|target| target.provider_session_id.clone());
    let session_id: ProviderSessionId = match kept_session {
        Some(id) => id,
        None => messages::provider_session_id(plan, instance, thread_id)?,
    };
    let sessions = view.provider_sessions(thread_id)?;
    let existing_session = sessions.iter().find(|session| session.id == session_id);
    let checkpoint_cwd = policy::checkpoint_cwd(decision, &thread, selection)?;

    let source_runs_after_fork: Vec<&OrchestrationV2Run> =
        fork.as_ref().map_or_else(Vec::new, |fork| {
            fork.source
                .runs
                .iter()
                .filter(|candidate| {
                    fork.run
                        .as_ref()
                        .is_none_or(|run| candidate.ordinal > run.ordinal)
                })
                .collect()
        });
    let mut from_specific_turn = false;
    let mut execution = None;
    let mut fork_capabilities = capabilities.clone();
    if let Some(fork) = &fork {
        let turns = view.provider_turns(&fork.source.thread.id)?;
        let source_turn = fork
            .provider_turn_id
            .as_ref()
            .and_then(|id| turns.iter().find(|turn| &turn.id == id));
        let rolled_back: BTreeSet<&RunId> = source_runs_after_fork
            .iter()
            .filter(|run| run.status == OrchestrationV2RunStatus::RolledBack)
            .map(|run| &run.id)
            .collect();
        // A fork from the newest turn forks the session head, which every native fork supports.
        from_specific_turn = match source_turn {
            None => !source_runs_after_fork.is_empty(),
            Some(source_turn) => turns.iter().any(|turn| {
                turn.provider_thread_id == source_turn.provider_thread_id
                    && turn.ordinal > source_turn.ordinal
                    && !fork.source.attempts.iter().any(|attempt| {
                        Some(&attempt.id) == turn.run_attempt_id.as_ref()
                            && rolled_back.contains(&attempt.run_id)
                    })
            }),
        };
        // Agents can advertise native forks only when a session negotiates them.
        let source_sessions = view.provider_sessions(&fork.source.thread.id)?;
        if let Some(session) = source_sessions.iter().find(|session| {
            fork.provider_thread
                .as_ref()
                .and_then(|thread| thread.provider_session_id.as_ref())
                == Some(&session.id)
                && session.provider_instance_id == *instance
        }) {
            fork_capabilities = session.capabilities.clone();
        }
        // Without truncation, rolling back a later run swaps in an empty native session.
        let lost_history = !fork_capabilities
            .checkpointing
            .provider_can_rollback_conversation
            && !rolled_back.is_empty();
        if let Some(run) = &fork.run {
            let check = policy::Check {
                command_id,
                command_type: "message.dispatch",
                provider_instance_id: instance,
                capabilities: &fork_capabilities,
            };
            execution = Some(policy::decide_fork_execution(
                &check,
                &policy::ForkSource {
                    same_provider: fork.from_instance == *instance,
                    has_strong_native_source: fork
                        .provider_thread
                        .as_ref()
                        .and_then(|thread| thread.native_thread_ref.as_ref())
                        .is_some_and(|reference| {
                            reference.strength
                                == vanish_contracts::OrchestrationV2NativeRefStrength::Strong
                        })
                        && !lost_history,
                    has_native_turn_boundary: source_turn
                        .is_some_and(|turn| turn.native_turn_ref.is_some()),
                    source_run_status: run.status,
                    from_specific_turn,
                    source_busy: source_runs_after_fork
                        .iter()
                        .any(|run| thread_state::is_active_run(run)),
                },
            )?);
        }
    }
    let native_fork = execution == Some(policy::ForkExecution::NativeFork);
    let portable_fork = execution == Some(policy::ForkExecution::PortableContext);
    if native_fork {
        policy::ensure_native_fork(
            &policy::Check {
                command_id,
                command_type: "message.dispatch",
                provider_instance_id: instance,
                capabilities: &fork_capabilities,
            },
            from_specific_turn,
        )?;
    }

    let ensured = match &target {
        Some(target) => OrchestrationV2ProviderThread {
            provider_instance_id: instance.clone(),
            provider_session_id: Some(session_id.clone()),
            updated_at: now,
            ..target.clone()
        },
        None => OrchestrationV2ProviderThread {
            id: ids::pending_provider_thread(&driver, &start.attempt_id),
            driver: driver.clone(),
            provider_instance_id: instance.clone(),
            provider_session_id: Some(session_id.clone()),
            app_thread_id: Some(thread_id.clone()),
            owner_node_id: None,
            native_thread_ref: None,
            native_conversation_head_ref: None,
            status: OrchestrationV2ProviderThreadStatus::NotLoaded,
            first_run_ordinal: Some(ordinal),
            last_run_ordinal: Some(ordinal),
            handoff_ids: Vec::new(),
            forked_from: fork.as_ref().filter(|_| native_fork).and_then(|fork| {
                let thread = fork.provider_thread.as_ref()?;
                Some(OrchestrationV2ProviderThreadForkedFrom {
                    provider_thread_id: thread.id.clone(),
                    provider_turn_id: fork.provider_turn_id.clone(),
                    checkpoint_id: None,
                })
            }),
            pending_background_tasks: Vec::new(),
            context_usage: None,
            native_metadata: None,
            goal: None,
            created_at: now,
            updated_at: now,
        },
    };
    let changes_provider_thread = thread.active_provider_thread_id.as_ref() != Some(&ensured.id)
        || ensured.provider_instance_id != thread.model_selection.instance_id;
    if changes_provider_thread {
        policy::ensure_provider_can_change(decision, command_id, "message.dispatch", &thread)?;
    }
    let ensured_id = ensured.id.clone();
    let prepare = Prepare {
        thread_id,
        run_id,
        to_provider_thread_id: &ensured_id,
        to_instance: instance,
        now,
    };

    // The history of a portable fork.
    let mut portable_handoff = None;
    if portable_fork
        && let Some(fork) = &fork
        && let Some(source_run) = &fork.run
    {
        let items = fork_history(
            plan.decision().view,
            &fork.source,
            source_run.ordinal,
            &thread,
        )?;
        portable_handoff = Some(prepare::provider_handoff(
            plan.decision().ids,
            &prepare,
            // Regular forks keep showing the source's history after it is deleted; side chats
            // never show it.
            side_chat_fork.then_some(&fork.source.thread.id),
            Some(fork.transfer.id.clone()),
            fork.provider_thread
                .iter()
                .map(|thread| thread.id.clone())
                .collect(),
            &source_run.provider_instance_id,
            covered_ordinals(&fork.source.runs, items.iter().map(history_run_id)),
            Strategy::FullThreadSummary,
            &items,
            &fork.source.runs,
        )?);
    }

    // What the main thread did, for a side chat.
    let mut side_chat_handoff = None;
    if side_chat_fork && let Some(fork) = &fork {
        let imported_parent = fork.run.is_none()
            && fork.source.thread.history_origin
                == Some(OrchestrationV2ThreadHistoryOrigin::V1Import);
        // Queued messages have not reached the main thread yet.
        let mut parent_run_ids: Vec<Option<RunId>> = source_runs_after_fork
            .iter()
            .filter(|run| {
                !matches!(
                    run.status,
                    OrchestrationV2RunStatus::Queued | OrchestrationV2RunStatus::RolledBack
                )
            })
            .map(|run| Some(run.id.clone()))
            .collect();
        if imported_parent {
            parent_run_ids.push(None);
        }
        let inherited = if side_chat_without_source {
            // The digest's lines are short, so more tool rows fit than in a handoff.
            inherited_history(plan.decision().view, &fork.source.thread, ReadMode::All)?
        } else {
            Vec::new()
        };
        let digest = digest_of(plan, &fork.source, &parent_run_ids)?;
        let covered = covered_ordinals(
            &fork.source.runs,
            inherited
                .iter()
                .map(history_run_id)
                .chain(digest.iter().map(|line| line.run_id.as_ref())),
        );
        let parent_items: Vec<&OrchestrationV2TurnItem> =
            inherited.iter().filter_map(HistoryItem::item).collect();
        // The framing note goes in even when the parent has done nothing since the fork.
        side_chat_handoff = Some(prepare::side_chat_context(
            plan,
            &prepare,
            &fork.source.thread.id,
            fork.transfer.id.clone(),
            &fork.from_instance,
            covered,
            &parent_items,
            &digest,
        )?);
    }

    // The history of a provider switch.
    let requires_full = is_switch && merge_back.is_some();
    let turns = view.provider_turns(thread_id)?;
    let target_last_completed = target.as_ref().and_then(|target| {
        thread_state::last_delivered_run_for_provider_thread(&runs, &turns, &target.id)
    });
    let covered_runs: Vec<&OrchestrationV2Run> = match latest_handoff {
        Some(latest) if is_switch && !can_resume => {
            let after = if requires_full {
                0
            } else {
                target_last_completed.map_or(0, |run| run.ordinal)
            };
            runs.iter()
                .filter(|run| {
                    thread_state::is_handoff_source_run(run)
                        && run.ordinal >= boundary
                        && run.ordinal > after
                        && run.ordinal <= latest.ordinal
                })
                .collect()
        }
        _ => Vec::new(),
    };
    let needs_full = requires_full
        || target
            .as_ref()
            .is_none_or(|target| target.native_thread_ref.is_none());
    let inherited = if is_switch
        && !can_resume
        && needs_full
        && boundary == 0
        && (!covered_runs.is_empty() || fork.is_none())
    {
        inherited_history(plan.decision().view, &thread, ReadMode::Bounded)?
    } else {
        Vec::new()
    };
    let has_history = !covered_runs.is_empty() || !inherited.is_empty();
    let switch_from = if covered_runs.is_empty() {
        active.map(|active| active.provider_instance_id.clone())
    } else {
        latest_handoff.map(|run| run.provider_instance_id.clone())
    };
    let mut switch = None;
    if has_history && let Some(from_instance) = &switch_from {
        let mut items = inherited;
        if latest_completed.is_some() && needs_full {
            items.extend(imported_items(plan, &thread, boundary)?);
        }
        if !covered_runs.is_empty() {
            let ids: Vec<Option<RunId>> = covered_runs
                .iter()
                .map(|run| Some(run.id.clone()))
                .collect();
            items.extend(reads::history_items(
                view.conn(),
                thread_id,
                Some(&ids),
                ReadMode::Switch,
            )?);
        }
        let switch_transfer_id = transfer_id(plan, thread_id)?;
        policy::ensure_context_handoff(
            &policy::Check {
                command_id,
                command_type: "message.dispatch",
                provider_instance_id: instance,
                capabilities,
            },
            if needs_full {
                policy::ContextStrategy::FullThreadSummary
            } else {
                policy::ContextStrategy::DeltaContext
            },
        )?;
        let mut from_threads: Vec<ProviderThreadId> = Vec::new();
        if covered_runs.is_empty() {
            from_threads.extend(active.map(|active| active.id.clone()));
        } else {
            for id in covered_runs
                .iter()
                .filter_map(|run| run.provider_thread_id.as_ref())
            {
                if !from_threads.contains(id) {
                    from_threads.push(id.clone());
                }
            }
        }
        let covered = match (covered_runs.first(), covered_runs.last()) {
            (Some(first), Some(last)) => (first.ordinal, last.ordinal),
            _ => (1, 1),
        };
        let handoff = prepare::provider_handoff(
            plan.decision().ids,
            &prepare,
            None,
            Some(switch_transfer_id.clone()),
            from_threads,
            from_instance,
            covered,
            if needs_full {
                Strategy::FullThreadSummary
            } else {
                Strategy::DeltaSinceTargetLastSeen
            },
            &items,
            &runs,
        )?;
        switch = Some((switch_transfer_id, handoff));
    }
    let imported_handoff = if is_switch
        && !can_resume
        && ensured.native_thread_ref.is_none()
        && latest_completed.is_none()
    {
        let imported = imported_items(plan, &thread, boundary)?;
        (!imported.is_empty())
            .then(|| prepare::imported_history(plan, &prepare, &imported))
            .transpose()?
    } else {
        None
    };

    let mut provider_thread = ensured;
    if provider_thread.status != OrchestrationV2ProviderThreadStatus::Error {
        provider_thread.status = OrchestrationV2ProviderThreadStatus::Active;
    }
    provider_thread.first_run_ordinal.get_or_insert(ordinal);
    provider_thread.last_run_ordinal = Some(ordinal);
    provider_thread.handoff_ids.extend(
        [
            portable_handoff.as_ref(),
            side_chat_handoff.as_ref(),
            switch.as_ref().map(|(_, handoff)| handoff),
            imported_handoff.as_ref(),
        ]
        .into_iter()
        .flatten()
        .map(|handoff| handoff.id.clone()),
    );
    provider_thread.updated_at = now;

    // The history of a fork that is merged back.
    let mut merge = None;
    if let Some(transfer) = merge_back {
        let source =
            source(plan.decision().view, &transfer.source_thread_id)?.ok_or_else(|| {
                projection_error(&transfer.source_thread_id, "the merged fork is gone")
            })?;
        let Some(source_run) = transfer
            .source_point
            .run_id
            .as_ref()
            .and_then(|id| source.runs.iter().find(|run| &run.id == id))
        else {
            return Err(refuse(format!(
                "Pending merge-back transfer {} has no resolvable source run.",
                transfer.id.as_str()
            )));
        };
        let source_threads = view.provider_threads(&source.thread.id)?;
        let Some(source_thread) =
            thread_state::provider_thread_for_run(&source_threads, source_run)
        else {
            return Err(refuse(format!(
                "Pending merge-back transfer {} has no resolvable source provider thread.",
                transfer.id.as_str()
            )));
        };
        policy::ensure_context_handoff(
            &policy::Check {
                command_id,
                command_type: "message.dispatch",
                provider_instance_id: instance,
                capabilities,
            },
            policy::ContextStrategy::ForkDeltaContext,
        )?;
        let source_runs: Vec<OrchestrationV2Run> = source
            .runs
            .iter()
            .filter(|run| run.ordinal <= source_run.ordinal)
            .cloned()
            .collect();
        let ids: Vec<Option<RunId>> = source_runs.iter().map(|run| Some(run.id.clone())).collect();
        let raw = reads::history_items(view.conn(), &source.thread.id, Some(&ids), ReadMode::All)?;
        let loaded: Vec<&OrchestrationV2TurnItem> =
            raw.iter().filter_map(HistoryItem::item).collect();
        let (_, since) = thread_state::turn_items_since_context_boundary(&source_runs, &loaded);
        let visibility = Visibility::new(&source.runs, &source.attempts, since.iter().copied());
        let delta: Vec<&OrchestrationV2TurnItem> = since
            .iter()
            .copied()
            .filter(|item| visibility.shows(item))
            .collect();
        let handoff = prepare::fork_delta(
            plan,
            &Prepare {
                to_provider_thread_id: &provider_thread.id,
                ..prepare
            },
            &transfer.source_thread_id,
            transfer.id.clone(),
            &source_thread.id,
            &source_run.provider_instance_id,
            covered_ordinals(&source.runs, delta.iter().map(|item| item.item_run_id())),
            &delta,
        )?;
        merge = Some((transfer, source_run.clone(), handoff));
    }

    let cwd = checkpoint_cwd
        .or_else(|| existing_session.map(|session| session.cwd.clone()))
        .or_else(|| thread.worktree_path.clone())
        .ok_or_else(|| projection_error(thread_id, "the run has no directory"))?;
    let scope = runs::root_run_scope(
        plan,
        thread_id,
        run_id,
        &start.root_node_id,
        &provider_thread.id,
        cwd,
    );

    let context_handoff_id = portable_handoff
        .as_ref()
        .or(switch.as_ref().map(|(_, handoff)| handoff))
        .or(merge.as_ref().map(|(_, _, handoff)| handoff))
        .or(imported_handoff.as_ref())
        .map(|handoff| handoff.id.clone());
    let run = OrchestrationV2Run {
        id: run_id.clone(),
        thread_id: thread_id.clone(),
        import_destination: start.import_destination.clone(),
        ordinal,
        provider_instance_id: instance.clone(),
        model_selection: selection.clone(),
        modes: start.modes,
        provider_thread_id: Some(provider_thread.id.clone()),
        user_message_id: command.message_id.clone(),
        root_node_id: Some(start.root_node_id.clone()),
        active_attempt_id: Some(start.attempt_id.clone()),
        status: OrchestrationV2RunStatus::Starting,
        queue_position: Some(None),
        queue_held: None,
        queue_held_for_run_id: None,
        explicit_queue: None,
        steer_when_ready_run_id: None,
        requested_at: now,
        started_at: None,
        completed_at: None,
        checkpoint_id: None,
        context_handoff_id: context_handoff_id.clone(),
        restart_continuation_of_run_id: command.restart_continuation_of_run_id.clone(),
        manual_continuation_of_run_id: command.manual_continuation_of_run_id.clone(),
        usage_limit_continuation_of_run_id: command.usage_limit_continuation_of_run_id.clone(),
        delegated_task_id: start.delegated_task_id.clone(),
        work_started_at: start.work_started_at,
        restart_cancelled_background_work: None,
        source_plan_ref: command.source_plan_ref.as_ref().map(|reference| {
            OrchestrationV2RunSourcePlanRef {
                thread_id: reference.thread_id.clone(),
                plan_id: reference.plan_id.clone(),
            }
        }),
        delegated_completion: None,
        workspace_preparation: None,
        fresh_context: None,
        output_schema: start.output_schema.clone(),
        output: None,
        permission_denied: None,
    };
    let attempt = OrchestrationV2RunAttempt {
        id: start.attempt_id.clone(),
        native_thread_id: None,
        run_id: run_id.clone(),
        attempt_ordinal: 1,
        root_node_id: start.root_node_id.clone(),
        provider_instance_id: instance.clone(),
        provider_thread_id: provider_thread.id.clone(),
        provider_turn_id: None,
        reason: OrchestrationV2RunAttemptReason::Initial,
        status: OrchestrationV2RunAttemptStatus::Pending,
        started_at: None,
        completed_at: None,
        started_modes: None,
    };
    let root_node = OrchestrationV2ExecutionNode {
        id: start.root_node_id.clone(),
        thread_id: thread_id.clone(),
        run_id: Some(run_id.clone()),
        parent_node_id: None,
        root_node_id: start.root_node_id.clone(),
        kind: OrchestrationV2ExecutionNodeKind::RootTurn,
        status: OrchestrationV2ExecutionNodeStatus::Pending,
        counts_for_run: true,
        provider_thread_id: Some(provider_thread.id.clone()),
        provider_turn_id: None,
        native_item_ref: None,
        runtime_request_id: None,
        checkpoint_scope_id: Some(scope.id.clone()),
        started_at: None,
        completed_at: None,
    };
    let message = OrchestrationV2ConversationMessage {
        notification: start.notification.clone(),
        created_by: command.created_by,
        creation_source: command.creation_source,
        scheduled_task_id: command.scheduled_task_id.clone(),
        follows_thread_selection: None,
        sender_thread_id: command.sender_thread_id.clone(),
        linked_sender: command.linked_sender.clone(),
        idle_compaction: command.idle_compaction,
        workflow_script: None,
        id: command.message_id.clone(),
        thread_id: thread_id.clone(),
        run_id: Some(run_id.clone()),
        node_id: Some(start.root_node_id.clone()),
        role: OrchestrationV2LatestVisibleMessageSummaryRole::User,
        text: start.text.clone(),
        context: command.context.clone(),
        attachments: command.attachments.clone(),
        media_sizes: None,
        streaming: false,
        created_at: now,
        updated_at: now,
        delegated_completion: start.delegated_completion.clone(),
    };
    let model_switch = if context_handoff_id.is_some() {
        None
    } else {
        // Side chats do not show the parent's runs.
        let baseline = fork
            .as_ref()
            .filter(|_| !side_chat_fork)
            .and_then(|fork| fork.run.as_ref())
            .map(|run| &run.model_selection);
        messages::model_switch_since(plan, thread_id, selection, baseline)?
    };
    let turn_item =
        OrchestrationV2TurnItem::UserMessage(Box::new(OrchestrationV2TurnItemUserMessage {
            tool_non_execution_kind: None,
            tool_surface: None,
            tool_icon: None,
            tool_source: None,
            id: ids::user_turn_item(&command.message_id),
            thread_id: thread_id.clone(),
            run_id: Some(run_id.clone()),
            node_id: Some(start.root_node_id.clone()),
            provider_thread_id: Some(provider_thread.id.clone()),
            provider_turn_id: None,
            native_item_ref: None,
            parent_item_id: None,
            ordinal: ordinal * 100,
            status: OrchestrationV2TurnItemStatus::Completed,
            title: None,
            started_at: Some(now),
            completed_at: Some(now),
            updated_at: now,
            created_by: command.created_by,
            creation_source: command.creation_source,
            r#type: Default::default(),
            message_id: command.message_id.clone(),
            scheduled_task_id: command.scheduled_task_id.clone(),
            sender_thread_id: command.sender_thread_id.clone(),
            linked_sender: command.linked_sender.clone(),
            idle_compaction: command.idle_compaction,
            workflow_script: None,
            fresh_context: None,
            input_intent: OrchestrationV2UserMessageInputIntent::TurnStart,
            text: start.text.clone(),
            text_omitted: None,
            context: command.context.clone(),
            attachments: command.attachments.clone(),
            model_switch,
        }));

    // The row that says where the context came from.
    let portable_shown = portable_handoff.as_ref().filter(|_| !side_chat_fork);
    let switch_handoff = switch.as_ref().map(|(_, handoff)| handoff);
    let merge_handoff = merge.as_ref().map(|(_, _, handoff)| handoff);
    let shown = portable_shown
        .or(switch_handoff)
        .or(merge_handoff)
        .or(imported_handoff.as_ref());
    let handoff_item = shown.map(|shown| {
        let source_runs: Vec<&OrchestrationV2Run> = if portable_handoff.is_some() {
            fork.iter().filter_map(|fork| fork.run.as_ref()).collect()
        } else if switch_handoff.is_none() {
            merge.iter().map(|(_, run, _)| run).collect()
        } else {
            covered_runs.clone()
        };
        let mut instances: Vec<ProviderInstanceId> = Vec::new();
        for run in &source_runs {
            if !instances.contains(&run.provider_instance_id) {
                instances.push(run.provider_instance_id.clone());
            }
        }
        if source_runs.is_empty()
            && switch_handoff.is_some()
            && let Some(from) = &switch_from
        {
            instances.push(from.clone());
        }
        let selections: indexmap::IndexMap<_, _> = source_runs
            .iter()
            .map(|run| {
                (
                    (&run.model_selection.instance_id, &run.model_selection.model),
                    run.model_selection.clone(),
                )
            })
            .collect();
        let title = if portable_handoff.is_some() {
            "Fork context"
        } else if switch_handoff.is_some() {
            "Provider handoff"
        } else if merge_handoff.is_some() {
            "Merge-back context"
        } else {
            "Imported context"
        };
        OrchestrationV2TurnItem::Handoff(Box::new(OrchestrationV2TurnItemHandoff {
            tool_non_execution_kind: None,
            tool_surface: None,
            tool_icon: None,
            tool_source: None,
            id: ids::run_signal_turn_item(
                run_id,
                &format!("context-handoff:{}", shown.id.as_str()),
            ),
            thread_id: thread_id.clone(),
            run_id: Some(run_id.clone()),
            node_id: Some(start.root_node_id.clone()),
            provider_thread_id: Some(provider_thread.id.clone()),
            provider_turn_id: None,
            native_item_ref: None,
            parent_item_id: None,
            ordinal: ordinal * 100 - 1,
            status: OrchestrationV2TurnItemStatus::Completed,
            title: Some(title.to_owned()),
            started_at: Some(now),
            completed_at: Some(now),
            updated_at: now,
            r#type: Default::default(),
            context_handoff_id: shown.id.clone(),
            from_provider_thread_ids: shown.from_provider_thread_ids.clone(),
            to_provider_thread_id: shown.to_provider_thread_id.clone(),
            from_provider_instance_ids: instances,
            to_provider_instance_id: instance.clone(),
            from_model_selections: Some(selections.into_values().collect()),
            to_model: Some(selection.model.clone()),
            strategy: shown.strategy,
            summary: Some(shown.summary_text.clone()),
        }))
    });

    // How the pending transfers are resolved.
    let native_resolution = provider_thread
        .native_thread_ref
        .as_ref()
        .filter(|_| native_fork)
        .map(|reference| {
            Resolution::ProviderThreadRef(NativeResolution {
                strategy: Default::default(),
                provider_thread_ref: reference.clone(),
            })
        });
    let portable_resolution = portable_handoff
        .as_ref()
        .or(side_chat_handoff
            .as_ref()
            .filter(|_| side_chat_without_source))
        .filter(|_| fork.is_some())
        .map(|handoff| {
            Resolution::Member1(PortableResolution {
                strategy: Default::default(),
                context_handoff_id: handoff.id.clone(),
            })
        });

    // Events, in the order their ids are recorded.
    let of_run = |plan: &mut PlanBuilder<'_>| -> Result<_, Error> {
        Ok(plan.meta(thread_id)?.run(run_id).instance(instance))
    };
    let of_node = |plan: &mut PlanBuilder<'_>| -> Result<_, Error> {
        Ok(plan
            .meta(thread_id)?
            .run(run_id)
            .node(&start.root_node_id)
            .instance(instance))
    };
    let resolved = |transfer: &Transfer, status: TransferStatus, resolution: Option<Resolution>| {
        let mut transfer = transfer.clone();
        transfer.target_provider_instance_id = Some(instance.clone());
        transfer.target_run_id = Some(run_id.clone());
        transfer.status = status;
        transfer.resolution = resolution;
        transfer.error = None;
        transfer.updated_at = now;
        if status == TransferStatus::Consumed {
            transfer.consumed_at = Some(now);
        }
        transfer
    };
    if let Some(fork) = &fork {
        if native_fork {
            let meta = of_run(plan)?;
            let transfer = resolved(fork.transfer, TransferStatus::Pending, None);
            plan.push(meta, EventBody::ContextTransferUpdated(Box::new(transfer)));
        }
        if let Some(resolution) = &portable_resolution {
            let meta = of_run(plan)?;
            let transfer = resolved(
                fork.transfer,
                TransferStatus::ResolvedPortable,
                Some(resolution.clone()),
            );
            plan.push(meta, EventBody::ContextTransferUpdated(Box::new(transfer)));
        }
    }
    let meta = plan.meta(thread_id)?.instance(instance);
    plan.push(
        meta,
        EventBody::ProviderThreadUpdated(Box::new(provider_thread.clone())),
    );
    for handoff in [&portable_handoff, &side_chat_handoff, &imported_handoff]
        .into_iter()
        .flatten()
    {
        let meta = of_run(plan)?;
        plan.push(
            meta,
            EventBody::ContextHandoffUpdated(Box::new(handoff.clone())),
        );
    }
    if let Some((id, handoff)) = &switch
        && let Some(from_instance) = &switch_from
    {
        let source_point = match latest_handoff {
            Some(run) if !covered_runs.is_empty() => {
                let attempts = view.run_attempts(thread_id)?;
                thread_state::context_source_point_for_run(
                    thread_id,
                    &provider_threads,
                    &turns,
                    &attempts,
                    run,
                )
            }
            _ => OrchestrationV2ContextSourcePoint {
                thread_id: thread_id.clone(),
                run_id: None,
                checkpoint_id: None,
                turn_item_id: None,
                provider_thread_ref: None,
                provider_turn_ref: None,
            },
        };
        let base_point = match target_last_completed.filter(|_| !requires_full) {
            Some(run) => {
                let attempts = view.run_attempts(thread_id)?;
                Some(thread_state::context_source_point_for_run(
                    thread_id,
                    &provider_threads,
                    &turns,
                    &attempts,
                    run,
                ))
            }
            None => None,
        };
        let resolution = if handoff.strategy == Strategy::FullThreadSummary {
            Resolution::Member1(PortableResolution {
                strategy: Default::default(),
                context_handoff_id: handoff.id.clone(),
            })
        } else {
            Resolution::Member2(DeltaResolution {
                strategy: Default::default(),
                context_handoff_id: handoff.id.clone(),
            })
        };
        let transfer = Transfer {
            id: id.clone(),
            r#type: TransferType::ProviderHandoff,
            source_thread_id: thread_id.clone(),
            target_thread_id: thread_id.clone(),
            source_point,
            base_point,
            source_provider_instance_id: Some(from_instance.clone()),
            source_token_usage: None,
            target_provider_instance_id: Some(instance.clone()),
            target_run_id: Some(run_id.clone()),
            status: TransferStatus::Consumed,
            resolution: Some(resolution),
            created_by: command.created_by,
            error: None,
            created_at: now,
            updated_at: now,
            consumed_at: Some(now),
        };
        let meta = of_run(plan)?;
        plan.push(meta, EventBody::ContextTransferCreated(Box::new(transfer)));
        let meta = of_run(plan)?;
        plan.push(
            meta,
            EventBody::ContextHandoffUpdated(Box::new(handoff.clone())),
        );
    }
    if let Some((_, _, handoff)) = &merge {
        let meta = of_run(plan)?;
        plan.push(
            meta,
            EventBody::ContextHandoffUpdated(Box::new(handoff.clone())),
        );
    }
    for superseded in merge_backs
        .iter()
        .filter(|transfer| merge_back.is_none_or(|latest| latest.id != transfer.id))
    {
        let mut transfer = (*superseded).clone();
        transfer.status = TransferStatus::Superseded;
        transfer.error = Some(merge_back.map_or_else(
            || "Superseded while consuming merge-back transfer.".to_owned(),
            |latest| format!("Superseded by merge-back transfer {}.", latest.id.as_str()),
        ));
        transfer.updated_at = now;
        let meta = of_run(plan)?;
        plan.push(meta, EventBody::ContextTransferUpdated(Box::new(transfer)));
    }
    if let Some((transfer, _, handoff)) = &merge {
        let resolution = Resolution::Member3(ForkDeltaResolution {
            strategy: Default::default(),
            context_handoff_id: handoff.id.clone(),
        });
        let transfer = resolved(transfer, TransferStatus::Consumed, Some(resolution));
        let meta = of_run(plan)?;
        plan.push(meta, EventBody::ContextTransferUpdated(Box::new(transfer)));
    }
    let meta = of_node(plan)?;
    plan.push(meta, EventBody::RunCreated(Box::new(run)));
    if let Some(source_plan) = &start.source_plan {
        let mut completed = source_plan.clone();
        completed.status = OrchestrationV2PlanArtifactProposedPlanStatus::Completed;
        let mut meta = plan
            .meta(&source_plan.thread_id)?
            .node(&source_plan.node_id);
        if let Some(run_id) = &source_plan.run_id {
            meta = meta.run(run_id);
        }
        plan.push(
            meta,
            EventBody::PlanUpdated(Box::new(OrchestrationV2PlanArtifact::ProposedPlan(
                completed,
            ))),
        );
    }
    let meta = of_node(plan)?;
    plan.push(meta, EventBody::RunAttemptCreated(Box::new(attempt)));
    let meta = of_node(plan)?;
    plan.push(meta, EventBody::NodeUpdated(Box::new(root_node)));
    let meta = of_node(plan)?;
    plan.push(meta, EventBody::CheckpointScopeCreated(Box::new(scope)));
    if let Some(item) = handoff_item {
        let meta = of_node(plan)?;
        plan.push(meta, EventBody::TurnItemUpdated(Box::new(item)));
    }
    let meta = of_node(plan)?;
    plan.push(meta, EventBody::MessageUpdated(Box::new(message.clone())));
    // A completion's row names the tasks of the run that delegated them.
    let tasks: Vec<_> = plan
        .subagents(thread_id)?
        .into_iter()
        .filter(|task| {
            message
                .delegated_completion
                .as_ref()
                .is_none_or(|completion| task.run_id.as_ref() == Some(&completion.parent_run_id))
        })
        .collect();
    let item = notification::notification_turn_item(turn_item, &message, &tasks);
    let meta = of_node(plan)?;
    plan.push(meta, EventBody::TurnItemUpdated(Box::new(item)));
    if let Some(fork) = &fork
        && let Some(resolution) = native_resolution.or(portable_resolution)
    {
        let transfer = resolved(fork.transfer, TransferStatus::Consumed, Some(resolution));
        let meta = of_run(plan)?;
        plan.push(meta, EventBody::ContextTransferUpdated(Box::new(transfer)));
    }

    let detail = if can_resume {
        "Provider account changed; continuing the native thread."
    } else {
        "Provider or model selection changed."
    };
    for session in &start.sessions_to_detach {
        let meta = plan
            .meta(thread_id)?
            .driver(&session.driver)
            .instance(&session.provider_instance_id);
        plan.push(
            meta,
            EventBody::ProviderSessionDetached(Box::new(OrchestrationV2ProviderSessionDetached {
                provider_session_id: session.id.clone(),
                detached_at: now,
                reason: Some(detail.to_owned()),
            })),
        );
        let carried = active.filter(|active| {
            can_resume && active.provider_session_id.as_ref() == Some(&session.id)
        });
        plan.effect(
            format!(
                "effect:{}:provider-session.detach:{}",
                command_id.as_str(),
                session.id.as_str()
            ),
            thread_id,
            EffectRequest::ProviderSessionDetach {
                provider_session_id: session.id.clone(),
                detail: Some(detail.to_owned()),
                revoke_mcp_credential: None,
                handoff_provider_thread: carried.map(|thread| Box::new(thread.clone())),
                handoff_run_id: carried.map(|_| run_id.clone()),
            },
        );
    }
    plan.effect(
        format!(
            "effect:{}:provider-turn.start:{}",
            command_id.as_str(),
            run_id.as_str()
        ),
        thread_id,
        EffectRequest::ProviderTurnStart {
            run_id: run_id.clone(),
        },
    );
    Ok(())
}

/// The newest root thread of `instance` that can still be resumed.
fn resumable_thread(
    plan: &PlanBuilder<'_>,
    thread_id: &ThreadId,
    provider_threads: &[OrchestrationV2ProviderThread],
    runs: &[OrchestrationV2Run],
    items: &[OrchestrationV2TurnItem],
    instance: &ProviderInstanceId,
) -> Result<Option<OrchestrationV2ProviderThread>, Error> {
    // Only a thread that ran on several instances can hold a session another one compacted past.
    let instances: BTreeSet<&ProviderInstanceId> = provider_threads
        .iter()
        .filter(|thread| {
            thread.app_thread_id.as_ref() == Some(thread_id) && thread.owner_node_id.is_none()
        })
        .map(|thread| &thread.provider_instance_id)
        .collect();
    let retired = if instances.len() > 1 {
        let compactions = plan
            .decision()
            .view
            .turn_items_of_type(thread_id, "compaction")?;
        thread_state::provider_threads_retired_by_compaction(
            thread_id,
            provider_threads,
            runs,
            items,
            &compactions,
        )
    } else {
        Default::default()
    };
    Ok(thread_state::root_provider_threads_for_provider(
        thread_id,
        provider_threads,
        runs,
        items,
        instance,
        &retired,
    )
    .first()
    .map(|thread| (*thread).clone()))
}

pub(crate) fn state_name(handoff: Option<&OrchestrationV2ThreadHandoff>) -> Option<&'static str> {
    handoff.map(|handoff| match handoff {
        OrchestrationV2ThreadHandoff::Pending(_) => "pending",
        OrchestrationV2ThreadHandoff::Departing(_) => "departing",
        OrchestrationV2ThreadHandoff::Departed(_) => "departed",
        OrchestrationV2ThreadHandoff::Failed(_) => "failed",
    })
}

/// `thread.handoff.update`: the states of a move to another machine.
pub(super) fn decide(plan: &mut PlanBuilder<'_>, command: &Command) -> Result<(), Error> {
    use OrchestrationV2ThreadHandoff as Move;

    let Command::Server(command) = command else {
        return Ok(());
    };
    let ServerCommand::ThreadHandoffUpdate {
        command_id,
        thread_id,
        expected,
        expected_handoff_id,
        expected_instruction_revision,
        handoff,
        accept_request_id,
    } = command.as_ref()
    else {
        return Ok(());
    };
    let decision = plan.decision();
    let now = decision.now;
    let refuse = |cause: String| policy::refused(command_id, "thread.handoff.update", cause);
    let thread = plan
        .thread(thread_id)?
        .ok_or_else(|| Error::ThreadNotFound {
            thread_id: thread_id.clone(),
        })?;
    if thread.deleted_at.is_some() {
        return Err(refuse(format!("Thread {} is deleted.", thread_id.as_str())));
    }
    let current = state_name(thread.handoff.as_ref());
    if current != expected.as_deref() {
        return Err(refuse(match current {
            None => "This thread is not being moved.".to_owned(),
            Some(current) => format!(
                "This thread's move is {current}, not {}.",
                expected.as_deref().unwrap_or("absent")
            ),
        }));
    }
    let next = handoff.as_deref();
    // A slow probe, cancel or result from a previous move must not settle its replacement.
    let owner = match &thread.handoff {
        Some(Move::Pending(previous)) => Some(&previous.handoff_id),
        Some(Move::Departing(previous)) => Some(&previous.handoff_id),
        Some(Move::Failed(previous)) if next.is_none() => Some(&previous.handoff_id),
        _ => None,
    };
    let next_id = match next {
        Some(Move::Pending(pending)) => Some(&pending.handoff_id),
        Some(Move::Departing(departing)) => Some(&departing.handoff_id),
        Some(Move::Departed(departed)) => Some(&departed.handoff_id),
        Some(Move::Failed(failed)) => Some(&failed.handoff_id),
        None => None,
    };
    let legacy = |handoff: Option<&Move>| {
        matches!(handoff, Some(Move::Departing(move_))
            if move_.target.is_none() && move_.boundary.is_none())
    };
    // Older departures carried their id only in the next state. A cancellation has no
    // next state, so it always needs an explicit id.
    let expected_id = if expected_handoff_id.is_none() && legacy(thread.handoff.as_ref()) {
        next_id
    } else {
        expected_handoff_id.as_ref()
    };
    if owner != expected_id
        || owner
            .zip(next_id)
            .is_some_and(|(current, new)| current != new)
    {
        return Err(refuse("That move is no longer current.".to_owned()));
    }
    if matches!(next, Some(Move::Pending(_) | Move::Departing(_))) && current != Some("departing") {
        if thread.archived_at.is_some() {
            return Err(refuse("Unarchive the thread to move it.".to_owned()));
        }
        if matches!(thread.imported_turn, Some(Some(_))) {
            return Err(refuse(
                "Retry or replace the imported instruction before moving this chat again."
                    .to_owned(),
            ));
        }
        // Check every open rewind, including a retry that no longer has the latest request id.
        if decision
            .view
            .conn()
            .prepare_cached(
                "SELECT 1 FROM outbox WHERE thread_id = ?1 AND status IN ('pending', 'running')
             AND type = 'provider-thread.rollback'",
            )?
            .exists([thread_id.as_str()])?
        {
            return Err(refuse(
                "Wait for the thread to finish rewinding before moving it.".to_owned(),
            ));
        }
        let ready = crate::store::moved::readiness(decision.view.conn(), thread_id)?;
        if expected_instruction_revision
            .is_some_and(|revision| revision != ready.instruction_revision)
        {
            return Err(refuse(
                "The instructions changed. Review the thread before moving it.".to_owned(),
            ));
        }
        if let Some(Move::Pending(pending)) = next {
            ready
                .schedule(pending)
                .map_err(|why| refuse(why.to_owned()))?;
            if pending.stop_first
                && let Some(boundary) = &pending.boundary
            {
                super::stop::for_move(plan, command_id, thread_id, &boundary.run_id)?;
            }
        } else {
            let pending = match &thread.handoff {
                Some(Move::Pending(pending)) => Some(pending),
                _ => None,
            };
            // Legacy metadata required only an idle thread. A transfer cannot pack
            // without a confirmed target, and a pending move always needs its boundary.
            let can_depart = if pending.is_none() && legacy(next) {
                decision.view.live_runs(thread_id)?.is_empty()
            } else {
                ready
                    .depart(pending)
                    .map_err(|why| refuse(why.to_owned()))?
            };
            if !can_depart {
                return Err(refuse(
                    "A thread moves only while no turn runs or waits on it.".to_owned(),
                ));
            }
        }
    }
    if let Some(request_id) = accept_request_id {
        let runs = decision.view.runs(thread_id)?;
        let (handoff_id, environment_id, label) = match next {
            Some(OrchestrationV2ThreadHandoff::Pending(next)) => {
                (&next.handoff_id, &next.environment_id, &next.label)
            }
            Some(OrchestrationV2ThreadHandoff::Departing(next)) => {
                (&next.handoff_id, &next.environment_id, &next.label)
            }
            _ => {
                return Err(refuse(
                    "A move request can only be accepted when starting a move.".to_owned(),
                ));
            }
        };
        let request = decision
            .view
            .turn_item(request_id)?
            .filter(|item| item.item_thread_id() == thread_id);
        let Some(OrchestrationV2TurnItem::HandoffRequest(mut request)) = request else {
            return Err(refuse(
                "This request to move the thread was already answered.".to_owned(),
            ));
        };
        if request.handoff_status != OrchestrationV2HandoffRequestStatus::Pending {
            return Err(refuse(
                "This request to move the thread was already answered.".to_owned(),
            ));
        }
        let Some(run) = runs
            .iter()
            .find(|run| Some(&run.id) == request.run_id.as_ref())
        else {
            return Err(refuse(
                "The move request's run no longer exists.".to_owned(),
            ));
        };
        request.handoff_status = OrchestrationV2HandoffRequestStatus::Accepted;
        request.status = OrchestrationV2TurnItemStatus::Completed;
        request.completed_at = Some(now);
        request.updated_at = now;
        request.accepted_environment_id = Some(environment_id.clone());
        request.accepted_label = Some(label.clone());
        request.accepted_handoff_id = Some(handoff_id.clone());
        request_updated(
            plan,
            thread_id,
            run,
            OrchestrationV2TurnItem::HandoffRequest(request),
        )?;
    }
    // The agent that asked reads its card, not the thread's move.
    if let Some(OrchestrationV2ThreadHandoff::Failed(failed)) = next {
        let runs = decision.view.runs(thread_id)?;
        for item in decision
            .view
            .turn_items_of_type(thread_id, "handoff_request")?
        {
            let OrchestrationV2TurnItem::HandoffRequest(mut request) = item else {
                continue;
            };
            if request.handoff_status != OrchestrationV2HandoffRequestStatus::Accepted
                || request.accepted_handoff_id.as_ref() != Some(&failed.handoff_id)
                || request.failure.is_some()
            {
                continue;
            }
            let Some(run) = runs
                .iter()
                .find(|run| Some(&run.id) == request.run_id.as_ref())
            else {
                continue;
            };
            request.failure = Some(failed.last_error.clone());
            request.updated_at = now;
            request_updated(
                plan,
                thread_id,
                run,
                OrchestrationV2TurnItem::HandoffRequest(request),
            )?;
        }
    }
    let mut updated = (*thread).clone();
    updated.handoff = next.cloned();
    updated.updated_at = now;
    let meta = plan.meta(thread_id)?.instance(&thread.provider_instance_id);
    plan.push(
        meta,
        EventBody::Thread(ThreadEvent::ThreadMetadataUpdated, Box::new(updated)),
    );
    Ok(())
}

fn request_updated(
    plan: &mut PlanBuilder<'_>,
    thread_id: &ThreadId,
    run: &OrchestrationV2Run,
    request: OrchestrationV2TurnItem,
) -> Result<(), Error> {
    let node_id: Option<NodeId> = request.item_node_id().cloned();
    let mut meta = plan
        .meta(thread_id)?
        .run(&run.id)
        .instance(&run.provider_instance_id);
    if let Some(node_id) = &node_id {
        meta = meta.node(node_id);
    }
    plan.push(meta, EventBody::TurnItemUpdated(Box::new(request)));
    Ok(())
}
