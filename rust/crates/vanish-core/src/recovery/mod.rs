//! What stored state needs at start and at stop (`ProviderRuntimeRecoveryService.ts`,
//! `RestartContinuation.ts`, `DelegateLaunches.ts`). Package D.
// Signatures from package 0. Package D implements them and removes this line.
#![allow(unused_variables, dead_code)]

pub(crate) mod notes;
pub(crate) mod turn_notes;

pub(crate) use turn_notes::{TurnNotes, turn_context_notes};

use crate::Env;
use crate::dispatch::Dispatcher;
use crate::model::Error;
use crate::sessions::Sessions;

/// Reconciles the outbox and every thread with unfinished work. Effects do not start before it
/// returns.
pub async fn at_start(env: &Env, dispatcher: &Dispatcher) -> Result<(), Error> {
    todo!("package D")
}

/// Writes the continuations of running turns before their sessions stop.
pub async fn prepare_for_shutdown(env: &Env, sessions: &Sessions) -> Result<(), Error> {
    todo!("package D")
}
