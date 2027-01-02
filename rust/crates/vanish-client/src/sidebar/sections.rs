//! Which section each visible thread lists in, and in what order.

use std::collections::HashSet;

use super::model::{ListOptions, Millis, Section};
use super::projects::Directory;
use super::snooze::INDEFINITE;
use super::sort::{self, ActiveOrder};
use super::thread::Thread;
use super::world::{Index, World};

/// Two machines' clocks differ a little, so an end just ahead of now still counts as just now.
const PAUSE: Millis = 4_000;

/// The threads of the list by section, each in its order.
#[derive(Debug, Default)]
pub(crate) struct Sections {
    pub pinned: Vec<Index>,
    pub active: Vec<Index>,
    pub working: Vec<Index>,
    pub snoozed: Vec<Index>,
    /// Only the first `settled_shown` are in order, and none while the shelf is closed.
    pub settled: Vec<Index>,
    /// Every visible thread of a group, whatever its section.
    pub grouped: Vec<Index>,
    /// When time alone moves a thread to another section.
    pub changes_at: Option<Millis>,
}

pub(crate) fn soonest(left: Option<Millis>, right: Option<Millis>) -> Option<Millis> {
    match (left, right) {
        (Some(left), Some(right)) => Some(left.min(right)),
        (left, right) => left.or(right),
    }
}

impl Sections {
    pub fn new(
        world: &World,
        directory: &Directory,
        scope: Option<&HashSet<usize>>,
        options: &ListOptions,
    ) -> Self {
        let mut sections = Self::unsorted(world, directory, scope, options);
        sections.sort(world, options);
        sections
    }

    pub fn unsorted(
        world: &World,
        directory: &Directory,
        scope: Option<&HashSet<usize>>,
        options: &ListOptions,
    ) -> Self {
        Self::collect(world, directory, scope, options, |_, _, _| {})
    }

    /// Count activity while the records are in hand, before any folds or preview limits.
    pub fn collect(
        world: &World,
        directory: &Directory,
        scope: Option<&HashSet<usize>>,
        options: &ListOptions,
        mut visit: impl FnMut(Index, &Thread, Section),
    ) -> Self {
        let now = options.now;
        let has_hidden = !options.hidden_servers.is_empty();
        let hidden: Vec<bool> = if has_hidden {
            world
                .servers
                .iter()
                .map(|server| options.hidden_servers.contains(&server.key))
                .collect()
        } else {
            Vec::new()
        };
        let has_shelf = has_working_shelf(options);
        let mut sections = Self::default();
        let is_in_scope = |thread: &Thread| {
            let is_in = |scope: &HashSet<usize>| {
                let group = directory.group_of(thread);
                group.is_some_and(|group| scope.contains(&group))
            };
            (!has_hidden || !hidden[thread.server]) && scope.is_none_or(is_in)
        };
        for (index, thread) in world.listed(is_in_scope) {
            if thread.group.is_some() {
                sections.grouped.push(index);
            }
            let (rows, section) = if thread.is_snoozed(now) {
                let wake = thread.snoozed_until().filter(|wake| *wake < INDEFINITE);
                sections.changes_at = soonest(sections.changes_at, wake);
                (&mut sections.snoozed, Section::Snoozed)
            } else if thread.is_settled() {
                (&mut sections.settled, Section::Settled)
            } else if thread.is_pinned() {
                (&mut sections.pinned, Section::Pinned)
            } else if has_shelf && thread.group.is_none() {
                // A group stays in place while its threads work.
                if thread.is_working() {
                    (&mut sections.working, Section::Working)
                } else if let Some(until) = thread
                    .working_until()
                    .filter(|until| *until > now && until - now < PAUSE)
                {
                    sections.changes_at = soonest(sections.changes_at, Some(until));
                    (&mut sections.working, Section::Working)
                } else {
                    (&mut sections.active, Section::Active)
                }
            } else {
                (&mut sections.active, Section::Active)
            };
            rows.push(index);
            visit(index, thread, section);
        }
        sections
    }

    pub(crate) fn sort(&mut self, world: &World, options: &ListOptions) {
        sort::follow_pinned_groups(world, &mut self.pinned, &mut self.active);
        sort::sort_pinned(world, &mut self.pinned);
        sort::gather_groups(world, &mut self.pinned, false);
        if options.folders.is_some() {
            // Each folder gathers the groups of its own threads.
            sort::sort_by_send(world, &mut self.active);
        } else {
            let order = active_order(options);
            sort::sort_active(world, &mut self.active, &self.grouped, order);
            sort::gather_groups(world, &mut self.active, true);
        }
        if options.working_open {
            sort::sort_by_send(world, &mut self.working);
            sort::gather_groups(world, &mut self.working, true);
        }
        if options.snoozed_open {
            sort::sort_snoozed(world, &mut self.snoozed);
            sort::gather_groups(world, &mut self.snoozed, true);
        }
        if options.settled_open {
            sort::sort_settled(world, &mut self.settled, options.settled_shown);
        }
    }

    /// The rows of the open settled shelf: the last settled ones, and the open chat even when it
    /// lies beyond them.
    pub fn settled_page(&self, world: &World, shown: usize, open: Option<Index>) -> Vec<Index> {
        let (page, rest) = self.settled.split_at(shown.min(self.settled.len()));
        let mut page = page.to_vec();
        page.extend(open.filter(|open| rest.contains(open)));
        sort::gather_groups(world, &mut page, false);
        page
    }
}

/// Folders already separate the work, so they have no Working shelf.
pub(crate) fn has_working_shelf(options: &ListOptions) -> bool {
    options.working_shelf && options.folders.is_none()
}

pub(crate) fn active_order(options: &ListOptions) -> ActiveOrder {
    if has_working_shelf(options) {
        ActiveOrder::Inbox
    } else {
        ActiveOrder::Placed
    }
}
