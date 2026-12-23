//! What follows from committed events: the reactors at the end of `Orchestrator.ts`, run
//! finalization, provider continuation, settlement, limit recovery, pull request and title
//! workers. Every reaction must be re-derivable from rows after a restart. Package D.
// Signatures from package 0. Package D implements them and removes this line.
#![allow(unused_variables, dead_code)]

use std::collections::BTreeSet;
use std::sync::Arc;

use vanish_contracts::{DateTimeUtc, ServerSettings, ThreadId};
use vanish_db::rusqlite::Connection;

use crate::Env;
use crate::dispatch::Dispatcher;
use crate::model::Error;
use crate::sessions::Sessions;

pub struct Reactors {
    env: Env,
    sessions: Arc<Sessions>,
    dispatcher: Arc<Dispatcher>,
}

impl Reactors {
    #[must_use]
    pub fn new(env: Env, sessions: Arc<Sessions>, dispatcher: Arc<Dispatcher>) -> Self {
        Self {
            env,
            sessions,
            dispatcher,
        }
    }

    /// Reacts to publications until the future is dropped.
    pub async fn run(&self) -> Result<(), Error> {
        todo!("package D")
    }

    /// Delivers finished delegated tasks to their parent (`offerDelegatedCompletionDeliveries`).
    pub async fn offer_delegated_completions(
        &self,
        parent_thread_id: &ThreadId,
    ) -> Result<(), Error> {
        todo!("package D")
    }
}

/// The threads of `thread_ids` with a run that waits for a usage limit to reset and will go on
/// by itself (`heldForLimitRecovery` in `storageCleanup.ts`). Fills
/// [`crate::model::Facts::held_for_limit_reset`] and the cleanup host's snapshot.
pub fn held_for_limit_reset(
    conn: &Connection,
    thread_ids: &[ThreadId],
    settings: &ServerSettings,
    now: DateTimeUtc,
) -> Result<BTreeSet<ThreadId>, Error> {
    todo!("package D")
}
