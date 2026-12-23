//! What viewers receive: events pushed into a bounded queue per viewer and handed on in
//! batches. Mirrors the attach streams and `terminal/OutputProtocol.ts`.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::Duration;

use tokio::sync::{Notify, mpsc};
use tokio::time::Instant;

use super::session::{Key, Session};
use super::{Delivered, Grid, Inner, State, TerminalManager, event, key_of};
use crate::error::TerminalError;
use crate::sanitize::retain_snapshot_history;
use crate::types::{
    AttachEvent, AttachInput, Event, EventBody, MetadataEvent, ObserveInput, OpenInput, Snapshot,
    Status,
};

/// The most one batch is charged.
const MAX_BATCH_BYTES: usize = 64 * 1024;
/// Events are charged an envelope so that tiny ones cannot get past the byte limit.
const EVENT_OVERHEAD: usize = 128;
const MAX_QUEUED_BYTES: usize = 8 * 1024 * 1024;
/// Output arriving this soon after a batch is joined into the next one: keystroke echo stays
/// immediate and a flood costs one message per window.
const OUTPUT_WINDOW: Duration = Duration::from_millis(10);
const MAX_PENDING_METADATA: usize = 256;

fn queued_size(event: &AttachEvent) -> usize {
    EVENT_OVERHEAD
        + match event {
            AttachEvent::Snapshot { snapshot: s, .. } => {
                s.thread_id.len()
                    + s.terminal_id.len()
                    + s.history.len()
                    + s.cwd.len()
                    + s.worktree_path.as_ref().map_or(0, String::len)
                    + s.label.len()
                    + s.session_generation.len()
            }
            AttachEvent::Event(e) => {
                e.thread_id.len()
                    + e.terminal_id.len()
                    + match &e.body {
                        EventBody::Output { data } => data.len(),
                        EventBody::Error { message } => message.len(),
                        EventBody::Activity { label, .. } => label.len(),
                        EventBody::Cleared {
                            pending_control_sequence,
                        } => pending_control_sequence.as_ref().map_or(0, String::len),
                        _ => 0,
                    }
            }
        }
}

fn is_output(event: &AttachEvent) -> bool {
    matches!(
        event,
        AttachEvent::Event(Event {
            body: EventBody::Output { .. },
            ..
        })
    )
}

#[derive(Default)]
struct Items {
    list: VecDeque<(AttachEvent, usize)>,
    bytes: usize,
    /// Queued events other than output; any of them ends the window early.
    lifecycle: usize,
    overflowed: bool,
}

#[derive(Default)]
pub(super) struct Queue {
    items: Mutex<Items>,
    ready: Notify,
}

impl Queue {
    fn items(&self) -> MutexGuard<'_, Items> {
        self.items.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// False when the queue overflowed: everything is dropped and the viewer resynchronizes.
    fn push(&self, event: AttachEvent) -> bool {
        let mut items = self.items();
        let was_empty = items.list.is_empty();
        let size = queued_size(&event);
        items.lifecycle += usize::from(!is_output(&event));
        items.bytes += size;
        items.list.push_back((event, size));
        // A single snapshot must fit even when history fills the budget.
        let head = items.list.front().map_or(0, |(_, size)| *size);
        if items.bytes - head > MAX_QUEUED_BYTES {
            *items = Items {
                overflowed: true,
                ..Items::default()
            };
        }
        if was_empty || items.overflowed || items.lifecycle > 0 || items.bytes >= MAX_BATCH_BYTES {
            self.ready.notify_one();
        }
        !items.overflowed
    }

    fn take_batch(items: &mut Items) -> Vec<AttachEvent> {
        let mut batch: Vec<AttachEvent> = Vec::new();
        let mut bytes = 0;
        // Consecutive output of one terminal becomes one event, with the last sequence.
        let mut joined = String::new();
        while let Some((next, size)) = items.list.front() {
            if bytes > 0 && bytes + size > MAX_BATCH_BYTES {
                break;
            }
            bytes += size;
            items.lifecycle -= usize::from(!is_output(next));
            let Some((next, _)) = items.list.pop_front() else {
                break;
            };
            if let (
                Some(AttachEvent::Event(last)),
                AttachEvent::Event(Event {
                    body: EventBody::Output { data },
                    sequence,
                    thread_id,
                    terminal_id,
                }),
            ) = (batch.last_mut(), &next)
                && let EventBody::Output { data: first } = &last.body
                && last.thread_id == *thread_id
                && last.terminal_id == *terminal_id
            {
                if joined.is_empty() {
                    joined.push_str(first);
                }
                joined.push_str(data);
                last.sequence = sequence.or(last.sequence);
                continue;
            }
            finish_output(&mut batch, &mut joined);
            batch.push(next);
        }
        finish_output(&mut batch, &mut joined);
        items.bytes -= bytes;
        batch
    }
}

fn finish_output(batch: &mut [AttachEvent], joined: &mut String) {
    if joined.is_empty() {
        return;
    }
    if let Some(AttachEvent::Event(last)) = batch.last_mut() {
        last.body = EventBody::Output {
            data: joined.as_str().into(),
        };
    }
    joined.clear();
}

/// A snapshot bounded to what the viewer can hold.
#[derive(Clone, Copy)]
struct Retention {
    max_history_bytes: Option<usize>,
    with_state: bool,
}

impl Retention {
    fn apply(self, mut snapshot: Snapshot) -> AttachEvent {
        if let Some(max) = self.max_history_bytes
            && !snapshot.incremental
        {
            let (history, state) = retain_snapshot_history(&snapshot.history, max);
            let history = history.into_owned();
            snapshot.history = history;
            if self.with_state && state.is_some() {
                snapshot.history_sequence_state = state;
            }
        }
        AttachEvent::snapshot(snapshot)
    }
}

enum Sink {
    Viewer {
        key: Key,
        viewer: Option<String>,
        queue: Arc<Queue>,
        retention: Retention,
    },
    Callback(Box<dyn Fn(&Event) + Send>),
}

pub(super) struct Subscriber {
    id: u64,
    sink: Sink,
}

pub(super) struct MetadataSender {
    changes: mpsc::Sender<(Key, bool)>,
    overflowed: Arc<AtomicBool>,
}

impl State {
    fn notify_metadata(&mut self, key: &Key, removed: bool) {
        self.metadata.retain(
            |listener| match listener.changes.try_send((key.clone(), removed)) {
                Ok(()) => true,
                Err(mpsc::error::TrySendError::Full(_)) => {
                    listener.overflowed.store(true, Ordering::Release);
                    true
                }
                Err(mpsc::error::TrySendError::Closed(_)) => false,
            },
        );
    }

    pub(super) fn removed(&mut self, key: &Key) {
        self.notify_metadata(key, true);
    }

    pub(super) fn publish(&mut self, event: Event) {
        if matches!(
            event.body,
            EventBody::Started { .. }
                | EventBody::Exited { .. }
                | EventBody::Error { .. }
                | EventBody::Activity { .. }
        ) {
            self.notify_metadata(&(event.thread_id.clone(), event.terminal_id.clone()), false);
        }
        let viewers = &mut self.viewers;
        self.subscribers
            .retain(|subscriber| match &subscriber.sink {
                Sink::Callback(listener) => {
                    listener(&event);
                    true
                }
                Sink::Viewer {
                    key,
                    viewer,
                    queue,
                    retention,
                } => {
                    if key.0 != event.thread_id || key.1 != event.terminal_id {
                        return true;
                    }
                    let next = match &event.body {
                        EventBody::Started { snapshot } => retention.apply((**snapshot).clone()),
                        _ => AttachEvent::Event(event.clone()),
                    };
                    if queue.push(next) {
                        return true;
                    }
                    if let Some(viewer) = viewer
                        && let Some(viewer) = viewers
                            .get_mut(key)
                            .and_then(|v| v.get_mut(viewer.as_str()))
                    {
                        viewer.behind_streams += 1;
                    }
                    false
                }
            });
    }
}

/// Removes its listener when dropped.
pub struct Subscription {
    inner: Weak<Inner>,
    id: u64,
}

impl Drop for Subscription {
    fn drop(&mut self) {
        if let Some(inner) = self.inner.upgrade() {
            inner.state().subscribers.retain(|s| s.id != self.id);
        }
    }
}

/// Which snapshot a new stream starts with.
#[derive(Clone, Copy)]
enum Initial {
    /// The client resumes a terminal that was closed.
    Closed,
    Full,
    /// Only what the client's cursor is missing, when that can be told.
    ForAttach,
}

fn missed_queries(session: &Session, delivered: Option<&Delivered>, through: u64) -> String {
    let Some(delivered) = delivered else {
        return String::new();
    };
    if delivered
        .generation
        .as_ref()
        .is_some_and(|g| *g != session.generation)
    {
        return String::new();
    }
    session
        .omitted
        .iter()
        .filter(|(sequence, _)| *sequence > delivered.sequence && *sequence <= through)
        .map(|(_, data)| data.as_str())
        .collect()
}

enum Due {
    Batch(Vec<AttachEvent>),
    Empty,
    At(Instant),
    Overflowed,
}

enum Kind {
    Attach { viewer: String },
    Observe,
}

/// The events of one terminal for one viewer. Send each batch as one message, waiting for the
/// link (`Pacing::Bytes`); output that piles up meanwhile is bounded, and on overflow is
/// replaced by a fresh snapshot.
pub struct OutputStream {
    inner: Arc<Inner>,
    input: ObserveInput,
    kind: Kind,
    queue: Arc<Queue>,
    subscription: u64,
    /// No batch is due before this, unless one is urgent.
    deadline: Instant,
    delivered: Option<Delivered>,
    /// Queries a snapshot resends follow it in the queue, so it counts once the next event
    /// leaves; an overflow before then drops them and the next resync sends them again.
    snapshotted: Option<Delivered>,
}

impl OutputStream {
    /// The next events. Waits until there are some; safe to cancel.
    pub async fn next(&mut self) -> Result<Vec<AttachEvent>, TerminalError> {
        loop {
            let overflowed = self.queue.items().overflowed;
            if overflowed {
                self.resync().await;
            }
            match self.poll_queue() {
                Due::Batch(batch) => {
                    self.track(&batch);
                    return Ok(batch);
                }
                Due::Empty => self.queue.ready.notified().await,
                Due::At(deadline) => tokio::select! {
                    () = self.queue.ready.notified() => {}
                    () = tokio::time::sleep_until(deadline) => {}
                },
                Due::Overflowed => {}
            }
        }
    }

    fn poll_queue(&mut self) -> Due {
        let mut items = self.queue.items();
        let now = Instant::now();
        let urgent = items.lifecycle > 0 || items.bytes >= MAX_BATCH_BYTES;
        if items.overflowed {
            Due::Overflowed
        } else if items.list.is_empty() {
            Due::Empty
        } else if now >= self.deadline || urgent {
            self.deadline = now + OUTPUT_WINDOW;
            Due::Batch(Queue::take_batch(&mut items))
        } else {
            Due::At(self.deadline)
        }
    }

    /// Records what has been handed to the socket, so that only queries never delivered are
    /// sent again.
    fn track(&mut self, batch: &[AttachEvent]) {
        let Kind::Attach { viewer } = &self.kind else {
            return;
        };
        for next in batch {
            if let Some(snapshotted) = self.snapshotted.take() {
                self.delivered = Some(snapshotted);
            }
            match next {
                AttachEvent::Snapshot { snapshot, .. } => {
                    let next = Delivered {
                        sequence: snapshot.sequence,
                        generation: Some(snapshot.session_generation.clone()),
                    };
                    let resends = self
                        .delivered
                        .as_ref()
                        .is_some_and(|d| d.generation.is_none() || d.generation == next.generation);
                    if resends {
                        self.snapshotted = Some(next);
                    } else {
                        self.delivered = Some(next);
                    }
                }
                AttachEvent::Event(e) => match (&e.body, e.sequence) {
                    (EventBody::Cleared { .. }, Some(sequence)) => {
                        self.delivered = Some(Delivered {
                            sequence,
                            generation: None,
                        });
                    }
                    (EventBody::Closed, _) => self.delivered = None,
                    (_, Some(sequence)) => {
                        if let Some(delivered) = &mut self.delivered {
                            delivered.sequence = delivered.sequence.max(sequence);
                        }
                    }
                    _ => {}
                },
            }
        }
        let key = key_of(&self.input.thread_id, &self.input.terminal_id);
        if let Some(viewer) = self
            .inner
            .state()
            .viewers
            .get_mut(&key)
            .and_then(|v| v.get_mut(viewer))
        {
            viewer.delivered = self.delivered.clone();
        }
    }

    async fn resync(&mut self) {
        let _thread = self.inner.lock_thread(&self.input.thread_id).await;
        let key = key_of(&self.input.thread_id, &self.input.terminal_id);
        let mut state = self.inner.state();
        state.subscribers.retain(|s| s.id != self.subscription);
        *self.queue.items() = Default::default();
        if let Kind::Attach { viewer } = &self.kind
            && let Some(viewer) = state.viewers.get_mut(&key).and_then(|v| v.get_mut(viewer))
        {
            viewer.behind_streams = viewer.behind_streams.saturating_sub(1);
        }
        let viewer = match &self.kind {
            Kind::Attach { viewer } => Some(viewer.clone()),
            Kind::Observe => None,
        };
        self.subscription = state.connect(
            &self.input,
            viewer,
            Arc::clone(&self.queue),
            Initial::Full,
            self.delivered.as_ref(),
        );
    }
}

impl Drop for OutputStream {
    fn drop(&mut self) {
        let key = key_of(&self.input.thread_id, &self.input.terminal_id);
        let mut state = self.inner.state();
        state.subscribers.retain(|s| s.id != self.subscription);
        let Kind::Attach { viewer } = &self.kind else {
            return;
        };
        if self.queue.items().overflowed
            && let Some(viewer) = state.viewers.get_mut(&key).and_then(|v| v.get_mut(viewer))
        {
            viewer.behind_streams = viewer.behind_streams.saturating_sub(1);
        }
        // A viewer that leaves can grow the shared grid.
        if state.release_viewer(&key, viewer)
            && let Ok(runtime) = tokio::runtime::Handle::try_current()
        {
            let inner = Arc::clone(&self.inner);
            runtime.spawn(async move {
                let _thread = inner.lock_thread(&key.0).await;
                inner.apply_shared_grid(&key);
            });
        }
    }
}

impl State {
    /// Queues the first snapshot and subscribes, in one step.
    fn connect(
        &mut self,
        input: &ObserveInput,
        viewer: Option<String>,
        queue: Arc<Queue>,
        initial: Initial,
        delivered: Option<&Delivered>,
    ) -> u64 {
        let key = key_of(&input.thread_id, &input.terminal_id);
        let retention = Retention {
            max_history_bytes: input.max_history_bytes,
            with_state: input.supports_snapshot_sequence_state,
        };
        let session = self.sessions.get(&key);
        let snapshot = session.and_then(|session| match initial {
            Initial::Closed => None,
            Initial::Full => Some(session.snapshot(input.supports_snapshot_sequence_state)),
            Initial::ForAttach => Some(session.snapshot_for_attach(input)),
        });
        let missed = session
            .zip(snapshot.as_ref())
            .map(|(session, snapshot)| missed_queries(session, delivered, snapshot.sequence))
            .unwrap_or_default();
        queue.push(match snapshot {
            Some(snapshot) => retention.apply(snapshot),
            None => AttachEvent::Event(event(&key, None, EventBody::Closed)),
        });
        if !missed.is_empty() {
            let body = EventBody::Output {
                data: missed.into(),
            };
            queue.push(AttachEvent::Event(event(&key, None, body)));
        }
        let id = self.id();
        self.subscribers.push(Subscriber {
            id,
            sink: Sink::Viewer {
                key,
                viewer,
                queue,
                retention,
            },
        });
        id
    }

    fn retain_viewer(&mut self, key: &Key, viewer_id: &str, grid: Option<Grid>) {
        let viewer = self
            .viewers
            .entry(key.clone())
            .or_default()
            .entry(viewer_id.to_owned())
            .or_default();
        viewer.streams += 1;
        // After a viewer's first size, resizes own it; attach retries resend the original size.
        viewer.grid = viewer.grid.or(grid);
    }

    /// Whether the viewer has left.
    fn release_viewer(&mut self, key: &Key, viewer_id: &str) -> bool {
        let Some(viewers) = self.viewers.get_mut(key) else {
            return false;
        };
        let Some(viewer) = viewers.get_mut(viewer_id) else {
            return false;
        };
        viewer.streams -= 1;
        if viewer.streams > 0 {
            return false;
        }
        viewers.remove(viewer_id);
        if viewers.is_empty() {
            self.viewers.remove(key);
        }
        true
    }
}

fn open_input(input: AttachInput, cwd: String) -> OpenInput {
    OpenInput {
        thread_id: input.observe.thread_id,
        terminal_id: input.observe.terminal_id,
        cwd,
        worktree_path: input.worktree_path,
        cols: input.cols,
        rows: input.rows,
        env: input.env,
        provider_instance_id: input.provider_instance_id,
        stop_on_settle: input.stop_on_settle,
    }
}

impl TerminalManager {
    /// Opens the terminal if need be and streams it to a viewer, which holds the shared size.
    pub async fn attach(
        &self,
        input: AttachInput,
        viewer_id: &str,
    ) -> Result<OutputStream, TerminalError> {
        let (manager, viewer_id) = (self.clone(), viewer_id.to_owned());
        // A caller that goes away drops the stream, which releases the viewer.
        let attached = async move { manager.attach_now(input, &viewer_id).await };
        super::joined(tokio::spawn(attached)).await
    }

    async fn attach_now(
        &self,
        input: AttachInput,
        viewer_id: &str,
    ) -> Result<OutputStream, TerminalError> {
        let observe = input.observe.clone();
        let _thread = self.inner.lock_thread(&observe.thread_id).await;
        let key = key_of(&observe.thread_id, &observe.terminal_id);
        let grid = input
            .cols
            .zip(input.rows)
            .map(|(cols, rows)| Grid { cols, rows });
        self.inner.state().retain_viewer(&key, viewer_id, grid);
        let mut stream = OutputStream {
            inner: Arc::clone(&self.inner),
            input: observe,
            kind: Kind::Attach {
                viewer: viewer_id.to_owned(),
            },
            queue: Arc::default(),
            subscription: 0,
            deadline: Instant::now(),
            delivered: None,
            snapshotted: None,
        };
        // Dropping `stream` on failure releases the viewer.
        let initial = self.open_for_attach(input, &key).await?;
        stream.subscription = self.inner.state().connect(
            &stream.input,
            Some(viewer_id.to_owned()),
            Arc::clone(&stream.queue),
            initial,
            None,
        );
        Ok(stream)
    }

    async fn open_for_attach(
        &self,
        mut input: AttachInput,
        key: &Key,
    ) -> Result<Initial, TerminalError> {
        let inner = &self.inner;
        let open = {
            let state = inner.state();
            if let Some(grid) = state.shared_grid(key) {
                input.cols = Some(grid.cols);
                input.rows = Some(grid.rows);
            }
            match state.sessions.get(key) {
                None => {
                    if input.resume && state.closed_keys.contains(key) {
                        return Ok(Initial::Closed);
                    }
                    true
                }
                Some(session) => {
                    !input.resume
                        && session.terminal.is_none()
                        && input.restart_if_not_running
                        && input.cwd.is_some()
                }
            }
        };
        if open {
            let Some(cwd) = input.cwd.clone() else {
                return Err(TerminalError::SessionLookup {
                    thread_id: key.0.clone(),
                    terminal_id: key.1.clone(),
                });
            };
            let launch = inner.launch(key.clone(), open_input(input, cwd)).await?;
            inner.open_locked(launch).await?;
            return Ok(Initial::Full);
        }
        let mut state = inner.state();
        let Some(session) = state.sessions.get_mut(key) else {
            return Ok(Initial::Closed);
        };
        // Resuming replays the original attach input, which can predate a newer setting.
        if !input.resume
            && let Some(stop) = input.stop_on_settle
        {
            session.stop_on_settle = stop;
        }
        let grid = Grid {
            cols: input.cols.unwrap_or(session.cols),
            rows: input.rows.unwrap_or(session.rows),
        };
        if session.status == Status::Running {
            inner.resize_session(&mut state, key, grid)?;
        }
        Ok(Initial::ForAttach)
    }

    /// Streams an existing terminal without owning a part of its size.
    pub async fn observe(&self, input: ObserveInput) -> Result<OutputStream, TerminalError> {
        let _thread = self.inner.lock_thread(&input.thread_id).await;
        let key = key_of(&input.thread_id, &input.terminal_id);
        let queue: Arc<Queue> = Arc::default();
        let subscription = {
            let mut state = self.inner.state();
            if !state.sessions.contains_key(&key) {
                return Err(TerminalError::SessionLookup {
                    thread_id: key.0,
                    terminal_id: key.1,
                });
            }
            state.connect(&input, None, Arc::clone(&queue), Initial::ForAttach, None)
        };
        Ok(OutputStream {
            inner: Arc::clone(&self.inner),
            input,
            kind: Kind::Observe,
            queue,
            subscription,
            deadline: Instant::now(),
            delivered: None,
            snapshotted: None,
        })
    }

    /// Calls `listener` for every event of every terminal. It runs under the manager's lock, so
    /// it must not block or call the manager.
    pub fn subscribe(&self, listener: impl Fn(&Event) + Send + 'static) -> Subscription {
        let mut state = self.inner.state();
        let id = state.id();
        state.subscribers.push(Subscriber {
            id,
            sink: Sink::Callback(Box::new(listener)),
        });
        Subscription {
            inner: Arc::downgrade(&self.inner),
            id,
        }
    }

    /// The list of terminals, then its changes.
    pub fn subscribe_metadata(&self) -> MetadataStream {
        let (changes, receiver) = mpsc::channel(MAX_PENDING_METADATA);
        let overflowed = Arc::new(AtomicBool::new(true));
        self.inner.state().metadata.push(MetadataSender {
            changes,
            overflowed: Arc::clone(&overflowed),
        });
        MetadataStream {
            manager: self.clone(),
            changes: receiver,
            overflowed,
        }
    }
}

pub struct MetadataStream {
    manager: TerminalManager,
    changes: mpsc::Receiver<(Key, bool)>,
    /// A snapshot is due: at the start, and after changes were dropped.
    overflowed: Arc<AtomicBool>,
}

impl MetadataStream {
    /// The next change; safe to cancel. `None` once the manager has shut down.
    pub async fn next(&mut self) -> Option<MetadataEvent> {
        loop {
            if self.overflowed.swap(false, Ordering::AcqRel) {
                while self.changes.try_recv().is_ok() {}
                return Some(MetadataEvent::Snapshot {
                    terminals: self.manager.list_metadata(),
                    manager_id: self.manager.manager_id().to_owned(),
                });
            }
            let (key, removed) = self.changes.recv().await?;
            if self.overflowed.load(Ordering::Acquire) {
                continue;
            }
            let terminal = self
                .manager
                .inner
                .state()
                .sessions
                .get(&key)
                .map(Session::summary);
            match terminal {
                Some(terminal) if !removed => {
                    return Some(MetadataEvent::Upsert {
                        terminal: Box::new(terminal),
                    });
                }
                None if removed => {
                    return Some(MetadataEvent::Remove {
                        thread_id: key.0,
                        terminal_id: key.1,
                    });
                }
                _ => {}
            }
        }
    }
}
