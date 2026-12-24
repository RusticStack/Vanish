//! What the screen knows of a chat besides its rows: its turns, what goes on in the background, what find found.

use nsh_core::prelude::*;
use vanish_client::ChatKey;
use vanish_client::contracts::{OrchestrationV2SearchThreadInput, methods};
use vanish_timeline::{BackgroundKind, BackgroundTask, Role, RowKind, Timeline};

use super::rows::{millis, shared};
use crate::live;

/// One message of the user, for the strip at the edge of the chat.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ChatMark {
    pub key: SharedString,
    pub text: SharedString,
    /// How the last answer to it starts.
    pub answer: Option<SharedString>,
}

/// Work that goes on after the turn ended.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ChatWaiting {
    pub title: SharedString,
    pub detail: Option<SharedString>,
    /// Only commands and monitors.
    pub commands: bool,
    /// Epoch milliseconds, when it is one task.
    pub started_at: Option<f64>,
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

/// The newest message of the user, and the newest finished answer.
pub fn latest(timeline: &Timeline) -> (Option<SharedString>, Option<SharedString>) {
    let mut found = (None, None);
    for row in timeline.rows().iter().rev() {
        let RowKind::Message(message) = &row.kind else {
            continue;
        };
        let id = || Some(shared(message.source.source_item_id.as_str()));
        if message.role == Role::User {
            found.0 = id();
            break;
        }
        if found.1.is_none() && !message.streaming {
            found.1 = id();
        }
    }
    found
}

fn word(kind: BackgroundKind) -> &'static str {
    match kind {
        BackgroundKind::Subagent => "subagent",
        BackgroundKind::Command => "command",
        BackgroundKind::Monitor => "monitor",
        BackgroundKind::BackgroundTask => "background task",
    }
}

/// "2 subagents, 1 command and 1 monitor".
fn counted(tasks: &[BackgroundTask]) -> String {
    use BackgroundKind::{BackgroundTask, Command, Monitor, Subagent};
    let parts: Vec<String> = [Subagent, Command, Monitor, BackgroundTask]
        .into_iter()
        .filter_map(|kind| {
            let count = tasks.iter().filter(|task| task.kind == kind).count();
            let plural = if count == 1 { "" } else { "s" };
            (count > 0).then(|| format!("{count} {}{plural}", word(kind)))
        })
        .collect();
    match parts.split_last() {
        Some((last, [])) => last.clone(),
        Some((last, before)) => format!("{} and {last}", before.join(", ")),
        None => String::new(),
    }
}

pub fn waiting(timeline: &Timeline) -> Option<ChatWaiting> {
    let tasks = timeline.background_work();
    let held = tasks.iter().any(|task| task.awaited);
    let commands = tasks
        .iter()
        .all(|task| matches!(task.kind, BackgroundKind::Command | BackgroundKind::Monitor));
    let names: Vec<&str> = tasks
        .iter()
        .filter_map(|task| task.description.as_deref())
        .collect();
    let (title, detail, started_at) = match tasks.as_slice() {
        [] => return None,
        [task] => {
            let doing = if held { "Waiting" } else { "Running" };
            let title = match &task.description {
                Some(name) => format!("{doing} · {name}"),
                None if held => format!("Waiting on a {}", word(task.kind)),
                None => format!("Running a {}", word(task.kind)),
            };
            let item = timeline.item(task.native_item_id.as_deref().unwrap_or(&task.task_id));
            let started = item.and_then(|source| serde_json::to_value(&source.item).ok());
            let started = started
                .as_ref()
                .and_then(|item| item.get("startedAt")?.as_str());
            (title, None, millis(started))
        }
        tasks => {
            let doing = if held { "Waiting on" } else { "Running" };
            let detail = (!names.is_empty()).then(|| shared(names.join(", ")));
            (format!("{doing} {}", counted(tasks)), detail, None)
        }
    };
    Some(ChatWaiting {
        title: shared(title),
        detail,
        commands,
        started_at,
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

/// The same for a sample, in what its messages say.
pub fn search_rows(
    timeline: &Timeline,
    query: &str,
    from: Option<&(String, u64)>,
    step: i64,
) -> ChatHit {
    let query = query.to_lowercase();
    let mut hits: Vec<(String, u64)> = Vec::new();
    for row in timeline.rows() {
        if let RowKind::Message(message) = &row.kind {
            let count = message.text().to_lowercase().matches(&query).count() as u64;
            let id = message.source.source_item_id.as_str();
            hits.extend((0..count).map(|occurrence| (id.to_owned(), occurrence)));
        }
    }
    let count = i64::try_from(hits.len()).unwrap_or(i64::MAX);
    if count == 0 {
        return ChatHit::default();
    }
    let at = from.and_then(|from| hits.iter().position(|hit| hit == from));
    let index = at.map_or(count - 1, |at| {
        (i64::try_from(at).unwrap_or(0) + step).rem_euclid(count)
    });
    let (item, occurrence) = hits.swap_remove(usize::try_from(index).unwrap_or(0));
    #[allow(clippy::cast_precision_loss)]
    ChatHit {
        total: count as f64,
        index: index as f64,
        item: Some(shared(item)),
        occurrence: occurrence as f64,
    }
}
