//! What a message carries beside its text, and the text it goes out with.

use std::borrow::Cow;
use std::sync::Arc;

use serde::Deserialize;
use serde_json::{Value, json};

use super::links;
use crate::contracts::ComposerContextRecord;
use crate::preview::NOTE_DETAILS;
use crate::{Id, ServerSnapshot};

/// UTF-16 units of the title a new chat starts with.
const TITLE_LENGTH: usize = 50;
/// Sent when the user attached something and wrote nothing.
const ONLY_FILES: &str = "[User attached one or more files without additional text. Respond using the conversation context and the attached files.]";

/// A part of a draft that is no text.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "kebab-case",
    rename_all_fields = "camelCase"
)]
pub enum DraftContext {
    /// A comment on lines of a file or a diff.
    ReviewComment {
        id: String,
        label: String,
        section_id: String,
        section_title: String,
        file_path: String,
        start_index: u64,
        end_index: u64,
        range_label: String,
        text: String,
        diff: String,
        fence_language: String,
    },
    /// Lines of a terminal.
    Terminal {
        id: String,
        label: String,
        terminal_id: String,
        terminal_label: String,
        line_start: u64,
        line_end: u64,
        text: String,
    },
    /// A file of the project.
    Mention {
        id: String,
        label: String,
        path: String,
    },
    /// A note on a page of the chat's browser.
    PreviewAnnotation {
        id: String,
        label: String,
        page_url: String,
        page_title: Option<String>,
        comment: String,
        target_summary: String,
        /// See [`crate::preview::note_details`].
        details: serde_json::Map<String, Value>,
    },
    /// The answer that the message replies to.
    Response {
        id: String,
        label: String,
        item_id: String,
        /// The answer's place and text, as the protocol names them.
        citation: Value,
        subagents: Option<Value>,
    },
}

impl DraftContext {
    fn kind(&self) -> &'static str {
        match self {
            Self::ReviewComment { .. } => "review-comment",
            Self::Terminal { .. } => "terminal",
            Self::Mention { .. } => "mention",
            Self::PreviewAnnotation { .. } => "preview-annotation",
            Self::Response { .. } => "response",
        }
    }

    fn named(&self) -> (&str, &str) {
        match self {
            Self::ReviewComment { id, label, .. }
            | Self::Terminal { id, label, .. }
            | Self::Mention { id, label, .. }
            | Self::PreviewAnnotation { id, label, .. }
            | Self::Response { id, label, .. } => (id, label),
        }
    }

    fn record(&self) -> Value {
        let (id, label) = self.named();
        let mut record = match self {
            Self::ReviewComment {
                section_id,
                section_title,
                file_path,
                start_index,
                end_index,
                range_label,
                text,
                diff,
                fence_language,
                ..
            } => json!({
                "sectionId": section_id,
                "sectionTitle": section_title,
                "filePath": file_path,
                "startIndex": start_index,
                "endIndex": end_index,
                "rangeLabel": range_label,
                "text": text,
                "diff": diff,
                "fenceLanguage": fence_language,
            }),
            Self::Terminal {
                terminal_id,
                terminal_label,
                line_start,
                line_end,
                text,
                ..
            } => json!({
                "terminalId": terminal_id,
                "terminalLabel": terminal_label,
                "lineStart": line_start,
                "lineEnd": line_end,
                "text": text,
            }),
            Self::Mention { path, .. } => json!({ "path": path }),
            Self::PreviewAnnotation {
                page_url,
                page_title,
                comment,
                target_summary,
                details,
                ..
            } => {
                let mut record = Value::Object(details.clone());
                record["annotationId"] = json!(id);
                record["pageUrl"] = json!(page_url);
                record["pageTitle"] = json!(page_title);
                record["comment"] = json!(comment);
                record["targetSummary"] = json!(target_summary);
                record
            }
            Self::Response {
                item_id,
                citation,
                subagents,
                ..
            } => {
                let mut record = json!({ "itemId": item_id, "citation": citation });
                if let Some(subagents) = subagents {
                    record["subagents"] = subagents.clone();
                }
                record
            }
        };
        record["version"] = json!(1);
        record["contextId"] = json!(id);
        record["label"] = json!(links::context_label(label, self.kind()));
        record["kind"] = json!(self.kind());
        record
    }
}

/// A thread the text can link to: its machine, id and title.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkedThread {
    pub environment: String,
    pub thread: Id,
    pub title: String,
}

/// The id of a thread's record in a message.
fn thread_record(thread: &str) -> String {
    format!("thread_{thread}")
}

/// What takes the place of `@name` when the user picks a chat.
#[must_use]
pub fn thread_link(thread: &str, title: &str) -> String {
    links::context_link("thread", &thread_record(thread), title)
}

fn linked_ids(text: &str) -> Vec<Id> {
    let mut ids: Vec<Id> = Vec::new();
    for id in links::linked(text, "thread") {
        if let Some(thread) = id.strip_prefix("thread_")
            && !ids.iter().any(|known| **known == *thread)
        {
            ids.push(thread.into());
        }
    }
    ids
}

/// The chats that a text links to, on whichever machine they are.
#[must_use]
pub fn linked_threads(servers: &[Arc<ServerSnapshot>], text: &str) -> Vec<LinkedThread> {
    linked_ids(text)
        .into_iter()
        .filter_map(|thread| {
            servers.iter().find_map(|server| {
                let shell = server.chats.threads.get(&thread)?;
                let environment = &server.config.as_ref()?.environment.environment_id;
                Some(LinkedThread {
                    environment: environment.as_str().to_owned(),
                    thread: thread.clone(),
                    title: shell.title.clone(),
                })
            })
        })
        .collect()
}

/// The text and the records of a message as they are sent.
#[must_use]
pub fn message_text(
    text: &str,
    contexts: &[DraftContext],
    linked: &[LinkedThread],
    has_attachments: bool,
) -> (String, Option<Value>) {
    let text = text.trim();
    let link = |context: &DraftContext| {
        let (id, label) = context.named();
        links::context_link(context.kind(), id, label)
    };
    let is_reply = |context: &&DraftContext| matches!(context, DraftContext::Response { .. });
    // The answer that is replied to stands before what is said to it.
    let replied: Vec<String> = contexts.iter().filter(is_reply).map(link).collect();
    let text = &*if replied.is_empty() {
        Cow::Borrowed(text)
    } else {
        Cow::Owned(format!("{} {text}", replied.join(" ")).trim().to_owned())
    };
    let others = contexts.iter().filter(|context| !is_reply(context));
    let chips: Vec<String> = others.map(link).collect();
    let chips = chips.join(" ");
    let sent = match (text.is_empty(), chips.is_empty()) {
        (true, true) if has_attachments => ONLY_FILES.to_owned(),
        (_, true) => text.to_owned(),
        (true, false) => chips,
        (false, false) => format!("{text}\n\n{chips}"),
    };
    let records: Vec<Value> = contexts
        .iter()
        .map(DraftContext::record)
        .chain(linked.iter().map(|linked| {
            let title = links::context_label(&linked.title, "thread");
            json!({
                "version": 1,
                "kind": "thread",
                "contextId": thread_record(&linked.thread),
                "label": title,
                "environmentId": linked.environment,
                "threadId": &*linked.thread,
                "title": title,
            })
        }))
        .collect();
    let context = (!records.is_empty()).then(|| json!({ "version": 1, "records": records }));
    (sent, context)
}

/// A sent message as the draft it was: its text without the links to what stands beside it, and
/// those parts as a draft keeps them.
#[must_use]
pub fn draft_of(text: &str, records: &[ComposerContextRecord]) -> (String, Vec<Value>) {
    let mut text = text.to_owned();
    let mut parts = Vec::new();
    for record in records {
        let Ok(mut value) = serde_json::to_value(record) else {
            continue;
        };
        let field = |name: &str| value[name].as_str().unwrap_or_default().to_owned();
        let (kind, id, label) = (field("kind"), field("contextId"), field("label"));
        let is_part = matches!(
            &*kind,
            "review-comment" | "terminal" | "mention" | "preview-annotation" | "response"
        );
        // Files come back by themselves, and a chat stays a link in the text.
        if !is_part && !matches!(&*kind, "image" | "file") {
            continue;
        }
        text = text.replace(&links::context_link(&kind, &id, &label), "");
        if is_part {
            value["id"] = json!(id);
            if kind == "review-comment" && value["fenceLanguage"].is_null() {
                value["fenceLanguage"] = json!("diff");
            }
            if kind == "preview-annotation" {
                let details = NOTE_DETAILS
                    .iter()
                    .filter_map(|name| Some(((*name).to_owned(), value.get(name)?.clone())));
                value["details"] = Value::Object(details.collect());
            }
            parts.push(value);
        }
    }
    let text = text.trim();
    let text = if text == ONLY_FILES { "" } else { text };
    (text.to_owned(), parts)
}

/// The title a new chat has until the server makes a better one.
#[must_use]
pub fn title_seed(text: &str, contexts: &[DraftContext], first_file: Option<&str>) -> String {
    let plain = links::without_context_links(text, None);
    let words: Vec<&str> = plain.split_whitespace().collect();
    let title = words.join(" ");
    if !title.is_empty() {
        let mut units = 0;
        let cut: String = title
            .chars()
            .take_while(|character| {
                units += character.len_utf16();
                units <= TITLE_LENGTH
            })
            .collect();
        return if cut.len() < title.len() {
            format!("{}...", cut.trim_end())
        } else {
            cut
        };
    }
    if let Some(file) = first_file {
        return format!("File: {file}");
    }
    contexts.first().map_or_else(
        || "New chat".to_owned(),
        |context| context.named().1.to_owned(),
    )
}

#[cfg(test)]
mod tests {
    use vanish_contracts::OrchestrationMessageContext;

    use super::*;
    use crate::preview::{note_details, wire::Note};

    #[test]
    fn a_message_carries_its_contexts_and_linked_chats_as_the_server_reads_them() {
        let link = thread_link("t-9", "Old [chat]");
        let text = format!("Look at {link} and {link}");
        assert_eq!(linked_ids(&text), [Id::from("t-9")]);
        let linked = LinkedThread {
            environment: "e".to_owned(),
            thread: "t-9".into(),
            title: "Old [chat]".to_owned(),
        };
        let excerpt = json!({
            "kind": "terminal", "id": "c1", "label": "Build lines 3 to 4", "terminalId": "t",
            "terminalLabel": "Build", "lineStart": 3, "lineEnd": 4, "text": "error: x",
        });
        let note = json!({
            "kind": "preview-annotation", "id": "c2", "label": "Too wide", "pageUrl": "http://h/",
            "pageTitle": null, "comment": "Too wide", "targetSummary": "1 marked region",
            "details": note_details(&Note {
                page_url: "http://h/".to_owned(), page_title: None, elements: vec![],
                element_ids: vec![], regions: 1, strokes: 0, style_changes: vec![], picture: None,
            }),
        });
        let reply = json!({
            "kind": "response", "id": "r1", "label": "It works", "itemId": "i-1",
            "citation": {
                "version": 1, "environmentId": "e", "threadId": "t-1", "messageId": "m-1",
                "text": "It works", "start": 0, "end": 8, "prefix": "", "suffix": "",
            },
        });
        let contexts = [excerpt, note, reply].map(|part| serde_json::from_value(part).unwrap());
        let (sent, context) = message_text(&text, &contexts, &[linked], false);
        assert!(sent.starts_with("[It works](vanish-context://v1/response/r1) Look at"));
        assert!(sent.ends_with(
            "\n\n[Build lines 3 to 4](vanish-context://v1/terminal/c1) [Too wide](vanish-context://v1/preview-annotation/c2)"
        ));
        let context: OrchestrationMessageContext =
            serde_json::from_value(context.unwrap()).unwrap();
        assert_eq!(context.records.len(), 4);

        let (back, parts) = draft_of(&sent, &context.records);
        assert_eq!(back, text);
        let parts: Vec<DraftContext> = parts
            .into_iter()
            .map(|part| serde_json::from_value(part).unwrap())
            .collect();
        assert_eq!(parts, contexts);
    }

    #[test]
    fn a_message_without_text_still_says_something() {
        assert_eq!(message_text(" ", &[], &[], true).0, ONLY_FILES);
        assert_eq!(message_text(" ", &[], &[], false), (String::new(), None));
        assert_eq!(title_seed("", &[], Some("a.png")), "File: a.png");
        assert_eq!(title_seed(&"word ".repeat(20), &[], None).len(), 52);
    }
}
