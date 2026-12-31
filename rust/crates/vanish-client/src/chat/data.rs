//! One opened chat, each record stored once.
//!
//! Snapshots share the records and their ordered maps. While an answer streams, they
//! also share the unchanged index of its messages and turn items.

use std::sync::Arc;

use indexmap::IndexMap;
use vanish_contracts as contracts;
use vanish_contracts::{
    DateTimeUtc, OrchestrationV2ProjectedTurnItem,
    OrchestrationV2ProjectedTurnItemVisibility as Visibility,
    OrchestrationV2ThreadProjection as Projection,
};

use super::items::{TurnItem, TurnItemExt, from_projected, to_projected};
use crate::Id;

pub type Thread = contracts::OrchestrationV2AppThread;
pub type Run = contracts::OrchestrationV2Run;
pub type RunAttempt = contracts::OrchestrationV2RunAttempt;
pub type ExecutionNode = contracts::OrchestrationV2ExecutionNode;
pub type Subagent = contracts::OrchestrationV2Subagent;
pub type ProviderSession = contracts::OrchestrationV2ProviderSession;
pub type ProviderThread = contracts::OrchestrationV2ProviderThread;
pub type ProviderTurn = contracts::OrchestrationV2ProviderTurn;
pub type RuntimeRequest = contracts::OrchestrationV2RuntimeRequest;
pub type Message = contracts::OrchestrationV2ConversationMessage;
pub type Plan = contracts::OrchestrationV2PlanArtifact;
pub type CheckpointScope = contracts::OrchestrationV2CheckpointScope;
pub type Checkpoint = contracts::OrchestrationV2Checkpoint;
pub type ContextHandoff = contracts::OrchestrationV2ContextHandoff;
pub type ContextTransfer = contracts::OrchestrationV2ContextTransfer;

/// Records by id, in the order the server holds them.
pub type Records<T> = Arc<IndexMap<Id, Arc<T>>>;

/// A stream usually changes the same record for many frames. Keep that replacement
/// beside the shared map until another record changes or the stream ends.
#[derive(Debug, Clone)]
pub struct Streamed<T> {
    records: Records<T>,
    active: Option<(Id, Arc<T>)>,
}

impl<T> Streamed<T> {
    fn new(records: Records<T>) -> Self {
        Self {
            records,
            active: None,
        }
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.records.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.records.is_empty()
    }

    #[must_use]
    pub fn contains_key(&self, id: &str) -> bool {
        self.records.contains_key(id)
    }

    fn replacement(&self, id: &str) -> Option<&Arc<T>> {
        self.active
            .as_ref()
            .filter(|(key, _)| &**key == id)
            .map(|(_, value)| value)
    }

    #[must_use]
    pub fn get(&self, id: &str) -> Option<&Arc<T>> {
        self.replacement(id).or_else(|| self.records.get(id))
    }

    pub(super) fn get_key_value(&self, id: &str) -> Option<(&Id, &Arc<T>)> {
        let (key, value) = self.records.get_key_value(id)?;
        Some((key, self.replacement(id).unwrap_or(value)))
    }

    pub fn iter(&self) -> impl DoubleEndedIterator<Item = (&Id, &Arc<T>)> + ExactSizeIterator {
        self.records
            .iter()
            .map(move |(id, value)| (id, self.replacement(id).unwrap_or(value)))
    }

    pub fn values(&self) -> impl DoubleEndedIterator<Item = &Arc<T>> + ExactSizeIterator {
        self.iter().map(|(_, value)| value)
    }

    pub(super) fn merged(&mut self) -> &mut Records<T> {
        if let Some((id, value)) = self.active.take() {
            Arc::make_mut(&mut self.records).insert(id, value);
        }
        &mut self.records
    }

    pub(super) fn streaming_mut(&mut self, id: &Id, done: bool) -> Option<&mut Arc<T>> {
        if done
            || Arc::strong_count(&self.records) == 1
            || self.active.as_ref().is_some_and(|(key, _)| key != id)
        {
            return Arc::make_mut(self.merged()).get_mut(id);
        }
        if self.active.is_none() {
            self.active = Some((id.clone(), self.records.get(id)?.clone()));
        }
        self.active.as_mut().map(|(_, value)| value)
    }

    #[cfg(test)]
    pub(crate) fn shares_index(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.records, &other.records)
    }
}

impl<T, K: AsRef<str> + ?Sized> std::ops::Index<&K> for Streamed<T> {
    type Output = Arc<T>;

    fn index(&self, id: &K) -> &Self::Output {
        let id = id.as_ref();
        self.replacement(id).unwrap_or_else(|| &self.records[id])
    }
}

pub(crate) trait Keyed {
    fn key(&self) -> &str;
}

macro_rules! keyed {
    ($($kind:ty),*) => {
        $(impl Keyed for $kind {
            fn key(&self) -> &str {
                self.id.as_str()
            }
        })*
    };
}
keyed!(
    Run,
    RunAttempt,
    ExecutionNode,
    Subagent,
    ProviderSession,
    ProviderThread,
    ProviderTurn,
    RuntimeRequest,
    Message,
    CheckpointScope,
    Checkpoint,
    ContextHandoff,
    ContextTransfer
);

impl Keyed for Plan {
    fn key(&self) -> &str {
        match self {
            Self::ProposedPlan(plan) => plan.id.as_str(),
            Self::TodoList(plan) => plan.id.as_str(),
        }
    }
}

impl Keyed for TurnItem {
    fn key(&self) -> &str {
        self.id()
    }
}

/// One visible row of the timeline.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Row {
    pub visibility: Visibility,
    pub source_thread: Id,
    pub item_id: Id,
    /// Set for a row inherited from another thread; a local row's item is in `turn_items`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    inherited: Option<Arc<TurnItem>>,
}

#[derive(Debug, Clone)]
pub struct ChatData {
    pub thread: Arc<Thread>,
    pub updated_at: DateTimeUtc,
    pub runs: Records<Run>,
    pub attempts: Records<RunAttempt>,
    pub nodes: Records<ExecutionNode>,
    pub subagents: Records<Subagent>,
    pub provider_sessions: Records<ProviderSession>,
    pub provider_threads: Records<ProviderThread>,
    pub provider_turns: Records<ProviderTurn>,
    pub runtime_requests: Records<RuntimeRequest>,
    pub messages: Streamed<Message>,
    pub plans: Records<Plan>,
    pub turn_items: Streamed<TurnItem>,
    pub checkpoint_scopes: Records<CheckpointScope>,
    pub checkpoints: Records<Checkpoint>,
    pub context_handoffs: Records<ContextHandoff>,
    pub context_transfers: Records<ContextTransfer>,
    pub rows: Arc<Vec<Row>>,
}

fn records<T: Keyed>(values: Vec<T>) -> Records<T> {
    Arc::new(
        values
            .into_iter()
            .map(|value| (Id::from(value.key()), Arc::new(value)))
            .collect(),
    )
}

fn values<T: Clone>(records: &Records<T>) -> Vec<T> {
    records.values().map(|value| T::clone(value)).collect()
}

/// Adds or replaces one record, returning its id.
pub(crate) fn upsert<T: Keyed + Clone>(records: &mut Records<T>, value: T) -> Id {
    let map = Arc::make_mut(records);
    if let Some((id, _)) = map.get_key_value(value.key()) {
        let id = id.clone();
        map.insert(id.clone(), Arc::new(value));
        id
    } else {
        let id = Id::from(value.key());
        map.insert(id.clone(), Arc::new(value));
        id
    }
}

impl ChatData {
    #[must_use]
    pub fn from_projection(projection: Projection) -> Self {
        let thread_id = projection.thread.id.clone();
        let mut turn_items = records(
            projection
                .turn_items
                .into_iter()
                .map(from_projected)
                .collect(),
        );
        let rows = projection
            .visible_turn_items
            .into_iter()
            .map(|row| {
                let item_id = Id::from(row.source_item_id.as_str());
                let local = row.source_thread_id == thread_id;
                let inherited = if local {
                    if !turn_items.contains_key(&*item_id) {
                        Arc::make_mut(&mut turn_items).insert(item_id.clone(), Arc::new(row.item));
                    }
                    None
                } else {
                    Some(Arc::new(row.item))
                };
                Row {
                    visibility: row.visibility,
                    source_thread: row.source_thread_id.as_str().into(),
                    item_id,
                    inherited,
                }
            })
            .collect();
        Self {
            thread: Arc::new(projection.thread),
            updated_at: projection.updated_at,
            runs: records(projection.runs),
            attempts: records(projection.attempts),
            nodes: records(projection.nodes),
            subagents: records(projection.subagents),
            provider_sessions: records(projection.provider_sessions),
            provider_threads: records(projection.provider_threads),
            provider_turns: records(projection.provider_turns),
            runtime_requests: records(projection.runtime_requests),
            messages: Streamed::new(records(projection.messages)),
            plans: records(projection.plans),
            turn_items: Streamed::new(turn_items),
            checkpoint_scopes: records(projection.checkpoint_scopes),
            checkpoints: records(projection.checkpoints),
            context_handoffs: records(projection.context_handoffs),
            context_transfers: records(projection.context_transfers),
            rows: Arc::new(rows),
        }
    }

    #[must_use]
    pub fn row_item<'a>(&'a self, row: &'a Row) -> Option<&'a TurnItem> {
        row.inherited
            .as_deref()
            .or_else(|| self.turn_items.get(&row.item_id).map(Arc::as_ref))
    }

    /// The visible rows with their items, oldest first.
    pub fn timeline(&self) -> impl DoubleEndedIterator<Item = (&Row, &TurnItem)> {
        self.rows
            .iter()
            .filter_map(|row| Some((row, self.row_item(row)?)))
    }

    pub(crate) fn local_row(&self, item: &TurnItem) -> Row {
        Row {
            visibility: Visibility::Local,
            source_thread: item.thread_id().into(),
            item_id: item.id().into(),
            inherited: None,
        }
    }

    pub(crate) fn history_row(
        &self,
        row: OrchestrationV2ProjectedTurnItem,
    ) -> (Row, Arc<TurnItem>) {
        let local = row.source_thread_id == self.thread.id;
        let item = Arc::new(row.item);
        let row = Row {
            visibility: row.visibility,
            source_thread: row.source_thread_id.as_str().into(),
            item_id: row.source_item_id.as_str().into(),
            inherited: (!local).then(|| item.clone()),
        };
        (row, item)
    }

    /// A broken reference would change the timeline while keeping its resume cursor.
    pub(crate) fn restore_rows(&mut self, rows: Arc<Vec<Row>>) -> Option<()> {
        for row in rows.iter() {
            let local = row.source_thread.as_ref() == self.thread.id.as_str();
            if local == row.inherited.is_some() || self.row_item(row)?.id() != &*row.item_id {
                return None;
            }
        }
        self.rows = rows;
        Some(())
    }

    /// The same chat in the shape the server and `vanish-contracts` use. Copies every record.
    #[must_use]
    pub fn to_projection(&self) -> Projection {
        let visible_turn_items = self
            .timeline()
            .enumerate()
            .filter_map(|(position, (row, item))| {
                Some(OrchestrationV2ProjectedTurnItem {
                    position: position as u64,
                    visibility: row.visibility,
                    source_thread_id: contracts::ThreadId::new(&*row.source_thread).ok()?,
                    source_item_id: contracts::TurnItemId::new(&*row.item_id).ok()?,
                    item: item.clone(),
                })
            })
            .collect();
        Projection {
            visible_turn_items,
            ..self.records_for_cache()
        }
    }

    /// The cache stores the ordered rows separately so a local item's body occurs only once.
    pub(crate) fn records_for_cache(&self) -> Projection {
        Projection {
            thread: Thread::clone(&self.thread),
            runs: values(&self.runs),
            attempts: values(&self.attempts),
            nodes: values(&self.nodes),
            subagents: values(&self.subagents),
            provider_sessions: values(&self.provider_sessions),
            provider_threads: values(&self.provider_threads),
            provider_turns: values(&self.provider_turns),
            runtime_requests: values(&self.runtime_requests),
            messages: self
                .messages
                .values()
                .map(|message| Message::clone(message))
                .collect(),
            plans: values(&self.plans),
            turn_items: self
                .turn_items
                .values()
                .map(|item| to_projected(TurnItem::clone(item)))
                .collect(),
            checkpoint_scopes: values(&self.checkpoint_scopes),
            checkpoints: values(&self.checkpoints),
            context_handoffs: values(&self.context_handoffs),
            context_transfers: values(&self.context_transfers),
            visible_turn_items: Vec::new(),
            updated_at: self.updated_at,
        }
    }
}
