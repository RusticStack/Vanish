//! The assistant's answer and reasoning of a turn, streamed in segments.
//!
//! `agy` sends pieces, sometimes with the id of the message they belong to. A segment is one
//! piece of the timeline: it ends when another kind of output or another message begins.

use std::collections::HashMap;
use std::time::Duration;

use tokio::time::Instant;
use vanish_acp::ends_inside_code;
use vanish_contracts::{
    DateTimeUtc, OrchestrationV2NativeRefStrength,
    OrchestrationV2TurnItemAssistantMessagePhase as Phase,
};
use vanish_timeline::{is_interim, is_substantive};

use super::records::Records;
use crate::model::Update;
use crate::sessions::bridge::{ItemPositions, TextItem, TextKind};

/// Changed text is written at most this often.
const FLUSH: Duration = Duration::from_millis(50);
/// Shorter texts before the last one may be narration instead of an answer.
const NARRATION_CHARS: usize = 180;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Assistant,
    Reasoning,
}

impl Kind {
    fn name(self) -> &'static str {
        match self {
            Self::Assistant => "assistant",
            Self::Reasoning => "reasoning",
        }
    }
}

#[derive(Debug, Clone)]
struct Segment {
    native_item_id: String,
    /// The agent's id of the message.
    message_id: Option<String>,
    started_at: DateTimeUtc,
    text: String,
    is_final: bool,
    /// Written once: the node only changes at the start and at the end.
    written: bool,
}

impl Segment {
    fn has_text(&self) -> bool {
        !self.text.trim().is_empty()
    }
}

/// The text of one turn. Everything it returns goes to the timeline in order.
pub(super) struct Texts {
    native_turn_id: String,
    current: Option<(Kind, Segment)>,
    /// When the changed text of the current segment is due.
    due: Option<Instant>,
    /// Segments with a message id, for text the agent adds to them later.
    named: HashMap<(&'static str, String), Segment>,
    started: [u32; 2],
    /// Answers since the last tool call; the last of them ends the turn.
    closing: Vec<Segment>,
}

/// What writing a segment needs.
pub(super) struct Ink<'a> {
    pub records: &'a Records,
    pub positions: &'a mut ItemPositions,
    pub now: DateTimeUtc,
}

impl Ink<'_> {
    fn write(&mut self, kind: Kind, segment: &mut Segment, completed: bool, out: &mut Vec<Update>) {
        let mut position = self.positions.get(&segment.native_item_id, self.now);
        position.started_at = segment.started_at;
        let updates = self.records.text(
            &TextItem {
                native_item_id: &segment.native_item_id,
                strength: OrchestrationV2NativeRefStrength::Weak,
                position,
                text: &segment.text,
                completed,
                kind: match kind {
                    Kind::Assistant => TextKind::Assistant {
                        phase: segment.is_final.then_some(Phase::FinalAnswer),
                        is_async: false,
                    },
                    Kind::Reasoning => TextKind::Reasoning,
                },
            },
            self.now,
        );
        let skipped = usize::from(segment.written && !completed);
        segment.written = true;
        out.extend(updates.into_iter().skip(skipped));
    }
}

impl Texts {
    pub(super) fn new(native_turn_id: String) -> Self {
        Self {
            native_turn_id,
            current: None,
            due: None,
            named: HashMap::new(),
            started: [0; 2],
            closing: Vec::new(),
        }
    }

    pub(super) fn due(&self) -> Option<Instant> {
        self.due
    }

    /// Adds a piece. The first of a segment is written at once, later ones together.
    pub(super) fn append(
        &mut self,
        kind: Kind,
        text: &str,
        message_id: Option<&str>,
        mut ink: Ink<'_>,
        out: &mut Vec<Update>,
    ) {
        if text.is_empty() {
            return;
        }
        let message_id = message_id.filter(|id| !id.is_empty());
        let continues = self.current.as_ref().is_some_and(|(current, segment)| {
            *current == kind
                && (message_id.is_none()
                    || segment.message_id.is_none()
                    || segment.message_id.as_deref() == message_id)
        });
        if !continues {
            self.close(&mut ink, out);
        }
        let (_, segment) = match &mut self.current {
            Some(current) => current,
            None => {
                let segment = self.open(kind, message_id, ink.now);
                self.current.insert((kind, segment))
            }
        };
        if segment.message_id.is_none() {
            // The agent may leave the id off the first piece.
            segment.message_id = message_id.map(str::to_owned);
        }
        segment.text.push_str(text);
        if segment.written {
            self.due.get_or_insert_with(|| Instant::now() + FLUSH);
        } else {
            ink.write(kind, segment, false, out);
        }
    }

    fn open(&mut self, kind: Kind, message_id: Option<&str>, now: DateTimeUtc) -> Segment {
        let known = message_id.and_then(|id| self.named.get(&(kind.name(), id.to_owned())));
        if let Some(known) = known {
            return Segment {
                written: false,
                ..known.clone()
            };
        }
        let started = &mut self.started[usize::from(kind == Kind::Reasoning)];
        let native_item_id = match message_id {
            Some(id) => format!("{}:{}:message:{id}", self.native_turn_id, kind.name()),
            None => format!("{}:{}:{started}", self.native_turn_id, kind.name()),
        };
        *started += 1;
        Segment {
            native_item_id,
            message_id: message_id.map(str::to_owned),
            started_at: now,
            text: String::new(),
            is_final: false,
            written: false,
        }
    }

    /// Writes what changed since the last time, once it is due.
    pub(super) fn flush(&mut self, now: Instant, mut ink: Ink<'_>, out: &mut Vec<Update>) {
        if self.due.is_none_or(|due| due > now) {
            return;
        }
        self.due = None;
        if let Some((kind, segment)) = &mut self.current {
            ink.write(*kind, segment, false, out);
        }
    }

    /// Ends the current segment.
    pub(super) fn close(&mut self, ink: &mut Ink<'_>, out: &mut Vec<Update>) {
        self.due = None;
        let Some((kind, mut segment)) = self.current.take() else {
            return;
        };
        ink.write(kind, &mut segment, true, out);
        if let Some(id) = &segment.message_id {
            self.named
                .insert((kind.name(), id.clone()), segment.clone());
        }
        if kind == Kind::Assistant {
            self.closing
                .retain(|closed| closed.native_item_id != segment.native_item_id);
            self.closing.push(segment);
        }
    }

    /// A new tool call: the text before it is no longer the end of the turn. Text without a
    /// message id that stops inside a code block goes on after the call.
    pub(super) fn tool_started(&mut self, mut ink: Ink<'_>, out: &mut Vec<Update>) {
        let goes_on = self.current.as_ref().is_some_and(|(_, segment)| {
            segment.message_id.is_none() && ends_inside_code(&segment.text)
        });
        if !goes_on {
            self.close(&mut ink, out);
        }
        self.closing.clear();
    }

    /// The last answer has text and is not marked as final yet.
    pub(super) fn has_open_reply(&self) -> bool {
        self.last_reply()
            .is_some_and(|reply| !reply.is_final && reply.has_text())
    }

    /// The last answer is more than narration between tool calls.
    pub(super) fn has_substantive_reply(&self) -> bool {
        self.last_reply()
            .is_some_and(|reply| is_substantive(&reply.text))
    }

    pub(super) fn has_reply_text(&self) -> bool {
        self.last_reply().is_some_and(Segment::has_text)
    }

    /// The agent's last words, unless a tool call followed them.
    pub(super) fn last_words(&self) -> &str {
        self.last_reply().map_or("", |reply| &reply.text)
    }

    fn last_reply(&self) -> Option<&Segment> {
        match &self.current {
            Some((Kind::Assistant, segment)) => Some(segment),
            _ => self.closing.last(),
        }
    }

    /// Ends the text; the last answer stands for itself, because the next output answers a
    /// message sent meanwhile.
    pub(super) fn finish_reply(&mut self, mut ink: Ink<'_>, out: &mut Vec<Update>) {
        if let Some((Kind::Assistant, segment)) = &mut self.current {
            segment.is_final |= segment.has_text();
        }
        self.close(&mut ink, out);
        if let Some(reply) = self.closing.last_mut()
            && reply.has_text()
        {
            mark_final(reply, &mut ink, out);
        }
    }

    /// The turn completed: answers the agent went on from without a tool call are answers too,
    /// except short narration before a full one.
    pub(super) fn mark_answers(&mut self, mut ink: Ink<'_>, out: &mut Vec<Update>) {
        let Some((last, earlier)) = self.closing.split_last_mut() else {
            return;
        };
        let last = last.text.trim().chars().count();
        for segment in earlier {
            let text = segment.text.trim();
            let length = text.chars().count();
            let narration = length < NARRATION_CHARS && last > length * 2 && is_interim(text);
            if length > 0 && !narration {
                mark_final(segment, &mut ink, out);
            }
        }
    }
}

fn mark_final(segment: &mut Segment, ink: &mut Ink<'_>, out: &mut Vec<Update>) {
    if !segment.is_final {
        segment.is_final = true;
        ink.write(Kind::Assistant, segment, true, out);
    }
}
