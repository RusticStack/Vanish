//! How a user message is shown (`client-runtime/userMessage`), answered
//! questions (`work-log/userInput`, `shared/questionAnswers`) and the
//! compaction command (`shared/claudeCompaction`).

use serde_json::Value;
use vanish_contracts::{
    OrchestrationV2TurnItem as TurnItem, OrchestrationV2TurnItemUserInputRequest as UserInput,
    OrchestrationV2TurnItemUserMessage as UserMessage, UserInputAttachmentAnswerPayload as Answers,
};

use crate::re::Matches as _;
use crate::row::{Author, Delivery, QuestionAnswer, QuestionCard};
use crate::text::{collapse_whitespace, wire};

const ATTACHMENT_ONLY_PROMPT: &str = "[User attached one or more files without additional text. Respond using the conversation context and the attached files.]";

re!(ULTRATHINK, r"(?i)^Ultrathink:\s*");
re!(
    SCHEDULE_PREFIX,
    r"^\[Triggered by schedule task: [^\r\n]+\]\r?\n\r?\n"
);
re!(
    SCHEDULE_ID,
    r"^scheduled-task-message:.+:[0-9]+:(?:scheduled|manual)$"
);

pub(crate) fn is_steer(item: &UserMessage) -> bool {
    use vanish_contracts::OrchestrationV2UserMessageInputIntent as Intent;
    matches!(
        item.input_intent,
        Intent::Steer | Intent::PromotedQueuedToSteer
    )
}

pub(crate) struct Presentation {
    /// Where the shown text starts in the item's text.
    pub text_start: usize,
    pub author: Author,
}

pub(crate) fn present(item: &UserMessage) -> Presentation {
    let text = item.text.as_str();
    let created_by = wire(&item.created_by);
    let automation = |text_start| Presentation {
        text_start,
        author: Author::Automation,
    };
    if item.scheduled_task_id.is_some() {
        return automation(0);
    }
    if let Some(prefix) = SCHEDULE_PREFIX.as_ref().and_then(|r| r.find(text))
        && (created_by == "agent" || SCHEDULE_ID.hits(item.message_id.as_str()))
    {
        return automation(prefix.end());
    }
    let rest = ULTRATHINK
        .as_ref()
        .and_then(|r| r.find(text))
        .map_or(text, |found| &text[found.end()..]);
    let text_start = if rest == ATTACHMENT_ONLY_PROMPT {
        text.len()
    } else {
        0
    };
    let author = if created_by == "user" {
        Author::You
    } else if wire(&item.creation_source) == "server" {
        Author::Vanish
    } else {
        Author::Agent
    };
    Presentation { text_start, author }
}

pub(crate) fn delivery(
    item: &UserMessage,
    status: &str,
    continues_steer: bool,
) -> Option<Delivery> {
    if status == "failed" {
        return Some(Delivery::Failed);
    }
    if !is_steer(item) {
        return None;
    }
    if status == "cancelled" {
        return Some(Delivery::Cancelled);
    }
    if continues_steer {
        return None;
    }
    Some(if status == "pending" {
        Delivery::Unread
    } else {
        Delivery::Delivered
    })
}

/// The `/compact` command, typed or sent while the thread was idle.
pub(crate) fn is_compaction_command(item: &UserMessage) -> bool {
    item.text.trim().to_lowercase() == "/compact" && item.attachments.is_empty()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum IdleCompaction {
    BeforeCacheExpires,
    OnReturn,
}

impl IdleCompaction {
    pub(crate) const fn running_label(self) -> &'static str {
        match self {
            Self::BeforeCacheExpires => "Compacting before the cache expires…",
            Self::OnReturn => "Compacting…",
        }
    }

    pub(crate) const fn title(self) -> &'static str {
        match self {
            Self::BeforeCacheExpires => "Auto-compacted before cache expiry",
            Self::OnReturn => "Context compacted before sending",
        }
    }
}

pub(crate) fn idle_compaction(item: &UserMessage) -> Option<IdleCompaction> {
    if !is_compaction_command(item) {
        return None;
    }
    if let Some(reason) = &item.idle_compaction {
        return Some(if wire(reason) == "onReturn" {
            IdleCompaction::OnReturn
        } else {
            IdleCompaction::BeforeCacheExpires
        });
    }
    (wire(&item.created_by) == "agent" && wire(&item.creation_source) == "server")
        .then_some(IdleCompaction::BeforeCacheExpires)
}

re!(
    RESUME_QUESTION,
    r"^This session is ([0-9]+h [0-9]+m|[0-9]+m) old and uses [0-9]{1,3}(?:,[0-9]{3})* tokens\. Compact it before continuing\?$"
);

/// The session age, when the answer asked to compact before resuming.
pub(crate) fn resume_compaction_age(answers: &Answers) -> Option<String> {
    answers.answers.iter().find_map(|(id, answer)| {
        let question = answers
            .question_text_by_id
            .as_ref()
            .and_then(|texts| texts.get(id))
            .unwrap_or(id);
        let age = RESUME_QUESTION.as_ref()?.captures(question)?.get(1)?;
        let compact = |value: &Value| value.as_str() == Some("Compact and continue");
        let chosen = match answer {
            Value::Array(values) => values.iter().any(compact),
            value => compact(value),
        };
        chosen.then(|| age.as_str().to_owned())
    })
}

/// The answered questions' texts, for the line that names them.
pub(crate) fn question_preview(answers: &Answers) -> String {
    let texts = answers.question_text_by_id.iter().flatten();
    let mut preview = String::new();
    for (_, text) in texts {
        let text = collapse_whitespace(text);
        if text.is_empty() {
            continue;
        }
        if !preview.is_empty() {
            preview.push_str(" · ");
        }
        preview.push_str(&text);
    }
    preview
}

re!(
    PROVIDER_MARKER,
    r"\[([A-Z][^\[\]:;\n]*): ((?:&lt;|[^\[\];\n])*); ref=([^\[\]\s]+)\]"
);
re!(
    ESCAPED_TAG,
    r"(?i)&lt;(/?(?:vanish_context|context)(?-u:\b))"
);

/// Removes the context envelope a chip in an answer was sent with, leaving
/// `[label: preview]`.
fn provider_text_for_display(text: &str) -> String {
    const CLOSE: &str = "</vanish_context>";
    const PREFIX: &str = "\n\n<vanish_context version=\"1\">\n<context kind=\"";
    let Some(marker) = PROVIDER_MARKER.as_ref() else {
        return text.to_owned();
    };
    let mut result = String::new();
    let mut cursor = 0;
    for found in marker.captures_iter(text) {
        let (Some(whole), Some(label), Some(preview), Some(id)) =
            (found.get(0), found.get(1), found.get(2), found.get(3))
        else {
            continue;
        };
        if whole.start() < cursor {
            continue;
        }
        let plain = ESCAPED_TAG.as_ref().map_or_else(
            || preview.as_str().to_owned(),
            |r| r.replace_all(preview.as_str(), "$1").into_owned(),
        );
        if plain.contains("&lt;") {
            continue;
        }
        let after = &text[whole.end()..];
        let Some(entry) = after.strip_prefix(PREFIX) else {
            continue;
        };
        let Some(kind_end) = entry.find('"') else {
            continue;
        };
        let escaped = id
            .as_str()
            .replace('&', "&amp;")
            .replace('"', "&quot;")
            .replace('<', "&lt;")
            .replace('>', "&gt;");
        if !entry[kind_end + 1..].starts_with(&format!(" id=\"{escaped}\"")) {
            continue;
        }
        let Some(close) = entry[kind_end..].find(CLOSE) else {
            continue;
        };
        result.push_str(&text[cursor..whole.start()]);
        let shown = ESCAPED_TAG.as_ref().map_or_else(
            || preview.as_str().to_owned(),
            |r| r.replace_all(preview.as_str(), "<$1").into_owned(),
        );
        result.push_str(&format!("[{}: {shown}]", label.as_str()));
        cursor = whole.end() + PREFIX.len() + kind_end + close + CLOSE.len();
    }
    result.push_str(&text[cursor..]);
    result
}

fn answer_text(value: &Value, options: &[(String, Option<String>)]) -> String {
    match value {
        Value::String(text) => options
            .iter()
            .find(|(_, value)| value.as_deref() == Some(text))
            .map_or_else(
                || provider_text_for_display(text),
                |(label, _)| label.clone(),
            ),
        Value::Array(values) => values
            .iter()
            .map(|value| answer_text(value, options))
            .filter(|text| !text.is_empty())
            .collect::<Vec<_>>()
            .join(", "),
        Value::Object(record) => record
            .get("answers")
            .map(|nested| answer_text(nested, options))
            .unwrap_or_default(),
        _ => String::new(),
    }
}

re!(
    PATH_SUFFIX,
    r#"^("(?:[^"\\]|\\.)*")(?: \(text extracted to: "(?:[^"\\]|\\.)*"\))?$"#
);

fn field<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or_default()
}

/// Whether the text is the list of stored paths the server appended for these
/// attachments.
fn is_path_block(text: &str, attachments: &[Value]) -> bool {
    text.split('\n').count() == attachments.len()
        && text.split('\n').zip(attachments).all(|(line, attachment)| {
            let name = Value::from(field(attachment, "name")).to_string();
            let prefix = format!("Attached {} {name}: ", field(attachment, "type"));
            let id = field(attachment, "id");
            line.strip_prefix(&prefix)
                .and_then(|rest| PATH_SUFFIX.as_ref()?.captures(rest)?.get(1))
                .and_then(|quoted| serde_json::from_str::<String>(quoted.as_str()).ok())
                .and_then(|path| path.rsplit(['\\', '/']).next().map(str::to_owned))
                .is_some_and(|file| {
                    file == id
                        || file
                            .strip_prefix(id)
                            .is_some_and(|rest| rest.starts_with('.'))
                })
        })
}

fn strip_path_lines(value: &Value, attachments: &[Value]) -> Value {
    if attachments.is_empty() {
        return value.clone();
    }
    match value {
        Value::String(text) => {
            if is_path_block(text, attachments) {
                return Value::from("");
            }
            let lines: Vec<&str> = text.split('\n').collect();
            match lines.len().checked_sub(attachments.len()) {
                Some(start)
                    if start >= 2
                        && lines[start - 1].is_empty()
                        && is_path_block(&lines[start..].join("\n"), attachments) =>
                {
                    Value::from(lines[..start - 1].join("\n"))
                }
                _ => value.clone(),
            }
        }
        Value::Array(values) => match values.split_last() {
            Some((Value::String(last), rest)) if is_path_block(last, attachments) => {
                if rest.is_empty() {
                    Value::from("")
                } else {
                    Value::Array(rest.to_vec())
                }
            }
            _ => value.clone(),
        },
        _ => value.clone(),
    }
}

/// The card of an answered question.
pub(crate) fn question_card(item: &UserInput) -> Option<QuestionCard> {
    let answers = item.question_answer.as_ref()?;
    let mut ids: Vec<&str> = Vec::new();
    let keys = answers
        .question_text_by_id
        .iter()
        .flatten()
        .map(|(id, _)| id)
        .chain(answers.answers.keys())
        .chain(answers.attachments_by_question_id.keys());
    for id in keys {
        if !ids.contains(&id.as_str()) {
            ids.push(id);
        }
    }
    let answers = ids
        .into_iter()
        .map(|id| {
            let question = item.questions.iter().find(|question| question.id == id);
            let attachments: Vec<Value> = answers
                .attachments_by_question_id
                .get(id)
                .into_iter()
                .flatten()
                .filter_map(|attachment| serde_json::to_value(attachment).ok())
                .collect();
            let value = answers
                .answers
                .get(id)
                .map(|value| strip_path_lines(value, &attachments));
            let options: Vec<(String, Option<String>)> = question
                .map(|question| {
                    question
                        .options
                        .iter()
                        .map(|option| (option.label.clone(), option.value.clone()))
                        .collect()
                })
                .unwrap_or_default();
            let none_selected = question.is_some_and(|question| {
                question.multi_select == Some(true)
                    && question.required != Some(true)
                    && matches!(&value, Some(Value::Array(values)) if values.is_empty())
            });
            let answer = if none_selected {
                "None selected".to_owned()
            } else {
                value
                    .as_ref()
                    .map(|value| answer_text(value, &options))
                    .unwrap_or_default()
            };
            let text = answers
                .question_text_by_id
                .as_ref()
                .and_then(|texts| texts.get(id))
                .filter(|text| !text.is_empty())
                .or(question.map(|question| &question.question));
            QuestionAnswer {
                id: id.into(),
                question: text.map(String::as_str).unwrap_or_default().into(),
                answer: answer.into(),
                attachments,
            }
        })
        .collect();
    Some(QuestionCard { answers })
}

/// The answered question of an item, if it is one.
pub(crate) fn question_answer(item: &TurnItem) -> Option<&Answers> {
    match item {
        TurnItem::UserInputRequest(item) => item.question_answer.as_ref(),
        _ => None,
    }
}
