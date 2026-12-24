//! What a message of the user carries besides its text and files.

use nsh_core::prelude::*;
use vanish_client::contracts::{
    ComposerContextRecord as Record, ElementContextSource, OrchestrationMessageContext,
};

use super::quotes::{self, ChatQuote};
use super::rows::shared;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PropEnum)]
pub enum ChatPromptContextKind {
    Picture,
    Attachment,
    Terminal,
    Element,
    Annotation,
    Review,
    /// Lines of a file, without a word about them.
    Excerpt,
    Mention,
    Skill,
    Thread,
    Environment,
    Response,
    Other,
}

/// Something the user attached. What it says stands on a card.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ChatPromptContext {
    /// The last part of the link that names it in the text.
    pub id: SharedString,
    pub kind: ChatPromptContextKind,
    pub label: SharedString,
    pub title: SharedString,
    /// `Lines 3–9`, the address of a page.
    pub note: Option<SharedString>,
    /// Markdown of the user.
    pub text: Option<SharedString>,
    /// Output, HTML or a diff.
    pub code: Option<SharedString>,
    /// The language of `code`.
    pub language: Option<SharedString>,
    /// A path, a chat, a message or an attachment, by its kind.
    pub target: Option<SharedString>,
    /// The server of a chat, when it is another one.
    pub server: Option<SharedString>,
    /// The answer a message replies to.
    pub quote: Option<ChatQuote>,
    /// The text has no link to it, so it has to be shown beside it.
    pub loose: bool,
}

pub fn contexts(
    context: Option<&OrchestrationMessageContext>,
    text: &str,
    server_of: &dyn Fn(&str) -> Option<SharedString>,
) -> Vec<ChatPromptContext> {
    let records = context.map_or(&[][..], |context| &context.records);
    let shots: Vec<_> = records.iter().filter_map(screenshot).collect();
    let picture = |id: &str| {
        records.iter().find_map(|record| match record {
            Record::Image(image) if record.context_id() == id => Some(shared(&image.attachment_id)),
            _ => None,
        })
    };
    // The picture of an annotation stands on its card.
    let own = records
        .iter()
        .filter(|record| !shots.contains(&record.context_id()));
    let shown = own.map(|record| {
        let shown = card(record, server_of);
        ChatPromptContext {
            loose: !text.contains(&format!("/{})", record.context_id())),
            target: match screenshot(record) {
                Some(id) => picture(id),
                None => shown.target.clone(),
            },
            ..shown
        }
    });
    shown.collect()
}

/// The record with the picture of an annotation.
fn screenshot(record: &Record) -> Option<&str> {
    match record {
        Record::PreviewAnnotation(annotation) => {
            Some(annotation.screenshot_context_id.as_ref()?.as_str())
        }
        _ => None,
    }
}

fn card(record: &Record, server_of: &dyn Fn(&str) -> Option<SharedString>) -> ChatPromptContext {
    let new = |kind, label: &str, title: &str| ChatPromptContext {
        id: shared(record.context_id()),
        kind,
        label: shared(label),
        title: shared(title),
        note: None,
        text: None,
        code: None,
        language: None,
        target: None,
        server: None,
        quote: None,
        loose: false,
    };
    let some = |text: &str| (!text.trim().is_empty()).then(|| shared(text));
    match record {
        Record::Image(image) => ChatPromptContext {
            target: some(&image.attachment_id),
            ..new(ChatPromptContextKind::Picture, &image.label, &image.name)
        },
        Record::File(file) => ChatPromptContext {
            target: some(&file.attachment_id),
            ..new(ChatPromptContextKind::Attachment, &file.label, &file.name)
        },
        Record::Terminal(terminal) => ChatPromptContext {
            note: Some(shared(if terminal.line_start == terminal.line_end {
                format!("Line {}", terminal.line_start)
            } else {
                format!("Lines {}–{}", terminal.line_start, terminal.line_end)
            })),
            code: some(&terminal.text),
            ..new(
                ChatPromptContextKind::Terminal,
                &terminal.label,
                &terminal.terminal_label,
            )
        },
        Record::Element(element) => {
            let name = element
                .selector
                .clone()
                .unwrap_or_else(|| format!("<{}>", element.tag_name));
            ChatPromptContext {
                note: some(
                    &place(element.source.as_ref()).unwrap_or_else(|| element.page_url.clone()),
                ),
                code: some(&element.html_preview),
                language: Some("html".into()),
                ..new(ChatPromptContextKind::Element, &element.label, &name)
            }
        }
        Record::PreviewAnnotation(annotation) => ChatPromptContext {
            note: some(&annotation.target_summary),
            text: some(&annotation.comment),
            code: some(&annotation.style_changes.join("\n")),
            ..new(
                ChatPromptContextKind::Annotation,
                &annotation.label,
                annotation
                    .page_title
                    .as_deref()
                    .unwrap_or(&annotation.page_url),
            )
        },
        Record::ReviewComment(comment) => ChatPromptContext {
            note: Some(shared(format!(
                "{} · {}",
                comment.section_title, comment.range_label
            ))),
            text: some(&comment.text),
            code: some(&comment.diff),
            language: Some(shared(comment.fence_language.as_deref().unwrap_or("diff"))),
            target: some(&comment.file_path),
            ..new(
                if comment.text.trim().is_empty() {
                    ChatPromptContextKind::Excerpt
                } else {
                    ChatPromptContextKind::Review
                },
                &comment.label,
                &comment.file_path,
            )
        },
        Record::Mention(mention) => ChatPromptContext {
            target: some(&mention.path),
            ..new(
                ChatPromptContextKind::Mention,
                &mention.label,
                &mention.path,
            )
        },
        Record::Skill(skill) => new(ChatPromptContextKind::Skill, &skill.label, &skill.name),
        Record::Thread(thread) => ChatPromptContext {
            target: some(thread.thread_id.as_str()),
            server: server_of(thread.environment_id.as_str()),
            ..new(ChatPromptContextKind::Thread, &thread.label, &thread.title)
        },
        Record::Environment(environment) => new(
            ChatPromptContextKind::Environment,
            &environment.label,
            &environment.label,
        ),
        Record::Response(response) => ChatPromptContext {
            quote: Some(quotes::from_record(&response.citation, server_of)),
            ..new(
                ChatPromptContextKind::Response,
                &response.label,
                &response.label,
            )
        },
        Record::Unknown(unknown) => {
            new(ChatPromptContextKind::Other, &unknown.label, &unknown.label)
        }
    }
}

/// `button.tsx:12`, where an element of a page was written.
fn place(source: Option<&ElementContextSource>) -> Option<String> {
    let source = source?;
    let file = source.file_name.as_deref()?;
    let name = file.rsplit(['/', '\\']).next().unwrap_or(file);
    Some(match source.line_number {
        Some(line) => format!("{name}:{line}"),
        None => name.to_owned(),
    })
}
