//! The conversation: what `vanish-timeline` makes of an open chat, as rows for TSX.

mod chips;
mod contexts;
mod detail;
mod family;
mod feed;
mod links;
mod output;
mod overview;
mod rows;
mod source;
mod standing;

use nsh_core::prelude::*;

pub fn register(registry: &mut Registry) {
    registry
        .module::<links::ChatLinks>()
        .class::<feed::ChatFeed>()
        .class::<output::ChatOutput>()
        .class::<family::ChatFamily>()
        .class::<family::ChatAlone>();
}
