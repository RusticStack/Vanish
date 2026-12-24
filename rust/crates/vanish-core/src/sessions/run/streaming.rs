//! What a run holds back before writing: streamed assistant text, which paragraph mode delivers
//! at Markdown boundaries (`assistantStreaming.ts`), and counter-only turn snapshots
//! (`turnUsageCheckpoints.ts`).

use std::collections::HashMap;
use std::time::Duration;

use tokio::time::Instant;
use vanish_contracts::{
    OrchestrationV2ExecutionNodeKind, OrchestrationV2ExecutionNodeStatus,
    OrchestrationV2LatestVisibleMessageSummaryRole as Role, OrchestrationV2ProviderTurn,
    OrchestrationV2ProviderTurnStatus, OrchestrationV2TurnItem, ResponseStreamingMode,
};

use crate::model::Update;

/// Long enough to ride out normal gaps between chunks; short enough that text written before a
/// long tool call or background wait does not look lost.
const IDLE_FLUSH: Duration = Duration::from_millis(800);
const MIN_INTERVAL: Duration = Duration::from_millis(400);
const CHECKPOINT: Duration = Duration::from_secs(10);

/// Which record a streamed text belongs to: a message or an item, with its id.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct Key {
    message: bool,
    id: String,
}

struct Streamed<'a> {
    key: Key,
    text: &'a str,
    streaming: bool,
    reasoning: bool,
}

fn streamed(update: &Update) -> Option<Streamed<'_>> {
    match update {
        Update::MessageUpdated { message, .. } if message.role == Role::Assistant => {
            Some(Streamed {
                key: Key {
                    message: true,
                    id: message.id.to_string(),
                },
                text: &message.text,
                streaming: message.streaming,
                reasoning: false,
            })
        }
        Update::TurnItemUpdated { turn_item, .. } => {
            let (id, text, streaming, reasoning) = match turn_item.as_ref() {
                OrchestrationV2TurnItem::AssistantMessage(item) => {
                    (&item.id, &item.text, item.streaming, false)
                }
                OrchestrationV2TurnItem::Reasoning(item) => {
                    (&item.id, &item.text, item.streaming, true)
                }
                _ => return None,
            };
            Some(Streamed {
                key: Key {
                    message: false,
                    id: id.to_string(),
                },
                text,
                streaming,
                reasoning,
            })
        }
        _ => None,
    }
}

fn with_text(update: &Update, text: &str) -> Update {
    let mut update = update.clone();
    match &mut update {
        Update::MessageUpdated { message, .. } => text.clone_into(&mut message.text),
        Update::TurnItemUpdated { turn_item, .. } => match turn_item.as_mut() {
            OrchestrationV2TurnItem::AssistantMessage(item) => text.clone_into(&mut item.text),
            OrchestrationV2TurnItem::Reasoning(item) => text.clone_into(&mut item.text),
            _ => {}
        },
        _ => {}
    }
    update
}

#[derive(Debug, Default)]
struct Track {
    /// What has been delivered.
    text: String,
    at: Option<Instant>,
    /// Latest snapshot whose text has not all been delivered yet.
    held: Option<Update>,
    due: Option<Instant>,
    scan: Scan,
}

/// Holds streamed snapshots back until a Markdown boundary, at most every 400 ms. A snapshot held
/// that way is delivered whole once its message has been idle for 800 ms, so a provider that
/// pauses mid-turn still shows everything it wrote.
pub(super) struct StreamingFilter {
    mode: ResponseStreamingMode,
    tracks: HashMap<Key, Track>,
}

impl StreamingFilter {
    pub fn new(mode: ResponseStreamingMode) -> Self {
        Self {
            mode,
            tracks: HashMap::new(),
        }
    }

    /// What to write now for `update`: itself, a shorter snapshot, or nothing.
    pub fn filter(&mut self, update: &Update, now: Instant) -> Option<Update> {
        if let Update::NodeUpdated { node, .. } = update
            && node.kind == OrchestrationV2ExecutionNodeKind::AssistantMessage
            && node.status == OrchestrationV2ExecutionNodeStatus::Running
        {
            return None;
        }
        let Some(message) = streamed(update) else {
            return Some(update.clone());
        };
        if !message.streaming {
            self.tracks.remove(&message.key);
            return Some(update.clone());
        }
        if self.mode == ResponseStreamingMode::Turn {
            return None;
        }
        let previous = self.tracks.entry(message.key.clone()).or_default();
        let delivered = previous.text.as_str();
        let recent = previous
            .at
            .is_some_and(|at| now.duration_since(at) < MIN_INTERVAL);
        let mut ready = None;
        if !recent {
            previous.scan.advance(message.text);
            let end = previous.scan.ready_boundary();
            let candidate = &message.text[..end.unwrap_or(0)];
            // An idle delivery may already show more than the next boundary; never shrink it.
            // A provider rewrite or truncation is not a prefix and replaces it.
            if !delivered.starts_with(candidate) {
                ready = Some(candidate.len());
            }
        }
        let Some(end) = ready else {
            // Continuous reasoning may never pause or reach a paragraph break. Keep the first
            // pending deadline while replacing the snapshot it will deliver.
            let keep = message.reasoning && previous.held.is_some();
            previous.held = (message.text != previous.text).then(|| update.clone());
            if !keep {
                previous.due = Some(now + IDLE_FLUSH);
            }
            return None;
        };
        previous.text = message.text[..end].to_owned();
        previous.at = Some(now);
        previous.held = (end != message.text.len()).then(|| update.clone());
        previous.due = Some(now + IDLE_FLUSH);
        Some(with_text(update, &previous.text))
    }

    pub fn next_due(&self) -> Option<Instant> {
        self.tracks
            .values()
            .filter(|track| track.held.is_some())
            .filter_map(|track| track.due)
            .min()
    }

    /// The held snapshots due by `now`, counted as delivered.
    pub fn take_due(&mut self, now: Instant) -> Vec<Update> {
        let mut due = Vec::new();
        for track in self.tracks.values_mut() {
            if track.due.is_some_and(|at| at > now) {
                continue;
            }
            let Some(update) = track.held.take() else {
                continue;
            };
            if let Some(message) = streamed(&update) {
                message.text.clone_into(&mut track.text);
            }
            track.at = Some(now);
            due.push(update);
        }
        due
    }
}

/// How far the terminated lines of a growing Markdown text have been read.
#[derive(Debug, Default, Clone)]
struct Scan {
    text: String,
    /// Start of the partial line; every line before it has been scanned.
    line_start: usize,
    fence: Option<Fence>,
    boundary: Option<usize>,
    title_awaiting_content: bool,
}

#[derive(Debug, Clone, Copy)]
struct Fence {
    marker: u8,
    length: usize,
    indent: usize,
    /// A fence opened on a list item line ends with the item, at a line indented less.
    min_indent: usize,
}

impl Scan {
    fn advance(&mut self, text: &str) {
        if text == self.text {
            return;
        }
        let mut from = self.text.len();
        if !text.starts_with(&self.text) {
            *self = Self::default();
            from = 0;
        }
        let bytes = text.as_bytes();
        if from > 0 && bytes[from - 1] == b'\r' && bytes.get(from) == Some(&b'\n') {
            if self.boundary == Some(self.line_start) {
                self.boundary = Some(self.line_start + 1);
            }
            from += 1;
            self.line_start = from;
        }
        while let Some(found) = bytes[from..]
            .iter()
            .position(|b| matches!(b, b'\n' | b'\r'))
        {
            let mut newline = from + found;
            let line = text[self.line_start..newline].trim_end_matches([' ', '\t', '\r']);
            if bytes[newline] == b'\r' && bytes.get(newline + 1) == Some(&b'\n') {
                newline += 1;
            }
            self.line(line, newline + 1);
            self.line_start = newline + 1;
            from = self.line_start;
        }
        text.clone_into(&mut self.text);
    }

    /// Reads one line without its trailing blanks; `next` is where the following line starts.
    fn line(&mut self, line: &str, next: usize) {
        let start = self.line_start;
        if let Some(fence) = self.fence
            && fence.min_indent > 0
            && !line.is_empty()
            && indent_of(line) < fence.min_indent
        {
            self.fence = None;
        }
        if self.fence.is_none()
            && start > 0
            && !self.title_awaiting_content
            && list_item_start(line).is_some()
        {
            self.boundary = Some(start);
        }
        if let Some(found) = fence_at(line) {
            match self.fence {
                None => {
                    self.fence = Some(Fence {
                        marker: found.marker,
                        length: found.length,
                        indent: indent_of(&line[..found.prefix]),
                        min_indent: 0,
                    });
                    self.title_awaiting_content = false;
                }
                // CommonMark: a closing fence carries no info string.
                Some(open)
                    if found.marker == open.marker
                        && found.length >= open.length
                        && indent_of(&line[..found.prefix]) <= open.indent + 3
                        && line.len() == found.prefix + found.length =>
                {
                    self.fence = None;
                    self.boundary = Some(next);
                }
                Some(_) => {}
            }
        } else if let Some(found) = self
            .fence
            .is_none()
            .then(|| list_item_fence(line))
            .flatten()
        {
            self.fence = Some(found);
            self.title_awaiting_content = false;
        } else if self.fence.is_some() {
        } else if line.is_empty() && start > 0 {
            if !self.title_awaiting_content {
                self.boundary = Some(next);
            }
        } else {
            if start > 0 && !self.title_awaiting_content && is_heading(line) {
                self.boundary = Some(start);
            }
            self.title_awaiting_content = is_section_title(line);
        }
    }

    /// The partial line may still change, so its list item start is checked here, not kept.
    fn ready_boundary(&self) -> Option<usize> {
        if self.fence.is_none() && self.line_start > 0 && !self.title_awaiting_content {
            let line = &self.text[self.line_start..];
            let line = line.split(['\n', '\r']).next().unwrap_or_default();
            if list_item_start(line)
                .is_some_and(|rest| !rest.trim_start_matches([' ', '\t', '\r']).is_empty())
            {
                return Some(self.line_start);
            }
        }
        self.boundary
    }
}

/// Columns of the leading blanks, with CommonMark's 4-column tab stops.
fn indent_of(line: &str) -> usize {
    skip_indent(line, 0, 0).1
}

fn skip_indent(line: &str, mut at: usize, mut column: usize) -> (usize, usize) {
    while let Some(byte) = line.as_bytes().get(at) {
        match byte {
            b' ' => column += 1,
            b'\t' => column += 4 - column % 4,
            _ => break,
        }
        at += 1;
    }
    (at, column)
}

/// The length of a list marker (`-`, `*`, `+`, `1.`, `2)`) at the start of `text`.
fn list_marker(text: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    if matches!(bytes.first(), Some(b'-' | b'*' | b'+')) {
        return Some(1);
    }
    let digits = bytes.iter().take_while(|b| b.is_ascii_digit()).count();
    ((1..=9).contains(&digits) && matches!(bytes.get(digits), Some(b'.' | b')')))
        .then_some(digits + 1)
}

/// What follows the marker and the blank of a line that starts a list item.
fn list_item_start(line: &str) -> Option<&str> {
    let text = line.trim_start_matches([' ', '\t']);
    let marker = list_marker(text)?;
    let rest = &text[marker..];
    rest.starts_with([' ', '\t']).then(|| &rest[1..])
}

struct FenceLine {
    /// Bytes of blanks before the marker.
    prefix: usize,
    marker: u8,
    length: usize,
}

/// A backtick fence's info string cannot contain a backtick, so "```npm test``` runs" is inline
/// code.
fn fence_at(line: &str) -> Option<FenceLine> {
    let text = line.trim_start_matches([' ', '\t']);
    let marker = *text.as_bytes().first()?;
    let length = text.bytes().take_while(|b| *b == marker).count();
    let fence = length >= 3
        && match marker {
            b'~' => true,
            b'`' => !text[length..].contains('`'),
            _ => false,
        };
    fence.then(|| FenceLine {
        prefix: line.len() - text.len(),
        marker,
        length,
    })
}

/// A fence opened after list markers (`- ````, `1. - ~~~`); its indent is the content column.
fn list_item_fence(line: &str) -> Option<Fence> {
    let (mut at, mut column) = skip_indent(line, 0, 0);
    let mut matched = false;
    while let Some(length) = list_marker(&line[at..]) {
        let after = column + length;
        (at, column) = skip_indent(line, at + length, after);
        if column == after || column - after > 4 {
            return None;
        }
        matched = true;
    }
    let found = matched.then(|| fence_at(&line[at..])).flatten()?;
    Some(Fence {
        marker: found.marker,
        length: found.length,
        indent: column,
        min_indent: column,
    })
}

/// An ATX heading without indentation ends paragraphs and lists without a blank line.
fn is_heading(line: &str) -> bool {
    let hashes = line.bytes().take_while(|b| *b == b'#').count();
    (1..=6).contains(&hashes) && matches!(line.as_bytes().get(hashes), None | Some(b' ' | b'\t'))
}

/// A heading, or a line that is all bold: its content should arrive with it.
fn is_section_title(line: &str) -> bool {
    let text = line.trim_start_matches(' ');
    if line.len() - text.len() > 3 {
        return false;
    }
    if is_heading(text) {
        return true;
    }
    let bold = text.strip_suffix(':').unwrap_or(text);
    bold.strip_prefix("**")
        .and_then(|rest| rest.strip_suffix("**"))
        .is_some_and(|inner| !inner.is_empty() && !inner.contains("**") && !inner.ends_with('*'))
}

/// Only the root turn of one live attempt. Native children have independent lifetimes and can be
/// handed off, so their snapshots never enter this buffer.
#[derive(Default)]
pub(super) struct UsageCheckpoints {
    previous: Option<OrchestrationV2ProviderTurn>,
    pending: Option<Update>,
    deadline: Option<Instant>,
}

/// What to do with a root turn snapshot.
pub(super) enum Offer {
    /// Only its counters moved: it waits.
    Hold,
    /// Write it, after the held one when it does not carry its counters.
    Write(Option<Update>),
}

impl UsageCheckpoints {
    pub fn due(&self) -> Option<Instant> {
        self.pending.as_ref().and(self.deadline)
    }

    pub fn take_due(&mut self, now: Instant) -> Option<Update> {
        if self.deadline.is_none_or(|deadline| now < deadline) {
            return None;
        }
        let flush = self.pending.take()?;
        self.deadline = Some(now + CHECKPOINT);
        Some(flush)
    }

    pub fn finish(&mut self) -> Option<Update> {
        self.previous = None;
        self.deadline = None;
        self.pending.take()
    }

    /// The held counters, when `turn` is theirs and carries none.
    pub fn pending_turn(&self) -> Option<&OrchestrationV2ProviderTurn> {
        match &self.pending {
            Some(Update::ProviderTurnUpdated { provider_turn, .. }) => Some(provider_turn),
            _ => None,
        }
    }

    pub fn offer(
        &mut self,
        update: &Update,
        turn: &OrchestrationV2ProviderTurn,
        now: Instant,
        immediate: bool,
    ) -> Offer {
        let counters_only = !immediate
            && turn.status == OrchestrationV2ProviderTurnStatus::Running
            && turn.token_usage.is_some()
            && self.deadline.is_some_and(|deadline| now < deadline)
            && self.previous.as_ref().is_some_and(|previous| {
                previous.token_usage.is_some() && {
                    let mut same = turn.clone();
                    same.token_usage.clone_from(&previous.token_usage);
                    same == *previous
                }
            });
        if counters_only {
            self.pending = Some(update.clone());
            return Offer::Hold;
        }
        // A newer full snapshot supersedes the held counters. An ending turn without counters
        // inherits them from the stored row.
        let held_turn = self.pending_turn().map(|held| held.id.clone());
        let pending = self.pending.take();
        let flush = pending
            .filter(|_| held_turn.is_some_and(|id| id != turn.id) || turn.token_usage.is_none());
        self.previous = Some(turn.clone());
        self.deadline = Some(now + CHECKPOINT);
        Offer::Write(flush)
    }
}

#[cfg(test)]
mod tests {
    use super::Scan;

    fn ready(text: &str) -> &str {
        let mut scan = Scan::default();
        scan.advance(text);
        &text[..scan.ready_boundary().unwrap_or(0)]
    }

    #[test]
    fn text_is_delivered_up_to_the_last_finished_block() {
        assert_eq!(ready("one paragraph, still grow"), "");
        assert_eq!(ready("one\n\ntwo"), "one\n\n");
        assert_eq!(ready("intro\n- first\n- sec"), "intro\n- first\n");
        assert_eq!(ready("text\n# Title\nbody"), "text\n");
        assert_eq!(ready("**Title**\n\nbody"), "");
        assert_eq!(ready("a\n\n```\ncode\n\n- not a list\n"), "a\n\n");
        assert_eq!(ready("```\ncode\n```\nafter"), "```\ncode\n```\n");
        assert_eq!(
            ready("```npm test``` runs\r\n\r\nx"),
            "```npm test``` runs\r\n\r\n"
        );
    }
}
