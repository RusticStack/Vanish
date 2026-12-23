//! The plan under construction. Package C.
// Signatures from package 0. Package C implements them and removes this line.
#![allow(unused_variables, dead_code)]

use vanish_contracts::ThreadId;

use super::Decision;
use crate::model::{
    DomainEvent, EffectCancellation, Error, EventBody, EventMeta, PendingEffect, Plan,
};

pub struct PlanBuilder<'a> {
    decision: &'a Decision<'a>,
    plan: Plan,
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
        todo!("package C")
    }

    pub fn push(&mut self, meta: EventMeta, body: EventBody) {
        self.plan.events.push(meta.event(body));
    }

    pub fn push_effect(&mut self, effect: PendingEffect) {
        self.plan.effects.push(effect);
    }

    /// Adds to what the commit cancels.
    pub fn cancel_effects(&mut self, cancellation: EffectCancellation) {
        todo!("package C")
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
}
