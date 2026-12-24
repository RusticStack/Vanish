//! What a message of the user carries besides its text and files.

use nsh_core::prelude::*;
use vanish_client::contracts::{
    ChangeRequestState, ComposerContextRecord as Record, ElementContextSource,
    OrchestrationMessageContext, PullRequestContextMetadata,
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
    PullRequest,
    Mention,
    Skill,
    Thread,
    Environment,
    Response,
    Other,
}

/// A part of a web page.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ChatPointedPart {
    pub name: SharedString,
    /// `button.tsx:12`, where it was written.
    pub place: Option<SharedString>,
    pub html: Option<SharedString>,
    pub styles: Option<SharedString>,
}

/// The web page the user pointed at.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ChatPointed {
    pub address: Option<SharedString>,
    pub parts: Vec<ChatPointedPart>,
    /// How many styles the user changed there.
    pub changes: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PropEnum)]
pub enum ChatPullState {
    Open,
    Draft,
    Merged,
    Closed,
}

/// A pull request as it was when it was attached. Its title is the context's.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct ChatPull {
    pub number: f64,
    pub state: ChatPullState,
    pub url: SharedString,
    pub head: SharedString,
    pub base: SharedString,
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
    /// The number of the first line of an excerpt.
    pub line: Option<f64>,
    pub page: Option<ChatPointed>,
    pub pull: Option<ChatPull>,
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
        line: None,
        page: None,
        pull: None,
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
        Record::Element(element) => ChatPromptContext {
            page: Some(ChatPointed {
                address: some(&element.page_url),
                parts: vec![ChatPointedPart {
                    name: part_name(element.selector.as_deref(), &element.tag_name),
                    place: place(element.source.as_ref()),
                    html: some(&element.html_preview),
                    styles: some(&element.styles),
                }],
                changes: 0,
            }),
            ..new(
                ChatPromptContextKind::Element,
                &element.label,
                page_name(element.page_title.as_deref(), &element.page_url),
            )
        },
        Record::PreviewAnnotation(annotation) => {
            let elements = annotation.elements.iter().flatten();
            let parts = elements.map(|element| ChatPointedPart {
                name: part_name(element.selector.as_deref(), &element.tag_name),
                place: place(element.source.as_ref()),
                html: some(&element.html_preview),
                styles: None,
            });
            ChatPromptContext {
                note: some(&annotation.target_summary),
                text: some(&annotation.comment),
                page: Some(ChatPointed {
                    address: None,
                    parts: parts.collect(),
                    changes: u32::try_from(annotation.style_changes.len()).unwrap_or(u32::MAX),
                }),
                ..new(
                    ChatPromptContextKind::Annotation,
                    &annotation.label,
                    page_name(annotation.page_title.as_deref(), &annotation.page_url),
                )
            }
        }
        Record::ReviewComment(comment) => {
            if let Some(request) = &comment.pull_request {
                return ChatPromptContext {
                    pull: Some(pull(request)),
                    ..new(
                        ChatPromptContextKind::PullRequest,
                        &format!("#{}", request.number),
                        &request.title,
                    )
                };
            }
            let is_excerpt =
                comment.section_id.starts_with("file:") && comment.text.trim().is_empty();
            let ending = comment.file_path.rsplit_once('.').map(|(_, ending)| ending);
            let language = comment.fence_language.as_deref();
            ChatPromptContext {
                note: Some(shared(format!(
                    "{} · {}",
                    comment.section_title, comment.range_label
                ))),
                text: some(&comment.text),
                code: some(&comment.diff),
                language: language
                    .or(if is_excerpt { ending } else { Some("diff") })
                    .map(shared),
                line: is_excerpt.then(|| {
                    // The index of a selection may count from the start of the excerpt.
                    let named = comment.range_label.strip_prefix('L').and_then(|range| {
                        let end = range.find(|c: char| !c.is_ascii_digit());
                        range[..end.unwrap_or(range.len())].parse::<f64>().ok()
                    });
                    #[expect(clippy::cast_precision_loss, reason = "a line number")]
                    named.unwrap_or(comment.start_index as f64 + 1.0)
                }),
                target: some(&comment.file_path),
                ..new(
                    if is_excerpt {
                        ChatPromptContextKind::Excerpt
                    } else {
                        ChatPromptContextKind::Review
                    },
                    &comment.label,
                    &comment.file_path,
                )
            }
        }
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
            note: response.subagents.as_ref().map(|agents| {
                let names: Vec<_> = agents.iter().map(|agent| agent.title.as_str()).collect();
                shared(names.join(", "))
            }),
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

fn page_name<'a>(title: Option<&'a str>, address: &'a str) -> &'a str {
    let title = title.map(str::trim).filter(|title| !title.is_empty());
    title.unwrap_or(address)
}

fn part_name(selector: Option<&str>, tag: &str) -> SharedString {
    match selector.filter(|selector| !selector.is_empty()) {
        Some(selector) => shared(selector),
        None => shared(format!("<{tag}>")),
    }
}

#[expect(clippy::cast_precision_loss, reason = "the number of a pull request")]
fn pull(request: &PullRequestContextMetadata) -> ChatPull {
    ChatPull {
        number: request.number as f64,
        state: match request.state {
            ChangeRequestState::Open if request.is_draft => ChatPullState::Draft,
            ChangeRequestState::Open => ChatPullState::Open,
            ChangeRequestState::Merged => ChatPullState::Merged,
            ChangeRequestState::Closed => ChatPullState::Closed,
        },
        url: shared(&request.url),
        head: shared(&request.head_branch),
        base: shared(&request.base_branch),
    }
}

/// `button.tsx:12`, where an element of a page was written.
fn place(source: Option<&ElementContextSource>) -> Option<SharedString> {
    let source = source?;
    let file = source.file_name.as_deref()?;
    let name = file.rsplit(['/', '\\']).next().unwrap_or(file);
    Some(match source.line_number {
        Some(line) => shared(format!("{name}:{line}")),
        None => shared(name),
    })
}
