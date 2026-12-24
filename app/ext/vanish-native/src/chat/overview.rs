//! What the screen knows of a chat besides its rows: its turns, and what find found.

use nsh_core::prelude::*;
use vanish_client::ChatKey;
use vanish_client::contracts::{
    OrchestrationV2SearchThreadInput, OrchestrationV2TurnItem as Item, methods,
};
use vanish_timeline::{Role, RowKind, Timeline};

use super::rows::{entry_id, shared};
use crate::live;

/// One message of the user, for the strip at the edge of the chat.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ChatMark {
    pub key: SharedString,
    pub text: SharedString,
    /// How the last answer to it starts.
    pub answer: Option<SharedString>,
}

/// A match of find.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub struct ChatHit {
    pub total: f64,
    /// Its place among all matches, from 0.
    pub index: f64,
    pub item: Option<SharedString>,
    /// Its place among the matches of the item, from 0.
    pub occurrence: f64,
}

/// The first line of a text without its Markdown signs, for a preview.
fn preview(text: &str) -> SharedString {
    const LONGEST: usize = 300;
    let mut out = String::new();
    for word in text.split_whitespace().take(LONGEST) {
        let word = word.trim_matches(|sign| matches!(sign, '#' | '*' | '`' | '>' | '|' | '_'));
        if word.is_empty() || word.chars().all(|sign| sign == '-' || sign == ':') {
            continue;
        }
        if out.chars().count() + word.chars().count() > LONGEST {
            break;
        }
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(word);
    }
    shared(out)
}

pub fn marks(timeline: &Timeline) -> Vec<ChatMark> {
    let mut marks: Vec<ChatMark> = Vec::new();
    for row in timeline.rows() {
        let RowKind::Message(message) = &row.kind else {
            continue;
        };
        if message.role == Role::User {
            marks.push(ChatMark {
                key: shared(&row.key),
                text: preview(message.text()),
                answer: None,
            });
        } else if let (Some(mark), false) = (marks.last_mut(), message.text().is_empty()) {
            mark.answer = Some(preview(message.text()));
        }
    }
    marks
}

/// The newest message of the agent after which it went on: the answer that closes a turn is never
/// that.
pub fn last_said(timeline: &Timeline) -> Option<SharedString> {
    let mut went_on = false;
    for row in timeline.rows().iter().rev() {
        let message = match &row.kind {
            RowKind::Message(message) => message,
            RowKind::Work(_)
            | RowKind::WorkLive(_)
            | RowKind::WorkToggle(_)
            | RowKind::ProposedPlan(_) => {
                went_on = true;
                continue;
            }
            _ => continue,
        };
        if message.role == Role::User {
            return None;
        }
        if went_on && !message.streaming {
            return Some(shared(entry_id(&message.source)));
        }
        went_on = true;
    }
    None
}

/// The first message at or below a row.
pub fn message_from(timeline: &Timeline, row: &str) -> Option<String> {
    let mut rows = timeline.rows().iter().skip_while(|one| *one.key != *row);
    rows.find_map(|row| match &row.kind {
        RowKind::Message(message) => Some(entry_id(&message.source).to_owned()),
        _ => None,
    })
}

/// Asks the server, which searches the whole chat, also what is not loaded here.
pub async fn search(
    chat: ChatKey,
    query: &str,
    from: Option<&(String, u64)>,
    step: i64,
) -> Result<ChatHit, String> {
    let start = from
        .map(|(item, occurrence)| serde_json::json!({ "entryId": item, "occurrence": occurrence }));
    let mut input = serde_json::json!({ "threadId": &*chat.thread, "query": query, "theme": "dark", "offset": step });
    if let (Some(start), Some(fields)) = (start, input.as_object_mut()) {
        fields.insert("start".to_owned(), start);
    }
    let input: OrchestrationV2SearchThreadInput =
        serde_json::from_value(input).map_err(|error| error.to_string())?;
    let found =
        live::command(|client| client.call::<methods::SearchThread>(chat.server.clone(), &input))
            .await?;
    #[allow(clippy::cast_precision_loss)]
    let number = |value: u64| value as f64;
    Ok(ChatHit {
        total: number(found.total_matches),
        index: number(found.active_index),
        occurrence: found
            .r#match
            .as_ref()
            .map_or(0.0, |hit| number(hit.occurrence)),
        item: found.r#match.map(|hit| shared(hit.entry_id)),
    })
}

/// The same for a sample, in what its messages say, shown or not.
pub fn search_messages(
    timeline: &Timeline,
    query: &str,
    from: Option<&(String, u64)>,
    step: i64,
) -> ChatHit {
    let query = query.to_lowercase();
    let mut hits: Vec<(String, u64)> = Vec::new();
    let mut start = 0;
    for source in timeline.items() {
        let text = match &source.item {
            Item::UserMessage(message) => &message.text,
            Item::AssistantMessage(message) => &message.text,
            _ => continue,
        };
        let count = text.to_lowercase().matches(&query).count() as u64;
        let id = entry_id(source);
        if let Some((_, occurrence)) = from.filter(|(item, _)| item == id) {
            start = hits.len() + usize::try_from(*occurrence).unwrap_or(0);
        }
        hits.extend((0..count).map(|occurrence| (id.to_owned(), occurrence)));
    }
    let count = i64::try_from(hits.len()).unwrap_or(i64::MAX);
    if count == 0 {
        return ChatHit::default();
    }
    // After the last match comes the first one again.
    let start = i64::try_from(start).ok().filter(|start| *start < count);
    let index = (start.unwrap_or(0) + step).rem_euclid(count);
    let (item, occurrence) = hits.swap_remove(usize::try_from(index).unwrap_or(0));
    #[allow(clippy::cast_precision_loss)]
    ChatHit {
        total: count as f64,
        index: index as f64,
        item: Some(shared(item)),
        occurrence: occurrence as f64,
    }
}
