//! The conversation: what `vanish-timeline` makes of an open chat, as rows for TSX.

mod about;
mod alone;
mod begin;
mod chips;
mod contexts;
mod copies;
mod detail;
mod feed;
mod folder;
mod links;
mod mcp_icons;
mod media;
mod named;
mod notes;
mod output;
mod overview;
mod pulls;
mod quotes;
mod restart;
mod rewind;
mod rows;
mod sign_in;
mod source;
mod standing;

use nsh_core::prelude::*;

pub use about::{ChatOriginKind, origin, server_of};
pub use detail::change_patch;

pub fn register(registry: &mut Registry) {
    registry
        .module::<links::ChatLinks>()
        .module::<pulls::ChatPulls>()
        .class::<feed::ChatFeed>()
        .class::<output::ChatOutput>()
        .class::<alone::ChatAlone>();
}
