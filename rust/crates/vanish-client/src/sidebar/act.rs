//! What an action does to the chosen chats, and what takes it back (`Sidebar.tsx`,
//! `useThreadActions.ts`, `threadUndo.ts`).

use crate::contracts::DateTimeUtc;
use crate::{ChatKey, ServerSnapshot, ThreadCommand};

use super::model::Millis;
use super::thread::Thread;
use super::world::World;
use super::{groups, pins};

/// What to ask the servers. Commands on one chat stand in the order they have to be taken.
pub type Commands = Vec<(ChatKey, ThreadCommand)>;

/// An action on one chat or on several selected ones.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Act<'a> {
    Pin,
    Unpin,
    Settle,
    Unsettle,
    /// Until this time.
    Snooze(Millis),
    Wake,
    /// Takes the news that a chat woke as seen.
    SeeWoke,
    MarkUnread,
    Rename(&'a str),
    /// Asks the server to write a new title.
    Retitle,
    Archive,
    Unarchive,
    Delete,
    /// Into one of the groups the menu offers, by its id.
    Join(&'a str),
    /// Into the group with a typed name; `new_id` is its id when there is none of that name.
    AddTo {
        name: &'a str,
        new_id: &'a str,
    },
    Leave,
}

/// What an action sends, and what puts back exactly what was before it.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Plan {
    pub commands: Commands,
    /// Send each command only after the one before it was taken.
    pub in_order: bool,
    /// Empty for an action that cannot be taken back. The commands on one chat follow each other;
    /// one that fails ends that chat's undo. A snooze whose time has passed by then is left out,
    /// or wakes the chat when it is the chat's first command.
    pub undo: Commands,
}

/// Plans an action. It takes only those of the chats it is for, as [`menu`](super::menu())
/// counts them.
#[must_use]
pub fn act(servers: &[ServerSnapshot], chats: &[ChatKey], now: Millis, act: Act) -> Plan {
    let commands = match act {
        Act::Pin => pins::pin(servers, chats),
        Act::Join(group) => groups::join(servers, chats, group),
        Act::AddTo { name, new_id } => groups::add(servers, chats, name, new_id),
        Act::Leave => groups::leave(servers, chats),
        _ => return on_each(servers, chats, now, act),
    };
    Plan {
        commands,
        // Each pin goes above the one before it.
        in_order: act == Act::Pin,
        undo: Vec::new(),
    }
}

fn on_each(servers: &[ServerSnapshot], chats: &[ChatKey], now: Millis, act: Act) -> Plan {
    let world = World::new(servers);
    let mut plan = Plan::default();
    for chat in chats {
        let Some(index) = world.find(chat) else {
            continue;
        };
        let thread = &world.threads[index];
        let commands = commands(thread, now, act);
        if commands.is_empty() {
            continue;
        }
        let on_chat = |command| (chat.clone(), command);
        plan.commands.extend(commands.into_iter().map(on_chat));
        plan.undo
            .extend(undo(thread, now, act).into_iter().map(on_chat));
    }
    plan
}

/// Empty when the action is not for this thread.
fn commands(thread: &Thread, now: Millis, act: Act) -> Vec<ThreadCommand> {
    let seen = || {
        let woke = thread.unseen_wake(now)?;
        let visited_at = DateTimeUtc::from_epoch_millis(woke).ok()?;
        Some(ThreadCommand::Visit {
            visited_at,
            opened: false,
        })
    };
    let one = |is_for: bool, command: ThreadCommand| Vec::from_iter(is_for.then_some(command));
    // A thread that is put away takes the news that it woke with it.
    let away = |is_for: bool, command: ThreadCommand| {
        let mut commands = one(is_for, command);
        if is_for {
            commands.extend(seen());
        }
        commands
    };
    match act {
        Act::Unpin => one(thread.is_pinned(), ThreadCommand::Unpin),
        Act::Settle => away(!thread.is_settled(), ThreadCommand::Settle),
        Act::Unsettle => one(
            thread.is_settled(),
            ThreadCommand::Unsettle {
                restore_unsettled_at: None,
            },
        ),
        Act::Snooze(until) => DateTimeUtc::from_epoch_millis(until)
            .ok()
            .filter(|_| thread.can_snooze(now).0)
            .map(|until| ThreadCommand::Snooze { until })
            .into_iter()
            .collect(),
        Act::Wake => one(thread.is_snoozed(now), ThreadCommand::Unsnooze),
        Act::SeeWoke => seen().into_iter().collect(),
        Act::MarkUnread => one(
            thread.can_mark_unread() && thread.can_archive(),
            ThreadCommand::MarkUnread,
        ),
        Act::Rename(typed) => {
            let title = typed.trim();
            one(
                !title.is_empty() && title != thread.shell.title,
                ThreadCommand::Rename {
                    title: title.to_owned(),
                },
            )
        }
        Act::Retitle => one(!thread.is_retitling(), ThreadCommand::RegenerateTitle),
        Act::Archive => away(
            thread.can_archive() && !thread.is_archived(),
            ThreadCommand::Archive,
        ),
        Act::Unarchive => one(thread.is_archived(), ThreadCommand::Unarchive),
        Act::Delete => one(
            true,
            ThreadCommand::Delete {
                only_if_unused: false,
            },
        ),
        Act::Pin | Act::Join(_) | Act::AddTo { .. } | Act::Leave => Vec::new(),
    }
}

/// Puts a thread back where it is now.
fn undo(thread: &Thread, now: Millis, act: Act) -> Vec<ThreadCommand> {
    let shell = thread.shell;
    let snooze = shell
        .snoozed_until
        .flatten()
        .filter(|_| thread.is_snoozed(now))
        .map(|until| ThreadCommand::Snooze { until });
    let pin = ThreadCommand::Pin {
        order_key: shell.pin_order_key.clone().flatten(),
    };
    match act {
        Act::Snooze(_) => vec![snooze.unwrap_or(ThreadCommand::Unsnooze)],
        Act::Unpin => [pin].into_iter().chain(snooze).collect(),
        Act::Settle => {
            let unsettle = ThreadCommand::Unsettle {
                restore_unsettled_at: Some(shell.unsettled_at.flatten()),
            };
            let order_key = shell.active_order_key.clone().flatten();
            let place = order_key.map(|order_key| ThreadCommand::ReorderActive { order_key });
            [unsettle]
                .into_iter()
                .chain(place)
                .chain(thread.is_pinned().then_some(pin))
                .chain(snooze)
                .collect()
        }
        Act::Archive => vec![ThreadCommand::Unarchive],
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::super::menu;
    use super::super::sample::{HOUR, NOW, at, chat, home};
    use super::*;

    const ALL: [&str; 6] = ["open", "settled", "pinned", "asleep", "woke", "running"];

    fn servers() -> [ServerSnapshot; 1] {
        [home(&[
            ("open", json!({})),
            (
                "settled",
                json!({ "settledOverride": "settled", "settledAt": at(-HOUR) }),
            ),
            (
                "pinned",
                json!({ "pinnedAt": at(-HOUR), "pinOrderKey": "a1" }),
            ),
            (
                "asleep",
                json!({ "snoozedAt": at(-HOUR), "snoozedUntil": at(HOUR) }),
            ),
            (
                "woke",
                json!({ "snoozedAt": at(-HOUR), "snoozedUntil": at(-60_000) }),
            ),
            (
                "running",
                json!({
                    "status": "running",
                    "activeRunId": "run",
                    "latestRunCompletedAt": null,
                    "titleRegeneration": { "requestId": "c1", "startedAt": at(0) },
                }),
            ),
        ])]
    }

    fn all() -> Vec<ChatKey> {
        ALL.into_iter().map(chat).collect()
    }

    fn plan(on: Act) -> Plan {
        act(&servers(), &all(), NOW, on)
    }

    /// The threads an action is for, each named once.
    fn chosen(on: Act) -> Vec<String> {
        let mut threads: Vec<String> = (plan(on).commands.iter())
            .map(|(chat, _)| chat.thread.to_string())
            .collect();
        threads.dedup();
        threads
    }

    #[test]
    fn a_mixed_selection_is_sorted_out() {
        let menu = menu(&servers(), &all(), NOW).unwrap();
        assert_eq!(chosen(Act::Unpin), ["pinned"]);
        assert_eq!(menu.pinned, 1);
        assert_eq!(chosen(Act::Unsettle), ["settled"]);
        assert_eq!(menu.settled, 1);
        assert_eq!(
            chosen(Act::Settle),
            ["open", "pinned", "asleep", "woke", "running"]
        );
        assert_eq!(chosen(Act::Wake), ["asleep"]);
        assert_eq!(menu.snoozed, 1);
        assert_eq!(chosen(Act::SeeWoke), ["woke"]);
        assert_eq!(chosen(Act::Archive).len(), 5);
        assert_eq!(menu.running, 1);
        assert_eq!(chosen(Act::MarkUnread).len(), 5);
        assert_eq!(menu.can_mark_unread, 5);
        assert_eq!(chosen(Act::Retitle).len(), 5);
        assert_eq!(menu.retitling, 1);
        assert_eq!(chosen(Act::Delete), ALL);
        assert!(plan(Act::Unarchive).commands.is_empty());
    }

    #[test]
    fn pins_go_on_top_one_after_another() {
        let plan = plan(Act::Pin);
        assert!(plan.in_order);
        assert!(plan.undo.is_empty());
        assert_eq!(plan.commands.len(), 5);
        let mut above = "a1".to_owned();
        for (_, command) in plan.commands {
            let ThreadCommand::Pin {
                order_key: Some(order_key),
            } = command
            else {
                panic!("{command:?}");
            };
            assert!(order_key < above, "{order_key} {above}");
            above = order_key;
        }
    }

    #[test]
    fn a_woken_thread_is_seen_when_it_is_settled() {
        let woke = [chat("woke")];
        let plan = act(&servers(), &woke, NOW, Act::Settle);
        let visit = ThreadCommand::Visit {
            visited_at: at(-60_000),
            opened: false,
        };
        let commands: Vec<ThreadCommand> = plan.commands.into_iter().map(|(_, own)| own).collect();
        assert_eq!(commands, [ThreadCommand::Settle, visit]);
    }

    #[test]
    fn undo_puts_back_what_was() {
        let until = at(HOUR);
        let unsettled = at(-5 * HOUR);
        let servers = [home(&[(
            "thread",
            json!({
                "pinnedAt": at(-HOUR),
                "pinOrderKey": "a3",
                "activeOrderKey": "a7",
                "unsettledAt": unsettled,
                "snoozedAt": at(-HOUR),
                "snoozedUntil": until,
            }),
        )])];
        let undo = |on: Act| {
            let plan = act(&servers, &[chat("thread")], NOW, on);
            assert_eq!(plan.commands.len(), 1);
            plan.undo
                .into_iter()
                .map(|(_, command)| command)
                .collect::<Vec<_>>()
        };
        let pin = ThreadCommand::Pin {
            order_key: Some("a3".to_owned()),
        };
        let snooze = ThreadCommand::Snooze { until };
        assert_eq!(undo(Act::Unpin), [pin.clone(), snooze.clone()]);
        assert_eq!(
            undo(Act::Snooze(NOW + 9 * HOUR)),
            std::slice::from_ref(&snooze)
        );
        assert_eq!(undo(Act::Archive), [ThreadCommand::Unarchive]);
        assert_eq!(
            undo(Act::Settle),
            [
                ThreadCommand::Unsettle {
                    restore_unsettled_at: Some(Some(unsettled)),
                },
                ThreadCommand::ReorderActive {
                    order_key: "a7".to_owned(),
                },
                pin,
                snooze,
            ]
        );
        assert!(undo(Act::Retitle).is_empty());
    }

    #[test]
    fn undo_of_a_first_snooze_or_a_plain_settle_is_short() {
        let undo = |on: Act| act(&servers(), &[chat("open")], NOW, on).undo;
        assert_eq!(
            undo(Act::Snooze(NOW + HOUR)),
            [(chat("open"), ThreadCommand::Unsnooze)]
        );
        let unsettle = ThreadCommand::Unsettle {
            restore_unsettled_at: Some(None),
        };
        assert_eq!(undo(Act::Settle), [(chat("open"), unsettle)]);
    }

    #[test]
    fn a_new_name_is_trimmed_and_has_to_differ() {
        let open = [chat("open")];
        let commands = |typed| act(&servers(), &open, NOW, Act::Rename(typed)).commands;
        let rename = ThreadCommand::Rename {
            title: "New".to_owned(),
        };
        assert_eq!(commands(" New "), [(chat("open"), rename)]);
        assert!(commands(" open ").is_empty());
        assert!(commands("  ").is_empty());
    }
}
