//! The database: one commit writes receipt, events, rows and outbox, and only then is it
//! published. No clock and no decisions here. Package A.

mod load;
pub mod outbox;
pub mod reads;
mod rows;
mod schema;

use std::sync::Arc;

use tokio::sync::{Mutex, Notify, broadcast};
use vanish_contracts::{CommandId, DateTimeUtc, ThreadId};
use vanish_db::Database;
use vanish_db::rusqlite::Connection;
use vanish_db::rusqlite::Transaction;

use crate::model::{
    CommandReceipt, Commit, Committed, EffectLane, EffectStatus, Error, Imported, ImportedThread,
    ProjectCommit, Publication, Records, Rejection, StoredEvent, Write,
};

/// Publications a subscriber may fall behind by before it resumes from the database.
const PUBLICATIONS_BUFFERED: usize = 1024;

/// A handle to the store. Clones share it.
#[derive(Clone)]
pub struct Store {
    db: Database,
    published: broadcast::Sender<Arc<Publication>>,
    /// One per [`EffectLane`].
    lanes: Arc<[Notify; 4]>,
    /// The ids of effects a commit settled or cancelled.
    settled: broadcast::Sender<Arc<[String]>>,
    /// Held across a commit and its publication, so publications arrive in commit order.
    order: Arc<Mutex<()>>,
}

/// What a transaction wakes once it is on disk.
#[derive(Default)]
struct Signals {
    publication: Publication,
    lanes: [bool; 4],
    settled: Vec<String>,
}

impl Store {
    /// Creates the tables this database does not have yet (DESIGN.md section 2).
    pub async fn open(db: Database) -> Result<Self, Error> {
        db.migrate(schema::SCHEMA).await?;
        Ok(Self {
            db,
            published: broadcast::channel(PUBLICATIONS_BUFFERED).0,
            lanes: Arc::default(),
            settled: broadcast::channel(PUBLICATIONS_BUFFERED).0,
            order: Arc::default(),
        })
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
        let store = self.clone();
        // Its own task: a caller that stops waiting must not lose the publication of a commit.
        let task = tokio::spawn(async move {
            let _order = store.order.lock().await;
            let (value, signals) = store
                .db
                .write(move |transaction| {
                    let mut tx = Tx {
                        conn: transaction,
                        signals: Signals::default(),
                    };
                    let value = work(&mut tx)?;
                    Ok::<_, Error>((value, tx.signals))
                })
                .await?;
            store.publish(signals);
            Ok(value)
        });
        task.await
            .unwrap_or(Err(Error::Database(vanish_db::Error::Task)))
    }

    fn publish(&self, signals: Signals) {
        if signals.publication != Publication::default() {
            // Nobody listening is not an error.
            let _ = self.published.send(Arc::new(signals.publication));
        }
        for (lane, wake) in self.lanes.iter().zip(signals.lanes) {
            if wake {
                lane.notify_waiters();
                // Kept for a worker that has not started to wait yet.
                lane.notify_one();
            }
        }
        if !signals.settled.is_empty() {
            let _ = self.settled.send(signals.settled.into());
        }
    }

    /// Runs `work` on a reading connection that sees one snapshot.
    pub async fn read<T, F>(&self, work: F) -> Result<T, Error>
    where
        F: FnOnce(&Connection) -> Result<T, Error> + Send + 'static,
        T: Send + 'static,
    {
        self.db.read(work).await
    }

    /// Committed transactions in order. A receiver that lags behind gets `Lagged` and resumes
    /// from the database.
    #[must_use]
    pub fn subscribe(&self) -> broadcast::Receiver<Arc<Publication>> {
        self.published.subscribe()
    }

    /// Resolves when effects of `lane` may have become claimable.
    pub async fn lane_ready(&self, lane: EffectLane) {
        self.lanes[lane_index(lane)].notified().await;
    }

    /// Resolves when a commit cancels this effect.
    pub async fn effect_cancelled(&self, effect_id: &str) {
        let mut settled = self.settled.subscribe();
        loop {
            if let Ok(Some(EffectStatus::Cancelled)) = self.effect_status(effect_id).await {
                return;
            }
            wait_for(&mut settled, effect_id).await;
        }
    }

    /// Resolves once the effect is neither pending nor running, or does not exist.
    pub async fn effect_settled(&self, effect_id: &str) -> Result<(), Error> {
        let mut settled = self.settled.subscribe();
        while matches!(
            self.effect_status(effect_id).await?,
            Some(EffectStatus::Pending | EffectStatus::Running)
        ) {
            wait_for(&mut settled, effect_id).await;
        }
        Ok(())
    }

    /// Resolves once the thread's interrupted turns have been resumed or declined.
    pub async fn restart_continuations_settled(&self, thread_id: &ThreadId) -> Result<(), Error> {
        let thread_id = thread_id.clone();
        let waiting = self
            .read(move |conn| reads::unsettled_continuation_ids(conn, &thread_id))
            .await?;
        for effect_id in waiting {
            self.effect_settled(&effect_id).await?;
        }
        Ok(())
    }

    async fn effect_status(&self, effect_id: &str) -> Result<Option<EffectStatus>, Error> {
        let effect_id = effect_id.to_owned();
        self.read(move |conn| Ok(reads::effect(conn, &effect_id)?.map(|effect| effect.status)))
            .await
    }
}

/// Returns when a commit may have settled the effect.
async fn wait_for(settled: &mut broadcast::Receiver<Arc<[String]>>, effect_id: &str) {
    loop {
        match settled.recv().await {
            Ok(ids) if !ids.iter().any(|id| id == effect_id) => {}
            // A match, or a receiver that missed some: the row decides.
            _ => return,
        }
    }
}

const fn lane_index(lane: EffectLane) -> usize {
    match lane {
        EffectLane::Control => 0,
        EffectLane::Turns => 1,
        EffectLane::Titles => 2,
        EffectLane::Housekeeping => 3,
    }
}

/// One write transaction. Outbox methods are in [`outbox`]; reads take [`Tx::conn`].
pub struct Tx<'a> {
    conn: &'a Transaction<'a>,
    signals: Signals,
}

impl Tx<'_> {
    #[must_use]
    pub fn conn(&self) -> &Connection {
        self.conn
    }

    fn wake(&mut self, lane: EffectLane) {
        self.signals.lanes[lane_index(lane)] = true;
    }

    fn wake_named(&mut self, name: &str) {
        for lane in EffectLane::ALL {
            if outbox::lane_name(lane) == name {
                self.wake(lane);
            }
        }
    }

    fn wake_all(&mut self) {
        self.signals.lanes = [true; 4];
    }

    fn settled(&mut self, effect_ids: impl IntoIterator<Item = String>) {
        self.signals.settled.extend(effect_ids);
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
        let threads = load::records(self.conn, records)?;
        crate::read::rebuild_derived(self.conn, &threads, load::newest(records))?;
        Ok(())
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
