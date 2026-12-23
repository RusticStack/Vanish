//! The conversation: what `vanish-timeline` makes of an open chat, as rows for TSX.

mod detail;
mod feed;
mod links;
mod output;
mod rows;
mod source;

use nsh_core::prelude::*;

pub fn register(registry: &mut Registry) {
    registry
        .module::<links::ChatText>()
        .class::<feed::ChatFeed>()
        .class::<output::ChatOutput>();
}
