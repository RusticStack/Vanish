//! Turns `session/update` notifications into events: text segments, tool calls, plans and usage.
//!
//! Replaces the projection in `runtimeModel.ts` and `adapter.ts`.

use std::collections::HashMap;

use serde_json::Value;

use crate::antigravity::{Steps, UpdateSteps};
use crate::event::{
    EventKind, NoticeLevel, StepStatus, TodoStep, TokenUsage, Tool, ToolCall, ToolStatus,
};
use crate::tool::{Progress, ToolState, is_forwarded_child_call};

/// Longest run of text kept in one item before a new one starts.
const MAX_SEGMENT_BYTES: usize = 1024 * 1024;
const MAX_CHUNK_CHARS: usize = 65_536;
/// Most tool calls tracked in one turn.
const MAX_TOOLS: usize = 4_096;
/// ACP reasoning has no sections.
const PART: &str = "0";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TextKind {
    Assistant,
    Reasoning,
}

#[derive(Debug, Clone)]
struct Segment {
    item_id: String,
    message_id: Option<String>,
    text: String,
}

impl Segment {
    fn complete(&self, kind: TextKind, phase: Option<&str>) -> EventKind {
        let item_id = self.item_id.clone();
        let text = self.text.clone();
        match kind {
            TextKind::Assistant => EventKind::Text {
                item_id,
                text,
                phase: phase.map(str::to_owned),
            },
            TextKind::Reasoning => EventKind::Reasoning {
                item_id,
                part: PART.into(),
                text,
            },
        }
    }
}

#[derive(Debug, Default)]
struct Tracked {
    state: ToolState,
    emitted: Option<ToolCall>,
    /// The client served the read this call makes, so it succeeded whatever `agy` says.
    served: bool,
    finished: bool,
}

/// The items of the current turn.
#[derive(Debug, Default)]
pub(crate) struct Transcript {
    turn: u64,
    next_segment: u64,
    assistant: Option<Segment>,
    reasoning: Option<Segment>,
    /// The last closed assistant segment, reopened when its message goes on, and marked as the
    /// final answer when the turn completes with it last.
    closed: Option<Segment>,
    tools: HashMap<String, Tracked>,
    order: Vec<String>,
    update_steps: UpdateSteps,
    /// Reads served before their tool call was announced.
    served_paths: Vec<String>,
    usage: Option<TokenUsage>,
}

const CLIENT_READ_TITLES: [&str; 2] = ["Running client_view_file", "Run client_view_file?"];

fn read_target(state: &ToolState) -> Option<&str> {
    if !CLIENT_READ_TITLES.contains(&state.text_field("title")?) {
        return None;
    }
    state
        .fields
        .get("locations")
        .and_then(|locations| locations[0]["path"].as_str())
        .or_else(|| state.fields.get("rawInput")?["absolute_path"].as_str())
}

/// The text shown for a content block; anything but text is named, not inlined.
#[must_use]
pub fn display_text(content: &Value) -> Option<String> {
    let field = |value: &Value, max: usize| -> String {
        value
            .as_str()
            .map_or("", str::trim)
            .chars()
            .take(max)
            .collect()
    };
    let uri = |value: &Value| {
        let uri = field(value, 4_096);
        if uri.to_ascii_lowercase().starts_with("data:") {
            String::new()
        } else {
            uri
        }
    };
    let bounded = |text: &str| text.chars().take(MAX_CHUNK_CHARS).collect::<String>();
    let or = |text: String, fallback: &str| {
        if text.is_empty() {
            fallback.to_owned()
        } else {
            text
        }
    };
    let suffix = |uri: String| {
        if uri.is_empty() {
            uri
        } else {
            format!(": {uri}")
        }
    };
    Some(match content["type"].as_str()? {
        "text" => bounded(content["text"].as_str()?),
        "resource_link" => {
            let label = or(
                or(field(&content["title"], 512), &field(&content["name"], 512)),
                "resource",
            );
            let description = field(&content["description"], 2_048);
            let uri = uri(&content["uri"]);
            let head = if description.is_empty() {
                label
            } else {
                format!("{label}: {description}")
            };
            if uri.is_empty() {
                head
            } else {
                format!("{head}\n{uri}")
            }
        }
        "resource" => {
            let resource = &content["resource"];
            match resource["text"].as_str() {
                Some(text) => bounded(text),
                None => {
                    let mime = field(&resource["mimeType"], 256);
                    let mime = if mime.is_empty() {
                        mime
                    } else {
                        format!(" ({mime})")
                    };
                    format!(
                        "[ACP binary resource{mime}{}]",
                        suffix(uri(&resource["uri"]))
                    )
                }
            }
        }
        "image" => format!(
            "[ACP image ({}){}]",
            or(field(&content["mimeType"], 256), "unknown type"),
            suffix(uri(&content["uri"]))
        ),
        "audio" => format!(
            "[ACP audio ({})]",
            or(field(&content["mimeType"], 256), "unknown type")
        ),
        other => format!(
            "[Unsupported ACP content: {}]",
            other.chars().take(128).collect::<String>()
        ),
    })
}

/// Whether text without a message id stops inside a code block or span, where a tool call must
/// not split it.
#[must_use]
pub fn ends_inside_code(text: &str) -> bool {
    let mut fence: Option<(char, usize)> = None;
    let mut ticks = 0;
    for line in text.split('\n') {
        let line = line.strip_suffix('\r').unwrap_or(line);
        let indented = line.len() - line.trim_start_matches(' ').len();
        let body = &line[indented..];
        let marker = body.chars().next().filter(|c| matches!(c, '`' | '~'));
        let run = marker.map_or(0, |marker| {
            body.chars().take_while(|c| *c == marker).count()
        });
        let rest = &body[run..];
        if let Some((open, length)) = fence {
            if indented <= 3 && marker == Some(open) && run >= length && rest.trim().is_empty() {
                fence = None;
                ticks = 0;
            }
            continue;
        }
        if indented <= 3
            && run >= 3
            && let Some(marker) = marker
            && (marker == '~' || !rest.contains('`'))
        {
            fence = Some((marker, run));
            ticks = 0;
            continue;
        }
        if line.trim().is_empty() {
            ticks = 0;
            continue;
        }
        let mut chars = line.chars().peekable();
        while let Some(c) = chars.next() {
            if ticks == 0 && c == '\\' {
                chars.next();
                continue;
            }
            if c != '`' {
                continue;
            }
            let mut length = 1;
            while chars.next_if_eq(&'`').is_some() {
                length += 1;
            }
            if ticks == 0 {
                ticks = length;
            } else if ticks == length {
                ticks = 0;
            }
        }
    }
    fence.is_some() || ticks > 0
}

fn plan_steps(entries: &Value) -> Option<Vec<TodoStep>> {
    Some(
        entries
            .as_array()?
            .iter()
            .enumerate()
            .filter_map(|(index, entry)| {
                let content = entry["content"].as_str()?.trim();
                Some(TodoStep {
                    text: if content.is_empty() {
                        format!("Step {}", index + 1)
                    } else {
                        content.to_owned()
                    },
                    status: match entry["status"].as_str() {
                        Some("completed") => StepStatus::Completed,
                        Some("in_progress" | "inProgress") => StepStatus::Running,
                        _ => StepStatus::Pending,
                    },
                })
            })
            .collect(),
    )
}

fn todo_list(steps: Vec<TodoStep>) -> EventKind {
    EventKind::TodoList {
        explanation: None,
        steps,
    }
}

impl Transcript {
    pub(crate) fn begin_turn(&mut self, out: &mut Vec<EventKind>) {
        self.close_text(out);
        self.turn += 1;
        self.next_segment = 0;
        self.closed = None;
        self.tools.clear();
        self.order.clear();
        self.served_paths.clear();
        self.update_steps = UpdateSteps::default();
    }

    /// The state of a call announced in this turn.
    pub(crate) fn tool(&self, tool_call_id: &str) -> Option<&ToolState> {
        self.tools.get(tool_call_id).map(|tracked| &tracked.state)
    }

    /// Whether a tool the agent started has not settled.
    pub(crate) fn has_running_tool(&self) -> bool {
        self.tools
            .values()
            .any(|tracked| !tracked.finished && tracked.state.progress() == Some(Progress::Running))
    }

    fn slot(&mut self, kind: TextKind) -> &mut Option<Segment> {
        match kind {
            TextKind::Assistant => &mut self.assistant,
            TextKind::Reasoning => &mut self.reasoning,
        }
    }

    fn close(&mut self, kind: TextKind, out: &mut Vec<EventKind>) {
        let Some(segment) = self.slot(kind).take() else {
            return;
        };
        out.push(segment.complete(kind, None));
        if kind == TextKind::Assistant {
            self.closed = Some(segment);
        }
    }

    pub(crate) fn close_text(&mut self, out: &mut Vec<EventKind>) {
        self.close(TextKind::Reasoning, out);
        self.close(TextKind::Assistant, out);
    }

    fn close_text_for_new_tool(&mut self, out: &mut Vec<EventKind>) {
        for kind in [TextKind::Assistant, TextKind::Reasoning] {
            let splittable = self.slot(kind).as_ref().is_some_and(|segment| {
                segment.message_id.is_some() || !ends_inside_code(&segment.text)
            });
            if splittable {
                self.close(kind, out);
            }
        }
    }

    fn text(&mut self, kind: TextKind, update: &Value, out: &mut Vec<EventKind>) {
        let Some(delta) = display_text(&update["content"]).filter(|text| !text.is_empty()) else {
            return;
        };
        self.close(
            match kind {
                TextKind::Assistant => TextKind::Reasoning,
                TextKind::Reasoning => TextKind::Assistant,
            },
            out,
        );
        let message_id = update["messageId"]
            .as_str()
            .filter(|id| !id.is_empty())
            .map(str::to_owned);
        let ends = self.slot(kind).as_ref().is_some_and(|segment| {
            let other_message = message_id.is_some()
                && segment.message_id.is_some()
                && segment.message_id != message_id;
            other_message || segment.text.len() > MAX_SEGMENT_BYTES
        });
        if ends {
            self.close(kind, out);
        }
        if self.slot(kind).is_none() {
            let reopened = (kind == TextKind::Assistant && message_id.is_some())
                .then(|| {
                    self.closed
                        .take_if(|closed| closed.message_id == message_id)
                })
                .flatten();
            let segment = reopened.unwrap_or_else(|| {
                self.next_segment += 1;
                let name = match kind {
                    TextKind::Assistant => "assistant",
                    TextKind::Reasoning => "reasoning",
                };
                Segment {
                    item_id: format!("{}:{name}:{}", self.turn, self.next_segment),
                    message_id: None,
                    text: String::new(),
                }
            });
            *self.slot(kind) = Some(segment);
        }
        if let Some(segment) = self.slot(kind) {
            if segment.message_id.is_none() {
                segment.message_id = message_id;
            }
            segment.text.push_str(&delta);
            let item_id = segment.item_id.clone();
            out.push(match kind {
                TextKind::Assistant => EventKind::TextDelta { item_id, delta },
                TextKind::Reasoning => EventKind::ReasoningDelta {
                    item_id,
                    part: PART.into(),
                    delta,
                },
            });
        }
    }

    fn publish(&mut self, id: &str, out: &mut Vec<EventKind>) {
        let Some(tracked) = self.tools.get_mut(id) else {
            return;
        };
        let status = match tracked.state.progress() {
            _ if tracked.served => ToolStatus::Completed,
            Some(Progress::Completed) => ToolStatus::Completed,
            Some(Progress::Failed) => ToolStatus::Failed,
            _ => ToolStatus::Running,
        };
        let call = ToolCall {
            item_id: id.to_owned(),
            status,
            tool: tracked.state.tool(id),
        };
        if tracked.emitted.as_ref() == Some(&call) {
            return;
        }
        tracked.emitted = Some(call.clone());
        tracked.finished = status != ToolStatus::Running;
        out.push(if tracked.finished {
            EventKind::ToolFinished(call)
        } else {
            EventKind::ToolStarted(call)
        });
    }

    fn tool_update(&mut self, id: &str, update: &Value, out: &mut Vec<EventKind>) {
        if !self.tools.contains_key(id) {
            if self.tools.len() >= MAX_TOOLS {
                return;
            }
            self.close_text_for_new_tool(out);
            self.order.push(id.to_owned());
        }
        let tracked = self.tools.entry(id.to_owned()).or_default();
        tracked.state.apply(update);
        // The read was served; the error `agy` attaches later belongs to another step.
        if tracked.served && update["status"] == "failed" {
            tracked.state.fields.remove("rawOutput");
        }
        if let Some(path) = read_target(&tracked.state)
            && let Some(index) = self.served_paths.iter().position(|served| served == path)
        {
            self.served_paths.remove(index);
            tracked.served = true;
        }
        self.publish(id, out);
    }

    /// The client answered a read of `path`. `agy` never completes a subagent's
    /// `client_view_file` call and later fails it with an unrelated error, so it is settled here.
    pub(crate) fn served_read(&mut self, path: &str, out: &mut Vec<EventKind>) {
        let open = self.order.iter().find(|id| {
            self.tools.get(*id).is_some_and(|tracked| {
                !tracked.served && !tracked.finished && read_target(&tracked.state) == Some(path)
            })
        });
        match open.cloned() {
            Some(id) => {
                if let Some(tracked) = self.tools.get_mut(&id) {
                    tracked.served = true;
                }
                self.publish(&id, out);
            }
            None if self.served_paths.len() < 32 => self.served_paths.push(path.to_owned()),
            None => {}
        }
    }

    /// Applies the `update` of a `session/update` notification of this session.
    pub(crate) fn update(&mut self, session_id: &str, update: &Value, out: &mut Vec<EventKind>) {
        match update["sessionUpdate"].as_str().unwrap_or_default() {
            "agent_message_chunk" => self.text(TextKind::Assistant, update, out),
            "agent_thought_chunk" => self.text(TextKind::Reasoning, update, out),
            "tool_call" | "tool_call_update" => {
                let Some(id) = update["toolCallId"]
                    .as_str()
                    .map(str::trim)
                    .filter(|id| !id.is_empty())
                else {
                    return;
                };
                if is_forwarded_child_call(id, session_id) {
                    return;
                }
                match self.update_steps.read(update) {
                    Steps::Other => self.tool_update(id, update, out),
                    Steps::Silent => {}
                    Steps::List(steps) => out.push(todo_list(steps)),
                }
            }
            "plan" => {
                if let Some(steps) = plan_steps(&update["entries"]) {
                    out.push(todo_list(steps));
                }
            }
            "plan_update" => {
                let plan = &update["plan"];
                let id = plan["planId"].as_str().map_or("", str::trim);
                match plan["type"].as_str() {
                    _ if id.is_empty() => {}
                    Some("items") => {
                        if let Some(steps) = plan_steps(&plan["entries"]) {
                            out.push(todo_list(steps));
                        }
                    }
                    Some("markdown") => {
                        if let Some(markdown) = plan["content"].as_str() {
                            out.push(EventKind::Plan {
                                item_id: id.to_owned(),
                                markdown: markdown.to_owned(),
                            });
                        }
                    }
                    _ => {}
                }
            }
            "usage_update" => {
                if let Some(used) = update["used"].as_u64() {
                    let usage = TokenUsage {
                        used_tokens: used,
                        max_tokens: update["size"].as_u64().filter(|size| *size > 0),
                        ..TokenUsage::default()
                    };
                    self.usage = Some(usage.clone());
                    out.push(EventKind::Usage(usage));
                }
            }
            "compaction_update" => {
                let Some(compaction) = update["compactionId"].as_str() else {
                    return;
                };
                let id = format!("acp-compaction:{compaction}");
                let status = match update["status"].as_str() {
                    Some("completed") => ToolStatus::Completed,
                    Some("failed" | "cancelled") => ToolStatus::Failed,
                    _ => ToolStatus::Running,
                };
                let call = ToolCall {
                    item_id: id,
                    status,
                    tool: Tool::Compaction,
                };
                out.push(if status == ToolStatus::Running {
                    EventKind::ToolStarted(call)
                } else {
                    EventKind::ToolFinished(call)
                });
            }
            "notice" => {
                let title: String = update["title"]
                    .as_str()
                    .map_or("", str::trim)
                    .chars()
                    .take(1_024)
                    .collect();
                if title.is_empty() {
                    return;
                }
                let description: String = update["description"]
                    .as_str()
                    .map_or("", str::trim)
                    .chars()
                    .take(4_096)
                    .collect();
                let warning = matches!(
                    update["severity"].as_str().map(str::trim),
                    Some("warning" | "error")
                );
                out.push(EventKind::Notice {
                    level: if warning {
                        NoticeLevel::Warning
                    } else {
                        NoticeLevel::Info
                    },
                    message: if description.is_empty() {
                        title
                    } else {
                        format!("{title}\n\n{description}")
                    },
                });
            }
            _ => {}
        }
    }

    /// Closes what the turn left open. `usage` is the prompt response's token count.
    pub(crate) fn end_turn(&mut self, status: ToolStatus, usage: &Value, out: &mut Vec<EventKind>) {
        let completed = status == ToolStatus::Completed;
        self.close(TextKind::Reasoning, out);
        let open = self.assistant.take();
        if completed {
            // The reply still open, or the last one closed with no tool call after it.
            if let Some(segment) = open.as_ref().or(self.closed.as_ref()) {
                out.push(segment.complete(TextKind::Assistant, Some("final_answer")));
            }
        } else if let Some(segment) = &open {
            out.push(segment.complete(TextKind::Assistant, None));
        }
        self.closed = None;
        for id in std::mem::take(&mut self.order) {
            if let Some(tracked) = self.tools.get_mut(&id)
                && !tracked.finished
            {
                tracked.finished = true;
                let call = ToolCall {
                    status,
                    tool: tracked.state.tool(&id),
                    item_id: id,
                };
                out.push(EventKind::ToolFinished(call));
            }
        }
        self.tools.clear();
        // Gemini counts cached input apart from the rest of the input.
        if let Some(input) = usage["inputTokens"].as_u64() {
            let cached = usage["cachedReadTokens"].as_u64();
            let input = input.saturating_add(cached.unwrap_or(0));
            let output = usage["outputTokens"].as_u64();
            let mut total = self.usage.clone().unwrap_or_default();
            total.input_tokens = Some(input);
            total.cached_input_tokens = cached.map(|cached| cached.min(input));
            total.output_tokens = output;
            total.reasoning_output_tokens = usage["thoughtTokens"]
                .as_u64()
                .map(|thought| output.map_or(thought, |output| thought.min(output)));
            out.push(EventKind::Usage(total));
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_tool_call_does_not_split_text_inside_code() {
        assert!(ends_inside_code("see ```rust\n```rust\nfn"));
        assert!(ends_inside_code("an `open span"));
        assert!(!ends_inside_code("```\ncode\n```\nand `closed`"));
    }

    #[test]
    fn a_read_served_by_the_client_completes_its_call() {
        let mut transcript = Transcript::default();
        let mut out = Vec::new();
        let call = json!({
            "sessionUpdate": "tool_call", "toolCallId": "read-1", "kind": "read",
            "title": "Running client_view_file", "status": "pending",
            "rawInput": {"absolute_path": "/work/a.txt"},
        });
        transcript.update("s", &call, &mut out);
        transcript.served_read("/work/a.txt", &mut out);
        let failed = json!({
            "sessionUpdate": "tool_call_update", "toolCallId": "read-1", "status": "failed",
        });
        transcript.update("s", &failed, &mut out);
        let finished: Vec<_> = out
            .iter()
            .filter_map(|event| match event {
                EventKind::ToolFinished(call) => Some(call.status),
                _ => None,
            })
            .collect();
        assert!(
            finished
                .iter()
                .all(|status| *status == ToolStatus::Completed)
        );
        assert!(!finished.is_empty());
    }
}
