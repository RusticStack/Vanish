//! One opened chat: its subscription, its older history and its release.

use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::Notify;
use vanish_contracts::{
    OrchestrationV2DomainEvent as Event,
    OrchestrationV2DomainEventThreadArchivedType as ThreadEventType,
    OrchestrationV2ThreadStreamItem as Item, Rpc, methods,
};
use vanish_rpc::{Acks, CallError};

use crate::changes::ChatChanges;
use crate::chat::apply::{self, Lengths};
use crate::chat::visibility::{self, Window};
use crate::chat::{ChatData, TurnItem, TurnItemExt, history};
use crate::core::{Core, Session, State, Task};
use crate::errors::refusal;
use crate::mode::{Mode, while_wanted};
use crate::shell_sync::{Sessions, retry_delay, session_after};
use crate::snapshot::{ChatSnapshot, PendingMessage};
use crate::{ChatKey, Id, SyncStatus};

const SYNC_ERROR: &str = "Could not synchronize the thread.";
pub(crate) const HISTORY_ERROR: &str = "Could not load earlier activity.";
/// How long a chat stays ready to reopen after the last reader left.
pub(crate) const RELEASE_AFTER: Duration = Duration::from_secs(5 * 60);
const HISTORY_TIMEOUT: Duration = Duration::from_secs(60);
const SAVE_EVERY: Duration = Duration::from_secs(2 * 60);
/// Events kept back while catching up; past this they are applied as they come.
const MAX_HELD: usize = 4096;
/// Text deltas are given up after this many mismatches.
const MAX_DELTA_RESYNCS: u32 = 2;
const THREAD_PROTOCOL: (&str, &str) = ("x-vanish-orchestration-protocol", "2");

#[derive(Default)]
pub(crate) struct ChatEntry {
    pub readers: u32,
    pub status: SyncStatus,
    pub error: Option<String>,
    pub data: Option<Arc<ChatData>>,
    pub has_more_history: bool,
    pub loading_history: bool,
    pub history_error: Option<String>,
    /// Where the next older page starts.
    pub cursor: Option<String>,
    pub latest_local_turn_ordinal: Option<u64>,
    /// Older pages were loaded, so the chat is not the plain window a cache restores.
    pub expanded: bool,
    pub sequence: u64,
    /// Counts snapshots; a history page for an older one is dropped.
    pub snapshot: u64,
    pub lengths: Lengths,
    pub delta_resyncs: u32,
    pub unsaved: bool,
    /// Last encoded size. Used only for budgeting closed, recoverable snapshots.
    pub cached_bytes: usize,
    pub closed_at: Option<tokio::time::Instant>,
    /// Tells the saver there is something to save.
    pub changed: Rc<Notify>,
    pub wake: Rc<Notify>,
    pub task: Option<Task>,
    pub release: Option<Task>,
    pub history: Option<Task>,
}

impl ChatEntry {
    pub fn snapshot(
        &self,
        key: &ChatKey,
        pending: Option<&Arc<Vec<PendingMessage>>>,
    ) -> ChatSnapshot {
        ChatSnapshot {
            key: key.clone(),
            status: self.status,
            error: self.error.clone(),
            data: self.data.clone(),
            has_more_history: self.has_more_history,
            loading_history: self.loading_history,
            history_error: self.history_error.clone(),
            pending: pending.cloned().unwrap_or_default(),
        }
    }

    pub fn window(&self) -> Window {
        Window {
            partial: self.has_more_history || self.cursor.is_some(),
            latest_local_turn_ordinal: self.latest_local_turn_ordinal,
        }
    }

    fn set_status(&mut self, status: SyncStatus, changes: &mut ChatChanges) {
        if self.status != status {
            self.status = status;
            changes.status = true;
        }
    }

    fn set_error(&mut self, error: Option<String>, changes: &mut ChatChanges) {
        if self.error != error {
            self.error = error;
            changes.status = true;
        }
    }

    /// Whether the chat can be kept on disk as it is.
    pub fn saveable(&self) -> bool {
        !self.expanded
            && self.data.as_ref().is_some_and(|data| {
                !data.runs.values().any(|run| {
                    use vanish_contracts::OrchestrationV2RunStatus as Status;
                    matches!(
                        run.status,
                        Status::Preparing | Status::Starting | Status::Running
                    )
                })
            })
    }
}

/// Drops the messages the chat now shows from those waiting to appear.
pub(crate) fn prune_pending(state: &mut State, key: &ChatKey) {
    let Some(server) = state.servers.get_mut(&key.server) else {
        return;
    };
    let Some(data) = server
        .chats
        .get(&key.thread)
        .and_then(|entry| entry.data.clone())
    else {
        return;
    };
    let Some(pending) = server.pending.get_mut(&key.thread) else {
        return;
    };
    if pending
        .visible
        .iter()
        .any(|message| data.messages.contains_key(&message.message_id))
    {
        pending.sending.retain(|id| !data.messages.contains_key(id));
        Arc::make_mut(&mut pending.visible)
            .retain(|message| !data.messages.contains_key(&message.message_id));
        if pending.visible.is_empty() {
            server.pending.remove(&key.thread);
        }
        state.changes.chat(key).status = true;
    }
}

enum Outcome {
    Resubscribe,
    /// What is held does not fit the stream; ask for the whole chat.
    Resync,
    SessionEnded,
    Failed(String),
    Deleted,
}

enum Flow {
    Continue,
    Resync,
    Deleted,
}

pub(crate) async fn run(core: Rc<Core>, key: ChatKey) {
    crate::cache::restore_chat(&core, &key).await;
    let Some((sessions, wake, resubscribe, changed)) = core.with(|state| {
        let server = state.servers.get(&key.server)?;
        let entry = server.chats.get(&key.thread)?;
        Some((
            server.session.subscribe(),
            entry.wake.clone(),
            server.resubscribe.clone(),
            entry.changed.clone(),
        ))
    }) else {
        return;
    };
    let work = || {
        let mut sessions = sessions.clone();
        let (core, key, wake) = (&core, &key, &wake);
        let (resubscribe, changed) = (&resubscribe, &changed);
        async move {
            tokio::select! {
                () = follow_sessions(core, key, &mut sessions, wake, resubscribe) => {}
                () = save_after_changes(core, key, changed) => {}
            }
        }
    };
    while_wanted(&core.mode, Mode::is_foreground, work, || {
        not_live(&core, &key)
    })
    .await;
}

/// The records stay on screen, no longer confirmed.
fn not_live(core: &Core, key: &ChatKey) {
    core.with(|state| {
        if let Some((entry, changes)) = state.chat(key)
            && entry.status != SyncStatus::Deleted
        {
            let status = if entry.data.is_some() {
                SyncStatus::Cached
            } else {
                SyncStatus::Empty
            };
            entry.set_status(status, changes);
        }
    });
}

async fn save_after_changes(core: &Rc<Core>, key: &ChatKey, changed: &Notify) {
    if core.settings.cache_dir.is_none() {
        return std::future::pending().await;
    }
    loop {
        changed.notified().await;
        tokio::time::sleep(SAVE_EVERY).await;
        crate::cache::save_chat(core, key).await;
    }
}

async fn follow_sessions(
    core: &Rc<Core>,
    key: &ChatKey,
    sessions: &mut Sessions,
    wake: &Notify,
    resubscribe: &Notify,
) {
    let mut ended = 0;
    let mut failures = 0;
    let mut whole = false;
    loop {
        // A chat being launched does not exist on the server yet.
        while core.with(|state| {
            state
                .servers
                .get(&key.server)
                .is_some_and(|server| server.launching.contains(&key.thread))
        }) {
            wake.notified().await;
        }
        let Some(session) = session_after(sessions, ended).await else {
            return;
        };
        let woken = resubscribe.notified();
        tokio::pin!(woken);
        woken.as_mut().enable();
        let outcome = tokio::select! {
            outcome = follow(core, key, &session, whole) => outcome,
            () = &mut woken => Outcome::Resubscribe,
            changed = sessions.changed() => {
                if changed.is_err() {
                    return;
                }
                Outcome::SessionEnded
            }
        };
        match outcome {
            Outcome::Resubscribe => {}
            Outcome::Resync => {
                whole = true;
                let resyncs = core.with(|state| {
                    let (entry, _) = state.chat(key)?;
                    entry.delta_resyncs += 1;
                    Some(entry.delta_resyncs)
                });
                if let Some(resyncs) = resyncs
                    && resyncs > MAX_DELTA_RESYNCS
                {
                    tokio::time::sleep(retry_delay(resyncs - MAX_DELTA_RESYNCS)).await;
                }
                continue;
            }
            Outcome::SessionEnded => {
                ended = session.generation;
                not_live(core, key);
            }
            Outcome::Failed(message) => {
                core.with(|state| {
                    if let Some((entry, changes)) = state.chat(key) {
                        entry.set_error(Some(message), changes);
                    }
                });
                tokio::select! {
                    () = tokio::time::sleep(retry_delay(failures)) => {}
                    () = resubscribe.notified() => {}
                    () = wake.notified() => {}
                }
                failures += 1;
                continue;
            }
            Outcome::Deleted => {
                core.with(|state| {
                    if let Some((entry, changes)) = state.chat(key) {
                        entry.data = None;
                        entry.has_more_history = false;
                        entry.cursor = None;
                        entry.set_status(SyncStatus::Deleted, changes);
                        changes.reset = true;
                    }
                });
                crate::cache::remove_chat(core, key).await;
                return;
            }
        }
        failures = 0;
        whole = false;
    }
}

async fn follow(core: &Rc<Core>, key: &ChatKey, session: &Session, whole: bool) -> Outcome {
    let Some((after, deltas)) = core.with(|state| {
        let (entry, changes) = state.chat(key)?;
        if entry.status != SyncStatus::Live {
            entry.set_status(SyncStatus::Synchronizing, changes);
        }
        let after = (entry.data.is_some() && !whole).then_some(entry.sequence);
        Some((after, entry.delta_resyncs < MAX_DELTA_RESYNCS))
    }) else {
        return Outcome::SessionEnded;
    };
    let mut input = serde_json::json!({
        "threadId": &*key.thread,
        "requestCompletionMarker": true,
        "acceptBoundedSnapshot": true,
        "acceptCompactIds": true,
        "acceptPrunedOffWindowMessages": true,
    });
    if deltas {
        input["acceptTextDeltas"] = true.into();
    }
    if let Some(after) = after {
        input["afterSequence"] = after.into();
    }
    let subscribed = session
        .client
        .subscribe(
            methods::SubscribeThread::METHOD.name(),
            &input,
            Acks::Batched,
        )
        .await;
    let mut items = match subscribed {
        Ok(items) => items,
        Err(error) => return failed(&error, after.is_some()),
    };
    // Catching up is applied in one piece, so the screen does not replay it.
    let mut held: Option<Vec<Item>> = after.map(|_| Vec::new());
    loop {
        let chunk = match items.next_chunk().await {
            Some(Ok(chunk)) => chunk,
            Some(Err(error)) => return failed(&error, after.is_some()),
            None => return Outcome::Failed(SYNC_ERROR.to_owned()),
        };
        let mut batch = Vec::with_capacity(chunk.len());
        for raw in chunk {
            let Ok(item) = vanish_contracts::json::from_str::<Item>(raw.get()) else {
                return Outcome::Failed(SYNC_ERROR.to_owned());
            };
            match item {
                Item::Synchronized(_) => {
                    batch.append(&mut held.take().unwrap_or_default());
                    batch.push(item);
                }
                Item::Snapshot(_) => {
                    // A new snapshot replaces everything kept back.
                    held = None;
                    batch.clear();
                    batch.push(item);
                }
                item => match &mut held {
                    Some(held) if held.len() < MAX_HELD => held.push(item),
                    Some(full) => {
                        batch.append(full);
                        batch.push(item);
                        held = None;
                    }
                    None => batch.push(item),
                },
            }
        }
        if batch.is_empty() {
            continue;
        }
        let flow = core.with(|state| {
            let flow = apply_batch(state, key, session, batch)?;
            prune_pending(state, key);
            Some(flow)
        });
        match flow {
            None => return Outcome::SessionEnded,
            Some(Flow::Continue) => {}
            Some(Flow::Resync) => return Outcome::Resync,
            Some(Flow::Deleted) => return Outcome::Deleted,
        }
    }
}

fn failed(error: &CallError, resuming: bool) -> Outcome {
    match error {
        CallError::Disconnected(_) => Outcome::SessionEnded,
        // A defect while resuming may be the resume itself; the whole chat avoids it.
        CallError::Failed(causes)
            if resuming
                && causes
                    .iter()
                    .any(|cause| matches!(cause, vanish_rpc::Cause::Die { .. })) =>
        {
            Outcome::Resync
        }
        other => Outcome::Failed(
            refusal::<methods::SubscribeThread>(other)
                .map_or_else(|| SYNC_ERROR.to_owned(), |refusal| refusal.message),
        ),
    }
}

fn deletes(event: &Event) -> bool {
    matches!(event, Event::ThreadArchived(event) if event.r#type == ThreadEventType::ThreadDeleted)
}

/// An old socket can still have a buffered completion marker when its route changes.
fn apply_batch(
    state: &mut State,
    key: &ChatKey,
    session: &Session,
    batch: Vec<Item>,
) -> Option<Flow> {
    let server = state.servers.get_mut(&key.server)?;
    if !server.is_current(session) {
        return None;
    }
    let entry = server.chats.get_mut(&key.thread)?;
    let changes = state.changes.chat(key);
    for item in batch {
        match apply_item(entry, item, changes) {
            Flow::Continue => {}
            flow => return Some(flow),
        }
    }
    Some(Flow::Continue)
}

fn apply_item(entry: &mut ChatEntry, item: Item, changes: &mut ChatChanges) -> Flow {
    let window = entry.window();
    let sequence = match &item {
        Item::Synchronized(_) => {
            entry.set_status(SyncStatus::Live, changes);
            entry.set_error(None, changes);
            return Flow::Continue;
        }
        Item::Snapshot(_) => None,
        Item::Event(event) => Some(event.sequence),
        Item::TextDelta(delta) => Some(delta.sequence),
        Item::TextDelta2(delta) => Some(delta.sequence),
        Item::TextDelta3(delta) => Some(delta.sequence),
        Item::UnknownEvent(event) => Some(event.sequence),
    };
    if let Some(sequence) = sequence {
        // Each event applies once, however often the stream repeats it.
        if entry.data.is_none() || sequence <= entry.sequence {
            return Flow::Continue;
        }
        entry.sequence = sequence;
    }
    entry.unsaved = true;
    entry.cached_bytes = 0;
    entry.changed.notify_one();
    match item {
        Item::Snapshot(snapshot) => {
            if snapshot.projection.thread.deleted_at.is_some() {
                return Flow::Deleted;
            }
            entry.sequence = snapshot.snapshot_sequence;
            entry.snapshot += 1;
            entry.cursor = snapshot.history_cursor.flatten();
            entry.has_more_history = snapshot.has_more_history.unwrap_or(false);
            entry.latest_local_turn_ordinal = snapshot.latest_local_turn_ordinal.flatten();
            entry.expanded = false;
            entry.loading_history = false;
            entry.history = None;
            entry.history_error = None;
            entry.lengths.clear();
            entry.data = Some(Arc::new(ChatData::from_projection(snapshot.projection)));
            *changes = ChatChanges::reset();
            Flow::Continue
        }
        Item::Event(event) => {
            if deletes(&event.event) {
                return Flow::Deleted;
            }
            if let Some(data) = &mut entry.data {
                apply::event(Arc::make_mut(data), event.event, window, changes);
            }
            Flow::Continue
        }
        item @ (Item::TextDelta(_) | Item::TextDelta2(_) | Item::TextDelta3(_)) => {
            let Some(data) = &mut entry.data else {
                return Flow::Continue;
            };
            match apply::delta(
                Arc::make_mut(data),
                &item,
                &mut entry.lengths,
                window,
                changes,
            ) {
                Ok(()) => Flow::Continue,
                Err(apply::Mismatch) => Flow::Resync,
            }
        }
        Item::Synchronized(_) | Item::UnknownEvent(_) => Flow::Continue,
    }
}

/// Takes the chat from disk: records as they were, with rows recomputed.
pub(crate) fn restored(data: &mut ChatData) {
    visibility::recompute(data, Some(None));
}

/// Whether a cached chat cannot be resumed from where it was.
pub(crate) fn needs_snapshot(data: &ChatData) -> bool {
    use vanish_contracts::OrchestrationV2TurnItemStatus as Status;
    data.subagents.values().any(|agent| {
        matches!(
            agent.status,
            Status::Pending | Status::Running | Status::Waiting
        )
    }) || data.runtime_requests.values().any(|request| {
        use vanish_contracts::OrchestrationV2PendingRuntimeRequestSummaryKind as Kind;
        use vanish_contracts::OrchestrationV2RuntimeRequestStatus as Request;
        request.kind == Kind::UserInput
            && request.status == Request::Pending
            && !data.turn_items.values().any(|item| {
                matches!(&**item, TurnItem::UserInputRequest(card) if card.request_id == request.id)
            })
    })
}

/// How far back to load.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum History {
    /// One page more.
    Page,
    /// Up to an entry: a message by its own id, everything else by its item's.
    Entry(String),
    /// All of it.
    Start,
}

impl History {
    /// Whether more pages must follow this one.
    fn goes_on(&self, page: &vanish_contracts::OrchestrationV2ThreadHistoryPage) -> bool {
        page.has_more_history
            && match self {
                Self::Page => false,
                Self::Entry(id) => !page.items.iter().any(|row| {
                    row.item.id() == id || history::message_id(&row.item) == Some(id.as_str())
                }),
                Self::Start => true,
            }
    }
}

pub(crate) fn load_earlier(core: &Rc<Core>, key: &ChatKey, until: History) {
    let request = core.with(|state| {
        let target = state.servers.get(&key.server)?.target.clone();
        let (entry, changes) = state.chat(key)?;
        if entry.loading_history || !entry.has_more_history || entry.data.is_none() {
            return None;
        }
        let cursor = entry.cursor.clone()?;
        entry.loading_history = true;
        entry.history_error = None;
        changes.status = true;
        Some((target, cursor, entry.snapshot))
    });
    let Some((target, cursor, snapshot)) = request else {
        return;
    };
    let task = {
        let core = core.clone();
        let key = key.clone();
        async move {
            let mut pages = Vec::new();
            let mut next = Some(cursor.clone());
            // All of them at once, so that the rows on screen move only one time.
            while let Some(from) = next.take() {
                let Some(page) = fetch_page(&target, &key.thread, &from, &until).await else {
                    pages.clear();
                    break;
                };
                if until.goes_on(&page) {
                    next = page.next_cursor.clone().filter(|next| *next != from);
                }
                pages.push(page);
            }
            core.with(|state| {
                let Some((entry, changes)) = state.chat(&key) else {
                    return;
                };
                if entry.snapshot != snapshot || entry.cursor.as_ref() != Some(&cursor) {
                    return;
                }
                entry.loading_history = false;
                changes.status = true;
                match (pages.last(), &mut entry.data) {
                    (Some(last), Some(data)) => {
                        entry.has_more_history = last.has_more_history;
                        entry.cursor = last.next_cursor.clone().filter(|_| last.has_more_history);
                        entry.expanded = true;
                        let data = Arc::make_mut(data);
                        history::merge(data, pages);
                        changes.timeline = true;
                        changes.activity = true;
                    }
                    _ => entry.history_error = Some(HISTORY_ERROR.to_owned()),
                }
                prune_pending(state, &key);
            });
        }
    };
    let task = Task::spawn(task);
    core.with(|state| {
        if let Some((entry, _)) = state.chat(key) {
            entry.history = Some(task);
        }
    });
}

async fn fetch_page(
    target: &crate::ServerTarget,
    thread: &Id,
    cursor: &str,
    until: &History,
) -> Option<vanish_contracts::OrchestrationV2ThreadHistoryPage> {
    let mut path = format!(
        "/api/orchestration/threads/{}/history?cursor={}",
        crate::http::encode(thread),
        crate::http::encode(cursor)
    );
    if let History::Entry(id) = until {
        path.push_str("&throughEntryId=");
        path.push_str(&crate::http::encode(id));
    }
    let headers = [(THREAD_PROTOCOL.0.to_owned(), THREAD_PROTOCOL.1.to_owned())];
    let body = tokio::time::timeout(HISTORY_TIMEOUT, crate::http::get(target, &path, &headers))
        .await
        .ok()?
        .ok()?;
    vanish_contracts::json::from_str(std::str::from_utf8(&body).ok()?).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn snapshot() -> Item {
        let mut projection: Value =
            serde_json::from_str(include_str!("../tests/fixtures/thread-projection.json")).unwrap();
        for message in projection["messages"].as_array_mut().unwrap() {
            if message["role"] == "assistant" {
                message["text"] = "".into();
                message["streaming"] = true.into();
            }
        }
        for item in projection["turnItems"].as_array_mut().unwrap() {
            if item["type"] == "assistant_message" {
                item["text"] = "".into();
                item["streaming"] = true.into();
                item["status"] = "running".into();
            }
        }
        serde_json::from_value(json!({
            "kind": "snapshot", "snapshotSequence": 1, "projection": projection,
        }))
        .unwrap()
    }

    fn answer(
        data: &ChatData,
        index: usize,
    ) -> &vanish_contracts::OrchestrationV2TurnItemAssistantMessage {
        data.timeline()
            .rev()
            .filter_map(|(_, item)| match item {
                TurnItem::AssistantMessage(answer) => Some(answer),
                _ => None,
            })
            .nth(index)
            .unwrap()
    }

    fn append(
        entry: &mut ChatEntry,
        index: usize,
        sequence: u64,
        offset: usize,
        chunk: &str,
        done: bool,
    ) -> Flow {
        let data = entry.data.as_ref().unwrap();
        let to = answer(data, index);
        let mut delta = json!({
            "kind": "text-delta", "sequence": sequence, "target": "message",
            "id": to.message_id, "mirrorItemId": to.id, "offset": offset,
            "chunk": chunk, "occurredAt": data.updated_at,
        });
        if done {
            delta["done"] = true.into();
        }
        apply_item(
            entry,
            serde_json::from_value(delta).unwrap(),
            &mut ChatChanges::default(),
        )
    }

    #[test]
    fn held_snapshots_survive_interleaved_answers_and_completion() {
        let mut entry = ChatEntry::default();
        apply_item(&mut entry, snapshot(), &mut ChatChanges::default());
        let old = entry.data.clone().unwrap();
        assert!(matches!(
            append(&mut entry, 0, 2, 0, "A", false),
            Flow::Continue
        ));
        let first = entry.data.clone().unwrap();
        assert!(old.messages.shares_index(&first.messages));
        assert!(old.turn_items.shares_index(&first.turn_items));
        assert!(matches!(
            append(&mut entry, 0, 3, 1, "B", false),
            Flow::Continue
        ));
        let second = entry.data.clone().unwrap();
        assert!(first.turn_items.shares_index(&second.turn_items));
        assert!(matches!(
            append(&mut entry, 1, 4, 0, "other", false),
            Flow::Continue
        ));
        assert!(matches!(
            append(&mut entry, 0, 5, 2, "C", true),
            Flow::Continue
        ));
        let latest = entry.data.as_ref().unwrap();
        assert_eq!(answer(latest, 1).text, "other");
        assert!(!answer(latest, 0).streaming);
        for (chat, expected) in [(&old, ""), (&first, "A"), (&second, "AB"), (latest, "ABC")] {
            let item = answer(chat, 0);
            assert_eq!(item.text, expected);
            assert_eq!(chat.messages[item.message_id.as_str()].text, expected);
            let restored = ChatData::from_projection(chat.to_projection());
            assert_eq!(answer(&restored, 0).text, expected);
            assert_eq!(restored.messages[item.message_id.as_str()].text, expected);
        }
    }

    #[test]
    fn repeated_deltas_are_ignored_and_a_snapshot_replaces_a_mismatched_stream() {
        let mut entry = ChatEntry::default();
        apply_item(&mut entry, snapshot(), &mut ChatChanges::default());
        let old = entry.data.clone().unwrap();
        assert!(matches!(
            append(&mut entry, 0, 2, 0, "😀", false),
            Flow::Continue
        ));
        let published = entry.data.clone().unwrap();
        assert!(matches!(
            append(&mut entry, 0, 2, 0, "😀", false),
            Flow::Continue
        ));
        assert!(matches!(
            append(&mut entry, 0, 3, 1, "bad", false),
            Flow::Resync
        ));
        let mut changes = ChatChanges::default();
        apply_item(&mut entry, snapshot(), &mut changes);
        assert!(changes.reset);
        assert!(matches!(
            append(&mut entry, 0, 2, 0, "new", false),
            Flow::Continue
        ));
        assert_eq!(answer(&old, 0).text, "");
        assert_eq!(answer(&published, 0).text, "😀");
        assert_eq!(answer(entry.data.as_ref().unwrap(), 0).text, "new");
    }
}
