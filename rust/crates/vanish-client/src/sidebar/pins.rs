//! Where a newly pinned thread goes (`useThreadActions.ts`).

use crate::{ChatKey, ServerSnapshot, ThreadCommand};

use super::act::Commands;
use super::order_key::between;
use super::world::World;

/// Pins those of the chats that are not pinned yet at the top of Pinned, in their order.
#[must_use]
pub fn pin(servers: &[ServerSnapshot], chats: &[ChatKey]) -> Commands {
    let world = World::new(servers);
    let mut top = world
        .threads
        .iter()
        .filter(|thread| thread.is_pinned())
        .filter_map(|thread| thread.shell.pin_order_key.as_ref()?.as_deref())
        .min()
        .map(str::to_owned);
    // Each goes above the one before it, so the last is pinned first.
    chats
        .iter()
        .rev()
        .filter(|chat| {
            let index = world.find(chat);
            index.is_some_and(|index| !world.threads[index].is_pinned())
        })
        .map(|chat| {
            let order_key = between(None, top.as_deref());
            if order_key.is_some() {
                top.clone_from(&order_key);
            }
            (chat.clone(), ThreadCommand::Pin { order_key })
        })
        .collect()
}
