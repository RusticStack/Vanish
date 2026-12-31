//! Putting a page of older history in front of the loaded window.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use vanish_contracts as contracts;
use vanish_contracts::{
    OrchestrationV2ProjectedTurnItemVisibility as Visibility,
    OrchestrationV2RunStatus as RunStatus, OrchestrationV2ThreadHistoryPage as Page,
};

use super::data::{ChatData, Message, Row, Subagent};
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

/// Pages arrive newest first. Shared rows (including interrupt requests carried across a
/// boundary) need the anchors of each intermediate window. Rewinds can also move an anchor.
pub(crate) fn merge(data: &mut ChatData, pages: Vec<Page>) {
    if pages.len() < 2 {
        for page in pages {
            merge_one(data, page);
        }
        return;
    }
    let anchors = shared_pages(data, &pages);
    let mut parts = Vec::new();
    for (page, shared) in pages.into_iter().zip(anchors) {
        if shared {
            prepend_parts(data, std::mem::take(&mut parts));
            merge_one(data, page);
        } else {
            parts.push(collect(data, page, None));
        }
    }
    prepend_parts(data, parts);
}

fn prepend_parts(data: &mut ChatData, mut parts: Vec<Part>) {
    if parts.is_empty() {
        return;
    }
    // Insert local records newest page first, just as on separate fetches. Display order is
    // the opposite. Message ordinals are local to a thread and can restart at a fork.
    parts.reverse();
    let mut rows =
        Vec::with_capacity(data.rows.len() + parts.iter().map(|p| p.rows.len()).sum::<usize>());
    let mut messages = Vec::with_capacity(parts.iter().map(|p| p.messages.len()).sum());
    let mut agents = Vec::with_capacity(parts.iter().map(|p| p.agents.len()).sum());
    for part in parts {
        rows.extend(part.rows);
        messages.extend(part.messages);
        agents.extend(part.agents);
    }
    if !rows.is_empty() {
        rows.extend_from_slice(&data.rows);
        data.rows = Arc::new(rows);
    }
    prepend(&mut data.subagents, agents, |agent| {
        agent.id.as_str().into()
    });
    prepend(data.messages.merged(), messages, |m| m.id.as_str().into());
}

fn shared_pages(data: &ChatData, pages: &[Page]) -> Vec<bool> {
    let count = pages.iter().map(|page| page.items.len()).sum::<usize>();
    let mut keys = HashSet::with_capacity(count + data.rows.len());
    keys.extend(
        data.rows
            .iter()
            .map(|row| (&*row.source_thread, &*row.item_id)),
    );
    let mut messages = HashSet::new();
    let mut agents = HashSet::new();
    let mut sequence = 0;
    let mut shared = Vec::with_capacity(pages.len());
    for page in pages {
        let mut overlap = page.snapshot_sequence < sequence;
        sequence = page.snapshot_sequence;
        for row in &page.items {
            overlap |= !keys.insert((row.source_thread_id.as_str(), row.source_item_id.as_str()));
            overlap |= message_id(&row.item).is_some_and(|id| !messages.insert(id));
        }
        for agent in page.subagents.iter().flatten() {
            overlap |= !agents.insert(agent.id.as_str());
        }
        shared.push(overlap);
    }
    shared
}

struct Part {
    rows: Vec<Row>,
    messages: Vec<Message>,
    agents: Vec<Subagent>,
}

fn merge_one(data: &mut ChatData, page: Page) {
    let held = data
        .rows
        .iter()
        .enumerate()
        .map(|(index, row)| (key(row), index))
        .collect();
    let part = collect(data, page, Some(&held));
    if !part.rows.is_empty() {
        data.rows = Arc::new(interleave(&data.rows, part.rows, &held));
    }
    prepend(&mut data.subagents, part.agents, |agent| {
        agent.id.as_str().into()
    });
    prepend(data.messages.merged(), part.messages, |m| {
        m.id.as_str().into()
    });
}

/// Records already held are newer and stay.
fn collect(data: &mut ChatData, page: Page, held: Option<&HashMap<Key, usize>>) -> Part {
    let own_thread = Id::from(data.thread.id.as_str());
    let mut seen = HashSet::new();
    let mut rows = Vec::with_capacity(page.items.len());
    let mut messages = Vec::new();
    for paged in page.items {
        let (mut row, item) = data.history_row(paged);
        let own = row.visibility == Visibility::Local || row.source_thread == own_thread;
        if let Some(&index) = held.and_then(|held| held.get(&key(&row))) {
            row = data.rows[index].clone();
        } else if own {
            // Hidden live items stay hidden; request cards kept outside the window show again.
            if let Some(current) = data.turn_items.get(&row.item_id)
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
        if held.is_some() && !seen.insert(key(&row)) {
            continue;
        }
        if !rolled_back(data, item.run_id())
            && let Some(message) = message_of(&item)
        {
            messages.push((item.ordinal(), message));
        }
        if own && !data.turn_items.contains_key(&row.item_id) {
            Arc::make_mut(data.turn_items.merged()).insert(row.item_id.clone(), item);
        }
        rows.push(row);
    }

    messages.sort_by(|(left_ordinal, left), (right_ordinal, right)| {
        (left_ordinal, left.created_at, left.id.as_str()).cmp(&(
            right_ordinal,
            right.created_at,
            right.id.as_str(),
        ))
    });
    Part {
        rows,
        messages: messages.into_iter().map(|(_, m)| m).collect(),
        agents: page.subagents.unwrap_or_default(),
    }
}

/// Puts the values not held yet in front.
fn prepend<T>(records: &mut super::data::Records<T>, older: Vec<T>, id: impl Fn(&T) -> Id) {
    if older.is_empty() {
        return;
    }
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

fn message_of(item: &TurnItem) -> Option<Message> {
    use contracts::OrchestrationV2LatestVisibleMessageSummaryRole as Role;
    use contracts::{OrchestrationV2Actor as Actor, OrchestrationV2CreationSource as Source};
    match item {
        TurnItem::UserMessage(item) => Some(Message {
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
        TurnItem::AssistantMessage(item) => Some(Message {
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

#[cfg(test)]
mod tests {
    use super::*;
    use contracts::{MessageId, OrchestrationV2ThreadProjection, ThreadId, TurnItemId};

    fn history(count: u64, width: u64) -> (ChatData, Vec<Page>) {
        let mut projection: OrchestrationV2ThreadProjection =
            contracts::json::from_str(include_str!("../../tests/fixtures/thread-projection.json"))
                .unwrap();
        let examples = std::mem::take(&mut projection.visible_turn_items);
        projection.turn_items.clear();
        projection.messages.clear();
        let user = examples
            .iter()
            .find(|r| matches!(r.item, TurnItem::UserMessage(_)))
            .unwrap();
        let assistant = examples
            .iter()
            .find(|r| matches!(r.item, TurnItem::AssistantMessage(_)))
            .unwrap();
        let row = |index: u64| {
            let mut row = if index.is_multiple_of(2) {
                user
            } else {
                assistant
            }
            .clone();
            row.source_item_id = TurnItemId::new(format!("item-{index}")).unwrap();
            let message = MessageId::new(format!("message-{index}")).unwrap();
            match &mut row.item {
                TurnItem::UserMessage(item) => {
                    item.id = row.source_item_id.clone();
                    item.message_id = message;
                    item.ordinal = index;
                }
                TurnItem::AssistantMessage(item) => {
                    item.id = row.source_item_id.clone();
                    item.message_id = message;
                    item.ordinal = index;
                }
                _ => unreachable!(),
            }
            row
        };
        let latest = count * width;
        projection.visible_turn_items = (latest..latest + 20).map(row).collect();
        let pages = (0..count)
            .rev()
            .map(|n| Page {
                snapshot_sequence: count - n,
                items: (n * width..(n + 1) * width).map(row).collect(),
                next_cursor: None,
                has_more_history: n != 0,
                has_earlier_user_message: None,
                id_table: None,
                subagents: None,
            })
            .collect();
        (ChatData::from_projection(projection), pages)
    }

    fn compare(mut data: ChatData, pages: Vec<Page>) {
        let mut reference = data.clone();
        let mut visited = 0;
        for page in &pages {
            visited += reference.rows.len();
            merge_one(&mut reference, page.clone());
        }
        let held = data.rows.len();
        let count = pages.len();
        merge(&mut data, pages);
        fn shown(data: &ChatData) -> impl Iterator<Item = (Visibility, &Id, &Id, &TurnItem)> {
            data.timeline()
                .map(|(row, item)| (row.visibility, &row.source_thread, &row.item_id, item))
        }
        assert!(shown(&reference).eq(shown(&data)));
        assert!(reference.turn_items.iter().eq(data.turn_items.iter()));
        assert!(reference.messages.iter().eq(data.messages.iter()));
        assert!(reference.subagents.iter().eq(data.subagents.iter()));
        println!("{count} pages, {held} existing rows, {visited} existing keys in separate merges");
    }

    #[test]
    fn a_jump_matches_separate_pages_while_the_stream_advances() {
        let (data, pages) = history(100, 80);
        assert!(!shared_pages(&data, &pages).contains(&true));
        compare(data, pages);
    }

    #[test]
    fn inherited_rows_rollbacks_and_shared_anchors_match_separate_pages() {
        let (mut data, mut pages) = history(3, 4);
        for row in &mut pages[2].items {
            row.source_thread_id = ThreadId::new("source").unwrap();
            row.visibility = Visibility::Inherited;
        }
        assert!(!shared_pages(&data, &pages).contains(&true));
        compare(data.clone(), pages.clone());
        let mut overlap = pages.clone();
        let anchor = pages[1].items[1].clone();
        overlap[0].items.insert(0, anchor);
        assert_eq!(shared_pages(&data, &overlap), [false, true, false]);
        compare(data.clone(), overlap);
        let mut rewind = pages.clone();
        rewind[1].snapshot_sequence = 0;
        assert_eq!(shared_pages(&data, &rewind), [false, true, false]);
        compare(data.clone(), rewind);
        Arc::make_mut(&mut Arc::make_mut(&mut data.runs)[0]).status = RunStatus::RolledBack;
        compare(data, pages);
    }
}
