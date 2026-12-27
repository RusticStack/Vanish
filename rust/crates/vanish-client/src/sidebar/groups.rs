//! What the actions on thread groups ask the servers.
//!
//! A group has no record of its own. Each thread carries the id, name and icon of its group, also
//! across servers, so a change of a group is one command per thread. They depend on nothing but
//! their own thread: send them all at once, except where a [`Plan`] says otherwise.

use std::collections::BTreeSet;

use crate::contracts::{ProjectIconOverride, ThreadGroup};
use crate::{ChatKey, ServerKey, ServerSnapshot, ThreadCommand};

use super::act::{Act, Commands, Plan, act};
use super::menu::joinable_groups;
use super::model::{GroupRow, Millis, Section};
use super::thread::Thread;
use super::world::World;

/// A typed group name as servers take it; None when nothing is left of it.
#[must_use]
pub fn clean_name(typed: &str) -> Option<String> {
    const LONGEST: usize = 80;
    let is_blank = |letter: char| letter.is_whitespace() || letter == '\u{feff}';
    let plain: String = typed
        .chars()
        .map(|letter| if letter.is_control() { ' ' } else { letter })
        .collect();
    let mut units = 0;
    let short: String = plain
        .trim_matches(is_blank)
        .chars()
        .take_while(|letter| {
            units += letter.len_utf16();
            units <= LONGEST
        })
        .collect();
    let name = short.trim_matches(is_blank);
    (!name.is_empty()).then(|| name.to_owned())
}

/// Puts chats into the group with a typed name: into one the menu offers when there is one of
/// that name, else into a new one with the id `new_id`.
#[must_use]
pub fn add(servers: &[ServerSnapshot], chats: &[ChatKey], typed: &str, new_id: &str) -> Commands {
    let Some(name) = clean_name(typed) else {
        return Vec::new();
    };
    let world = World::new(servers);
    let lower = name.to_lowercase();
    let known = joinable_groups(&world)
        .into_iter()
        .find(|group| group.name.to_lowercase() == lower)
        .cloned();
    let group = known.unwrap_or_else(|| ThreadGroup {
        id: new_id.to_owned(),
        name,
        icon: None,
    });
    put(&world, chats, &group)
}

/// Puts chats into one of the groups the menu offers. Empty when the group is gone.
#[must_use]
pub fn join(servers: &[ServerSnapshot], chats: &[ChatKey], group: &str) -> Commands {
    let world = World::new(servers);
    joinable_groups(&world)
        .into_iter()
        .find(|known| known.id == group)
        .map(|group| put(&world, chats, group))
        .unwrap_or_default()
}

/// Takes chats out of their groups.
#[must_use]
pub fn leave(servers: &[ServerSnapshot], chats: &[ChatKey]) -> Commands {
    let world = World::new(servers);
    let is_grouped = |chat: &&ChatKey| {
        let index = world.find(chat);
        index.is_some_and(|index| world.threads[index].group.is_some())
    };
    chats
        .iter()
        .filter(is_grouped)
        .map(|chat| (chat.clone(), ThreadCommand::SetGroup(None)))
        .collect()
}

/// Gives a group a new name and icon. Empty when nothing is left of the name.
#[must_use]
pub fn edit(
    servers: &[ServerSnapshot],
    group: &str,
    typed: &str,
    icon: Option<ProjectIconOverride>,
) -> Commands {
    let Some(name) = clean_name(typed) else {
        return Vec::new();
    };
    let world = World::new(servers);
    let mut changed = ThreadGroup {
        id: group.to_owned(),
        name,
        icon,
    };
    // With a name of its own it no longer stands below the thread that leads it.
    if let Some(own) = group.strip_prefix(ThreadGroup::LED) {
        own.clone_into(&mut changed.id);
    }
    put(&world, &everyone(&world, group, |_| true), &changed)
}

/// Dissolves a group: its threads stay where they are, on their own.
#[must_use]
pub fn dissolve(servers: &[ServerSnapshot], group: &str) -> Plan {
    let world = World::new(servers);
    let commands: Commands = everyone(&world, group, |_| true)
        .into_iter()
        .map(|chat| (chat, ThreadCommand::SetGroup(None)))
        .collect();
    commands.into()
}

/// Pins the threads under a heading, or unpins the group when the heading is in Pinned. Empty in
/// Snoozed and Settled, where pinning is not offered: it would bring the threads back.
#[must_use]
pub fn pin(
    servers: &[ServerSnapshot],
    hidden_servers: &BTreeSet<ServerKey>,
    heading: &GroupRow,
    now: Millis,
) -> Plan {
    match heading.section {
        Section::Pinned => {
            // Also the pinned threads the list does not show, from other projects or snoozed: any
            // of them would bring the group back to Pinned.
            let world = World::new(servers);
            let can_list = |thread: &Thread| {
                !thread.is_archived() && !hidden_servers.contains(&world.servers[thread.server].key)
            };
            let members = everyone(&world, &heading.group, can_list);
            act(servers, &members, now, Act::Unpin)
        }
        Section::Active | Section::Working => act(servers, &heading.members, now, Act::Pin),
        Section::Snoozed | Section::Settled => Plan::default(),
    }
}

/// Settles the threads under a heading, or opens them again when the heading is in Settled.
#[must_use]
pub fn settle(servers: &[ServerSnapshot], heading: &GroupRow, now: Millis) -> Plan {
    let verb = match heading.section {
        Section::Settled => Act::Unsettle,
        _ => Act::Settle,
    };
    act(servers, &heading.members, now, verb)
}

/// Whether every thread under a heading can be snoozed now.
#[must_use]
pub fn can_snooze(servers: &[ServerSnapshot], heading: &GroupRow, now: Millis) -> bool {
    let world = World::new(servers);
    (heading.members.iter())
        .filter_map(|chat| world.find(chat))
        .all(|index| world.threads[index].can_snooze(now).0)
}

/// Snoozes the threads under a heading. Offer it only when [`can_snooze`] says so.
#[must_use]
pub fn snooze(servers: &[ServerSnapshot], heading: &GroupRow, now: Millis, until: Millis) -> Plan {
    act(servers, &heading.members, now, Act::Snooze(until))
}

/// Wakes the threads under a heading.
#[must_use]
pub fn wake(servers: &[ServerSnapshot], heading: &GroupRow, now: Millis) -> Plan {
    act(servers, &heading.members, now, Act::Wake)
}

/// Every thread of a group, whatever a filter hides: a change of the group covers them all.
fn everyone(world: &World, group: &str, takes: impl Fn(&Thread) -> bool) -> Vec<ChatKey> {
    world
        .threads
        .iter()
        .enumerate()
        .filter(|(_, thread)| thread.group.is_some_and(|own| own.id == group) && takes(thread))
        .map(|(index, _)| world.key(index))
        .collect()
}

fn put(world: &World, chats: &[ChatKey], group: &ThreadGroup) -> Commands {
    chats
        .iter()
        .filter(|chat| {
            let index = world.find(chat);
            index.is_some_and(|index| {
                let own = world.threads[index].group;
                own.is_none_or(|own| {
                    (&own.id, &own.name, &own.icon) != (&group.id, &group.name, &group.icon)
                })
            })
        })
        .map(|chat| (chat.clone(), ThreadCommand::SetGroup(Some(group.clone()))))
        .collect()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::super::sample::{HOUR, NOW, at, chat, home, led_by, with_groups};
    use super::super::{ListOptions, RowBody, build};
    use super::*;

    /// Two threads of the group "Release", an archived one, and one without a group.
    fn servers() -> [ServerSnapshot; 1] {
        let group = json!({ "id": "g", "name": "Release" });
        [with_groups(home(&[
            ("one", json!({ "group": group })),
            ("two", json!({ "group": group })),
            ("old", json!({ "group": group, "archivedAt": at(-HOUR) })),
            ("alone", json!({})),
        ]))]
    }

    fn threads(commands: &Commands) -> Vec<&str> {
        commands.iter().map(|(chat, _)| &*chat.thread).collect()
    }

    /// The only group heading of the list.
    fn heading(servers: &[ServerSnapshot]) -> GroupRow {
        let options = ListOptions {
            now: NOW,
            settled_open: true,
            settled_shown: 9,
            ..ListOptions::default()
        };
        let rows = build(servers, &options).rows.into_iter();
        let mut groups = rows.filter_map(|row| match row.body {
            RowBody::Group(group) => Some(group),
            _ => None,
        });
        let group = groups.next().unwrap();
        assert!(groups.next().is_none());
        group
    }

    #[test]
    fn a_typed_name_finds_the_group_that_has_it() {
        let servers = servers();
        let chats = [chat("one"), chat("alone")];
        let group = |id: &str, name: &str| {
            ThreadCommand::SetGroup(Some(ThreadGroup {
                id: id.to_owned(),
                name: name.to_owned(),
                icon: None,
            }))
        };
        // The first is in it already.
        let commands = add(&servers, &chats, " release ", "new");
        assert_eq!(commands, [(chat("alone"), group("g", "Release"))]);
        assert_eq!(join(&servers, &chats, "g"), commands);
        assert!(join(&servers, &chats, "gone").is_empty());
        let commands = add(&servers, &chats, "Other", "new");
        assert_eq!(threads(&commands), ["one", "alone"]);
        assert_eq!(commands[0].1, group("new", "Other"));
        assert_eq!(threads(&leave(&servers, &chats)), ["one"]);
    }

    #[test]
    fn a_change_of_a_group_covers_its_archived_threads() {
        let servers = servers();
        let commands = edit(&servers, "g", "Launch", None);
        assert_eq!(threads(&commands), ["one", "two", "old"]);
        assert!(edit(&servers, "g", "Release", None).is_empty());
        assert!(edit(&servers, "g", " ", None).is_empty());
        let plan = dissolve(&servers, "g");
        assert_eq!(threads(&plan.commands), ["one", "two", "old"]);
        assert!(plan.undo.is_empty());
    }

    #[test]
    fn a_group_with_a_name_of_its_own_no_longer_stands_below_a_thread() {
        let servers = [with_groups(home(&[(
            "lead",
            json!({ "group": led_by("lead") }),
        )]))];
        let commands = edit(&servers, "led-lead", "Release", None);
        let [(_, ThreadCommand::SetGroup(Some(group)))] = &commands[..] else {
            panic!("the group is changed");
        };
        assert_eq!((&*group.id, &*group.name), ("lead", "Release"));
    }

    #[test]
    fn a_heading_acts_on_the_threads_under_it() {
        let servers = servers();
        let heading = heading(&servers);
        assert_eq!(heading.section, Section::Active);
        let pin = pin(&servers, &BTreeSet::new(), &heading, NOW);
        assert_eq!(pin.commands.len(), 2);
        assert!(pin.in_order);
        assert!(pin.undo.is_empty());
        assert_eq!(settle(&servers, &heading, NOW).commands.len(), 2);
        assert!(can_snooze(&servers, &heading, NOW));
        let snooze = snooze(&servers, &heading, NOW, NOW + HOUR);
        assert_eq!(snooze.commands.len(), 2);
    }

    #[test]
    fn a_group_goes_back_to_where_it_was() {
        let pinned = |order_key: &str| {
            json!({
                "group": { "id": "g", "name": "Release" },
                "pinnedAt": at(-HOUR),
                "pinOrderKey": order_key,
            })
        };
        let servers = [with_groups(home(&[
            ("one", pinned("h")),
            ("two", pinned("k")),
        ]))];
        let heading = heading(&servers);
        assert_eq!(heading.section, Section::Pinned);
        let pin_at = |order_key: &str| ThreadCommand::Pin {
            order_key: Some(order_key.to_owned()),
        };
        let unsettle = ThreadCommand::Unsettle {
            restore_unsettled_at: Some(None),
        };
        let unpin = pin(&servers, &BTreeSet::new(), &heading, NOW);
        assert_eq!(threads(&unpin.commands), ["one", "two"]);
        assert_eq!(
            unpin.undo,
            [(chat("one"), pin_at("h")), (chat("two"), pin_at("k"))]
        );
        assert_eq!(
            settle(&servers, &heading, NOW).undo,
            [
                (chat("one"), unsettle.clone()),
                (chat("one"), pin_at("h")),
                (chat("two"), unsettle),
                (chat("two"), pin_at("k")),
            ]
        );
        assert_eq!(
            snooze(&servers, &heading, NOW, NOW + HOUR).undo,
            [
                (chat("one"), ThreadCommand::Unsnooze),
                (chat("two"), ThreadCommand::Unsnooze),
            ]
        );
    }

    #[test]
    fn a_settled_heading_opens_its_threads_again() {
        let group = json!({ "id": "g", "name": "Release" });
        let settled = json!({
            "group": group,
            "settledOverride": "settled",
            "settledAt": at(-HOUR),
        });
        let servers = [with_groups(home(&[("one", settled)]))];
        let heading = heading(&servers);
        assert_eq!(heading.section, Section::Settled);
        let pin = pin(&servers, &BTreeSet::new(), &heading, NOW);
        assert_eq!(pin, Plan::default());
        let open = ThreadCommand::Unsettle {
            restore_unsettled_at: None,
        };
        let plan = settle(&servers, &heading, NOW);
        assert_eq!(plan.commands, [(chat("one"), open)]);
        assert!(plan.undo.is_empty());
    }

    #[test]
    fn names_are_cleaned() {
        assert_eq!(clean_name("  Release\t2 ").as_deref(), Some("Release 2"));
        assert_eq!(clean_name(" \n "), None);
        assert_eq!(clean_name(&"x".repeat(90)).map(|name| name.len()), Some(80));
        // An emoji that does not fit is left out whole.
        let long = format!("{}😀", "x".repeat(79));
        assert_eq!(clean_name(&long), Some("x".repeat(79)));
    }
}
