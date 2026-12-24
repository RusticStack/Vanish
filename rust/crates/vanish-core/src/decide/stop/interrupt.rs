//! `run.interrupt` (`dispatchRunInterrupt`) and the run it settles itself.

use std::collections::HashMap;

use vanish_contracts::{
    MessageId, OrchestrationV2ConversationMessage, OrchestrationV2ExecutionNode,
    OrchestrationV2ExecutionNodeStatus as NodeStatus, OrchestrationV2ProviderThread,
    OrchestrationV2ProviderThreadStatus, OrchestrationV2ProviderTurn,
    OrchestrationV2ProviderTurnStatus as TurnStatus, OrchestrationV2Run, OrchestrationV2RunAttempt,
    OrchestrationV2RunAttemptStatus as AttemptStatus, OrchestrationV2RunStatus as RunStatus,
    OrchestrationV2RuntimeRequest, OrchestrationV2RuntimeRequestResponseCapability as Capability,
    OrchestrationV2RuntimeRequestStatus as RequestStatus, OrchestrationV2SubagentOrigin,
    OrchestrationV2TurnItem, OrchestrationV2TurnItemRunInterruptRequest,
    OrchestrationV2TurnItemRunInterruptResult, OrchestrationV2TurnItemStatus as ItemStatus,
    ProviderThreadId, ProviderTurnId, RunId, ThreadId, lit,
};

use super::{Stop, background, capture_checkpoint, command_id, hold, push_item, tasks};
use crate::decide::items::TurnItemExt as _;
use crate::decide::messages::{
    WORKSPACE_PREPARATION_INPUT, is_active, steer::dismiss_pending_secret_requests,
};
use crate::decide::{PlanBuilder, delegation, policy};
use crate::ids::run_signal_turn_item as signal_id;
use crate::model::{
    EffectCancellation, EffectRequest, EffectType, Error, EventBody, PendingEffect,
};

const STOPPED_BY_USER: &str = "Stopped by user";
const STOPPED_BY_PROVIDER: &str = "Stopped by the provider";

/// The turn item types Stop reads while they are open.
const OPEN_TYPES: [&str; 5] = [
    "command_execution",
    "dynamic_tool",
    "subagent",
    "assistant_message",
    "reasoning",
];

pub(super) struct Interrupt<'c> {
    pub stop: Stop<'c>,
    pub run_id: &'c RunId,
    pub hold_queue: bool,
    /// Force stop picked this run before it settled; one that ended has nothing to stop.
    pub allow_already_settled: bool,
}

/// The runs a Stop looks at: the unfinished ones, the newest, and those named.
pub(super) fn stop_runs(
    plan: &PlanBuilder<'_>,
    thread_id: &ThreadId,
    named: impl IntoIterator<Item = RunId>,
) -> Result<Vec<OrchestrationV2Run>, Error> {
    let view = plan.decision().view;
    let mut runs = plan.live_runs(thread_id)?;
    let latest = view.latest_unqueued_run(thread_id)?;
    for run in latest.into_iter() {
        if !runs.iter().any(|known| known.id == run.id) {
            runs.push(run);
        }
    }
    for id in named {
        if !runs.iter().any(|known| known.id == id)
            && let Some(run) = view.run(thread_id, &id)?
        {
            runs.push(run);
        }
    }
    runs.sort_by_key(|run| run.ordinal);
    Ok(runs)
}

/// The thread's open items of the types Stop reads.
pub(super) fn open_items(
    plan: &PlanBuilder<'_>,
    thread_id: &ThreadId,
    types: &[&str],
) -> Result<Vec<OrchestrationV2TurnItem>, Error> {
    Ok(plan
        .decision()
        .view
        .open_turn_items(thread_id)?
        .into_iter()
        .filter(|item| types.contains(&item.item_type()))
        .collect())
}

pub(super) fn run_interrupt(
    plan: &mut PlanBuilder<'_>,
    interrupt: &Interrupt<'_>,
) -> Result<Option<EffectCancellation>, Error> {
    let decision = plan.decision();
    let view = decision.view;
    let now = decision.now;
    let thread_id = interrupt.stop.thread_id;
    let command = interrupt.stop.command_id;
    let refused = |cause: String| policy::refused(command, "run.interrupt", cause);
    let Some(thread) = plan.thread(thread_id)? else {
        return Err(policy::thread_not_found(thread_id));
    };
    let items = open_items(plan, thread_id, &OPEN_TYPES)?;
    let mut named = vec![interrupt.run_id.clone()];
    named.extend(items.iter().filter_map(|item| item.item_run_id().cloned()));
    let runs = stop_runs(plan, thread_id, named)?;
    let not_interruptible = || refused(format!("Run {} is not interruptible.", interrupt.run_id));
    let Some(run) = runs.iter().find(|run| run.id == *interrupt.run_id).cloned() else {
        return Err(not_interruptible());
    };
    let root: Option<OrchestrationV2ExecutionNode> = match &run.root_node_id {
        Some(id) => view.record("node", id.as_str())?,
        None => None,
    };
    let provider_threads = view.provider_threads(thread_id)?;
    let provider_thread = provider_threads
        .iter()
        .find(|candidate| Some(&candidate.id) == run.provider_thread_id.as_ref());
    let (Some(root), Some(provider_thread)) = (root, provider_thread) else {
        return Err(not_interruptible());
    };
    let attempts: Vec<OrchestrationV2RunAttempt> =
        view.run_records(thread_id, "attempt", &run.id)?;
    let mut turns: Vec<OrchestrationV2ProviderTurn> =
        view.run_records(thread_id, "provider_turn", &run.id)?;
    turns.sort_by_key(|turn| turn.ordinal);
    let has_background_work = runs
        .iter()
        .rfind(|candidate| candidate.status != RunStatus::Queued)
        .is_some_and(|latest| latest.id == run.id)
        && background::has_pending(
            &run,
            &runs,
            &provider_threads,
            thread.active_provider_thread_id.as_ref(),
            &items,
        );
    // A failed start has no provider turn. Background work still belongs to the provider
    // thread, so Stop reaches its latest accepted turn.
    let mut provider_turn = turns
        .iter()
        .rfind(|turn| {
            turn.run_attempt_id == run.active_attempt_id
                && (run.status == RunStatus::Running
                    || turn.status == TurnStatus::Running
                    || has_background_work)
        })
        .cloned();
    if provider_turn.is_none() && has_background_work {
        provider_turn = view.latest_provider_turn(thread_id, &provider_thread.id)?;
    }
    let completion = plan
        .message(&run.user_message_id)?
        .and_then(|message| message.delegated_completion);
    let cohort_run_id = completion.as_ref().map_or_else(
        || run.id.clone(),
        |completion| completion.parent_run_id.clone(),
    );

    let request_id = signal_id(&run.id, "interrupt-request");
    let request_ordinal = plan.next_turn_item_ordinal(thread_id)?;
    let request = OrchestrationV2TurnItem::RunInterruptRequest(Box::new(
        OrchestrationV2TurnItemRunInterruptRequest {
            deferred_work: None,
            tool_non_execution_kind: None,
            tool_surface: None,
            tool_icon: None,
            tool_source: None,
            id: request_id.clone(),
            thread_id: thread_id.clone(),
            run_id: Some(run.id.clone()),
            node_id: Some(root.id.clone()),
            provider_thread_id: Some(provider_thread.id.clone()),
            provider_turn_id: provider_turn.as_ref().map(|turn| turn.id.clone()),
            native_item_ref: None,
            parent_item_id: None,
            ordinal: request_ordinal,
            status: ItemStatus::Completed,
            title: Some("Interrupt requested".to_owned()),
            started_at: Some(now),
            completed_at: Some(now),
            updated_at: now,
            r#type: lit::RunInterruptRequest,
            message: interrupt.stop.reason.unwrap_or(STOPPED_BY_USER).to_owned(),
            stopped_by: interrupt.stop.stopped_by.cloned(),
            unresponsive_at: None,
        },
    ));

    let other_interrupts = if has_background_work || interrupt.hold_queue {
        other_thread_interrupts(
            plan,
            thread_id,
            &runs,
            &items,
            &provider_threads,
            &provider_thread.id,
        )?
    } else {
        Vec::new()
    };

    let remaining = Remaining {
        interrupt,
        runs: &runs,
        run: &run,
        cohort_run_id: &cohort_run_id,
        completion_tasks: completion
            .as_ref()
            .map(|completion| completion.task_ids.as_slice()),
    };

    if provider_turn.is_none()
        && matches!(
            run.status,
            RunStatus::Preparing | RunStatus::Starting | RunStatus::Running
        )
    {
        let Some(attempt) = attempts
            .iter()
            .find(|attempt| Some(&attempt.id) == run.active_attempt_id.as_ref())
        else {
            return Err(refused(format!(
                "Run {} has no active attempt to interrupt.",
                interrupt.run_id
            )));
        };
        let result = OrchestrationV2TurnItem::RunInterruptResult(Box::new(
            OrchestrationV2TurnItemRunInterruptResult {
                deferred_work: None,
                tool_non_execution_kind: None,
                tool_surface: None,
                tool_icon: None,
                tool_source: None,
                id: signal_id(&run.id, "interrupt-result"),
                thread_id: thread_id.clone(),
                run_id: Some(run.id.clone()),
                node_id: Some(root.id.clone()),
                provider_thread_id: Some(provider_thread.id.clone()),
                provider_turn_id: None,
                native_item_ref: None,
                parent_item_id: Some(request_id),
                ordinal: request_ordinal + 1,
                status: ItemStatus::Interrupted,
                title: Some("Interrupted".to_owned()),
                started_at: Some(now),
                completed_at: Some(now),
                updated_at: now,
                r#type: lit::RunInterruptResult,
                message: "Run interrupted before provider start".to_owned(),
            },
        ));
        push_item(plan, &run, &root.id, request)?;
        push_item(plan, &run, &root.id, result)?;
        let preparation = items.iter().find(|item| {
            matches!(item, OrchestrationV2TurnItem::CommandExecution(command)
                if command.run_id.as_ref() == Some(&run.id)
                    && command.input == WORKSPACE_PREPARATION_INPUT
                    && command.status == ItemStatus::Running)
        });
        if let Some(OrchestrationV2TurnItem::CommandExecution(command)) = preparation {
            let mut command = command.clone();
            command.status = ItemStatus::Interrupted;
            command.title = Some("Workspace preparation interrupted".to_owned());
            command.output = Some(
                interrupt
                    .stop
                    .reason
                    .unwrap_or("Interrupted before provider start")
                    .to_owned(),
            );
            command.completed_at = Some(now);
            command.updated_at = now;
            push_item(
                plan,
                &run,
                &root.id,
                OrchestrationV2TurnItem::CommandExecution(command),
            )?;
        }
        let mut attempt = attempt.clone();
        attempt.status = AttemptStatus::Interrupted;
        attempt.completed_at = Some(now);
        let meta = plan
            .meta(thread_id)?
            .run(&run.id)
            .node(&root.id)
            .instance(&run.provider_instance_id);
        plan.push(meta, EventBody::RunAttemptUpdated(Box::new(attempt)));
        let mut node = root.clone();
        node.status = NodeStatus::Interrupted;
        node.completed_at = Some(now);
        let meta = plan
            .meta(thread_id)?
            .run(&run.id)
            .node(&root.id)
            .instance(&run.provider_instance_id);
        plan.push(meta, EventBody::NodeUpdated(Box::new(node)));
        let mut ended = run.clone();
        ended.status = RunStatus::Interrupted;
        ended.completed_at = Some(now);
        let meta = plan
            .meta(thread_id)?
            .run(&run.id)
            .node(&root.id)
            .instance(&run.provider_instance_id);
        plan.push(meta, EventBody::RunUpdated(Box::new(ended)));
        // Stop cancels a pending restart, so it must end the turn that restart could not stop.
        let mut effects = other_interrupts;
        if let Some(turn) = turns.iter().rfind(|turn| {
            turn.status == TurnStatus::Running
                && attempts
                    .iter()
                    .any(|attempt| Some(&attempt.id) == turn.run_attempt_id.as_ref())
        }) && let Some(owner) = provider_threads
            .iter()
            .find(|candidate| candidate.id == turn.provider_thread_id)
            && let Some(effect) = live_interrupt(plan, thread_id, owner, &turn.id)?
            && !effects.iter().any(|known| known.id == effect.id)
        {
            effects.push(effect);
        }
        remaining.stop(plan)?;
        for effect in effects {
            plan.push_effect(effect);
        }
        if let Some(scope_id) = root.checkpoint_scope_id {
            capture_checkpoint(plan, &run, scope_id)?;
        }
        return Ok(Some(EffectCancellation {
            thread_ids: None,
            effect_types: vec![
                EffectType::ProviderTurnStart,
                EffectType::ProviderTurnRestart,
            ],
            reason: format!(
                "Run {} was interrupted before its provider turn started.",
                run.id
            ),
        }));
    }

    let Some(provider_turn) = provider_turn else {
        if interrupt.allow_already_settled
            && !has_background_work
            && !is_active(&run)
            && run.status != RunStatus::Queued
        {
            return Ok(None);
        }
        return Err(not_interruptible());
    };
    let session = provider_thread
        .provider_session_id
        .as_ref()
        .and_then(|id| decision.facts.sessions.get(id));
    let Some(session) = session else {
        push_item(plan, &run, &root.id, request)?;
        remaining.stop(plan)?;
        let cancellation = settle_interrupted(plan, interrupt, &provider_turn, None)?;
        background::settle_work(
            plan,
            thread_id,
            &background::Work {
                runs: &runs,
                items: &items,
                stopped: &provider_thread.id,
                through_ordinal: run.ordinal,
            },
        )?;
        for effect in other_interrupts {
            plan.push_effect(effect);
        }
        return Ok(cancellation);
    };
    let session_id = session.provider_session.id.clone();
    policy::ensure_interrupt(&policy::Check {
        command_id: command,
        command_type: "run.interrupt",
        provider_instance_id: &run.provider_instance_id,
        capabilities: &session.provider_session.capabilities,
    })?;
    push_item(plan, &run, &root.id, request)?;
    remaining.stop(plan)?;
    let id = command_id(plan, thread_id)?;
    plan.effect(
        format!("effect:{id}:provider-turn.interrupt:{}", provider_turn.id),
        thread_id,
        EffectRequest::ProviderTurnInterrupt {
            provider_session_id: session_id,
            provider_thread_id: provider_thread.id.clone(),
            provider_turn_id: provider_turn.id.clone(),
            subagent: None,
        },
    );
    for effect in other_interrupts {
        plan.push_effect(effect);
    }
    Ok(None)
}

/// What Stop ends besides the turn.
struct Remaining<'a> {
    interrupt: &'a Interrupt<'a>,
    runs: &'a [OrchestrationV2Run],
    run: &'a OrchestrationV2Run,
    cohort_run_id: &'a RunId,
    completion_tasks: Option<&'a [vanish_contracts::NodeId]>,
}

impl Remaining<'_> {
    fn stop(&self, plan: &mut PlanBuilder<'_>) -> Result<(), Error> {
        let thread_id = self.interrupt.stop.thread_id;
        if self.interrupt.hold_queue {
            hold::hold_thread(
                plan,
                &self.interrupt.stop,
                self.runs,
                std::slice::from_ref(self.cohort_run_id),
                Some(&self.run.id),
            )?;
        } else {
            let mut parents = vec![self.cohort_run_id];
            if *self.cohort_run_id != self.run.id {
                parents.push(&self.run.id);
            }
            for parent in parents {
                delegation::dispose_completion_cohort(
                    plan,
                    &delegation::Disposal {
                        thread_id,
                        parent_run_id: parent,
                        disposition: hold::STOPPED,
                        cancel_queued_delivery: true,
                        interrupted_wake_task_ids: self
                            .completion_tasks
                            .filter(|_| *parent != self.run.id),
                        interrupted_run_id: Some(&self.run.id),
                    },
                )?;
            }
        }
        dismiss_pending_secret_requests(plan, thread_id, self.run)
    }
}

/// An interrupt of a turn of another provider thread whose session is live.
fn live_interrupt(
    plan: &PlanBuilder<'_>,
    thread_id: &ThreadId,
    owner: &OrchestrationV2ProviderThread,
    turn_id: &ProviderTurnId,
) -> Result<Option<PendingEffect>, Error> {
    let Some(session_id) = owner
        .provider_session_id
        .as_ref()
        .filter(|id| plan.decision().facts.sessions.contains_key(*id))
    else {
        return Ok(None);
    };
    let command_id = command_id(plan, thread_id)?;
    Ok(Some(PendingEffect {
        id: format!("effect:{command_id}:provider-turn.interrupt:{turn_id}"),
        command_id,
        thread_id: thread_id.clone(),
        request: EffectRequest::ProviderTurnInterrupt {
            provider_session_id: session_id.clone(),
            provider_thread_id: owner.id.clone(),
            provider_turn_id: turn_id.clone(),
            subagent: None,
        },
        available_at: None,
    }))
}

/// Interrupts each other provider thread at its latest pending turn, so settlement covers all
/// its work. A native subagent item names the child thread but the parent turn, and
/// interrupting that turn reaches the subagent.
fn other_thread_interrupts(
    plan: &PlanBuilder<'_>,
    thread_id: &ThreadId,
    runs: &[OrchestrationV2Run],
    items: &[OrchestrationV2TurnItem],
    provider_threads: &[OrchestrationV2ProviderThread],
    stopped: &ProviderThreadId,
) -> Result<Vec<PendingEffect>, Error> {
    let view = plan.decision().view;
    let mut latest: Vec<(ProviderThreadId, ProviderTurnId, i64)> = Vec::new();
    for item in background::pending_items(items, runs) {
        let Some(turn_id) = item.item_provider_turn_id() else {
            continue;
        };
        let turn: Option<OrchestrationV2ProviderTurn> =
            view.record("provider_turn", turn_id.as_str())?;
        let Some(turn) = turn.filter(|turn| turn.provider_thread_id != *stopped) else {
            continue;
        };
        let ordinal = item
            .item_run_id()
            .and_then(|id| runs.iter().find(|run| run.id == *id))
            .map_or(-1, |run| i64::try_from(run.ordinal).unwrap_or(i64::MAX));
        match latest
            .iter_mut()
            .find(|(owner, _, _)| *owner == turn.provider_thread_id)
        {
            Some(entry) if ordinal > entry.2 => {
                *entry = (turn.provider_thread_id, turn.id, ordinal)
            }
            Some(_) => {}
            None => latest.push((turn.provider_thread_id, turn.id, ordinal)),
        }
    }
    let mut effects = Vec::new();
    for (owner_id, turn_id, _) in latest {
        if let Some(owner) = provider_threads.iter().find(|owner| owner.id == owner_id)
            && let Some(effect) = live_interrupt(plan, thread_id, owner, &turn_id)?
        {
            effects.push(effect);
        }
    }
    Ok(effects)
}

/// Settles a running run whose provider may never report its end: the session or native turn
/// already died, or its final write failed. `reason` replaces the stored Stop's.
pub(super) fn settle_interrupted(
    plan: &mut PlanBuilder<'_>,
    interrupt: &Interrupt<'_>,
    provider_turn: &OrchestrationV2ProviderTurn,
    reason: Option<&str>,
) -> Result<Option<EffectCancellation>, Error> {
    let view = plan.decision().view;
    let now = plan.decision().now;
    let thread_id = interrupt.stop.thread_id;
    let Some(attempt_id) = &provider_turn.run_attempt_id else {
        return Ok(None);
    };
    let attempt: Option<OrchestrationV2RunAttempt> = view.record("attempt", attempt_id.as_str())?;
    let Some(attempt) = attempt.filter(|attempt| attempt.status != AttemptStatus::Pending) else {
        return Ok(None);
    };
    let Some(run) = view.run(thread_id, &attempt.run_id)? else {
        return Ok(None);
    };
    let root: Option<OrchestrationV2ExecutionNode> = match &run.root_node_id {
        Some(id) => view.record("node", id.as_str())?,
        None => None,
    };
    let Some(root) = root else {
        return Ok(None);
    };
    if run.active_attempt_id.as_ref() != Some(&attempt.id) || run.status != RunStatus::Running {
        return Ok(None);
    }
    let meta = |plan: &mut PlanBuilder<'_>| {
        Ok::<_, Error>(
            plan.meta(thread_id)?
                .run(&run.id)
                .node(&root.id)
                .instance(&run.provider_instance_id),
        )
    };
    if provider_turn.status == TurnStatus::Running {
        let mut turn = provider_turn.clone();
        turn.status = TurnStatus::Interrupted;
        turn.completed_at = Some(now);
        let event = meta(plan)?;
        plan.push(event, EventBody::ProviderTurnUpdated(Box::new(turn)));
    }
    // An attempt that already ended keeps its status; only its run was left running.
    if attempt.status == AttemptStatus::Running {
        let mut attempt = attempt.clone();
        attempt.status = AttemptStatus::Interrupted;
        attempt.completed_at = Some(now);
        let event = meta(plan)?;
        plan.push(event, EventBody::RunAttemptUpdated(Box::new(attempt)));
    }
    let provider_thread: Option<OrchestrationV2ProviderThread> =
        view.record("provider_thread", provider_turn.provider_thread_id.as_str())?;
    if let Some(thread) = &provider_thread
        && thread.status == OrchestrationV2ProviderThreadStatus::Active
        && thread.last_run_ordinal == Some(run.ordinal)
    {
        let mut thread = thread.clone();
        thread.status = OrchestrationV2ProviderThreadStatus::Idle;
        thread.updated_at = now;
        let event = meta(plan)?;
        plan.push(event, EventBody::ProviderThreadUpdated(Box::new(thread)));
    }
    let open = open_items(plan, thread_id, &OPEN_TYPES)?;
    let run_open: Vec<&OrchestrationV2TurnItem> = open
        .iter()
        .filter(|item| {
            item.item_run_id() == Some(&run.id)
                && matches!(item.item_type(), "assistant_message" | "reasoning")
        })
        .collect();
    // A streaming message has its item still open.
    let message_ids: Vec<MessageId> = run_open
        .iter()
        .filter_map(|item| match item {
            OrchestrationV2TurnItem::AssistantMessage(item) => Some(item.message_id.clone()),
            _ => None,
        })
        .collect();
    for id in &message_ids {
        let Some(mut message) =
            plan.message(id)?
                .filter(|message: &OrchestrationV2ConversationMessage| {
                    message.streaming && message.run_id.as_ref() == Some(&run.id)
                })
        else {
            continue;
        };
        message.streaming = false;
        message.updated_at = now;
        let mut event = meta(plan)?;
        if let Some(node_id) = &message.node_id {
            event = event.node(node_id);
        }
        plan.push(event, EventBody::MessageUpdated(Box::new(message)));
    }
    let request_cards: Vec<OrchestrationV2TurnItem> =
        open_items(plan, thread_id, &["approval_request", "user_input_request"])?
            .into_iter()
            .filter(|item| {
                item.item_run_id() == Some(&run.id) && *item.item_status() == ItemStatus::Waiting
            })
            .collect();
    let run_tasks = view.run_subagents(thread_id, &run.id)?;
    let delegated: Vec<_> = run_tasks
        .iter()
        .filter(|task| task.origin == OrchestrationV2SubagentOrigin::AppOwned)
        .map(|task| task.id.clone())
        .collect();
    let nodes: Vec<OrchestrationV2ExecutionNode> = view
        .run_records::<OrchestrationV2ExecutionNode>(thread_id, "node", &run.id)?
        .into_iter()
        .filter(|node| !delegated.contains(&node.id))
        .collect();
    tasks::cascade(
        plan,
        &run,
        &tasks::Open {
            subagents: run_tasks
                .into_iter()
                .filter(|task| task.origin != OrchestrationV2SubagentOrigin::AppOwned)
                .collect(),
            nodes,
            child_items: run_open.into_iter().cloned().chain(request_cards).collect(),
        },
        now,
    )?;
    let pending: Vec<OrchestrationV2RuntimeRequest> = view.open_records(thread_id, "request")?;
    if !pending.is_empty() {
        let run_nodes: HashMap<_, _> = view
            .run_records::<OrchestrationV2ExecutionNode>(thread_id, "node", &run.id)?
            .into_iter()
            .map(|node| (node.id.clone(), node))
            .collect();
        for mut request in pending {
            if request.status != RequestStatus::Pending || !run_nodes.contains_key(&request.node_id)
            {
                continue;
            }
            request.status = RequestStatus::Cancelled;
            request.resolved_at = Some(now);
            request.response_capability = Capability::NotResumable(
                vanish_contracts::OrchestrationV2RuntimeRequestResponseCapabilityNotResumable {
                    r#type: lit::NotResumable,
                    reason: "The run was interrupted.".to_owned(),
                },
            );
            let event = meta(plan)?.node(&request.node_id);
            plan.push(event, EventBody::RuntimeRequestUpdated(Box::new(request)));
        }
    }
    if let Some(provider_thread) = &provider_thread {
        let message = match reason {
            Some(reason) => Some(reason.to_owned()),
            None => interrupt_reason(plan, &run.id)?,
        };
        let result = OrchestrationV2TurnItem::RunInterruptResult(Box::new(
            OrchestrationV2TurnItemRunInterruptResult {
                deferred_work: None,
                tool_non_execution_kind: None,
                tool_surface: None,
                tool_icon: None,
                tool_source: None,
                id: signal_id(&run.id, "interrupt-result"),
                thread_id: thread_id.clone(),
                run_id: Some(run.id.clone()),
                node_id: Some(root.id.clone()),
                provider_thread_id: Some(provider_thread.id.clone()),
                provider_turn_id: root.provider_turn_id.clone(),
                native_item_ref: None,
                parent_item_id: Some(signal_id(&run.id, "interrupt-request")),
                ordinal: run.ordinal * 100 + 98,
                status: ItemStatus::Interrupted,
                title: Some("Interrupted".to_owned()),
                started_at: Some(now),
                completed_at: Some(now),
                updated_at: now,
                r#type: lit::RunInterruptResult,
                message: message.unwrap_or_else(|| STOPPED_BY_PROVIDER.to_owned()),
            },
        ));
        push_item(plan, &run, &root.id, result)?;
    }
    let mut ended = run.clone();
    ended.delegated_completion = None;
    ended.status = RunStatus::Interrupted;
    ended.completed_at = Some(now);
    let event = meta(plan)?;
    plan.push(event, EventBody::RunUpdated(Box::new(ended)));
    if let Some(scope_id) = root.checkpoint_scope_id.clone() {
        capture_checkpoint(plan, &run, scope_id)?;
    }
    // A provider that never sent a terminal event may never answer its steers either.
    Ok(Some(EffectCancellation {
        thread_ids: None,
        effect_types: vec![EffectType::ProviderTurnSteer],
        reason: format!("Run {} was interrupted during steer delivery.", run.id),
    }))
}

/// Why the run was told to stop: the request planned now, or the stored one.
fn interrupt_reason(plan: &PlanBuilder<'_>, run_id: &RunId) -> Result<Option<String>, Error> {
    let planned = plan.events().iter().rev().find_map(|event| match event {
        crate::model::DomainEvent::TurnItemUpdated(event) => match &event.payload {
            OrchestrationV2TurnItem::RunInterruptRequest(item)
                if item.run_id.as_ref() == Some(run_id) =>
            {
                Some(item.message.clone())
            }
            _ => None,
        },
        _ => None,
    });
    if planned.is_some() {
        return Ok(planned);
    }
    let id = signal_id(run_id, "interrupt-request");
    Ok(match plan.decision().view.turn_item(&id)? {
        Some(OrchestrationV2TurnItem::RunInterruptRequest(item))
            if item.status == ItemStatus::Completed =>
        {
            Some(item.message)
        }
        _ => None,
    })
}

/// `thread.interrupt.unresponsive`: the Stop went unanswered.
pub(super) fn unresponsive(
    plan: &mut PlanBuilder<'_>,
    thread_id: &ThreadId,
    provider_thread_id: &ProviderThreadId,
    provider_turn_id: &ProviderTurnId,
) -> Result<(), Error> {
    let view = plan.decision().view;
    let now = plan.decision().now;
    let turn: Option<OrchestrationV2ProviderTurn> =
        view.record("provider_turn", provider_turn_id.as_str())?;
    let Some(attempt_id) = turn
        .filter(|turn| turn.provider_thread_id == *provider_thread_id)
        .and_then(|turn| turn.run_attempt_id)
    else {
        return Ok(());
    };
    let attempt: Option<OrchestrationV2RunAttempt> = view.record("attempt", attempt_id.as_str())?;
    let Some(run) = (match &attempt {
        Some(attempt) => view.run(thread_id, &attempt.run_id)?,
        None => None,
    }) else {
        return Ok(());
    };
    // A settled run still counts: Stop may have targeted its background work.
    if run.active_attempt_id.as_ref() != Some(&attempt_id) {
        return Ok(());
    }
    // A provider that stopped late already wrote the result; it needs no Force stop.
    let result = view.turn_item(&signal_id(&run.id, "interrupt-result"))?;
    if result.is_some_and(|item| {
        matches!(
            item.item_status(),
            ItemStatus::Completed | ItemStatus::Interrupted
        )
    }) {
        return Ok(());
    }
    let Some(OrchestrationV2TurnItem::RunInterruptRequest(mut request)) =
        view.turn_item(&signal_id(&run.id, "interrupt-request"))?
    else {
        return Ok(());
    };
    if request.unresponsive_at.is_some() {
        return Ok(());
    }
    request.unresponsive_at = Some(now);
    request.updated_at = now;
    let node_id = request.node_id.clone();
    let mut meta = plan
        .meta(thread_id)?
        .run(&run.id)
        .instance(&run.provider_instance_id);
    if let Some(node_id) = &node_id {
        meta = meta.node(node_id);
    }
    plan.push(
        meta,
        EventBody::TurnItemUpdated(Box::new(OrchestrationV2TurnItem::RunInterruptRequest(
            request,
        ))),
    );
    Ok(())
}
