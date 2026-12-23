//! Shared transactions for the snapshots of all running turns (`ProviderCommitBatch.ts`): up to
//! 64 updates or 1 MiB per transaction, taking none after 100 ms, with at most 256 waiting. A
//! later snapshot of an entity replaces an earlier one. Viewed threads rank first, then main
//! threads, then subagents; nothing waits more than 30 s behind them. The writer task sleeps on a
//! `Notify`, so an idle server does nothing here.

use std::collections::{BTreeSet, HashMap, VecDeque};
use std::io;
use std::mem;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::Duration;

use tokio::sync::{Notify, OwnedSemaphorePermit, Semaphore, oneshot};
use tokio::time::Instant;
use vanish_contracts::ThreadId;

use super::bridge;
use super::ingest::Ingest;
use crate::model::{Error, IngestInput, Update};
use crate::store::Store;

const MAX_UPDATES: usize = 64;
const MAX_BYTES: usize = 1024 * 1024;
const MAX_HOLD: Duration = Duration::from_millis(100);
const STARVATION: Duration = Duration::from_secs(30);
const MAX_QUEUED: usize = 4 * MAX_UPDATES;

/// Whether a client has the thread open.
pub type Viewed = Arc<dyn Fn(&ThreadId) -> bool + Send + Sync>;

/// Who a stream writes for.
#[derive(Debug, Clone)]
pub(crate) struct Priority {
    pub thread_id: ThreadId,
    /// A subagent or delegated task, which yields to main threads.
    pub delegated: bool,
}

/// Whether an update carries an entity's full state, so it can wait and be replaced.
pub(crate) fn is_snapshot(update: &Update) -> bool {
    snapshot_entity(update).is_some()
}

/// The thread and entity of a snapshot.
fn snapshot_entity(update: &Update) -> Option<(&ThreadId, (u8, &str))> {
    match update {
        Update::NodeUpdated { node, .. } => Some((&node.thread_id, (0, node.id.as_str()))),
        Update::MessageUpdated { message, .. } => {
            Some((&message.thread_id, (1, message.id.as_str())))
        }
        Update::TurnItemUpdated { turn_item, .. } => Some((
            bridge::item_scope(turn_item).0,
            (2, bridge::item_id(turn_item).as_str()),
        )),
        Update::PlanUpdated { plan, .. } => {
            let (thread_id, id) = bridge::plan_scope(plan);
            Some((thread_id, (3, id.as_str())))
        }
        _ => None,
    }
}

type Outcome = Result<(), Arc<Error>>;

struct Job {
    seq: u64,
    thread_id: ThreadId,
    bytes: usize,
    queued_at: Instant,
    input: Arc<IngestInput>,
    reply: oneshot::Sender<Outcome>,
    /// The backlog slot, free again when the job is done with.
    _permit: OwnedSemaphorePermit,
}

impl Job {
    fn key(&self) -> (u8, &str) {
        snapshot_entity(&self.input.update).map_or((u8::MAX, ""), |(_, key)| key)
    }
}

struct Queue {
    priority: Option<Priority>,
    jobs: VecDeque<Job>,
    served_at: u64,
    /// The stream waits for its queued snapshots before a control update.
    finishing: bool,
}

#[derive(Default)]
struct State {
    streams: HashMap<u64, Queue>,
    next_stream: u64,
    next_seq: u64,
    servings: u64,
    /// Jobs not yet committed, per thread.
    pending: HashMap<ThreadId, BTreeSet<u64>>,
    /// Threads a command is waiting for.
    urgent: HashMap<ThreadId, usize>,
}

impl State {
    fn done(&mut self, job: &Job) {
        if let Some(pending) = self.pending.get_mut(&job.thread_id) {
            pending.remove(&job.seq);
            if pending.is_empty() {
                self.pending.remove(&job.thread_id);
            }
        }
    }
}

pub(crate) struct Batcher {
    store: Store,
    ingest: Ingest,
    state: Mutex<State>,
    backlog: Arc<Semaphore>,
    work: Notify,
    /// Wakes barriers after each commit.
    committed: Notify,
    viewed: OnceLock<Viewed>,
    writer: OnceLock<()>,
}

/// An entry of the next batch: the job to write and the earlier ones it replaces.
struct Unit {
    stream: u64,
    job: Job,
    replaced: Vec<Job>,
}

impl Batcher {
    pub fn new(store: Store, ingest: Ingest) -> Arc<Self> {
        Arc::new(Self {
            store,
            ingest,
            state: Mutex::default(),
            backlog: Arc::new(Semaphore::new(MAX_QUEUED)),
            work: Notify::new(),
            committed: Notify::new(),
            viewed: OnceLock::new(),
            writer: OnceLock::new(),
        })
    }

    pub fn use_viewers(&self, viewed: Viewed) {
        let _ = self.viewed.set(viewed);
    }

    pub fn is_viewed(&self, thread_id: &ThreadId) -> bool {
        self.viewed.get().is_some_and(|viewed| viewed(thread_id))
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The queue of one stream of updates. Dropping it discards what was not committed.
    pub fn lane(self: &Arc<Self>, priority: Option<Priority>) -> Lane {
        self.writer.get_or_init(|| {
            tokio::spawn(Arc::clone(self).run());
        });
        let mut state = self.state();
        state.next_stream += 1;
        let id = state.next_stream;
        state.streams.insert(
            id,
            Queue {
                priority,
                jobs: VecDeque::new(),
                served_at: 0,
                finishing: false,
            },
        );
        drop(state);
        Lane {
            batcher: Arc::clone(self),
            id,
            replies: VecDeque::new(),
        }
    }

    /// Waits for the snapshots of `thread_id` queued so far, so that a write that follows sees
    /// them.
    pub async fn barrier(&self, thread_id: &ThreadId) {
        let target = {
            let mut state = self.state();
            let Some(last) = state
                .pending
                .get(thread_id)
                .and_then(|set| set.last().copied())
            else {
                return;
            };
            *state.urgent.entry(thread_id.clone()).or_default() += 1;
            last
        };
        loop {
            let committed = self.committed.notified();
            tokio::pin!(committed);
            committed.as_mut().enable();
            let waiting = self
                .state()
                .pending
                .get(thread_id)
                .and_then(|set| set.first())
                .is_some_and(|first| *first <= target);
            if !waiting {
                break;
            }
            committed.await;
        }
        let mut state = self.state();
        if let Some(count) = state.urgent.get_mut(thread_id) {
            *count -= 1;
            if *count == 0 {
                state.urgent.remove(thread_id);
            }
        }
    }

    async fn run(self: Arc<Self>) {
        loop {
            match self.next_batch() {
                Some(batch) => self.commit(batch).await,
                None => self.work.notified().await,
            }
        }
    }

    /// The streams with work in the order of their rank, taken until the batch is full.
    fn next_batch(&self) -> Option<Vec<Unit>> {
        let now = Instant::now();
        let mut state = self.state();
        let State {
            streams,
            urgent,
            servings,
            ..
        } = &mut *state;
        let mut ready: Vec<((i8, bool, u64), u64)> = streams
            .iter()
            .filter_map(|(id, queue)| {
                let first = queue.jobs.front()?;
                let tier = match &queue.priority {
                    // A command must see the earlier snapshots of its thread.
                    _ if queue
                        .jobs
                        .iter()
                        .any(|job| urgent.contains_key(&job.thread_id)) =>
                    {
                        -1
                    }
                    Some(priority)
                        if self
                            .viewed
                            .get()
                            .is_some_and(|seen| seen(&priority.thread_id)) =>
                    {
                        0
                    }
                    Some(priority) if priority.delegated => 2,
                    _ => 1,
                };
                let starved = now.duration_since(first.queued_at) >= STARVATION;
                let tier = if starved { tier.min(1) } else { tier };
                Some(((tier, !queue.finishing, queue.served_at), *id))
            })
            .collect();
        ready.sort_unstable();
        let mut units = Vec::new();
        let mut bytes = 0;
        for (_, id) in ready {
            let Some(queue) = streams.get_mut(&id) else {
                continue;
            };
            let mut take = 0;
            while take < queue.jobs.len() && take < MAX_UPDATES - units.len() {
                let next = queue.jobs[take].bytes;
                if units.len() + take > 0 && bytes + next > MAX_BYTES {
                    break;
                }
                bytes += next;
                take += 1;
            }
            if take == 0 {
                break;
            }
            let taken: Vec<Job> = queue.jobs.drain(..take).collect();
            units.extend(coalesce(taken).into_iter().map(|(job, replaced)| Unit {
                stream: id,
                job,
                replaced,
            }));
            *servings += 1;
            queue.served_at = *servings;
            if units.len() >= MAX_UPDATES || bytes >= MAX_BYTES {
                break;
            }
        }
        (!units.is_empty()).then_some(units)
    }

    async fn commit(&self, mut units: Vec<Unit>) {
        let inputs: Vec<Arc<IngestInput>> = units
            .iter()
            .map(|unit| Arc::clone(&unit.job.input))
            .collect();
        let ingest = self.ingest.clone();
        let written = self
            .store
            .transact(move |tx| {
                let started = Instant::now();
                let mut taken = 0;
                for input in &inputs {
                    if taken > 0 && started.elapsed() >= MAX_HOLD {
                        break;
                    }
                    ingest.apply(tx, input)?;
                    taken += 1;
                }
                Ok(taken)
            })
            .await;
        match written {
            Ok(taken) => {
                let rest = units.split_off(taken.min(units.len()));
                self.settle(units, &Ok(()));
                self.requeue(rest);
            }
            // One update's failure must not take the others' with it.
            Err(error) if units.len() > 1 => {
                tracing::warn!(%error, "a shared provider commit failed; writing one by one");
                for unit in units {
                    self.commit_one(unit).await;
                }
            }
            Err(error) => self.fail(units, Arc::new(error)),
        }
        self.committed.notify_waiters();
    }

    async fn commit_one(&self, unit: Unit) {
        if !self.state().streams.contains_key(&unit.stream) {
            self.discard(vec![unit]);
            return;
        }
        let (ingest, input) = (self.ingest.clone(), Arc::clone(&unit.job.input));
        match self
            .store
            .transact(move |tx| ingest.apply(tx, &input).map(drop))
            .await
        {
            Ok(()) => self.settle(vec![unit], &Ok(())),
            Err(error) => self.fail(vec![unit], Arc::new(error)),
        }
    }

    fn settle(&self, units: Vec<Unit>, outcome: &Outcome) {
        let mut state = self.state();
        for unit in units {
            for job in unit.replaced.into_iter().chain([unit.job]) {
                state.done(&job);
                let _ = job.reply.send(outcome.clone());
            }
        }
    }

    /// Ends the stream of a failed update: nothing of it is written after the failure.
    fn fail(&self, units: Vec<Unit>, error: Arc<Error>) {
        for unit in &units {
            self.close(unit.stream);
        }
        self.settle(units, &Err(error));
    }

    fn discard(&self, units: Vec<Unit>) {
        let mut state = self.state();
        for unit in units {
            for job in unit.replaced.into_iter().chain([unit.job]) {
                state.done(&job);
            }
        }
    }

    /// Puts back what a transaction had no time for, ahead of what came after it.
    fn requeue(&self, units: Vec<Unit>) {
        let mut state = self.state();
        for unit in units.into_iter().rev() {
            let Unit {
                stream,
                job,
                replaced,
            } = unit;
            let jobs = replaced.into_iter().chain([job]);
            match state.streams.get_mut(&stream) {
                Some(queue) => {
                    let mut jobs: Vec<Job> = jobs.collect();
                    jobs.sort_by_key(|job| job.seq);
                    for job in jobs.into_iter().rev() {
                        queue.jobs.push_front(job);
                    }
                }
                None => {
                    for job in jobs {
                        state.done(&job);
                    }
                }
            }
        }
    }

    fn close(&self, stream: u64) {
        let mut state = self.state();
        if let Some(queue) = state.streams.remove(&stream) {
            for job in &queue.jobs {
                state.done(job);
            }
        }
        drop(state);
        self.committed.notify_waiters();
    }
}

/// Drops an earlier snapshot when a later one of the same entity follows with no first
/// appearance of another entity in between, so entities still first appear in the same order.
fn coalesce(jobs: Vec<Job>) -> Vec<(Job, Vec<Job>)> {
    let survivors = survivors(&jobs.iter().map(Job::key).collect::<Vec<_>>());
    let mut replaced: HashMap<usize, Vec<Job>> = HashMap::new();
    let mut out: Vec<(Job, Vec<Job>)> = Vec::new();
    for (index, job) in jobs.into_iter().enumerate() {
        let kept = survivors[index];
        if kept == index {
            out.push((job, replaced.remove(&index).unwrap_or_default()));
        } else {
            replaced.entry(kept).or_default().push(job);
        }
    }
    out
}

/// For each key, the index of the entry that stands for it.
fn survivors<K: std::hash::Hash + Eq>(keys: &[K]) -> Vec<usize> {
    let mut first = HashMap::new();
    for (index, key) in keys.iter().enumerate() {
        first.entry(key).or_insert(index);
    }
    let mut survivors: Vec<usize> = (0..keys.len()).collect();
    let mut later: HashMap<&K, usize> = HashMap::new();
    for index in (0..keys.len()).rev() {
        if let Some(next) = later.insert(&keys[index], index)
            && keys[index + 1..next].iter().all(|key| first[key] <= index)
        {
            survivors[index] = survivors[next];
        }
    }
    survivors
}

/// One stream's place in the shared commits.
pub(crate) struct Lane {
    batcher: Arc<Batcher>,
    id: u64,
    replies: VecDeque<oneshot::Receiver<Outcome>>,
}

impl Lane {
    /// Queues a snapshot; waits only while the backlog is full. An earlier failure of this
    /// stream is returned here.
    pub async fn push(&mut self, input: IngestInput) -> Outcome {
        while let Some(reply) = self.replies.front_mut() {
            match reply.try_recv() {
                Ok(outcome) => {
                    self.replies.pop_front();
                    outcome?;
                }
                Err(oneshot::error::TryRecvError::Empty) => break,
                Err(oneshot::error::TryRecvError::Closed) => {
                    self.replies.pop_front();
                }
            }
        }
        let Some((thread_id, _)) = snapshot_entity(&input.update) else {
            return Ok(());
        };
        let thread_id = thread_id.clone();
        let Ok(permit) = Arc::clone(&self.batcher.backlog).acquire_owned().await else {
            return Ok(());
        };
        let (reply, outcome) = oneshot::channel();
        let bytes = serialized_bytes(&input.update);
        {
            let mut state = self.batcher.state();
            state.next_seq += 1;
            let seq = state.next_seq;
            let Some(queue) = state.streams.get_mut(&self.id) else {
                return Ok(());
            };
            queue.jobs.push_back(Job {
                seq,
                thread_id: thread_id.clone(),
                bytes,
                queued_at: Instant::now(),
                input: Arc::new(input),
                reply,
                _permit: permit,
            });
            state.pending.entry(thread_id).or_default().insert(seq);
        }
        self.replies.push_back(outcome);
        self.batcher.work.notify_one();
        Ok(())
    }

    /// Waits until every queued snapshot of this stream is on disk: a control update, a failure
    /// and the end of the stream all come after them.
    pub async fn drain(&mut self) -> Outcome {
        if self.replies.is_empty() {
            return Ok(());
        }
        self.finishing(true);
        let mut first_error = Ok(());
        for reply in mem::take(&mut self.replies) {
            if let Ok(Err(error)) = reply.await {
                first_error = first_error.and(Err(error));
            }
        }
        self.finishing(false);
        first_error
    }

    fn finishing(&self, finishing: bool) {
        if let Some(queue) = self.batcher.state().streams.get_mut(&self.id) {
            queue.finishing = finishing;
        }
    }
}

impl Drop for Lane {
    fn drop(&mut self) {
        self.batcher.close(self.id);
    }
}

/// The size of an update as JSON, without building it.
fn serialized_bytes(update: &Update) -> usize {
    struct Count(usize);
    impl io::Write for Count {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.0 += bytes.len();
            Ok(bytes.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    let mut count = Count(0);
    let _ = serde_json::to_writer(&mut count, update);
    count.0
}

#[cfg(test)]
mod tests {
    use super::survivors;

    #[test]
    fn a_later_snapshot_replaces_an_earlier_one_only_when_no_entity_appears_in_between() {
        // b first appears between the two snapshots of a, so both of a stay.
        assert_eq!(survivors(&["a", "b", "a"]), [0, 1, 2]);
        assert_eq!(survivors(&["a", "a", "a"]), [2, 2, 2]);
        assert_eq!(survivors(&["a", "b", "a", "b", "a"]), [0, 3, 4, 3, 4]);
    }
}
