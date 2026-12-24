//! Sending the appended part of a streaming text instead of the whole record again.

use std::collections::VecDeque;

use vanish_contracts::lit;
use vanish_contracts::{
    OrchestrationV2ConversationMessage as Message, OrchestrationV2DomainEvent as DomainEvent,
    OrchestrationV2PlanArtifact as Plan, OrchestrationV2PlanArtifactProposedPlan as ProposedPlan,
    OrchestrationV2ThreadProjection, OrchestrationV2ThreadStreamItem as Item,
    OrchestrationV2ThreadStreamItemEvent as EventItem,
    OrchestrationV2ThreadStreamItemTextDelta as MessageDelta,
    OrchestrationV2ThreadStreamItemTextDelta2 as TurnItemDelta,
    OrchestrationV2ThreadStreamItemTextDelta3 as PlanDelta, OrchestrationV2TurnItem as TurnItem,
};

use crate::model::EventExt as _;
use crate::read::items::{self, any_item};

/// Records of each kind whose text a subscriber is followed in.
const MEMORY: usize = 32;

/// A record the subscriber holds, and the length of its text there.
struct Held<T> {
    id: String,
    value: T,
    units: u64,
}

struct Memory<T>(VecDeque<Held<T>>);

impl<T> Default for Memory<T> {
    fn default() -> Self {
        Self(VecDeque::new())
    }
}

impl<T> Memory<T> {
    fn take(&mut self, id: &str) -> Option<Held<T>> {
        let at = self.0.iter().position(|held| held.id == id)?;
        self.0.remove(at)
    }

    fn keep(&mut self, held: Held<T>) {
        self.0.push_back(held);
        if self.0.len() > MEMORY {
            self.0.pop_front();
        }
    }
}

fn units(text: &str) -> u64 {
    text.encode_utf16().count() as u64
}

/// What a text grew by.
struct Grown {
    offset: u64,
    chunk: String,
    units: u64,
}

fn grown(previous: &str, held: u64, next: &str) -> Option<Grown> {
    let chunk = next.strip_prefix(previous)?;
    Some(Grown {
        offset: held,
        chunk: chunk.to_owned(),
        units: held + units(chunk),
    })
}

fn id_of(item: &TurnItem) -> &str {
    any_item!(item, i => i.id.as_str())
}

fn streaming_text(item: &TurnItem) -> Option<&str> {
    match item {
        TurnItem::AssistantMessage(item) => Some(&item.text),
        TurnItem::Reasoning(item) => Some(&item.text),
        TurnItem::ProposedPlan(item) => Some(&item.markdown),
        _ => None,
    }
}

/// Whether the item is one that is still being written.
fn still_writing(item: &TurnItem) -> bool {
    macro_rules! running {
        ($item:ident) => {
            $item.streaming && $item.status.as_str() == "running"
        };
    }
    match item {
        TurnItem::AssistantMessage(item) => running!(item) && item.text_omitted.is_none(),
        TurnItem::Reasoning(item) => running!(item),
        TurnItem::ProposedPlan(item) => running!(item),
        _ => false,
    }
}

/// The growth of an item's text, if nothing else about it changed but that it may have finished.
fn item_growth(previous: &Held<TurnItem>, next: &TurnItem) -> Option<(Grown, bool)> {
    if !still_writing(&previous.value) {
        return None;
    }
    macro_rules! same {
        ($previous:ident, $next:ident, $text:ident) => {{
            let done = !$next.streaming;
            let finished = if done {
                $next.status.as_str() == "completed" && $next.completed_at == Some($next.updated_at)
            } else {
                $next.status.as_str() == "running" && $next.completed_at == $previous.completed_at
            };
            if !finished {
                return None;
            }
            let growth = grown(&$previous.$text, previous.units, &$next.$text)?;
            let mut expected = $previous.clone();
            expected.$text = $next.$text.clone();
            expected.updated_at = $next.updated_at;
            expected.streaming = $next.streaming;
            expected.status = $next.status.clone();
            expected.completed_at = $next.completed_at;
            (expected == *$next).then_some((growth, done))
        }};
    }
    match (&previous.value, next) {
        (TurnItem::AssistantMessage(previous_), TurnItem::AssistantMessage(next)) => {
            if next.text_omitted.is_some() {
                return None;
            }
            same!(previous_, next, text)
        }
        (TurnItem::Reasoning(previous_), TurnItem::Reasoning(next)) => same!(previous_, next, text),
        (TurnItem::ProposedPlan(previous_), TurnItem::ProposedPlan(next)) => {
            same!(previous_, next, markdown)
        }
        _ => None,
    }
}

fn open_plan(plan: &Plan) -> Option<&ProposedPlan> {
    match plan {
        Plan::ProposedPlan(plan) if matches!(plan.status.as_str(), "draft" | "active") => {
            Some(plan)
        }
        _ => None,
    }
}

#[derive(Default)]
pub(crate) struct Deltas {
    messages: Memory<Message>,
    items: Memory<TurnItem>,
    plans: Memory<ProposedPlan>,
}

impl Deltas {
    fn clear(&mut self) {
        *self = Self::default();
    }

    fn record_message(&mut self, message: &Message, held: Option<u64>) {
        let id = message.id.as_str();
        self.messages.take(id);
        if message.streaming {
            self.messages.keep(Held {
                id: id.to_owned(),
                units: held.unwrap_or_else(|| units(&message.text)),
                value: message.clone(),
            });
        }
    }

    fn record_item(&mut self, item: &TurnItem, held: Option<u64>) {
        let id = id_of(item);
        self.items.take(id);
        if still_writing(item)
            && let Some(text) = streaming_text(item)
        {
            self.items.keep(Held {
                id: id.to_owned(),
                units: held.unwrap_or_else(|| units(text)),
                value: item.clone(),
            });
        }
    }

    fn record_plan(&mut self, plan: &Plan, held: Option<u64>) {
        let id = match plan {
            Plan::ProposedPlan(plan) => plan.id.as_str(),
            Plan::TodoList(plan) => plan.id.as_str(),
        };
        self.plans.take(id);
        if let Some(plan) = open_plan(plan) {
            self.plans.keep(Held {
                id: id.to_owned(),
                units: held.unwrap_or_else(|| units(&plan.markdown)),
                value: plan.clone(),
            });
        }
    }

    /// Takes over what a snapshot gave the subscriber.
    pub(crate) fn seed(&mut self, projection: &OrchestrationV2ThreadProjection) {
        self.clear();
        for message in projection.messages.iter().filter(|m| m.streaming) {
            self.record_message(message, None);
        }
        for plan in &projection.plans {
            self.record_plan(plan, None);
        }
        for item in &projection.turn_items {
            let item = items::from_projection(item.clone());
            if still_writing(&item) {
                self.record_item(&item, None);
            }
        }
    }

    /// The growth of a message's text, if the subscriber holds the rest of it.
    fn message_growth(&self, next: &Message) -> Option<Grown> {
        let held = self.messages.0.iter().find(|h| h.id == next.id.as_str())?;
        let previous = &held.value;
        let growth = grown(&previous.text, held.units, &next.text)?;
        let mut expected = previous.clone();
        expected.text = next.text.clone();
        expected.updated_at = next.updated_at;
        expected.streaming = next.streaming;
        (previous.streaming && expected == *next).then_some(growth)
    }

    fn item_growth(&self, next: &TurnItem) -> Option<(Grown, bool)> {
        let id = id_of(next);
        let held = self.items.0.iter().find(|h| h.id == id)?;
        item_growth(held, next)
    }

    fn plan_growth(&self, next: &Plan) -> Option<Grown> {
        let next = open_plan(next)?;
        let held = self.plans.0.iter().find(|h| h.id == next.id.as_str())?;
        let previous = &held.value;
        let growth = grown(&previous.markdown, held.units, &next.markdown)?;
        let mut expected = previous.clone();
        expected.markdown = next.markdown.clone();
        (expected == *next).then_some(growth)
    }

    /// Replaces what only appends by its delta, and joins a record with the turn item that
    /// mirrors it.
    pub(crate) fn encode(&mut self, items: Vec<Item>) -> Vec<Item> {
        let mut out = Vec::with_capacity(items.len());
        let mut items = items.into_iter().peekable();
        while let Some(item) = items.next() {
            let Item::Event(event) = item else {
                if let Item::Snapshot(snapshot) = &item {
                    self.seed(&snapshot.projection);
                }
                out.push(item);
                continue;
            };
            let EventItem {
                sequence,
                event: ref domain,
                ..
            } = event;
            if domain.event_type() == "thread.deleted" {
                self.clear();
                out.push(Item::Event(event));
                continue;
            }
            match domain {
                DomainEvent::MessageUpdated(update) => {
                    let message = &update.payload;
                    let Some(growth) = self.message_growth(message) else {
                        self.record_message(message, None);
                        out.push(Item::Event(event));
                        continue;
                    };
                    let done = !message.streaming;
                    let mirror = items.peek().and_then(|next| match next {
                        Item::Event(EventItem {
                            sequence: at,
                            event: DomainEvent::TurnItemUpdated(mirror),
                            ..
                        }) if mirror.thread_id == update.thread_id && *at >= sequence => {
                            match &mirror.payload {
                                TurnItem::AssistantMessage(m) if m.message_id == message.id => {
                                    let (other, finished) = self.item_growth(&mirror.payload)?;
                                    (other.offset == growth.offset
                                        && other.chunk == growth.chunk
                                        && finished == done)
                                        .then_some((*at, mirror.clone(), other.units))
                                }
                                _ => None,
                            }
                        }
                        _ => None,
                    });
                    self.record_message(message, Some(growth.units));
                    let mut delta = MessageDelta {
                        kind: lit::TextDelta,
                        sequence,
                        target: lit::Message,
                        id: message.id.clone(),
                        mirror_item_id: None,
                        offset: growth.offset,
                        chunk: growth.chunk,
                        occurred_at: update.occurred_at,
                        updated_at: (message.updated_at != update.occurred_at)
                            .then_some(message.updated_at),
                        mirror_updated_at: None,
                        done: done.then_some(lit::True),
                    };
                    if let Some((at, mirror, held)) = mirror {
                        items.next();
                        self.record_item(&mirror.payload, Some(held));
                        delta.sequence = at;
                        delta.occurred_at = mirror.occurred_at;
                        delta.updated_at = (message.updated_at != mirror.occurred_at)
                            .then_some(message.updated_at);
                        if let TurnItem::AssistantMessage(m) = &mirror.payload {
                            delta.mirror_item_id = Some(m.id.clone());
                            delta.mirror_updated_at =
                                (m.updated_at != message.updated_at).then_some(m.updated_at);
                        }
                    }
                    out.push(Item::TextDelta(delta));
                }
                DomainEvent::PlanUpdated(update) => {
                    let plan = &update.payload;
                    let (Some(growth), Some(open)) = (self.plan_growth(plan), open_plan(plan))
                    else {
                        self.record_plan(plan, None);
                        out.push(Item::Event(event));
                        continue;
                    };
                    let mirror = items.peek().and_then(|next| match next {
                        Item::Event(EventItem {
                            sequence: at,
                            event: DomainEvent::TurnItemUpdated(mirror),
                            ..
                        }) if mirror.thread_id == update.thread_id && *at >= sequence => {
                            match &mirror.payload {
                                TurnItem::ProposedPlan(m) if m.plan_id == open.id => {
                                    let (other, finished) = self.item_growth(&mirror.payload)?;
                                    (!finished
                                        && other.offset == growth.offset
                                        && other.chunk == growth.chunk)
                                        .then_some((*at, mirror.clone(), other.units))
                                }
                                _ => None,
                            }
                        }
                        _ => None,
                    });
                    self.record_plan(plan, Some(growth.units));
                    let mut delta = PlanDelta {
                        kind: lit::TextDelta,
                        sequence,
                        target: lit::Plan,
                        id: open.id.clone(),
                        mirror_item_id: None,
                        offset: growth.offset,
                        chunk: growth.chunk,
                        occurred_at: update.occurred_at,
                        mirror_updated_at: None,
                    };
                    if let Some((at, mirror, held)) = mirror {
                        items.next();
                        self.record_item(&mirror.payload, Some(held));
                        delta.sequence = at;
                        delta.occurred_at = mirror.occurred_at;
                        if let TurnItem::ProposedPlan(m) = &mirror.payload {
                            delta.mirror_item_id = Some(m.id.clone());
                            delta.mirror_updated_at =
                                (m.updated_at != mirror.occurred_at).then_some(m.updated_at);
                        }
                    }
                    out.push(Item::TextDelta3(delta));
                }
                DomainEvent::TurnItemUpdated(update) => {
                    let Some((growth, done)) = self.item_growth(&update.payload) else {
                        self.record_item(&update.payload, None);
                        out.push(Item::Event(event));
                        continue;
                    };
                    self.record_item(&update.payload, Some(growth.units));
                    let (id, updated_at) = match &update.payload {
                        TurnItem::AssistantMessage(item) => (item.id.clone(), item.updated_at),
                        TurnItem::Reasoning(item) => (item.id.clone(), item.updated_at),
                        TurnItem::ProposedPlan(item) => (item.id.clone(), item.updated_at),
                        _ => {
                            out.push(Item::Event(event));
                            continue;
                        }
                    };
                    out.push(Item::TextDelta2(TurnItemDelta {
                        kind: lit::TextDelta,
                        sequence,
                        target: lit::TurnItem,
                        id,
                        offset: growth.offset,
                        chunk: growth.chunk,
                        occurred_at: update.occurred_at,
                        updated_at: (updated_at != update.occurred_at).then_some(updated_at),
                        done: done.then_some(lit::True),
                    }));
                }
                _ => out.push(Item::Event(event)),
            }
        }
        out
    }
}
