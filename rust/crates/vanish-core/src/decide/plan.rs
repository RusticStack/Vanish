//! The plan under construction: events in the order their ids are handed out, the effects and
//! what to cancel. Later steps of one decision read the stored state with the planned events
//! applied (`getProjectionWithPendingEvents`). Package C.

use std::rc::Rc;

use vanish_contracts::{
    EventId, MessageId, NodeId, OrchestrationV2AppThread, OrchestrationV2ContextTransfer,
    OrchestrationV2ConversationMessage, OrchestrationV2ExecutionNode,
    OrchestrationV2ProviderThread, OrchestrationV2Run, OrchestrationV2RunAttempt,
    OrchestrationV2RuntimeRequest, OrchestrationV2Subagent, OrchestrationV2TurnItem,
    ProviderDriverKind, ProviderInstanceId, RunId, ThreadId,
};

use super::Decision;
use super::items::TurnItemExt;
use crate::model::{
    DomainEvent, EffectCancellation, EffectRequest, Error, EventBody, EventExt, EventMeta,
    IdRequest, PendingEffect, Plan,
};
use crate::store::apply::touch_thread;

pub struct PlanBuilder<'a> {
    decision: &'a Decision<'a>,
    plan: Plan,
}

impl EventMeta {
    #[must_use]
    pub fn run(mut self, run_id: &RunId) -> Self {
        self.run_id = Some(run_id.clone());
        self
    }

    #[must_use]
    pub fn node(mut self, node_id: &NodeId) -> Self {
        self.node_id = Some(node_id.clone());
        self
    }

    #[must_use]
    pub fn instance(mut self, instance: &ProviderInstanceId) -> Self {
        self.provider_instance_id = Some(instance.clone());
        self
    }

    #[must_use]
    pub fn driver(mut self, driver: &ProviderDriverKind) -> Self {
        self.driver = Some(driver.clone());
        self
    }

    /// The run's id, its root node when it has one, and its provider instance.
    #[must_use]
    pub fn of_run(mut self, run: &OrchestrationV2Run) -> Self {
        self.run_id = Some(run.id.clone());
        self.node_id = run.root_node_id.clone();
        self.provider_instance_id = Some(run.provider_instance_id.clone());
        self
    }
}

/// Stored records with the planned ones put in place of those with the same key, new ones last.
fn overlay<T: Clone>(
    stored: &[T],
    planned: impl Iterator<Item = T>,
    same: impl Fn(&T, &T) -> bool,
) -> Vec<T> {
    let mut records = stored.to_vec();
    for next in planned {
        match records.iter_mut().find(|record| same(record, &next)) {
            Some(record) => *record = next,
            None => records.push(next),
        }
    }
    records
}

macro_rules! planned {
    ($(#[$doc:meta])* $name:ident: $type:ty, $view:ident, $($variant:ident)|+) => {
        $(#[$doc])*
        pub fn $name(&self, thread_id: &ThreadId) -> Result<Vec<$type>, Error> {
            let stored: Rc<[$type]> = self.decision.view.$view(thread_id)?;
            Ok(overlay(
                &stored,
                self.plan.events.iter().filter_map(|event| match event {
                    $(DomainEvent::$variant(event) if event.thread_id == *thread_id => {
                        Some(event.payload.clone())
                    })+
                    _ => None,
                }),
                |a, b| a.id == b.id,
            ))
        }
    };
}

impl<'a> PlanBuilder<'a> {
    #[must_use]
    pub fn new(decision: &'a Decision<'a>) -> Self {
        Self {
            decision,
            plan: Plan::default(),
        }
    }

    #[must_use]
    pub fn decision(&self) -> &'a Decision<'a> {
        self.decision
    }

    /// The shared fields of the next event of `thread_id`: a new id and the decision's time.
    pub fn meta(&mut self, thread_id: &ThreadId) -> Result<EventMeta, Error> {
        let id = self.allocate(IdRequest::Event);
        Ok(EventMeta::new(
            EventId::new(id.as_str()).map_err(|_| invalid_id(thread_id, "event", &id))?,
            thread_id.clone(),
            self.decision.now,
        ))
    }

    /// A new id of any kind, in the order the recordings hand them out.
    #[must_use]
    pub fn allocate(&self, request: IdRequest<'_>) -> String {
        self.decision.ids.allocate(request)
    }

    pub fn push(&mut self, meta: EventMeta, body: EventBody) {
        self.plan.events.push(meta.event(body));
    }

    /// An event with only the shared fields of its thread.
    pub fn emit(&mut self, thread_id: &ThreadId, body: EventBody) -> Result<(), Error> {
        let meta = self.meta(thread_id)?;
        self.push(meta, body);
        Ok(())
    }

    pub fn push_effect(&mut self, effect: PendingEffect) {
        self.plan.effects.push(effect);
    }

    /// Queues an effect of this command for `thread_id`.
    pub fn effect(&mut self, id: String, thread_id: &ThreadId, request: EffectRequest) {
        let command_id = self.decision.context.command_id.clone();
        if let Some(command_id) = command_id {
            self.plan.effects.push(PendingEffect {
                id,
                command_id,
                thread_id: thread_id.clone(),
                request,
                available_at: None,
            });
        }
    }

    /// Adds to what the commit cancels. One commit has one cancellation: the threads and types
    /// of later calls join the first, whose reason stays.
    pub fn cancel_effects(&mut self, cancellation: EffectCancellation) {
        let Some(current) = &mut self.plan.cancel_effects else {
            self.plan.cancel_effects = Some(cancellation);
            return;
        };
        for effect_type in cancellation.effect_types {
            if !current.effect_types.contains(&effect_type) {
                current.effect_types.push(effect_type);
            }
        }
        if let Some(threads) = cancellation.thread_ids {
            let known = current.thread_ids.get_or_insert_with(Vec::new);
            for thread in threads {
                if !known.contains(&thread) {
                    known.push(thread);
                }
            }
        }
    }

    /// The commit replaces only `delegatedCompletion` of this run's stored row.
    pub fn delegated_completion_only(&mut self, run_id: &RunId) {
        self.plan.delegated_completion_only_run_id = Some(run_id.clone());
    }

    /// The events planned so far: later steps of a decision see them.
    #[must_use]
    pub fn events(&self) -> &[DomainEvent] {
        &self.plan.events
    }

    #[must_use]
    pub fn finish(self) -> Plan {
        self.plan
    }

    /// The thread as the planned events leave it.
    pub fn thread(
        &self,
        thread_id: &ThreadId,
    ) -> Result<Option<Rc<OrchestrationV2AppThread>>, Error> {
        let events = &self.plan.events;
        let planned = events
            .iter()
            .enumerate()
            .rev()
            .find_map(|(at, event)| match event {
                DomainEvent::ThreadCreated(event) if event.payload.id == *thread_id => {
                    Some((at + 1, &event.payload))
                }
                DomainEvent::ThreadArchived(event) if event.payload.id == *thread_id => {
                    Some((at + 1, &event.payload))
                }
                _ => None,
            });
        let (from, thread) = match planned {
            Some((from, thread)) => (from, Some(Rc::new(thread.clone()))),
            None => (0, self.decision.view.thread(thread_id)?),
        };
        let Some(mut thread) = thread else {
            return Ok(None);
        };
        for event in events
            .iter()
            .skip(from)
            .filter(|event| event.event_thread_id() == thread_id)
        {
            touch_thread(Rc::make_mut(&mut thread), event);
        }
        Ok(Some(thread))
    }

    planned!(runs: OrchestrationV2Run, runs, RunCreated | RunUpdated);
    planned!(run_attempts: OrchestrationV2RunAttempt, run_attempts, RunAttemptCreated | RunAttemptUpdated);
    planned!(nodes: OrchestrationV2ExecutionNode, nodes, NodeUpdated);
    planned!(subagents: OrchestrationV2Subagent, subagents, SubagentUpdated);
    planned!(provider_threads: OrchestrationV2ProviderThread, provider_threads, ProviderThreadUpdated);
    planned!(runtime_requests: OrchestrationV2RuntimeRequest, runtime_requests, RuntimeRequestUpdated);
    planned!(messages: OrchestrationV2ConversationMessage, messages, MessageUpdated);
    /// [`View::run_window`](super::View::run_window) with the planned runs.
    pub fn run_window(
        &self,
        thread_id: &ThreadId,
        keep: &[&RunId],
    ) -> Result<Vec<OrchestrationV2Run>, Error> {
        let stored = self.decision.view.run_window(thread_id, keep)?;
        Ok(self.with_planned_runs(thread_id, &stored))
    }

    /// [`View::live_runs`](super::View::live_runs) with the planned runs.
    pub fn live_runs(&self, thread_id: &ThreadId) -> Result<Vec<OrchestrationV2Run>, Error> {
        let stored = self.decision.view.live_runs(thread_id)?;
        Ok(self.with_planned_runs(thread_id, &stored))
    }

    fn with_planned_runs(
        &self,
        thread_id: &ThreadId,
        stored: &[OrchestrationV2Run],
    ) -> Vec<OrchestrationV2Run> {
        overlay(
            stored,
            self.plan.events.iter().filter_map(|event| match event {
                DomainEvent::RunCreated(event) if event.thread_id == *thread_id => {
                    Some(event.payload.clone())
                }
                DomainEvent::RunUpdated(event) if event.thread_id == *thread_id => {
                    Some(event.payload.clone())
                }
                _ => None,
            }),
            |a, b| a.id == b.id,
        )
    }

    /// A message as the planned events leave it.
    pub fn message(
        &self,
        message_id: &MessageId,
    ) -> Result<Option<OrchestrationV2ConversationMessage>, Error> {
        let planned = self.plan.events.iter().rev().find_map(|event| match event {
            DomainEvent::MessageUpdated(event) if event.payload.id == *message_id => {
                Some(event.payload.clone())
            }
            _ => None,
        });
        match planned {
            Some(message) => Ok(Some(message)),
            None => self.decision.view.message(message_id),
        }
    }

    /// Where the plan is now, to take back what a step added.
    #[must_use]
    pub fn mark(&self) -> (usize, usize, Option<EffectCancellation>) {
        (
            self.plan.events.len(),
            self.plan.effects.len(),
            self.plan.cancel_effects.clone(),
        )
    }

    pub fn rewind(&mut self, mark: (usize, usize, Option<EffectCancellation>)) {
        self.plan.events.truncate(mark.0);
        self.plan.effects.truncate(mark.1);
        self.plan.cancel_effects = mark.2;
    }

    /// Every turn item of the thread with the planned ones. Loads the whole thread.
    pub fn turn_items(&self, thread_id: &ThreadId) -> Result<Vec<OrchestrationV2TurnItem>, Error> {
        let stored = self.decision.view.turn_items(thread_id)?;
        Ok(overlay(
            &stored,
            self.plan.events.iter().filter_map(|event| match event {
                DomainEvent::TurnItemUpdated(event) if event.thread_id == *thread_id => {
                    Some(event.payload.clone())
                }
                _ => None,
            }),
            |a, b| a.item_id() == b.item_id(),
        ))
    }
    planned!(
        context_transfers: OrchestrationV2ContextTransfer,
        context_transfers,
        ContextTransferCreated | ContextTransferUpdated
    );

    /// The position of the thread's next turn item, past those already planned.
    pub fn next_turn_item_ordinal(&self, thread_id: &ThreadId) -> Result<u64, Error> {
        let stored = self.decision.view.next_turn_item_ordinal(thread_id)?;
        Ok(self
            .plan
            .events
            .iter()
            .filter(|event| event.event_thread_id() == thread_id)
            .fold(stored, |next, event| match event {
                DomainEvent::TurnItemUpdated(event) => next.max(event.payload.item_ordinal() + 1),
                _ => next,
            }))
    }
}

pub(super) fn invalid_id(thread_id: &ThreadId, kind: &str, id: &str) -> Error {
    Error::Projection {
        thread_id: thread_id.clone(),
        cause: Some(format!("the {kind} id {id:?} is not valid")),
    }
}
