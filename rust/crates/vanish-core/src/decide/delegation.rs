//! Delegated tasks, created-thread records and completion delivery: what a parent thread knows
//! about the work it handed to another thread, and how the results come back to it. Tasks run on
//! another server of the user are records and commands only; their transport comes later.
//! Package D.

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::rc::Rc;

use serde_json::Value;
use vanish_contracts::{
    ContextTransferId, DateTimeUtc, MessageId, NodeId, OrchestrationV2Actor,
    OrchestrationV2AppThread, OrchestrationV2AppThreadForkedFrom,
    OrchestrationV2AppThreadForkedFromNode, OrchestrationV2AppThreadLineage,
    OrchestrationV2AppThreadLineageRelationshipToParent, OrchestrationV2Command as ClientCommand,
    OrchestrationV2CommandDelegatedTaskRequest,
    OrchestrationV2CommandDelegatedTaskRequestCompletionWake as CompletionWake,
    OrchestrationV2CommandMessageDispatch, OrchestrationV2CommandThreadCreatedRecord,
    OrchestrationV2ContextTransfer, OrchestrationV2ContextTransferStatus,
    OrchestrationV2ContextTransferType, OrchestrationV2ConversationMessage,
    OrchestrationV2ConversationMessageDelegatedCompletion, OrchestrationV2CreationSource,
    OrchestrationV2DelegatedCompletionCohort,
    OrchestrationV2DelegatedCompletionCohortDisposition as Disposition,
    OrchestrationV2DelegatedCompletionDelivery, OrchestrationV2DelegatedCompletionTaskDelivery,
    OrchestrationV2DelegatedCompletionTaskDeliveryState as DeliveryState,
    OrchestrationV2DomainEventThreadArchivedType as ThreadEvent, OrchestrationV2ExecutionNode,
    OrchestrationV2ExecutionNodeKind, OrchestrationV2ExecutionNodeStatus as NodeStatus,
    OrchestrationV2NotificationSource, OrchestrationV2ProviderThread, OrchestrationV2ProviderTurn,
    OrchestrationV2RemoteTaskChild, OrchestrationV2Run, OrchestrationV2RunAttempt,
    OrchestrationV2RunStatus as RunStatus, OrchestrationV2Subagent, OrchestrationV2SubagentOrigin,
    OrchestrationV2TurnItem, OrchestrationV2TurnItemStatus as ItemStatus,
    OrchestrationV2TurnItemSubagent, OrchestrationV2TurnItemThreadCreated, ProviderDriverKind,
    ProviderInstanceId, RunId, ThreadId, TurnItemId,
};

use super::background::{BACKGROUND_ITEM_TYPES, Background, task_holds_completion};
use super::items::TurnItemExt as _;
use super::{PlanBuilder, messages, policy, queue, text, thread_state};
use crate::ids;
use crate::model::{Command, DomainEvent, Error, EventBody, IdRequest, ServerCommand};

/// How many bytes of child results one wake carries before it points at `task_status`.
const DELEGATED_RESULT_INLINE_BYTES: usize = 16_000;

pub(crate) fn is_terminal_task(status: ItemStatus) -> bool {
    matches!(
        status,
        ItemStatus::Completed
            | ItemStatus::Failed
            | ItemStatus::Cancelled
            | ItemStatus::Interrupted
    )
}

/// Waiting runs only drain output after their turn: the agent is done and still needs a wake.
pub(crate) fn is_live_run(run: &OrchestrationV2Run) -> bool {
    matches!(
        run.status,
        RunStatus::Preparing | RunStatus::Starting | RunStatus::Running
    )
}

fn is_app_owned(task: &OrchestrationV2Subagent) -> bool {
    task.origin == OrchestrationV2SubagentOrigin::AppOwned
}

fn delivery_state(task: &OrchestrationV2Subagent) -> Option<DeliveryState> {
    task.completion_delivery
        .as_ref()
        .map(|delivery| delivery.state)
}

fn delivery(state: DeliveryState) -> OrchestrationV2DelegatedCompletionTaskDelivery {
    OrchestrationV2DelegatedCompletionTaskDelivery {
        state,
        observed_by_run_id: None,
        shared_remote_result: None,
    }
}

/// The notice a parent reads when its tasks finish (`delegatedCompletionWakeDetail`).
pub(crate) fn completion_wake_detail(
    task_ids: &[NodeId],
    tasks: &[OrchestrationV2Subagent],
) -> String {
    let mut remaining = DELEGATED_RESULT_INLINE_BYTES;
    let mut details = Vec::with_capacity(task_ids.len());
    for task_id in task_ids {
        let task = tasks.iter().find(|task| task.id == *task_id);
        let label = match task {
            None => format!(
                "Delegated task {} reached a terminal state",
                task_id.as_str()
            ),
            Some(task) => {
                let mut label = "Delegated task ".to_owned();
                let title = task.title.as_deref().map(text::collapse_whitespace);
                if let Some(title) = title.filter(|title| !title.is_empty()) {
                    let _ = write!(label, "\"{title}\" ");
                }
                let _ = write!(label, "[{}]", task.status.as_str());
                if let Some(child) = &task.child_thread_id {
                    let _ = write!(label, " in child thread {}", child.as_str());
                }
                let id = task_id.as_str();
                let last: String = {
                    let skipped = id.chars().count().saturating_sub(4);
                    id.chars().skip(skipped).collect()
                };
                let _ = write!(label, " (\u{2026}{last})");
                label
            }
        };
        if let Some(result) = task.and_then(|task| task.result.as_deref()) {
            let detail = format!("{label}:\n{result}");
            if detail.len() <= remaining {
                remaining -= detail.len();
                details.push(detail);
                continue;
            }
        }
        details.push(format!(
            "{label}. Use task_status with taskId {} to read the result.",
            task_id.as_str()
        ));
    }
    details.join("\n\n")
}

pub(crate) fn subagent_thread_title(
    parent_title: &str,
    title: Option<&str>,
    prompt: &str,
    ordinal: u64,
) -> String {
    let trimmed = |value: &str| Some(value.trim().to_owned()).filter(|value| !value.is_empty());
    let Some(detail) = title.and_then(trimmed).or_else(|| trimmed(prompt)) else {
        return format!("{parent_title} subagent {ordinal}");
    };
    if text::utf16_len(&detail) <= 72 {
        detail
    } else {
        format!("{}...", text::grapheme_prefix(&detail, 69))
    }
}

/// A subagent's thread: its parent's settings, none of its parent's own history.
#[allow(clippy::too_many_arguments)]
pub(crate) fn subagent_child_thread(
    parent: &OrchestrationV2AppThread,
    child_thread_id: ThreadId,
    parent_node_id: NodeId,
    model_selection: vanish_contracts::ModelSelection,
    title: String,
    created_by: OrchestrationV2Actor,
    creation_source: OrchestrationV2CreationSource,
    now: DateTimeUtc,
) -> OrchestrationV2AppThread {
    OrchestrationV2AppThread {
        created_by,
        creation_source,
        id: child_thread_id,
        title,
        title_regeneration: Some(None),
        title_renamed: Some(false),
        linked_pull_request: Some(None),
        pull_requests: Some(Vec::new()),
        history_origin: None,
        delegated_from: None,
        launched_from: None,
        handoff: None,
        group: None,
        provider_instance_id: model_selection.instance_id.clone(),
        model_selection,
        active_provider_thread_id: None,
        lineage: OrchestrationV2AppThreadLineage {
            parent_thread_id: Some(parent.id.clone()),
            relationship_to_parent: Some(
                OrchestrationV2AppThreadLineageRelationshipToParent::Subagent,
            ),
            root_thread_id: parent.lineage.root_thread_id.clone(),
            side_chat: None,
            side_chat_context_thread_id: None,
            workflow_step: None,
        },
        forked_from: Some(OrchestrationV2AppThreadForkedFrom::Node(
            OrchestrationV2AppThreadForkedFromNode {
                r#type: Default::default(),
                node_id: parent_node_id,
            },
        )),
        created_at: now,
        updated_at: now,
        archived_at: None,
        settled_override: None,
        settled_at: None,
        snoozed_until: Some(None),
        snoozed_at: Some(None),
        pinned_at: Some(None),
        pin_order_key: Some(None),
        auto_settle_disabled_at: Some(None),
        last_visited_at: None,
        deleted_at: None,
        ..parent.clone()
    }
}

mod finalize;

pub(crate) use finalize::is_unread_steer;

// Reads.

fn thread(
    plan: &PlanBuilder<'_>,
    thread_id: &ThreadId,
) -> Result<Rc<OrchestrationV2AppThread>, Error> {
    plan.thread(thread_id)?.ok_or_else(|| Error::Projection {
        thread_id: thread_id.clone(),
        cause: None,
    })
}

fn find_run(
    plan: &PlanBuilder<'_>,
    thread_id: &ThreadId,
    run_id: &RunId,
) -> Result<Option<OrchestrationV2Run>, Error> {
    Ok(plan
        .run_window(thread_id, &[run_id])?
        .into_iter()
        .find(|run| run.id == *run_id))
}

/// The task, as the planned events leave it, when it belongs to the thread.
fn find_task(
    plan: &PlanBuilder<'_>,
    thread_id: &ThreadId,
    task_id: &NodeId,
) -> Result<Option<OrchestrationV2Subagent>, Error> {
    let planned = plan.events().iter().rev().find_map(|event| match event {
        DomainEvent::SubagentUpdated(event) if event.payload.id == *task_id => {
            Some(event.payload.clone())
        }
        _ => None,
    });
    let task = match planned {
        Some(task) => Some(task),
        None => plan.decision().view.subagent(task_id)?,
    };
    Ok(task.filter(|task| task.thread_id == *thread_id))
}

/// The tasks a run started, as the planned events leave them.
fn run_tasks(
    plan: &PlanBuilder<'_>,
    thread_id: &ThreadId,
    run_id: &RunId,
) -> Result<Vec<OrchestrationV2Subagent>, Error> {
    let mut tasks = plan.decision().view.run_subagents(thread_id, run_id)?;
    for event in plan.events() {
        if let DomainEvent::SubagentUpdated(event) = event
            && event.payload.thread_id == *thread_id
            && event.payload.run_id.as_ref() == Some(run_id)
        {
            match tasks.iter_mut().find(|task| task.id == event.payload.id) {
                Some(task) => *task = event.payload.clone(),
                None => tasks.push(event.payload.clone()),
            }
        }
    }
    Ok(tasks)
}

fn thread_tasks(
    plan: &PlanBuilder<'_>,
    thread_id: &ThreadId,
) -> Result<Vec<OrchestrationV2Subagent>, Error> {
    plan.decision().view.bodies(
        "subagents",
        "SELECT body FROM subagents WHERE thread_id = ?1 ORDER BY rowid",
        [thread_id.as_str()],
    )
}

fn count(plan: &PlanBuilder<'_>, sql: &str, thread_id: &ThreadId) -> Result<u64, Error> {
    let count: i64 = plan
        .decision()
        .view
        .conn()
        .query_row(sql, [thread_id.as_str()], |row| row.get(0))?;
    Ok(u64::try_from(count).unwrap_or(0))
}

/// The provider turn of a run's latest attempt.
fn run_turn(
    plan: &PlanBuilder<'_>,
    thread_id: &ThreadId,
    run: &OrchestrationV2Run,
) -> Result<
    (
        Vec<OrchestrationV2ProviderTurn>,
        Vec<OrchestrationV2RunAttempt>,
    ),
    Error,
> {
    let view = plan.decision().view;
    let mut turns: Vec<OrchestrationV2ProviderTurn> =
        view.run_records(thread_id, "provider_turn", &run.id)?;
    let attempts: Vec<OrchestrationV2RunAttempt> =
        view.run_records(thread_id, "attempt", &run.id)?;
    // A turn stored under no run is still named by its attempt.
    if turns.is_empty()
        && let Some(turn_id) = attempts
            .iter()
            .find(|attempt| Some(&attempt.id) == run.active_attempt_id.as_ref())
            .and_then(|attempt| attempt.provider_turn_id.as_ref())
    {
        turns.extend(view.record("provider_turn", turn_id.as_str())?);
    }
    Ok((turns, attempts))
}

pub(super) fn provider_turn_id(
    plan: &PlanBuilder<'_>,
    thread_id: &ThreadId,
    run: &OrchestrationV2Run,
) -> Result<Option<vanish_contracts::ProviderTurnId>, Error> {
    let (turns, attempts) = run_turn(plan, thread_id, run)?;
    Ok(thread_state::provider_turn_for_run(&turns, &attempts, run).map(|turn| turn.id.clone()))
}

fn driver_of(
    plan: &PlanBuilder<'_>,
    command: &Command,
    instance: &ProviderInstanceId,
) -> Result<ProviderDriverKind, Error> {
    plan.decision()
        .facts
        .providers
        .get(instance)
        .and_then(|provider| provider.driver.clone())
        .ok_or_else(|| Error::ProviderAdapter {
            command_id: command.command_id().clone(),
            provider_instance_id: instance.clone(),
            cause: None,
        })
}

fn refused(command: &Command, cause: impl Into<String>) -> Error {
    policy::refused(command.command_id(), &command.type_name(), cause)
}

// Events.

fn push_run(
    plan: &mut PlanBuilder<'_>,
    run: OrchestrationV2Run,
    at: DateTimeUtc,
) -> Result<(), Error> {
    let mut meta = plan.meta(&run.thread_id)?.of_run(&run);
    meta.occurred_at = at;
    plan.push(meta, EventBody::RunUpdated(Box::new(run)));
    Ok(())
}

/// `subagent.updated`. Some writers name the provider instance, others do not.
fn push_task(
    plan: &mut PlanBuilder<'_>,
    task: OrchestrationV2Subagent,
    with_instance: bool,
    at: DateTimeUtc,
) -> Result<(), Error> {
    let mut meta = plan
        .meta(&task.thread_id)?
        .node(&task.id)
        .driver(&task.driver);
    if let Some(run_id) = &task.run_id {
        meta = meta.run(run_id);
    }
    if with_instance {
        meta = meta.instance(&task.provider_instance_id);
    }
    meta.occurred_at = at;
    plan.push(meta, EventBody::SubagentUpdated(Box::new(task)));
    Ok(())
}

// Completion delivery.

/// The queued or running wake that carries a delivery: the run of its message.
fn delivery_run(
    plan: &PlanBuilder<'_>,
    thread_id: &ThreadId,
    delivery: Option<&OrchestrationV2DelegatedCompletionDelivery>,
) -> Result<
    (
        Option<OrchestrationV2ConversationMessage>,
        Option<OrchestrationV2Run>,
    ),
    Error,
> {
    let Some(delivery) = delivery else {
        return Ok((None, None));
    };
    let message = plan
        .message(&delivery.message_id)?
        .filter(|message| message.thread_id == *thread_id);
    let run = match message.as_ref().and_then(|message| message.run_id.as_ref()) {
        Some(run_id) => find_run(plan, thread_id, run_id)?,
        None => None,
    };
    Ok((message, run))
}

/// The wake message rewritten for the tasks its delivery now carries.
fn wake_message(
    plan: &PlanBuilder<'_>,
    parent_run_id: &RunId,
    generation: u64,
    task_ids: &[NodeId],
    mut message: OrchestrationV2ConversationMessage,
    updated: Option<&OrchestrationV2Subagent>,
    now: DateTimeUtc,
) -> Result<OrchestrationV2ConversationMessage, Error> {
    let mut tasks = Vec::with_capacity(task_ids.len());
    for task_id in task_ids {
        match updated.filter(|task| task.id == *task_id) {
            Some(task) => tasks.push(task.clone()),
            None => tasks.extend(find_task(plan, &message.thread_id, task_id)?),
        }
    }
    message.text = completion_wake_detail(task_ids, &tasks);
    message.delegated_completion = Some(OrchestrationV2ConversationMessageDelegatedCompletion {
        parent_run_id: parent_run_id.clone(),
        generation,
        task_ids: task_ids.to_vec(),
    });
    message.updated_at = now;
    Ok(message)
}

/// What a finished task does to its parent's records.
pub(crate) struct CompletionPlan {
    pub task: OrchestrationV2Subagent,
    pub parent_run: Option<OrchestrationV2Run>,
    pub message: Option<OrchestrationV2ConversationMessage>,
}

impl CompletionPlan {
    fn task_only(task: OrchestrationV2Subagent) -> Self {
        Self {
            task,
            parent_run: None,
            message: None,
        }
    }

    /// The `run.updated` and `message.updated` of the parent.
    pub(crate) fn push_parent(
        self,
        plan: &mut PlanBuilder<'_>,
        parent: &OrchestrationV2AppThread,
        now: DateTimeUtc,
    ) -> Result<(), Error> {
        let instance = self.parent_run.as_ref().map_or_else(
            || parent.provider_instance_id.clone(),
            |run| run.provider_instance_id.clone(),
        );
        if let Some(run) = self.parent_run {
            push_run(plan, run, now)?;
        }
        if let Some(message) = self.message {
            let mut meta = plan.meta(&parent.id)?.instance(&instance);
            if let Some(run_id) = &message.run_id {
                meta = meta.run(run_id);
            }
            if let Some(node_id) = &message.node_id {
                meta = meta.node(node_id);
            }
            meta.occurred_at = now;
            plan.push(meta, EventBody::MessageUpdated(Box::new(message)));
        }
        Ok(())
    }
}

/// `planDelegatedCompletionDelivery`: whether the finished `task` wakes its parent, joins the
/// wake already waiting, or waits its turn. `updated` is the task's row as it is being written.
pub(crate) fn plan_completion_delivery(
    plan: &PlanBuilder<'_>,
    parent: &OrchestrationV2AppThread,
    parent_run: Option<&OrchestrationV2Run>,
    task: &OrchestrationV2Subagent,
    mut updated: OrchestrationV2Subagent,
) -> Result<CompletionPlan, Error> {
    let now = plan.decision().now;
    if matches!(
        delivery_state(&updated),
        Some(DeliveryState::Acknowledged | DeliveryState::Delivered | DeliveryState::Disposed)
    ) {
        return Ok(CompletionPlan::task_only(updated));
    }
    let open_parent = parent_run.filter(|run| {
        parent.archived_at.is_none()
            && parent.deleted_at.is_none()
            && run
                .delegated_completion
                .as_ref()
                .is_none_or(|cohort| cohort.disposition == Disposition::Open)
    });
    let Some(parent_run) = open_parent else {
        updated.completion_delivery = Some(delivery(DeliveryState::Disposed));
        return Ok(CompletionPlan::task_only(updated));
    };
    // `settled_only` relies on a blocking wait that ends with the spawning turn.
    if task.completion_wake.unwrap_or(CompletionWake::SettledOnly) == CompletionWake::SettledOnly
        && is_live_run(parent_run)
    {
        return Ok(CompletionPlan::task_only(updated));
    }

    let cohort = parent_run.delegated_completion.as_ref();
    let waiting = cohort.and_then(|cohort| cohort.delivery.as_ref());
    let (message, wake_run) = delivery_run(plan, &parent.id, waiting)?;
    let with_delivery = |next_generation: u64, delivery| {
        let mut run = parent_run.clone();
        run.delegated_completion = Some(OrchestrationV2DelegatedCompletionCohort {
            disposition: Disposition::Open,
            reopened_after_stop: cohort.and_then(|cohort| cohort.reopened_after_stop),
            next_generation,
            delivery: Some(delivery),
        });
        run
    };
    if let (Some(cohort), Some(waiting)) = (cohort, waiting) {
        let mut task_ids = waiting.task_ids.clone();
        if !task_ids.contains(&task.id) {
            task_ids.push(task.id.clone());
        }
        let queued = wake_run.as_ref().is_some_and(|run| {
            run.status == RunStatus::Queued && run.user_message_id == waiting.message_id
        });
        // The terminal-run reaction reserves successor wakes: racing siblings stay pending.
        if wake_run.is_some() && !queued {
            updated.completion_delivery = Some(delivery(DeliveryState::Pending));
            return Ok(CompletionPlan::task_only(updated));
        }
        updated.completion_delivery = Some(delivery(DeliveryState::Claimed));
        let parent_run = with_delivery(
            cohort.next_generation,
            OrchestrationV2DelegatedCompletionDelivery {
                task_ids: task_ids.clone(),
                ..waiting.clone()
            },
        );
        let message = match message {
            Some(message) if queued => Some(wake_message(
                plan,
                &parent_run.id,
                waiting.generation,
                &task_ids,
                message,
                Some(&updated),
                now,
            )?),
            _ => None,
        };
        return Ok(CompletionPlan {
            task: updated,
            parent_run: Some(parent_run),
            message,
        });
    }

    let generation = cohort.map_or(1, |cohort| cohort.next_generation);
    let message_id = allocate_message(plan, &parent_run.thread_id)?;
    updated.completion_delivery = Some(delivery(DeliveryState::Claimed));
    let parent_run = with_delivery(
        generation + 1,
        OrchestrationV2DelegatedCompletionDelivery {
            generation,
            message_id,
            task_ids: vec![task.id.clone()],
        },
    );
    Ok(CompletionPlan {
        task: updated,
        parent_run: Some(parent_run),
        message: None,
    })
}

fn allocate_message(plan: &PlanBuilder<'_>, thread_id: &ThreadId) -> Result<MessageId, Error> {
    let ordinal = count(
        plan,
        "SELECT COUNT(*) FROM messages WHERE thread_id = ?1",
        thread_id,
    )? + 1;
    let id = plan.allocate(IdRequest::Message { thread_id, ordinal });
    MessageId::new(id.as_str()).map_err(|_| Error::Projection {
        thread_id: thread_id.clone(),
        cause: Some(format!("the message id {id:?} is not valid")),
    })
}

/// A completion wake that reached the parent is delivered, and takes the tasks that finished
/// meanwhile as the next one (`acceptDelegatedCompletionDelivery`). Returns the parent run.
pub(super) fn accept_completion_delivery(
    plan: &mut PlanBuilder<'_>,
    thread_id: &ThreadId,
    message_id: &MessageId,
) -> Result<Option<RunId>, Error> {
    let now = plan.decision().now;
    let parent = thread(plan, thread_id)?;
    let Some(ownership) = plan
        .message(message_id)?
        .filter(|message| message.thread_id == *thread_id)
        .and_then(|message| message.delegated_completion)
    else {
        return Ok(None);
    };
    let Some(mut parent_run) = find_run(plan, thread_id, &ownership.parent_run_id)? else {
        return Ok(None);
    };
    let Some(mut cohort) = parent_run.delegated_completion.clone() else {
        return Ok(None);
    };
    let accepted = match &cohort.delivery {
        Some(delivery)
            if cohort.disposition == Disposition::Open
                && delivery.message_id == *message_id
                && delivery.generation == ownership.generation =>
        {
            delivery.task_ids.iter().cloned().collect::<BTreeSet<_>>()
        }
        _ => return Ok(None),
    };
    let tasks = run_tasks(plan, thread_id, &parent_run.id)?;
    let parent_is_live = is_live_run(&parent_run);
    let pending: Vec<NodeId> = if parent.archived_at.is_none() && parent.deleted_at.is_none() {
        tasks
            .iter()
            .filter(|task| {
                is_app_owned(task)
                    && delivery_state(task) == Some(DeliveryState::Pending)
                    && is_terminal_task(task.status)
                    && (!parent_is_live || task.completion_wake == Some(CompletionWake::Always))
            })
            .map(|task| task.id.clone())
            .collect()
    } else {
        Vec::new()
    };
    cohort.delivery = if pending.is_empty() {
        None
    } else {
        let generation = cohort.next_generation;
        cohort.next_generation += 1;
        Some(OrchestrationV2DelegatedCompletionDelivery {
            generation,
            message_id: allocate_message(plan, thread_id)?,
            task_ids: pending.clone(),
        })
    };
    for mut task in tasks {
        let state = if pending.contains(&task.id) {
            DeliveryState::Claimed
        } else if accepted.contains(&task.id)
            && delivery_state(&task) == Some(DeliveryState::Claimed)
        {
            DeliveryState::Delivered
        } else {
            continue;
        };
        task.completion_delivery = Some(delivery(state));
        task.updated_at = now;
        push_task(plan, task, true, now)?;
    }
    parent_run.delegated_completion = Some(cohort);
    let run_id = parent_run.id.clone();
    let meta = plan
        .meta(thread_id)?
        .run(&run_id)
        .instance(&parent_run.provider_instance_id);
    plan.push(meta, EventBody::RunUpdated(Box::new(parent_run)));
    Ok(Some(run_id))
}

/// Ends what a run's tasks still owe it.
pub(super) struct Disposal<'a> {
    pub thread_id: &'a ThreadId,
    pub parent_run_id: &'a RunId,
    pub disposition: Disposition,
    /// The queued wake of the cohort goes with it.
    pub cancel_queued_delivery: bool,
    /// An interrupted or cancelled wake disposes only the results it carried. The cohort stays
    /// open, so the wake's end reserves any sibling's result.
    pub interrupted_wake_task_ids: Option<&'a [NodeId]>,
    /// The run a `run.interrupt` stops.
    pub interrupted_run_id: Option<&'a RunId>,
}

/// `disposeDelegatedCompletionCohort`.
pub(super) fn dispose_completion_cohort(
    plan: &mut PlanBuilder<'_>,
    disposal: &Disposal<'_>,
) -> Result<(), Error> {
    let now = plan.decision().now;
    let thread_id = disposal.thread_id;
    let Some(mut parent_run) = find_run(plan, thread_id, disposal.parent_run_id)? else {
        return Ok(());
    };
    let cohort = parent_run.delegated_completion.clone();
    let tasks: Vec<_> = run_tasks(plan, thread_id, &parent_run.id)?
        .into_iter()
        .filter(is_app_owned)
        .collect();
    if cohort.is_none() && tasks.is_empty() {
        return Ok(());
    }
    let mut kept = BTreeSet::new();
    let open = cohort
        .as_ref()
        .is_some_and(|cohort| cohort.disposition == Disposition::Open);
    if let Some(interrupted) = disposal.interrupted_wake_task_ids.filter(|_| open) {
        for task in &tasks {
            if !interrupted.contains(&task.id) {
                if matches!(
                    delivery_state(task),
                    None | Some(DeliveryState::Pending | DeliveryState::Claimed)
                ) {
                    kept.insert(task.id.clone());
                }
                continue;
            }
            if delivery_state(task) != Some(DeliveryState::Claimed) {
                continue;
            }
            if let Some(keep) = hand_over_shared_result(plan, disposal, task, interrupted)? {
                kept.insert(keep);
            }
        }
    }
    let keep_open = !kept.is_empty();
    let next = match &cohort {
        Some(cohort) if keep_open => cohort.clone(),
        _ => OrchestrationV2DelegatedCompletionCohort {
            disposition: if cohort
                .as_ref()
                .is_some_and(|cohort| cohort.disposition == Disposition::Disposed)
            {
                Disposition::Disposed
            } else {
                disposal.disposition
            },
            reopened_after_stop: None,
            next_generation: cohort.as_ref().map_or(1, |cohort| cohort.next_generation),
            delivery: None,
        },
    };
    // Handing a result over may have rewritten the parent run.
    if let Some(current) = find_run(plan, thread_id, disposal.parent_run_id)? {
        parent_run = current;
    }
    parent_run.delegated_completion = Some(next);
    push_run(plan, parent_run, now)?;
    for mut task in tasks {
        if kept.contains(&task.id)
            || matches!(
                delivery_state(&task),
                Some(
                    DeliveryState::Acknowledged
                        | DeliveryState::Delivered
                        | DeliveryState::Disposed
                )
            )
        {
            continue;
        }
        task.completion_delivery = Some(delivery(DeliveryState::Disposed));
        task.updated_at = now;
        push_task(plan, task, true, now)?;
    }
    if keep_open || !disposal.cancel_queued_delivery {
        return Ok(());
    }
    let waiting = cohort.as_ref().and_then(|cohort| cohort.delivery.as_ref());
    if let (_, Some(run)) = delivery_run(plan, thread_id, waiting)?
        && run.status == RunStatus::Queued
    {
        queue::cancel_queued_run(plan, thread_id, &run.id)?;
    }
    Ok(())
}

/// The answer one remote run gave to several tasks moves to a task whose wake was not stopped.
/// Returns that task when it belongs to the same run.
fn hand_over_shared_result(
    plan: &mut PlanBuilder<'_>,
    disposal: &Disposal<'_>,
    task: &OrchestrationV2Subagent,
    interrupted: &[NodeId],
) -> Result<Option<NodeId>, Error> {
    let (Some(remote), Some(result_run)) = (&task.remote_child, &task.remote_result_run_id) else {
        return Ok(None);
    };
    let now = plan.decision().now;
    for sibling in remote_result_tasks(plan, disposal.thread_id, remote, result_run, true)? {
        if interrupted.contains(&sibling.id)
            || (disposal.interrupted_run_id.is_some()
                && disposal.interrupted_run_id == sibling.run_id.as_ref())
        {
            continue;
        }
        let same_run = sibling.run_id.as_ref() == Some(disposal.parent_run_id);
        let id = sibling.id.clone();
        let mut sibling = sibling;
        sibling.completion_delivery = Some(delivery(DeliveryState::Pending));
        sibling.updated_at = now;
        if complete_remote_task(plan, sibling, Some(disposal.parent_run_id))? {
            return Ok(same_run.then_some(id));
        }
    }
    Ok(None)
}

/// The tasks a run of another server answered, those that share the answer or those that own it.
fn remote_result_tasks(
    plan: &PlanBuilder<'_>,
    thread_id: &ThreadId,
    remote: &OrchestrationV2RemoteTaskChild,
    result_run: &RunId,
    shared: bool,
) -> Result<Vec<OrchestrationV2Subagent>, Error> {
    Ok(thread_tasks(plan, thread_id)?
        .into_iter()
        .filter(|task| {
            let sharing = task
                .completion_delivery
                .as_ref()
                .is_some_and(|delivery| delivery.shared_remote_result.is_some());
            task.remote_result_run_id.as_ref() == Some(result_run)
                && task.remote_child.as_ref().is_some_and(|child| {
                    child.environment_id == remote.environment_id
                        && child.thread_id == remote.thread_id
                })
                && if shared {
                    sharing
                } else {
                    !sharing && delivery_state(task) != Some(DeliveryState::Disposed)
                }
        })
        .collect())
}

/// Every cohort of the thread ends, as when it is settled or deleted. Their queued wakes are
/// cancelled by the caller.
pub(super) fn dispose_all(plan: &mut PlanBuilder<'_>, thread_id: &ThreadId) -> Result<(), Error> {
    let runs: Vec<OrchestrationV2Run> = plan.decision().view.bodies(
        "runs",
        "SELECT body FROM runs WHERE thread_id = ?1
           AND json_extract(body, '$.delegatedCompletion') IS NOT NULL ORDER BY ordinal",
        [thread_id.as_str()],
    )?;
    let mut run_ids: Vec<RunId> = runs.into_iter().map(|run| run.id).collect();
    for task in thread_tasks(plan, thread_id)? {
        if let Some(run_id) = task.run_id.clone().filter(|_| is_app_owned(&task))
            && !run_ids.contains(&run_id)
        {
            run_ids.push(run_id);
        }
    }
    for run_id in &run_ids {
        dispose_completion_cohort(
            plan,
            &Disposal {
                thread_id,
                parent_run_id: run_id,
                disposition: Disposition::Disposed,
                cancel_queued_delivery: false,
                interrupted_wake_task_ids: None,
                interrupted_run_id: None,
            },
        )?;
    }
    Ok(())
}

// A child's new message.

/// Whether a message can give a delegated task more work (`mayStartSubagentFollowup`).
fn may_start_followup(message: &OrchestrationV2CommandMessageDispatch) -> bool {
    if message.scheduled_task_id.is_some()
        || message.restart_continuation_of_run_id.is_some()
        || thread_state::is_compaction_command(&message.text, !message.attachments.is_empty())
    {
        return false;
    }
    if let Some(notification) = &message.notification {
        return !(matches!(
            notification.source,
            OrchestrationV2NotificationSource::Monitor(_)
        ) && notification.outcome.as_str() == "updated");
    }
    message.created_by == OrchestrationV2Actor::User
        || message.creation_source == OrchestrationV2CreationSource::Mcp
        || message.usage_limit_continuation_of_run_id.is_some()
}

/// A new message of a delegated task's thread keeps its parent's record of the task current
/// (`recordSubagentFollowup`). Runs after the message is planned.
pub(super) fn record_followup(
    plan: &mut PlanBuilder<'_>,
    command: &OrchestrationV2CommandMessageDispatch,
) -> Result<(), Error> {
    if !may_start_followup(command) {
        return Ok(());
    }
    let Some(message) = plan.events().iter().rev().find_map(|event| match event {
        DomainEvent::MessageUpdated(event) if event.payload.id == command.message_id => {
            Some(event.payload.clone())
        }
        _ => None,
    }) else {
        return Ok(());
    };
    let Some(run_id) = message.run_id.clone() else {
        return Ok(());
    };
    // Only a new attempt can own tasks; a steer joins one that cannot settle newly bound ones.
    let starts_attempt = plan.events().iter().any(|event| match event {
        DomainEvent::RunCreated(event) => event.payload.id == run_id,
        DomainEvent::RunAttemptCreated(event) => event.payload.run_id == run_id,
        _ => false,
    });
    if !starts_attempt {
        return Ok(());
    }
    let child = thread(plan, &command.thread_id)?;
    let Some(parent_id) = child.lineage.parent_thread_id.clone() else {
        return Ok(());
    };
    // Any thread's send, a sibling's included, is work the parent waits on; a run the child
    // queues for itself continues its current task instead.
    if child.lineage.relationship_to_parent
        != Some(OrchestrationV2AppThreadLineageRelationshipToParent::Subagent)
        || (command.notification.is_none()
            && command.created_by != OrchestrationV2Actor::User
            && command.usage_limit_continuation_of_run_id.is_none()
            && command.sender_thread_id.as_ref() == Some(&child.id))
    {
        return Ok(());
    }
    let Some(mut run) = find_run(plan, &child.id, &run_id)? else {
        return Ok(());
    };
    if run.delegated_task_id.is_some() {
        return Ok(());
    }
    // A wake continues the follow-up whose run started the held work, else the latest.
    let latest_followup = match command.notification {
        Some(_) => latest_followup(plan, &child.id, &run.id)?,
        None => None,
    };
    let forked_from = match &child.forked_from {
        Some(OrchestrationV2AppThreadForkedFrom::Node(node)) => Some(node.node_id.clone()),
        _ => None,
    };
    let task_of_child = |task: &OrchestrationV2Subagent| {
        is_app_owned(task) && task.child_thread_id.as_ref() == Some(&child.id)
    };
    let original = match &forked_from {
        Some(id) => find_task(plan, &parent_id, id)?.filter(task_of_child),
        None => None,
    };
    let Some(original) = original.filter(|task| task.result.is_some()) else {
        return Ok(());
    };
    let open_followup = match &latest_followup {
        Some(id) => find_task(plan, &parent_id, id)?
            .filter(task_of_child)
            .filter(|task| task.cancelled_run_id.is_none() && task.result.is_none()),
        None => None,
    };
    let now = message.created_at;
    if let Some(followup) = open_followup {
        run.delegated_task_id = Some(followup.id);
        return push_run_identity(plan, run, now);
    }
    let parent_runs = plan.run_window(&parent_id, &[])?;
    let owner = parent_runs
        .iter()
        .filter(|run| thread_state::is_active_run(run))
        .max_by_key(|run| run.ordinal)
        .or_else(|| thread_state::latest_executed_run(&parent_runs));
    let Some(mut owner) = owner.cloned() else {
        return Ok(());
    };
    let Some(owner_root) = owner.root_node_id.clone() else {
        return Ok(());
    };
    let decision = plan.decision();
    let command_id = decision
        .context
        .command_id
        .clone()
        .ok_or_else(|| Error::Projection {
            thread_id: parent_id.clone(),
            cause: Some("a follow-up needs its command id".to_owned()),
        })?;
    let driver = decision
        .facts
        .providers
        .get(&run.provider_instance_id)
        .and_then(|provider| provider.driver.clone())
        .ok_or_else(|| Error::ProviderAdapter {
            command_id: command_id.clone(),
            provider_instance_id: run.provider_instance_id.clone(),
            cause: None,
        })?;
    let task_id = ids::delegated_task_node(&command_id);
    let queued_status = if run.status != RunStatus::Queued {
        ItemStatus::Running
    } else if run.queue_held == Some(true) {
        ItemStatus::Idle
    } else {
        ItemStatus::Pending
    };
    let mut task = original;
    task.created_by = command.created_by;
    task.driver = driver.clone();
    task.id = task_id.clone();
    task.run_id = Some(owner.id.clone());
    task.parent_node_id = owner_root.clone();
    task.provider_instance_id = run.provider_instance_id.clone();
    task.provider_thread_id = run.provider_thread_id.clone();
    task.model = Some(run.model_selection.model.clone());
    task.model_selection = Some(run.model_selection.clone());
    task.prompt = command.text.clone();
    task.title = Some(child.title.clone());
    task.completion_wake = Some(CompletionWake::Always);
    task.completion_delivery = Some(delivery(DeliveryState::Pending));
    task.status = queued_status;
    task.progress = None;
    task.cancelled_run_id = None;
    task.result = None;
    task.started_at = Some(now);
    task.completed_at = None;
    task.updated_at = now;
    let node = subagent_node(
        task_id.clone(),
        parent_id.clone(),
        owner.id.clone(),
        owner_root.clone(),
        owner_root.clone(),
        node_status(queued_status),
        run.provider_thread_id.clone(),
        now,
    );
    let item = OrchestrationV2TurnItem::Subagent(Box::new(OrchestrationV2TurnItemSubagent {
        provider_thread_id: owner.provider_thread_id.clone(),
        provider_turn_id: provider_turn_id(plan, &parent_id, &owner)?,
        ordinal: plan.next_turn_item_ordinal(&parent_id)?,
        remote_child: None,
        ..new_task_item(
            ids::delegated_task_turn_item(&command_id),
            &task,
            parent_id.clone(),
            now,
        )
    }));
    // Stop disposed what was owed then; a follow-up started after it is owed a wake again.
    if let Some(cohort) = owner.delegated_completion.as_mut()
        && cohort.disposition == Disposition::Stopped
    {
        cohort.disposition = Disposition::Open;
        cohort.reopened_after_stop = Some(Default::default());
        let meta = plan
            .meta(&parent_id)?
            .run(&owner.id)
            .node(&owner_root)
            .instance(&owner.provider_instance_id);
        let mut meta = meta;
        meta.occurred_at = now;
        plan.push(meta, EventBody::RunUpdated(Box::new(owner.clone())));
    }
    run.delegated_task_id = Some(task_id.clone());
    push_run_identity(plan, run, now)?;
    let owner_id = owner.id.clone();
    let mut meta = plan.meta(&parent_id)?.run(&owner_id).node(&task_id);
    meta.occurred_at = now;
    plan.push(meta, EventBody::NodeUpdated(Box::new(node)));
    let mut meta = plan.meta(&parent_id)?.run(&owner_id).node(&task_id);
    meta.occurred_at = now;
    plan.push(meta, EventBody::SubagentUpdated(Box::new(task)));
    let mut meta = plan.meta(&parent_id)?.run(&owner_id).node(&task_id);
    meta.occurred_at = now;
    plan.push(meta, EventBody::TurnItemUpdated(Box::new(item)));
    Ok(())
}

/// `run.updated` that names the run and nothing else of it.
fn push_run_identity(
    plan: &mut PlanBuilder<'_>,
    run: OrchestrationV2Run,
    at: DateTimeUtc,
) -> Result<(), Error> {
    let mut meta = plan.meta(&run.thread_id)?.run(&run.id);
    meta.occurred_at = at;
    plan.push(meta, EventBody::RunUpdated(Box::new(run)));
    Ok(())
}

/// The child's follow-up task that holds its background work, else its newest.
fn latest_followup(
    plan: &PlanBuilder<'_>,
    child_id: &ThreadId,
    run_id: &RunId,
) -> Result<Option<NodeId>, Error> {
    let view = plan.decision().view;
    let followups: Vec<OrchestrationV2Run> = view.bodies(
        "runs",
        "SELECT body FROM runs WHERE thread_id = ?1
           AND json_extract(body, '$.delegatedTaskId') IS NOT NULL ORDER BY ordinal DESC",
        [child_id.as_str()],
    )?;
    let provider_threads: Rc<[OrchestrationV2ProviderThread]> = view.provider_threads(child_id)?;
    let holds_work = |run: &OrchestrationV2Run| {
        provider_threads
            .iter()
            .flat_map(|thread| &thread.pending_background_tasks)
            .any(|task| {
                super::background::task_run_id(task) == Some(&run.id) && task_holds_completion(task)
            })
    };
    let mut candidates = followups.iter().filter(|run| run.id != *run_id);
    let chosen = candidates
        .clone()
        .find(|run| holds_work(run))
        .or_else(|| candidates.next());
    Ok(chosen.and_then(|run| run.delegated_task_id.clone()))
}

fn node_status(status: ItemStatus) -> NodeStatus {
    match status {
        ItemStatus::Idle => NodeStatus::Idle,
        ItemStatus::Pending => NodeStatus::Pending,
        ItemStatus::Running => NodeStatus::Running,
        ItemStatus::Waiting => NodeStatus::Waiting,
        ItemStatus::Completed => NodeStatus::Completed,
        ItemStatus::Failed => NodeStatus::Failed,
        ItemStatus::Cancelled => NodeStatus::Cancelled,
        ItemStatus::Interrupted => NodeStatus::Interrupted,
    }
}

#[allow(clippy::too_many_arguments)]
fn subagent_node(
    id: NodeId,
    thread_id: ThreadId,
    run_id: RunId,
    parent_node_id: NodeId,
    root_node_id: NodeId,
    status: NodeStatus,
    provider_thread_id: Option<vanish_contracts::ProviderThreadId>,
    now: DateTimeUtc,
) -> OrchestrationV2ExecutionNode {
    OrchestrationV2ExecutionNode {
        id,
        thread_id,
        run_id: Some(run_id),
        parent_node_id: Some(parent_node_id),
        root_node_id,
        kind: OrchestrationV2ExecutionNodeKind::Subagent,
        status,
        counts_for_run: false,
        provider_thread_id,
        provider_turn_id: None,
        native_item_ref: None,
        runtime_request_id: None,
        checkpoint_scope_id: None,
        started_at: Some(now),
        completed_at: None,
    }
}

/// An app-owned task's card. Each writer fills what it knows.
fn new_task_item(
    id: TurnItemId,
    task: &OrchestrationV2Subagent,
    thread_id: ThreadId,
    now: DateTimeUtc,
) -> OrchestrationV2TurnItemSubagent {
    OrchestrationV2TurnItemSubagent {
        deferred_work: None,
        tool_non_execution_kind: None,
        tool_surface: None,
        tool_icon: None,
        tool_source: None,
        id,
        thread_id,
        run_id: task.run_id.clone(),
        node_id: Some(task.id.clone()),
        provider_thread_id: None,
        provider_turn_id: None,
        native_item_ref: None,
        parent_item_id: None,
        ordinal: 0,
        status: task.status,
        title: task.title.clone(),
        started_at: Some(now),
        completed_at: None,
        updated_at: now,
        r#type: Default::default(),
        subagent_id: task.id.clone(),
        origin: OrchestrationV2SubagentOrigin::AppOwned,
        driver: task.driver.clone(),
        provider_instance_id: task.provider_instance_id.clone(),
        child_thread_id: task.child_thread_id.clone(),
        remote_child: task.remote_child.clone(),
        prompt: task.prompt.clone(),
        progress: None,
        result: task.result.clone(),
        prompt_omitted: None,
        result_omitted: None,
    }
}

// Commands.

/// Plans the commands [`super::decide`] sends here.
pub(super) fn decide(plan: &mut PlanBuilder<'_>, command: &Command) -> Result<(), Error> {
    match command {
        Command::Client(client) => match client.as_ref() {
            ClientCommand::DelegatedTaskRequest(request) => request_task(plan, command, request),
            ClientCommand::DelegatedTaskWakePolicy(policy) => set_wake_policy(
                plan,
                command,
                &policy.parent_thread_id,
                &policy.task_id,
                policy.completion_wake,
            ),
            ClientCommand::DelegatedTaskCompletionDeliveryAcknowledge(resolve) => resolve_delivery(
                plan,
                command,
                &resolve.parent_thread_id,
                &resolve.task_id,
                Some(resolve.observed_by_run_id.as_ref()),
            ),
            ClientCommand::DelegatedTaskCompletionDeliveryDispose(resolve) => resolve_delivery(
                plan,
                command,
                &resolve.parent_thread_id,
                &resolve.task_id,
                None,
            ),
            ClientCommand::ThreadCreatedRecord(record) => {
                record_created_thread(plan, command, record)
            }
            _ => Err(refused(command, "Not a delegated task command.")),
        },
        Command::Server(server) => match server.as_ref() {
            ServerCommand::ThreadLinkOriginAdopt { thread_id, .. } => {
                adopt_link_origin(plan, command, thread_id)
            }
            ServerCommand::DelegatedTaskRemoteRequest { .. } => {
                request_remote_task(plan, command, server)
            }
            ServerCommand::DelegatedTaskRemoteStart {
                parent_thread_id,
                task_id,
                ..
            } => start_remote_task(plan, command, parent_thread_id, task_id),
            ServerCommand::DelegatedTaskRemoteComplete { .. } => {
                complete_remote(plan, command, server)
            }
            ServerCommand::DelegatedTaskRemoteStop {
                parent_thread_id,
                task_id,
                ..
            } => {
                let task = find_task(plan, parent_thread_id, task_id)?.filter(|task| {
                    is_app_owned(task) && task.remote_child.is_some() && task.result.is_some()
                });
                let Some(task) = task else {
                    return Err(refused(
                        command,
                        format!(
                            "Delegated task {} is not a finished remote task of thread {}.",
                            task_id.as_str(),
                            parent_thread_id.as_str()
                        ),
                    ));
                };
                owe_remote_stop(plan, task)
            }
            ServerCommand::DelegatedTaskFinalize {
                parent_thread_id,
                child_thread_id,
                sync_run_id,
                settled_continuation_of,
                ..
            } => finalize::finalize(
                plan,
                parent_thread_id,
                child_thread_id,
                sync_run_id.as_ref(),
                settled_continuation_of.as_ref(),
            ),
            ServerCommand::DelegatedTaskSessionsRelease {
                command_id,
                thread_id,
            } => finalize::release_sessions(plan, command_id, thread_id),
            ServerCommand::DelegatedTaskDeliverySettle {
                parent_thread_id,
                run_id,
                ..
            } => finalize::settle_delivery(plan, parent_thread_id, run_id),
            ServerCommand::DelegatedTaskDeliveryReopen {
                parent_thread_id,
                run_id,
                ..
            } => finalize::reopen_unread(plan, parent_thread_id, run_id),
            _ => Err(refused(command, "Not a delegated task command.")),
        },
    }
}

fn subagent_count(plan: &PlanBuilder<'_>, thread_id: &ThreadId) -> Result<u64, Error> {
    count(
        plan,
        "SELECT COUNT(*) FROM subagents WHERE thread_id = ?1",
        thread_id,
    )
}

/// A provider's background subagent outlives its run and still calls tools.
fn outlives_as_subagent(
    plan: &PlanBuilder<'_>,
    parent: &OrchestrationV2AppThread,
    run: &OrchestrationV2Run,
) -> Result<bool, Error> {
    if parent.archived_at.is_some() {
        return Ok(false);
    }
    let view = plan.decision().view;
    let runs = view.run_window(&parent.id, &[])?;
    let latest = runs
        .iter()
        .filter(|run| run.status != RunStatus::Queued)
        .max_by_key(|run| run.ordinal);
    if runs.iter().any(thread_state::is_active_run) || latest.is_none_or(|last| last.id != run.id) {
        return Ok(false);
    }
    let provider_threads = view.provider_threads(&parent.id)?;
    let items = open_background_items(plan, &parent.id)?;
    let items: Vec<&OrchestrationV2TurnItem> = items.iter().collect();
    Ok(Background {
        latest_run: latest,
        has_active_run: false,
        runs: &runs,
        provider_threads: &provider_threads,
        active_provider_thread_id: parent.active_provider_thread_id.as_ref(),
        items: &items,
        pull_requests: &[],
    }
    .has_subagent(&run.provider_instance_id))
}

/// The thread's unsettled items that can stand for background work (the `items_open` index).
pub(super) fn open_background_items(
    plan: &PlanBuilder<'_>,
    thread_id: &ThreadId,
) -> Result<Vec<OrchestrationV2TurnItem>, Error> {
    let [command, tool, subagent] = BACKGROUND_ITEM_TYPES;
    plan.decision().view.bodies(
        "items",
        "SELECT body FROM items WHERE thread_id = ?1
           AND status IN ('pending', 'running', 'waiting') AND type IN (?2, ?3, ?4)
         ORDER BY ordinal",
        [thread_id.as_str(), command, tool, subagent],
    )
}

/// `delegated_task.request`: a child thread with the task as its first message, and the parent's
/// record of it.
fn request_task(
    plan: &mut PlanBuilder<'_>,
    command: &Command,
    request: &OrchestrationV2CommandDelegatedTaskRequest,
) -> Result<(), Error> {
    let parent_id = &request.parent_thread_id;
    let parent = thread(plan, parent_id)?;
    let not_active = || {
        refused(
            command,
            format!(
                "Parent run {} is not active.",
                request.parent_run_id.as_str()
            ),
        )
    };
    let parent_run = find_run(plan, parent_id, &request.parent_run_id)?.ok_or_else(not_active)?;
    if !thread_state::is_active_run(&parent_run)
        && !outlives_as_subagent(plan, &parent, &parent_run)?
    {
        return Err(not_active());
    }
    if plan
        .decision()
        .view
        .stop_reached(parent_id, &parent_run.id)?
    {
        return Err(refused(
            command,
            format!("Parent run {} is stopping.", request.parent_run_id.as_str()),
        ));
    }
    let parent_node: Option<OrchestrationV2ExecutionNode> = plan
        .decision()
        .view
        .record("node", request.parent_node_id.as_str())?;
    let in_run = parent_node.is_some_and(|node| {
        node.thread_id == *parent_id && node.run_id.as_ref() == Some(&parent_run.id)
    });
    let Some(root_node_id) = parent_run.root_node_id.clone().filter(|_| in_run) else {
        return Err(refused(
            command,
            format!(
                "Parent node {} is not part of active run {}.",
                request.parent_node_id.as_str(),
                parent_run.id.as_str()
            ),
        ));
    };

    let instance = &request.model_selection.instance_id;
    let driver = driver_of(plan, command, instance)?;
    let now = request.created_at.unwrap_or(plan.decision().now);
    let task_id = ids::delegated_task_node(&request.command_id);
    let child_id = ids::delegated_task_thread(&request.command_id);
    let message_id = ids::delegated_task_message(&request.command_id);
    let item_id = ids::delegated_task_turn_item(&request.command_id);
    let title = subagent_thread_title(
        &parent.title,
        request.title.as_deref(),
        &request.task,
        subagent_count(plan, parent_id)? + 1,
    );
    let mut child = subagent_child_thread(
        &parent,
        child_id.clone(),
        task_id.clone(),
        request.model_selection.clone(),
        title.clone(),
        request.created_by,
        request.creation_source,
        now,
    );
    child.runtime_mode = request.runtime_mode;
    child.interaction_mode = request.interaction_mode;
    if request.workspace_strategy.is_some() {
        child.branch = None;
        child.worktree_path = None;
    }
    let task = OrchestrationV2Subagent {
        id: task_id.clone(),
        thread_id: parent_id.clone(),
        run_id: Some(parent_run.id.clone()),
        parent_node_id: request.parent_node_id.clone(),
        origin: OrchestrationV2SubagentOrigin::AppOwned,
        created_by: request.created_by,
        driver: driver.clone(),
        provider_instance_id: instance.clone(),
        provider_thread_id: None,
        child_thread_id: Some(child_id.clone()),
        remote_child: None,
        remote_result_run_id: None,
        native_task_ref: None,
        prompt: request.task.clone(),
        title: request.title.clone(),
        model: Some(request.model_selection.model.clone()),
        model_selection: Some(request.model_selection.clone()),
        executed_model: None,
        completion_wake: request.completion_wake,
        completion_delivery: None,
        cancelled_run_id: None,
        status: ItemStatus::Running,
        parked: None,
        progress: None,
        workflow: None,
        result: None,
        started_at: Some(now),
        completed_at: None,
        updated_at: now,
        prompt_omitted: None,
        result_omitted: None,
    };
    let node = subagent_node(
        task_id.clone(),
        parent_id.clone(),
        parent_run.id.clone(),
        request.parent_node_id.clone(),
        root_node_id,
        NodeStatus::Running,
        None,
        now,
    );
    let item = OrchestrationV2TurnItem::Subagent(Box::new(OrchestrationV2TurnItemSubagent {
        provider_thread_id: parent_run.provider_thread_id.clone(),
        provider_turn_id: provider_turn_id(plan, parent_id, &parent_run)?,
        ordinal: plan.next_turn_item_ordinal(parent_id)?,
        title: Some(request.title.clone().unwrap_or(title)),
        ..new_task_item(item_id.clone(), &task, parent_id.clone(), now)
    }));

    let mut meta = plan.meta(&child_id)?.driver(&driver).instance(instance);
    meta.occurred_at = now;
    plan.push(meta, EventBody::ThreadCreated(Box::new(child)));
    let in_parent = |plan: &mut PlanBuilder<'_>| {
        let mut meta = plan
            .meta(parent_id)?
            .run(&parent_run.id)
            .node(&task_id)
            .driver(&driver)
            .instance(instance);
        meta.occurred_at = now;
        Ok::<_, Error>(meta)
    };
    let meta = in_parent(plan)?;
    plan.push(meta, EventBody::NodeUpdated(Box::new(node)));
    let meta = in_parent(plan)?;
    plan.push(meta, EventBody::SubagentUpdated(Box::new(task)));
    let meta = in_parent(plan)?;
    plan.push(meta, EventBody::TurnItemUpdated(Box::new(item)));

    let dispatch_mode = match &request.workspace_strategy {
        None => serde_json::json!({ "type": "start_immediately" }),
        Some(strategy) => {
            serde_json::json!({ "type": "defer_start", "workspaceStrategy": strategy })
        }
    };
    let child_message: Command = serde_json::from_value(serde_json::json!({
        "type": "message.dispatch",
        "createdBy": request.created_by,
        "creationSource": request.creation_source,
        "commandId": request.command_id,
        "threadId": child_id,
        "senderThreadId": parent_id,
        "messageId": message_id,
        "text": request.task,
        "attachments": [],
        "modelSelection": request.model_selection,
        "dispatchMode": dispatch_mode,
    }))
    .map_err(|error| refused(command, error.to_string()))?;
    messages::decide(plan, &child_message)?;

    let Some(child_run) = plan.runs(&child_id)?.into_iter().next() else {
        return Err(refused(
            command,
            format!(
                "Delegated child thread {} did not create a run.",
                child_id.as_str()
            ),
        ));
    };
    let transfer_id = plan.allocate(IdRequest::ContextTransfer {
        source_thread_id: parent_id,
        target_thread_id: &child_id,
        transfer_type: OrchestrationV2ContextTransferType::SubagentSpawn.as_str(),
    });
    let view = plan.decision().view;
    let (turns, attempts) = run_turn(plan, parent_id, &parent_run)?;
    let provider_threads = view.provider_threads(parent_id)?;
    let mut source_point = thread_state::context_source_point_for_run(
        parent_id,
        &provider_threads,
        &turns,
        &attempts,
        &parent_run,
    );
    source_point.turn_item_id = Some(item_id);
    let transfer = OrchestrationV2ContextTransfer {
        id: ContextTransferId::new(transfer_id.as_str())
            .map_err(|_| refused(command, "The context transfer id is not valid."))?,
        r#type: OrchestrationV2ContextTransferType::SubagentSpawn,
        source_thread_id: parent_id.clone(),
        target_thread_id: child_id.clone(),
        source_point,
        base_point: None,
        source_provider_instance_id: Some(parent_run.provider_instance_id.clone()),
        source_token_usage: None,
        target_provider_instance_id: Some(instance.clone()),
        target_run_id: Some(child_run.id.clone()),
        status: OrchestrationV2ContextTransferStatus::Consumed,
        resolution: None,
        created_by: request.created_by,
        error: None,
        created_at: now,
        updated_at: now,
        consumed_at: Some(now),
    };
    let mut meta = plan.meta(&child_id)?.run(&child_run.id).instance(instance);
    meta.occurred_at = now;
    plan.push(meta, EventBody::ContextTransferCreated(Box::new(transfer)));
    Ok(())
}

/// After a blocking wait timed out, later completions may wake the parent.
fn set_wake_policy(
    plan: &mut PlanBuilder<'_>,
    command: &Command,
    parent_id: &ThreadId,
    task_id: &NodeId,
    wake: CompletionWake,
) -> Result<(), Error> {
    let parent = thread(plan, parent_id)?;
    let Some(task) = find_task(plan, parent_id, task_id)?.filter(is_app_owned) else {
        return Err(not_app_owned(command, parent_id, task_id));
    };
    if task.completion_wake == Some(wake) {
        return Err(refused(
            command,
            format!(
                "Delegated task {} already wakes the parent with completionWake {}.",
                task_id.as_str(),
                wake.as_str()
            ),
        ));
    }
    let now = plan.decision().now;
    let mut updated = task.clone();
    updated.completion_wake = Some(wake);
    updated.updated_at = now;
    // Finalization already offered the wake for an ended parent run.
    let live_parent = match &task.run_id {
        Some(run_id) if wake == CompletionWake::Always && is_terminal_task(task.status) => {
            find_run(plan, parent_id, run_id)?.filter(is_live_run)
        }
        _ => None,
    };
    let Some(parent_run) = live_parent else {
        return push_task(plan, updated, true, now);
    };
    let mut completion =
        plan_completion_delivery(plan, &parent, Some(&parent_run), &updated, updated.clone())?;
    let task = std::mem::replace(&mut completion.task, updated);
    push_task(plan, task, true, now)?;
    only_completion(plan, &completion);
    completion.push_parent(plan, &parent, now)
}

/// The parent's run may complete meanwhile: only its `delegated_completion` is written.
fn only_completion(plan: &mut PlanBuilder<'_>, completion: &CompletionPlan) {
    if let Some(run) = &completion.parent_run {
        plan.delegated_completion_only(&run.id);
    }
}

fn not_app_owned(command: &Command, parent_id: &ThreadId, task_id: &NodeId) -> Error {
    refused(
        command,
        format!(
            "Delegated task {} is not an app-owned task of thread {}.",
            task_id.as_str(),
            parent_id.as_str()
        ),
    )
}

/// `delegated_task.completion-delivery.acknowledge` (`acknowledged` is who saw the result) and
/// `.dispose`.
fn resolve_delivery(
    plan: &mut PlanBuilder<'_>,
    command: &Command,
    parent_id: &ThreadId,
    task_id: &NodeId,
    acknowledged: Option<Option<&RunId>>,
) -> Result<(), Error> {
    let parent = thread(plan, parent_id)?;
    let Some(task) = find_task(plan, parent_id, task_id)?.filter(is_app_owned) else {
        return Err(not_app_owned(command, parent_id, task_id));
    };
    // A shared answer resolved once stays disposed, so it cannot become a second owner.
    let resolution = match acknowledged {
        Some(observer) if delivery_state(&task) != Some(DeliveryState::Disposed) => {
            OrchestrationV2DelegatedCompletionTaskDelivery {
                state: DeliveryState::Acknowledged,
                observed_by_run_id: observer.cloned(),
                shared_remote_result: None,
            }
        }
        _ => delivery(DeliveryState::Disposed),
    };
    let now = plan.decision().now;
    let parent_run = match &task.run_id {
        Some(run_id) => find_run(plan, parent_id, run_id)?,
        None => None,
    };
    // A late wait can arrive after finalization held the result for its still-live run.
    if acknowledged == Some(None) {
        if !is_terminal_task(task.status)
            || delivery_state(&task) != Some(DeliveryState::Pending)
            || parent_run.as_ref().is_some_and(is_live_run)
        {
            return Ok(());
        }
        let mut completion =
            plan_completion_delivery(plan, &parent, parent_run.as_ref(), &task, task.clone())?;
        if delivery_state(&completion.task) == Some(DeliveryState::Pending) {
            return Ok(());
        }
        let resolved = std::mem::replace(&mut completion.task, task);
        push_task(plan, resolved, true, now)?;
        only_completion(plan, &completion);
        return completion.push_parent(plan, &parent, now);
    }
    // Two observers can race; the second writes the row as it is.
    if task.completion_delivery.as_ref().is_some_and(|current| {
        current.state == resolution.state && current.shared_remote_result.is_none()
    }) {
        return push_task(plan, task, true, now);
    }
    let mut updated = task.clone();
    updated.completion_delivery = Some(resolution);
    updated.updated_at = now;
    push_task(plan, updated, true, now)?;

    let Some(mut parent_run) = parent_run else {
        return Ok(());
    };
    let Some(mut cohort) = parent_run.delegated_completion.clone() else {
        return Ok(());
    };
    let Some(waiting) = cohort.delivery.clone() else {
        return Ok(());
    };
    if !waiting.task_ids.contains(&task.id) {
        return Ok(());
    }
    let (message, wake_run) = delivery_run(plan, parent_id, Some(&waiting))?;
    let remaining: Vec<NodeId> = waiting
        .task_ids
        .iter()
        .filter(|id| **id != task.id)
        .cloned()
        .collect();
    let clear = remaining.is_empty()
        && wake_run
            .as_ref()
            .is_none_or(|run| run.status == RunStatus::Queued);
    cohort.delivery = (!clear).then(|| OrchestrationV2DelegatedCompletionDelivery {
        task_ids: remaining.clone(),
        ..waiting.clone()
    });
    parent_run.delegated_completion = Some(cohort);
    let parent_run_id = parent_run.id.clone();
    plan.delegated_completion_only(&parent_run_id);
    push_run(plan, parent_run, now)?;

    let Some(wake_run) = wake_run.filter(|run| run.status == RunStatus::Queued) else {
        return Ok(());
    };
    if remaining.is_empty() {
        return queue::cancel_queued_run(plan, parent_id, &wake_run.id);
    }
    if let Some(message) = message {
        let message = wake_message(
            plan,
            &parent_run_id,
            waiting.generation,
            &remaining,
            message,
            None,
            now,
        )?;
        let mut meta = plan
            .meta(parent_id)?
            .run(&wake_run.id)
            .instance(&wake_run.provider_instance_id);
        if let Some(node_id) = &wake_run.root_node_id {
            meta = meta.node(node_id);
        }
        meta.occurred_at = now;
        plan.push(meta, EventBody::MessageUpdated(Box::new(message)));
    }
    Ok(())
}

/// The card a run keeps of a thread it created.
fn record_created_thread(
    plan: &mut PlanBuilder<'_>,
    command: &Command,
    record: &OrchestrationV2CommandThreadCreatedRecord,
) -> Result<(), Error> {
    let parent_id = &record.parent_thread_id;
    let parent = thread(plan, parent_id)?;
    let target = thread(plan, &record.target_thread_id)?;
    let parent_run = find_run(plan, parent_id, &record.parent_run_id)?;
    let parent_node: Option<OrchestrationV2ExecutionNode> = plan
        .decision()
        .view
        .record("node", record.parent_node_id.as_str())?;
    let is_root = parent_node.is_some_and(|node| {
        node.thread_id == *parent_id && node.run_id.as_ref() == Some(&record.parent_run_id)
    });
    let Some(parent_run) = parent_run
        .filter(|run| is_root && run.root_node_id.as_ref() == Some(&record.parent_node_id))
    else {
        return Err(refused(
            command,
            format!(
                "Parent node {} is not the root of run {}.",
                record.parent_node_id.as_str(),
                record.parent_run_id.as_str()
            ),
        ));
    };
    if parent.project_id != target.project_id {
        return Err(refused(
            command,
            format!(
                "Target thread {} belongs to another project.",
                record.target_thread_id.as_str()
            ),
        ));
    }
    if let Some(target_run) = &record.target_run_id
        && find_run(plan, &record.target_thread_id, target_run)?.is_none()
    {
        return Err(refused(
            command,
            format!(
                "Target run {} does not belong to thread {}.",
                target_run.as_str(),
                record.target_thread_id.as_str()
            ),
        ));
    }
    let now = plan.decision().now;
    let item =
        OrchestrationV2TurnItem::ThreadCreated(Box::new(OrchestrationV2TurnItemThreadCreated {
            deferred_work: None,
            tool_non_execution_kind: None,
            tool_surface: None,
            tool_icon: None,
            tool_source: None,
            id: ids::created_thread_turn_item(&record.command_id),
            thread_id: parent_id.clone(),
            run_id: Some(record.parent_run_id.clone()),
            node_id: Some(record.parent_node_id.clone()),
            provider_thread_id: parent_run.provider_thread_id.clone(),
            provider_turn_id: provider_turn_id(plan, parent_id, &parent_run)?,
            native_item_ref: None,
            parent_item_id: None,
            ordinal: plan.next_turn_item_ordinal(parent_id)?,
            status: ItemStatus::Completed,
            title: Some(target.title.clone()),
            started_at: Some(now),
            completed_at: Some(now),
            updated_at: now,
            r#type: Default::default(),
            target_thread_id: record.target_thread_id.clone(),
            target_run_id: record.target_run_id.clone(),
            target_provider_instance_id: target.model_selection.instance_id.clone(),
            target_model: target.model_selection.model.clone(),
        }));
    let meta = plan
        .meta(parent_id)?
        .run(&record.parent_run_id)
        .node(&record.parent_node_id)
        .instance(&parent_run.provider_instance_id);
    plan.push(meta, EventBody::TurnItemUpdated(Box::new(item)));
    Ok(())
}

/// Lifts the fence from a thread that was moved here.
fn adopt_link_origin(
    plan: &mut PlanBuilder<'_>,
    command: &Command,
    thread_id: &ThreadId,
) -> Result<(), Error> {
    let thread = thread(plan, thread_id)?;
    if thread.deleted_at.is_some() {
        return Err(refused(
            command,
            format!("Thread {} is deleted.", thread_id.as_str()),
        ));
    }
    let Some(mut origin) = thread
        .link_origin
        .clone()
        .filter(|origin| origin.adopted.is_none())
    else {
        return Ok(());
    };
    origin.adopted = Some(Default::default());
    let mut updated = (*thread).clone();
    updated.link_origin = Some(origin);
    updated.updated_at = plan.decision().now;
    let instance = updated.provider_instance_id.clone();
    let meta = plan.meta(thread_id)?.instance(&instance);
    plan.push(
        meta,
        EventBody::Thread(ThreadEvent::ThreadMetadataUpdated, Box::new(updated)),
    );
    Ok(())
}

// Tasks that run on another server of the user. Their transport is not here: these commands keep
// the records it will drive.

/// The prefix of the message ids that carry a remote task's questions.
pub fn remote_question_prefix(task_id: &NodeId) -> String {
    let mut prefix = "message:remote-question:".to_owned();
    for byte in task_id.as_str().bytes() {
        // `encodeURIComponent`.
        if byte.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&byte) {
            prefix.push(char::from(byte));
        } else {
            let _ = write!(prefix, "%{byte:02X}");
        }
    }
    prefix.push(':');
    prefix
}

/// `delegated_task.remote.request`.
fn request_remote_task(
    plan: &mut PlanBuilder<'_>,
    command: &Command,
    request: &ServerCommand,
) -> Result<(), Error> {
    let ServerCommand::DelegatedTaskRemoteRequest {
        command_id,
        parent_thread_id,
        parent_run_id,
        parent_node_id,
        task,
        title,
        driver,
        model_selection,
        remote_child,
        completion_wake,
        queued,
    } = request
    else {
        return Err(refused(command, "Not a delegated task command."));
    };
    let parent = thread(plan, parent_thread_id)?;
    // A follow-up to a finished task there binds as one to a child here does.
    let follows_up = thread_tasks(plan, parent_thread_id)?.iter().any(|known| {
        known.result.is_some()
            && known.remote_child.as_ref().is_some_and(|child| {
                child.environment_id == remote_child.environment_id
                    && child.thread_id == remote_child.thread_id
            })
    });
    let runs = plan.run_window(parent_thread_id, &[parent_run_id])?;
    let owner = runs
        .iter()
        .filter(|run| thread_state::is_active_run(run))
        .max_by_key(|run| run.ordinal)
        .or_else(|| thread_state::latest_executed_run(&runs))
        .map(|run| run.id.clone());
    let parent_run = runs.into_iter().find(|run| run.id == *parent_run_id);
    let parent_run = parent_run.filter(|run| {
        if follows_up {
            owner.as_ref() == Some(&run.id)
        } else {
            thread_state::is_active_run(run)
        }
    });
    let bound = parent_run.and_then(|run| run.root_node_id.clone().map(|root| (run, root)));
    let Some((parent_run, root_node_id)) = bound else {
        return Err(refused(
            command,
            format!("Parent run {} is not active.", parent_run_id.as_str()),
        ));
    };
    if plan
        .decision()
        .view
        .stop_reached(parent_thread_id, &parent_run.id)?
    {
        return Err(refused(
            command,
            format!("Parent run {} is stopping.", parent_run_id.as_str()),
        ));
    }
    let completion_wake = completion_wake
        .as_deref()
        .map(|wake| {
            serde_json::from_value::<CompletionWake>(Value::from(wake))
                .map_err(|error| refused(command, error.to_string()))
        })
        .transpose()?;
    let now = plan.decision().now;
    let task_id = ids::delegated_task_node(command_id);
    let item_id = ids::delegated_task_turn_item(command_id);
    let title_of_task = subagent_thread_title(
        &parent.title,
        title.as_deref(),
        task,
        subagent_count(plan, parent_thread_id)? + 1,
    );
    let instance = &model_selection.instance_id;
    let status = if *queued == Some(true) {
        ItemStatus::Pending
    } else {
        ItemStatus::Running
    };
    let node = subagent_node(
        task_id.clone(),
        parent_thread_id.clone(),
        parent_run.id.clone(),
        parent_node_id.clone(),
        root_node_id,
        node_status(status),
        None,
        now,
    );
    let record = OrchestrationV2Subagent {
        id: task_id.clone(),
        thread_id: parent_thread_id.clone(),
        run_id: Some(parent_run.id.clone()),
        parent_node_id: parent_node_id.clone(),
        origin: OrchestrationV2SubagentOrigin::AppOwned,
        created_by: OrchestrationV2Actor::Agent,
        driver: driver.clone(),
        provider_instance_id: instance.clone(),
        provider_thread_id: None,
        child_thread_id: None,
        remote_child: Some((**remote_child).clone()),
        remote_result_run_id: None,
        native_task_ref: None,
        prompt: task.clone(),
        title: title.clone(),
        model: Some(model_selection.model.clone()),
        model_selection: Some((**model_selection).clone()),
        executed_model: None,
        completion_wake,
        completion_delivery: None,
        cancelled_run_id: None,
        status,
        parked: None,
        progress: None,
        workflow: None,
        result: None,
        started_at: Some(now),
        completed_at: None,
        updated_at: now,
        prompt_omitted: None,
        result_omitted: None,
    };
    let item = OrchestrationV2TurnItem::Subagent(Box::new(OrchestrationV2TurnItemSubagent {
        provider_thread_id: parent_run.provider_thread_id.clone(),
        provider_turn_id: provider_turn_id(plan, parent_thread_id, &parent_run)?,
        ordinal: plan.next_turn_item_ordinal(parent_thread_id)?,
        title: Some(title.clone().unwrap_or(title_of_task)),
        ..new_task_item(item_id, &record, parent_thread_id.clone(), now)
    }));
    let common = |plan: &mut PlanBuilder<'_>| {
        Ok::<_, Error>(
            plan.meta(parent_thread_id)?
                .run(&parent_run.id)
                .node(&task_id)
                .driver(driver)
                .instance(instance),
        )
    };
    let meta = common(plan)?;
    plan.push(meta, EventBody::NodeUpdated(Box::new(node)));
    let meta = common(plan)?;
    plan.push(meta, EventBody::SubagentUpdated(Box::new(record)));
    let meta = common(plan)?;
    plan.push(meta, EventBody::TurnItemUpdated(Box::new(item)));
    Ok(())
}

/// The node and the card of a task, when the thread still has them.
fn task_node_and_item(
    plan: &PlanBuilder<'_>,
    task: &OrchestrationV2Subagent,
) -> Result<
    (
        Option<OrchestrationV2ExecutionNode>,
        Option<OrchestrationV2TurnItem>,
    ),
    Error,
> {
    let view = plan.decision().view;
    let node = view
        .record::<OrchestrationV2ExecutionNode>("node", task.id.as_str())?
        .filter(|node| node.thread_id == task.thread_id);
    let items = match &task.run_id {
        Some(run_id) => view.run_items_of_type(&task.thread_id, run_id, "subagent")?,
        None => view.turn_items_of_type(&task.thread_id, "subagent")?,
    };
    let item = items.into_iter().find(|item| {
        matches!(item, OrchestrationV2TurnItem::Subagent(item) if item.subagent_id == task.id)
    });
    Ok((node, item))
}

fn push_node(
    plan: &mut PlanBuilder<'_>,
    node: OrchestrationV2ExecutionNode,
    driver: &ProviderDriverKind,
) -> Result<(), Error> {
    let mut meta = plan.meta(&node.thread_id)?.node(&node.id).driver(driver);
    if let Some(run_id) = &node.run_id {
        meta = meta.run(run_id);
    }
    plan.push(meta, EventBody::NodeUpdated(Box::new(node)));
    Ok(())
}

fn push_item(
    plan: &mut PlanBuilder<'_>,
    item: OrchestrationV2TurnItem,
    driver: &ProviderDriverKind,
) -> Result<(), Error> {
    let mut meta = plan.meta(item.item_thread_id())?.driver(driver);
    if let Some(run_id) = item.item_run_id() {
        meta = meta.run(run_id);
    }
    if let Some(node_id) = item.item_node_id() {
        meta = meta.node(node_id);
    }
    plan.push(meta, EventBody::TurnItemUpdated(Box::new(item)));
    Ok(())
}

/// `delegated_task.remote.start`: the queued run there that carries a pending task started.
fn start_remote_task(
    plan: &mut PlanBuilder<'_>,
    command: &Command,
    parent_id: &ThreadId,
    task_id: &NodeId,
) -> Result<(), Error> {
    let task = find_task(plan, parent_id, task_id)?.filter(|task| {
        is_app_owned(task)
            && task.remote_child.is_some()
            && task.status == ItemStatus::Pending
            && task.result.is_none()
    });
    let Some(mut task) = task else {
        return Err(refused(
            command,
            format!(
                "Delegated task {} is not a pending remote task of thread {}.",
                task_id.as_str(),
                parent_id.as_str()
            ),
        ));
    };
    let now = plan.decision().now;
    let (node, item) = task_node_and_item(plan, &task)?;
    let driver = task.driver.clone();
    task.status = ItemStatus::Running;
    task.updated_at = now;
    push_task(plan, task, false, now)?;
    if let Some(mut node) = node {
        node.status = NodeStatus::Running;
        push_node(plan, node, &driver)?;
    }
    if let Some(OrchestrationV2TurnItem::Subagent(mut item)) = item {
        item.status = ItemStatus::Running;
        item.updated_at = now;
        push_item(plan, OrchestrationV2TurnItem::Subagent(item), &driver)?;
    }
    Ok(())
}

/// Owes a stop to the thread there of a task that already has its result.
fn owe_remote_stop(
    plan: &mut PlanBuilder<'_>,
    mut task: OrchestrationV2Subagent,
) -> Result<(), Error> {
    let now = plan.decision().now;
    if let Some(child) = task.remote_child.as_mut() {
        child.stopped_there = Some(false);
        child.stop_count = Some(child.stop_count.unwrap_or(0) + 1);
    }
    task.updated_at = now;
    push_task(plan, task, false, now)
}

/// Records a remote task's result and what it wakes. Returns whether the task still delivers it.
fn complete_remote_task(
    plan: &mut PlanBuilder<'_>,
    task: OrchestrationV2Subagent,
    interrupted_parent_run_id: Option<&RunId>,
) -> Result<bool, Error> {
    let now = plan.decision().now;
    let parent = thread(plan, &task.thread_id)?;
    // The interrupted wake's end reserves pending results in its own run.
    let other_run =
        interrupted_parent_run_id.is_none() || task.run_id.as_ref() != interrupted_parent_run_id;
    let completion = if delivery_state(&task) != Some(DeliveryState::Disposed) && other_run {
        let parent_run = match &task.run_id {
            Some(run_id) => find_run(plan, &task.thread_id, run_id)?,
            None => None,
        };
        Some(plan_completion_delivery(
            plan,
            &parent,
            parent_run.as_ref(),
            &task,
            task.clone(),
        )?)
    } else {
        None
    };
    let completed = completion
        .as_ref()
        .map_or_else(|| task.clone(), |completion| completion.task.clone());
    let delivers = delivery_state(&completed) != Some(DeliveryState::Disposed);
    push_task(plan, completed, false, now)?;
    if let Some(completion) = completion {
        completion.push_parent(plan, &parent, now)?;
    }
    Ok(delivers)
}

/// `delegated_task.remote.complete`: the parent half of finalizing a task, with the result its
/// thread on the other server ended with.
fn complete_remote(
    plan: &mut PlanBuilder<'_>,
    command: &Command,
    request: &ServerCommand,
) -> Result<(), Error> {
    let ServerCommand::DelegatedTaskRemoteComplete {
        parent_thread_id,
        task_id,
        status,
        result,
        executed_model,
        remote_result_run_id,
        stopped_there,
        stop_count,
        ..
    } = request
    else {
        return Err(refused(command, "Not a delegated task command."));
    };
    let found = find_task(plan, parent_thread_id, task_id)?.filter(is_app_owned);
    let Some((task, remote)) = found.and_then(|task| {
        let remote = task.remote_child.clone()?;
        Some((task, remote))
    }) else {
        return Err(refused(
            command,
            format!(
                "Delegated task {} is not a remote task of thread {}.",
                task_id.as_str(),
                parent_thread_id.as_str()
            ),
        ));
    };
    let stopped_there = stopped_there.as_deref();
    if stopped_there == Some("stopped") && stop_count.unwrap_or(0) != remote.stop_count.unwrap_or(0)
    {
        return Ok(());
    }
    let mut child = remote.clone();
    if stopped_there.is_some() {
        child.stopped_there = Some(true);
    }
    let now = plan.decision().now;
    // The first result stands. A stop there after it is still recorded, but a run that ended by
    // itself does not settle a stop the task still owes.
    if task.result.is_some() {
        if stopped_there.is_none() {
            return owe_remote_stop(plan, task);
        }
        let owes_stop = matches!(task.status, ItemStatus::Cancelled | ItemStatus::Interrupted)
            || remote.stopped_there == Some(false);
        if remote.stopped_there == Some(true) || (owes_stop && stopped_there != Some("stopped")) {
            return Ok(());
        }
        let mut task = task;
        task.remote_child = Some(child);
        task.updated_at = now;
        return push_task(plan, task, false, now);
    }
    // Cancelling a wake can move delivery to a sibling before this commits.
    let owner = match remote_result_run_id {
        Some(run_id) => remote_result_tasks(plan, parent_thread_id, &child, run_id, false)?
            .into_iter()
            .next(),
        None => None,
    };
    let status: ItemStatus = serde_json::from_value(Value::from(status.as_str()))
        .map_err(|error| refused(command, error.to_string()))?;
    let driver = task.driver.clone();
    let (node, item) = task_node_and_item(plan, &task)?;
    let mut updated = task.clone();
    updated.remote_child = Some(child);
    updated.status = status;
    updated.result = Some(result.clone());
    if let Some(run_id) = remote_result_run_id {
        updated.remote_result_run_id = Some(run_id.clone());
    }
    if owner.is_some() && task.completion_delivery.is_none() {
        updated.completion_delivery = Some(OrchestrationV2DelegatedCompletionTaskDelivery {
            state: DeliveryState::Disposed,
            observed_by_run_id: None,
            shared_remote_result: Some(Default::default()),
        });
    }
    if let Some(model) = executed_model {
        updated.executed_model = Some(model.clone());
    }
    updated.completed_at = Some(now);
    updated.updated_at = now;
    complete_remote_task(plan, updated, None)?;
    if let Some(mut node) = node {
        node.status = node_status(status);
        node.completed_at = Some(now);
        push_node(plan, node, &driver)?;
    }
    if let Some(OrchestrationV2TurnItem::Subagent(mut item)) = item {
        item.status = status;
        item.result = Some(result.clone());
        item.completed_at = Some(now);
        item.updated_at = now;
        push_item(plan, OrchestrationV2TurnItem::Subagent(item), &driver)?;
    }
    let prefix = remote_question_prefix(task_id);
    let questions: Vec<RunId> = plan
        .run_window(parent_thread_id, &[])?
        .into_iter()
        .filter(|run| {
            run.status == RunStatus::Queued && run.user_message_id.as_str().starts_with(&prefix)
        })
        .map(|run| run.id)
        .collect();
    for run_id in questions {
        queue::cancel_queued_run(plan, parent_thread_id, &run_id)?;
    }
    Ok(())
}
