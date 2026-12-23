//! The outbox's writes (`EffectOutbox.ts`). Its reads are in [`super::reads`]. Package A.
// Signatures from package 0. Package A implements them and removes this line.
#![allow(unused_variables, dead_code)]

use vanish_contracts::DateTimeUtc;

use super::Tx;
use crate::model::{ClaimOptions, Effect, EffectCancellation, Error, PendingEffect};
use vanish_contracts::ThreadId;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Reconciled {
    pub requeued: usize,
    pub cancelled: usize,
}

impl Tx<'_> {
    /// Inserts pending rows; an id that exists is left alone.
    pub fn enqueue(&mut self, effects: &[PendingEffect], now: DateTimeUtc) -> Result<(), Error> {
        todo!("package A")
    }

    /// Marks the oldest claimable effect running and returns it. A row whose request this
    /// build cannot read is failed with `This server build cannot decode the <type> effect.`
    pub fn claim_next(
        &mut self,
        options: &ClaimOptions,
        now: DateTimeUtc,
    ) -> Result<Option<Effect>, Error> {
        todo!("package A")
    }

    /// False when the effect is not running.
    pub fn succeed(&mut self, effect_id: &str, now: DateTimeUtc) -> Result<bool, Error> {
        todo!("package A")
    }

    /// Back to pending, available at `available_at`. False when the effect is not running.
    pub fn retry(
        &mut self,
        effect_id: &str,
        error: &str,
        available_at: DateTimeUtc,
        now: DateTimeUtc,
    ) -> Result<bool, Error> {
        todo!("package A")
    }

    /// False when the effect is not running.
    pub fn fail(&mut self, effect_id: &str, error: &str, now: DateTimeUtc) -> Result<bool, Error> {
        todo!("package A")
    }

    /// Returns the ids cancelled.
    pub fn cancel_unsettled(
        &mut self,
        thread_id: &ThreadId,
        cancellation: &EffectCancellation,
        now: DateTimeUtc,
    ) -> Result<Vec<String>, Error> {
        todo!("package A")
    }

    /// `setResendWaiting`.
    pub fn set_resend_waiting(
        &mut self,
        effect_id: &str,
        waiting: bool,
        now: DateTimeUtc,
    ) -> Result<(), Error> {
        todo!("package A")
    }

    /// At start: running replay-safe effects run again, process-bound ones are cancelled.
    pub fn reconcile_after_process_loss(&mut self, now: DateTimeUtc) -> Result<Reconciled, Error> {
        todo!("package A")
    }

    /// Deletes settled rows older than a week, 500 at most. Returns how many.
    pub fn prune_settled(&mut self, now: DateTimeUtc) -> Result<usize, Error> {
        todo!("package A")
    }
}
