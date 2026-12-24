//! Turns a run of entries into rows (`deriveMessagesTimelineRows`). The same
//! code builds the whole chat and each cached part of it.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use jiff::tz::TimeZone;
use vanish_contracts::{
    OrchestrationV2ThreadReference, OrchestrationV2TurnItem as TurnItem,
    OrchestrationV2TurnItemStatus as Status,
};

use crate::entry::{Entry, Kind};
use crate::folds::{self, Fold, FoldScope, INLINE_AGENT_LIMIT, Key, LatestRun};
use crate::input::{Settings, SubagentRequest, ToolCallVisibility, View};
use crate::item::{head, is_active};
use crate::message::{self, IdleCompaction};
use crate::row::*;
use crate::text::wire;
use crate::tool::activity;
use crate::tool::{output, own};
use crate::work::{self, Action, Paths, Work};
use crate::{FoldRef, subagent, summary, time};

pub(crate) const LIVE_ACTIVITY_KEY: &str = "live-activity-row";
pub(crate) const WORKING_KEY: &str = "working-indicator-row";

/// What the whole chat tells each part of it.
#[derive(Clone, Copy)]
pub(crate) struct Chat<'a> {
    pub latest: Option<&'a LatestRun>,
    /// The run the provider is working on, if any.
    pub running: Option<&'a str>,
    pub is_working: bool,
    /// Work that belongs to no run is in progress.
    pub runless_active: bool,
    pub started_at: Option<i64>,
    /// This part reaches the end of the chat.
    pub is_tail: bool,
    /// The worktree setup card stands where the working indicator would.
    pub setup_owns_slot: bool,
    pub pending_approvals: &'a HashSet<String>,
    pub view: &'a View,
    pub settings: &'a Settings,
    pub zone: &'a TimeZone,
    pub subagent_requests: &'a [(String, SubagentRequest)],
}

impl<'a> Chat<'a> {
    pub(crate) fn paths(&self) -> Paths<'a> {
        Paths {
            root: self.settings.workspace_root.as_deref(),
            windows_host: self.settings.windows_host,
        }
    }

    pub(crate) fn unsettled(&self) -> Option<&'a str> {
        folds::unsettled_run(self.latest, self.running)
    }

    fn time(&self, millis: i64) -> Text {
        time::clock(millis, self.zone, self.settings.timestamp_format).into()
    }
}

#[derive(Debug, Default)]
pub(crate) struct Built {
    pub rows: Vec<Arc<Row>>,
    /// The indicator that follows the last row while the chat works and no
    /// other row shows it.
    pub end_working: Option<Arc<Row>>,
    /// Rows that stay below everything, including inserted ones.
    pub after: Vec<Arc<Row>>,
    /// The entries behind each turn fold and attempt fold.
    pub folds: Vec<(FoldRef, Vec<Text>)>,
}

fn row(key: impl Into<Text>, history_end_ordinal: Option<u64>, kind: RowKind) -> Arc<Row> {
    Arc::new(Row {
        key: key.into(),
        continues_work_log: false,
        history_end_ordinal,
        kind,
    })
}

fn group_key(entry_id: &str) -> Text {
    format!("work-group:{entry_id}").into()
}

fn status_name(status: Status) -> &'static str {
    match status {
        Status::Idle => "idle",
        Status::Pending => "pending",
        Status::Running => "running",
        Status::Waiting => "waiting",
        Status::Completed => "completed",
        Status::Interrupted => "interrupted",
        Status::Failed => "failed",
        Status::Cancelled => "cancelled",
    }
}

fn pending_approval(entry: &Entry, pending: &HashSet<String>) -> bool {
    matches!(entry.item(), TurnItem::ApprovalRequest(v) if pending.contains(v.request_id.as_str()))
}

fn is_runtime_error(item: &TurnItem) -> bool {
    matches!(item, TurnItem::Error(v)
        if v.retry.is_none()
            && !(wire(&v.failure.class) == "usage_limit" && v.status != Status::Completed))
}

/// What zen mode keeps of the entries that are not messages.
fn shown_as_final_answer_only(entry: &Entry, pending: &HashSet<String>) -> bool {
    match &entry.kind {
        Kind::Event => !matches!(entry.item(), TurnItem::Subagent(_)),
        Kind::Work(work) => {
            let item = work.item();
            pending_approval(entry, pending)
                || message::question_answer(item).is_some()
                || entry.is_compaction()
                || entry.starts_response()
                || work.entry.tone == Tone::Error
                || is_runtime_error(item)
                || matches!(item, TurnItem::Error(_))
                    && work.status() != Some(ToolStatus::Completed)
        }
        _ => true,
    }
}

fn hidden_by_visibility(work: &Work, visibility: ToolCallVisibility) -> bool {
    let hideable = matches!(
        work.item(),
        TurnItem::CommandExecution(_)
            | TurnItem::FileChange(_)
            | TurnItem::FileSearch(_)
            | TurnItem::WebSearch(_)
            | TurnItem::DynamicTool(_)
    );
    hideable
        && match visibility {
            ToolCallVisibility::ShowAll => false,
            ToolCallVisibility::HideSuccessful => {
                work.status() == Some(ToolStatus::Completed) && !work.entry.failed
            }
            ToolCallVisibility::HideAll | ToolCallVisibility::Zen => true,
        }
}

/// Answers that reply to a steer of a turn still in flight.
fn steer_answer_ids(entries: &[Entry]) -> HashSet<&str> {
    let mut answers = HashSet::new();
    let mut awaiting = false;
    let mut candidate: Option<&str> = None;
    for entry in entries {
        if matches!(entry.item(), TurnItem::Reasoning(_)) && matches!(entry.kind, Kind::Work(_)) {
            continue;
        }
        let reply = entry.is_message(Role::Assistant);
        if let Some(found) = candidate.take()
            && reply
        {
            answers.insert(found);
        }
        if matches!(entry.kind, Kind::Message(_)) && entry.is_steer() {
            awaiting = true;
        } else if entry.is_message(Role::User) {
            awaiting = false;
        }
        if reply && awaiting {
            candidate = Some(&entry.id);
        }
    }
    answers
}

/// Delegation calls whose subagent has its own row are not listed twice.
fn without_delegation_rows(entries: Vec<Entry>) -> Vec<Entry> {
    let mut children: HashMap<String, HashSet<String>> = HashMap::new();
    for entry in &entries {
        if let (Kind::Event, TurnItem::Subagent(v)) = (&entry.kind, entry.item())
            && wire(&v.origin) == "app_owned"
            && let Some(run) = &v.run_id
        {
            children
                .entry(run.as_str().to_owned())
                .or_default()
                .insert(v.subagent_id.as_str().to_owned());
        }
    }
    if children.is_empty() {
        return entries;
    }
    entries
        .into_iter()
        .filter(|entry| {
            let Kind::Work(work) = &entry.kind else {
                return true;
            };
            let TurnItem::DynamicTool(v) = entry.item() else {
                return true;
            };
            let delegation = !work.entry.failed
                && matches!(v.status, Status::Running | Status::Completed)
                && v.tool_name.as_deref().is_some_and(|name| {
                    own::definition(name, &serde_json::Value::Null)
                        .is_some_and(|definition| definition.summary == "delegate")
                });
            if !delegation {
                return true;
            }
            let Some(run) = &v.run_id else {
                return true;
            };
            let Some(result) = &v.output else {
                return true;
            };
            let envelope = output::envelope(result, false);
            if envelope.failed {
                return true;
            }
            let task = envelope
                .data
                .as_ref()
                .and_then(|data| data.get("taskId"))
                .and_then(serde_json::Value::as_str)
                .filter(|id| !id.trim().is_empty() && crate::text::utf16_len(id) <= 256);
            task.is_none_or(|task| {
                !children
                    .get(run.as_str())
                    .is_some_and(|ids| ids.contains(task))
            })
        })
        .collect()
}

/// The entries the settings show (`timelineRowEntries`).
fn row_entries(input: &[Entry], chat: &Chat<'_>) -> Vec<Entry> {
    let blank = folds::superseded_blank_replies(input);
    let entries: Vec<&Entry> = input
        .iter()
        .enumerate()
        .filter(|(index, _)| !blank.contains(index))
        .map(|(_, entry)| entry)
        .collect();
    let visibility = chat.settings.tool_call_visibility;
    let mut shown: Vec<Entry> = match visibility {
        ToolCallVisibility::ShowAll => entries.into_iter().cloned().collect(),
        ToolCallVisibility::HideSuccessful | ToolCallVisibility::HideAll => entries
            .into_iter()
            .filter(|entry| {
                entry.work().is_none_or(|work| {
                    !hidden_by_visibility(work, visibility)
                        || head(work.item())
                            .deferred
                            .is_some_and(|d| d.deferred_turn.is_some())
                })
            })
            .cloned()
            .collect(),
        ToolCallVisibility::Zen => zen_entries(entries.into_iter().cloned().collect(), chat),
    };
    // A thought the turn moved past is no longer running.
    let last = shown.len().saturating_sub(usize::from(chat.is_tail));
    for entry in &mut shown[..last] {
        if let Kind::Work(work) = &entry.kind
            && matches!(work.item(), TurnItem::Reasoning(_))
            && work.status() == Some(ToolStatus::InProgress)
        {
            entry.kind = Kind::Work(Arc::new(work.settled()));
        }
    }
    without_delegation_rows(shown)
}

fn zen_entries(entries: Vec<Entry>, chat: &Chat<'_>) -> Vec<Entry> {
    let answering = chat.is_working && chat.latest.is_none_or(|latest| !latest.turn_ended);
    let answering_run = if answering { chat.unsettled() } else { None };
    let answering_from = if answering {
        folds::last_response_boundary(&entries).map_or(0, |at| at + 1)
    } else {
        entries.len()
    };
    let terminal = folds::terminal_assistant_ids(&entries);
    let steer_answers = steer_answer_ids(&entries);
    let retained = folds::retained_assistant_ids(&entries);
    let fold_retained = folds::fold_retained_ids(&entries, &HashSet::new());
    let revealed = chat.view.revealed_message_id.as_deref();
    let keep: Vec<bool> = entries
        .iter()
        .enumerate()
        .map(|(index, entry)| {
            if !matches!(entry.kind, Kind::Message(_)) {
                return shown_as_final_answer_only(entry, chat.pending_approvals);
            }
            let id = &*entry.id;
            !entry.is_message(Role::Assistant)
                || Some(id) == revealed
                || steer_answers.contains(id)
                || retained.contains(id)
                || (terminal.contains(id) || fold_retained.contains(id))
                    && index < answering_from
                    && answering_run.is_none_or(|run| entry.run_id() != Some(run))
        })
        .collect();
    let mut keep = keep.into_iter();
    let mut entries = entries;
    entries.retain(|_| keep.next() == Some(true));
    entries
}

fn viewed_images_row(group: &str, works: &[&Work]) -> Option<Arc<Row>> {
    let mut images: Vec<ViewedImage> = Vec::new();
    for work in works {
        if work.status() == Some(ToolStatus::Failed) {
            continue;
        }
        let item = work.item();
        let reported = match item {
            TurnItem::DynamicTool(v) => v
                .viewed_image_path
                .as_deref()
                .and_then(crate::paths::image_preview),
            _ => None,
        };
        let detail = work::detail(item);
        let read = (work.action == Action::Read)
            .then(|| detail.as_deref().and_then(crate::paths::image_preview))
            .flatten();
        let Some(path) = reported.or(read) else {
            continue;
        };
        let pending = work.status() == Some(ToolStatus::InProgress);
        let dimensions = match item {
            TurnItem::DynamicTool(v) => v
                .viewed_image_dimensions
                .as_ref()
                .map(|d| (d.width, d.height)),
            _ => None,
        };
        match images.iter_mut().find(|image| &*image.path == path) {
            Some(image) => {
                image.pending &= pending;
                image.dimensions = dimensions.or(image.dimensions);
            }
            None => images.push(ViewedImage {
                path: path.into(),
                pending,
                dimensions,
            }),
        }
    }
    (!images.is_empty()).then(|| {
        row(
            format!("{group}:viewed-images"),
            None,
            RowKind::ViewedImages(images),
        )
    })
}

fn entries_of(works: &[&Work]) -> Vec<Arc<WorkEntry>> {
    works.iter().map(|work| Arc::clone(&work.entry)).collect()
}

fn last_ordinal(works: &[&Work]) -> Option<u64> {
    works
        .last()
        .map(|work| head(&work.entry.source.item).ordinal)
}

fn details_row(group: &str, works: &[&Work]) -> Arc<Row> {
    row(
        format!("{group}:details"),
        last_ordinal(works),
        RowKind::Work(WorkRow {
            entries: entries_of(works),
            expanded_tool_group: true,
            display_label: None,
        }),
    )
}

/// Lookups give way to a running call that changes something.
fn latest_running<'a>(works: &[&'a Work], running: impl Fn(&Work) -> bool) -> Option<&'a Work> {
    let mut latest = None;
    for &work in works.iter().rev() {
        if !running(work) {
            continue;
        }
        let lookup = matches!(
            work.action,
            Action::Read | Action::FileSearch | Action::CodeSearch
        );
        if latest.is_none() {
            if !lookup {
                return Some(work);
            }
            latest = Some(work);
        } else if !lookup && work.action != Action::Update {
            return Some(work);
        }
    }
    latest
}

fn live_row(
    key: impl Into<Text>,
    chat: &Chat<'_>,
    current: &Work,
    works: &[&Work],
    group_id: Text,
    active: bool,
    thought: Option<Text>,
) -> Arc<Row> {
    let expanded = chat.view.expanded_group_ids.contains(&*group_id);
    row(
        key,
        last_ordinal(works),
        RowKind::WorkLive(Box::new(WorkLiveRow {
            entry: Arc::clone(&current.entry),
            label: current.live_label(active, chat.paths()).into(),
            entries: entries_of(works),
            group_id,
            expanded,
            active,
            thought,
        })),
    )
}

struct AgentState {
    /// Per turn: subagents of a settled turn still running.
    running_by_run: HashMap<String, usize>,
    disclosures: HashMap<usize, AgentDisclosure>,
    working: Option<WorkingAgents>,
}

struct Collapsed {
    entries: HashSet<usize>,
    /// Every entry of a closed fold, hidden or not.
    members: HashSet<usize>,
    superseded: HashSet<usize>,
}

impl Collapsed {
    fn hides(&self, index: usize) -> bool {
        self.entries.contains(&index) || self.superseded.contains(&index)
    }

    fn reveal(&mut self, index: usize) {
        self.entries.remove(&index);
        self.superseded.remove(&index);
    }
}

fn agents(
    entries: &[Entry],
    groups: &folds::Groups<'_>,
    chat: &Chat<'_>,
    collapsed_set: &mut Collapsed,
) -> AgentState {
    let mut state = AgentState {
        running_by_run: HashMap::new(),
        disclosures: HashMap::new(),
        working: None,
    };
    let unsettled = chat.unsettled();
    for group in &groups.groups {
        let active = chat.is_working
            && (matches!(group.key, Key::Run(run) if Some(run) == unsettled)
                || chat.runless_active && groups.runless == Some(group.key));
        let mut ids = Vec::new();
        let mut running = Vec::new();
        let mut settled = Vec::new();
        let mut items = Vec::new();
        for &index in &group.entries {
            let entry = &entries[index];
            let (Kind::Event, item @ TurnItem::Subagent(v)) = (&entry.kind, entry.item()) else {
                continue;
            };
            ids.push(index);
            items.push(item);
            let asking = v.child_thread_id.as_ref().is_some_and(|thread| {
                chat.subagent_requests
                    .iter()
                    .any(|(id, _)| id == thread.as_str())
            });
            if matches!(v.status, Status::Failed | Status::Waiting) || asking {
                collapsed_set.reveal(index);
                continue;
            }
            if !collapsed_set.hides(index) {
                if is_active(v.status) {
                    running.push(index);
                } else {
                    settled.push(index);
                }
            }
        }
        if ids.is_empty() {
            continue;
        }
        let run = group.key.text();
        let group_id = format!("collapsed-work:{run}");
        let collapsed = active && chat.view.expanded_group_ids.contains(&group_id);
        let live = subagent::count_live(items);
        if active {
            state.working = Some(WorkingAgents {
                running: live,
                group_id: group_id.into(),
                expanded: !collapsed,
            });
        } else {
            state.running_by_run.insert(run.to_string(), live);
        }
        let count = (running.len() + settled.len()).saturating_sub(INLINE_AGENT_LIMIT);
        let list_id = format!("agents:{run}");
        let expanded = chat.view.expanded_group_ids.contains(&list_id);
        if collapsed || count > 0 && !expanded {
            let skip = if collapsed { 0 } else { INLINE_AGENT_LIMIT };
            collapsed_set
                .entries
                .extend(running.iter().chain(&settled).skip(skip));
        }
        if !collapsed
            && count > 0
            && let Some(&last) = ids.iter().rev().find(|&&index| !collapsed_set.hides(index))
        {
            state.disclosures.insert(
                last,
                AgentDisclosure {
                    group_id: list_id.into(),
                    count,
                    expanded,
                },
            );
        }
        if collapsed {
            for &index in &group.entries {
                let entry = &entries[index];
                if let Some(work) = entry.work()
                    && !shown_as_final_answer_only(entry, chat.pending_approvals)
                    && !work.entry.failed
                {
                    collapsed_set.entries.insert(index);
                }
            }
        }
    }
    state
}

/// The work in progress at the end of the chat, shown as one line.
#[derive(Default)]
struct ActiveTail {
    /// Entries the line stands for, or that the thinking row does.
    hidden: HashSet<usize>,
    /// The entry the line is placed before, and its rows.
    placement: Option<usize>,
    rows: Vec<Arc<Row>>,
    keeps_live: bool,
    /// Set when the latest call failed, with the group it opens.
    failed: Option<(Text, Vec<usize>)>,
}

#[derive(Default)]
struct Compactions<'a> {
    stopped_by: HashMap<&'a str, &'a OrchestrationV2ThreadReference>,
    /// Runs that are a compaction command, and why each ran.
    runs: HashMap<&'a str, Option<IdleCompaction>>,
    compacted: HashSet<&'a str>,
    /// Entry index to the idle time before a resume compaction.
    resumed_after: HashMap<usize, String>,
}

fn compactions(entries: &[Entry]) -> Compactions<'_> {
    let mut found = Compactions::default();
    let mut pending_age: HashMap<&str, String> = HashMap::new();
    for (index, entry) in entries.iter().enumerate() {
        match (&entry.kind, entry.item()) {
            (Kind::Message(_), TurnItem::UserMessage(v)) => {
                if let Some(run) = entry.run_id()
                    && message::is_compaction_command(v)
                {
                    found.runs.insert(run, message::idle_compaction(v));
                }
            }
            (Kind::Event, TurnItem::RunInterruptRequest(v)) => {
                if let (Some(run), Some(by)) = (entry.run_id(), &v.stopped_by) {
                    found.stopped_by.insert(run, by);
                }
            }
            (Kind::Work(_), item) => {
                let Some(run) = entry.run_id() else {
                    continue;
                };
                if entry.is_compaction() {
                    found.compacted.insert(run);
                    if let Some(age) = pending_age.remove(run) {
                        found.resumed_after.insert(index, age);
                    }
                }
                if let Some(age) =
                    message::question_answer(item).and_then(message::resume_compaction_age)
                {
                    pending_age.insert(run, age);
                }
            }
            _ => {}
        }
    }
    found
}

struct Builder<'c> {
    entries: &'c [Entry],
    rows: Vec<Arc<Row>>,
}

impl Builder<'_> {
    fn ordinal(&self, index: usize) -> Option<u64> {
        self.entries.get(index).and_then(Entry::ordinal)
    }

    fn deferred_ids(&self, members: &[usize], superseded: &HashSet<&str>) -> Vec<Text> {
        members
            .iter()
            .filter_map(|&index| {
                let entry = &self.entries[index];
                head(entry.work()?.item()).deferred?;
                let id = entry.source.source_item_id.as_str();
                (!superseded.contains(id)).then(|| id.into())
            })
            .collect()
    }
}

fn compaction_title(runs: &Compactions<'_>, run: Option<&str>, index: usize) -> Option<Text> {
    let run = run?;
    if let Some(Some(reason)) = runs.runs.get(run) {
        return Some(reason.title().into());
    }
    runs.resumed_after
        .get(&index)
        .map(|age| format!("Context compacted after {age} idle").into())
}

fn event_label(item: &TurnItem) -> Text {
    if let Some(title) = work::title(item) {
        return title.into();
    }
    match item {
        TurnItem::RunInterruptRequest(v) => v.message.as_str().into(),
        TurnItem::RunInterruptResult(v) => v.message.as_str().into(),
        TurnItem::Subagent(v) => subagent::prompt_title(&v.prompt).into(),
        _ => "".into(),
    }
}

fn message_row(
    chat: &Chat<'_>,
    entry: &Entry,
    role: Role,
    show_meta: bool,
    copy_streaming: bool,
    suppress_empty: bool,
) -> Arc<Row> {
    let item = entry.item();
    let (text_start, author) = match item {
        TurnItem::UserMessage(v) => {
            let shown = message::present(v);
            (shown.text_start, shown.author)
        }
        _ => (0, Author::Agent),
    };
    let updated_at = head(item).updated_at.epoch_millis();
    row(
        Arc::clone(&entry.id),
        entry.ordinal(),
        RowKind::Message(Box::new(MessageRow {
            role,
            source: Arc::clone(&entry.source),
            text_start,
            streaming: entry.is_streaming(),
            created_at: entry.created_at,
            updated_at,
            time: chat.time(if role == Role::User {
                entry.created_at
            } else {
                updated_at
            }),
            author,
            delivery: match item {
                TurnItem::UserMessage(v) => message::delivery(v, status_name(v.status), false),
                _ => None,
            },
            steer: role == Role::User && entry.is_steer(),
            show_assistant_meta: show_meta,
            assistant_meta_below: false,
            suppress_empty_response: suppress_empty,
            show_copy_button: show_meta,
            copy_streaming,
            revert_turn_count: None,
            grouped_with_next: false,
            grouped_with_previous: false,
            continues_steer: false,
        })),
    )
}

/// A steer the agent has not taken yet stays at the end of the chat.
pub(crate) fn pending_steer_row(chat: &Chat<'_>, entry: &Entry) -> Arc<Row> {
    message_row(chat, entry, Role::User, false, false, false)
}

fn working_row(
    chat: &Chat<'_>,
    agents: Option<&WorkingAgents>,
    started_at: Option<i64>,
    compacting: bool,
) -> Arc<Row> {
    row(
        WORKING_KEY,
        None,
        RowKind::Working(WorkingRow {
            started_at: started_at.or(chat.started_at),
            agents: agents.cloned(),
            compacting,
            preparing: false,
            background_setup: None,
        }),
    )
}

/// The last line the agent wrote or thought in its current response.
pub(crate) fn newest_words(entries: &[Entry]) -> Option<Text> {
    let from = folds::last_response_boundary(entries).map_or(0, |at| at + 1);
    entries[from..].iter().rev().find_map(|entry| {
        let text = match entry.item() {
            TurnItem::AssistantMessage(message) => &message.text,
            TurnItem::Reasoning(thought) => &thought.text,
            _ => return None,
        };
        let line = crate::thought::live_thought_line(text);
        (!line.is_empty()).then(|| line.into())
    })
}

pub(crate) fn build(input: &[Entry], chat: &Chat<'_>) -> Built {
    let entries = row_entries(input, chat);
    let entries = entries.as_slice();
    let latest = chat.latest;
    let unsettled = chat.unsettled();
    let view = chat.view;
    let zen = chat.settings.tool_call_visibility == ToolCallVisibility::Zen;
    let embedded: HashSet<&str> = entries
        .iter()
        .filter(|e| matches!(e.kind, Kind::HtmlRender(_) | Kind::McpApp(_)))
        .filter_map(Entry::run_id)
        .collect();
    let terminal = folds::terminal_assistant_ids(entries);
    let failed_runs = folds::failed_runs(entries, latest);
    let live_subagents = folds::live_subagent_ids(entries);
    let retained = folds::retained_assistant_ids(entries);
    let attempt_folds = folds::attempt_folds(entries, &failed_runs, &live_subagents, &retained);
    let superseded_work: HashSet<&str> = attempt_folds
        .iter()
        .flat_map(|fold| &fold.hidden)
        .filter(|&&i| {
            entries[i]
                .work()
                .is_some_and(|w| head(w.item()).deferred.is_some())
        })
        .map(|&i| entries[i].source.source_item_id.as_str())
        .collect();
    let active_runs = folds::active_response_runs(entries, unsettled, chat.is_working);
    let runless_active = chat.is_working && chat.runless_active;
    let separate = folds::separate_wake_runs(latest, &active_runs);
    let groups = (!zen).then(|| folds::group_by_turn(entries, false, &separate));
    let (turn_folds, standalone) = match &groups {
        Some(groups) => {
            let mut kept = folds::fold_retained_ids(input, &separate);
            kept.extend(retained.iter().copied());
            let scope = FoldScope {
                latest,
                unfolded: &active_runs,
                runless_active,
                terminal: &terminal,
                live_subagents: &live_subagents,
                retained: &kept,
            };
            (
                folds::turn_folds(entries, groups, &scope),
                folds::standalone_trailing_ids(
                    entries,
                    groups,
                    &terminal,
                    &active_runs,
                    runless_active,
                ),
            )
        }
        None => (Vec::new(), HashSet::new()),
    };

    let mut collapsed = Collapsed {
        entries: groups
            .iter()
            .flat_map(|groups| groups.completed_wakes.iter().copied())
            .collect(),
        members: HashSet::new(),
        superseded: HashSet::new(),
    };
    for fold in &turn_folds {
        if !view.expanded_run_ids.contains(&fold.id) {
            collapsed.entries.extend(&fold.hidden);
            collapsed.members.extend(&fold.members);
        }
    }
    for fold in &attempt_folds {
        if !view.expanded_attempt_ids.contains(fold.attempt_id) {
            collapsed.superseded.extend(&fold.hidden);
        }
    }
    let pending = chat.pending_approvals;
    if !pending.is_empty() {
        for (index, entry) in entries.iter().enumerate() {
            if matches!(entry.kind, Kind::Work(_)) && pending_approval(entry, pending) {
                collapsed.reveal(index);
            }
        }
    }
    let run_is_active =
        |run: Option<&str>| run.map_or(runless_active, |run| active_runs.contains(run));
    let in_active_run = |work: &Work| {
        chat.is_working
            && work.status() == Some(ToolStatus::InProgress)
            && head(work.item())
                .run_id
                .map_or(runless_active, |run| Some(run) == unsettled)
    };
    let header = if chat.is_working {
        folds::last_response_boundary(entries).map_or(0, |at| at + 1)
    } else {
        entries.len()
    };
    let agent_state = match &groups {
        Some(groups) => agents(entries, groups, chat, &mut collapsed),
        None => AgentState {
            running_by_run: HashMap::new(),
            disclosures: HashMap::new(),
            working: None,
        },
    };
    let working_agents = agent_state.working.as_ref();
    let agents_open = working_agents.is_none_or(|agents| agents.expanded);

    let visibility = chat.settings.tool_call_visibility;
    let hidden_deferred = |entry: &Entry| {
        matches!(
            visibility,
            ToolCallVisibility::HideSuccessful | ToolCallVisibility::HideAll
        ) && entry
            .work()
            .is_some_and(|work| hidden_by_visibility(work, visibility))
    };
    let standalone_notification = |entry: &Entry| {
        entry.is_notification()
            && !(chat.is_working
                && run_is_active(entry.run_id())
                && folds::is_command_completion(entry.item()))
    };
    let turn_fold_at: HashMap<usize, &Fold> =
        turn_folds.iter().map(|fold| (fold.anchor, fold)).collect();
    let attempt_fold_at: HashMap<usize, &folds::AttemptFold<'_>> = attempt_folds
        .iter()
        .map(|fold| (fold.anchor, fold))
        .collect();
    // Work that stands on its own line and ends a group.
    let stands_alone = |index: usize, entry: &Entry, work: &Work| {
        let item = work.item();
        pending_approval(entry, pending)
            || work.entry.tone == Tone::Error
            || is_runtime_error(item)
            || matches!(item, TurnItem::SystemNotice(_) | TurnItem::TodoList(_))
            || standalone_notification(entry)
            || message::question_answer(item).is_some()
            || collapsed.hides(index)
            || turn_fold_at.contains_key(&index)
            || attempt_fold_at.contains_key(&index)
    };

    let mut tail = ActiveTail::default();
    if chat.is_working && agents_open && (unsettled.is_some() || runless_active) {
        let mut indices = Vec::new();
        let mut attempt: Option<Option<&str>> = None;
        for index in (header..entries.len()).rev() {
            let entry = &entries[index];
            let Some(work) = entry.work() else {
                break;
            };
            if hidden_deferred(entry)
                || stands_alone(index, entry, work)
                || !run_is_active(entry.run_id())
                || entry.is_compaction()
            {
                break;
            }
            let own = entry.attempt.as_ref().map(|a| &*a.id);
            if *attempt.get_or_insert(own) != own {
                break;
            }
            indices.push(index);
        }
        indices.reverse();
        let visible: Vec<(usize, &Work)> = indices
            .iter()
            .filter_map(|&i| Some((i, entries[i].work()?)))
            .filter(|(_, work)| work.is_visible_in_group(true))
            .collect();
        let works: Vec<&Work> = visible.iter().map(|&(_, work)| work).collect();
        let latest_visible = visible
            .iter()
            .rev()
            .find(|(i, _)| !entries[*i].is_notification())
            .copied();
        let running = latest_running(&works, Work::is_active_turn_activity);
        let keeps_live = running.is_some()
            || latest_visible.is_some_and(|(_, work)| work.succeeded()) && pending.is_empty();
        let failed = running.is_none()
            && latest_visible.is_some_and(|(_, work)| {
                work.status() != Some(ToolStatus::Declined) && work.entry.failed
            });
        if let Some(&anchor) = indices.first() {
            let group_id = group_key(&entries[anchor].id);
            if let Some((placement, current)) = latest_visible
                && !failed
            {
                let thought = works
                    .iter()
                    .rev()
                    .find_map(|work| {
                        let TurnItem::Reasoning(v) = work.item() else {
                            return None;
                        };
                        (!v.text.trim().is_empty())
                            .then(|| Text::from(crate::thought::live_thought_line(&v.text)))
                    })
                    .filter(|line| !line.is_empty());
                let key: Text = if keeps_live {
                    LIVE_ACTIVITY_KEY.into()
                } else {
                    format!("work-live:{}", entries[anchor].id).into()
                };
                let live = live_row(
                    key,
                    chat,
                    running.unwrap_or(current),
                    &works,
                    Arc::clone(&group_id),
                    keeps_live,
                    thought,
                );
                tail.rows.push(live);
                if view.expanded_group_ids.contains(&*group_id) {
                    tail.rows.push(details_row(&group_id, &works));
                }
                tail.rows.extend(viewed_images_row(&group_id, &works));
                tail.placement = Some(placement);
                tail.keeps_live = keeps_live;
                tail.hidden.extend(&indices);
            } else if failed {
                tail.hidden.extend(&indices);
                tail.failed = Some((group_id, visible.iter().map(|&(i, _)| i).collect()));
            }
        }
    }

    let compaction = compactions(entries);
    let active_compaction = entries
        .iter()
        .enumerate()
        .find(|(_, entry)| entry.is_compaction() && entry.work().is_some_and(&in_active_run));
    let compaction_run =
        chat.is_working && unsettled.is_some_and(|run| compaction.runs.contains_key(run));
    let finished = compaction_run
        && unsettled.is_some_and(|run| compaction.compacted.contains(run))
        && active_compaction.is_none();
    let only_finished = finished
        && !entries.iter().any(|entry| {
            entry.output_run_id().is_some()
                && entry.output_run_id() == unsettled
                && !entry.is_compaction()
                && !matches!(entry.item(), TurnItem::UserMessage(v) if message::is_compaction_command(v))
        });
    let running_compaction = if compaction_run && !finished {
        unsettled
    } else {
        None
    };
    let on_return = running_compaction
        .is_some_and(|run| compaction.runs.get(run) == Some(&Some(IdleCompaction::OnReturn)));
    let resume = active_compaction.filter(|(index, entry)| {
        entry.run_id().is_some() && compaction.resumed_after.contains_key(index)
    });
    let active_compaction_run = if on_return {
        running_compaction
    } else {
        resume.and_then(|(_, entry)| entry.run_id())
    };
    let ended = latest.filter(|l| l.turn_ended).map(|l| l.id.as_str());
    let zen_landed = zen
        && ended.is_some_and(|run| {
            entries
                .iter()
                .rposition(|e| e.output_run_id() == Some(run))
                .is_some_and(|at| at >= header)
        });
    let suppressed = only_finished
        || zen_landed
        || running_compaction.is_some() && active_compaction_run.is_none();
    let new_working_row = || {
        (!suppressed).then(|| {
            working_row(
                chat,
                working_agents,
                resume
                    .filter(|_| !on_return)
                    .map(|(_, entry)| entry.created_at),
                active_compaction_run.is_some(),
            )
        })
    };
    let has_active_compaction = active_compaction.is_some() || compaction_run && !finished;

    let mut builder = Builder {
        entries,
        rows: Vec::with_capacity(entries.len()),
    };
    let mut has_activity = false;
    let mut last_compaction_run: Option<&str> = None;
    let mut index = 0;
    while index < entries.len() {
        let entry = &entries[index];
        let at = index;
        index += 1;
        if chat.is_working && at == header {
            builder.rows.extend(new_working_row());
        }
        if tail.placement == Some(at) {
            has_activity |= tail.keeps_live;
            builder.rows.append(&mut tail.rows);
        }
        if let Some(fold) = turn_fold_at.get(&at) {
            let expanded = view.expanded_run_ids.contains(&fold.id);
            let history = if expanded {
                builder.ordinal(at)
            } else {
                fold.hidden.last().and_then(|&i| builder.ordinal(i))
            };
            let deferred = builder.deferred_ids(&fold.members, &superseded_work);
            builder.rows.push(row(
                format!("turn-fold:{}", fold.id),
                history,
                RowKind::TurnFold(Box::new(TurnFoldRow {
                    fold_id: fold.id.as_str().into(),
                    created_at: fold.created_at,
                    label: fold.label.as_str().into(),
                    expanded,
                    running_agents: agent_state.running_by_run.get(&fold.id).copied(),
                    deferred_work_item_ids: deferred,
                })),
            ));
        }
        if matches!(entry.kind, Kind::Event)
            && match entry.item() {
                TurnItem::RunInterruptRequest(_) => true,
                TurnItem::RunInterruptResult(_) => entry.run_id().is_some_and(|run| {
                    compaction.runs.contains_key(run) && compaction.compacted.contains(run)
                }),
                _ => false,
            }
        {
            continue;
        }
        if collapsed.entries.contains(&at) || hidden_deferred(entry) {
            continue;
        }
        if let Some(fold) = attempt_fold_at.get(&at) {
            let expanded = view.expanded_attempt_ids.contains(fold.attempt_id);
            let history = if expanded {
                builder.ordinal(at)
            } else {
                fold.hidden.last().and_then(|&i| builder.ordinal(i))
            };
            let deferred = fold
                .hidden
                .iter()
                .filter(|&&i| {
                    entries[i]
                        .work()
                        .is_some_and(|w| head(w.item()).deferred.is_some())
                })
                .map(|&i| entries[i].source.source_item_id.as_str().into())
                .collect();
            builder.rows.push(row(
                format!("attempt-fold:{}", fold.attempt_id),
                history,
                RowKind::AttemptFold(Box::new(AttemptFoldRow {
                    run_id: fold.run_id.into(),
                    attempt_id: fold.attempt_id.into(),
                    label: "Superseded attempt".into(),
                    expanded,
                    deferred_work_item_ids: deferred,
                })),
            ));
        }
        if collapsed.superseded.contains(&at) || tail.hidden.contains(&at) {
            continue;
        }
        let history = entry.ordinal();
        match &entry.kind {
            Kind::Work(work) if entry.is_compaction() => {
                let active = in_active_run(work);
                let run = entry.run_id();
                if active && active_compaction_run.is_some() && run == active_compaction_run {
                    continue;
                }
                let TurnItem::Compaction(item) = work.item() else {
                    continue;
                };
                let reason = run.and_then(|run| compaction.runs.get(run).copied().flatten());
                let failed = item.status == Status::Failed;
                let compacted = !(active && reason.is_some())
                    && !matches!(
                        item.status,
                        Status::Failed | Status::Cancelled | Status::Interrupted
                    )
                    && !is_active(item.status);
                let next = row(
                    Arc::clone(&entry.id),
                    history,
                    RowKind::Compaction(Box::new(CompactionRow {
                        label: match reason.filter(|_| active) {
                            Some(reason) => reason.running_label().into(),
                            None => Arc::clone(&work.raw_label),
                        },
                        token_counts: work::token_counts(work.item())
                            .map(|(before, after)| (before.into(), after.into())),
                        active,
                        title: compaction_title(&compaction, run, at),
                        compacted,
                        failed,
                        failure: item
                            .summary
                            .as_deref()
                            .map(str::trim)
                            .filter(|text| failed && !text.is_empty())
                            .map(Into::into),
                        run_id: run.map(Into::into),
                    })),
                );
                let replaces = last_compaction_run == run
                    && matches!(
                        builder.rows.last().map(|row| &row.kind),
                        Some(RowKind::Compaction(previous)) if !previous.failed
                    );
                if replaces {
                    builder.rows.pop();
                }
                builder.rows.push(next);
                last_compaction_run = run;
            }
            Kind::Work(work) => {
                let run = entry.run_id();
                if message::question_answer(work.item())
                    .and_then(message::resume_compaction_age)
                    .is_some()
                    && run.is_some_and(|run| compaction.compacted.contains(run))
                {
                    continue;
                }
                let item = work.item();
                let failed_error =
                    |w: &Work| matches!(w.item(), TurnItem::Error(v) if v.status == Status::Failed);
                if pending_approval(entry, pending)
                    || failed_error(work)
                    || work.entry.tone == Tone::Error
                    || is_runtime_error(item)
                    || matches!(item, TurnItem::SystemNotice(_) | TurnItem::TodoList(_))
                    || standalone_notification(entry)
                    || message::question_answer(item).is_some()
                {
                    builder.rows.push(row(
                        Arc::clone(&entry.id),
                        history,
                        RowKind::Work(WorkRow {
                            entries: vec![Arc::clone(&work.entry)],
                            expanded_tool_group: false,
                            display_label: None,
                        }),
                    ));
                    continue;
                }
                let mut members: Vec<(usize, &Work)> = vec![(at, work)];
                if !standalone.contains(&*entry.id) {
                    while index < entries.len() && index != header {
                        let next = &entries[index];
                        let Some(other) = next.work() else {
                            break;
                        };
                        if standalone.contains(&*next.id)
                            || hidden_deferred(next)
                            || next.is_compaction()
                            || failed_error(other)
                            || stands_alone(index, next, other)
                            || tail.hidden.contains(&index)
                            || next.run_id() != run
                            || next.attempt.as_ref().map(|a| &a.id)
                                != entry.attempt.as_ref().map(|a| &a.id)
                        {
                            break;
                        }
                        members.push((index, other));
                        index += 1;
                    }
                }
                members.retain(|&(_, work)| {
                    let stale_in_failed_run = work.status() == Some(ToolStatus::InProgress)
                        && head(work.item())
                            .run_id
                            .is_some_and(|run| Some(run) != unsettled && failed_runs.contains(run));
                    work.is_visible_in_group(in_active_run(work) || stale_in_failed_run)
                });
                if members.is_empty() {
                    continue;
                }
                let works: Vec<&Work> = members.iter().map(|&(_, work)| work).collect();
                let group_id = group_key(&entry.id);
                let open = view.expanded_group_ids.contains(&*group_id);
                if let Some(running) = latest_running(&works, in_active_run) {
                    builder.rows.push(live_row(
                        format!("work-live:{}", entry.id),
                        chat,
                        running,
                        &works,
                        Arc::clone(&group_id),
                        true,
                        None,
                    ));
                    has_activity = true;
                    if open {
                        builder.rows.push(details_row(&group_id, &works));
                    }
                } else if let [single] = works.as_slice()
                    && (single.entry.tool_like
                        || matches!(single.item(), TurnItem::Notification(_)))
                {
                    let unnamed_edit = single.action == Action::Edit
                        && !matches!(single.item(), TurnItem::FileChange(v)
                        if matches!(
                            activity::file_change_operation(v).as_deref(),
                            Some("create" | "edit")
                        ));
                    let display_label = if unnamed_edit {
                        Some(summary::summarize(&works).0)
                    } else {
                        single.single_call_label()
                    };
                    builder.rows.push(row(
                        Arc::clone(&entry.id),
                        last_ordinal(&works),
                        RowKind::Work(WorkRow {
                            entries: entries_of(&works),
                            expanded_tool_group: false,
                            display_label: display_label.map(Into::into),
                        }),
                    ));
                } else {
                    builder
                        .rows
                        .push(toggle_row(&entry.id, run, &group_id, &works, open));
                    if open {
                        builder.rows.push(details_row(&group_id, &works));
                    }
                }
                builder.rows.extend(viewed_images_row(&group_id, &works));
            }
            Kind::Plan(status) => {
                if let TurnItem::ProposedPlan(v) = entry.item() {
                    builder.rows.push(row(
                        Arc::clone(&entry.id),
                        history,
                        RowKind::ProposedPlan(Box::new(ProposedPlanRow {
                            source: Arc::clone(&entry.source),
                            plan_id: v.plan_id.as_str().into(),
                            status: *status,
                            created_at: entry.created_at,
                            time: chat.time(entry.created_at),
                        })),
                    ));
                }
            }
            Kind::HtmlRender(render) => builder.rows.push(row(
                Arc::clone(&entry.id),
                history,
                RowKind::HtmlRender((**render).clone()),
            )),
            Kind::Sent(text) => builder.rows.push(row(
                Arc::clone(&entry.id),
                history,
                RowKind::SentMessage(Arc::clone(text)),
            )),
            Kind::McpApp(app) => builder.rows.push(row(
                Arc::clone(&entry.id),
                history,
                RowKind::McpApp(Box::new((**app).clone())),
            )),
            Kind::Event => {
                let item = entry.item();
                let disclosure = agent_state.disclosures.get(&at).cloned();
                if let TurnItem::Subagent(_) = item
                    && let Some(previous) = builder.rows.last_mut()
                    && matches!(&previous.kind, RowKind::Event(event)
                        if matches!(&event.source.item, TurnItem::Subagent(_))
                            && head(&event.source.item).run_id == head(item).run_id
                            && head(&event.source.item).provider_turn_id
                                == head(item).provider_turn_id)
                {
                    let previous = Arc::make_mut(previous);
                    previous.history_end_ordinal = history;
                    if let RowKind::Event(event) = &mut previous.kind {
                        if event.subagents.is_empty() {
                            event.subagents.push(Arc::clone(&event.source));
                        }
                        event.subagents.push(Arc::clone(&entry.source));
                        event.agent_disclosure = disclosure;
                    }
                    continue;
                }
                let stopped_by = entry
                    .run_id()
                    .filter(|_| matches!(item, TurnItem::RunInterruptResult(_)))
                    .and_then(|run| compaction.stopped_by.get(run))
                    .map(|&by| Arc::new(by.clone()));
                builder.rows.push(row(
                    Arc::clone(&entry.id),
                    history,
                    RowKind::Event(Box::new(EventRow {
                        source: Arc::clone(&entry.source),
                        label: event_label(item),
                        subagents: Vec::new(),
                        agent_disclosure: disclosure,
                        resource_summary: false,
                        stopped_by,
                    })),
                ));
            }
            Kind::Message(role) => {
                let role = *role;
                let run = entry.run_id();
                if let (Some(run), TurnItem::UserMessage(v)) = (run, entry.item())
                    && message::is_compaction_command(v)
                {
                    if !compaction.compacted.contains(run) && Some(run) != active_compaction_run {
                        let running = Some(run) == running_compaction;
                        let reason = compaction.runs.get(run).copied().flatten();
                        builder.rows.push(row(
                            format!("compaction:{run}"),
                            history,
                            RowKind::Compaction(Box::new(CompactionRow {
                                label: match (running, reason) {
                                    (true, Some(reason)) => reason.running_label(),
                                    (true, None) => "Compacting context",
                                    (false, _) => "Context compaction",
                                }
                                .into(),
                                token_counts: None,
                                active: running,
                                title: None,
                                compacted: false,
                                failed: false,
                                failure: None,
                                run_id: Some(run.into()),
                            })),
                        ));
                        last_compaction_run = Some(run);
                    }
                    continue;
                }
                let responding = role == Role::Assistant && run_is_active(run);
                let show_meta =
                    role == Role::Assistant && terminal.contains(&*entry.id) && !responding;
                let suppress_empty =
                    role == Role::Assistant && run.is_some_and(|run| embedded.contains(run));
                builder.rows.push(message_row(
                    chat,
                    entry,
                    role,
                    show_meta,
                    entry.is_streaming() || responding,
                    suppress_empty,
                ));
            }
        }
    }
    let mut rows = builder.rows;

    let end_working = (chat.is_working
        && header == entries.len()
        && !rows
            .iter()
            .any(|row| matches!(row.kind, RowKind::Working(_))))
    .then(new_working_row)
    .flatten();

    let mut after = Vec::new();
    let reply_streaming = entries.last().is_some_and(Entry::is_streaming);
    let failed = tail.failed.as_ref();
    if chat.is_working
        && latest.is_none_or(|latest| !latest.turn_ended)
        && agents_open
        && !reply_streaming
        && !has_active_compaction
        && !only_finished
        && !chat.setup_owns_slot
        && (failed.is_some() || !has_activity && pending.is_empty())
    {
        let preview = zen.then(|| newest_words(input)).flatten();
        match failed {
            Some((group_id, visible)) => {
                let works: Vec<&Work> = visible.iter().filter_map(|&i| entries[i].work()).collect();
                let open = view.expanded_group_ids.contains(&**group_id);
                after.push(row(
                    LIVE_ACTIVITY_KEY,
                    None,
                    RowKind::Thinking(ThinkingRow {
                        label: None,
                        preview,
                        group_id: Some(Arc::clone(group_id)),
                        expanded: open,
                    }),
                ));
                if open {
                    after.push(details_row(group_id, &works));
                }
                after.extend(viewed_images_row(group_id, &works));
            }
            None => {
                let waiting = unsettled.map_or(0, |run| waiting_on(input, run));
                let label = match waiting {
                    0 => None,
                    1 => Some("Waiting on a subagent".into()),
                    count => Some(format!("Waiting on {count} subagents").into()),
                };
                after.push(row(
                    LIVE_ACTIVITY_KEY,
                    None,
                    RowKind::Thinking(ThinkingRow {
                        label,
                        preview,
                        group_id: None,
                        expanded: false,
                    }),
                ));
            }
        }
    }

    attach_created_threads(&mut rows, entries, &collapsed.members);
    attach_trailing_groups(&mut rows);
    for index in 0..rows.len() {
        link(&mut rows, index);
    }
    let ids = |members: &[usize]| {
        members
            .iter()
            .map(|&i| Arc::clone(&entries[i].id))
            .collect()
    };
    let folds = turn_folds
        .iter()
        .map(|fold| (FoldRef::Turn(fold.id.as_str().into()), ids(&fold.members)))
        .chain(
            attempt_folds
                .iter()
                .map(|fold| (FoldRef::Attempt(fold.attempt_id.into()), ids(&fold.hidden))),
        )
        .collect();
    Built {
        rows,
        end_working,
        after,
        folds,
    }
}

/// Subagents still running at the end of the unsettled run.
fn waiting_on(input: &[Entry], run: &str) -> usize {
    let entries = without_delegation_rows(input.to_vec());
    let mut items = Vec::new();
    for entry in entries.iter().rev() {
        if let TurnItem::AssistantMessage(v) = entry.item()
            && !v.streaming
            && entry.run_id() == Some(run)
        {
            continue;
        }
        if !matches!(entry.kind, Kind::Event)
            || !matches!(entry.item(), TurnItem::Subagent(_))
            || entry.run_id() != Some(run)
        {
            break;
        }
        items.push(entry.item());
    }
    subagent::count_live(items)
}

fn toggle_row(
    entry_id: &str,
    run: Option<&str>,
    group_id: &Text,
    works: &[&Work],
    expanded: bool,
) -> Arc<Row> {
    let source = works
        .iter()
        .find_map(|work| work.entry.tool_source.as_ref());
    let source_icon = source.and_then(|source| {
        works
            .iter()
            .find_map(|work| {
                work.entry
                    .tool_source
                    .as_ref()
                    .filter(|own| own.key == source.key)
                    .and(work.entry.tool_icon.as_ref())
            })
            .or(source.icon.as_ref())
    });
    let surface = works
        .iter()
        .find(|work| work.entry.tool_source.is_some())
        .and_then(|work| work.entry.surface)
        .or_else(|| works.iter().rev().find_map(|work| work.entry.surface));
    let icon = source_icon.or_else(|| {
        works
            .iter()
            .rev()
            .find_map(|work| work.entry.tool_icon.as_ref())
    });
    let summary: Text = match works {
        [single] if !single.entry.tool_like => Arc::clone(&single.raw_label),
        _ => summary::summarize(works).0.into(),
    };
    row(
        format!("work-toggle:{entry_id}"),
        last_ordinal(works),
        RowKind::WorkToggle(Box::new(WorkToggleRow {
            group_id: Arc::clone(group_id),
            run_id: run.map(Into::into),
            hidden_count: works.len(),
            expanded,
            created_at: works.first().map_or(0, |work| work.entry.created_at),
            summary,
            summary_kind: summary::kind(works),
            icon: icon.cloned(),
            surface,
            tool_source: source.cloned(),
            has_failure: works
                .iter()
                .rev()
                .find(|work| work.entry.tool_like)
                .is_some_and(|work| work.entry.failed),
        })),
    )
}

/// Repeats the threads a turn created under its answer.
fn attach_created_threads(rows: &mut Vec<Arc<Row>>, entries: &[Entry], folded: &HashSet<usize>) {
    let mut created: HashMap<&str, Vec<(usize, &Entry)>> = HashMap::new();
    for (index, entry) in entries.iter().enumerate() {
        if matches!(entry.item(), TurnItem::ThreadCreated(_))
            && matches!(entry.kind, Kind::Work(_) | Kind::Event)
            && let Some(run) = entry.run_id()
        {
            created.entry(run).or_default().push((index, entry));
        }
    }
    if created.is_empty() {
        return;
    }
    let terminal_at = |row: &Row| match &row.kind {
        RowKind::Message(message) if message.show_assistant_meta => {
            head(&message.source.item).run_id.map(str::to_owned)
        }
        _ => None,
    };
    let terminals: HashMap<String, usize> = rows
        .iter()
        .enumerate()
        .filter_map(|(index, row)| Some((terminal_at(row)?, index)))
        .collect();
    let folded_ids: HashSet<&str> = folded.iter().map(|&i| &*entries[i].id).collect();
    let mut next = Vec::with_capacity(rows.len());
    for (index, current) in std::mem::take(rows).into_iter().enumerate() {
        if let RowKind::Event(event) = &current.kind
            && let TurnItem::ThreadCreated(item) = &event.source.item
            && let Some(&terminal) = item
                .run_id
                .as_ref()
                .and_then(|run| terminals.get(run.as_str()))
            && (folded_ids.contains(&*current.key) || index > terminal)
        {
            continue;
        }
        let run = terminal_at(&current);
        next.push(current);
        for &(_, entry) in run
            .as_deref()
            .and_then(|run| created.get(run))
            .into_iter()
            .flatten()
        {
            next.push(row(
                format!("summary:{}", entry.id),
                entry.ordinal(),
                RowKind::Event(Box::new(EventRow {
                    source: Arc::clone(&entry.source),
                    label: event_label(entry.item()),
                    subagents: Vec::new(),
                    agent_disclosure: None,
                    resource_summary: true,
                    stopped_by: None,
                })),
            ));
        }
    }
    *rows = next;
}

/// Moves an answer's meta line below the tool rows of the same run that follow it.
fn attach_trailing_groups(rows: &mut Vec<Arc<Row>>) {
    let mut index = 0;
    while index < rows.len() {
        let at = index;
        index += 1;
        let RowKind::Message(message) = &rows[at].kind else {
            continue;
        };
        if message.role != Role::Assistant || !message.show_assistant_meta {
            continue;
        }
        let Some(run) = head(&message.source.item).run_id.map(str::to_owned) else {
            continue;
        };
        let run = Some(run.as_str());
        let mut last = None;
        for (next, row) in rows.iter().enumerate().skip(at + 1) {
            let trails = match &row.kind {
                RowKind::Message(_) => break,
                RowKind::WorkToggle(toggle) => toggle.run_id.as_deref() == run,
                RowKind::Event(event) => {
                    (event.resource_summary
                        || matches!(event.source.item, TurnItem::RunInterruptResult(_)))
                        && head(&event.source.item).run_id == run
                }
                RowKind::Work(work) => {
                    !work.expanded_tool_group
                        && work
                            .entries
                            .iter()
                            .any(|e| head(&e.source.item).run_id == run)
                        && work.entries.iter().any(|e| {
                            e.tool_like
                                || matches!(&e.source.item, TurnItem::Error(v)
                                    if v.status == Status::Failed)
                        })
                }
                _ => false,
            };
            if trails {
                last = Some(next);
            }
        }
        let Some(last) = last else {
            continue;
        };
        let meta = AssistantMetaRow {
            source: Arc::clone(&message.source),
            time: Arc::clone(&message.time),
            show_copy_button: message.show_copy_button,
            copy_streaming: message.copy_streaming,
        };
        let key = format!("assistant-meta:{}", rows[at].key);
        if let RowKind::Message(message) = &mut Arc::make_mut(&mut rows[at]).kind {
            message.show_assistant_meta = false;
            message.show_copy_button = false;
            message.assistant_meta_below = true;
        }
        rows.insert(last + 1, row(key, None, RowKind::AssistantMeta(meta)));
    }
}

fn is_work_log(row: &Row) -> bool {
    match &row.kind {
        RowKind::Work(_) | RowKind::WorkToggle(_) | RowKind::WorkLive(_) | RowKind::Thinking(_) => {
            true
        }
        RowKind::Event(event) => matches!(
            event.source.item,
            TurnItem::RunInterruptResult(_) | TurnItem::Subagent(_)
        ),
        _ => false,
    }
}

fn own_message(row: Option<&Arc<Row>>) -> Option<&MessageRow> {
    match &row?.kind {
        RowKind::Message(m) if m.role == Role::User && m.author == Author::You => Some(m),
        _ => None,
    }
}

/// Sets what a row's neighbors decide: whether it joins them.
pub(crate) fn link(rows: &mut [Arc<Row>], index: usize) {
    let Some(current) = rows.get(index) else {
        return;
    };
    let next = rows.get(index + 1);
    let continues = is_work_log(current) && next.is_some_and(|next| is_work_log(next));
    let grouping = own_message(Some(current)).map(|message| {
        let previous = own_message(index.checked_sub(1).and_then(|at| rows.get(at)));
        let with_next = own_message(next).is_some();
        let with_previous = previous.is_some();
        let continues_steer = message.steer && previous.is_some_and(|previous| previous.steer);
        let delivery = match &message.source.item {
            TurnItem::UserMessage(v) => {
                message::delivery(v, status_name(v.status), continues_steer)
            }
            _ => None,
        };
        (with_next, with_previous, continues_steer, delivery)
    });
    let same_grouping = match (&current.kind, grouping) {
        (RowKind::Message(m), Some(wanted)) => {
            (
                m.grouped_with_next,
                m.grouped_with_previous,
                m.continues_steer,
                m.delivery,
            ) == wanted
        }
        _ => true,
    };
    if current.continues_work_log == continues && same_grouping {
        return;
    }
    let row = Arc::make_mut(&mut rows[index]);
    row.continues_work_log = continues;
    if let (RowKind::Message(m), Some(wanted)) = (&mut row.kind, grouping) {
        (
            m.grouped_with_next,
            m.grouped_with_previous,
            m.continues_steer,
            m.delivery,
        ) = wanted;
    }
}

/// The text a detail view of a work line shows.
pub(crate) fn entry_detail(entry: &WorkEntry, paths: Paths<'_>) -> Option<String> {
    let work = Work::new(&entry.source, paths);
    work::expanded_body(&work, paths)
}
