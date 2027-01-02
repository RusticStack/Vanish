//! What changed since the screen last looked.
//!
//! Notices name the things that changed, never their content; the screen reads the content from
//! the snapshot. Several changes between two reads merge, so the mailbox cannot grow past the
//! number of things that exist.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;

use crate::{ChatKey, Id, Notification, ServerKey};

/// More changed ids than this in one chat or list become `reset`: rebuilding is cheaper.
const MAX_NAMED: usize = 256;
/// Notifications nobody took; past this the oldest go.
const MAX_NOTIFICATIONS: usize = 256;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Changes {
    /// A request without an answer could not enter the client queue.
    pub busy: bool,
    /// A server was added or removed.
    pub server_list: bool,
    pub servers: BTreeMap<ServerKey, ServerChanges>,
    pub chats: BTreeMap<ChatKey, ChatChanges>,
    /// Feeds with values to take.
    pub feeds: BTreeSet<u64>,
    /// New notifications, oldest first.
    pub notifications: Vec<Notification>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ServerChanges {
    pub connection: bool,
    pub config: bool,
    pub agent_sessions: bool,
    /// The list's status or error changed.
    pub list_status: bool,
    pub projects: bool,
    /// Ports of its computer were opened or closed here.
    pub ports: bool,
    /// Read the whole chat list again.
    pub chats_reset: bool,
    pub chats: BTreeSet<Id>,
    pub chats_removed: BTreeSet<Id>,
}

/// Text added at the end of a message, reasoning or plan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Appended {
    pub target: TextTarget,
    /// Bytes of the current text that are new.
    pub range: Range<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum TextTarget {
    Message(Id),
    Item(Id),
    Plan(Id),
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ChatChanges {
    /// Read the whole chat again.
    pub reset: bool,
    /// Status, error, history paging state.
    pub status: bool,
    /// The thread's own fields: title, model, modes and the rest.
    pub thread: bool,
    /// Runs, attempts, nodes, subagents, providers, requests, plans, checkpoints.
    pub activity: bool,
    /// Which rows are visible, or their order.
    pub timeline: bool,
    pub messages: BTreeSet<Id>,
    pub items: BTreeSet<Id>,
    /// Text appended to something not otherwise listed as changed.
    pub appended: Vec<Appended>,
}

impl ChatChanges {
    #[must_use]
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    pub(crate) fn reset() -> Self {
        Self {
            reset: true,
            status: true,
            ..Self::default()
        }
    }

    pub(crate) fn message(&mut self, id: &Id) {
        self.appended
            .retain(|added| added.target != TextTarget::Message(id.clone()));
        self.messages.insert(id.clone());
        self.bound();
    }

    pub(crate) fn item(&mut self, id: &Id) {
        self.appended
            .retain(|added| added.target != TextTarget::Item(id.clone()));
        self.items.insert(id.clone());
        self.bound();
    }

    pub(crate) fn append(&mut self, target: TextTarget, range: Range<usize>) {
        if self.reset {
            return;
        }
        let replaced = match &target {
            TextTarget::Message(id) => self.messages.contains(id),
            TextTarget::Item(id) => self.items.contains(id),
            TextTarget::Plan(_) => false,
        };
        if replaced {
            return;
        }
        match self
            .appended
            .iter_mut()
            .find(|added| added.target == target)
        {
            Some(added) if added.range.end == range.start => added.range.end = range.end,
            Some(added) => added.range.start = added.range.start.min(range.start),
            None => self.appended.push(Appended { target, range }),
        }
        if self.appended.len() > MAX_NAMED {
            *self = Self::reset();
        }
    }

    fn bound(&mut self) {
        if self.reset || self.messages.len() > MAX_NAMED || self.items.len() > MAX_NAMED {
            *self = Self::reset();
        }
    }

    pub(crate) fn merge(&mut self, later: Self) {
        if self.reset || later.reset {
            *self = Self::reset();
            return;
        }
        self.status |= later.status;
        self.thread |= later.thread;
        self.activity |= later.activity;
        self.timeline |= later.timeline;
        for id in &later.messages {
            self.message(id);
        }
        for id in &later.items {
            self.item(id);
        }
        for added in later.appended {
            self.append(added.target, added.range);
        }
    }
}

impl ServerChanges {
    pub(crate) fn chat(&mut self, id: &Id) {
        if self.chats_reset {
            return;
        }
        self.chats_removed.remove(id);
        self.chats.insert(id.clone());
        self.bound();
    }

    pub(crate) fn chat_removed(&mut self, id: &Id) {
        if self.chats_reset {
            return;
        }
        self.chats.remove(id);
        self.chats_removed.insert(id.clone());
        self.bound();
    }

    pub(crate) fn reset_chats(&mut self) {
        self.chats_reset = true;
        self.chats.clear();
        self.chats_removed.clear();
    }

    fn bound(&mut self) {
        if self.chats.len() > MAX_NAMED || self.chats_removed.len() > MAX_NAMED {
            self.reset_chats();
        }
    }

    fn merge(&mut self, later: Self) {
        self.connection |= later.connection;
        self.config |= later.config;
        self.agent_sessions |= later.agent_sessions;
        self.list_status |= later.list_status;
        self.projects |= later.projects;
        self.ports |= later.ports;
        if later.chats_reset {
            self.reset_chats();
        }
        for id in &later.chats {
            self.chat(id);
        }
        for id in &later.chats_removed {
            self.chat_removed(id);
        }
    }
}

impl Changes {
    #[must_use]
    pub fn is_empty(&self) -> bool {
        !self.busy
            && !self.server_list
            && self.servers.is_empty()
            && self.chats.is_empty()
            && self.feeds.is_empty()
            && self.notifications.is_empty()
    }

    pub(crate) fn notify(&mut self, notification: Notification) {
        self.notifications.push(notification);
        let extra = self.notifications.len().saturating_sub(MAX_NOTIFICATIONS);
        self.notifications.drain(..extra);
    }

    pub(crate) fn server(&mut self, key: &ServerKey) -> &mut ServerChanges {
        self.servers.entry(key.clone()).or_default()
    }

    pub(crate) fn chat(&mut self, key: &ChatKey) -> &mut ChatChanges {
        self.chats.entry(key.clone()).or_default()
    }

    /// Adds what changed after these changes, for an app that could not hand them on at once.
    pub fn merge(&mut self, later: Self) {
        self.busy |= later.busy;
        self.server_list |= later.server_list;
        for (key, changes) in later.servers {
            self.servers.entry(key).or_default().merge(changes);
        }
        for (key, changes) in later.chats {
            match self.chats.entry(key) {
                std::collections::btree_map::Entry::Vacant(entry) => {
                    entry.insert(changes);
                }
                std::collections::btree_map::Entry::Occupied(mut entry) => {
                    entry.get_mut().merge(changes);
                }
            }
        }
        self.feeds.extend(later.feeds);
        for notification in later.notifications {
            self.notify(notification);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn appends_join_and_a_replacement_drops_them() {
        let id: Id = "m".into();
        let mut changes = ChatChanges::default();
        changes.append(TextTarget::Message(id.clone()), 0..3);
        changes.append(TextTarget::Message(id.clone()), 3..9);
        assert_eq!(changes.appended.len(), 1);
        assert_eq!(changes.appended[0].range, 0..9);
        let mut later = ChatChanges::default();
        later.message(&id);
        changes.merge(later);
        assert!(changes.appended.is_empty());
        assert!(changes.messages.contains(&id));
        changes.append(TextTarget::Message(id), 9..10);
        assert!(changes.appended.is_empty());
    }

    #[test]
    fn many_names_become_a_reset() {
        let mut changes = ChatChanges::default();
        for index in 0..=MAX_NAMED {
            changes.item(&format!("{index}").into());
        }
        assert!(changes.reset);
        assert!(changes.items.is_empty());
    }
}
