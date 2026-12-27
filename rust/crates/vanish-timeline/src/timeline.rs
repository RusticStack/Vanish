//! The stateful list: items go in, rows and the changes to them come out.

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::sync::Arc;

use jiff::tz::TimeZone;
use vanish_contracts::{
    OrchestrationV2ProjectedTurnItem as ProjectedItem, OrchestrationV2ThreadProjection,
    OrchestrationV2TurnItem as TurnItem, WorktreeSetupSnapshot,
};

use crate::entry::{self, Attempt, Derived, Entry, Kind};
use crate::input::{ChatContext, ClientState, Settings, ToolCallVisibility, View};
use crate::item::head;
use crate::row::{Role, Row, RowKind, Source, Text, WorkEntry, WorkingRow, WorktreeSetupRow};
use crate::rows::{self, Built, Chat};
use crate::state::{self, BackgroundTask, RunState, Working};
use crate::text::wire;
use crate::time;
use crate::work::Paths;

const WORKTREE_KEY: &str = "worktree-setup-row";

#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum TimelineError {
    #[error("unknown time zone: {0}")]
    UnknownTimeZone(String),
}

/// What changed in [`Timeline::rows`]. Delete `removed` (old indices, from the
/// back), insert at `inserted` (new indices, in order), then replace `changed`
/// (new indices).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Update {
    pub removed: Vec<usize>,
    pub inserted: Vec<usize>,
    pub changed: Vec<usize>,
    /// The index of a message whose text only grew by the appended chunk.
    pub appended: Option<usize>,
}

impl Update {
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.removed.is_empty() && self.inserted.is_empty() && self.changed.is_empty()
    }
}

/// Where a rewind goes back to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RewindTarget {
    pub scope: String,
    pub checkpoint: String,
    /// What goes back on disk too, when it is wanted.
    pub files: Option<RewindFiles>,
}

/// What a rewind can bring back on disk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RewindFiles {
    /// Every file of the chat's own worktree.
    All,
    /// The repositories of a task folder. The project folder linked into it has no snapshot.
    Repositories,
}

/// The fold that hides an item, to open it for a search hit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FoldRef {
    /// Add to [`View::expanded_run_ids`].
    Turn(Text),
    /// Add to [`View::expanded_attempt_ids`].
    Attempt(Text),
}

struct Slot {
    source: Source,
    derived: Derived,
    /// The message id for a message, else the item id.
    id: Text,
}

impl Slot {
    fn new(source: Source, paths: Paths<'_>) -> Self {
        let id = match &source.item {
            TurnItem::UserMessage(v) => v.message_id.as_str(),
            TurnItem::AssistantMessage(v) => v.message_id.as_str(),
            item => head(item).id,
        };
        Self {
            id: id.into(),
            derived: entry::derive(&source, paths),
            source,
        }
    }
}

/// The rows of a stretch of the chat that nothing later can change.
struct Segment {
    entries: Vec<Entry>,
    key: SegmentKey,
    built: Built,
    /// An entry was changed in place, and `built` still holds its rows from before.
    outdated: bool,
}

#[derive(Debug, Clone, PartialEq)]
struct SegmentKey {
    epoch: u64,
    is_tail: bool,
    setup_owns_slot: bool,
    /// The latest run and the chat's activity, where the segment depends on them.
    state: Option<RunState>,
}

struct AttemptKey {
    id: Text,
    root_node_id: Text,
    run_id: Text,
    superseded: bool,
    completed_at: Option<i64>,
}

struct NodeKey {
    id: Text,
    root_node_id: Text,
    parent_node_id: Option<Text>,
}

#[derive(Default)]
struct AttemptIndex {
    attempt_keys: Vec<AttemptKey>,
    node_keys: Vec<NodeKey>,
    node_pos: HashMap<Text, usize>,
    by_root: HashMap<Text, Arc<Attempt>>,
    initialized: bool,
}

impl AttemptIndex {
    fn matches(
        &self,
        nodes: &[vanish_contracts::OrchestrationV2ExecutionNode],
        attempts: &[vanish_contracts::OrchestrationV2RunAttempt],
    ) -> bool {
        self.initialized
            && self.attempt_keys.len() == attempts.len()
            && self.node_keys.len() == nodes.len()
            && self.attempt_keys.iter().zip(attempts).all(|(k, a)| {
                &*k.id == a.id.as_str()
                    && &*k.root_node_id == a.root_node_id.as_str()
                    && &*k.run_id == a.run_id.as_str()
                    && k.superseded == (wire(&a.status) == "superseded")
                    && k.completed_at == a.completed_at.map(|at| at.epoch_millis())
            })
            && self.node_keys.iter().zip(nodes).all(|(k, n)| {
                &*k.id == n.id.as_str()
                    && &*k.root_node_id == n.root_node_id.as_str()
                    && k.parent_node_id.as_deref() == n.parent_node_id.as_ref().map(|p| p.as_str())
            })
    }

    fn rebuild(
        &mut self,
        nodes: &[vanish_contracts::OrchestrationV2ExecutionNode],
        attempts: &[vanish_contracts::OrchestrationV2RunAttempt],
    ) {
        self.attempt_keys.clear();
        self.attempt_keys.reserve(attempts.len());
        self.by_root.clear();
        self.by_root.reserve(attempts.len());
        for attempt in attempts {
            let id: Text = attempt.id.as_str().into();
            let root: Text = attempt.root_node_id.as_str().into();
            let run_id: Text = attempt.run_id.as_str().into();
            let superseded = wire(&attempt.status) == "superseded";
            let completed_at = attempt.completed_at.map(|at| at.epoch_millis());
            self.by_root.insert(
                Arc::clone(&root),
                Arc::new(Attempt {
                    id: Arc::clone(&id),
                    run_id: Arc::clone(&run_id),
                    superseded,
                    completed_at,
                }),
            );
            self.attempt_keys.push(AttemptKey {
                id,
                root_node_id: root,
                run_id,
                superseded,
                completed_at,
            });
        }
        self.node_keys.clear();
        self.node_keys.reserve(nodes.len());
        self.node_pos.clear();
        self.node_pos.reserve(nodes.len());
        for (idx, node) in nodes.iter().enumerate() {
            let id: Text = node.id.as_str().into();
            let root: Text = node.root_node_id.as_str().into();
            let parent: Option<Text> = node.parent_node_id.as_ref().map(|p| p.as_str().into());
            self.node_pos.insert(Arc::clone(&id), idx);
            self.node_keys.push(NodeKey {
                id,
                root_node_id: root,
                parent_node_id: parent,
            });
        }
        self.initialized = true;
    }

    fn attempt_of(
        &self,
        node_id: Option<&str>,
        run_id: Option<&str>,
        visited: &mut Vec<usize>,
    ) -> Option<Arc<Attempt>> {
        let (mut node_id, run_id) = (node_id?, run_id?);
        let of_run = |root: &str| {
            self.by_root
                .get(root)
                .filter(|attempt| &*attempt.run_id == run_id)
                .cloned()
        };
        // Most items sit on their attempt's own node.
        if let Some(found) = of_run(node_id) {
            return Some(found);
        }
        visited.clear();
        loop {
            let &pos = self.node_pos.get(node_id)?;
            if visited.contains(&pos) {
                return None;
            }
            visited.push(pos);
            let node = &self.node_keys[pos];
            if let Some(found) = of_run(&node.root_node_id) {
                return Some(found);
            }
            node_id = node.parent_node_id.as_deref()?;
        }
    }
}

pub struct Timeline {
    settings: Settings,
    zone: TimeZone,
    context: ChatContext,
    client: ClientState,
    view: View,
    slots: Vec<Slot>,
    slot_of: HashMap<String, usize>,
    /// Entries in chat order, without the steers that wait at the end.
    entries: Vec<Entry>,
    steers: Vec<Entry>,
    state: RunState,
    pending_approvals: HashSet<String>,
    /// Bumped when something every segment reads changes.
    epoch: u64,
    segments: Vec<Segment>,
    rows: Vec<Arc<Row>>,
    pass: Pass,
    /// Snapshot of `rows` before the first in-batch mutation, taken lazily.
    batch_before: Option<Vec<Arc<Row>>>,
    attempts: AttemptIndex,
    attempts_dirty: bool,
    entries_dirty: bool,
    /// Earliest entry index modified since `segments` was last built (`usize::MAX` if none).
    tail_dirty_from: usize,
    /// Entry index where the last segment begins.
    tail_entry_start: usize,
    has_folded_answers: bool,
    last_unsettled: Option<Text>,
    last_latest_id: Option<Text>,
    last_runless_active: bool,
    state_in_earlier_segment: bool,
    /// Reusable empty item used to temporarily release internal `Arc` clones
    /// when appending to a uniquely owned streaming answer.
    placeholder: Option<Source>,
    revert_cache: state::RevertCache,
    revert_ctx_dirty: bool,
    revert_entries_dirty: bool,
}

/// Several changes told as one.
#[derive(Debug)]
#[must_use]
pub struct Batch(());

/// When a change walks the chat.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pass {
    /// At once.
    Now,
    /// At the end of the batch.
    Later,
    /// At the end of the batch, and something asked for it. The rows are behind until then.
    Due,
}

fn zone(name: &str) -> Result<TimeZone, TimelineError> {
    if name.is_empty() {
        return Ok(TimeZone::UTC);
    }
    TimeZone::get(name).map_err(|_| TimelineError::UnknownTimeZone(name.to_owned()))
}

impl Timeline {
    pub fn new(settings: Settings) -> Result<Self, TimelineError> {
        Ok(Self {
            zone: zone(&settings.time_zone)?,
            settings,
            context: ChatContext::default(),
            client: ClientState::default(),
            view: View::default(),
            slots: Vec::new(),
            slot_of: HashMap::new(),
            entries: Vec::new(),
            steers: Vec::new(),
            state: RunState::default(),
            pending_approvals: HashSet::new(),
            epoch: 0,
            segments: Vec::new(),
            rows: Vec::new(),
            pass: Pass::Now,
            batch_before: None,
            attempts: AttemptIndex::default(),
            attempts_dirty: true,
            entries_dirty: true,
            tail_dirty_from: usize::MAX,
            tail_entry_start: 0,
            has_folded_answers: false,
            last_unsettled: None,
            last_latest_id: None,
            last_runless_active: false,
            state_in_earlier_segment: false,
            placeholder: None,
            revert_cache: state::RevertCache::default(),
            revert_ctx_dirty: true,
            revert_entries_dirty: true,
        })
    }

    /// Until [`Timeline::finish`], changes share one walk over the chat instead of taking one each.
    /// The updates they return are empty and the rows may be behind.
    pub fn begin(&mut self) -> Batch {
        self.pass = Pass::Later;
        self.batch_before = None;
        Batch(())
    }

    /// Brings the rows up to date and says what all changes since [`Timeline::begin`] did.
    pub fn finish(&mut self, _batch: Batch) -> Update {
        let was = std::mem::replace(&mut self.pass, Pass::Now);
        let before = self.batch_before.take();
        if was == Pass::Due {
            let next = self.build_rows();
            let (rows, update) = diff(before.as_deref().unwrap_or(&self.rows), next);
            self.rows = rows;
            return update;
        }
        match before {
            Some(before) => {
                let (rows, update) = diff(&before, std::mem::take(&mut self.rows));
                self.rows = rows;
                update
            }
            None => Update::default(),
        }
    }

    fn snapshot_for_batch(&mut self) {
        if self.pass != Pass::Now && self.batch_before.is_none() {
            self.batch_before = Some(self.rows.clone());
        }
    }

    /// What a change returns: inside a batch only the end of it tells.
    fn told(&self, update: Update) -> Update {
        if self.pass == Pass::Now {
            update
        } else {
            Update::default()
        }
    }

    #[must_use]
    pub fn rows(&self) -> &[Arc<Row>] {
        &self.rows
    }

    /// How many items it holds.
    #[must_use]
    pub fn item_count(&self) -> usize {
        self.slots.len()
    }

    /// Everything it holds, in the chat's order.
    pub fn items(&self) -> impl Iterator<Item = &Source> {
        self.slots.iter().map(|slot| &slot.source)
    }

    /// An item it holds, by its source item id.
    #[must_use]
    pub fn item(&self, item_id: &str) -> Option<&Source> {
        Some(&self.slots[*self.slot_of.get(item_id)?].source)
    }

    /// The item a background task runs as.
    #[must_use]
    pub fn task_item(&self, task: &BackgroundTask) -> Option<&Source> {
        let mut sources = self.slots.iter().rev().map(|slot| &slot.source);
        sources.find(|source| state::runs_as(task, &source.item))
    }

    /// The newest subagent item of a child chat, or of one of the named tasks.
    #[must_use]
    pub fn subagent(&self, child: &str, tasks: &[&str]) -> Option<&Source> {
        let mut sources = self.slots.iter().rev().map(|slot| &slot.source);
        sources.find(|source| match &source.item {
            TurnItem::Subagent(agent) if tasks.is_empty() => agent
                .child_thread_id
                .as_ref()
                .is_some_and(|id| id.as_str() == child),
            TurnItem::Subagent(agent) => tasks.contains(&agent.subagent_id.as_str()),
            _ => false,
        })
    }

    /// The item find or a row calls `id`: a message by its own id, anything else by the item's.
    #[must_use]
    pub fn entry(&self, id: &str) -> Option<&Source> {
        Some(&self.slots[self.place(id)?].source)
    }

    fn place(&self, id: &str) -> Option<usize> {
        let by_item = self.slot_of.get(id).copied();
        by_item.or_else(|| self.slots.iter().rposition(|slot| *slot.id == *id))
    }

    /// Runs, sessions and the rest of what the rows are derived from.
    #[must_use]
    pub fn context(&self) -> &ChatContext {
        &self.context
    }

    /// What a rewind to a message's `revert_turn_count` restores.
    #[must_use]
    pub fn rewind_target(&self, turn: u64) -> Option<RewindTarget> {
        let checkpoint = state::revert_checkpoint(&self.context, turn)?;
        Some(RewindTarget {
            scope: checkpoint.scope_id.as_str().to_owned(),
            checkpoint: checkpoint.id.as_str().to_owned(),
            files: state::rewind_files(&self.context, checkpoint),
        })
    }

    /// Replaces the items and the context with a thread snapshot.
    pub fn load(&mut self, items: Vec<ProjectedItem>, context: ChatContext) -> Update {
        let paths = Paths {
            root: self.settings.workspace_root.as_deref(),
            windows_host: self.settings.windows_host,
        };
        let same_len = items.len() == self.slots.len();
        let shared = items.len().min(self.slots.len());
        let mut prefix = 0;
        while prefix < shared && *self.slots[prefix].source == items[prefix] {
            prefix += 1;
        }
        if same_len && prefix == items.len() {
            if self.context == context {
                return Update::default();
            }
            self.apply_context(context);
            return self.recompute();
        }
        let mut old: Vec<Option<Slot>> = self.slots.drain(prefix..).map(Some).collect();
        let mut order_changed = !same_len;
        let mut any_changed = !same_len;
        let mut slots = Vec::with_capacity(items.len());
        slots.append(&mut self.slots);
        for (offset, item) in items.into_iter().skip(prefix).enumerate() {
            let idx = prefix + offset;
            // An item that has not changed keeps its place in memory, so
            // its rows stay as they are and it is not held twice.
            let reused = self
                .slot_of
                .get(item.source_item_id.as_str())
                .and_then(|&at| {
                    let old_idx = at.checked_sub(prefix)?;
                    let slot = old.get_mut(old_idx)?.take_if(|slot| *slot.source == item)?;
                    if at != idx {
                        order_changed = true;
                    }
                    Some(slot)
                });
            let slot = match reused {
                Some(slot) => slot,
                None => {
                    any_changed = true;
                    if self.slot_of.get(item.source_item_id.as_str()).copied() != Some(idx) {
                        order_changed = true;
                    }
                    Slot::new(Arc::new(item), paths)
                }
            };
            slots.push(slot);
        }
        self.slots = slots;
        if order_changed {
            self.reindex();
        }
        let context_changed = self.context != context;
        if context_changed {
            self.apply_context(context);
        }
        if any_changed || order_changed {
            self.entries_dirty = true;
        }
        if !any_changed && !order_changed && !context_changed {
            return Update::default();
        }
        self.recompute()
    }

    pub fn load_projection(&mut self, projection: &OrchestrationV2ThreadProjection) -> Update {
        self.load(
            projection.visible_turn_items.clone(),
            ChatContext::from_projection(projection),
        )
    }

    /// Adds a turn item or replaces the one with the same source item id.
    pub fn upsert_item(&mut self, item: ProjectedItem) -> Update {
        if let Some(&at) = self.slot_of.get(item.source_item_id.as_str())
            && *self.slots[at].source == item
        {
            return Update::default();
        }
        let source = Arc::new(item);
        let slot = Slot::new(Arc::clone(&source), self.paths());
        let id = source.source_item_id.as_str();
        let existing = self.slot_of.get(id).copied().filter(|&at| {
            let old = &self.slots[at].source;
            old.source_thread_id == source.source_thread_id
                && old.visibility == source.visibility
                && head(&old.item).ordinal == head(&source.item).ordinal
        });
        if let Some(at) = existing {
            let old = std::mem::replace(&mut self.slots[at], slot);
            if self.pass != Pass::Due && self.changes_one_line(&old.source, at) {
                if let Some(update) = self.patch_live_work(&old, at) {
                    return self.told(update);
                }
                if let Some(update) = self.patch_entry(at) {
                    return self.told(update);
                }
            }
            self.entries_dirty = true;
        } else {
            let mut appended_tail = false;
            if let Some(&at) = self.slot_of.get(id) {
                self.slots.remove(at);
                self.reindex();
                self.entries_dirty = true;
            }
            let own = head(&source.item);
            let own = (own.ordinal, own.id);
            let at = self.slots.iter().position(|other| {
                let other_head = head(&other.source.item);
                wire(&other.source.visibility) == "local"
                    && (other_head.ordinal, other_head.id) > own
            });
            match at {
                Some(at) => {
                    self.slots.insert(at, slot);
                    self.reindex();
                    self.entries_dirty = true;
                }
                None => {
                    self.slot_of.insert(id.to_owned(), self.slots.len());
                    if !self.entries_dirty
                        && !self.attempts_dirty
                        && self.client.optimistic_messages.is_empty()
                        && (!self.has_folded_answers
                            || !matches!(&slot.source.item, TurnItem::UserMessage(_)))
                        && !matches!(
                            &slot.source.item,
                            TurnItem::UserInputRequest(v) if v.question_answer.is_some()
                        )
                    {
                        if let Some(kind) = entry_kind(&slot.derived) {
                            let h = head(&slot.source.item);
                            let mut visited = Vec::new();
                            let entry = Entry {
                                id: Arc::clone(&slot.id),
                                source: Arc::clone(&slot.source),
                                created_at: h.created_at(),
                                attempt: self.attempts.attempt_of(
                                    h.node_id,
                                    h.run_id,
                                    &mut visited,
                                ),
                                optimistic: false,
                                kind,
                            };
                            let waiting_steer = matches!(entry.kind, Kind::Message(_))
                                && entry.is_steer()
                                && wire(&h.status) == "pending"
                                && h.run_id == self.last_unsettled.as_deref();
                            if waiting_steer {
                                self.entries_dirty = true;
                            } else {
                                let affects_revert = matches!(entry.kind, Kind::Message(_))
                                    || entry.is_notification()
                                    || (wire(&entry.source.visibility) == "synthetic"
                                        && matches!(entry.item(), TurnItem::Fork(_)));
                                if affects_revert {
                                    self.revert_entries_dirty = true;
                                }
                                let pos = self.entries.len();
                                self.entries.push(entry);
                                self.tail_dirty_from = self.tail_dirty_from.min(pos);
                                appended_tail = true;
                            }
                        } else {
                            appended_tail = true;
                        }
                    }
                    self.slots.push(slot);
                }
            }
            if !appended_tail {
                self.entries_dirty = true;
            }
        }
        self.recompute()
    }

    /// Appends streamed text to an answer, a thought or a plan.
    pub fn append_text(&mut self, item_id: &str, chunk: &str) -> Update {
        let Some(&at) = self.slot_of.get(item_id) else {
            return Update::default();
        };
        if chunk.is_empty() {
            return Update::default();
        }
        if matches!(&self.slots[at].source.item, TurnItem::AssistantMessage(v) if v.streaming)
            && matches!(self.slots[at].derived, Derived::Message(_))
            && let Some(update) = self.try_append_answer_in_place(at, chunk)
        {
            return update;
        }
        if matches!(&self.slots[at].source.item, TurnItem::Reasoning(v) if !v.text.trim().is_empty())
            && matches!(self.slots[at].derived, Derived::Work(_))
            && let Some(update) = self.try_append_reasoning_in_place(at, chunk)
        {
            return update;
        }
        let paths = Paths {
            root: self.settings.workspace_root.as_deref(),
            windows_host: self.settings.windows_host,
        };
        let slot = &mut self.slots[at];
        let item = &mut Arc::make_mut(&mut slot.source).item;
        let streaming_answer = match item {
            TurnItem::AssistantMessage(v) => {
                v.text.push_str(chunk);
                v.streaming
            }
            TurnItem::Reasoning(v) => {
                v.text.push_str(chunk);
                false
            }
            TurnItem::ProposedPlan(v) => {
                v.markdown.push_str(chunk);
                false
            }
            _ => return Update::default(),
        };
        if streaming_answer && matches!(slot.derived, Derived::Message(_)) {
            let source = Arc::clone(&slot.source);
            if self.pass != Pass::Due
                && let Some(update) = self.patch_answer(&source)
            {
                return self.told(update);
            }
        } else {
            slot.derived = entry::derive(&slot.source, paths);
            if !streaming_answer
                && self.pass != Pass::Due
                && let Some(update) = self.patch_entry(at)
            {
                return self.told(update);
            }
        }
        self.entries_dirty = true;
        self.recompute()
    }

    /// Whether a replaced item can only have changed its own line: the same
    /// call or thought in the same place and state, with the chat no busier.
    fn changes_one_line(&self, old: &Source, at: usize) -> bool {
        let new = &self.slots[at].source;
        let (before, after) = (head(&old.item), head(&new.item));
        if std::mem::discriminant(&old.item) != std::mem::discriminant(&new.item)
            || before.id != after.id
            || before.run_id != after.run_id
            || before.node_id != after.node_id
            || before.provider_turn_id != after.provider_turn_id
            || before.status != after.status
        {
            return false;
        }
        match new.item {
            // Text alone says nothing about whether the chat is busy.
            TurnItem::Reasoning(_) | TurnItem::ProposedPlan(_) => true,
            TurnItem::CommandExecution(_)
            | TurnItem::DynamicTool(_)
            | TurnItem::FileChange(_)
            | TurnItem::FileSearch(_)
            | TurnItem::WebSearch(_) => {
                // Tool output can affect the working state through background tasks,
                // which background_of ignores while a run is active.
                self.state.working.running_run_id.is_some()
                    || state::run_state(&self.context, &self.client, self.item_refs()) == self.state
            }
            _ => false,
        }
    }

    /// One line of work changed and nothing it shares with other lines did:
    /// only its part of the chat is built again. `None` asks for a full pass.
    fn patch_entry(&mut self, at: usize) -> Option<Update> {
        // The setup card sits between the parts.
        if self.client.worktree_setup.is_some() {
            return None;
        }
        let slot = &self.slots[at];
        let id = slot.source.source_item_id.as_str();
        let index = self
            .entries
            .iter()
            .rposition(|e| !e.optimistic && e.source.source_item_id.as_str() == id)?;
        let kind = match (&self.entries[index].kind, &slot.derived) {
            (Kind::Work(_), Derived::Work(work)) => Kind::Work(Arc::clone(work)),
            (Kind::Plan, Derived::Plan) => Kind::Plan,
            _ => return None,
        };
        let entry = Entry {
            source: Arc::clone(&slot.source),
            created_at: head(&slot.source.item).created_at(),
            kind,
            ..self.entries[index].clone()
        };

        // The part holding the entry, and where its entries and rows start.
        let (mut first_entry, mut first_row) = (0, 0);
        let mut found = None;
        for (number, segment) in self.segments.iter().enumerate() {
            if index < first_entry + segment.entries.len() {
                found = Some(number);
                break;
            }
            first_entry += segment.entries.len();
            first_row += segment.built.rows.len();
        }
        let number = found?;
        let is_tail = number + 1 == self.segments.len();
        self.entries[index] = entry.clone();
        let mut entries = std::mem::take(&mut self.segments[number].entries);
        entries[index - first_entry] = entry;
        let mut built = rows::build(&entries, &self.chat(is_tail, false));

        let old = &self.segments[number].built;
        let old_len = old.rows.len();
        let any_revert = old
            .rows
            .iter()
            .any(|row| matches!(&row.kind, RowKind::Message(m) if m.revert_turn_count.is_some()));
        if any_revert {
            let counts: HashMap<&str, u32> = old
                .rows
                .iter()
                .filter_map(|row| match &row.kind {
                    RowKind::Message(m) => Some((&*row.key, m.revert_turn_count?)),
                    _ => None,
                })
                .collect();
            for row in &mut built.rows {
                set_revert_count(row, &counts);
            }
        }
        let mut part = built.rows.clone();
        let old_end = if is_tail {
            part.extend(built.end_working.clone());
            part.extend(built.after.iter().cloned());
            self.rows.len() - self.steers.len()
        } else {
            first_row + old_len
        };
        // One neighbor each side, whose joining may change.
        self.snapshot_for_batch();
        let from = first_row.saturating_sub(1);
        let to = (old_end + 1).min(self.rows.len());
        let before = self.rows[from..to].to_vec();
        let new_to = to - old_end + first_row + part.len();
        self.rows.splice(first_row..old_end, part);
        for position in from..new_to {
            rows::link(&mut self.rows, position);
        }
        let (kept, mut update) = diff(&before, self.rows[from..new_to].to_vec());
        self.rows.splice(from..new_to, kept);
        for position in update
            .removed
            .iter_mut()
            .chain(&mut update.inserted)
            .chain(&mut update.changed)
        {
            *position += from;
        }
        self.segments[number].entries = entries;
        self.segments[number].built = built;
        Some(update)
    }

    /// Brings the words up to date that the line at the end shows of a hidden answer.
    fn patch_preview(&mut self, update: &mut Update) {
        if self.settings.tool_call_visibility != ToolCallVisibility::Zen {
            return;
        }
        let tail = self.segments.last().map_or(0, |part| part.entries.len());
        let from = self.entries.len().saturating_sub(tail);
        for (index, row) in self.rows.iter_mut().enumerate().rev() {
            let RowKind::Thinking(line) = &row.kind else {
                continue;
            };
            let words = rows::newest_words(&self.entries[from..]);
            if line.preview != words {
                if self.pass != Pass::Now && self.batch_before.is_none() {
                    let prev = self.rows.clone();
                    self.batch_before = Some(prev);
                    if let RowKind::Thinking(line) = &mut Arc::make_mut(&mut self.rows[index]).kind
                    {
                        line.preview = words;
                        update.changed.push(index);
                    }
                    return;
                }
                if let RowKind::Thinking(line) = &mut Arc::make_mut(row).kind {
                    line.preview = words;
                    update.changed.push(index);
                }
            }
            return;
        }
    }

    /// Locates the entry, segment, and collapsed `WorkLive` row holding `old_entry`.
    fn find_collapsed_live_entry(
        &self,
        id: &str,
        old_entry: &Arc<WorkEntry>,
    ) -> Option<(usize, usize, usize, usize, usize, bool)> {
        let entry_idx = self
            .entries
            .iter()
            .rposition(|e| !e.optimistic && e.source.source_item_id.as_str() == id)?;
        let (mut first_entry, mut found_seg) = (0, None);
        for (number, segment) in self.segments.iter().enumerate() {
            if entry_idx < first_entry + segment.entries.len() {
                found_seg = Some(number);
                break;
            }
            first_entry += segment.entries.len();
        }
        let seg_idx = found_seg?;
        let se = entry_idx - first_entry;
        for (index, row) in self.rows.iter().enumerate().rev() {
            if let RowKind::WorkLive(live) = &row.kind
                && let Some(pos) = live.entries.iter().position(|e| Arc::ptr_eq(e, old_entry))
            {
                if live.expanded {
                    return None;
                }
                return Some((
                    entry_idx,
                    seg_idx,
                    se,
                    index,
                    pos,
                    Arc::ptr_eq(&live.entry, old_entry),
                ));
            }
        }
        None
    }

    /// Replaces a work item inside its collapsed `WorkLive` row when only its
    /// underlying source changed (e.g. command output growing).
    fn patch_live_work(&mut self, old_slot: &Slot, at: usize) -> Option<Update> {
        if self.pass != Pass::Now || self.client.worktree_setup.is_some() {
            return None;
        }
        let (Derived::Work(old_work), Derived::Work(new_work)) =
            (&old_slot.derived, &self.slots[at].derived)
        else {
            return None;
        };
        if matches!(
            new_work.item(),
            TurnItem::Reasoning(_) | TurnItem::ProposedPlan(_) | TurnItem::DynamicTool(_)
        ) {
            return None;
        }
        if !same_work_shape(old_work, new_work) {
            return None;
        }
        let id = self.slots[at].source.source_item_id.as_str();
        let (entry_idx, seg_idx, se, row_idx, entry_pos, is_current) =
            self.find_collapsed_live_entry(id, &old_work.entry)?;
        let entry_work_matches = matches!(
            &self.entries[entry_idx].kind,
            Kind::Work(w) if Arc::ptr_eq(w, old_work)
        );
        let seg_work_matches = matches!(
            &self.segments[seg_idx].entries[se].kind,
            Kind::Work(w) if Arc::ptr_eq(w, old_work)
        );
        if !entry_work_matches || !seg_work_matches {
            return None;
        }
        if is_current {
            let same_command = matches!(
                (old_work.item(), new_work.item()),
                (
                    TurnItem::CommandExecution(old_cmd),
                    TurnItem::CommandExecution(new_cmd),
                ) if old_cmd.input == new_cmd.input && old_cmd.description == new_cmd.description
            );
            if !same_command
                && let RowKind::WorkLive(live) = &self.rows[row_idx].kind
                && new_work.live_label(live.active, self.paths()) != *live.label
            {
                return None;
            }
        }
        let updated = Arc::clone(&self.slots[at].source);
        let new_work = Arc::clone(new_work);
        let new_entry = Arc::clone(&new_work.entry);
        self.entries[entry_idx].source = Arc::clone(&updated);
        self.entries[entry_idx].created_at = head(&updated.item).created_at();
        self.entries[entry_idx].kind = Kind::Work(Arc::clone(&new_work));
        self.segments[seg_idx].entries[se].source = updated;
        self.segments[seg_idx].entries[se].created_at = self.entries[entry_idx].created_at;
        self.segments[seg_idx].entries[se].kind = Kind::Work(new_work);
        self.segments[seg_idx].outdated = true;
        if let RowKind::WorkLive(live) = &mut Arc::make_mut(&mut self.rows[row_idx]).kind {
            live.entries[entry_pos] = Arc::clone(&new_entry);
            if is_current {
                live.entry = new_entry;
            }
        }
        self.tail_dirty_from = self.tail_dirty_from.min(entry_idx);
        Some(Update {
            changed: vec![row_idx],
            ..Update::default()
        })
    }

    /// Updates a streaming thought inside its live work row without rebuilding
    /// the enclosing segment, and appends in place when uniquely owned.
    fn try_append_reasoning_in_place(&mut self, at: usize, chunk: &str) -> Option<Update> {
        if self.pass != Pass::Now || self.client.worktree_setup.is_some() {
            return None;
        }
        let id = self.slots[at].source.source_item_id.as_str();
        let old_work = match &self.slots[at].derived {
            Derived::Work(w) => Arc::clone(w),
            _ => return None,
        };
        if !old_work.entry.expandable
            || old_work.entry.tone != crate::row::Tone::Thinking
            || old_work.entry.tool_icon.is_some()
            || old_work.entry.tool_source.is_some()
            || old_work.entry.link.is_some()
            || old_work.entry.question.is_some()
            || old_work.action != crate::work::Action::Other
            || old_work.failed
        {
            return None;
        }
        let (entry_idx, seg_idx, se, row_idx, entry_pos, is_current) =
            self.find_collapsed_live_entry(id, &old_work.entry)?;
        let entry_work_matches = matches!(
            &self.entries[entry_idx].kind,
            Kind::Work(w) if Arc::ptr_eq(w, &old_work)
        );
        let seg_work_matches = matches!(
            &self.segments[seg_idx].entries[se].kind,
            Kind::Work(w) if Arc::ptr_eq(w, &old_work)
        );
        if !entry_work_matches || !seg_work_matches {
            return None;
        }
        let saved_id = Arc::clone(&old_work.entry.id);
        let saved_label = Arc::clone(&old_work.entry.label);
        let saved_raw = Arc::clone(&old_work.raw_label);
        let saved_icon = old_work.entry.icon;
        let saved_status = old_work.entry.status;
        let saved_created_at = old_work.entry.created_at;
        let saved_failed = old_work.entry.failed;
        let saved_tool_like = old_work.entry.tool_like;
        let in_place = if Arc::strong_count(&self.rows[row_idx]) == 1
            && Arc::ptr_eq(&self.entries[entry_idx].source, &self.slots[at].source)
            && Arc::ptr_eq(
                &self.segments[seg_idx].entries[se].source,
                &self.slots[at].source,
            )
            && Arc::ptr_eq(&old_work.entry.source, &self.slots[at].source)
        {
            // source: slot, old_work.entry, entries[entry_idx], seg.entries[se]
            // work: slot.derived, entries[entry_idx], seg.entries[se], local old_work
            // entry: old_work, live.entries[pos], and live.entry if is_current
            Arc::strong_count(&self.slots[at].source) == 4
                && Arc::strong_count(&old_work) == 4
                && Arc::strong_count(&old_work.entry) == 2 + usize::from(is_current)
        } else {
            false
        };
        let is_last_reasoning = if let RowKind::WorkLive(live) = &self.rows[row_idx].kind {
            live.entries[entry_pos + 1..]
                .iter()
                .all(|e| !matches!(e.source.item, TurnItem::Reasoning(_)))
        } else {
            false
        };
        let (label, thought_line) = if in_place {
            let placeholder = match &self.placeholder {
                Some(p) => Arc::clone(p),
                None => {
                    let mut blank = (*self.slots[at].source).clone();
                    if let TurnItem::Reasoning(v) = &mut blank.item {
                        v.text.clear();
                    }
                    let p = Arc::new(blank);
                    self.placeholder = Some(Arc::clone(&p));
                    p
                }
            };
            // Drop every Arc pointing at the old Work/WorkEntry/Source except slot.source.
            self.slots[at].derived = Derived::Event;
            self.entries[entry_idx].kind = Kind::Event;
            self.entries[entry_idx].source = Arc::clone(&placeholder);
            self.segments[seg_idx].entries[se].kind = Kind::Event;
            self.segments[seg_idx].entries[se].source = Arc::clone(&placeholder);
            let dummy_entry = Arc::new(WorkEntry {
                link: None,
                id: Arc::clone(&saved_id),
                label: "".into(),
                icon: saved_icon,
                tool_icon: None,
                tone: crate::row::Tone::Thinking,
                status: saved_status,
                failed: saved_failed,
                tool_like: saved_tool_like,
                expandable: true,
                created_at: saved_created_at,
                tool_source: None,
                question: None,
                source: placeholder,
            });
            if let Some(row) = Arc::get_mut(&mut self.rows[row_idx])
                && let RowKind::WorkLive(live) = &mut row.kind
            {
                live.entries[entry_pos] = Arc::clone(&dummy_entry);
                if is_current {
                    live.entry = dummy_entry;
                }
            }
            drop(old_work);
            if let Some(slot_src) = Arc::get_mut(&mut self.slots[at].source)
                && let TurnItem::Reasoning(v) = &mut slot_src.item
            {
                let old_ends_ws = v.text.chars().next_back().is_some_and(char::is_whitespace);
                v.text.push_str(chunk);
                let label = append_collapsed_label(&saved_label, old_ends_ws, chunk)
                    .unwrap_or_else(|| crate::text::collapse_whitespace(&v.text).into());
                let thought = is_last_reasoning
                    .then(|| crate::thought::live_thought_line(&v.text))
                    .filter(|line| !line.is_empty())
                    .map(Text::from);
                (label, Some(thought))
            } else {
                return None;
            }
        } else {
            drop(old_work);
            let src = Arc::make_mut(&mut self.slots[at].source);
            let TurnItem::Reasoning(v) = &mut src.item else {
                return None;
            };
            let old_ends_ws = v.text.chars().next_back().is_some_and(char::is_whitespace);
            v.text.push_str(chunk);
            let label = append_collapsed_label(&saved_label, old_ends_ws, chunk)
                .unwrap_or_else(|| crate::text::collapse_whitespace(&v.text).into());
            let thought = is_last_reasoning
                .then(|| crate::thought::live_thought_line(&v.text))
                .filter(|line| !line.is_empty())
                .map(Text::from);
            (label, Some(thought))
        };
        let updated = Arc::clone(&self.slots[at].source);
        let new_entry = Arc::new(WorkEntry {
            link: None,
            id: saved_id,
            label: Arc::clone(&label),
            icon: saved_icon,
            tool_icon: None,
            tone: crate::row::Tone::Thinking,
            status: saved_status,
            failed: saved_failed,
            tool_like: saved_tool_like,
            expandable: true,
            created_at: saved_created_at,
            tool_source: None,
            question: None,
            source: Arc::clone(&updated),
        });
        let new_work = Arc::new(crate::work::Work {
            entry: Arc::clone(&new_entry),
            raw_label: saved_raw,
            action: crate::work::Action::Other,
            failed: false,
        });
        self.slots[at].derived = Derived::Work(Arc::clone(&new_work));
        self.entries[entry_idx].source = Arc::clone(&updated);
        self.entries[entry_idx].kind = Kind::Work(Arc::clone(&new_work));
        self.segments[seg_idx].entries[se].source = updated;
        self.segments[seg_idx].entries[se].kind = Kind::Work(new_work);
        self.segments[seg_idx].outdated = true;
        if let RowKind::WorkLive(live) = &mut Arc::make_mut(&mut self.rows[row_idx]).kind {
            live.entries[entry_pos] = Arc::clone(&new_entry);
            if is_current {
                live.entry = new_entry;
                live.label = label;
            }
            if let Some(thought) = thought_line {
                live.thought = thought;
            }
        }
        self.tail_dirty_from = self.tail_dirty_from.min(entry_idx);
        Some(Update {
            changed: vec![row_idx],
            ..Update::default()
        })
    }

    /// Appends to a streaming answer without cloning when this timeline holds
    /// the only references to its item and rows.
    fn try_append_answer_in_place(&mut self, at: usize, chunk: &str) -> Option<Update> {
        if self.pass != Pass::Now {
            return None;
        }
        let id = self.slots[at].source.source_item_id.as_str();
        let entry_idx = self
            .entries
            .iter()
            .rposition(|e| e.source.source_item_id.as_str() == id)?;
        if !Arc::ptr_eq(&self.entries[entry_idx].source, &self.slots[at].source) {
            return None;
        }
        let mut msg_row_idx = None;
        let mut meta_row_idx = None;
        for (index, row) in self.rows.iter().enumerate().rev() {
            match &row.kind {
                RowKind::Message(m) if m.source.source_item_id.as_str() == id => {
                    if !Arc::ptr_eq(&m.source, &self.slots[at].source)
                        || Arc::strong_count(row) != 1
                    {
                        return None;
                    }
                    msg_row_idx = Some(index);
                    break;
                }
                RowKind::AssistantMeta(m) if m.source.source_item_id.as_str() == id => {
                    if !Arc::ptr_eq(&m.source, &self.slots[at].source)
                        || Arc::strong_count(row) != 1
                    {
                        return None;
                    }
                    meta_row_idx = Some(index);
                }
                _ => {}
            }
        }
        let expected = 2 + usize::from(msg_row_idx.is_some()) + usize::from(meta_row_idx.is_some());
        if Arc::strong_count(&self.slots[at].source) != expected {
            return None;
        }
        let placeholder = match &self.placeholder {
            Some(p) => Arc::clone(p),
            None => {
                let mut blank = (*self.slots[at].source).clone();
                if let TurnItem::AssistantMessage(v) = &mut blank.item {
                    v.text.clear();
                    v.attachments = None;
                }
                let p = Arc::new(blank);
                self.placeholder = Some(Arc::clone(&p));
                p
            }
        };
        self.entries[entry_idx].source = Arc::clone(&placeholder);
        if let Some(i) = msg_row_idx
            && let Some(row) = Arc::get_mut(&mut self.rows[i])
            && let RowKind::Message(m) = &mut row.kind
        {
            m.source = Arc::clone(&placeholder);
        }
        if let Some(i) = meta_row_idx
            && let Some(row) = Arc::get_mut(&mut self.rows[i])
            && let RowKind::AssistantMeta(m) = &mut row.kind
        {
            m.source = placeholder;
        }
        if let Some(slot_src) = Arc::get_mut(&mut self.slots[at].source)
            && let TurnItem::AssistantMessage(v) = &mut slot_src.item
        {
            v.text.push_str(chunk);
        }
        let updated = Arc::clone(&self.slots[at].source);
        self.entries[entry_idx].source = Arc::clone(&updated);
        let mut update = Update::default();
        if let Some(i) = meta_row_idx
            && let Some(row) = Arc::get_mut(&mut self.rows[i])
            && let RowKind::AssistantMeta(m) = &mut row.kind
        {
            m.source = Arc::clone(&updated);
            update.changed.push(i);
        }
        if let Some(i) = msg_row_idx
            && let Some(row) = Arc::get_mut(&mut self.rows[i])
            && let RowKind::Message(m) = &mut row.kind
        {
            m.source = updated;
            update.changed.push(i);
            update.changed.reverse();
            update.appended = Some(i);
        } else {
            self.patch_preview(&mut update);
        }
        self.tail_dirty_from = self.tail_dirty_from.min(entry_idx);
        Some(update)
    }

    /// Text added to a streaming answer changes that row and nothing else.
    /// `None` when the answer is not in the list of entries yet.
    fn patch_answer(&mut self, source: &Source) -> Option<Update> {
        let id = source.source_item_id.as_str();
        let entry_idx = self
            .entries
            .iter()
            .rposition(|e| e.source.source_item_id.as_str() == id)?;
        self.entries[entry_idx].source = Arc::clone(source);
        self.tail_dirty_from = self.tail_dirty_from.min(entry_idx);
        self.snapshot_for_batch();
        let mut update = Update::default();
        for (index, row) in self.rows.iter_mut().enumerate().rev() {
            // By id: a row kept through an unchanged resend holds the earlier copy.
            let shows_it = match &row.kind {
                RowKind::Message(m) => m.source.source_item_id.as_str() == id,
                RowKind::AssistantMeta(m) => m.source.source_item_id.as_str() == id,
                _ => false,
            };
            if !shows_it {
                continue;
            }
            let is_message = match &mut Arc::make_mut(row).kind {
                RowKind::Message(m) => {
                    m.source = Arc::clone(source);
                    true
                }
                RowKind::AssistantMeta(m) => {
                    m.source = Arc::clone(source);
                    false
                }
                _ => false,
            };
            update.changed.push(index);
            if is_message {
                update.changed.reverse();
                update.appended = Some(index);
                break;
            }
        }
        if update.changed.is_empty() {
            self.patch_preview(&mut update);
        }
        // Without a row of its own (a closed fold) nothing else on screen changed.
        Some(update)
    }

    /// Changes parts of the context in place. For a caller that knows what differs and would
    /// otherwise copy all of it.
    pub fn change_context(&mut self, change: impl FnOnce(&mut ChatContext)) -> Update {
        let mut context = std::mem::take(&mut self.context);
        change(&mut context);
        self.apply_context(context);
        self.recompute()
    }

    pub fn set_client(&mut self, client: ClientState) -> Update {
        if self.client == client {
            return Update::default();
        }
        if self.client.subagent_requests != client.subagent_requests {
            self.epoch += 1;
        }
        if self.client.optimistic_messages != client.optimistic_messages {
            self.entries_dirty = true;
        }
        self.client = client;
        self.recompute()
    }

    pub fn set_view(&mut self, view: View) -> Update {
        if self.view == view {
            return Update::default();
        }
        self.epoch += 1;
        self.view = view;
        self.recompute()
    }

    pub fn set_settings(&mut self, settings: Settings) -> Result<Update, TimelineError> {
        if self.settings == settings {
            return Ok(Update::default());
        }
        self.zone = zone(&settings.time_zone)?;
        self.settings = settings;
        self.epoch += 1;
        let paths = Paths {
            root: self.settings.workspace_root.as_deref(),
            windows_host: self.settings.windows_host,
        };
        for slot in &mut self.slots {
            slot.derived = entry::derive(&slot.source, paths);
        }
        self.entries_dirty = true;
        Ok(self.recompute())
    }

    /// The time for today, `yesterday at` it, or the date before it.
    #[must_use]
    pub fn format_day_aware_time(&self, millis: i64, now_millis: i64) -> String {
        time::day_aware(
            millis,
            now_millis,
            &self.zone,
            self.settings.timestamp_format,
        )
    }

    /// `3:42 PM, 23rd December 2026`, for a tooltip.
    #[must_use]
    pub fn format_time_with_date(&self, millis: i64) -> String {
        time::clock_with_date(millis, &self.zone, self.settings.timestamp_format)
    }

    #[must_use]
    pub fn background_work(&self) -> Vec<BackgroundTask> {
        state::background_work(&self.context, self.item_refs())
    }

    #[must_use]
    pub fn working(&self) -> Working {
        self.state.working.clone()
    }

    /// The fold that must be open for the item to be on screen, if any. `id` as for [`Self::entry`].
    #[must_use]
    pub fn fold_containing(&self, id: &str) -> Option<FoldRef> {
        let source = &self.slots[self.place(id)?].source;
        let id = self
            .entries
            .iter()
            .find(|e| Arc::ptr_eq(&e.source, source))
            .map(|e| Arc::clone(&e.id))?;
        self.segments
            .iter()
            .flat_map(|segment| &segment.built.folds)
            .find(|(_, members)| members.contains(&id))
            .map(|(fold, _)| fold.clone())
    }

    /// The text an opened work line shows.
    #[must_use]
    pub fn entry_detail(&self, entry: &WorkEntry) -> Option<String> {
        rows::entry_detail(entry, self.paths())
    }

    fn paths(&self) -> Paths<'_> {
        Paths {
            root: self.settings.workspace_root.as_deref(),
            windows_host: self.settings.windows_host,
        }
    }

    fn item_refs(&self) -> impl Iterator<Item = &TurnItem> + Clone {
        self.slots.iter().map(slot_item as fn(&Slot) -> &TurnItem)
    }

    fn reindex(&mut self) {
        self.slot_of.clear();
        self.slot_of.reserve(self.slots.len());
        for (at, slot) in self.slots.iter().enumerate() {
            self.slot_of
                .insert(slot.source.source_item_id.as_str().to_owned(), at);
        }
    }

    fn apply_context(&mut self, context: ChatContext) {
        let pending = state::pending_approvals(&context);
        if pending != self.pending_approvals {
            self.pending_approvals = pending;
            self.epoch += 1;
        }
        self.attempts_dirty = true;
        self.revert_ctx_dirty = true;
        self.context = context;
    }

    /// The items as entries, with their attempts, and the messages this client
    /// has sent that the server has not recorded.
    fn collect_entries(&mut self) -> Vec<Entry> {
        if self.attempts_dirty {
            if !self
                .attempts
                .matches(&self.context.nodes, &self.context.attempts)
            {
                self.attempts
                    .rebuild(&self.context.nodes, &self.context.attempts);
            }
            self.attempts_dirty = false;
        }
        // The answer to an asynchronous question is also sent as a message.
        let mut folded_answers: HashMap<String, Option<&str>> = HashMap::new();
        for slot in &self.slots {
            if let TurnItem::UserInputRequest(v) = &slot.source.item
                && v.question_answer.is_some()
            {
                folded_answers.insert(
                    format!("async-answer:{}", v.request_id.as_str()),
                    v.run_id.as_ref().map(|id| id.as_str()),
                );
            }
        }
        self.has_folded_answers = !folded_answers.is_empty();
        let has_optimistic = !self.client.optimistic_messages.is_empty();
        let mut committed: HashSet<&str> = HashSet::new();
        let mut visited: Vec<usize> = Vec::new();
        let mut entries = Vec::with_capacity(self.slots.len());
        for slot in &self.slots {
            let source = &slot.source;
            let item = &source.item;
            let head = head(item);
            if !folded_answers.is_empty()
                && let TurnItem::UserMessage(v) = item
                && folded_answers
                    .get(v.message_id.as_str())
                    .is_some_and(|run| *run == head.run_id)
            {
                continue;
            }
            let Some(kind) = entry_kind(&slot.derived) else {
                continue;
            };
            if has_optimistic {
                let message_id = match item {
                    TurnItem::UserMessage(v) => Some(v.message_id.as_str()),
                    TurnItem::AssistantMessage(v) => Some(v.message_id.as_str()),
                    _ => None,
                };
                if let Some(id) = message_id {
                    committed.insert(id);
                }
            }
            entries.push(Entry {
                id: Arc::clone(&slot.id),
                source: Arc::clone(source),
                created_at: head.created_at(),
                attempt: self
                    .attempts
                    .attempt_of(head.node_id, head.run_id, &mut visited),
                optimistic: false,
                kind,
            });
        }
        for source in &self.client.optimistic_messages {
            let TurnItem::UserMessage(v) = &source.item else {
                continue;
            };
            let id = v.message_id.as_str();
            if wire(&v.input_intent) == "queued_turn"
                || committed.contains(id)
                || folded_answers.contains_key(id)
            {
                continue;
            }
            entries.push(Entry {
                id: id.into(),
                source: Arc::clone(source),
                created_at: head(&source.item).created_at(),
                attempt: None,
                optimistic: true,
                kind: Kind::Message(Role::User),
            });
        }
        entries
    }

    fn recompute(&mut self) -> Update {
        if self.pass != Pass::Now {
            self.pass = Pass::Due;
            return Update::default();
        }
        let next = self.build_rows();
        let (rows, update) = diff(&self.rows, next);
        self.rows = rows;
        update
    }

    fn build_rows(&mut self) -> Vec<Arc<Row>> {
        self.state = state::run_state(&self.context, &self.client, self.item_refs());
        let unsettled = crate::folds::unsettled_run(
            self.state.latest.as_ref(),
            self.state.working.running_run_id.as_deref(),
        )
        .map(str::to_owned);
        if self.attempts_dirty {
            if !self
                .attempts
                .matches(&self.context.nodes, &self.context.attempts)
            {
                self.attempts
                    .rebuild(&self.context.nodes, &self.context.attempts);
                self.entries_dirty = true;
            }
            self.attempts_dirty = false;
        }
        let unsettled_changed = self.last_unsettled.as_deref() != unsettled.as_deref();
        let full_entries = self.entries_dirty || (unsettled_changed && !self.steers.is_empty());
        if full_entries {
            let mut entries = self.collect_entries();
            let mut steers = Vec::new();
            entries.retain(|entry| {
                let waits = matches!(entry.kind, Kind::Message(_))
                    && entry.is_steer()
                    && (entry.optimistic
                        || wire(&head(entry.item()).status) == "pending"
                            && entry.run_id() == unsettled.as_deref());
                if waits {
                    steers.push(entry.clone());
                }
                !waits
            });
            self.entries = entries;
            self.steers = steers;
            self.entries_dirty = false;
            self.revert_entries_dirty = true;
            self.tail_dirty_from = 0;
        }
        let setup_owns_slot = self.setup_state().is_some_and(|setup| setup.2);
        let latest_same =
            self.last_latest_id.as_deref() == self.state.latest.as_ref().map(|l| l.id.as_str());
        let can_patch_tail = !full_entries
            && !self.segments.is_empty()
            && !self.state.runless_active
            && !self.last_runless_active
            && latest_same
            && (!self.state_in_earlier_segment
                || self
                    .segments
                    .last()
                    .is_some_and(|seg| seg.key.state.as_ref() == Some(&self.state)))
            && self.tail_entry_start < self.entries.len()
            && self.tail_dirty_from >= self.tail_entry_start
            && self
                .segments
                .last()
                .is_some_and(|seg| seg.key.epoch == self.epoch)
            && self.tail_entries_stay_in_segment();
        if can_patch_tail {
            let last = self.segments.len() - 1;
            let key = SegmentKey {
                epoch: self.epoch,
                is_tail: true,
                setup_owns_slot,
                state: Some(self.state.clone()),
            };
            let tail_entries = &self.entries[self.tail_entry_start..];
            let unchanged = self.tail_dirty_from == usize::MAX
                && self.segments[last].key == key
                && self.segments[last].entries.len() == tail_entries.len();
            if !unchanged {
                let chat = self.chat(true, setup_owns_slot);
                let built = rows::build(tail_entries, &chat);
                let entries_copy = tail_entries.to_vec();
                let seg = &mut self.segments[last];
                seg.built = built;
                seg.entries = entries_copy;
                seg.key = key;
                seg.outdated = false;
            }
        } else {
            self.build_segments(unsettled.as_deref());
        }
        self.tail_dirty_from = usize::MAX;
        self.last_unsettled = unsettled.as_deref().map(Into::into);
        if !latest_same {
            self.last_latest_id = self.state.latest.as_ref().map(|l| l.id.as_str().into());
        }
        self.last_runless_active = self.state.runless_active;
        self.assemble(unsettled.as_deref())
    }

    fn tail_entries_stay_in_segment(&self) -> bool {
        if self.tail_dirty_from == usize::MAX {
            return true;
        }
        let Some(last_seg) = self.segments.last() else {
            return false;
        };
        let from = self.tail_dirty_from.max(self.tail_entry_start);
        self.entries[from..].iter().all(|entry| {
            if entry.is_message(Role::User) && !entry.is_steer() && !entry.optimistic {
                return false;
            }
            match entry.run_id() {
                None => true,
                Some(run) => last_seg.entries.iter().any(|old| old.run_id() == Some(run)),
            }
        })
    }

    /// Where the chat can be split: before a prompt that no run spans, and
    /// never after work that is still unsettled.
    fn segment_ranges(&self, unsettled: Option<&str>) -> Vec<Range<usize>> {
        let entries = &self.entries;
        let mut last_of_run: HashMap<&str, usize> = HashMap::new();
        for (index, entry) in entries.iter().enumerate() {
            if let Some(run) = entry.run_id() {
                last_of_run.insert(run, index);
            }
        }
        let mut ranges = Vec::new();
        let mut start = 0;
        let mut spanned = 0;
        for (index, entry) in entries.iter().enumerate() {
            if self.state.runless_active {
                break;
            }
            if index > start
                && spanned < index
                && entry.is_message(Role::User)
                && !entry.is_steer()
                && !entry.optimistic
            {
                ranges.push(start..index);
                start = index;
            }
            if let Some(run) = entry.run_id() {
                if Some(run) == unsettled {
                    break;
                }
                spanned = spanned.max(last_of_run.get(run).copied().unwrap_or(index));
            }
        }
        ranges.push(start..entries.len());
        ranges
    }

    fn setup_state(&self) -> Option<(&Arc<WorktreeSetupSnapshot>, bool, bool)> {
        let setup = self.client.worktree_setup.as_ref()?;
        let handed_off = setup
            .stages
            .iter()
            .any(|stage| wire(&stage.id) == "agent" && wire(&stage.status) == "done")
            && self
                .state
                .latest
                .as_ref()
                .is_some_and(|latest| latest.started_at.is_some());
        let owns_slot = !handed_off && matches!(wire(&setup.phase).as_str(), "running" | "done");
        Some((setup, handed_off, owns_slot))
    }

    fn chat<'a>(&'a self, is_tail: bool, setup_owns_slot: bool) -> Chat<'a> {
        Chat {
            latest: self.state.latest.as_ref(),
            running: self.state.working.running_run_id.as_deref(),
            is_working: is_tail && self.state.working.is_working,
            runless_active: self.state.runless_active,
            started_at: self.state.working.started_at,
            is_tail,
            setup_owns_slot,
            pending_approvals: &self.pending_approvals,
            view: &self.view,
            settings: &self.settings,
            zone: &self.zone,
            subagent_requests: &self.client.subagent_requests,
        }
    }

    fn build_segments(&mut self, unsettled: Option<&str>) {
        let ranges = self.segment_ranges(unsettled);
        let setup_owns_slot = self.setup_state().is_some_and(|setup| setup.2);
        let mut cached: HashMap<Text, Segment> = std::mem::take(&mut self.segments)
            .into_iter()
            .filter_map(|segment| Some((Arc::clone(&segment.entries.first()?.id), segment)))
            .collect();
        let count = ranges.len();
        let mut segments = Vec::with_capacity(count);
        for (number, range) in ranges.into_iter().enumerate() {
            let entries = &self.entries[range];
            let is_tail = number + 1 == count;
            let reads_state = is_tail
                || self.state.latest.as_ref().is_some_and(|latest| {
                    entries
                        .iter()
                        .any(|e| e.run_id() == Some(latest.id.as_str()))
                });
            let key = SegmentKey {
                epoch: self.epoch,
                is_tail,
                setup_owns_slot: is_tail && setup_owns_slot,
                state: reads_state.then(|| self.state.clone()),
            };
            let previous = entries.first().and_then(|first| cached.remove(&first.id));
            if let Some(previous) = previous
                && !previous.outdated
                && previous.key == key
                && previous.entries.len() == entries.len()
                && previous.entries.iter().zip(entries).all(|(a, b)| a.same(b))
            {
                segments.push(previous);
                continue;
            }
            let chat = self.chat(is_tail, key.setup_owns_slot);
            segments.push(Segment {
                built: rows::build(entries, &chat),
                entries: entries.to_vec(),
                key,
                outdated: false,
            });
        }
        self.tail_entry_start = self
            .entries
            .len()
            .saturating_sub(segments.last().map_or(0, |s| s.entries.len()));
        self.state_in_earlier_segment = segments
            .iter()
            .rev()
            .skip(1)
            .any(|seg| seg.key.state.is_some());
        self.segments = segments;
    }

    fn assemble(&mut self, unsettled: Option<&str>) -> Vec<Arc<Row>> {
        self.revert_cache.update(
            &self.entries,
            &self.context,
            &self.client,
            unsettled,
            self.revert_ctx_dirty,
            self.revert_entries_dirty,
        );
        self.revert_ctx_dirty = false;
        self.revert_entries_dirty = false;
        let counts = &self.revert_cache.counts;
        for segment in &mut self.segments {
            for row in &mut segment.built.rows {
                set_revert_count_text(row, counts);
            }
        }
        let total = self
            .segments
            .iter()
            .map(|s| s.built.rows.len())
            .sum::<usize>()
            + 4;
        let mut rows: Vec<Arc<Row>> = Vec::with_capacity(total);
        let mut seams = Vec::new();
        for segment in &self.segments {
            seams.push(rows.len());
            rows.extend(segment.built.rows.iter().cloned());
        }
        let tail = self.segments.last().map(|segment| &segment.built);
        let mut end_working = tail.and_then(|tail| tail.end_working.clone());
        let body = rows.len();
        let inserted_setup = self.insert_setup(&mut rows, &mut end_working);
        let inserted_at_end = rows.len();
        rows.extend(end_working);
        if let Some(tail) = tail {
            rows.extend(tail.after.iter().cloned());
        }
        let chat = self.chat(true, false);
        for steer in &self.steers {
            let mut row = rows::pending_steer_row(&chat, steer);
            set_revert_count_text(&mut row, &self.revert_cache.counts);
            rows.push(row);
        }
        if inserted_setup {
            for index in 0..rows.len() {
                rows::link(&mut rows, index);
            }
        } else {
            for seam in seams.into_iter().skip(1) {
                rows::link(&mut rows, seam.saturating_sub(1));
                rows::link(&mut rows, seam);
            }
            for index in body.min(inserted_at_end).saturating_sub(1)..rows.len() {
                rows::link(&mut rows, index);
            }
        }
        rows
    }

    /// Places the worktree setup card (and the indicator it stands in for).
    fn insert_setup(&self, rows: &mut Vec<Arc<Row>>, end_working: &mut Option<Arc<Row>>) -> bool {
        let Some((setup, handed_off, owns_slot)) = self.setup_state() else {
            return false;
        };
        let working_at = rows
            .iter()
            .position(|row| matches!(row.kind, RowKind::Working(_)));
        let carries = working_at.is_some() || end_working.is_some();
        let change_working = |row: &mut Arc<Row>, change: &dyn Fn(&mut WorkingRow)| {
            if let RowKind::Working(working) = &mut Arc::make_mut(row).kind {
                change(working);
            }
        };
        if handed_off && wire(&setup.phase) == "running" && carries {
            let snapshot = Some(Arc::clone(setup));
            let row = match working_at {
                Some(at) => rows.get_mut(at),
                None => end_working.as_mut(),
            };
            if let Some(row) = row {
                change_working(row, &|working| {
                    working.background_setup.clone_from(&snapshot);
                });
            }
            return false;
        }
        let plain = |key: &str, kind| {
            Arc::new(Row {
                key: key.into(),
                continues_work_log: false,
                history_end_ordinal: None,
                kind,
            })
        };
        let card = plain(
            WORKTREE_KEY,
            RowKind::WorktreeSetup(Box::new(WorktreeSetupRow {
                snapshot: Arc::clone(setup),
                embedded: handed_off,
            })),
        );
        let millis = |text: &str| {
            text.parse::<jiff::Timestamp>()
                .ok()
                .map(jiff::Timestamp::as_millisecond)
        };
        let users: Vec<(usize, i64)> = rows
            .iter()
            .enumerate()
            .filter_map(|(index, row)| match &row.kind {
                RowKind::Message(m) if m.role == Role::User => Some((index, m.created_at)),
                _ => None,
            })
            .collect();
        let ended = setup.ended_at.as_deref().and_then(millis);
        let late_turn = users
            .iter()
            .enumerate()
            .rev()
            .find(|&(turn, &(_, sent))| {
                handed_off && turn > 0 && ended.is_some_and(|ended| ended > sent)
            })
            .map(|(turn, _)| turn);
        if let Some(turn) = late_turn {
            let at = users.get(turn + 1).map_or(rows.len(), |user| user.0);
            rows.insert(at, card);
        } else if let Some(at) = working_at.filter(|_| owns_slot) {
            change_working(&mut rows[at], &|working| working.preparing = true);
            rows.insert(at + 1, card);
        } else {
            let at = users.first().map_or(rows.len(), |user| user.0 + 1);
            rows.insert(at, card);
            if owns_slot {
                let working = plain(
                    rows::WORKING_KEY,
                    RowKind::Working(WorkingRow {
                        started_at: millis(&setup.started_at),
                        agents: None,
                        compacting: false,
                        preparing: true,
                        background_setup: None,
                    }),
                );
                rows.insert(at, working);
                *end_working = None;
            }
        }
        true
    }
}

fn same_work_shape(a: &crate::work::Work, b: &crate::work::Work) -> bool {
    let (ea, eb) = (&a.entry, &b.entry);
    a.action == b.action
        && a.failed == b.failed
        && a.raw_label == b.raw_label
        && ea.id == eb.id
        && ea.label == eb.label
        && ea.icon == eb.icon
        && ea.tool_icon == eb.tool_icon
        && ea.tone == eb.tone
        && ea.status == eb.status
        && ea.failed == eb.failed
        && ea.tool_like == eb.tool_like
        && ea.expandable == eb.expandable
        && ea.created_at == eb.created_at
        && ea.tool_source == eb.tool_source
        && ea.question == eb.question
        && ea.link == eb.link
}

fn append_collapsed_label(old_label: &str, old_ends_ws: bool, chunk: &str) -> Option<Text> {
    if old_label.is_empty() || chunk.is_empty() {
        return None;
    }
    let bytes = chunk.as_bytes();
    if bytes.first()?.is_ascii_whitespace() || bytes.last()?.is_ascii_whitespace() {
        return None;
    }
    let mut prev_space = false;
    for c in chunk.chars() {
        if c.is_whitespace() {
            if c != ' ' || prev_space {
                return None;
            }
            prev_space = true;
        } else {
            prev_space = false;
        }
    }
    let sep = if old_ends_ws { " " } else { "" };
    let mut out = String::with_capacity(old_label.len() + sep.len() + chunk.len());
    out.push_str(old_label);
    out.push_str(sep);
    out.push_str(chunk);
    Some(out.into())
}

fn slot_item(slot: &Slot) -> &TurnItem {
    &slot.source.item
}

fn entry_kind(derived: &Derived) -> Option<Kind> {
    Some(match derived {
        Derived::Skip => return None,
        Derived::Message(role) => Kind::Message(*role),
        Derived::Work(work) => Kind::Work(Arc::clone(work)),
        Derived::Plan => Kind::Plan,
        Derived::HtmlRender(render) => Kind::HtmlRender(Arc::clone(render)),
        Derived::Sent(text) => Kind::Sent(Arc::clone(text)),
        Derived::Event => Kind::Event,
    })
}

fn set_revert_count(row: &mut Arc<Row>, counts: &HashMap<&str, u32>) {
    let RowKind::Message(message) = &row.kind else {
        return;
    };
    if message.role != Role::User {
        return;
    }
    let wanted = counts.get(&*row.key).copied();
    if message.revert_turn_count == wanted {
        return;
    }
    if let RowKind::Message(message) = &mut Arc::make_mut(row).kind {
        message.revert_turn_count = wanted;
    }
}

fn set_revert_count_text(row: &mut Arc<Row>, counts: &HashMap<Text, u32>) {
    let RowKind::Message(message) = &row.kind else {
        return;
    };
    if message.role != Role::User {
        return;
    }
    let wanted = counts.get(&row.key).copied();
    if message.revert_turn_count == wanted {
        return;
    }
    if let RowKind::Message(message) = &mut Arc::make_mut(row).kind {
        message.revert_turn_count = wanted;
    }
}

/// Keeps unchanged rows' pointers and says what differs.
fn diff(old: &[Arc<Row>], mut next: Vec<Arc<Row>>) -> (Vec<Arc<Row>>, Update) {
    let same = |old: &Arc<Row>, new: &mut Arc<Row>| {
        let equal = Arc::ptr_eq(old, new) || old.key == new.key && **old == **new;
        if equal {
            *new = Arc::clone(old);
        }
        equal
    };
    let shorter = old.len().min(next.len());
    let mut prefix = 0;
    while prefix < shorter && same(&old[prefix], &mut next[prefix]) {
        prefix += 1;
    }
    let mut suffix = 0;
    while suffix < shorter - prefix {
        let new_at = next.len() - 1 - suffix;
        if !same(&old[old.len() - 1 - suffix], &mut next[new_at]) {
            break;
        }
        suffix += 1;
    }
    let mut update = Update::default();
    let old_end = old.len() - suffix;
    let new_end = next.len() - suffix;
    // Keep advancing across aligned keys when an earlier row changed in place
    // so unchanged rows in the middle skip the HashMap.
    while prefix < old_end && prefix < new_end && old[prefix].key == next[prefix].key {
        if !same(&old[prefix], &mut next[prefix]) {
            update.changed.push(prefix);
        }
        prefix += 1;
    }
    if prefix == old_end {
        update.inserted.extend(prefix..new_end);
        return (next, update);
    }
    if prefix == new_end {
        update.removed.extend(prefix..old_end);
        return (next, update);
    }
    let at: HashMap<&str, usize> = (prefix..old_end).map(|i| (&*old[i].key, i)).collect();
    let mut kept = vec![false; old_end - prefix];
    let mut after = prefix;
    for (index, row) in next.iter_mut().enumerate().take(new_end).skip(prefix) {
        match at.get(&*row.key) {
            Some(&found) if found >= after => {
                after = found + 1;
                kept[found - prefix] = true;
                if !same(&old[found], row) {
                    update.changed.push(index);
                }
            }
            _ => update.inserted.push(index),
        }
    }
    update.removed = kept
        .iter()
        .enumerate()
        .filter(|(_, kept)| !**kept)
        .map(|(i, _)| prefix + i)
        .collect();
    (next, update)
}
