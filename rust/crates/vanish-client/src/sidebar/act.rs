//! What an action does to the chosen chats, and what takes it back.

use std::iter;

use crate::contracts::{DateTimeUtc, UNTIL_PULL_REQUEST_CHANGES};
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
    /// Until this time, or [`Menu::until_pull_request`](super::Menu).
    Snooze(Millis),
    Wake,
    /// Takes the news that a chat woke as seen.
    SeeWoke,
    /// Whether the server settles it on its own after a while.
    AutoSettle(bool),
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
    /// Empty for what cannot be taken back. The commands on one chat follow each other;
    /// one that fails ends that chat's undo. A snooze whose time has passed by then is left out,
    /// or wakes the chat when it is the chat's first command.
    pub undo: Commands,
}

impl From<Commands> for Plan {
    /// Commands that need no order and that nothing takes back.
    fn from(commands: Commands) -> Self {
        Self {
            commands,
            ..Self::default()
        }
    }
}

impl Plan {
    /// Adds a command on a chat, with what goes along with it and what takes it back.
    pub(super) fn add(
        &mut self,
        chat: &ChatKey,
        thread: &Thread,
        now: Millis,
        command: ThreadCommand,
    ) {
        let undo = undo(thread, now, &command);
        // A thread that is put away takes the news that it woke with it.
        let is_put_away = matches!(command, ThreadCommand::Settle | ThreadCommand::Archive);
        let news = is_put_away.then(|| see_woke(thread, now)).flatten();
        let on_chat = |command| (chat.clone(), command);
        self.commands
            .extend(iter::once(command).chain(news).map(on_chat));
        self.undo.extend(undo.into_iter().map(on_chat));
    }
}

/// Plans an action. It takes only those of the chats it is for, as [`menu`](super::menu())
/// counts them.
#[must_use]
pub fn act(servers: &[ServerSnapshot], chats: &[ChatKey], now: Millis, act: Act) -> Plan {
    match act {
        // Each pin goes above the one before it.
        Act::Pin => Plan {
            in_order: true,
            ..pins::pin(servers, chats).into()
        },
        Act::Join(group) => groups::join(servers, chats, group).into(),
        Act::AddTo { name, new_id } => groups::add(servers, chats, name, new_id).into(),
        Act::Leave => groups::leave(servers, chats).into(),
        _ => on_each(servers, chats, now, act),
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
        if let Some(command) = command(thread, now, act) {
            plan.add(chat, thread, now, command);
        }
    }
    plan
}

/// None when the action is not for this thread.
fn command(thread: &Thread, now: Millis, act: Act) -> Option<ThreadCommand> {
    let (is_for, command) = match act {
        Act::Unpin => (thread.is_pinned(), ThreadCommand::Unpin),
        Act::Settle => (!thread.is_settled(), ThreadCommand::Settle),
        Act::Unsettle => (
            thread.is_settled(),
            ThreadCommand::Unsettle {
                restore_unsettled_at: None,
            },
        ),
        Act::Snooze(until) => (
            thread.can_snooze(now).0
                && (until != UNTIL_PULL_REQUEST_CHANGES || thread.can_wait_for_pull_request()),
            ThreadCommand::Snooze {
                until: DateTimeUtc::from_epoch_millis(until).ok()?,
            },
        ),
        Act::Wake => (thread.is_snoozed(now), ThreadCommand::Unsnooze),
        Act::SeeWoke => (true, see_woke(thread, now)?),
        Act::AutoSettle(enabled) => (
            enabled != thread.auto_settles(),
            ThreadCommand::SetAutoSettle { enabled },
        ),
        Act::MarkUnread => (
            thread.can_mark_unread() && thread.can_archive(),
            ThreadCommand::MarkUnread,
        ),
        Act::Rename(typed) => {
            let title = typed.trim();
            (
                !title.is_empty() && title != thread.shell.title,
                ThreadCommand::Rename {
                    title: title.to_owned(),
                },
            )
        }
        Act::Retitle => (!thread.is_retitling(), ThreadCommand::RegenerateTitle),
        Act::Archive => (
            thread.can_archive() && !thread.is_archived(),
            ThreadCommand::Archive,
        ),
        Act::Unarchive => (thread.is_archived(), ThreadCommand::Unarchive),
        Act::Delete => (
            true,
            ThreadCommand::Delete {
                only_if_unused: false,
            },
        ),
        Act::Pin | Act::Join(_) | Act::AddTo { .. } | Act::Leave => return None,
    };
    is_for.then_some(command)
}

/// None when there is no news that it woke.
fn see_woke(thread: &Thread, now: Millis) -> Option<ThreadCommand> {
    Some(ThreadCommand::Visit {
        visited_at: DateTimeUtc::from_epoch_millis(thread.unseen_wake(now)?).ok()?,
        opened: false,
    })
}

/// Puts a thread back where it is now. Only what takes a thread out of sight or out of Pinned can
/// be undone: a pin, a thread that comes back, a new place and a new group cannot.
fn undo(thread: &Thread, now: Millis, command: &ThreadCommand) -> Vec<ThreadCommand> {
    let shell = thread.shell;
    let snooze = shell
        .snoozed_until
        .flatten()
        .filter(|_| thread.is_snoozed(now))
        .map(|until| ThreadCommand::Snooze { until });
    let pin = ThreadCommand::Pin {
        order_key: shell.pin_order_key.clone().flatten(),
    };
    match command {
        ThreadCommand::Snooze { .. } => vec![snooze.unwrap_or(ThreadCommand::Unsnooze)],
        ThreadCommand::Unpin => iter::once(pin).chain(snooze).collect(),
        ThreadCommand::Settle => {
            let unsettle = ThreadCommand::Unsettle {
                restore_unsettled_at: Some(shell.unsettled_at.flatten()),
            };
            let order_key = shell.active_order_key.clone().flatten();
            let place = order_key.map(|order_key| ThreadCommand::ReorderActive { order_key });
            iter::once(unsettle)
                .chain(place)
                .chain(thread.is_pinned().then_some(pin))
                .chain(snooze)
                .collect()
        }
        ThreadCommand::Archive => vec![ThreadCommand::Unarchive],
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::super::menu;
    use super::super::sample::{HOUR, NOW, at, chat, home, with_config};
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
                json!({ "pinnedAt": at(-HOUR), "pinOrderKey": "h" }),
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
    fn settling_ends_the_watches_the_menu_counts() {
        let watch = json!({
            "startedAt": at(-HOUR), "headSha": null, "failedChecks": [], "passed": false,
            "passedChecks": [], "remarksThrough": at(-HOUR), "remarkIds": [],
            "conflicting": false, "wakes": 0,
        });
        let link = json!({
            "host": "github.com", "repository": "o/r", "number": 1,
            "url": "https://github.com/o/r/pull/1", "source": "manual", "linkedAt": at(-HOUR),
            "snapshot": null, "stack": null,
        });
        let mut watched = link.clone();
        watched["watch"] = watch;
        let servers = [home(&[
            ("watches", json!({ "pullRequests": [link, watched] })),
            ("linked", json!({ "pullRequests": [link] })),
        ])];
        let watching = |chats: &[ChatKey]| menu(&servers, chats, NOW).unwrap().watching;
        assert_eq!(watching(&[chat("watches"), chat("linked")]), 1);
        assert_eq!(watching(&[chat("linked")]), 0);
    }

    #[test]
    fn only_chats_whose_pull_request_can_change_wait_for_it() {
        let link = |state: &str| {
            json!([{
                "host": "github.com", "repository": "o/r", "number": 1,
                "url": "https://github.com/o/r/pull/1", "source": "manual", "linkedAt": at(-HOUR),
                "stack": null,
                "snapshot": {
                    "state": state, "title": "One", "headBranch": "one", "baseBranch": "main",
                    "isDraft": false, "updatedAt": at(-HOUR), "syncedAt": at(-HOUR),
                },
            }])
        };
        let home = home(&[
            ("open", json!({ "pullRequests": link("open") })),
            ("merged", json!({ "pullRequests": link("merged") })),
            ("none", json!({})),
        ]);
        let with = |knows: bool| {
            [with_config(home.clone(), |config| {
                config["environment"]["capabilities"]["pullRequestSnooze"] = knows.into();
            })]
        };
        let offered = |servers: &[ServerSnapshot], chats: &[ChatKey]| {
            menu(servers, chats, NOW).unwrap().until_pull_request
        };
        let until = offered(&with(true), &[chat("open")]);
        assert_eq!(until, Some(UNTIL_PULL_REQUEST_CHANGES));
        assert_eq!(offered(&with(true), &[chat("open"), chat("merged")]), None);
        assert_eq!(offered(&with(true), &[chat("none")]), None);
        // An older server would let them sleep for ever.
        assert_eq!(offered(&with(false), &[chat("open")]), None);

        let all = [chat("open"), chat("merged"), chat("none")];
        let plan = act(&with(true), &all, NOW, Act::Snooze(until.unwrap()));
        let snoozed: Vec<_> = plan.commands.iter().map(|(chat, _)| chat).collect();
        assert_eq!(snoozed, [&chat("open")]);
        assert_eq!(plan.undo, [(chat("open"), ThreadCommand::Unsnooze)]);
    }

    #[test]
    fn pins_go_on_top_one_after_another() {
        let plan = plan(Act::Pin);
        assert!(plan.in_order);
        assert!(plan.undo.is_empty());
        assert_eq!(plan.commands.len(), 5);
        let mut above = "h".to_owned();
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
                "pinOrderKey": "k",
                "activeOrderKey": "p",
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
            order_key: Some("k".to_owned()),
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
                    order_key: "p".to_owned(),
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
    fn auto_settle_is_for_the_threads_it_changes() {
        let off = json!({ "autoSettleDisabledAt": at(-HOUR) });
        let servers = [home(&[("on", json!({})), ("off", off)])];
        let chats = [chat("on"), chat("off")];
        let commands = |enabled| act(&servers, &chats, NOW, Act::AutoSettle(enabled)).commands;
        let set = |enabled| ThreadCommand::SetAutoSettle { enabled };
        assert_eq!(commands(true), [(chat("off"), set(true))]);
        assert_eq!(commands(false), [(chat("on"), set(false))]);
        let is_on = |chat| {
            let menu = menu(&servers, &[chat], NOW).unwrap();
            menu.single.unwrap().auto_settles
        };
        assert!(is_on(chat("on")));
        assert!(!is_on(chat("off")));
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
