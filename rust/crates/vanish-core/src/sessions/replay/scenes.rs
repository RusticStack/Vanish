//! What the replay agent plays. A scene is a file of JSON lines: `prompt` starts a turn, `update`
//! is a `session/update`, `ask` a request to the user, and `end` or `fail` the answer to the prompt.
//! Updates after the answer are work that outlives the turn. `wait` is the pause before a line in
//! milliseconds.

use std::collections::VecDeque;
use std::time::Duration;

use serde_json::{Value, json};

/// Between the parts of a streamed text.
const CHUNK_PAUSE: Duration = Duration::from_millis(30);
const LINE_PAUSE: Duration = Duration::from_millis(250);
const WORDS_PER_CHUNK: usize = 3;
/// How many steps [`long_stream`] has.
const STREAM_STEPS: usize = 300;

/// A recorded chat, offered as a model.
#[derive(Debug, Clone, Copy)]
pub struct Scene {
    pub id: &'static str,
    pub name: &'static str,
    lines: Lines,
}

#[derive(Debug, Clone, Copy)]
enum Lines {
    Recorded(&'static str),
    Generated(fn() -> Turn),
}

const fn recorded(id: &'static str, name: &'static str, lines: &'static str) -> Scene {
    Scene {
        id,
        name,
        lines: Lines::Recorded(lines),
    }
}

/// The first one is what a new session plays.
pub const SCENES: &[Scene] = &[
    recorded(
        "showcase",
        "Showcase",
        include_str!("scenes/showcase.ndjson"),
    ),
    recorded(
        "todo-list",
        "Plan and reads",
        include_str!("scenes/todo_list.ndjson"),
    ),
    recorded(
        "approval",
        "Write approval",
        include_str!("scenes/approval.ndjson"),
    ),
    recorded(
        "question",
        "Question",
        include_str!("scenes/question.ndjson"),
    ),
    recorded(
        "multi-turn",
        "Multi turn",
        include_str!("scenes/multi_turn.ndjson"),
    ),
    recorded(
        "command-output",
        "Command output",
        include_str!("scenes/command_output.ndjson"),
    ),
    recorded(
        "background",
        "Background command",
        include_str!("scenes/background.ndjson"),
    ),
    recorded("failure", "Failure", include_str!("scenes/failure.ndjson")),
    recorded(
        "reply",
        "Repeats the message",
        include_str!("scenes/reply.ndjson"),
    ),
    recorded(
        "bench-heavy",
        "Heavy turn",
        include_str!("scenes/bench_heavy.ndjson"),
    ),
    Scene {
        id: "bench-stream",
        name: "Long stream",
        lines: Lines::Generated(long_stream),
    },
];

#[derive(Debug, Clone, PartialEq)]
pub(super) enum Line {
    Update(Value),
    /// Method and parameters.
    Ask(String, Value),
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct Step {
    pub pause: Duration,
    pub line: Line,
}

#[derive(Debug, Clone, PartialEq)]
pub(super) enum End {
    Stopped(String),
    Failed(String),
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct Turn {
    pub steps: VecDeque<Step>,
    pub end: End,
    /// Played once the prompt is answered.
    pub after: VecDeque<Step>,
}

impl Turn {
    fn new() -> Self {
        Self {
            steps: VecDeque::new(),
            end: End::Stopped("end_turn".into()),
            after: VecDeque::new(),
        }
    }
}

impl Scene {
    pub(super) fn turns(&self) -> Vec<Turn> {
        match self.lines {
            Lines::Recorded(text) => parse(text),
            Lines::Generated(turn) => vec![turn()],
        }
    }
}

fn parse(text: &str) -> Vec<Turn> {
    let mut turns = Vec::new();
    let mut ended = false;
    // The scenes are part of this crate; a test reads each of them.
    for mut line in text
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
    {
        if line["prompt"] == true {
            turns.push(Turn::new());
            ended = false;
            continue;
        }
        let Some(turn) = turns.last_mut() else {
            continue;
        };
        if let Some(reason) = line["end"].as_str() {
            turn.end = End::Stopped(reason.to_owned());
            ended = true;
        } else if let Some(message) = line["fail"].as_str() {
            turn.end = End::Failed(message.to_owned());
            ended = true;
        } else {
            let played = if let Some(method) = line["ask"].as_str().map(str::to_owned) {
                Line::Ask(method, line["params"].take())
            } else {
                Line::Update(line["update"].take())
            };
            let step = Step {
                pause: line["wait"]
                    .as_u64()
                    .map_or_else(|| pause_before(&played), Duration::from_millis),
                line: played,
            };
            let steps = if ended {
                &mut turn.after
            } else {
                &mut turn.steps
            };
            steps.push_back(step);
        }
    }
    turns
}

fn pause_before(line: &Line) -> Duration {
    match line {
        Line::Update(update) if streamed(update).is_some() => CHUNK_PAUSE,
        _ => LINE_PAUSE,
    }
}

/// The text of an update that arrives in parts.
fn streamed(update: &Value) -> Option<&str> {
    let kind = update["sessionUpdate"].as_str()?;
    matches!(kind, "agent_message_chunk" | "agent_thought_chunk")
        .then(|| update["content"]["text"].as_str())
        .flatten()
}

/// Splits a streamed text after a few words: what to send now, and the rest as a step of its own.
pub(super) fn first_chunk(mut update: Value) -> (Value, Option<Step>) {
    let Some(text) = streamed(&update) else {
        return (update, None);
    };
    let mut words = 0;
    let mut in_word = false;
    let cut = text.char_indices().find_map(|(at, c)| {
        if c.is_whitespace() {
            in_word = false;
        } else if !in_word {
            in_word = true;
            words += 1;
        }
        (words > WORDS_PER_CHUNK).then_some(at)
    });
    let Some(cut) = cut else {
        return (update, None);
    };
    let (now, later) = (text[..cut].to_owned(), text[cut..].to_owned());
    let mut rest = update.clone();
    rest["content"]["text"] = later.into();
    update["content"]["text"] = now.into();
    let rest = Step {
        pause: CHUNK_PAUSE,
        line: Line::Update(rest),
    };
    (update, Some(rest))
}

/// A turn that streams for minutes, for measuring the clients.
fn long_stream() -> Turn {
    const PAUSE: Duration = Duration::from_millis(1_500);
    let mut turn = Turn::new();
    let mut add = |pause, update| {
        turn.steps.push_back(Step {
            pause,
            line: Line::Update(update),
        });
    };
    let text = |text: String| {
        json!({
            "sessionUpdate": "agent_message_chunk",
            "content": {"type": "text", "text": text},
        })
    };
    let filler = "Nothing here is hurried, so the thread keeps streaming text and tool rows the \
                  way a long agent turn does. ";
    for step in 0..STREAM_STEPS {
        let command = format!("cargo test step{step}");
        add(
            CHUNK_PAUSE,
            text(format!(
                "Step {}: the next part of the change reads the module, compares it with the \
                 previous step and writes down what moved. {filler}{filler}\n\n",
                step + 1
            )),
        );
        add(
            PAUSE,
            json!({
                "sessionUpdate": "tool_call",
                "toolCallId": format!("step-{step}"),
                "kind": "execute",
                "title": command,
                "status": "in_progress",
                "rawInput": {"command": command},
            }),
        );
        add(
            PAUSE,
            json!({
                "sessionUpdate": "tool_call_update",
                "toolCallId": format!("step-{step}"),
                "status": "completed",
                "rawOutput": "test result: ok. 3 passed; 0 failed\n",
            }),
        );
    }
    add(CHUNK_PAUSE, text("All steps are done.".into()));
    turn
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_scene_has_a_turn_of_known_updates() {
        for scene in SCENES {
            let turns = scene.turns();
            assert!(!turns.is_empty(), "{}", scene.id);
            for step in turns
                .iter()
                .flat_map(|turn| turn.steps.iter().chain(&turn.after))
            {
                match &step.line {
                    Line::Update(update) => assert!(update["sessionUpdate"].is_string()),
                    Line::Ask(method, params) => {
                        assert!(
                            ["session/request_permission", "elicitation/create"]
                                .contains(&method.as_str())
                        );
                        assert!(params.is_object());
                    }
                }
            }
        }
        // Lines that are no JSON would be left out silently.
        let lines = |text: &str| text.lines().count();
        for scene in SCENES {
            let Lines::Recorded(text) = scene.lines else {
                continue;
            };
            let turns = scene.turns();
            let ends = lines(text)
                - turns
                    .iter()
                    .map(|t| t.steps.len() + t.after.len())
                    .sum::<usize>()
                - turns.len();
            assert_eq!(ends, turns.len(), "{}", scene.id);
        }
    }

    #[test]
    fn text_streams_in_small_parts_that_add_up() {
        let whole = "One two  three four\n\nfive ";
        let mut update = json!({"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": whole}});
        let mut parts = Vec::new();
        loop {
            let (now, rest) = first_chunk(update);
            parts.push(
                now["content"]["text"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned(),
            );
            match rest.map(|step| step.line) {
                Some(Line::Update(next)) => update = next,
                _ => break,
            }
        }
        assert_eq!(parts, ["One two  three ", "four\n\nfive "]);
    }
}
