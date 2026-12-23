//! The database: one commit writes receipt, events, rows and outbox, and only then is it
//! published. No clock and no decisions here. Package A.
// Signatures from package 0. Package A implements them and removes this line.
#![allow(unused_variables, dead_code)]

pub mod outbox;
pub mod reads;

use std::sync::Arc;

use tokio::sync::{Notify, broadcast};
use vanish_contracts::{CommandId, DateTimeUtc, ThreadId};
use vanish_db::Database;
use vanish_db::rusqlite::{Connection, Transaction};

use crate::model::{
    CommandReceipt, Commit, Committed, EffectLane, Error, Imported, ImportedThread, ProjectCommit,
    Publication, Records, Rejection, StoredEvent, Write,
};

/// A handle to the store. Clones share it.
#[derive(Clone)]
pub struct Store {
    db: Database,
    published: broadcast::Sender<Arc<Publication>>,
    /// One per [`EffectLane`].
    lanes: Arc<[Notify; 4]>,
}

impl Store {
    /// Creates the tables this database does not have yet (DESIGN.md section 2).
    pub async fn open(db: Database) -> Result<Self, Error> {
        todo!("package A")
    }

    /// Runs `work` in one write transaction. It commits when `work` returns `Ok`; then
    /// subscribers, lanes and cancellation waiters hear of what it wrote. A decision reads
    /// through `Tx::conn` and commits in the same call, so what it read is what it commits
    /// against.
    pub async fn transact<T, F>(&self, work: F) -> Result<T, Error>
    where
        F: FnOnce(&mut Tx<'_>) -> Result<T, Error> + Send + 'static,
        T: Send + 'static,
    {
        todo!("package A")
    }

    /// Runs `work` on a reading connection that sees one snapshot.
    pub async fn read<T, F>(&self, work: F) -> Result<T, Error>
    where
        F: FnOnce(&Connection) -> Result<T, Error> + Send + 'static,
        T: Send + 'static,
    {
        todo!("package A")
    }

    /// Committed transactions in order. A receiver that lags behind gets `Lagged` and resumes
    /// from the database.
    #[must_use]
    pub fn subscribe(&self) -> broadcast::Receiver<Arc<Publication>> {
        todo!("package A")
    }

    /// Resolves when effects of `lane` may have become claimable.
    pub async fn lane_ready(&self, lane: EffectLane) {
        todo!("package A")
    }

    /// Resolves when a commit cancels this effect.
    pub async fn effect_cancelled(&self, effect_id: &str) {
        todo!("package A")
    }

    /// Resolves once the effect is neither pending nor running, or does not exist.
    pub async fn effect_settled(&self, effect_id: &str) -> Result<(), Error> {
        todo!("package A")
    }

    /// Resolves once the thread's interrupted turns have been resumed or declined.
    pub async fn restart_continuations_settled(&self, thread_id: &ThreadId) -> Result<(), Error> {
        todo!("package A")
    }
}

/// One write transaction. Outbox methods are in [`outbox`]; reads take [`Tx::conn`].
pub struct Tx<'a> {
    conn: &'a Transaction<'a>,
    publication: Publication,
}

impl Tx<'_> {
    #[must_use]
    pub fn conn(&self) -> &Connection {
        self.conn
    }

    /// `commitCommand`: receipt, events with their positions, rows, cancellations and outbox.
    /// Calls [`crate::read::apply_derived`] and [`crate::streams::attention::record`].
    pub fn commit(&mut self, commit: Commit) -> Result<Committed, Error> {
        todo!("package A")
    }

    /// `commitRejectedCommand`. Returns the stored receipt when the command id is taken.
    pub fn reject(&mut self, rejection: Rejection) -> Result<CommandReceipt, Error> {
        todo!("package A")
    }

    /// Accepts a command that changes nothing: only its receipt, with the thread's newest
    /// sequence. False with the stored receipt when the command id is taken.
    pub fn accept_unchanged(
        &mut self,
        command_id: &CommandId,
        thread_id: &ThreadId,
        command_type: &str,
        now: DateTimeUtc,
    ) -> Result<(CommandReceipt, bool), Error> {
        todo!("package A")
    }

    /// `commitProjectCommand`. False with the stored receipt when the command id is taken.
    pub fn commit_project(
        &mut self,
        commit: ProjectCommit,
    ) -> Result<(CommandReceipt, bool), Error> {
        todo!("package A")
    }

    /// `commitRejectedProjectCommand`; the rejection's `thread_id` is the project's id.
    pub fn reject_project(&mut self, rejection: Rejection) -> Result<CommandReceipt, Error> {
        todo!("package A")
    }

    /// `write`, `writeWithEffects` and the `writeIf*` family. `None` when a guard does not
    /// hold, and then nothing is written.
    pub fn write(&mut self, write: Write) -> Result<Option<Vec<StoredEvent>>, Error> {
        todo!("package A")
    }

    /// Writes records as they are, without events: recorded state in tests, and imports.
    /// Fills the derived tables too.
    pub fn load(&mut self, records: &Records) -> Result<(), Error> {
        todo!("package A")
    }

    /// Writes or updates a finished thread from another program, matched by its origin or by
    /// the native session id of a thread started here. A thread that has run here since keeps
    /// what it has.
    pub fn import_thread(
        &mut self,
        imported: ImportedThread,
        now: DateTimeUtc,
    ) -> Result<Imported, Error> {
        todo!("package A")
    }

    /// The first turn opened a copy of the imported session: later turns resume the copy.
    pub fn import_forked(&mut self, thread_id: &ThreadId) -> Result<(), Error> {
        todo!("package A")
    }

    /// Deletes events older than `before`; they only serve resumes (`ProjectionMaintenance`).
    pub fn prune_events(&mut self, before: DateTimeUtc) -> Result<usize, Error> {
        todo!("package A")
    }
}
