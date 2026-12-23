//! The conversation of one chat, for TSX: its rows (from `vanish-timeline`), what an opened
//! row shows, and the Markdown they are written in.

mod feed;
mod markdown;
mod rows;

use nsh_core::prelude::*;

pub use feed::ChatFeed;
pub use markdown::Prose;

/// Adds the chat's exports to the module.
pub fn register(registry: &mut Registry) {
    registry.class::<ChatFeed>().register::<Prose>();
}
