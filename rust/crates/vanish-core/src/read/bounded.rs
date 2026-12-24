//! Cutting a loaded window down to what one snapshot sends: the newest turns that fit the row and
//! byte budget, and the records those rows refer to.

use std::collections::HashSet;

use serde::Serialize;
use vanish_contracts::lit;
use vanish_contracts::{
    OrchestrationV2PlanArtifact as Plan, OrchestrationV2ProjectedTurnItem as Row,
    OrchestrationV2ProjectedTurnItemVisibility as Shown, OrchestrationV2ThreadProjection,
    OrchestrationV2TurnItem as TurnItem, RunId,
};

use super::cursor::Cursor;
use super::items::{self, any_item};
use crate::model::Error;

const MAX_USER_TURNS: usize = 10;
const MAX_ITEMS: usize = 75;
const MAX_TURN_ITEMS: usize = 500;
const MAX_BYTES: usize = 1_048_576;
const MAX_RAW_TURNS: usize = 150;

/// The window as a subscriber gets it.
pub(crate) struct Bounded {
    pub projection: OrchestrationV2ThreadProjection,
    pub history_cursor: Option<String>,
    pub has_more_history: bool,
    pub latest_local_turn_ordinal: Option<u64>,
}

struct Length(usize);

impl std::io::Write for Length {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0 += bytes.len();
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// The length of `value` as JSON.
pub(crate) fn json_length(value: &impl Serialize) -> usize {
    let mut length = Length(0);
    // What cannot be written is not sent either.
    let _ = serde_json::to_writer(&mut length, value);
    length.0
}

pub(crate) fn is_turn_start(item: &TurnItem) -> bool {
    matches!(item, TurnItem::UserMessage(message)
        if matches!(message.input_intent.as_str(), "turn_start" | "queued_turn"))
}

pub(crate) fn is_user_turn(item: &TurnItem) -> bool {
    is_turn_start(item)
        && matches!(item, TurnItem::UserMessage(message) if message.created_by.as_str() == "user")
}

pub(crate) fn is_human_message(item: &TurnItem) -> bool {
    matches!(item, TurnItem::UserMessage(message) if message.created_by.as_str() == "user")
}

/// Which rows start a turn of any kind: a turn-starting message, or the notification that woke a
/// run.
fn turn_starts(rows: &[Row]) -> Vec<bool> {
    let mut started: HashSet<&str> = HashSet::new();
    rows.iter()
        .map(|row| {
            let run = match &row.item {
                TurnItem::UserMessage(item) => item.run_id.as_ref(),
                TurnItem::Notification(item) => item.run_id.as_ref(),
                _ => return false,
            };
            let first = run.is_some_and(|run| started.insert(run.as_str()));
            match row.item {
                TurnItem::Notification(_) => first,
                _ => is_turn_start(&row.item),
            }
        })
        .collect()
}

/// The index of the oldest of the newest rows that fit. Always admits one row.
fn select(rows: &[Row], max_bytes: usize, cost: impl Fn(&Row) -> usize) -> usize {
    let starts = turn_starts(rows);
    let with_turns = rows.iter().any(|row| is_user_turn(&row.item));
    let max_items = if with_turns { MAX_TURN_ITEMS } else { MAX_ITEMS };
    let (mut taken, mut bytes, mut user_turns, mut raw_turns) = (0usize, 0usize, 0, 0);
    for (row, starts) in rows.iter().zip(starts).rev() {
        if taken > 0
            && (taken >= max_items
                || (with_turns
                    && (user_turns >= MAX_USER_TURNS || raw_turns >= MAX_RAW_TURNS)))
        {
            break;
        }
        let cost = cost(row);
        if taken > 0 && bytes + cost > max_bytes {
            break;
        }
        taken += 1;
        bytes += cost;
        user_turns += usize::from(is_user_turn(&row.item));
        raw_turns += usize::from(starts);
    }
    // Inside a turn longer than a first view, no row starts a user turn: show a screenful.
    if user_turns == 0 {
        taken = taken.min(MAX_ITEMS);
    }
    rows.len() - taken
}

fn dependency(item: &TurnItem, pending: &HashSet<String>) -> bool {
    match item {
        TurnItem::RunInterruptRequest(_) => true,
        TurnItem::UserInputRequest(item) => pending.contains(item.request_id.as_str()),
        TurnItem::ApprovalRequest(item) => pending.contains(item.request_id.as_str()),
        _ => false,
    }
}

fn latest_todo_list(projection: &OrchestrationV2ThreadProjection) -> Option<String> {
    let mut latest: Option<(u64, &str)> = None;
    for plan in &projection.plans {
        let Plan::TodoList(list) = plan else { continue };
        let ordinal = list.run_id.as_ref().and_then(|run| {
            projection
                .runs
                .iter()
                .find(|r| &r.id == run)
                .map(|r| r.ordinal)
        });
        if list.status.as_str() != "superseded"
            && let Some(ordinal) = ordinal
            && latest.is_none_or(|(best, _)| ordinal >= best)
        {
            latest = Some((ordinal, list.id.as_str()));
        }
    }
    latest.map(|(_, id)| id.to_owned())
}

fn plan_head(plan: &Plan) -> (&str, &str) {
    match plan {
        Plan::ProposedPlan(plan) => (plan.id.as_str(), plan.status.as_str()),
        Plan::TodoList(plan) => (plan.id.as_str(), plan.status.as_str()),
    }
}

/// `value` is the window with its items cut for the wire and `items` not yet set in it; rows keep
/// the positions they had in the window.
pub(crate) fn bound(
    mut value: OrchestrationV2ThreadProjection,
    sequence: u64,
    prune_messages: bool,
) -> Result<Bounded, Error> {
    let items = std::mem::take(&mut value.turn_items);
    let items: Vec<TurnItem> = items.into_iter().map(items::from_projection).collect();
    let mut rows = std::mem::take(&mut value.visible_turn_items);
    let messages = std::mem::take(&mut value.messages);
    let todo = latest_todo_list(&value);
    let standing = |id: &str, status: &str| status == "active" || todo.as_deref() == Some(id);
    let latest_local_turn_ordinal = items.iter().map(|i| any_item!(i, i => i.ordinal)).max();

    let pending: HashSet<String> = value
        .runtime_requests
        .iter()
        .filter(|request| request.status.as_str() == "pending")
        .map(|request| request.id.as_str().to_owned())
        .collect();
    let reserve: usize = items
        .iter()
        .filter(|item| dependency(item, &pending))
        .map(json_length)
        .sum();
    // Plans and handoffs that are only history are cut down after the rows are chosen.
    let all_plans = std::mem::take(&mut value.plans);
    value.plans = all_plans
        .iter()
        .filter(|plan| {
            let (id, status) = plan_head(plan);
            standing(id, status)
        })
        .cloned()
        .collect();
    let all_handoffs = std::mem::take(&mut value.context_handoffs);
    value.context_handoffs = all_handoffs
        .iter()
        .filter(|handoff| matches!(handoff.status.as_str(), "pending" | "ready"))
        .cloned()
        .collect();
    let control = json_length(&value);
    // Control state cannot be paged, so the window keeps half the budget.
    let budget = (MAX_BYTES / 2)
        .saturating_sub(reserve)
        .max(MAX_BYTES.saturating_sub(reserve + control + 1024));

    let thread_id = value.thread.id.clone();
    let local = |row: &Row| row.visibility == Shown::Local || row.source_thread_id == thread_id;
    let start = select(&rows, budget, |row| {
        // A snapshot holds a local row's item twice.
        json_length(row) + if local(row) { json_length(&row.item) } else { 0 }
    });
    let history_cursor = match rows.get(start) {
        Some(oldest) if start > 0 => Some(
            Cursor {
                v: 1,
                seq: sequence,
                st: oldest.source_thread_id.as_str().to_owned(),
                si: oldest.source_item_id.as_str().to_owned(),
                p: oldest.position,
                o: (oldest.visibility == Shown::Local)
                    .then(|| any_item!(&oldest.item, i => i.ordinal)),
                inclusive: false,
            }
            .encode()?,
        ),
        _ => None,
    };
    rows.drain(..start);
    super::projection::number(&mut rows, 0);

    let shown_local: HashSet<&str> = rows
        .iter()
        .filter(|row| local(row))
        .map(|row| row.source_item_id.as_str())
        .collect();
    let mut kept: Vec<TurnItem> = rows
        .iter()
        .filter(|row| local(row))
        .map(|row| row.item.clone())
        .collect();
    let dependencies = items.iter().filter(|item| {
        dependency(item, &pending)
            && !shown_local.contains(any_item!(item, i => i.id.as_str()))
    });
    kept.extend(dependencies.cloned());

    let mut plan_ids = HashSet::new();
    let mut handoff_ids = HashSet::new();
    for item in &kept {
        match item {
            TurnItem::ProposedPlan(item) => {
                plan_ids.insert(item.plan_id.as_str());
            }
            TurnItem::TodoList(item) => {
                plan_ids.insert(item.plan_id.as_str());
            }
            TurnItem::Handoff(item) => {
                handoff_ids.insert(item.context_handoff_id.as_str());
            }
            _ => {}
        }
    }
    value.plans = all_plans
        .into_iter()
        .filter_map(|mut plan| {
            let (id, status) = plan_head(&plan);
            if standing(id, status) {
                return Some(plan);
            }
            if !plan_ids.contains(id) {
                return None;
            }
            match &mut plan {
                Plan::ProposedPlan(plan) => {
                    plan.markdown = String::new();
                    plan.detail_in_turn_item = Some(lit::True);
                }
                Plan::TodoList(plan) => {
                    plan.explanation = None;
                    plan.detail_in_turn_item = Some(lit::True);
                }
            }
            Some(plan)
        })
        .collect();
    value.context_handoffs = all_handoffs
        .into_iter()
        .filter_map(|mut handoff| {
            if matches!(handoff.status.as_str(), "pending" | "ready") {
                return Some(handoff);
            }
            if !handoff_ids.contains(handoff.id.as_str()) {
                return None;
            }
            handoff.summary_text = String::new();
            handoff.detail_in_turn_item = Some(lit::True);
            Some(handoff)
        })
        .collect();

    value.messages = messages_for(&value, &kept, messages, prune_messages);
    value.turn_items = kept.into_iter().map(items::into_projection).collect();
    value.visible_turn_items = rows;
    Ok(Bounded {
        has_more_history: history_cursor.is_some(),
        history_cursor,
        latest_local_turn_ordinal,
        projection: value,
    })
}

fn messages_for(
    value: &OrchestrationV2ThreadProjection,
    items: &[TurnItem],
    messages: Vec<vanish_contracts::OrchestrationV2ConversationMessage>,
    prune: bool,
) -> Vec<vanish_contracts::OrchestrationV2ConversationMessage> {
    let mut wanted: HashSet<&str> = HashSet::new();
    let mut item_runs: HashSet<&str> = HashSet::new();
    for item in items {
        match item {
            TurnItem::UserMessage(item) => {
                wanted.insert(item.message_id.as_str());
            }
            TurnItem::AssistantMessage(item) => {
                wanted.insert(item.message_id.as_str());
            }
            _ => {}
        }
        if let Some(run) = any_item!(item, i => i.run_id.as_ref()) {
            item_runs.insert(run.as_str());
        }
    }
    let latest = value.runs.iter().reduce(|best, run| {
        if run.ordinal > best.ordinal { run } else { best }
    });
    let mut runs: HashSet<&str> = HashSet::new();
    for run in &value.runs {
        let live = matches!(
            run.status.as_str(),
            "preparing" | "starting" | "running" | "waiting" | "queued"
        );
        if live || latest.is_some_and(|latest| latest.id == run.id) {
            runs.insert(run.id.as_str());
            wanted.insert(run.user_message_id.as_str());
        }
    }
    let in_run = |run: &Option<RunId>, set: &HashSet<&str>| {
        run.as_ref().is_some_and(|run| set.contains(run.as_str()))
    };
    if !prune {
        return messages
            .into_iter()
            .filter(|message| {
                wanted.contains(message.id.as_str())
                    || in_run(&message.run_id, &runs)
                    || message.delegated_completion.is_some()
                    // Clients open the coordinator thread from it.
                    || message.workflow_script.is_some()
            })
            .collect();
    }
    // The window read already kept only what may be referred to; this narrows it to the rows shown.
    let mut replying = runs.clone();
    for provider in &value.provider_threads {
        replying.extend(
            provider
                .pending_background_tasks
                .iter()
                .filter_map(super::window::task_run)
                .map(RunId::as_str),
        );
    }
    replying.extend(
        value
            .checkpoints
            .iter()
            .filter_map(|c| c.run_id.as_ref())
            .map(RunId::as_str),
    );
    for handoff in &value.context_handoffs {
        wanted.extend(handoff.summary_message_id.as_ref().map(|id| id.as_str()));
    }
    for run in &value.runs {
        if let Some(delivery) = run
            .delegated_completion
            .as_ref()
            .and_then(|cohort| cohort.delivery.as_ref())
        {
            wanted.insert(delivery.message_id.as_str());
        }
        if replying.contains(run.id.as_str()) || item_runs.contains(run.id.as_str()) {
            wanted.insert(run.user_message_id.as_str());
        }
    }
    type Message = vanish_contracts::OrchestrationV2ConversationMessage;
    let newer = |a: (i64, &str), b: (i64, &str)| a > b;
    let mut latest_user: Option<&Message> = None;
    let mut first_user: Option<&Message> = None;
    let mut replies: std::collections::HashMap<&str, &Message> = std::collections::HashMap::new();
    let subagent = value
        .thread
        .lineage
        .relationship_to_parent
        .as_ref()
        .is_some_and(|relation| relation.as_str() == "subagent");
    for message in &messages {
        if message.role.as_str() == "user" {
            if latest_user.is_none_or(|best| {
                newer(
                    (message.updated_at.epoch_millis(), message.id.as_str()),
                    (best.updated_at.epoch_millis(), best.id.as_str()),
                )
            }) {
                latest_user = Some(message);
            }
            if subagent
                && first_user.is_none_or(|best| {
                    newer(
                        (best.created_at.epoch_millis(), best.id.as_str()),
                        (message.created_at.epoch_millis(), message.id.as_str()),
                    )
                })
            {
                first_user = Some(message);
            }
        }
        if message.role.as_str() == "assistant"
            && !message.streaming
            && let Some(run) = &message.run_id
            && replying.contains(run.as_str())
        {
            let best = replies.entry(run.as_str()).or_insert(message);
            if newer(
                (message.created_at.epoch_millis(), message.id.as_str()),
                (best.created_at.epoch_millis(), best.id.as_str()),
            ) {
                *best = message;
            }
        }
    }
    wanted.extend(latest_user.map(|m| m.id.as_str()));
    wanted.extend(first_user.map(|m| m.id.as_str()));
    wanted.extend(replies.values().map(|m| m.id.as_str()));
    let kept: HashSet<String> = messages
        .iter()
        .filter(|message| {
            wanted.contains(message.id.as_str())
                || message.streaming
                || (message.role.as_str() == "user" && in_run(&message.run_id, &replying))
                || message.workflow_script.is_some()
        })
        .map(|message| message.id.as_str().to_owned())
        .collect();
    messages
        .into_iter()
        .filter(|message| kept.contains(message.id.as_str()))
        .collect()
}
