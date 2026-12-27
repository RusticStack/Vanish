//! The commands of a drop, or None when it changes nothing or cannot be written.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

use crate::contracts::ThreadGroup;
use crate::{Phase, ServerSnapshot, ThreadCommand};

use super::super::model::{List, ListOptions, RowBody, Section};
use super::super::order_key::{Reorder, between, implied_text};
use super::super::sections::active_order;
use super::super::sort::active_keys;
use super::super::thread::Thread;
use super::super::world::{Index, World};
use super::landing::{Item, Landing};

type Keys<'a> = HashMap<Index, Option<Cow<'a, str>>>;
/// New order keys by thread, in the order to send them.
type Writes = Vec<(Index, String)>;

struct Planner<'a, 'l> {
    world: &'a World<'a>,
    landing: &'l Landing<'l>,
    /// The threads of Pinned and Active before the drop.
    pinned: Vec<Index>,
    active: Vec<Index>,
    /// The order keys of the target section, also of threads that list elsewhere: no key is given
    /// out twice.
    keys: Keys<'a>,
    /// The highest place in the target section; Active leaves room above for threads to come back.
    top: Option<String>,
    in_folders: bool,
}

pub(super) fn plan(
    world: &World,
    options: &ListOptions,
    list: &List,
    items: &[Item],
    landing: &Landing,
    grouped: &[Index],
) -> Option<Vec<(Index, ThreadCommand)>> {
    let threads_of = |wanted: Section| -> Vec<Index> {
        let threads = items.iter().filter_map(|item| match item {
            Item::Thread {
                section, thread, ..
            } if *section == wanted => Some(*thread),
            _ => None,
        });
        threads.collect()
    };
    let active = threads_of(Section::Active);
    let is_pinned = landing.section == Section::Pinned;
    let shown = world.threads.iter().enumerate().filter(|(_, thread)| {
        let server = &world.servers[thread.server].key;
        thread.visible && !options.hidden_servers.contains(server)
    });
    let mut keys: Keys = shown
        .map(|(index, thread)| {
            let key = if is_pinned {
                &thread.shell.pin_order_key
            } else {
                &thread.shell.active_order_key
            };
            (
                index,
                key.as_ref().and_then(Option::as_deref).map(Cow::Borrowed),
            )
        })
        .collect();
    if !is_pinned {
        for (index, key) in active_keys(world, &active, grouped, active_order(options)) {
            keys.insert(index, Some(Cow::Owned(key.into_text())));
        }
    }
    let planner = Planner {
        world,
        landing,
        pinned: threads_of(Section::Pinned),
        active,
        keys,
        top: (!is_pinned).then(|| implied_text(options.now)),
        in_folders: options.folders.is_some(),
    };
    match (&landing.thread, &landing.heading) {
        (Some(thread), _) => planner.thread(*thread, list),
        (None, Some(heading)) => planner.group(heading, list),
        (None, None) => None,
    }
}

/// Whether a server takes commands now. Its config is kept while it is away, so having one is
/// not enough.
fn is_writable(server: &ServerSnapshot) -> bool {
    server.connection.phase == Phase::Connected && server.config.is_some()
}

impl Planner<'_, '_> {
    fn at(&self, thread: Index) -> &Thread<'_> {
        &self.world.threads[thread]
    }

    fn can_write(&self, thread: Index) -> bool {
        is_writable(&self.world.servers[self.at(thread).server])
    }

    fn key(&self, thread: Index) -> Option<&str> {
        self.keys.get(&thread).and_then(Option::as_deref)
    }

    /// The target section's threads after the drop.
    fn order(&self) -> &[Index] {
        match self.landing.section {
            Section::Pinned => &self.landing.pinned,
            _ => &self.landing.active,
        }
    }

    fn keeps_order(&self) -> bool {
        *self.order()
            == *match self.landing.section {
                Section::Pinned => &self.pinned,
                _ => &self.active,
            }
    }

    fn write(&self, (thread, order_key): (Index, String)) -> (Index, ThreadCommand) {
        let command = if self.landing.section != Section::Pinned {
            ThreadCommand::ReorderActive { order_key }
        } else if self.at(thread).is_pinned() {
            ThreadCommand::ReorderPinned { order_key }
        } else {
            // It lists in Pinned with its group and has no place to change. The key pins it.
            ThreadCommand::Pin {
                order_key: Some(order_key),
            }
        };
        (thread, command)
    }

    /// A group moves in its section: its members get new keys in a row.
    fn group(&self, heading: &str, list: &List) -> Option<Vec<(Index, ThreadCommand)>> {
        if self.keeps_order() {
            return None;
        }
        let row = list.rows.iter().find(|row| *row.key == *heading)?;
        let RowBody::Group(group) = &row.body else {
            return None;
        };
        let is_pinned = self.landing.section == Section::Pinned;
        // Unpinned members of a pinned group follow the others and hold no place of their own.
        let members: Vec<Index> = (group.members.iter())
            .filter_map(|chat| self.world.find(chat))
            .filter(|member| !is_pinned || self.at(*member).is_pinned())
            .collect();
        if members.is_empty() || !members.iter().all(|member| self.can_write(*member)) {
            return None;
        }
        let keys = self.keys_within(&self.keys, self.landing.bounds?, members.len())?;
        let writes = members.into_iter().zip(keys);
        Some(writes.map(|write| self.write(write)).collect())
    }

    fn thread(&self, dragged: Index, list: &List) -> Option<Vec<(Index, ThreadCommand)>> {
        let landing = self.landing;
        let thread = self.at(dragged);
        // An unpinned member of a pinned group lists in Pinned. A drop there pins it.
        let from = match landing.from {
            Section::Pinned if !thread.is_pinned() => Section::Active,
            from => from,
        };
        let regroup = self.regroup(dragged, list);
        let mut commands = Vec::new();
        match self.moves(dragged, from) {
            Some(moves) => commands = moves,
            None => {
                // The order may also be one that cannot be written. Only a drop that keeps it and
                // leaves the group's first place alone changes the group with no key.
                let is_regroup_only = regroup.is_some()
                    && landing.section == from
                    && landing.heir.is_none()
                    && self.keeps_order();
                if !is_regroup_only {
                    return None;
                }
            }
        }
        commands.extend(regroup.map(|group| (dragged, ThreadCommand::SetGroup(group))));
        Some(commands)
    }

    /// The group change of a drop; None when it changes none. A thread that comes back from
    /// Snoozed or Settled keeps its group wherever it lands.
    fn regroup(&self, dragged: Index, list: &List) -> Option<Option<ThreadGroup>> {
        let thread = self.at(dragged);
        let to = self.landing.group;
        let has_groups = (self.world.servers[thread.server].config.as_ref())
            .is_some_and(|config| config.settings.thread_groups_enabled);
        if to == self.landing.own
            || !matches!(self.landing.from, Section::Pinned | Section::Active)
            || !has_groups
            || !self.can_write(dragged)
        {
            return None;
        }
        let Some(to) = to else { return Some(None) };
        let row = list.rows.iter().rev().find_map(|row| match &row.body {
            RowBody::Group(group) if *group.group == *to => Some(group),
            _ => None,
        })?;
        Some(Some(ThreadGroup {
            id: to.to_owned(),
            name: row.name.clone(),
            icon: row.icon.clone(),
        }))
    }

    /// What moves the thread between sections and to its place.
    fn moves(&self, dragged: Index, from: Section) -> Option<Vec<(Index, ThreadCommand)>> {
        let landing = self.landing;
        let thread = self.at(dragged);
        let is_known = self.world.servers[thread.server].config.is_some();
        if from == Section::Working
            || landing.stays
            || (!is_known && (landing.section == Section::Settled || thread.is_settled()))
        {
            return None;
        }
        if landing.section == Section::Settled {
            return (from != Section::Settled).then(|| vec![(dragged, ThreadCommand::Settle)]);
        }
        if from == landing.section && landing.heir.is_none() && self.keeps_order() {
            return None;
        }
        let mut writes = if self.in_folders && landing.section == Section::Active {
            // A folder has an order of its own: only what moves it there is left to do.
            Vec::new()
        } else {
            self.arrange(dragged, from)?
        };
        let mut commands = Vec::new();
        if landing.section == Section::Active {
            if thread.is_pinned() {
                commands.push((dragged, ThreadCommand::Unpin));
            }
            if thread.is_settled() {
                commands.push((
                    dragged,
                    ThreadCommand::Unsettle {
                        restore_unsettled_at: None,
                    },
                ));
            }
            if from == Section::Snoozed {
                commands.push((dragged, ThreadCommand::Unsnooze));
            }
            if self.in_folders && (commands.is_empty() || !self.can_write(dragged)) {
                return None;
            }
        } else if from == Section::Pinned {
            if writes.is_empty() {
                return None;
            }
        } else {
            let own = writes.iter().position(|(index, _)| *index == dragged);
            let order_key = own.map(|at| writes[at].1.clone());
            // Without a key it goes to the top of Pinned, and its group would go with it.
            if order_key.is_none() && (landing.from == Section::Pinned || landing.group.is_some()) {
                return None;
            }
            // Pinning a pinned thread does not move it, so that one is also reordered.
            if let Some(own) = own.filter(|_| !thread.is_pinned()) {
                writes.remove(own);
            }
            commands.push((dragged, ThreadCommand::Pin { order_key }));
        }
        commands.extend(writes.into_iter().map(|write| self.write(write)));
        Some(commands)
    }

    /// The keys that give the thread its place. Empty when it takes the section's default place.
    fn arrange(&self, dragged: Index, from: Section) -> Option<Writes> {
        if !self.can_write(dragged) {
            return None;
        }
        match self.landing.bounds {
            Some(bounds) => self.arrange_among_groups(dragged, from, bounds),
            None => self.arrange_alone(dragged),
        }
    }

    fn arrange_among_groups(
        &self,
        dragged: Index,
        from: Section,
        bounds: (Option<Index>, Option<Index>),
    ) -> Option<Writes> {
        let section = self.landing.section;
        // A group has the place of its first member. The next one takes over its key, so that the
        // group stays. In Pinned that one may be unpinned: the key pins it.
        let own = self.key(dragged);
        let heir = match (self.landing.heir, own) {
            (Some(heir), Some(own))
                if from == section && (section == Section::Pinned || self.key(heir).is_some()) =>
            {
                Some((heir, own))
            }
            _ => None,
        };
        let heir = match heir {
            // On a server that is away it cannot take the key, and the group would move along.
            Some((heir, _)) if !self.can_write(heir) => return None,
            Some((heir, own)) if section == Section::Pinned => {
                Some((heir, self.untied(dragged, heir, own)?))
            }
            heir => heir.map(|(heir, own)| (heir, own.to_owned())),
        };
        let mut keys = Cow::Borrowed(&self.keys);
        if let Some((heir, key)) = &heir {
            keys.to_mut().insert(*heir, Some(Cow::Owned(key.clone())));
        }
        let is_keyless = |thread: Index| keys.get(&thread).is_none_or(Option::is_none);
        // A pinned group lists members without a key last, oldest first. Those above the drop take
        // one, so that the thread can list below them.
        let above = (self.landing.above.as_deref()).filter(|_| section == Section::Pinned);
        let first = above.and_then(|above| above.iter().position(|index| is_keyless(*index)));
        let (before, after) = bounds;
        let mut run: Vec<Index> = match (above, first) {
            (Some(above), Some(first)) => above[first..].to_vec(),
            _ => Vec::new(),
        };
        run.push(dragged);
        let is_open = first.is_some_and(|first| first > 0)
            || (above.is_some() && after.is_some_and(is_keyless));
        let before = match (above, first) {
            (Some(above), Some(first)) if first > 0 => Some(above[first - 1]),
            _ => before,
        };
        let new = (first != Some(0) && run.iter().all(|index| self.can_write(*index)))
            .then(|| self.keys_within(&keys, (before, after.filter(|_| !is_open)), run.len()))
            .flatten();
        let Some(new) = new else {
            // With no key to write, a thread that changes section takes the default place there.
            return (from != section).then(Vec::new);
        };
        let mut placed: Writes = run.into_iter().zip(new).collect();
        let mut writes: Writes = placed.pop().into_iter().collect();
        writes.extend(heir);
        writes.append(&mut placed);
        Some(writes)
    }

    /// The key that holds a group's place for its next member. Servers choose pin keys on their
    /// own, so a row beside the group can have the same one, and threads with one key go by their
    /// ids. The heir's id is another, so it takes a key on its own side of that row.
    fn untied(&self, dragged: Index, heir: Index, own: &str) -> Option<String> {
        let order = self.order();
        let place = order.iter().position(|index| *index == heir)?;
        let is_tied =
            |index: &Index| *index != dragged && *index != heir && self.key(*index) == Some(own);
        let above = order[..place].iter().any(is_tied);
        let below = order[place + 1..].iter().any(is_tied);
        let others = || self.keys.values().filter_map(Option::as_deref);
        match (above, below) {
            (false, false) => Some(own.to_owned()),
            (true, true) => None,
            (true, false) => between(Some(own), others().filter(|key| *key > own).min()),
            (false, true) => between(others().filter(|key| *key < own).max(), Some(own)),
        }
    }

    fn arrange_alone(&self, dragged: Index) -> Option<Writes> {
        let order = self.order();
        let ordered: Vec<Index> = order
            .iter()
            .copied()
            .filter(|index| self.can_write(*index) || self.key(*index).is_some())
            .collect();
        let writable: HashSet<Index> = ordered
            .iter()
            .copied()
            .filter(|index| self.can_write(*index))
            .collect();
        let writes = Reorder {
            ordered: &ordered,
            keys: &self.keys,
            moved: &dragged,
            writable: Some(&writable),
            top: self.top.as_deref(),
        }
        .plan();
        if writes.iter().any(|(index, _)| !writable.contains(index)) {
            return None;
        }
        // Threads without a key come first in Active and last in Pinned. A key for a row beyond
        // one that cannot be written would not hold this order.
        let written: HashSet<Index> = writes.iter().map(|(index, _)| *index).collect();
        let (mut has_frozen, mut has_written) = (false, false);
        for index in order {
            let is_frozen = !self.can_write(*index) && self.key(*index).is_none();
            let is_written = written.contains(index);
            let breaks = match self.landing.section {
                Section::Active => is_frozen && has_written,
                _ => is_written && has_frozen,
            };
            if breaks {
                return None;
            }
            has_frozen |= is_frozen;
            has_written |= is_written;
        }
        Some(writes)
    }

    /// New keys, in order, between two threads. None when one of them has no key or there is no
    /// room.
    fn keys_within(
        &self,
        keys: &Keys,
        (before, after): (Option<Index>, Option<Index>),
        count: usize,
    ) -> Option<Vec<String>> {
        let key_of = |thread: Option<Index>| match thread {
            None => Some(None),
            Some(thread) => keys.get(&thread)?.as_deref().map(Some),
        };
        let (before, after) = (key_of(before)?, key_of(after)?);
        let taken: HashSet<&str> = keys.values().filter_map(Option::as_deref).collect();
        let top = self
            .top
            .as_deref()
            .filter(|top| after.is_none_or(|after| *top < after));
        let mut lower = before.or(top).map(str::to_owned);
        let mut new = Vec::with_capacity(count);
        while new.len() < count {
            let mut key = between(lower.as_deref(), after)?;
            while taken.contains(key.as_str()) {
                key = between(Some(&key), after)?;
            }
            lower = Some(key.clone());
            new.push(key);
        }
        Some(new)
    }
}
