//! Putting a page of older history in front of the loaded window.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use vanish_contracts as contracts;
use vanish_contracts::{
    OrchestrationV2ProjectedTurnItemVisibility as Visibility,
    OrchestrationV2RunStatus as RunStatus, OrchestrationV2ThreadHistoryPage as Page,
};

use super::data::{ChatData, Message, Row};
use super::items::{TurnItem, TurnItemExt};
use super::visibility;
use crate::Id;

type Key = (Id, Id);

fn key(row: &Row) -> Key {
    (row.source_thread.clone(), row.item_id.clone())
}

fn rolled_back(data: &ChatData, run: Option<&str>) -> bool {
    run.and_then(|run| data.runs.get(run))
        .is_some_and(|run| run.status == RunStatus::RolledBack)
}

/// Merges one older page. Records already held are newer and stay.
pub(crate) fn merge(data: &mut ChatData, page: Page) {
    let own_thread = Id::from(data.thread.id.as_str());
    let held: HashMap<Key, usize> = data
        .rows
        .iter()
        .enumerate()
        .map(|(index, row)| (key(row), index))
        .collect();
    let mut seen = HashSet::new();
    let mut rows = Vec::with_capacity(page.items.len());
    let mut items = Vec::new();
    for paged in page.items {
        let item = paged.item.clone();
        let mut row = data.history_row(paged);
        let own = row.visibility == Visibility::Local || row.source_thread == own_thread;
        if let Some(&index) = held.get(&key(&row)) {
            row = data.rows[index].clone();
        } else if own {
            // Hidden live items stay hidden; request cards kept outside the window show again.
            if let Some(current) = data.turn_items.get(&*row.item_id)
                && (!matches!(
                    **current,
                    TurnItem::RunInterruptRequest(_)
                        | TurnItem::ApprovalRequest(_)
                        | TurnItem::UserInputRequest(_)
                ) || !visibility::is_visible(data, current))
            {
                continue;
            }
            // A rollback can arrive before the page holding rows outside the loaded window.
            if rolled_back(data, item.run_id()) {
                continue;
            }
        }
        if !seen.insert(key(&row)) {
            continue;
        }
        if own && !data.turn_items.contains_key(&*row.item_id) {
            Arc::make_mut(&mut data.turn_items).insert(row.item_id.clone(), Arc::new(item.clone()));
        }
        items.push(item);
        rows.push(row);
    }

    if !rows.is_empty() {
        data.rows = Arc::new(interleave(&data.rows, rows, &held));
    }
    if let Some(subagents) = page.subagents {
        prepend(&mut data.subagents, subagents, |agent| {
            agent.id.as_str().into()
        });
    }
    let mut messages: Vec<(u64, Message)> = items
        .iter()
        .filter(|item| !rolled_back(data, item.run_id()))
        .filter_map(|item| Some((item.ordinal(), message_of(item)?)))
        .collect();
    let ordinals: HashMap<Id, u64> = items
        .iter()
        .filter_map(|item| Some((Id::from(message_id(item)?), item.ordinal())))
        .collect();
    for message in page.messages.unwrap_or_default() {
        if rolled_back(data, message.run_id.as_ref().map(|run| run.as_str())) {
            continue;
        }
        let ordinal = ordinals.get(message.id.as_str()).copied().unwrap_or(0);
        messages.push((ordinal, message));
    }
    messages.sort_by(|(left_ordinal, left), (right_ordinal, right)| {
        (left_ordinal, left.created_at, left.id.as_str()).cmp(&(
            right_ordinal,
            right.created_at,
            right.id.as_str(),
        ))
    });
    prepend(
        &mut data.messages,
        messages.into_iter().map(|(_, message)| message).collect(),
        |message| message.id.as_str().into(),
    );
}

/// Puts the values not held yet in front.
fn prepend<T>(records: &mut super::data::Records<T>, older: Vec<T>, id: impl Fn(&T) -> Id) {
    let mut next = indexmap::IndexMap::with_capacity(records.len() + older.len());
    for value in older {
        let id = id(&value);
        if !records.contains_key(&*id) {
            next.entry(id).or_insert_with(|| Arc::new(value));
        }
    }
    if next.is_empty() {
        return;
    }
    next.extend(
        records
            .iter()
            .map(|(id, value)| (id.clone(), value.clone())),
    );
    *records = Arc::new(next);
}

/// A page is a contiguous range: current rows before its first shared row are older than it, and
/// new rows go just before the next row both lists share.
fn interleave(current: &[Row], page: Vec<Row>, held: &HashMap<Key, usize>) -> Vec<Row> {
    let shared: HashSet<usize> = page
        .iter()
        .filter_map(|row| held.get(&key(row)).copied())
        .collect();
    if shared.is_empty() {
        let mut merged = page;
        merged.extend_from_slice(current);
        return merged;
    }
    let mut merged = Vec::with_capacity(current.len() + page.len());
    let mut pending = Vec::new();
    let mut next = 0;
    let emit_through = |merged: &mut Vec<Row>, next: &mut usize, end: usize| {
        while *next < end {
            if !shared.contains(next) {
                merged.push(current[*next].clone());
            }
            *next += 1;
        }
    };
    for row in page {
        match held.get(&key(&row)) {
            None => pending.push(row),
            Some(&index) => {
                emit_through(&mut merged, &mut next, index + 1);
                merged.append(&mut pending);
                merged.push(row);
            }
        }
    }
    merged.append(&mut pending);
    emit_through(&mut merged, &mut next, current.len());
    merged
}

pub(crate) fn message_id(item: &TurnItem) -> Option<&str> {
    match item {
        TurnItem::UserMessage(item) => Some(item.message_id.as_str()),
        TurnItem::AssistantMessage(item) => Some(item.message_id.as_str()),
        _ => None,
    }
}

/// The message a paged turn item stands for, when the page carries no record of it.
fn message_of(item: &TurnItem) -> Option<Message> {
    use contracts::OrchestrationV2LatestVisibleMessageSummaryRole as Role;
    use contracts::{OrchestrationV2Actor as Actor, OrchestrationV2CreationSource as Source};
    match item {
        TurnItem::UserMessage(item) if item.text_omitted.is_none() => Some(Message {
            notification: None,
            created_by: item.created_by,
            creation_source: item.creation_source,
            scheduled_task_id: item.scheduled_task_id.clone(),
            follows_thread_selection: None,
            sender_thread_id: item.sender_thread_id.clone(),
            linked_sender: item.linked_sender.clone(),
            idle_compaction: item.idle_compaction,
            workflow_script: item.workflow_script,
            id: item.message_id.clone(),
            thread_id: item.thread_id.clone(),
            run_id: item.run_id.clone(),
            node_id: item.node_id.clone(),
            role: Role::User,
            text: item.text.clone(),
            context: item.context.clone(),
            attachments: item.attachments.clone(),
            media_sizes: None,
            streaming: false,
            created_at: item.started_at.unwrap_or(item.updated_at),
            updated_at: item.updated_at,
            delegated_completion: None,
        }),
        TurnItem::AssistantMessage(item) if item.text_omitted.is_none() => Some(Message {
            notification: None,
            created_by: Actor::Agent,
            creation_source: Source::Provider,
            scheduled_task_id: None,
            follows_thread_selection: None,
            sender_thread_id: None,
            linked_sender: None,
            idle_compaction: None,
            workflow_script: None,
            id: item.message_id.clone(),
            thread_id: item.thread_id.clone(),
            run_id: item.run_id.clone(),
            node_id: item.node_id.clone(),
            role: Role::Assistant,
            text: item.text.clone(),
            context: None,
            attachments: item.attachments.clone().unwrap_or_default(),
            media_sizes: item.media_sizes.clone(),
            streaming: item.streaming,
            created_at: item.started_at.unwrap_or(item.updated_at),
            updated_at: item.updated_at,
            delegated_completion: None,
        }),
        _ => None,
    }
}
