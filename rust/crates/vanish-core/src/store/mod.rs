//! The database: one commit writes receipt, events, rows and outbox, and only then is it published.
//! No clock and no decisions here.

pub(crate) mod apply;
pub(crate) mod attachments;
mod commit;
pub(crate) mod growing;
mod import;
mod load;
pub mod moved;
pub mod outbox;
mod positions;
mod project;
mod prune;
pub mod reads;
mod rows;
mod schema;

use std::sync::Arc;

use tokio::sync::{Mutex, Notify, broadcast, watch};
use vanish_contracts::ThreadId;
use vanish_db::Database;
use vanish_db::rusqlite::Connection;
use vanish_db::rusqlite::Transaction;

use crate::model::{EffectLane, EffectStatus, Error, Publication, Records};

pub use positions::ItemPlacement;
pub use prune::{STEPS_AT_ONCE, threads_with_old_steps};
pub(crate) use rows::{decode, many, one};
pub use schema::SCHEMA;

/// Publications a subscriber may fall behind by before it resumes from the database.
const PUBLICATIONS_BUFFERED: usize = 1024;

/// A handle to the store. Clones share it.
#[derive(Clone)]
pub struct Store {
    db: Database,
    published: broadcast::Sender<Arc<Publication>>,
    project_roots: watch::Sender<()>,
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
    /// Closes the database.
    pub async fn close(&self) -> Result<(), Error> {
        Ok(self.db.close().await?)
    }

    pub async fn open(db: Database) -> Result<Self, Error> {
        db.migrate(schema::SCHEMA).await?;
        Ok(Self {
            db,
            published: broadcast::channel(PUBLICATIONS_BUFFERED).0,
            project_roots: watch::Sender::new(()),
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
        // Discovery can itself update tracked folders. Only a change of roots needs another look.
        if signals
            .publication
            .project_events
            .iter()
            .any(|event| match event {
                vanish_contracts::ApplicationProjectEvent::ProjectMetaUpdated(update) => {
                    update.payload.workspace_root.is_some()
                }
                _ => true,
            })
        {
            self.project_roots.send_replace(());
        }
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

    /// Projects created, moved or deleted, including by import.
    #[must_use]
    pub fn project_root_changes(&self) -> watch::Receiver<()> {
        self.project_roots.subscribe()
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

    /// Resolves once everything a thread had waiting now is done or given up.
    pub async fn thread_effects_settled(&self, thread_id: &ThreadId) -> Result<(), Error> {
        let thread_id = thread_id.clone();
        let open = self
            .read(move |conn| reads::open_effect_ids(conn, &thread_id))
            .await?;
        for effect_id in open {
            self.effect_settled(&effect_id).await?;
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

    /// Says that attention rows were written.
    pub(crate) fn publish_attention(&mut self) {
        self.signals.publication.attention = true;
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

    /// Writes records as they are, without events: recorded state in tests, and imports.
    /// Fills the derived tables too.
    pub fn load(&mut self, records: &Records) -> Result<(), Error> {
        let threads = load::records(self.conn, records)?;
        crate::read::rebuild_derived(self.conn, &threads)?;
        Ok(())
    }
}
