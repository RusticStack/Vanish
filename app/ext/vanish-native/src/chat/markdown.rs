//! The Markdown of a chat.

use nsh_base::{MarkdownOptions, TextViewLinkPressEvent, text_view};
use nsh_core::prelude::*;

/// The props of [`Prose`].
#[derive(Debug, Clone, PartialEq, Props)]
pub struct ProseProps {
    /// Markdown.
    pub text: Prop<SharedString>,
    /// The text is still arriving.
    #[prop(default = false)]
    pub streaming: Prop<bool>,
}

/// The events of a [`Prose`].
#[derive(Debug, Clone, PartialEq, Event)]
pub enum ProseEvent {
    /// A link was pressed.
    #[args(url)]
    LinkPress(SharedString),
}

/// Markdown as the chat shows it.
#[component]
pub fn Prose(props: ProseProps, cx: Scope<ProseEvent>) -> impl IntoElement {
    text_view()
        .markdown(move || Some(props.text.get()))
        .options(move || MarkdownOptions {
            streaming: props.streaming.get(),
            ..MarkdownOptions::default()
        })
        .on_link_press(move |event: &TextViewLinkPressEvent| {
            cx.emit(ProseEvent::LinkPress(event.url.clone()));
        })
        .text_size(px(14.0))
        .line_height(px(22.75))
}
