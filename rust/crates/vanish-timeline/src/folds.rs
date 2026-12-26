//! Grouping a chat's entries into turns and working out what each settled turn hides.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

use vanish_contracts::{
    OrchestrationV2NotificationSource as NotificationSource, OrchestrationV2TurnItem as TurnItem,
    OrchestrationV2TurnItemStatus as Status,
};

use crate::entry::{Entry, Kind};
use crate::item::head;
use crate::retained::{Phase, Reply, retained_replies};
use crate::row::Role;
use crate::subagent::{WakeMatcher, is_live};
use crate::text::wire;
use crate::time::format_duration;

/// What a turn group or an answer is counted under: a run, or the prompt that
/// no run has picked up.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Key<'a> {
    Run(&'a str),
    /// The id of the entry that started the response.
    Runless(&'a str),
}

impl<'a> Key<'a> {
    pub(crate) fn text(self) -> Cow<'a, str> {
        match self {
            Self::Run(run) => Cow::Borrowed(run),
            Self::Runless(entry) => Cow::Owned(format!("runless:{entry}")),
        }
    }
}

/// The latest run, as far as the rows look at it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct LatestRun {
    pub id: String,
    pub status: String,
    pub started_at: Option<i64>,
    pub completed_at: Option<i64>,
    /// The provider finished its turn, though the run is still open.
    pub turn_ended: bool,
}

/// The run that is not settled yet.
pub(crate) fn unsettled_run<'a>(
    latest: Option<&'a LatestRun>,
    running: Option<&'a str>,
) -> Option<&'a str> {
    if running.is_some() {
        return running;
    }
    let latest = latest?;
    let settled = latest.completed_at.is_some()
        && !matches!(latest.status.as_str(), "running" | "starting" | "waiting");
    (!settled).then_some(latest.id.as_str())
}

/// The last assistant message of each response.
pub(crate) fn terminal_assistant_ids(entries: &[Entry]) -> HashSet<&str> {
    let mut single: Option<((Option<&str>, usize), &str)> = None;
    let mut last: HashMap<(Option<&str>, usize), &str> = HashMap::new();
    let mut prompts = 0;
    for entry in entries {
        match entry.kind {
            Kind::Message(Role::User) => prompts += 1,
            Kind::Message(Role::Assistant) => {
                if matches!(entry.item(), TurnItem::AssistantMessage(v) if v.delivery.is_some()) {
                    continue;
                }
                let run = entry.run_id();
                let key = (run, if run.is_some() { 0 } else { prompts });
                if last.is_empty() {
                    match single {
                        None => single = Some((key, &entry.id)),
                        Some((prev_key, _)) if prev_key == key => single = Some((key, &entry.id)),
                        Some((prev_key, prev_id)) => {
                            last.insert(prev_key, prev_id);
                            last.insert(key, &entry.id);
                            single = None;
                        }
                    }
                } else {
                    last.insert(key, &entry.id);
                }
            }
            _ => {}
        }
    }
    if let Some((_, id)) = single {
        let mut set = HashSet::with_capacity(1);
        set.insert(id);
        return set;
    }
    last.into_values().collect()
}

/// Final answers, and the last complete reply of an attempt that was replaced.
pub(crate) fn retained_assistant_ids(entries: &[Entry]) -> HashSet<&str> {
    let mut retained = HashSet::new();
    let mut last_output: HashMap<&str, &Entry> = HashMap::new();
    for entry in entries {
        if let TurnItem::AssistantMessage(v) = entry.item()
            && matches!(entry.kind, Kind::Message(_))
            && v.phase
                .as_ref()
                .is_some_and(|phase| wire(phase) == "final_answer")
        {
            retained.insert(&*entry.id);
        }
        let Some(attempt) = entry.attempt.as_deref().filter(|a| a.superseded) else {
            continue;
        };
        match &entry.kind {
            Kind::Message(Role::User) => continue,
            Kind::Work(_)
                if matches!(
                    entry.item(),
                    TurnItem::SystemNotice(_) | TurnItem::Notification(_)
                ) =>
            {
                continue;
            }
            Kind::Message(_) | Kind::Work(_) => {}
            _ => continue,
        }
        last_output.insert(&attempt.id, entry);
    }
    for entry in last_output.into_values() {
        let (Kind::Message(_), TurnItem::AssistantMessage(v)) = (&entry.kind, entry.item()) else {
            continue;
        };
        let superseded_at = entry.attempt.as_deref().and_then(|a| a.completed_at);
        if !v.streaming
            && v.phase.is_none()
            && v.status == Status::Completed
            && let (Some(completed), Some(superseded)) = (v.completed_at, superseded_at)
            && completed.epoch_millis() < superseded
        {
            retained.insert(&*entry.id);
        }
    }
    retained
}

/// Forks, created threads and requests stay visible in a folded turn.
fn is_persistent_card(entry: &Entry) -> bool {
    matches!(entry.kind, Kind::Event)
        && matches!(
            entry.item(),
            TurnItem::Fork(_)
                | TurnItem::SecretRequest(_)
                | TurnItem::HandoffRequest(_)
                | TurnItem::LinkRequest(_)
        )
}

fn is_subagent_event(entry: &Entry) -> bool {
    matches!(entry.kind, Kind::Event) && matches!(entry.item(), TurnItem::Subagent(_))
}

/// Up to three subagents started together stay on screen while one runs.
pub(crate) fn live_subagent_ids(entries: &[Entry]) -> HashSet<&str> {
    let mut visible = HashSet::new();
    let mut at = 0;
    while at < entries.len() {
        if !is_subagent_event(&entries[at]) {
            at += 1;
            continue;
        }
        let mut end = at + 1;
        while end < entries.len() && is_subagent_event(&entries[end]) {
            let next = head(entries[end].item());
            let previous = head(entries[end - 1].item());
            if next.run_id != previous.run_id || next.provider_turn_id != previous.provider_turn_id
            {
                break;
            }
            end += 1;
        }
        let batch = &entries[at..end];
        if batch.len() <= INLINE_AGENT_LIMIT && batch.iter().any(|e| is_live(e.item())) {
            visible.extend(batch.iter().map(|e| &*e.id));
        }
        at = end;
    }
    visible
}

pub(crate) const INLINE_AGENT_LIMIT: usize = 3;

/// The last prompt or wake notification an answer is being written to.
pub(crate) fn last_response_boundary(entries: &[Entry]) -> Option<usize> {
    entries.iter().enumerate().rposition(|(index, entry)| {
        if !entry.starts_response() {
            return false;
        }
        if !is_command_completion(entry.item()) {
            return true;
        }
        index
            .checked_sub(1)
            .is_none_or(|previous| entries[previous].boundary_run_id() != entry.run_id())
    })
}

pub(crate) fn is_command_completion(item: &TurnItem) -> bool {
    matches!(item, TurnItem::Notification(v)
        if matches!(v.source, NotificationSource::Command(_)) && wire(&v.outcome) == "completed")
}

/// The runs whose response is still being written.
pub(crate) fn active_response_runs<'a>(
    entries: &'a [Entry],
    unsettled: Option<&'a str>,
    is_working: bool,
) -> HashSet<&'a str> {
    let mut runs = HashSet::new();
    let Some(unsettled) = unsettled else {
        return runs;
    };
    runs.insert(unsettled);
    if is_working {
        let start = last_response_boundary(entries).map_or(0, |at| at + 1);
        runs.extend(entries[start..].iter().filter_map(Entry::output_run_id));
    }
    runs
}

/// The run an entry belongs to when a turn folds.
fn fold_key<'a>(entry: &'a Entry, runless: Option<Key<'a>>) -> Option<Key<'a>> {
    let own = || entry.run_id().map(Key::Run).or(runless);
    match &entry.kind {
        Kind::Work(_) if matches!(entry.item(), TurnItem::SystemNotice(_)) => None,
        Kind::Message(Role::Assistant) | Kind::Work(_) => own(),
        Kind::Event if is_persistent_card(entry) || is_subagent_event(entry) => own(),
        _ => None,
    }
}

pub(crate) struct Group<'a> {
    pub key: Key<'a>,
    /// Indices into the grouped entries.
    pub entries: Vec<usize>,
    start_boundary: Option<i64>,
    anchor: usize,
    /// Where each steer interrupts, and the steer's own entry.
    steers: Vec<(usize, usize)>,
    wakes: Vec<(usize, Key<'a>)>,
}

impl Group<'_> {
    pub(crate) fn is_streaming(&self, entries: &[Entry]) -> bool {
        self.entries.iter().any(|&i| entries[i].is_streaming())
    }
}

pub(crate) struct Groups<'a> {
    pub groups: Vec<Group<'a>>,
    /// The key of the latest prompt, when no run has picked it up.
    pub runless: Option<Key<'a>>,
    /// Delegated task notifications folded into the turn that launched them.
    pub completed_wakes: Vec<usize>,
}

/// Entries that `group_by_turn` with `keep_response = true` adds beyond `keep_response = false`.
pub(crate) fn has_keep_response_entries(entries: &[Entry]) -> bool {
    entries.iter().any(|entry| {
        !matches!(entry.kind, Kind::Work(_) | Kind::Message(_))
            && !(matches!(entry.kind, Kind::Event)
                && (is_persistent_card(entry) || is_subagent_event(entry)))
    })
}

/// Groups entries by the turn they belong to. `keep_response` also groups what
/// a turn does not fold under the response it follows.
pub(crate) fn group_by_turn<'a>(
    entries: &'a [Entry],
    keep_response: bool,
    separate_wakes: &HashSet<&str>,
) -> Groups<'a> {
    let mut first_prompt: Option<(&str, usize)> = None;
    let mut prompt_index: HashMap<&str, usize> = HashMap::new();
    for (index, entry) in entries.iter().enumerate() {
        if entry.starts_response()
            && let Some(run) = entry.boundary_run_id()
        {
            if prompt_index.is_empty() {
                match first_prompt {
                    None => first_prompt = Some((run, index)),
                    Some((prev_run, _)) if prev_run == run => {}
                    Some((prev_run, prev_index)) => {
                        prompt_index.insert(prev_run, prev_index);
                        prompt_index.insert(run, index);
                    }
                }
            } else {
                prompt_index.entry(run).or_insert(index);
            }
        }
    }
    let prompt_at = |run: &str| {
        if prompt_index.is_empty() {
            first_prompt.filter(|&(r, _)| r == run).map(|(_, i)| i)
        } else {
            prompt_index.get(run).copied()
        }
    };
    let mut groups: Vec<Group<'a>> = Vec::new();
    let mut by_key: HashMap<Key<'a>, usize> = HashMap::new();
    let mut runless = None;
    let mut response: Option<Key<'a>> = None;
    let mut pending: Option<(i64, usize)> = None;
    let mut wake_target: HashMap<Key<'a>, Key<'a>> = HashMap::new();
    let mut completed_wakes = Vec::new();
    let mut matcher = WakeMatcher::default();
    let mut previous: Option<Key<'a>> = None;
    let find_group = |key: Key<'a>, groups: &[Group<'a>], by_key: &HashMap<Key<'a>, usize>| {
        if by_key.is_empty() {
            groups.iter().position(|g| g.key == key)
        } else {
            by_key.get(&key).copied()
        }
    };
    for (index, entry) in entries.iter().enumerate() {
        let wake = previous.filter(|&previous| {
            entry.is_notification()
                && entry
                    .run_id()
                    .is_some_and(|run| Key::Run(run) != previous && !separate_wakes.contains(run))
                && matcher.matches(entry.item(), previous)
        });
        if let (Some(target), Some(run)) = (wake, entry.run_id()) {
            wake_target.insert(Key::Run(run), target);
            if matches!(entry.item(), TurnItem::Notification(v)
                if matches!(v.source, NotificationSource::DelegatedTask(_))
                    && wire(&v.outcome) == "completed")
            {
                completed_wakes.push(index);
            }
        } else if entry.starts_response() {
            pending = (index + 1 < entries.len()).then_some((entry.created_at, index + 1));
            let boundary = entry.boundary_run_id();
            runless = boundary.is_none().then(|| Key::Runless(&entry.id));
            response = boundary.map(Key::Run).or(runless);
            previous = response;
            continue;
        }
        let target = |key: Key<'a>, wake_target: &HashMap<Key<'a>, Key<'a>>| {
            if wake_target.is_empty() {
                key
            } else {
                wake_target.get(&key).copied().unwrap_or(key)
            }
        };
        if matches!(entry.kind, Kind::Message(_)) && entry.is_steer() {
            let own = entry.run_id().map(Key::Run).or(response);
            if let Some(at) =
                own.and_then(|own| find_group(target(own, &wake_target), &groups, &by_key))
            {
                let group = &mut groups[at];
                let start = group.entries.len();
                if group.steers.last().is_some_and(|steer| steer.0 == start) {
                    group.steers.pop();
                }
                group.steers.push((start, index));
            }
            continue;
        }
        let own = fold_key(entry, runless).or_else(|| {
            (keep_response && !matches!(entry.kind, Kind::Work(_) | Kind::Message(_)))
                .then_some(response)
                .flatten()
        });
        let Some(own) = own else {
            continue;
        };
        let answers_later_prompt = matches!(own, Key::Run(run)
            if prompt_at(run).is_some_and(|at| at > index));
        let resolved = match response {
            Some(response) if answers_later_prompt => response,
            _ => own,
        };
        let key = target(resolved, &wake_target);
        if matches!(entry.kind, Kind::Event) {
            matcher.record(entry.item(), key);
        }
        previous = Some(key);
        let at = match find_group(key, &groups, &by_key) {
            Some(at) => at,
            None => {
                let (start_boundary, anchor) = match pending.take() {
                    Some((at, anchor)) => (Some(at), anchor),
                    None => (None, index),
                };
                let at = groups.len();
                groups.push(Group {
                    key,
                    entries: Vec::new(),
                    start_boundary,
                    anchor,
                    steers: Vec::new(),
                    wakes: Vec::new(),
                });
                if groups.len() > 8 {
                    if by_key.is_empty() {
                        by_key.reserve(groups.len() * 2);
                        for (pos, g) in groups.iter().enumerate() {
                            by_key.insert(g.key, pos);
                        }
                    } else {
                        by_key.insert(key, at);
                    }
                }
                at
            }
        };
        let group = &mut groups[at];
        if resolved != key && group.wakes.last().is_none_or(|wake| wake.1 != resolved) {
            group.wakes.push((group.entries.len(), resolved));
        }
        group.entries.push(index);
    }
    Groups {
        groups,
        runless,
        completed_wakes,
    }
}

fn is_blank_settled_reply(entry: &Entry) -> bool {
    matches!(entry.kind, Kind::Message(Role::Assistant))
        && matches!(entry.item(), TurnItem::AssistantMessage(v)
            if !v.streaming
                && v.attachments.as_ref().is_none_or(Vec::is_empty)
                && v.text.trim().is_empty())
}

/// A blank reply that another reply of the same run replaced.
pub(crate) fn superseded_blank_replies(entries: &[Entry]) -> HashSet<usize> {
    if !entries.iter().any(is_blank_settled_reply) {
        return HashSet::new();
    }
    let answered: HashSet<&str> = entries
        .iter()
        .filter(|e| e.is_message(Role::Assistant) && !is_blank_settled_reply(e))
        .filter_map(Entry::run_id)
        .collect();
    entries
        .iter()
        .enumerate()
        .filter(|(_, e)| {
            is_blank_settled_reply(e) && e.run_id().is_some_and(|run| answered.contains(run))
        })
        .map(|(index, _)| index)
        .collect()
}

fn item_reply(item: Option<&TurnItem>) -> Reply<'_> {
    match item {
        Some(TurnItem::Reasoning(_)) => Reply::Reasoning,
        Some(
            TurnItem::UserInputRequest(_)
            | TurnItem::ApprovalRequest(_)
            | TurnItem::SecretRequest(_)
            | TurnItem::LinkRequest(_)
            | TurnItem::HandoffRequest(_),
        ) => Reply::InteractivePause,
        Some(TurnItem::DynamicTool(v)) => Reply::Work {
            tool_name: v.tool_name.as_deref(),
        },
        _ => Reply::Work { tool_name: None },
    }
}

fn reply_of(entry: &Entry) -> Option<Reply<'_>> {
    Some(match (&entry.kind, entry.item()) {
        (Kind::Message(Role::Assistant), item) => {
            if is_blank_settled_reply(entry) {
                return None;
            }
            let TurnItem::AssistantMessage(v) = item else {
                return None;
            };
            Reply::Assistant {
                id: &entry.id,
                text: &v.text,
                phase: v.phase.as_ref().map(|phase| {
                    if wire(phase) == "commentary" {
                        Phase::Commentary
                    } else {
                        Phase::FinalAnswer
                    }
                }),
                is_async: v.delivery.is_some(),
            }
        }
        (Kind::Work(_), item) => {
            if crate::message::question_answer(item).is_some() {
                Reply::QuestionAnswer
            } else {
                item_reply(Some(item))
            }
        }
        (Kind::Event, item) => item_reply(Some(item)),
        _ => item_reply(None),
    })
}

/// Replies each group keeps besides its last one.
pub(crate) fn fold_retained_ids<'a>(
    entries: &'a [Entry],
    separate_wakes: &HashSet<&str>,
) -> HashSet<&'a str> {
    let groups = group_by_turn(entries, true, separate_wakes);
    fold_retained_ids_from(entries, &groups)
}

pub(crate) fn fold_retained_ids_from<'a>(
    entries: &'a [Entry],
    groups: &Groups<'a>,
) -> HashSet<&'a str> {
    let mut retained = HashSet::new();
    let mut replies = Vec::new();
    for group in &groups.groups {
        if group.is_streaming(entries) {
            continue;
        }
        replies.clear();
        let mut steers = group.steers.iter().map(|steer| steer.0).peekable();
        let mut wakes = group.wakes.iter().map(|wake| wake.0).peekable();
        for position in 0..=group.entries.len() {
            if steers.next_if_eq(&position).is_some() {
                replies.push(Reply::Steer);
            }
            if wakes.next_if_eq(&position).is_some() {
                replies.push(Reply::Wake);
            }
            if let Some(&index) = group.entries.get(position)
                && let Some(reply) = reply_of(&entries[index])
            {
                replies.push(reply);
            }
        }
        retained_replies(&replies, &mut retained);
    }
    retained
}

/// Wake runs that keep their own turn: the latest one while it has not
/// completed, and the ones being answered.
pub(crate) fn separate_wake_runs<'a, 'b>(
    latest: Option<&'a LatestRun>,
    unfolded: &'b HashSet<&'a str>,
) -> Cow<'b, HashSet<&'a str>> {
    match latest.filter(|latest| latest.status != "completed") {
        Some(latest) if !unfolded.contains(latest.id.as_str()) => {
            let mut separate = unfolded.clone();
            separate.insert(&latest.id);
            Cow::Owned(separate)
        }
        _ => Cow::Borrowed(unfolded),
    }
}

/// Trailing work after the answer that is still running or failed, so it is
/// neither grouped nor folded.
pub(crate) fn standalone_trailing_ids<'a>(
    entries: &'a [Entry],
    groups: &Groups<'a>,
    terminal: &HashSet<&str>,
    unfolded: &HashSet<&str>,
    runless_active: bool,
) -> HashSet<&'a str> {
    let mut standalone = HashSet::new();
    for group in &groups.groups {
        if matches!(group.key, Key::Run(run) if unfolded.contains(run))
            || runless_active && groups.runless == Some(group.key)
            || group.is_streaming(entries)
        {
            continue;
        }
        let Some(last) = group.entries.iter().rposition(|&i| {
            matches!(entries[i].kind, Kind::Message(_)) && terminal.contains(&*entries[i].id)
        }) else {
            continue;
        };
        for &index in &group.entries[last + 1..] {
            let entry = &entries[index];
            if let Some(work) = entry.work()
                && !entry.is_compaction()
                && !work.is_foldable_trailing()
            {
                standalone.insert(&*entry.id);
            }
        }
    }
    standalone
}

pub(crate) struct Fold {
    pub id: String,
    pub anchor: usize,
    /// Entries the closed fold hides, in order.
    pub hidden: Vec<usize>,
    /// Every entry of the fold's span.
    pub members: Vec<usize>,
    pub label: String,
}

pub(crate) struct FoldScope<'a> {
    pub latest: Option<&'a LatestRun>,
    pub unfolded: &'a HashSet<&'a str>,
    pub runless_active: bool,
    pub terminal: &'a HashSet<&'a str>,
    pub live_subagents: &'a HashSet<&'a str>,
    pub retained: &'a HashSet<&'a str>,
}

fn is_failed_item(entry: &Entry) -> bool {
    matches!(entry.kind, Kind::Work(_) | Kind::Event)
        && matches!(entry.item(), TurnItem::Error(v)
            if v.status == Status::Failed && v.parent_item_id.is_none())
}

/// The runs a settled error ended.
pub(crate) fn failed_runs<'a>(
    entries: &'a [Entry],
    latest: Option<&'a LatestRun>,
) -> HashSet<&'a str> {
    let mut failed: HashSet<&str> = entries
        .iter()
        .filter(|entry| is_failed_item(entry))
        .filter_map(Entry::run_id)
        .collect();
    failed.extend(
        latest
            .filter(|latest| latest.status == "failed")
            .map(|latest| latest.id.as_str()),
    );
    failed
}

/// One fold per settled turn, plus one per steer in it.
pub(crate) fn turn_folds(
    entries: &[Entry],
    groups: &Groups<'_>,
    scope: &FoldScope<'_>,
) -> Vec<Fold> {
    let mut interrupted: HashSet<&str> = HashSet::new();
    let mut stopped_at: HashMap<&str, i64> = HashMap::new();
    for entry in entries {
        if !matches!(entry.kind, Kind::Event) {
            continue;
        }
        let request = matches!(entry.item(), TurnItem::RunInterruptRequest(_));
        let result = matches!(entry.item(), TurnItem::RunInterruptResult(_));
        if let Some(run) = entry.run_id()
            && (request || result)
        {
            interrupted.insert(run);
            if result {
                let at = stopped_at.entry(run).or_insert(entry.created_at);
                *at = (*at).max(entry.created_at);
            }
        }
    }
    let mut folds: Vec<Fold> = Vec::new();
    let latest = scope.latest;
    for group in &groups.groups {
        let run = match group.key {
            Key::Run(run) => Some(run),
            Key::Runless(_) => None,
        };
        let is_latest = run.is_some() && latest.map(|l| l.id.as_str()) == run;
        let was_interrupted = run.is_some_and(|run| interrupted.contains(run));
        if run.is_some_and(|run| scope.unfolded.contains(run))
            || was_interrupted && (latest.is_none() || is_latest)
            || scope.runless_active && groups.runless == Some(group.key)
            || group.is_streaming(entries)
        {
            continue;
        }
        let terminal = group.entries.iter().rposition(|&i| {
            matches!(entries[i].kind, Kind::Message(_)) && scope.terminal.contains(&*entries[i].id)
        });
        let after_terminal = |position: usize| terminal.is_some_and(|at| position > at);
        let visible_compaction = group
            .entries
            .iter()
            .rev()
            .find(|&&i| entries[i].is_compaction())
            .copied();
        let hidden: Vec<bool> = group
            .entries
            .iter()
            .enumerate()
            .map(|(position, &index)| {
                let entry = &entries[index];
                if Some(position) == terminal {
                    return false;
                }
                let trailing = entry.work().is_some_and(|w| w.is_foldable_trailing());
                if !entry.is_compaction() && after_terminal(position) && !trailing {
                    return false;
                }
                !(Some(index) == visible_compaction
                    || is_persistent_card(entry)
                    || scope.live_subagents.contains(&*entry.id)
                    || scope.retained.contains(&*entry.id)
                    || is_failed_item(entry)
                    || entry.is_notification() && entry.run_id() == run && run.is_some()
                    || matches!(entry.kind, Kind::Work(_))
                        && crate::message::question_answer(entry.item()).is_some())
            })
            .collect();
        let hides_work = |range: std::ops::Range<usize>| {
            range
                .into_iter()
                .any(|p| hidden[p] && !entries[group.entries[p]].is_compaction())
        };
        if !hides_work(0..group.entries.len()) {
            continue;
        }
        let (Some(&first), Some(&last)) = (group.entries.first(), group.entries.last()) else {
            continue;
        };
        let stopped =
            was_interrupted || is_latest && latest.is_some_and(|l| l.status == "interrupted");
        let late = |position: usize| {
            after_terminal(position) && is_subagent_event(&entries[group.entries[position]])
        };
        let last_turn = (0..group.entries.len())
            .rev()
            .find(|&p| !late(p))
            .map_or(last, |p| group.entries[p]);
        let stop = run.and_then(|run| stopped_at.get(run)).copied();
        let last_end = stop.map_or(entries[last_turn].end(), |stop| {
            entries[last_turn].end().max(stop)
        });
        let turn_end = terminal.map_or(last_end, |at| {
            entries[group.entries[at]].end().max(last_end)
        });
        let span_end = |range: std::ops::Range<usize>| {
            range
                .into_iter()
                .filter(|&p| !late(p))
                .map(|p| entries[group.entries[p]].end())
                .max()
        };
        let spans: Vec<(Key<'_>, usize, i64)> = std::iter::once((
            group.key,
            0,
            group.start_boundary.unwrap_or(entries[first].created_at),
        ))
        .chain(group.wakes.iter().map(|&(position, key)| {
            let start = group
                .entries
                .get(position)
                .map_or(entries[first].created_at, |&i| entries[i].created_at);
            (key, position, start)
        }))
        .collect();
        let mut elapsed = 0;
        for (at, &(key, position, start)) in spans.iter().enumerate() {
            let recorded = latest
                .filter(|latest| matches!(key, Key::Run(run) if run == latest.id))
                .and_then(|latest| Some((latest.started_at?, latest.completed_at?)));
            let (start, end) = recorded.unwrap_or_else(|| {
                let end = spans
                    .get(at + 1)
                    .map_or(turn_end, |next| span_end(position..next.1).unwrap_or(start));
                (start, end)
            });
            elapsed += (end - start).max(0);
        }
        let duration = format_duration(elapsed);
        let label = if stopped {
            format!("You stopped after {duration}")
        } else {
            format!("Worked for {duration}")
        };
        let segment = |range: std::ops::Range<usize>| {
            let members: Vec<usize> = range.clone().map(|p| group.entries[p]).collect();
            let hidden: Vec<usize> = range
                .filter(|&p| hidden[p])
                .map(|p| group.entries[p])
                .collect();
            (hidden, members)
        };
        let first_end = group.steers.first().map_or(group.entries.len(), |s| s.0);
        let (segment_hidden, members) = segment(0..first_end);
        folds.push(Fold {
            id: group.key.text().into_owned(),
            anchor: group.anchor,
            hidden: segment_hidden,
            members,
            label,
        });
        for (at, &(start, steer)) in group.steers.iter().enumerate() {
            let end = group
                .steers
                .get(at + 1)
                .map_or(group.entries.len(), |s| s.0);
            if start >= end || !hides_work(start..end) {
                continue;
            }
            let steer = &entries[steer];
            let last_stop = stop.filter(|_| at + 1 == group.steers.len());
            let ends = span_end(start..end).into_iter().chain(last_stop).max();
            let spent = (ends.unwrap_or(steer.created_at) - steer.created_at).max(0);
            let (segment_hidden, members) = segment(start..end);
            folds.push(Fold {
                id: format!("{}:steer:{}", group.key.text(), steer.id),
                anchor: group.entries[start],
                hidden: segment_hidden,
                members,
                label: format!("Continued for {}", format_duration(spent)),
            });
        }
    }
    folds
}

pub(crate) struct AttemptFold<'a> {
    pub attempt_id: &'a str,
    pub anchor: usize,
    pub hidden: Vec<usize>,
}

/// One fold per superseded attempt that left no reply worth keeping.
pub(crate) fn attempt_folds<'a>(
    entries: &'a [Entry],
    unfolded: &HashSet<&str>,
    live_subagents: &HashSet<&str>,
    retained: &HashSet<&str>,
) -> Vec<AttemptFold<'a>> {
    let superseded = |entry: &'a Entry| {
        entry
            .attempt
            .as_deref()
            .filter(|attempt| attempt.superseded)
    };
    let retained_attempts: HashSet<&str> = entries
        .iter()
        .filter(|entry| retained.contains(&*entry.id))
        .filter_map(|entry| Some(&*entry.attempt.as_deref()?.id))
        .collect();
    let mut folds: Vec<AttemptFold<'a>> = Vec::new();
    for (index, entry) in entries.iter().enumerate() {
        let Some(attempt) = superseded(entry) else {
            continue;
        };
        let kept = retained_attempts.contains(&*attempt.id)
            || unfolded.contains(&*attempt.run_id)
            || match &entry.kind {
                Kind::Message(Role::User) | Kind::HtmlRender(_) | Kind::Sent(_) => true,
                Kind::Event => matches!(entry.item(), TurnItem::Handoff(_)),
                Kind::Work(_) => matches!(entry.item(), TurnItem::SystemNotice(_)),
                _ => false,
            }
            || is_persistent_card(entry)
            || live_subagents.contains(&*entry.id);
        if kept {
            continue;
        }
        match folds.iter_mut().find(|f| f.attempt_id == &*attempt.id) {
            Some(fold) => fold.hidden.push(index),
            None => folds.push(AttemptFold {
                attempt_id: &attempt.id,
                anchor: index,
                hidden: vec![index],
            }),
        }
    }
    folds
}
