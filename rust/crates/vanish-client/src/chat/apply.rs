//! Applying the thread stream's events and text deltas to a chat, as the original's reducer does.

use std::collections::HashMap;
use std::sync::Arc;

use vanish_contracts as contracts;
use vanish_contracts::{
    DateTimeUtc, OrchestrationV2DomainEvent as Event,
    OrchestrationV2DomainEventThreadArchivedType as ThreadEventType,
    OrchestrationV2PlanArtifactProposedPlanStatus as PlanStatus,
    OrchestrationV2RunStatus as RunStatus, OrchestrationV2ThreadStreamItem as StreamItem,
    OrchestrationV2TurnItemStatus as ItemStatus,
};

use super::data::{ChatData, Keyed, Records, Thread, upsert};
use super::items::{TurnItem, TurnItemExt};
use super::visibility::{self, Window};
use crate::Id;
use crate::changes::{ChatChanges, TextTarget};

/// Lengths of streaming texts in UTF-16 units, the unit of the server's delta offsets.
#[derive(Debug, Default)]
pub(crate) struct Lengths(HashMap<TextTarget, (usize, u64)>);

impl Lengths {
    pub fn clear(&mut self) {
        self.0.clear();
    }

    fn of(&self, target: &TextTarget, text: &str) -> u64 {
        match self.0.get(target) {
            Some(&(bytes, units)) if bytes == text.len() => units,
            _ => utf16_len(text),
        }
    }

    fn set(&mut self, target: TextTarget, bytes: usize, units: u64) {
        // Only what is streaming right now is worth remembering.
        if self.0.len() >= 64 {
            self.0.clear();
        }
        self.0.insert(target, (bytes, units));
    }
}

fn utf16_len(text: &str) -> u64 {
    text.chars().map(|c| c.len_utf16() as u64).sum()
}

/// The delta's base record or offset does not match: the chat has to be read again.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Mismatch;

macro_rules! envelope {
    ($event:expr) => {{
        macro_rules! of {
            ($value:ident) => {
                (
                    $value.thread_id.as_str(),
                    $value.occurred_at,
                    $value.cleanup.is_some(),
                )
            };
        }
        match $event {
            Event::ThreadCreated(e) => of!(e),
            Event::ThreadArchived(e) => of!(e),
            Event::ThreadPullRequestLinkUpdated(e) => of!(e),
            Event::ThreadVisitRecorded(e) => of!(e),
            Event::RunCreated(e) => of!(e),
            Event::RunUpdated(e) => of!(e),
            Event::RunBackgroundWorkCancelled(e) => of!(e),
            Event::RunOutputSubmitted(e) => of!(e),
            Event::RunAttemptCreated(e) => of!(e),
            Event::RunAttemptUpdated(e) => of!(e),
            Event::NodeUpdated(e) => of!(e),
            Event::SubagentUpdated(e) => of!(e),
            Event::ProviderSessionAttached(e) => of!(e),
            Event::ProviderSessionDetached(e) => of!(e),
            Event::ProviderThreadUpdated(e) => of!(e),
            Event::ProviderTurnUpdated(e) => of!(e),
            Event::RuntimeRequestUpdated(e) => of!(e),
            Event::MessageUpdated(e) => of!(e),
            Event::TurnItemUpdated(e) => of!(e),
            Event::PlanUpdated(e) => of!(e),
            Event::CheckpointScopeCreated(e) => of!(e),
            Event::CheckpointCaptured(e) => of!(e),
            Event::CheckpointRollbackRequested(e) => of!(e),
            Event::ContextHandoffUpdated(e) => of!(e),
            Event::ContextTransferCreated(e) => of!(e),
            Event::ContextTransferUpdated(e) => of!(e),
        }
    }};
}

fn set_thread(data: &mut ChatData, thread: Thread, changes: &mut ChatChanges) {
    data.thread = Arc::new(thread);
    changes.thread = true;
}

fn activity<T: Keyed + Clone>(records: &mut Records<T>, value: T, changes: &mut ChatChanges) {
    upsert(records, value);
    changes.activity = true;
}

/// Applies one event of this chat. Events of other threads are ignored.
pub(crate) fn event(data: &mut ChatData, event: Event, window: Window, changes: &mut ChatChanges) {
    let (thread_id, occurred_at, cleanup) = envelope!(&event);
    if thread_id != data.thread.id.as_str() {
        return;
    }
    let bump = |data: &mut ChatData| {
        if !cleanup {
            data.updated_at = occurred_at;
        }
    };
    match event {
        Event::ThreadPullRequestLinkUpdated(e) => {
            let mut thread = Thread::clone(&data.thread);
            if link_pull_request(&mut thread, e.payload) {
                set_thread(data, thread, changes);
            }
        }
        Event::ThreadCreated(e) => {
            bump(data);
            set_thread(data, e.payload, changes);
        }
        Event::ThreadArchived(e) => {
            match e.r#type {
                // Reordering and pull request refreshes keep the server's activity time.
                ThreadEventType::ThreadActiveReordered
                | ThreadEventType::ThreadPullRequestSynced
                | ThreadEventType::ThreadIssueSynced => data.updated_at = e.payload.updated_at,
                // Visits, tags and tool overrides are not activity.
                ThreadEventType::ThreadVisited
                | ThreadEventType::ThreadTagsUpdated
                | ThreadEventType::ThreadToolOverridesUpdated
                | ThreadEventType::ThreadMarkedUnread => {}
                _ => bump(data),
            }
            set_thread(data, e.payload, changes);
        }
        Event::ThreadVisitRecorded(e) => {
            let mut thread = Thread::clone(&data.thread);
            thread.last_visited_at = e.payload.last_visited_at;
            if let Some(opens) = e.payload.opens {
                thread.opens = Some(opens);
            }
            set_thread(data, thread, changes);
        }
        Event::RunCreated(e) => {
            bump(data);
            run(data, e.payload, changes);
        }
        Event::RunUpdated(e) => {
            bump(data);
            run(data, e.payload, changes);
        }
        Event::RunBackgroundWorkCancelled(e) => {
            bump(data);
            if let Some(run) = Arc::make_mut(&mut data.runs).get_mut(e.payload.run_id.as_str()) {
                Arc::make_mut(run).restart_cancelled_background_work =
                    Some(e.payload.restart_cancelled_background_work);
                changes.activity = true;
            }
        }
        Event::RunOutputSubmitted(e) => {
            bump(data);
            if let Some(run) = Arc::make_mut(&mut data.runs).get_mut(e.payload.run_id.as_str()) {
                Arc::make_mut(run).output = Some(e.payload.output);
                changes.activity = true;
            }
        }
        Event::RunAttemptCreated(e) => {
            bump(data);
            activity(&mut data.attempts, e.payload, changes);
            changes.timeline |= visibility::recompute(data, None);
        }
        Event::RunAttemptUpdated(e) => {
            bump(data);
            activity(&mut data.attempts, e.payload, changes);
            changes.timeline |= visibility::recompute(data, None);
        }
        Event::NodeUpdated(e) => {
            bump(data);
            activity(&mut data.nodes, e.payload, changes);
        }
        Event::SubagentUpdated(e) => {
            bump(data);
            activity(&mut data.subagents, e.payload, changes);
        }
        // Session lifecycle is not activity, as on the server.
        Event::ProviderSessionAttached(e) => {
            activity(&mut data.provider_sessions, e.payload, changes);
        }
        Event::ProviderSessionDetached(e) => {
            Arc::make_mut(&mut data.provider_sessions)
                .shift_remove(e.payload.provider_session_id.as_str());
            changes.activity = true;
        }
        Event::ProviderThreadUpdated(e) => {
            bump(data);
            let provider = e.payload;
            let placeholder = provider.status
                == contracts::OrchestrationV2ProviderThreadStatus::NotLoaded
                && provider.first_run_ordinal.is_none()
                && provider.native_thread_ref.is_none()
                && provider.provider_session_id.is_none();
            if provider.app_thread_id.as_ref() == Some(&data.thread.id)
                && !placeholder
                && data.thread.active_provider_thread_id.as_ref() != Some(&provider.id)
            {
                let mut thread = Thread::clone(&data.thread);
                thread.active_provider_thread_id = Some(provider.id.clone());
                set_thread(data, thread, changes);
            }
            activity(&mut data.provider_threads, provider, changes);
        }
        Event::ProviderTurnUpdated(e) => {
            bump(data);
            let mut turn = e.payload;
            if turn.token_usage.is_none() {
                turn.token_usage = data
                    .provider_turns
                    .get(turn.id.as_str())
                    .and_then(|held| held.token_usage.clone());
            }
            activity(&mut data.provider_turns, turn, changes);
        }
        Event::RuntimeRequestUpdated(e) => {
            bump(data);
            activity(&mut data.runtime_requests, e.payload, changes);
        }
        Event::MessageUpdated(e) => {
            bump(data);
            let id = upsert(&mut data.messages, e.payload);
            changes.message(&id);
        }
        Event::PlanUpdated(e) => {
            bump(data);
            activity(&mut data.plans, e.payload, changes);
        }
        Event::TurnItemUpdated(e) => {
            turn_item(data, e.payload, occurred_at, cleanup, window, changes)
        }
        Event::CheckpointScopeCreated(e) => {
            bump(data);
            activity(&mut data.checkpoint_scopes, e.payload, changes);
        }
        Event::CheckpointCaptured(e) => {
            bump(data);
            activity(&mut data.checkpoints, e.payload, changes);
        }
        Event::CheckpointRollbackRequested(_) => bump(data),
        Event::ContextHandoffUpdated(e) => {
            bump(data);
            activity(&mut data.context_handoffs, e.payload, changes);
        }
        Event::ContextTransferCreated(e) => {
            bump(data);
            activity(&mut data.context_transfers, e.payload, changes);
        }
        Event::ContextTransferUpdated(e) => {
            bump(data);
            activity(&mut data.context_transfers, e.payload, changes);
        }
    }
}

fn link_pull_request(thread: &mut Thread, updated: contracts::ThreadPullRequestLink) -> bool {
    let Some(links) = thread.pull_requests.take() else {
        return false;
    };
    let mut replaced = false;
    let mut next = Vec::with_capacity(links.len());
    for link in links {
        let same = link.number == updated.number
            && link.host.eq_ignore_ascii_case(&updated.host)
            && link.repository.eq_ignore_ascii_case(&updated.repository);
        if !same {
            next.push(link);
        } else if !replaced {
            replaced = true;
            next.push(updated.clone());
        }
    }
    thread.pull_requests = Some(next);
    replaced
}

fn run(data: &mut ChatData, mut run: contracts::OrchestrationV2Run, changes: &mut ChatChanges) {
    let held = data.runs.get(run.id.as_str());
    // Lifecycle updates carry the run as it was when the turn started; what it returned is
    // written by its own event.
    if run.output.is_none() {
        run.output = held.and_then(|held| held.output.clone());
    }
    let left_queue = held.is_some_and(|held| held.status == RunStatus::Queued)
        && run.status != RunStatus::Queued;
    let id = upsert(&mut data.runs, run);
    changes.activity = true;
    changes.timeline |= visibility::recompute(data, left_queue.then_some(Some(&*id)));
}

/// Whitespace collapsed, as the server's reasoning preview is.
fn collapse(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn turn_item(
    data: &mut ChatData,
    mut item: TurnItem,
    occurred_at: DateTimeUtc,
    cleanup: bool,
    window: Window,
    changes: &mut ChatChanges,
) {
    let previous = data.turn_items.get(item.id()).cloned();
    if let Some(previous) = previous.as_deref() {
        keep_deferred_work(&mut item, previous);
        // Keep already streamed reasoning on screen while its final detail is fetched.
        if let (TurnItem::Reasoning(next), TurnItem::Reasoning(held)) = (&mut item, previous)
            && next.text_omitted.is_some()
            && held.text_omitted.is_none()
            && held.text.len() > next.text.len()
        {
            let preview = next.text.strip_suffix('…').unwrap_or(&next.text);
            if collapse(&held.text).starts_with(&collapse(preview)) {
                next.text.clone_from(&held.text);
            }
        }
    } else if visibility::below_window(data, &item, window) {
        return;
    }
    let previous_ordinal = previous.as_deref().map(TurnItemExt::ordinal);
    let interrupts = matches!(item, TurnItem::RunInterruptRequest(_))
        || matches!(previous.as_deref(), Some(TurnItem::RunInterruptRequest(_)));
    drop(previous);
    if !cleanup {
        data.updated_at = occurred_at;
    }
    let id = upsert(&mut data.turn_items, item);
    changes.item(&id);
    // Only interrupt requests change another item's visibility.
    if interrupts {
        changes.timeline |= visibility::recompute(data, None);
    }
    place(data, &id, previous_ordinal, window, changes);
}

fn place(
    data: &mut ChatData,
    id: &Id,
    previous_ordinal: Option<u64>,
    window: Window,
    changes: &mut ChatChanges,
) {
    let Some(item) = data.turn_items.get(id) else {
        return;
    };
    changes.timeline |= if visibility::is_visible(data, item) {
        visibility::upsert_row(data, id, previous_ordinal, window)
    } else {
        visibility::remove_row(data, id)
    };
}

fn keep_deferred_work(item: &mut TurnItem, previous: &TurnItem) {
    super::items::each_kind!(previous, held => {
        if let Some(work) = &held.deferred_work {
            let work = work.clone();
            super::items::each_kind!(item, next => next.deferred_work = Some(work));
        }
    });
}

struct Append<'a> {
    chunk: &'a str,
    offset: u64,
    occurred_at: DateTimeUtc,
    updated_at: DateTimeUtc,
    done: bool,
}

/// What a delta aimed at a turn item expects to find there.
enum Expect<'a> {
    Any,
    AssistantOf(&'a str),
    PlanOf(&'a str),
}

fn append_item(
    data: &mut ChatData,
    id: &str,
    expect: &Expect<'_>,
    append: &Append<'_>,
    lengths: &mut Lengths,
    window: Window,
    changes: &mut ChatChanges,
) -> Result<(), Mismatch> {
    let (id, existing) = data
        .turn_items
        .get_key_value(id)
        .map(|(id, item)| (id.clone(), item))
        .ok_or(Mismatch)?;
    let (streaming, text) = match (&**existing, expect) {
        (TurnItem::AssistantMessage(item), Expect::Any) => (item.streaming, &item.text),
        (TurnItem::AssistantMessage(item), Expect::AssistantOf(message))
            if item.message_id.as_str() == *message =>
        {
            (item.streaming, &item.text)
        }
        (TurnItem::Reasoning(item), Expect::Any) => (item.streaming, &item.text),
        (TurnItem::ProposedPlan(item), Expect::Any) => (item.streaming, &item.markdown),
        (TurnItem::ProposedPlan(item), Expect::PlanOf(plan)) if item.plan_id.as_str() == *plan => {
            (item.streaming, &item.markdown)
        }
        _ => return Err(Mismatch),
    };
    let target = TextTarget::Item(id.clone());
    let units = lengths.of(&target, text);
    if !streaming || existing.status() != ItemStatus::Running || units != append.offset {
        return Err(Mismatch);
    }
    let start = text.len();
    let previous_ordinal = existing.ordinal();
    let held = Arc::make_mut(&mut data.turn_items)
        .get_mut(&id)
        .ok_or(Mismatch)?;
    macro_rules! finish {
        ($item:ident, $text:ident) => {{
            $item.$text.push_str(append.chunk);
            $item.updated_at = append.updated_at;
            if append.done {
                $item.streaming = false;
                $item.status = ItemStatus::Completed;
                $item.completed_at = Some(append.updated_at);
            }
            $item.$text.len()
        }};
    }
    let end = match Arc::make_mut(held) {
        TurnItem::AssistantMessage(item) => finish!(item, text),
        TurnItem::Reasoning(item) => finish!(item, text),
        TurnItem::ProposedPlan(item) => finish!(item, markdown),
        _ => return Err(Mismatch),
    };
    lengths.set(target.clone(), end, units + utf16_len(append.chunk));
    data.updated_at = append.occurred_at;
    changes.append(target, start..end);
    if append.done {
        changes.item(&id);
    }
    // The usual case: the row is there and nothing about its place changed.
    if !data.rows.iter().rev().any(|row| row.item_id == id) {
        place(data, &id, Some(previous_ordinal), window, changes);
    }
    Ok(())
}

/// Applies a text delta. `Mismatch` asks the caller to resynchronise.
pub(crate) fn delta(
    data: &mut ChatData,
    item: &StreamItem,
    lengths: &mut Lengths,
    window: Window,
    changes: &mut ChatChanges,
) -> Result<(), Mismatch> {
    match item {
        StreamItem::TextDelta(delta) => {
            let (id, existing) = data
                .messages
                .get_key_value(delta.id.as_str())
                .map(|(id, message)| (id.clone(), message))
                .ok_or(Mismatch)?;
            let target = TextTarget::Message(id.clone());
            let units = lengths.of(&target, &existing.text);
            if !existing.streaming || units != delta.offset {
                return Err(Mismatch);
            }
            let start = existing.text.len();
            let updated_at = delta.updated_at.unwrap_or(delta.occurred_at);
            let message = Arc::make_mut(&mut data.messages)
                .get_mut(&id)
                .map(Arc::make_mut)
                .ok_or(Mismatch)?;
            message.text.push_str(&delta.chunk);
            message.updated_at = updated_at;
            if delta.done.is_some() {
                message.streaming = false;
            }
            let end = message.text.len();
            lengths.set(target.clone(), end, units + utf16_len(&delta.chunk));
            data.updated_at = delta.occurred_at;
            changes.append(target, start..end);
            if delta.done.is_some() {
                changes.message(&id);
            }
            if let Some(mirror) = &delta.mirror_item_id {
                let append = Append {
                    chunk: &delta.chunk,
                    offset: delta.offset,
                    occurred_at: delta.occurred_at,
                    updated_at: delta.mirror_updated_at.unwrap_or(updated_at),
                    done: delta.done.is_some(),
                };
                append_item(
                    data,
                    mirror.as_str(),
                    &Expect::AssistantOf(delta.id.as_str()),
                    &append,
                    lengths,
                    window,
                    changes,
                )?;
            }
            Ok(())
        }
        StreamItem::TextDelta2(delta) => append_item(
            data,
            delta.id.as_str(),
            &Expect::Any,
            &Append {
                chunk: &delta.chunk,
                offset: delta.offset,
                occurred_at: delta.occurred_at,
                updated_at: delta.updated_at.unwrap_or(delta.occurred_at),
                done: delta.done.is_some(),
            },
            lengths,
            window,
            changes,
        ),
        StreamItem::TextDelta3(delta) => {
            let (id, existing) = data
                .plans
                .get_key_value(delta.id.as_str())
                .map(|(id, plan)| (id.clone(), plan))
                .ok_or(Mismatch)?;
            let contracts::OrchestrationV2PlanArtifact::ProposedPlan(plan) = &**existing else {
                return Err(Mismatch);
            };
            let target = TextTarget::Plan(id.clone());
            let units = lengths.of(&target, &plan.markdown);
            if !matches!(plan.status, PlanStatus::Draft | PlanStatus::Active)
                || units != delta.offset
            {
                return Err(Mismatch);
            }
            let start = plan.markdown.len();
            let plan = Arc::make_mut(&mut data.plans)
                .get_mut(&id)
                .map(Arc::make_mut)
                .ok_or(Mismatch)?;
            let contracts::OrchestrationV2PlanArtifact::ProposedPlan(plan) = plan else {
                return Err(Mismatch);
            };
            plan.markdown.push_str(&delta.chunk);
            let end = plan.markdown.len();
            lengths.set(target.clone(), end, units + utf16_len(&delta.chunk));
            data.updated_at = delta.occurred_at;
            changes.append(target, start..end);
            if let Some(mirror) = &delta.mirror_item_id {
                let append = Append {
                    chunk: &delta.chunk,
                    offset: delta.offset,
                    occurred_at: delta.occurred_at,
                    updated_at: delta.mirror_updated_at.unwrap_or(delta.occurred_at),
                    done: false,
                };
                append_item(
                    data,
                    mirror.as_str(),
                    &Expect::PlanOf(delta.id.as_str()),
                    &append,
                    lengths,
                    window,
                    changes,
                )?;
            }
            Ok(())
        }
        _ => Ok(()),
    }
}
