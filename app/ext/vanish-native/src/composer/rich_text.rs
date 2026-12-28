//! One index per mounted field. Reading a viewport never holds up a later edit.

use std::sync::Arc;

use nsh_core::prelude::*;
use vanish_client::composer::rich_text::{Draft, Kind};

/// How the editor draws a Markdown span.
#[derive(Clone, Copy, Default, PartialEq, Eq, PropEnum)]
pub enum ComposerStyle {
    #[default]
    Mark,
    Strong,
    Emphasis,
    Strike,
    Code,
    Heading,
    Quote,
    Block,
}

impl From<Kind> for ComposerStyle {
    fn from(kind: Kind) -> Self {
        match kind {
            Kind::Mark => Self::Mark,
            Kind::Strong => Self::Strong,
            Kind::Emphasis => Self::Emphasis,
            Kind::Strike => Self::Strike,
            Kind::Code => Self::Code,
            Kind::Heading => Self::Heading,
            Kind::Quote => Self::Quote,
            Kind::Block => Self::Block,
        }
    }
}

/// A range of UTF-16 columns on one line.
#[derive(Clone, Default, PartialEq, JsObject)]
pub struct ComposerSpan {
    pub line: u32,
    pub start: u32,
    pub end: u32,
    pub kind: ComposerStyle,
}

/// A label or colored word, with the offset and label length in the original UTF-16 text.
#[derive(Clone, Default, PartialEq, JsObject)]
pub struct ComposerChip {
    pub line: u32,
    pub start: u32,
    pub end: u32,
    pub offset: u32,
    pub label_length: u32,
}

/// The parts of one revision to draw.
#[derive(Clone, Default, PartialEq, JsObject)]
pub struct ComposerSpans {
    pub revision: u32,
    pub markdown: Vec<ComposerSpan>,
    pub chips: Vec<ComposerChip>,
}

fn small(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

/// The lines and marks of one long draft.
#[derive(Default)]
#[class]
pub struct ComposerText(Arc<Draft>);

#[class]
impl ComposerText {
    /// An empty text at revision zero.
    pub fn new() -> Self {
        Self::default()
    }

    /// Replace a UTF-16 range and advance one revision. Reject out-of-order edits.
    pub fn edit(&mut self, revision: u32, start: u32, end: u32, text: String) -> bool {
        Arc::make_mut(&mut self.0).edit(revision, start as usize..end as usize, &text)
    }

    /// UTF-16 offset of the first column of a line.
    pub fn line_start(&self, line: u32) -> u32 {
        small(self.0.line_start(line as usize))
    }

    /// UTF-16 column of the word up to the caret.
    pub fn word_start(&self, line: u32, column: u32) -> u32 {
        small(self.0.word_start(line as usize, column as usize))
    }

    /// Analyze the visible lines and their neighbors on a worker. Drop superseded revisions.
    pub async fn read(
        this: Instance<Self>,
        revision: u32,
        first: u32,
        last: u32,
        rich: bool,
    ) -> Option<ComposerSpans> {
        let draft = this.with(|index| index.0.clone());
        if draft.revision != revision {
            return None;
        }
        let spans = blocking(move || {
            let markdown = if rich {
                draft
                    .markdown(first as usize, last as usize)
                    .into_iter()
                    .map(|part| ComposerSpan {
                        line: small(part.line),
                        start: small(part.start),
                        end: small(part.end),
                        kind: part.kind.into(),
                    })
                    .collect()
            } else {
                Vec::new()
            };
            let chips = draft
                .chips()
                .iter()
                .map(|chip| ComposerChip {
                    line: small(chip.line),
                    start: small(chip.start),
                    end: small(chip.end),
                    offset: small(chip.offset),
                    label_length: small(chip.label_length),
                })
                .collect();
            ComposerSpans {
                revision,
                markdown,
                chips,
            }
        })
        .await
        .ok()?;
        this.with(|index| index.0.revision == revision)
            .then_some(spans)
    }
}
