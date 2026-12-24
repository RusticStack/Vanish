//! Turns one provider update into stored events (`ProviderEventIngestor.ts`). The reads and the
//! write share one transaction, so today's per-thread command locks have no job here.
//!
//! Not ported: the out-of-memory reason of a systemd scope, the usage hub's reset time, and the
//! usage refresh after a limit (the server does that from the stored error item).

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use vanish_contracts::{
    DateTimeUtc, EventId, ModelSelection, NodeId, OrchestrationV2AppThread,
    OrchestrationV2AppThreadSettledOverride, OrchestrationV2CheckpointStatus,
    OrchestrationV2DomainEventProviderSessionAttachedType,
    OrchestrationV2DomainEventThreadArchivedType, OrchestrationV2ExecutionNodeKind,
    OrchestrationV2ExecutionNodeStatus, OrchestrationV2NativeRefStrength,
    OrchestrationV2NotificationSource, OrchestrationV2PendingRuntimeRequestSummaryKind,
    OrchestrationV2PlanArtifact, OrchestrationV2PlanArtifactTodoList, OrchestrationV2PlanStep,
    OrchestrationV2PlanStepStatus, OrchestrationV2ProviderFailureClass,
    OrchestrationV2ProviderTurn, OrchestrationV2ProviderTurnStatus, OrchestrationV2Run,
    OrchestrationV2RunStatus, OrchestrationV2RuntimeRequestResponseCapability,
    OrchestrationV2RuntimeRequestStatus, OrchestrationV2Subagent, OrchestrationV2SubagentOrigin,
    OrchestrationV2TurnItem, OrchestrationV2TurnItemStatus, ProviderDriverKind,
    ProviderOptionSelectionValue, ProviderThreadId, ProviderTurnId, RunId, RuntimeRequestId,
    ThreadId, TurnItemId,
};

use super::bridge::{self, ItemBase, turn_item};
use super::trim;
use crate::ids;
use crate::model::{
    Clock, DomainEvent, Error, EventBody, EventMeta, Guard, IdRequest, IdSource, IngestInput,
    SteerStatus, StoredEvent, TerminalStatus, TurnTerminal, Update, Write,
};
use crate::store::{Tx, reads};

/// What ingesting needs besides the database.
#[derive(Clone)]
pub(crate) struct Ingest {
    pub clock: Arc<dyn Clock>,
    pub ids: Arc<dyn IdSource>,
}

impl Ingest {
    /// Stores one update within the caller's transaction and returns what was written.
    pub fn apply(&self, tx: &mut Tx<'_>, input: &IngestInput) -> Result<Vec<StoredEvent>, Error> {
        let driver = driver_of(&input.update);
        let mut out = Events {
            ingest: self,
            input,
            driver,
            now: self.clock.now(),
            events: Vec::new(),
        };
        out.normalize(tx)?;
        let events = std::mem::take(&mut out.events);
        if events.is_empty() {
            return Ok(Vec::new());
        }
        let mut stored = tx.write(write_for(input, events))?.unwrap_or_default();
        // A native subagent's child thread has no runs of its own, so it follows its task here.
        if let Update::SubagentUpdated { subagent, .. } = &input.update {
            if !stored.is_empty() {
                stored.extend(out.sync_child_model(tx, subagent)?);
                stored.extend(out.unsettle_resumed_child(tx, subagent)?);
            }
        }
        Ok(stored)
    }

    /// The thread's branch changed while it was created: git renames before it scans the
    /// committed threads, so this one can hold the old name.
    pub fn branch_renamed(
        &self,
        tx: &mut Tx<'_>,
        input: &IngestInput,
        thread_id: &ThreadId,
        branch: String,
    ) -> Result<Vec<StoredEvent>, Error> {
        let Some(mut thread) = reads::thread(tx.conn(), thread_id)? else {
            return Ok(Vec::new());
        };
        if thread.branch.as_ref() == Some(&branch) {
            return Ok(Vec::new());
        }
        let mut out = Events {
            ingest: self,
            input,
            driver: driver_of(&input.update),
            now: self.clock.now(),
            events: Vec::new(),
        };
        thread.branch = Some(branch);
        thread.updated_at = out.now;
        out.thread(
            OrchestrationV2DomainEventThreadArchivedType::ThreadMetadataUpdated,
            thread,
        )?;
        out.write_alone(tx)
    }
}

/// The guards and switches of `ingestNormalized`.
fn write_for(input: &IngestInput, events: Vec<DomainEvent>) -> Write {
    let guard_pending_request_cancellations = match &input.update {
        Update::TurnTerminal(_) | Update::ProviderTurnUpdated { .. } => true,
        Update::RuntimeRequestUpdated {
            runtime_request, ..
        } => runtime_request.kind == OrchestrationV2PendingRuntimeRequestSummaryKind::UserInput,
        _ => false,
    };
    let mut write = Write {
        command_id: input.command_id.clone(),
        guard_pending_request_cancellations,
        ..Write::default()
    };
    if let Some(owner) = &input.write_if_provider_thread_owner {
        write.guards.push(Guard::ProviderThreadOwner {
            provider_thread_id: owner.provider_thread_id.clone(),
            run_id: owner.run_id.clone(),
            active_attempt_id: owner.active_attempt_id.clone(),
            expected_last_run_ordinal: owner.expected_last_run_ordinal,
        });
    } else if let Some(run) = &input.write_if_run_current {
        write.thread_id = Some(input.thread_id.clone());
        write.guards.push(Guard::RunCurrent {
            thread_id: input.thread_id.clone(),
            run_id: run.run_id.clone(),
            active_attempt_id: run.active_attempt_id.clone(),
            expected_status: run.expected_status.clone(),
            unless_interrupt_requested: None,
        });
    } else if let Update::SteerUpdated {
        status: SteerStatus::Completed,
        at_prompt_start: Some(true),
        ..
    } = &input.update
    {
        // The provider put the steered message first in its turn.
        if let Some(DomainEvent::TurnItemUpdated(event)) = events.first() {
            if let OrchestrationV2TurnItem::UserMessage(item) = &event.payload {
                write.move_turn_item_to_end = Some(item.id.clone());
            }
        }
    }
    write.events = events;
    write
}

fn driver_of(update: &Update) -> ProviderDriverKind {
    match update {
        Update::AppThreadCreated { driver, .. }
        | Update::ProviderSessionUpdated { driver, .. }
        | Update::ProviderThreadUpdated { driver, .. }
        | Update::ThreadModelSelectionUpdated { driver, .. }
        | Update::ProviderTurnUpdated { driver, .. }
        | Update::NodeUpdated { driver, .. }
        | Update::SubagentUpdated { driver, .. }
        | Update::MessageUpdated { driver, .. }
        | Update::TurnItemUpdated { driver, .. }
        | Update::SteerUpdated { driver, .. }
        | Update::BackgroundWorkUpdated { driver, .. }
        | Update::BackgroundWorkLost { driver, .. }
        | Update::CommandOutputDelta { driver, .. }
        | Update::PromptSuggestionUpdated { driver, .. }
        | Update::RuntimeRequestUpdated { driver, .. }
        | Update::ContinuationRequested { driver, .. }
        | Update::PlanUpdated { driver, .. } => driver.clone(),
        Update::TurnTerminal(terminal) => terminal.driver.clone(),
    }
}

/// The events of one update, in the order their ids are handed out.
struct Events<'a> {
    ingest: &'a Ingest,
    input: &'a IngestInput,
    driver: ProviderDriverKind,
    now: DateTimeUtc,
    events: Vec<DomainEvent>,
}

impl Events<'_> {
    /// The shared fields: the input's thread, run and node unless the event names its own.
    fn meta(&self, thread_id: Option<&ThreadId>) -> Result<EventMeta, Error> {
        let thread_id = thread_id.unwrap_or(&self.input.thread_id);
        let id = self.ingest.ids.allocate(IdRequest::Event);
        let id = EventId::new(id.as_str()).map_err(|_| Error::EventSinkWrite {
            event_count: 1,
            command_id: self.input.command_id.clone(),
            cause: format!("invalid event id {id:?}"),
        })?;
        let mut meta = EventMeta::new(id, thread_id.clone(), self.now);
        meta.run_id.clone_from(&self.input.run_id);
        meta.node_id.clone_from(&self.input.node_id);
        meta.driver = Some(self.driver.clone());
        meta.provider_instance_id = Some(self.input.provider_instance_id.clone());
        meta.raw_event_id.clone_from(&self.input.raw_event_id);
        Ok(meta)
    }

    fn push(
        &mut self,
        thread_id: Option<&ThreadId>,
        run_id: Option<&RunId>,
        node_id: Option<&NodeId>,
        body: EventBody,
    ) -> Result<(), Error> {
        let mut meta = self.meta(thread_id)?;
        if let Some(run_id) = run_id {
            meta.run_id = Some(run_id.clone());
        }
        if let Some(node_id) = node_id {
            meta.node_id = Some(node_id.clone());
        }
        self.events.push(meta.event(body));
        Ok(())
    }

    fn thread(
        &mut self,
        kind: OrchestrationV2DomainEventThreadArchivedType,
        thread: OrchestrationV2AppThread,
    ) -> Result<(), Error> {
        let id = thread.id.clone();
        self.push(
            Some(&id),
            None,
            None,
            EventBody::Thread(kind, Box::new(thread)),
        )
    }

    fn turn_item(
        &mut self,
        thread_id: Option<&ThreadId>,
        item: OrchestrationV2TurnItem,
    ) -> Result<(), Error> {
        let (_, run_id, node_id) = bridge::item_scope(&item);
        let (run_id, node_id) = (run_id.cloned(), node_id.cloned());
        self.push(
            thread_id,
            run_id.as_ref(),
            node_id.as_ref(),
            EventBody::TurnItemUpdated(Box::new(item)),
        )
    }

    fn write_alone(&mut self, tx: &mut Tx<'_>) -> Result<Vec<StoredEvent>, Error> {
        let events = std::mem::take(&mut self.events);
        Ok(tx
            .write(Write {
                events,
                ..Write::default()
            })?
            .unwrap_or_default())
    }

    fn normalize(&mut self, tx: &Tx<'_>) -> Result<(), Error> {
        let input = self.input;
        let conn = tx.conn();
        match &input.update {
            Update::AppThreadCreated {
                app_thread,
                create_only,
                ..
            } => match reads::thread(conn, &app_thread.id)? {
                None => self.push(
                    Some(&app_thread.id),
                    None,
                    None,
                    EventBody::ThreadCreated(app_thread.clone()),
                ),
                Some(existing)
                    if *create_only == Some(true)
                        || (existing.title == app_thread.title
                            && same_selection(
                                &existing.model_selection,
                                &app_thread.model_selection,
                            )) =>
                {
                    Ok(())
                }
                Some(mut existing) => {
                    existing.title.clone_from(&app_thread.title);
                    existing
                        .model_selection
                        .clone_from(&app_thread.model_selection);
                    existing.updated_at = self.now;
                    self.thread(
                        OrchestrationV2DomainEventThreadArchivedType::ThreadMetadataUpdated,
                        existing,
                    )
                }
            },
            Update::ThreadModelSelectionUpdated {
                thread_id,
                instance_id,
                model_change,
                changes,
                ..
            } => {
                let Some(mut thread) = reads::thread(conn, thread_id)? else {
                    return Ok(());
                };
                let selection = &mut thread.model_selection;
                if &selection.instance_id != instance_id {
                    return Ok(());
                }
                let mut changed = false;
                if let Some(change) = model_change {
                    if change.from == selection.model && change.to != selection.model {
                        selection.model.clone_from(&change.to);
                        changed = true;
                    }
                }
                for option in selection
                    .options
                    .iter_mut()
                    .flat_map(|options| &mut options.0)
                {
                    let change = changes.iter().find(|change| {
                        change.id == option.id
                            && matches!(&option.value, ProviderOptionSelectionValue::Text(value)
                                if *value == change.from)
                    });
                    if let Some(change) = change {
                        option.value = ProviderOptionSelectionValue::Text(change.to.clone());
                        changed = true;
                    }
                }
                if !changed {
                    return Ok(());
                }
                thread.updated_at = self.now;
                self.thread(
                    OrchestrationV2DomainEventThreadArchivedType::ThreadModelSelectionUpdated,
                    thread,
                )
            }
            Update::ProviderSessionUpdated {
                provider_session, ..
            } => self.push(
                None,
                None,
                None,
                EventBody::ProviderSession(
                    OrchestrationV2DomainEventProviderSessionAttachedType::ProviderSessionUpdated,
                    provider_session.clone(),
                ),
            ),
            Update::ProviderThreadUpdated {
                provider_thread,
                retained_native_turn_ids,
                ..
            } => {
                let thread_id = provider_thread
                    .app_thread_id
                    .as_ref()
                    .unwrap_or(&input.thread_id);
                self.push(
                    Some(thread_id),
                    None,
                    None,
                    EventBody::ProviderThreadUpdated(provider_thread.clone()),
                )?;
                match retained_native_turn_ids {
                    Some(retained) => {
                        self.roll_back_rewound(tx, thread_id, &provider_thread.id, retained)
                    }
                    None => Ok(()),
                }
            }
            Update::ProviderTurnUpdated {
                thread_id,
                provider_turn,
                retained_runtime_request_ids,
                ..
            } => {
                let ended = is_ended(&provider_turn.status);
                if ended && self.repeats_ended_root_turn(tx, provider_turn)? {
                    return Ok(());
                }
                if ended {
                    self.dismiss_native_requests(
                        tx,
                        &provider_turn.id,
                        thread_id.as_ref().unwrap_or(&input.thread_id),
                        retained_runtime_request_ids.as_deref(),
                    )?;
                }
                self.push(
                    thread_id.as_ref(),
                    None,
                    Some(&provider_turn.node_id),
                    EventBody::ProviderTurnUpdated(provider_turn.clone()),
                )
            }
            Update::NodeUpdated { node, .. } => {
                // Adapters send an unchanged node again with each text delta. Compare with the
                // stored node, not the last one sent, because the server also writes nodes.
                if reads::node(conn, &node.id)?.as_ref() == Some(node.as_ref()) {
                    // Today the event has its id before the store drops it as unchanged.
                    self.meta(Some(&node.thread_id))?;
                    return Ok(());
                }
                self.push(
                    Some(&node.thread_id),
                    node.run_id.as_ref(),
                    Some(&node.id),
                    EventBody::NodeUpdated(node.clone()),
                )
            }
            Update::SubagentUpdated { subagent, .. } => self.push(
                Some(&subagent.thread_id),
                subagent.run_id.as_ref(),
                Some(&subagent.id),
                EventBody::SubagentUpdated(subagent.clone()),
            ),
            Update::MessageUpdated { message, .. } => self.push(
                Some(&message.thread_id),
                message.run_id.as_ref(),
                message.node_id.as_ref(),
                EventBody::MessageUpdated(message.clone()),
            ),
            Update::TurnItemUpdated { turn_item, .. } => {
                let mut item = turn_item.as_ref().clone();
                trim::trim_for_storage(&mut item);
                let thread_id = bridge::item_scope(&item).0.clone();
                self.turn_item(Some(&thread_id), item)
            }
            Update::RuntimeRequestUpdated {
                thread_id,
                runtime_request,
                ..
            } => self.push(
                thread_id.as_ref(),
                None,
                Some(&runtime_request.node_id),
                EventBody::RuntimeRequestUpdated(runtime_request.clone()),
            ),
            Update::PlanUpdated { plan, .. } => {
                let mut plan = plan.as_ref().clone();
                let (thread_id, run_id, node_id) = match &mut plan {
                    OrchestrationV2PlanArtifact::TodoList(list) => {
                        let previous = match reads::plan(conn, &list.id)? {
                            Some(OrchestrationV2PlanArtifact::TodoList(previous)) => Some(previous),
                            _ => None,
                        };
                        step_durations(list, previous.as_ref(), self.now);
                        if let Some(run_id) = &input.run_id {
                            list.reported_by_run_id = Some(run_id.clone());
                        }
                        (
                            list.thread_id.clone(),
                            list.run_id.clone(),
                            list.node_id.clone(),
                        )
                    }
                    OrchestrationV2PlanArtifact::ProposedPlan(plan) => (
                        plan.thread_id.clone(),
                        plan.run_id.clone(),
                        plan.node_id.clone(),
                    ),
                };
                self.push(
                    Some(&thread_id),
                    run_id.as_ref(),
                    Some(&node_id),
                    EventBody::PlanUpdated(Box::new(plan)),
                )
            }
            Update::SteerUpdated {
                thread_id,
                run_id,
                message_id,
                status,
                ..
            } => self.steer(
                tx,
                thread_id,
                run_id,
                &ids::user_turn_item(message_id),
                *status,
            ),
            Update::TurnTerminal(terminal) => self.turn_terminal(tx, terminal),
            // The session manager handles these before ingestion.
            Update::BackgroundWorkUpdated { .. }
            | Update::BackgroundWorkLost { .. }
            | Update::CommandOutputDelta { .. }
            | Update::PromptSuggestionUpdated { .. }
            | Update::ContinuationRequested { .. } => Ok(()),
        }
    }

    fn steer(
        &mut self,
        tx: &Tx<'_>,
        thread_id: &ThreadId,
        run_id: &RunId,
        item_id: &TurnItemId,
        status: SteerStatus,
    ) -> Result<(), Error> {
        let Some(mut item) = reads::turn_item(tx.conn(), item_id)? else {
            return Ok(());
        };
        let status = match status {
            SteerStatus::Pending => OrchestrationV2TurnItemStatus::Pending,
            SteerStatus::Completed => OrchestrationV2TurnItemStatus::Completed,
            SteerStatus::Cancelled => OrchestrationV2TurnItemStatus::Cancelled,
        };
        let completed_at = (status != OrchestrationV2TurnItemStatus::Pending).then_some(self.now);
        let steerable = |current: &OrchestrationV2TurnItemStatus| {
            *current != status
                && matches!(
                    current,
                    OrchestrationV2TurnItemStatus::Pending
                        | OrchestrationV2TurnItemStatus::Completed
                )
        };
        match &mut item {
            OrchestrationV2TurnItem::UserMessage(message)
                if message.thread_id == *thread_id
                    && message.run_id.as_ref() == Some(run_id)
                    && steerable(&message.status) =>
            {
                message.status = status;
                message.completed_at = completed_at;
                message.updated_at = self.now;
            }
            // A steered delegated completion or notification is shown as a notification item.
            OrchestrationV2TurnItem::Notification(notice)
                if notice.thread_id == *thread_id
                    && notice.run_id.as_ref() == Some(run_id)
                    && steerable(&notice.status) =>
            {
                // A launch notice the provider dropped unread stays pending, to be queued again.
                let launch = matches!(&notice.source, OrchestrationV2NotificationSource::System(
                    source) if source.launched_thread_id.is_some());
                if launch && status == OrchestrationV2TurnItemStatus::Cancelled {
                    return Ok(());
                }
                notice.status = status;
                notice.completed_at = completed_at;
                notice.updated_at = self.now;
            }
            _ => return Ok(()),
        }
        self.turn_item(Some(thread_id), item)
    }

    fn turn_terminal(&mut self, tx: &Tx<'_>, terminal: &TurnTerminal) -> Result<(), Error> {
        let input = self.input;
        self.dismiss_native_requests(
            tx,
            &terminal.provider_turn_id,
            &input.thread_id,
            terminal.retained_runtime_request_ids.as_deref(),
        )?;
        self.end_root_turn(tx, terminal)?;
        if terminal.status != TerminalStatus::Failed {
            return Ok(());
        }
        let Some(item) = failure_item(
            &self.driver,
            terminal,
            &input.thread_id,
            input.run_id.as_ref(),
            input.node_id.as_ref(),
            self.now,
        ) else {
            return Ok(());
        };
        self.turn_item(None, item)
    }

    /// The provider will not answer the questions of an ended turn any more, except those it
    /// names as still waiting.
    fn dismiss_native_requests(
        &mut self,
        tx: &Tx<'_>,
        provider_turn_id: &ProviderTurnId,
        thread_id: &ThreadId,
        retained: Option<&[RuntimeRequestId]>,
    ) -> Result<(), Error> {
        use OrchestrationV2PendingRuntimeRequestSummaryKind as Kind;
        let conn = tx.conn();
        let mut requests = Vec::new();
        let mut nodes = Vec::new();
        for request in reads::pending_runtime_requests(conn, thread_id)? {
            if request.provider_turn_id.as_ref() != Some(provider_turn_id)
                || request.status != OrchestrationV2RuntimeRequestStatus::Pending
                || matches!(request.kind, Kind::DynamicToolCall | Kind::AuthRefresh)
            {
                continue;
            }
            let node = reads::node(conn, &request.node_id)?;
            // A nested approval points to the top-level child even if that child has finished.
            // Only the provider knows whether the descendant is still waiting.
            if let Some(node) = &node {
                if node.kind == OrchestrationV2ExecutionNodeKind::ApprovalRequest {
                    if let Some(parent) = &node.parent_node_id {
                        if reads::subagent(conn, parent)?
                            .is_some_and(|child| child.thread_id == *thread_id)
                        {
                            continue;
                        }
                    }
                }
            }
            if matches!(
                request.response_capability,
                OrchestrationV2RuntimeRequestResponseCapability::Message(_)
            ) || retained.is_some_and(|ids| ids.contains(&request.id))
            {
                continue;
            }
            if let Some(node) = node.filter(|node| {
                matches!(
                    node.kind,
                    OrchestrationV2ExecutionNodeKind::ApprovalRequest
                        | OrchestrationV2ExecutionNodeKind::UserInputRequest
                )
            }) {
                nodes.push(node);
            }
            requests.push(request);
        }
        if requests.is_empty() {
            return Ok(());
        }
        let ids: HashSet<RuntimeRequestId> = requests.iter().map(|r| r.id.clone()).collect();
        let now = self.now;
        for mut request in requests {
            request.status = OrchestrationV2RuntimeRequestStatus::Cancelled;
            request.resolved_at = Some(now);
            let node_id = request.node_id.clone();
            self.push(
                Some(thread_id),
                None,
                Some(&node_id),
                EventBody::RuntimeRequestUpdated(Box::new(request)),
            )?;
        }
        for mut node in nodes {
            node.status = OrchestrationV2ExecutionNodeStatus::Cancelled;
            node.completed_at = Some(now);
            let (run_id, node_id) = (node.run_id.clone(), node.id.clone());
            self.push(
                Some(thread_id),
                run_id.as_ref(),
                Some(&node_id),
                EventBody::NodeUpdated(Box::new(node)),
            )?;
        }
        for mut item in reads::open_turn_items(conn, thread_id)? {
            match &mut item {
                OrchestrationV2TurnItem::UserInputRequest(request)
                    if request.provider_turn_id.as_ref() == Some(provider_turn_id)
                        && ids.contains(&request.request_id) =>
                {
                    request.status = OrchestrationV2TurnItemStatus::Cancelled;
                    request.completed_at = Some(now);
                    request.updated_at = now;
                }
                OrchestrationV2TurnItem::ApprovalRequest(request)
                    if request.provider_turn_id.as_ref() == Some(provider_turn_id)
                        && ids.contains(&request.request_id) =>
                {
                    request.status = OrchestrationV2TurnItemStatus::Cancelled;
                    request.completed_at = Some(now);
                    request.updated_at = now;
                }
                _ => continue,
            }
            self.turn_item(Some(thread_id), item)?;
        }
        Ok(())
    }

    /// The root turn's `turn.terminal` ends its stored provider turn; adapters need not repeat it.
    fn end_root_turn(&mut self, tx: &Tx<'_>, terminal: &TurnTerminal) -> Result<(), Error> {
        let Some(mut stored) = reads::provider_turn(tx.conn(), &terminal.provider_turn_id)? else {
            return Ok(());
        };
        let status = match terminal.status {
            TerminalStatus::Completed => OrchestrationV2ProviderTurnStatus::Completed,
            TerminalStatus::Interrupted => OrchestrationV2ProviderTurnStatus::Interrupted,
            TerminalStatus::Cancelled => OrchestrationV2ProviderTurnStatus::Cancelled,
            TerminalStatus::Failed => OrchestrationV2ProviderTurnStatus::Failed,
        };
        let dropped = terminal.prompt_dropped == Some(true) || stored.prompt_dropped.is_some();
        if stored.status == status
            && stored.completed_at.is_some()
            && dropped == stored.prompt_dropped.is_some()
        {
            return Ok(());
        }
        stored.status = status;
        stored.completed_at = stored.completed_at.or(Some(self.now));
        if dropped {
            stored.prompt_dropped = Some(Default::default());
        }
        let node_id = stored.node_id.clone();
        self.push(
            None,
            None,
            Some(&node_id),
            EventBody::ProviderTurnUpdated(Box::new(stored)),
        )
    }

    /// A root turn's final `provider_turn.updated` that repeats what its `turn.terminal` already
    /// stored. Only `completedAt` may differ, because it was stamped here.
    fn repeats_ended_root_turn(
        &self,
        tx: &Tx<'_>,
        incoming: &OrchestrationV2ProviderTurn,
    ) -> Result<bool, Error> {
        // Child turns have no turn.terminal; their provider_turn.updated is their only end.
        if incoming.run_attempt_id.is_none() {
            return Ok(false);
        }
        let Some(stored) = reads::provider_turn(tx.conn(), &incoming.id)? else {
            return Ok(false);
        };
        let mut incoming = incoming.clone();
        incoming.completed_at = stored.completed_at;
        // The stored row keeps its usage when an update leaves it out.
        if incoming.token_usage.is_none() {
            incoming.token_usage.clone_from(&stored.token_usage);
        }
        Ok(stored == incoming)
    }

    /// Retires the runs a rewound native conversation no longer holds, as a rollback does; the
    /// reporting run stays.
    fn roll_back_rewound(
        &mut self,
        tx: &Tx<'_>,
        thread_id: &ThreadId,
        provider_thread_id: &ProviderThreadId,
        retained: &[String],
    ) -> Result<(), Error> {
        let conn = tx.conn();
        let attempts: HashMap<_, _> = reads::run_attempts(conn, thread_id)?
            .into_iter()
            .map(|attempt| (attempt.id.clone(), attempt))
            .collect();
        let turns = reads::provider_turns(conn, thread_id)?;
        let native_turn_id = |run: &OrchestrationV2Run| {
            let attempt = attempts.get(run.active_attempt_id.as_ref()?)?;
            let turn = turns.iter().find(|turn| {
                Some(&turn.id) == attempt.provider_turn_id.as_ref()
                    || turn.run_attempt_id.as_ref() == Some(&attempt.id)
            })?;
            let native = turn.native_turn_ref.as_ref()?;
            (native.strength == OrchestrationV2NativeRefStrength::Strong)
                .then(|| native.native_id.clone())
                .flatten()
        };
        let retained: HashSet<&str> = retained.iter().map(String::as_str).collect();
        let settled: Vec<(OrchestrationV2Run, Option<String>)> = reads::runs(conn, thread_id)?
            .into_iter()
            .filter(|run| {
                run.provider_thread_id.as_ref() == Some(provider_thread_id)
                    && Some(&run.id) != self.input.run_id.as_ref()
                    && matches!(
                        run.status,
                        OrchestrationV2RunStatus::Completed
                            | OrchestrationV2RunStatus::Interrupted
                            | OrchestrationV2RunStatus::Failed
                    )
            })
            .map(|run| {
                let native = native_turn_id(&run);
                (run, native)
            })
            .collect();
        let last_retained = settled
            .iter()
            .filter(|(_, native)| native.as_deref().is_some_and(|id| retained.contains(id)))
            .map(|(run, _)| run.ordinal)
            .max()
            .unwrap_or(0);
        let gone: Vec<OrchestrationV2Run> = settled
            .into_iter()
            .filter(|(run, native)| match native {
                None => run.ordinal > last_retained,
                Some(native) => !retained.contains(native.as_str()),
            })
            .map(|(run, _)| run)
            .collect();
        if gone.is_empty() {
            return Ok(());
        }
        let run_ids: HashSet<&RunId> = gone.iter().map(|run| &run.id).collect();
        for mut checkpoint in reads::checkpoints(conn, thread_id)? {
            let Some(run_id) = checkpoint.run_id.clone() else {
                continue;
            };
            if checkpoint.status != OrchestrationV2CheckpointStatus::Ready
                || !run_ids.contains(&run_id)
            {
                continue;
            }
            checkpoint.status = OrchestrationV2CheckpointStatus::Stale;
            let mut meta = self.meta(Some(thread_id))?;
            meta.run_id = Some(run_id);
            meta.node_id = Some(checkpoint.node_id.clone());
            meta.driver = None;
            meta.raw_event_id = None;
            self.events
                .push(meta.event(EventBody::CheckpointCaptured(Box::new(checkpoint))));
        }
        let now = self.now;
        for mut run in gone {
            let root = match &run.root_node_id {
                Some(id) => reads::node(conn, id)?,
                None => None,
            };
            let instance = run.provider_instance_id.clone();
            let run_id = run.id.clone();
            run.status = OrchestrationV2RunStatus::RolledBack;
            run.completed_at = Some(now);
            let mut meta = self.meta(Some(thread_id))?;
            meta.run_id = Some(run_id.clone());
            meta.node_id = root.as_ref().map(|node| node.id.clone());
            meta.driver = None;
            meta.raw_event_id = None;
            meta.provider_instance_id = Some(instance.clone());
            self.events
                .push(meta.event(EventBody::RunUpdated(Box::new(run))));
            let Some(mut root) = root else {
                continue;
            };
            root.status = OrchestrationV2ExecutionNodeStatus::RolledBack;
            root.completed_at = Some(now);
            let mut meta = self.meta(Some(thread_id))?;
            meta.run_id = Some(run_id);
            meta.node_id = Some(root.id.clone());
            meta.driver = None;
            meta.raw_event_id = None;
            meta.provider_instance_id = Some(instance);
            self.events
                .push(meta.event(EventBody::NodeUpdated(Box::new(root))));
        }
        Ok(())
    }

    /// Providers may name a native subagent's model late.
    fn sync_child_model(
        &mut self,
        tx: &mut Tx<'_>,
        subagent: &OrchestrationV2Subagent,
    ) -> Result<Vec<StoredEvent>, Error> {
        if subagent.origin != OrchestrationV2SubagentOrigin::ProviderNative
            || (subagent.model.is_none() && subagent.model_selection.is_none())
        {
            return Ok(Vec::new());
        }
        let Some(mut thread) = child_thread(tx, subagent)? else {
            return Ok(Vec::new());
        };
        let reported = match (&subagent.model_selection, &subagent.model) {
            (Some(selection), _) => selection.clone(),
            (None, Some(model)) if *model != thread.model_selection.model => ModelSelection {
                instance_id: thread.model_selection.instance_id.clone(),
                model: model.clone(),
                options: None,
            },
            _ => return Ok(Vec::new()),
        };
        if same_selection(&thread.model_selection, &reported) {
            return Ok(Vec::new());
        }
        thread.model_selection = reported;
        thread.updated_at = self.now;
        self.thread(
            OrchestrationV2DomainEventThreadArchivedType::ThreadModelSelectionUpdated,
            thread,
        )?;
        self.write_alone(tx)
    }

    /// No run starts in a native child, so resuming its task is what takes it out of "settled".
    fn unsettle_resumed_child(
        &mut self,
        tx: &mut Tx<'_>,
        subagent: &OrchestrationV2Subagent,
    ) -> Result<Vec<StoredEvent>, Error> {
        let active = matches!(
            subagent.status,
            OrchestrationV2TurnItemStatus::Pending
                | OrchestrationV2TurnItemStatus::Running
                | OrchestrationV2TurnItemStatus::Waiting
        );
        let Some(started_at) = subagent.started_at else {
            return Ok(Vec::new());
        };
        if subagent.origin != OrchestrationV2SubagentOrigin::ProviderNative || !active {
            return Ok(Vec::new());
        }
        let Some(mut thread) = child_thread(tx, subagent)? else {
            return Ok(Vec::new());
        };
        // Settled after the work started means the user settled it mid-task; keep that.
        if thread.settled_override != Some(OrchestrationV2AppThreadSettledOverride::Settled)
            || !thread.settled_at.is_some_and(|at| at <= started_at)
        {
            return Ok(Vec::new());
        }
        thread.settled_override = None;
        thread.settled_at = None;
        thread.unsettled_at = Some(Some(self.now));
        thread.updated_at = self.now;
        self.thread(
            OrchestrationV2DomainEventThreadArchivedType::ThreadUnsettled,
            thread,
        )?;
        self.write_alone(tx)
    }
}

fn child_thread(
    tx: &Tx<'_>,
    subagent: &OrchestrationV2Subagent,
) -> Result<Option<OrchestrationV2AppThread>, Error> {
    match &subagent.child_thread_id {
        Some(id) => reads::thread(tx.conn(), id),
        None => Ok(None),
    }
}

fn is_ended(status: &OrchestrationV2ProviderTurnStatus) -> bool {
    !matches!(
        status,
        OrchestrationV2ProviderTurnStatus::Pending | OrchestrationV2ProviderTurnStatus::Running
    )
}

/// `modelSelectionsEqual`: the same options in any order, the first of a repeated id counting.
fn same_selection(left: &ModelSelection, right: &ModelSelection) -> bool {
    let options = |selection: &ModelSelection| {
        let mut options: Vec<_> = selection
            .options
            .iter()
            .flat_map(|options| options.0.iter().cloned())
            .collect();
        options.sort_by(|a, b| a.id.cmp(&b.id));
        options
    };
    left.instance_id == right.instance_id
        && left.model == right.model
        && options(left) == options(right)
}

/// Times the steps of a task list: a completed step lasted since its anchor.
fn step_durations(
    list: &mut OrchestrationV2PlanArtifactTodoList,
    previous: Option<&OrchestrationV2PlanArtifactTodoList>,
    now: DateTimeUtc,
) {
    let now_text = serde_json::to_value(now)
        .ok()
        .and_then(|value| value.as_str().map(str::to_owned));
    // Step ids can be positions, so changed text must not inherit another step's timing.
    let prior = |step: &OrchestrationV2PlanStep| {
        previous?
            .steps
            .iter()
            .rfind(|prior| prior.id == step.id)
            .filter(|prior| prior.text == step.text)
    };
    let has_new_completion = list.steps.iter().any(|step| {
        step.status == OrchestrationV2PlanStepStatus::Completed
            && prior(step)
                .is_none_or(|prior| prior.status != OrchestrationV2PlanStepStatus::Completed)
    });
    let mut fallback_consumed = false;
    for step in &mut list.steps {
        let prior = prior(step);
        step.duration_anchor_at = None;
        step.duration_ms = None;
        match step.status {
            OrchestrationV2PlanStepStatus::Completed => {
                if let Some(done) =
                    prior.filter(|prior| prior.status == OrchestrationV2PlanStepStatus::Completed)
                {
                    step.duration_ms = done.duration_ms;
                    continue;
                }
                let running = prior
                    .is_some_and(|prior| prior.status == OrchestrationV2PlanStepStatus::Running);
                let anchor = if running || !fallback_consumed {
                    prior.and_then(|prior| prior.duration_anchor_at.as_deref())
                } else {
                    now_text.as_deref()
                };
                fallback_consumed = true;
                let duration = match anchor {
                    None => 0,
                    Some(anchor) => DateTimeUtc::parse(anchor).map_or(0, |anchor| {
                        now.epoch_millis().saturating_sub(anchor.epoch_millis())
                    }),
                };
                step.duration_ms = u64::try_from(duration).ok().filter(|ms| *ms > 0);
            }
            OrchestrationV2PlanStepStatus::Running => {
                step.duration_anchor_at = prior
                    .filter(|prior| prior.status == OrchestrationV2PlanStepStatus::Running)
                    .and_then(|prior| prior.duration_anchor_at.clone())
                    .or_else(|| now_text.clone());
            }
            OrchestrationV2PlanStepStatus::Pending => {
                step.duration_anchor_at = prior
                    .filter(|prior| {
                        !has_new_completion
                            && prior.status == OrchestrationV2PlanStepStatus::Pending
                    })
                    .and_then(|prior| prior.duration_anchor_at.clone())
                    .or_else(|| now_text.clone());
            }
        }
    }
}

/// The one failure row of a failed turn (`makeProviderFailureTurnItem`).
pub(super) fn failure_item(
    driver: &ProviderDriverKind,
    terminal: &TurnTerminal,
    thread_id: &ThreadId,
    run_id: Option<&RunId>,
    node_id: Option<&NodeId>,
    now: DateTimeUtc,
) -> Option<OrchestrationV2TurnItem> {
    let failure = terminal.failure.as_deref()?;
    let title = if failure.class == OrchestrationV2ProviderFailureClass::UsageLimit {
        "Usage limit reached"
    } else {
        "Provider error"
    };
    let base = ItemBase {
        id: terminal
            .failure_item_id
            .clone()
            .unwrap_or_else(|| bridge::failure_item_id(driver, &terminal.provider_turn_id)),
        thread_id: thread_id.clone(),
        run_id: run_id.cloned(),
        node_id: node_id.cloned(),
        provider_thread_id: Some(terminal.provider_thread_id.clone()),
        provider_turn_id: Some(terminal.provider_turn_id.clone()),
        native_item_ref: None,
        parent_item_id: None,
        ordinal: terminal.failure_item_ordinal.unwrap_or_default(),
        status: OrchestrationV2TurnItemStatus::Failed,
        title: Some(title.to_owned()),
        started_at: Some(terminal.retry_started_at.unwrap_or(now)),
        completed_at: Some(now),
        updated_at: now,
        tool_non_execution_kind: None,
        tool_surface: None,
        tool_icon: None,
        tool_source: None,
    };
    Some(turn_item!(base, Error(OrchestrationV2TurnItemError) {
        failure: failure.clone(),
        retry: terminal.retry.as_deref().cloned(),
    }))
}
